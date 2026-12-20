use std::env;
use std::ffi::{OsStr, OsString};
use std::fmt::Write as _;
use std::io::{self, IsTerminal as _, Write as _};
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use nix::unistd::{Gid, Uid, User};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

const CONTAINER: &str = "superloop-runtime";
const WATCHDOG: &str = include_str!("watchdog.sh");
const PREPARE: &str = include_str!("prepare.sh");
const LABEL: &str = "superloop.runtime.identity";
const READY: &str = "/var/lib/superloop-runtime/ready";
// The shared container held roughly 55 tasks per active lane; 2,048 refused
// new tasks with 34 agents. 8,192 leaves room for the observed concurrent work.
const DEFAULT_PIDS_LIMIT: u64 = 8_192;
// About two more lanes at the observed 55 tasks each, with a small margin.
const LAUNCH_PIDS_HEADROOM: u64 = 128;
const PIDS_CURRENT: &str = "/sys/fs/cgroup/pids.current";
const PIDS_MAX: &str = "/sys/fs/cgroup/pids.max";
const PIDS_EVENTS: &str = "/sys/fs/cgroup/pids.events";
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Pids {
    current: u64,
    limit: Option<u64>,
    refusals: u64,
}

fn required(name: &str) -> Result<OsString> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("required setting is absent: {name}"))
}

fn home() -> Result<PathBuf> {
    let path = PathBuf::from(required("HOME")?);
    if !path.is_absolute() {
        return Err("HOME must be an absolute path".into());
    }
    Ok(path)
}

fn agent() -> Result<OsString> {
    match env::var_os("CODEX_REAL_BIN") {
        Some(value) if value.is_empty() => Err("CODEX_REAL_BIN is empty".into()),
        Some(value) => Ok(value),
        None => Ok(home()?
            .join(".codex/packages/standalone/current/bin/codex")
            .into()),
    }
}

fn portal() -> OsString {
    env::var_os("SUPERLOOP_RUNTIME_PORTAL").unwrap_or_else(|| "flatpak-spawn".into())
}

fn in_container() -> bool {
    PathBuf::from(
        env::var_os("SUPERLOOP_RUNTIME_CONTAINER_MARKER")
            .unwrap_or_else(|| "/run/.containerenv".into()),
    )
    .exists()
}

fn engine() -> Result<Command> {
    if let Some(value) = env::var_os("SUPERLOOP_RUNTIME_ENGINE_ARGV") {
        let words: Vec<String> = serde_json::from_str(
            value
                .to_str()
                .ok_or("SUPERLOOP_RUNTIME_ENGINE_ARGV must be UTF-8 JSON")?,
        )
        .map_err(|error| format!("SUPERLOOP_RUNTIME_ENGINE_ARGV: {error}"))?;
        let (program, args) = words
            .split_first()
            .filter(|(program, _)| !program.is_empty())
            .ok_or("SUPERLOOP_RUNTIME_ENGINE_ARGV must name an executable")?;
        let mut command = Command::new(program);
        command.args(args);
        return Ok(command);
    }
    if in_container() {
        let mut command = Command::new(portal());
        command.args(["--host", "--watch-bus", "podman"]);
        Ok(command)
    } else {
        Ok(Command::new("podman"))
    }
}

fn captured(mut command: Command) -> Result<Output> {
    command
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("runtime command: {error}"))
}

