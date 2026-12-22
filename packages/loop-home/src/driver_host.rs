//! Owner-side entry into the durable worker driver.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use superloop_cli_common::driver_arguments;

use crate::driver_launch::{DriverBackend, select_host_driver_backend};
use crate::registry::{Registry, RunsRootMatchError};
use crate::{LoopError, load_registry, registry_path};

const USAGE: &str = "driver-host requires LOOP --backend codex|claude|agy [--host-settings ABSOLUTE_PATH] -- ARGS...";

struct Request<'a> {
    loop_name: &'a str,
    backend: DriverBackend,
    host_settings: Option<&'a Path>,
    arguments: &'a [OsString],
}

fn parse(arguments: &[OsString]) -> Result<Request<'_>, LoopError> {
    let Some((loop_name, rest)) = arguments.split_first() else {
        return Err(LoopError::refusal(USAGE));
    };
    let loop_name = loop_name
        .to_str()
        .ok_or_else(|| LoopError::refusal(USAGE))?;
    crate::validate_name(loop_name)?;
    let mut backend = None;
    let mut host_settings = None;
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        if word == "--" {
            let arguments = words.as_slice();
            let Some(backend) = backend else {
                return Err(LoopError::refusal(USAGE));
            };
            if arguments.is_empty() {
                return Err(LoopError::refusal(USAGE));
            }
            return Ok(Request {
                loop_name,
                backend,
                host_settings,
                arguments,
            });
        }
        if word == "--backend" {
            if backend.is_some() {
                return Err(LoopError::refusal(
                    "session --backend is repeated before --",
                ));
            }
            let value = words
                .next()
                .and_then(|value| value.to_str())
                .ok_or_else(|| {
                    LoopError::refusal("session --backend needs codex, claude or agy before --")
                })?;
            backend = Some(DriverBackend::parse(value).map_err(|_| {
                LoopError::refusal(format!(
                    "session --backend must be codex, claude or agy, not {}",
                    value.escape_debug()
                ))
            })?);
            continue;
        }
        if word == "--host-settings" {
            if host_settings.is_some() {
                return Err(LoopError::refusal(
                    "session --host-settings is repeated before --",
                ));
            }
            let value = words.next().ok_or_else(|| {
                LoopError::refusal("session --host-settings needs an absolute owner file path")
            })?;
            let path = Path::new(value);
            if !path.is_absolute() || path.to_str().is_none() {
                return Err(LoopError::refusal(
                    "session --host-settings needs an absolute owner file path",
                ));
            }
            host_settings = Some(path);
            continue;
        }
        return Err(LoopError::refusal(USAGE));
    }
    Err(LoopError::refusal(USAGE))
}

fn available_directory(path: &Path, kind: &str, owner: Option<u32>) -> Result<(), LoopError> {
    let metadata = fs::symlink_metadata(path).map_err(|error| {
        LoopError::refusal(format!("{kind} {} is unavailable: {error}", path.display()))
    })?;
    if !metadata.is_dir()
        || owner.is_some_and(|uid| {
            metadata.uid() != uid || metadata.permissions().mode() & 0o7777 != 0o700
        })
    {
        let requirement = if owner.is_some() {
            "an owner-owned mode-0700 directory"
        } else {
            "a directory"
        };
        return Err(LoopError::refusal(format!(
            "{kind} {} must be {requirement}",
            path.display()
        )));
    }
    Ok(())
}

fn selected_executable(
    program: &Path,
    owner: u32,
    source: &str,
    settings_path: &Path,
) -> Result<(), LoopError> {
    crate::workers_settings::owner_executable(program, owner).map_err(|error| {
        LoopError::refusal(format!(
            "{source} {}: {}",
            crate::driver_launch::one_line_path(settings_path),
            error.message()
        ))
    })
}

fn validate_driver_start(selected: &[String], settings_path: &Path) -> Result<(), LoopError> {
    if selected.get(1).map(String::as_str) != Some("driver")
        || selected.get(2).map(String::as_str) != Some("start")
        || selected.get(3).map(String::as_str) != Some("--backend")
    {
        return Err(LoopError::refusal(format!(
            "loop settings {} need driver_argv in the consolidated driver start form",
            settings_path.display()
        )));
    }
    Ok(())
}

pub(crate) fn private_claude_vector_form(words: &[String], entered: &Path) -> bool {
    let expected_client = entered.join(".local/lib/claude-pinned/2.1.355/claude");
    let socat_dir = words
        .get(1)
        .and_then(|word| word.strip_prefix("PATH="))
        .and_then(|path| path.strip_suffix(":/usr/bin:/bin"))
        .map(Path::new);
    let expected_socat_parent = entered.join(".local/lib/sandbox-pinned");
    words.len() == 5
        && words[0] == "/usr/bin/env"
        && words[2]
            == "CLAUDE_PIN_SHA256=74c5538dddbdbacc701f55ada9b49f5b28790929678fcefe7e2e0c0331e48eb2"
        && words[3]
            == "SOCAT_PIN_SHA256=e29926706abe1df3580a466eeb3712fdab2c5d77419051ca3166ec724d0c8764"
        && words[4] == expected_client.to_string_lossy()
        && socat_dir.is_some_and(|path| {
            path.parent() == Some(expected_socat_parent.as_path())
                && path.file_name().is_some_and(|name| name == "socat-1.8.1.1")
        })
}

fn validate_private_claude_vector(
    words: &[String],
    home: &Path,
    entered: &Path,
    owner: u32,
    settings_path: &Path,
) -> Result<(), LoopError> {
    if !private_claude_vector_form(words, entered) {
        return Err(LoopError::refusal(format!(
            "claude-custody-vector: {} must name the pinned Claude client and socat PATH",
            settings_path.display()
        )));
    }
    selected_executable(
        &home.join(".local/lib/claude-pinned/2.1.355/claude"),
        owner,
        "pinned Claude client",
        settings_path,
    )?;
    selected_executable(
        &home.join(".local/lib/sandbox-pinned/socat-1.8.1.1/socat"),
        owner,
        "pinned socat",
        settings_path,
    )
}

fn verify_effective_root(
    request: &Request<'_>,
    caller_home: &Path,
    registry: &Registry,
    root: &Path,
    selected: &[String],
) -> Result<(), LoopError> {
    let effective = selected[5..]
        .iter()
        .map(OsString::from)
        .chain(request.arguments.iter().cloned())
        .collect::<Vec<_>>();
    let selected_root =
        driver_arguments::selected_runs_root(Some(root), &effective).ok_or_else(|| {
            LoopError::refusal("session arguments after -- need an absolute effective runs root")
        })?;
    if selected_root != root {
        return Err(LoopError::refusal(format!(
            "session continuation run directory is outside loop settings runs_root {}",
            root.display()
        )));
    }
    match registry.matching_runs_root(caller_home, &selected_root) {
        Ok(name) if name == request.loop_name => Ok(()),
        Ok(name) => Err(LoopError::refusal(format!(
            "registry row {name} owns runs_root {}; session named {}",
            selected_root.display(),
            request.loop_name
        ))),
        Err(RunsRootMatchError::Missing) => Err(LoopError::refusal(format!(
            "registry has no loop for runs_root {}",
            selected_root.display()
        ))),
        Err(RunsRootMatchError::Ambiguous) => Err(LoopError::refusal(format!(
            "registry has multiple loops for runs_root {}",
            selected_root.display()
        ))),
    }
}

fn private_claude_state(
    request: &Request<'_>,
    caller_home: &Path,
    driver: &str,
    words: &[String],
    entered: &Path,
) -> Result<bool, LoopError> {
    if request.backend != DriverBackend::Claude || !private_claude_vector_form(words, entered) {
        return Ok(false);
    }
    let entry = std::env::current_exe()
        .map_err(|error| LoopError::runtime(format!("Claude entry path: {error}")))?;
    let state = Command::new(&entry)
        .args([
            "driver-credential",
            request.loop_name,
            "--driver-bin",
            driver,
            "--request",
            "state",
        ])
        .env("HOME", caller_home)
        .output()
        .map_err(|error| LoopError::runtime(format!("Claude custody state: {error}")))?;
    if !state.status.success() {
        return Err(LoopError::refusal(
            "claude-custody-state: private source state could not be checked",
        ));
    }
    let report: serde_json::Value = serde_json::from_slice(&state.stdout)
        .map_err(|_| LoopError::refusal("claude-custody-state: invalid entry report"))?;
    match report["state"].as_str() {
        Some("private") => Ok(true),
        Some("legacy") => Ok(false),
        _ => Err(LoopError::refusal("claude-custody-state: unknown state")),
    }
}