fn checked(command: Command) -> Result<Vec<u8>> {
    let output = captured(command)?;
    if !output.status.success() {
        return Err(format!(
            "runtime command exited {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(output.stdout)
}

fn parse_pids(bytes: &[u8]) -> Result<Pids> {
    let text = std::str::from_utf8(bytes).map_err(|error| format!("pids evidence: {error}"))?;
    let mut lines = text.lines();
    let current = lines
        .next()
        .ok_or("pids.current is absent")?
        .parse::<u64>()
        .map_err(|error| format!("pids.current: {error}"))?;
    let limit = match lines.next().ok_or("pids.max is absent")? {
        "max" => None,
        value => Some(
            value
                .parse::<u64>()
                .map_err(|error| format!("pids.max: {error}"))?,
        ),
    };
    let refusals = lines
        .find_map(|line| line.strip_prefix("max "))
        .ok_or("pids.events has no max count")?
        .parse::<u64>()
        .map_err(|error| format!("pids.events max: {error}"))?;
    Ok(Pids {
        current,
        limit,
        refusals,
    })
}

fn limit_failure(detail: &str) -> bool {
    let detail = detail.to_ascii_lowercase();
    detail.contains("resource temporarily unavailable") || detail.contains("pids limit")
}

fn probe_pids() -> Result<Pids> {
    let mut command = engine_args(&[
        "exec",
        "-u",
        "root",
        CONTAINER,
        "cat",
        PIDS_CURRENT,
        PIDS_MAX,
        PIDS_EVENTS,
    ])?;
    // Failure to start the engine client does not identify which process limit
    // was reached; an unreadable diagnostic must not withhold a launch.
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("pids probe unavailable: {error}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(if limit_failure(&detail) {
            format!(
                "pids-limit-hit: container {CONTAINER} or its host may be at a process limit: {detail}"
            )
        } else {
            format!("pids probe unavailable: {detail}")
        });
    }
    parse_pids(&output.stdout)
}

fn pids_action(limit: Option<u64>) -> String {
    let setting = limit.map_or_else(
        || String::from("a higher value"),
        |limit| format!("a value above {limit}"),
    );
    format!(
        "wait for lanes to end, or set SUPERLOOP_RUNTIME_PIDS_LIMIT to {setting} and run superloop-runtime create"
    )
}

fn check_launch_capacity() -> Result<()> {
    match probe_pids() {
        Ok(Pids {
            current,
            limit: Some(limit),
            ..
        }) if limit.saturating_sub(current) < LAUNCH_PIDS_HEADROOM => Err(format!(
            "runtime-pids-limit: container {CONTAINER} has {current} tasks of limit {limit}; fewer than {LAUNCH_PIDS_HEADROOM} places remain; {}",
            pids_action(Some(limit))
        )),
        Err(error) if error.starts_with("pids-limit-hit:") => Err(format!(
            "runtime-pids-limit: container {CONTAINER} or its host could not start the count probe; count and limit are unavailable ({error}); {}",
            pids_action(None)
        )),
        // A missing or unreadable count cannot justify withholding an agent.
        Ok(_) | Err(_) => Ok(()),
    }
}

/// Print the shared container's current task count, effective limit and kernel refusals.
///
/// # Errors
/// Returns an error when the container or its cgroup evidence cannot be read.
pub fn status() -> Result<()> {
    let pids = probe_pids().map_err(|error| {
        format!(
            "runtime status cannot read container {CONTAINER} task figures ({error}); {}",
            pids_action(None)
        )
    })?;
    let limit = pids
        .limit
        .map_or_else(|| String::from("max"), |n| n.to_string());
    writeln!(
        io::stdout().lock(),
        "RUNTIME-STATUS container={CONTAINER} pids.current={} pids.max={limit} pids.events.max={}",
        pids.current,
        pids.refusals
    )
    .map_err(|error| format!("runtime status publication: {error}"))
}

fn engine_args(args: &[&str]) -> Result<Command> {
    let mut command = engine()?;
    command.args(args);
    Ok(command)
}

fn ensure_started() -> Result<()> {
    let refused = |error| {
        format!(
            "runtime-start-refused: container {CONTAINER} is unavailable or could not be started; repair the container engine or run superloop-runtime create: {error}"
        )
    };
    let output = checked(engine_args(&[
        "inspect",
        "--format",
        "{{.State.Running}}",
        CONTAINER,
    ])?)
    .map_err(refused)?;
    if output != b"true\n" && output != b"true" {
        checked(engine_args(&["start", CONTAINER])?).map_err(refused)?;
    }
    Ok(())
}

fn replace(mut command: Command) -> Result<()> {
    let program = command.get_program().to_string_lossy().into_owned();
    Err(format!("runtime exec {program}: {}", command.exec()))
}

fn worker_priority() -> (Option<String>, Option<i32>) {
    let raw = env::var_os("SUPERLOOP_NICE_TARGET");
    let carried = raw
        .as_ref()
        .and_then(|value| value.to_str()?.parse::<i32>().ok())
        .filter(|target| (-20..=19).contains(target));
    if raw.is_some() && carried.is_none() {
        drop(writeln!(
            io::stderr().lock(),
            "host priority: invalid carried niceness target; using inherited chain"
        ));
    }
    if let Some(target) = carried {
        if let Err(error) = superloop_cli_common::host_priority::adopt_niceness(target) {
            drop(writeln!(
                io::stderr().lock(),
                "host priority: could not adopt driver niceness {target}: {error}; continuing"
            ));
        }
    } else {
        // SAFETY: execution reaches this point before starting threads or children.
        #[allow(unsafe_code)]
        unsafe {
            superloop_cli_common::host_priority::apply(
                None,
                superloop_cli_common::host_priority::ChainRole::Descendant,
                &mut std::io::stderr().lock(),
            );
        }
    }
    (
        superloop_cli_common::host_priority::inherited_marker(),
        superloop_cli_common::host_priority::current_niceness().ok(),
    )
}

pub fn execute(args: &[OsString]) -> Result<()> {
    let real = agent()?;
    let home = home()?;
    let cwd = env::current_dir().map_err(|error| format!("current directory: {error}"))?;
    let priority = worker_priority();
    ensure_started()?;
    check_launch_capacity()?;
    let mut command = engine_args(&["exec", "-i"])?;
    command
        .env_remove("HOST_NICENESS_CHAIN")
        .env_remove("SUPERLOOP_NICE_TARGET");
    if io::stdin().is_terminal() && io::stdout().is_terminal() {
        command.arg("-t");
    }
    command
        .args([
            "-u",
            &format!("{}:{}", Uid::current(), Gid::current()),
            "-w",
        ])
        .arg(cwd)
        .arg("-e")
        .arg(env_pair("HOME", home.as_os_str()))
        .args(["-e", &format!("CALLER_PID={}", std::process::id())]);
    for name in ["CODEX_HOME", "TMPDIR", "TERM", "COLUMNS", "LINES"] {
        if let Some(value) = env::var_os(name).filter(|value| !value.is_empty()) {
            command.arg("-e").arg(env_pair(name, &value));
        }
    }
    if let Some(marker) = priority.0 {
        command
            .arg("-e")
            .arg(env_pair("HOST_NICENESS_CHAIN", OsStr::new(&marker)));
    }
    if let Some(target) = priority.1 {
        command
            .arg("-e")
            .arg(format!("SUPERLOOP_NICE_TARGET={target}"));
    }
    let script = format!(
        "{}{}",
        superloop_cli_common::host_priority::CONTAINER_PRIORITY_SHELL,
        WATCHDOG
    );
    command
        .args([CONTAINER, "/bin/bash", "-c", &script, "--"])
        .arg(real)
        .args(args);
    replace(command)
}

fn env_pair(name: &str, value: &OsStr) -> OsString {
    let mut pair = OsString::from(format!("{name}="));
    pair.push(value);
    pair
}

pub fn run_host(args: &[OsString]) -> Result<()> {
    let real = agent()?;
    let priority = worker_priority();
    if in_container() {
        let probe = Command::new(portal())
            .args(["--host", "true"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if probe.is_ok_and(|status| status.success()) {
            let mut command = Command::new(portal());
            command
                .env_remove("HOST_NICENESS_CHAIN")
                .env_remove("SUPERLOOP_NICE_TARGET");
            command.args(["--host", "--watch-bus"]);
            let mut directory = OsString::from("--directory=");
            directory.push(env::current_dir().map_err(|error| error.to_string())?);
            command.arg(directory);
            for name in ["CODEX_HOME", "HOME", "TMPDIR", "TERM", "COLUMNS", "LINES"] {
                if let Some(value) = env::var_os(name).filter(|value| !value.is_empty()) {
                    let mut pair = OsString::from("--env=");
                    pair.push(env_pair(name, &value));
                    command.arg(pair);
                }
            }
            if let Some(marker) = priority.0 {
                command.arg(format!("--env=HOST_NICENESS_CHAIN={marker}"));
            }
            if let Some(target) = priority.1 {
                command.arg(format!("--env=SUPERLOOP_NICE_TARGET={target}"));
            }
            let script = format!(
                "{}exec \"$@\"\n",
                superloop_cli_common::host_priority::CONTAINER_PRIORITY_SHELL
            );
            command
                .args(["/bin/bash", "-c", &script, "--"])
                .arg(real)
                .args(args);
            return replace(command);
        }
    }
    let mut command = Command::new(real);
    command.args(args);
    replace(command)
}

pub fn run_toolbox(args: &[OsString]) -> Result<()> {
    let toolbox = required("CLAUDE_TOOLBOX")?;
    let config = required("CLAUDE_CONFIG_DIR")?;
    let temporary = match env::var_os("TMPDIR").filter(|value| !value.is_empty()) {
        Some(path) => path,
        None => home()?.join(".cache/tmp").into(),
    };
    let priority = worker_priority();
    let mut command = if in_container() {
        let mut command = Command::new(portal());
        command.args(["--host", "toolbox"]);
        command
    } else {
        Command::new("toolbox")
    };
    command
        .env_remove("HOST_NICENESS_CHAIN")
        .env_remove("SUPERLOOP_NICE_TARGET")
        .env_remove("CLAUDE_CONFIG_DIR");
    command
        .args(["run", "-c"])
        .arg(toolbox)
        .arg("env")
        .arg(env_pair("CLAUDE_CONFIG_DIR", &config))
        .arg(env_pair("TMPDIR", &temporary));
    if let Some(marker) = priority.0 {
        command.arg(env_pair("HOST_NICENESS_CHAIN", OsStr::new(&marker)));
    }
    if let Some(target) = priority.1 {
        command.arg(format!("SUPERLOOP_NICE_TARGET={target}"));
    }
    let script = format!(
        "{}exec \"$@\"\n",
        superloop_cli_common::host_priority::CONTAINER_PRIORITY_SHELL
    );
    command
        .args(["/bin/bash", "-c", &script, "--", "claude"])
        .args(args);
    replace(command)
}

pub fn create() -> Result<()> {
    let started = std::time::Instant::now();
    let requested_pids_limit = requested_pids_limit()?;
    let home = home()?;
    let image = env::var("SUPERLOOP_RUNTIME_IMAGE")
        .unwrap_or_else(|_| "registry.fedoraproject.org/fedora-toolbox:44".into());
    if image.is_empty() {
        return Err("SUPERLOOP_RUNTIME_IMAGE is empty".into());
    }
    let uid = Uid::current().as_raw().to_string();
    let gid = Gid::current().as_raw().to_string();
    let account = User::from_uid(Uid::current())
        .map_err(|error| error.to_string())?
        .ok_or("calling uid has no account entry")?
        .name;
    let mut identity = String::new();
    for byte in Sha256::digest(
        json!({"schema":1,"image":image,"uid":uid,"gid":gid,"home":home,"prepare":PREPARE})
            .to_string()
            .as_bytes(),
    ) {
        write!(&mut identity, "{byte:02x}").map_err(|error| error.to_string())?;
    }
    let exists = captured(engine_args(&["container", "exists", CONTAINER])?)?;
    match exists.status.code() {
        Some(0) => {
            let bytes = checked(engine_args(&[
                "inspect",
                "--format",
                "{{json .Config.Labels}}",
                CONTAINER,
            ])?)?;
            let labels: Value = serde_json::from_slice(&bytes)
                .map_err(|error| format!("container labels: {error}"))?;
            if labels[LABEL] != identity {
                return Err(
                    "existing runtime container differs from the requested configuration".into(),
                );
            }
            // A stopped adopted container must be started before an engine
            // update; this does not restart an already running lane.
            ensure_started()?;
            let current_limit = checked(engine_args(&[
                "inspect",
                "--format",
                "{{.HostConfig.PidsLimit}}",
                CONTAINER,
            ])?)?;
            let current_limit = std::str::from_utf8(&current_limit)
                .map_err(|error| format!("container pids limit: {error}"))?
                .trim()
                .parse::<i64>()
                .map_err(|error| format!("container pids limit: {error}"))?;
            if current_limit > 0 && current_limit.cast_unsigned() < requested_pids_limit {
                checked(engine_args(&[
                    "update",
                    "--pids-limit",
                    &requested_pids_limit.to_string(),
                    CONTAINER,
                ])?)?;
            }
        }
        Some(1) => {
            create_container(&home, &image, &uid, &identity, requested_pids_limit)?;
            ensure_started()?;
        }
        _ => {
            return Err(format!(
                "container existence query exited {}",
                exists.status
            ));
        }
    }
    let pids_limit = match probe_pids() {
        Ok(Pids {
            limit: Some(limit), ..
        }) => limit.to_string(),
        Ok(Pids { limit: None, .. }) => String::from("max"),
        Err(_) => String::from("unknown"),
    };
    let ready = captured(engine_args(&[
        "exec", "-u", "root", CONTAINER, "cat", READY,
    ])?)?;
    if ready.status.success() && ready.stdout == format!("{identity}\n").as_bytes() {
        report_ready(started, &identity, "existing-ready-record", &pids_limit)?;
        return Ok(());
    }
    if !ready.status.success() && ready.status.code() != Some(1) {
        return Err(format!("runtime readiness query exited {}", ready.status));
    }
    let mut prepare = engine_args(&[
        "exec", "-u", "root", CONTAINER, "/bin/sh", "-c", PREPARE, "--", &uid, &account,
    ])?;
    prepare.arg(home).arg(&identity);
    checked(prepare)?;
    let evidence = checked(engine_args(&[
        "exec", "-u", "root", CONTAINER, "cat", READY,
    ])?)?;
    if evidence != format!("{identity}\n").as_bytes() {
        return Err("runtime readiness record differs after preparation".into());
    }
    report_ready(started, &identity, "prepared-ready-record", &pids_limit)?;
    Ok(())
}

fn requested_pids_limit() -> Result<u64> {
    let Some(value) = env::var_os("SUPERLOOP_RUNTIME_PIDS_LIMIT") else {
        return Ok(DEFAULT_PIDS_LIMIT);
    };
    let value = value
        .to_str()
        .ok_or("SUPERLOOP_RUNTIME_PIDS_LIMIT must be a positive decimal integer")?
        .parse::<u64>()
        .map_err(|error| format!("SUPERLOOP_RUNTIME_PIDS_LIMIT: {error}"))?;
    if value < LAUNCH_PIDS_HEADROOM || value > i64::MAX as u64 {
        return Err(format!(
            "SUPERLOOP_RUNTIME_PIDS_LIMIT must be at least {LAUNCH_PIDS_HEADROOM} and at most i64::MAX; lower limits leave fewer than {LAUNCH_PIDS_HEADROOM} places and refuse every launch"
        ));
    }
    Ok(value)
}

fn create_container(
    home: &std::path::Path,
    image: &str,
    uid: &str,
    identity: &str,
    pids_limit: u64,
) -> Result<()> {
    let mut command = engine_args(&[
        "create",
        "--name",
        CONTAINER,
        "--hostname",
        CONTAINER,
        "--userns=keep-id",
        "--privileged",
        "--security-opt",
        "label=disable",
        "--security-opt",
        "unmask=all",
        "--network",
        "host",
        "--pid",
        "host",
        "--ipc",
        "host",
        "--no-hosts=false",
        "--pids-limit",
    ])?;
    command.arg(pids_limit.to_string()).arg("--label");
    command.arg(format!("{LABEL}={identity}"));
    let mut mount = home.as_os_str().to_owned();
    mount.push(":");
    mount.push(home);
    command
        .arg("-v")
        .arg(mount)
        .arg("-v")
        .arg(format!("/run/user/{uid}:/run/user/{uid}"))
        .args(["--tmpfs", "/tmp:rw,nosuid,nodev,mode=1777,size=16g", "-e"])
        .arg(env_pair("HOME", home.as_os_str()))
        .arg("-e")
        .arg(env_pair("TMPDIR", home.join(".cache/tmp").as_os_str()))
        .args([
            "-e",
            &format!("XDG_RUNTIME_DIR=/run/user/{uid}"),
            "--entrypoint",
            "/bin/sh",
            image,
            "-c",
            "exec sleep infinity",
        ]);
    checked(command)?;
    Ok(())
}

fn report_ready(
    started: std::time::Instant,
    identity: &str,
    evidence: &str,
    pids_limit: &str,
) -> Result<()> {
    writeln!(io::stdout().lock(), "RUNTIME-READY container={CONTAINER} wall={:.3}s readiness={READY} identity={identity} evidence={evidence} pids_limit={pids_limit}", started.elapsed().as_secs_f64())
        .map_err(|error| format!("runtime readiness publication: {error}"))
}