#[allow(clippy::too_many_lines)]
fn prepare(request: &Request<'_>, caller_home: &Path) -> Result<Command, LoopError> {
    if std::env::var_os("LANE_RUN_DIR").is_some()
        || std::env::var_os("LANE_BOXED_RUNTIME").is_some()
    {
        return Err(LoopError::refusal(
            "driver-host is the host form; remove LANE_RUN_DIR and LANE_BOXED_RUNTIME from this session",
        ));
    }
    let registry_file = registry_path(
        std::env::var_os("ENTER_LOOP_REGISTRY").as_deref(),
        caller_home,
    );
    let registry = load_registry(&registry_file)?;
    let record = registry.row(request.loop_name, caller_home)?;
    let settings = crate::workers_settings::read_host_execution_settings(
        caller_home,
        &record,
        registry.runs_root(request.loop_name),
        request.backend.name(),
        request.host_settings,
    )?;
    let root = settings.runs_root.as_deref().ok_or_else(|| {
        LoopError::refusal(format!(
            "loop settings {} need runs_root for driver-host",
            settings.path.display()
        ))
    })?;
    if std::env::var_os("LANE_RUNS_ROOT")
        .as_ref()
        .is_some_and(|inherited| Path::new(inherited) != root)
    {
        return Err(LoopError::refusal(format!(
            "session LANE_RUNS_ROOT differs from loop settings {}",
            settings.path.display()
        )));
    }
    let selected = select_host_driver_backend(&settings.driver_argv, request.backend)?;
    validate_driver_start(&selected, &settings.path)?;
    verify_effective_root(request, caller_home, &registry, root, &selected)?;
    let owner = nix::unistd::Uid::effective().as_raw();
    let driver = Path::new(&selected[0]);
    selected_executable(
        driver,
        owner,
        "driver_argv from loop settings",
        &settings.path,
    )?;
    let backend = Path::new(&settings.backend_argv[request.backend.name()][0]);
    selected_executable(
        backend,
        owner,
        &format!(
            "backend_argv.{} from owner host settings",
            request.backend.name()
        ),
        settings
            .host_settings_path
            .as_deref()
            .unwrap_or(&settings.path),
    )?;
    let private_claude = private_claude_state(
        request,
        caller_home,
        &selected[0],
        &settings.backend_argv[request.backend.name()],
        &record.home.join("private"),
    )?;
    if private_claude {
        validate_private_claude_vector(
            &settings.backend_argv["claude"],
            caller_home,
            &record.home.join("private"),
            owner,
            settings
                .host_settings_path
                .as_deref()
                .unwrap_or(&settings.path),
        )?;
    }
    let vendor_home = caller_home
        .join(".config/loops")
        .join(request.loop_name)
        .join(request.backend.name());
    if !private_claude {
        available_directory(&vendor_home, "owner vendor home", Some(owner))?;
    }
    let temporary =
        std::env::var_os("TMPDIR").map_or_else(|| caller_home.join(".cache/tmp"), PathBuf::from);
    if !temporary.is_absolute() {
        return Err(LoopError::refusal(format!(
            "session TMPDIR must be absolute: {}",
            temporary.display()
        )));
    }
    available_directory(&temporary, "session TMPDIR", None)?;
    let mut command = Command::new(driver);
    command.args(&selected[1..]).args(request.arguments);
    command.env_remove("LANE_DRIVER_ARGV");
    command.env_remove("LANE_BACKEND_ARGV");
    command.env_remove("LANE_SETTINGS_EVIDENCE");
    for assignment in settings.environment() {
        let (key, value) = assignment.split_once('=').ok_or_else(|| {
            LoopError::runtime("entry settings transport has no assignment boundary")
        })?;
        command.env(key, value);
    }
    command.env("LANE_RUNS_ROOT", root);
    command.env("TMPDIR", temporary);
    if private_claude {
        command.env("LANE_CLAUDE_CUSTODY", "private");
        command.env("LANE_CLAUDE_LOOP", request.loop_name);
        command.env(
            "LANE_CLAUDE_ENTRY",
            std::env::current_exe()
                .map_err(|error| LoopError::runtime(format!("Claude entry path: {error}")))?,
        );
    } else {
        command.env_remove("LANE_CLAUDE_CUSTODY");
        command.env_remove("LANE_CLAUDE_LOOP");
        command.env_remove("LANE_CLAUDE_ENTRY");
    }
    command
        .env_remove("CODEX_HOME")
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("AGY_HOME");
    match request.backend {
        DriverBackend::Codex => command.env("CODEX_HOME", vendor_home),
        DriverBackend::Claude if private_claude => command.env_remove("CLAUDE_CONFIG_DIR"),
        DriverBackend::Claude => command.env("CLAUDE_CONFIG_DIR", vendor_home),
        DriverBackend::Agy => command.env("AGY_HOME", vendor_home),
    };
    Ok(command)
}

/// Dispatch an owner-side host worker without entering the loop identity.
pub fn entry<E: io::Write>(
    arguments: &[OsString],
    error: &mut E,
    priority: &mut impl FnMut(&str, &mut E) -> Option<String>,
) -> u8 {
    let result = parse(arguments).and_then(|request| {
        let caller_home = crate::app::caller_home(std::env::var_os("HOME").as_deref())?;
        prepare(&request, &caller_home).map(|command| (request.loop_name, command))
    });
    let (loop_name, mut command) = match result {
        Ok(prepared) => prepared,
        Err(failure) => {
            let _written = writeln!(error, "{}", failure.message());
            return failure.status();
        }
    };
    if let Some(marker) = priority(loop_name, error) {
        command.env("HOST_NICENESS_CHAIN", marker);
    } else {
        command.env_remove("HOST_NICENESS_CHAIN");
    }
    let failure = command.exec();
    let _written = writeln!(
        error,
        "driver-host could not execute {}: {failure}",
        command.get_program().to_string_lossy()
    );
    1
}
