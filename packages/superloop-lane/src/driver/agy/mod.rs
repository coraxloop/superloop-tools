#![doc = include_str!("README.md")]

mod home;

use std::ffi::OsString;
use std::fs::{self, Permissions};
use std::io::Read as _;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use nix::fcntl::{FcntlArg, OFlag, OpenHow, ResolveFlag, fcntl, openat2};
use nix::sys::stat::Mode;
use serde_json::{Value, json};

pub use lane_lifecycle::Backend;
pub use lane_lifecycle::{
    Config, LaneResult, TerminalResult, UsageError, fallback_report, fallback_result,
    internal_diagnostic, publication_diagnostic, publish, read_prompt, runtime_diagnostic,
    usage_diagnostic,
};
use lane_lifecycle::{last_complete_line, validate_resume};

/// A host Antigravity CLI step using the common durable lifecycle.
#[derive(Debug, Default)]
pub struct AgyBackend {
    home: Option<PathBuf>,
    cleanup: Mutex<Vec<PathBuf>>,
}

const PURE_AUTHORITY: [&str; 5] = [
    "jetski_state.pbtxt",
    "installation_id",
    "antigravity-oauth-token",
    "antigravity-oauth-token-unified",
    "antigravity-oauth-token-unified-session",
];
const MAX_PURE_AUTHORITY_BYTES: u64 = 1_048_576;

fn clean_pure_credentials_and_runtime(run_dir: &Path) {
    let cli = run_dir.join("agy-pure-home/.gemini/antigravity-cli");
    for name in PURE_AUTHORITY {
        let path = cli.join(name);
        if let Ok(metadata) = fs::symlink_metadata(&path) {
            let _ignored = if metadata.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
        }
    }
    for name in ["agy-runtime", "agy-tmp"] {
        let _ignored = fs::remove_dir_all(run_dir.join(name));
    }
}

impl Drop for AgyBackend {
    fn drop(&mut self) {
        if let Ok(paths) = self.cleanup.get_mut() {
            for path in paths.iter().rev() {
                clean_pure_credentials_and_runtime(path);
            }
        }
    }
}

/// Shared usage failures and host-home refusals.
#[derive(Debug)]
pub enum AgyUsageError {
    /// Shared argument or resume validation.
    Shared(UsageError),
    /// Home selection failed before the run was allocated.
    Home(String, u64),
}

impl AgyUsageError {
    #[must_use]
    pub const fn budget(&self) -> u64 {
        match self {
            Self::Shared(error) => error.budget(),
            Self::Home(_, budget) => *budget,
        }
    }

    #[must_use]
    pub fn refusal_diagnostic(&self, backend: &str) -> Option<Vec<u8>> {
        match self {
            Self::Shared(error) => error.refusal_diagnostic(backend),
            Self::Home(error, _) => Some(format!("{backend}: {error}\n").into_bytes()),
        }
    }
}

fn event(line: &[u8], kind: &str) -> Option<Value> {
    let value: Value = serde_json::from_slice(line).ok()?;
    (value.get("event")?.as_str()? == kind).then_some(value)
}

fn pure_directory(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir(path).map_err(|error| format!("{}: {error}", path.display()))
        }
        Ok(_) | Err(_) => Err(format!("{} is not a regular directory", path.display())),
    }?;
    fs::set_permissions(path, Permissions::from_mode(0o700))
        .map_err(|error| format!("{}: {error}", path.display()))
}

fn authority_directory(home: &Path) -> Result<OwnedFd, String> {
    let root = nix::fcntl::open(
        home,
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::empty(),
    )
    .map_err(|error| format!("AGY_HOME (symlink or inaccessible): {error}"))?;
    let how = OpenHow::new()
        .flags(OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
        .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS);
    let gemini = openat2(&root, ".gemini", how)
        .map_err(|error| format!("AGY_HOME/.gemini (symlink or inaccessible): {error}"))?;
    openat2(&gemini, "antigravity-cli", how).map_err(|error| {
        format!("AGY_HOME/.gemini/antigravity-cli (symlink or inaccessible): {error}")
    })
}

fn pure_authority(
    source_dir: &OwnedFd,
    name: &str,
    destination: &Path,
    required: bool,
) -> Result<(), String> {
    match fs::symlink_metadata(destination) {
        Ok(metadata) if metadata.is_file() => fs::remove_file(destination)
            .map_err(|error| format!("{}: {error}", destination.display()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) | Err(_) => return Err(format!("{} is not a regular file", destination.display())),
    }
    let how = OpenHow::new()
        .flags(OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK)
        .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS);
    let fd = match openat2(source_dir, name, how) {
        Ok(fd) => fd,
        Err(nix::errno::Errno::ENOENT) if !required => return Ok(()),
        Err(nix::errno::Errno::ENOENT) => {
            return Err(format!(
                "source {name} is absent in AGY_HOME/.gemini/antigravity-cli"
            ));
        }
        Err(nix::errno::Errno::ELOOP) => {
            return Err(format!("source {name} is a symlink or traverses a symlink"));
        }
        Err(error) => return Err(format!("source {name} is not a regular file: {error}")),
    };
    let source = fs::File::from(fd);
    if !source
        .metadata()
        .map_err(|error| format!("source {name}: {error}"))?
        .is_file()
    {
        return Err(format!("source {name} is not a regular file"));
    }
    let copied = (|| -> Result<u64, std::io::Error> {
        let mut target = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o400)
            .open(destination)?;
        let copied = std::io::copy(&mut source.take(MAX_PURE_AUTHORITY_BYTES + 1), &mut target)?;
        target.set_permissions(Permissions::from_mode(0o400))?;
        Ok(copied)
    })();
    if !matches!(copied, Ok(count) if count <= MAX_PURE_AUTHORITY_BYTES) {
        let _ignored = fs::remove_file(destination);
        return Err(format!(
            "could not copy {name} into pure home within {MAX_PURE_AUTHORITY_BYTES} bytes"
        ));
    }
    Ok(())
}

fn isolated_environment(
    command: &mut Command,
    selected: &Path,
    run_dir: &Path,
) -> Result<(), String> {
    let runtime = run_dir.join("agy-runtime");
    let tmp = run_dir.join("agy-tmp");
    pure_directory(&runtime)?;
    pure_directory(&tmp)?;
    command.env_clear();
    for (name, value) in std::env::vars_os() {
        if matches!(
            name.to_str(),
            Some("PATH" | "LANG" | "TERM" | "TZ" | "SUPERLOOP_NICE_TARGET" | "HOST_NICENESS_CHAIN")
        ) || name.as_encoded_bytes().starts_with(b"LC_")
        {
            command.env(name, value);
        }
    }
    command
        .env("HOME", selected)
        .env("XDG_CONFIG_HOME", selected.join(".config"))
        .env("XDG_DATA_HOME", selected.join(".local/share"))
        .env("XDG_STATE_HOME", selected.join(".local/state"))
        .env("XDG_CACHE_HOME", selected.join(".cache"))
        .env("XDG_RUNTIME_DIR", runtime)
        .env("TMPDIR", tmp)
        .env("BROWSER", "/usr/bin/false")
        .env("SUPERLOOP_HEADLESS_LANE", "1");
    Ok(())
}

fn auth_status(selected: &Path, cwd: &Path, run_dir: &Path) -> Result<(), String> {
    const REFUSAL: &str =
        "agy-auth-absent: agy login --status reported not signed in for selected home";
    let source = authority_directory(selected)
        .map_err(|_| "agy-auth-absent: no file-backed sign-in".to_owned())?;
    let how = OpenHow::new()
        .flags(OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK)
        .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS);
    if !PURE_AUTHORITY[2..].iter().any(|name| {
        openat2(&source, *name, how)
            .ok()
            .and_then(|fd| fs::File::from(fd).metadata().ok())
            .is_some_and(|metadata| metadata.is_file())
    }) {
        return Err("agy-auth-absent: no file-backed sign-in".to_owned());
    }
    let mut command = lane_lifecycle::execution_settings::command("agy")?;
    command
        .args(["login", "--status"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .process_group(0);
    isolated_environment(&mut command, selected, run_dir)?;
    let mut child = command
        .spawn()
        .map_err(|error| format!("agy-auth-preflight-spawn: {error}"))?;
    let mut stderr = child
        .stderr
        .take()
        .ok_or("agy-auth-preflight-spawn: stderr pipe absent")?;
    let flags = fcntl(&stderr, FcntlArg::F_GETFL).map_err(|error| error.to_string())?;
    fcntl(
        &stderr,
        FcntlArg::F_SETFL(OFlag::from_bits_truncate(flags) | OFlag::O_NONBLOCK),
    )
    .map_err(|error| error.to_string())?;
    let mut tail = Vec::new();
    let mut chunk = [0_u8; 8192];
    let mut drain = |tail: &mut Vec<u8>| {
        loop {
            match stderr.read(&mut chunk) {
                Ok(0) => break,
                Ok(count) => {
                    tail.extend_from_slice(&chunk[..count]);
                    if tail.len() > 4096 {
                        tail.drain(..tail.len() - 4096);
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        drain(&mut tail);
        match child.try_wait() {
            Ok(Some(status)) => {
                drain(&mut tail);
                if status.success() {
                    return Ok(());
                }
                let detail = String::from_utf8_lossy(&tail).escape_debug().to_string();
                return Err(format!("{REFUSAL}: truncated/last 4096 bytes: {detail}"));
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            Ok(None) | Err(_) => {
                let group = nix::unistd::Pid::from_raw(child.id().cast_signed());
                let _ignored = nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL);
                let _ignored = child.kill();
                let _ignored = child.wait();
                return Err("agy-auth-absent: agy login --status timed out after 5s".to_owned());
            }
        }
    }
}

impl Backend for AgyBackend {
    fn refusal_token(&self, reason: &str) -> Option<String> {
        let (code, _) = reason.split_once(':')?;
        let slug = code.strip_prefix("agy-")?;
        (!slug.is_empty()
            && slug
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'))
        .then(|| code.to_owned())
    }
    fn name(&self) -> &'static str {
        "agy-lane"
    }

    fn program(&self) -> Option<OsString> {
        lane_lifecycle::execution_settings::command("agy")
            .ok()
            .map(|command| command.get_program().to_owned())
    }

    fn execution_evidence(&self) -> Result<Option<Value>, String> {
        lane_lifecycle::execution_settings::evidence("agy").map(Some)
    }

    fn command(&self, config: &Config, run_dir: &Path) -> Result<Command, String> {
        let home = self.home.as_ref().ok_or("agy-home-unregistered-loop")?;
        self.cleanup
            .lock()
            .map_err(|error| error.to_string())?
            .push(run_dir.to_path_buf());
        if !config.pure() {
            clean_pure_credentials_and_runtime(run_dir);
        }
        let selected = if config.pure() {
            run_dir.join("agy-pure-home")
        } else {
            home.clone()
        };
        let session_settings = run_dir.join("agy-session-settings.json");
        lane_lifecycle::atomic_write(&session_settings, b"{}\n")
            .map_err(|error| format!("agy session settings: {error}"))?;
        auth_status(&selected, config.workdir(), run_dir)?;
        let mut command = lane_lifecycle::execution_settings::command("agy")?;
        command
            .args([
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--settings",
            ])
            .arg(&session_settings)
            .current_dir(config.workdir());
        isolated_environment(&mut command, &selected, run_dir)?;
        match (config.pure(), config.sandbox().to_str()) {
            (true, _) => {
                command.args(["--mode", "plan", "--sandbox", "--disable-slash-commands"]);
            }
            (false, Some("workspace-write")) => {
                command.args([
                    "--mode",
                    "accept-edits",
                    "--sandbox",
                    "--disable-slash-commands",
                ]);
            }
            (false, Some("danger-full-access")) => {
                command.args([
                    "--mode",
                    "auto",
                    "--dangerously-skip-permissions",
                    "--disable-slash-commands",
                ]);
            }
            _ => return Err("sandbox is unsupported or not UTF-8".into()),
        }
        if let Some(model) = config.model() {
            command.arg("--model").arg(model);
        }
        if let Some(effort) = config.effort() {
            command.arg("--effort").arg(effort);
        }
        if let Some(session) = config.session() {
            command.arg("-r").arg(session);
        }
        Ok(command)
    }

    fn child_input(
        &self,
        _config: &Config,
        run_dir: &Path,
        default_input: &Path,
    ) -> Result<PathBuf, String> {
        let bytes = fs::read(default_input).map_err(|error| format!("agy input: {error}"))?;
        let prompt = std::str::from_utf8(&bytes).map_err(|_| "agy prompt is not UTF-8")?;
        let mut envelope =
            serde_json::to_vec(&json!({"event":"user","message":{"content":prompt}}))
                .map_err(|error| format!("agy input encoding: {error}"))?;
        envelope.push(b'\n');
        let path = run_dir.join(".agy-input.jsonl");
        lane_lifecycle::atomic_write(&path, &envelope)
            .map_err(|error| format!("agy input publication: {error}"))?;
        Ok(path)
    }

    fn thread_id(&self, events: &[u8]) -> Option<String> {
        events.split(|byte| *byte == b'\n').find_map(|line| {
            event(line, "init")?
                .get("conversation_id")?
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        })
    }

    fn last_message(&self, events: &[u8]) -> Option<Vec<u8>> {
        let mut result = None;
        let mut latest_step = None;
        let mut deltas = String::new();
        for line in events.split(|byte| *byte == b'\n') {
            if event(line, "init").is_some() {
                result = None;
                latest_step = None;
                deltas.clear();
            }
            if let Some(value) = event(line, "result")
                && let Some(response) = value["result"]["response"]
                    .as_str()
                    .filter(|text| !text.is_empty())
            {
                result = Some(response.as_bytes().to_vec());
            }
            if let Some(value) = event(line, "step_update") {
                let update = &value["step_update"];
                if update["step_type"] != "agent_response" {
                    continue;
                }
                let Some(step) = update["step_index"].as_u64() else {
                    continue;
                };
                let Some(delta) = update["text_delta"].as_str() else {
                    continue;
                };
                if latest_step.is_some_and(|latest| step < latest) {
                    continue;
                }
                if latest_step != Some(step) {
                    latest_step = Some(step);
                    deltas.clear();
                }
                deltas.push_str(delta);
            }
        }
        result.or_else(|| (!deltas.is_empty()).then(|| deltas.into_bytes()))
    }

    fn terminal_result(&self, events: &[u8]) -> Option<TerminalResult> {
        let value = event(last_complete_line(events)?, "result")?;
        let result = &value["result"];
        let status = result["status"].as_str()?;
        let duration_ms = result["duration_seconds"]
            .as_f64()
            .and_then(|seconds| std::time::Duration::try_from_secs_f64(seconds).ok())
            .and_then(|duration| u64::try_from(duration.as_millis()).ok());
        Some(TerminalResult::new(status != "SUCCESS", duration_ms))
    }

    fn stream_policy_refusal(&self, config: &Config, events: &[u8]) -> Option<String> {
        if !config.pure() {
            return None;
        }
        let mut seen = false;
        for line in events.split(|byte| *byte == b'\n') {
            let Some(value) = event(line, "init") else {
                continue;
            };
            seen = true;
            let init = &value["init"];
            if !matches!(
                init["permission_mode"].as_str(),
                Some("plan" | "request-review")
            ) {
                return Some("agy-unexpected-permission-mode: pure run initialized outside plan or request-review".into());
            }
        }
        (!seen).then(|| "agy-unexpected-permission-mode: pure run has no init event".into())
    }

    fn rate_limit_rejection(&self, _events: &[u8]) -> Option<lane_lifecycle::RateLimitRejection> {
        None
    }

    fn rate_limit_state(&self, _events: &[u8]) -> Option<lane_lifecycle::RateLimitState> {
        None
    }

    fn config_dir(&self) -> Option<PathBuf> {
        self.home.clone()
    }

    fn lock_file(&self) -> &'static str {
        crate::driver::monitor_lock::AGY_LOCK_FILE
    }

    fn configure_pure(&self, config: &mut Config, run_dir: &Path) -> Result<(), Option<String>> {
        let prepare = || -> Result<PathBuf, String> {
            let home = self
                .home
                .as_ref()
                .ok_or_else(|| "AGY_HOME is absent".to_string())?;
            let pure = run_dir.join("agy-pure-home");
            self.cleanup
                .lock()
                .map_err(|error| error.to_string())?
                .push(run_dir.to_path_buf());
            clean_pure_credentials_and_runtime(run_dir);
            pure_directory(&pure)?;
            let gemini = pure.join(".gemini");
            pure_directory(&gemini)?;
            for root in [&pure, &gemini] {
                for name in ["GEMINI.md", "AGENTS.md", "CLAUDE.md"] {
                    match fs::symlink_metadata(root.join(name)) {
                        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                        Ok(_) | Err(_) => return Err(format!("{name} is present in pure home")),
                    }
                }
            }
            let cli = gemini.join("antigravity-cli");
            pure_directory(&cli)?;
            lane_lifecycle::atomic_write(&cli.join("settings.json"), b"{}\n")
                .map_err(|error| format!("pure settings: {error}"))?;
            let source = authority_directory(home)?;
            for name in ["jetski_state.pbtxt", "installation_id"] {
                pure_authority(&source, name, &cli.join(name), true)?;
            }
            for name in [
                "antigravity-oauth-token",
                "antigravity-oauth-token-unified",
                "antigravity-oauth-token-unified-session",
            ] {
                pure_authority(&source, name, &cli.join(name), false)?;
            }
            let cwd = run_dir.join("cwd");
            fs::create_dir_all(&cwd).map_err(|error| format!("pure cwd: {error}"))?;
            if fs::read_dir(&cwd)
                .map_err(|error| format!("pure cwd: {error}"))?
                .next()
                .is_some()
            {
                return Err("pure cwd is not empty".into());
            }
            Ok(cwd)
        };
        let cwd =
            prepare().map_err(|reason| Some(format!("agy-pure-custody-incomplete: {reason}")))?;
        config.force_pure_workdir(cwd);
        Ok(())
    }
}

/// Parse a host Agy invocation and validate the durable resume boundary.
///
/// # Errors
/// Returns a classed usage error for invalid arguments or resume state.
pub fn parse_args<I, A>(arguments: I) -> Result<(Config, AgyBackend), AgyUsageError>
where
    I: IntoIterator<Item = A>,
    A: Into<OsString>,
{
    let arguments = arguments
        .into_iter()
        .map(Into::into)
        .collect::<Vec<OsString>>();
    let budget = superloop_cli_common::driver_arguments::option_value(&arguments, b't')
        .and_then(|value| value.to_str()?.parse().ok())
        .unwrap_or(0);
    let home = home::resolve(&arguments).map_err(|error| AgyUsageError::Home(error, budget))?;
    let backend = AgyBackend {
        home: Some(home),
        cleanup: Mutex::default(),
    };
    let mut config = lane_lifecycle::parse_args(arguments).map_err(AgyUsageError::Shared)?;
    if !config.pure() && config.sandbox().to_str() == Some("read-only") {
        return Err(AgyUsageError::Home(
            "agy-read-only-unavailable: non-pure read-only steps are unavailable".into(),
            budget,
        ));
    }
    validate_resume(&backend, &mut config).map_err(AgyUsageError::Shared)?;
    Ok((config, backend))
}

/// Execute one Agy lane step and settle its durable marker.
#[must_use]
pub fn execute(backend: &AgyBackend, config: &Config, prompt: &[u8]) -> LaneResult {
    lane_lifecycle::execute(backend, config, prompt)
}

mod entry;

pub(super) use entry::main as command;

#[cfg(test)]
mod tests {
    use super::{AgyBackend, Backend as _, TerminalResult};

    /// # Panics
    /// Panics if a non-Agy or malformed reason receives a durable refusal token.
    /// ´claim:superlooplane:agy-refusal-tokens-stay-scoped-to-classed-codes´
    /// ´test:unit:agy-refusal-tokens-stay-scoped-to-classed-codes´
    #[test]
    fn agy_refusal_tokens_stay_scoped_to_classed_codes() {
        let backend = AgyBackend::default();
        assert_eq!(
            backend.refusal_token("agy-auth-absent: absent"),
            Some("agy-auth-absent".into())
        );
        for reason in [
            "claude-auth-absent: no",
            "agy-: empty",
            "agy-BAD: no",
            "agy-auth-absent",
        ] {
            assert_eq!(backend.refusal_token(reason), None);
        }
    }

    /// # Panics
    /// Panics if pure authority is linked, writable, or retained after its source disappears.
    /// ´claim:superlooplane:agy-pure-authority-is-a-read-only-copy´
    /// ´test:unit:agy-pure-authority-is-a-read-only-copy´
    #[test]
    fn agy_pure_authority_is_a_read_only_copy() {
        use std::fs;
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};

        let directory = tempfile::tempdir().expect("synthetic root");
        let cli = directory.path().join(".gemini/antigravity-cli");
        fs::create_dir_all(&cli).expect("synthetic authority directory");
        let source = cli.join("source");
        let destination = directory.path().join("copy");
        fs::write(&source, b"synthetic-auth").expect("source");
        let source_dir = super::authority_directory(directory.path()).expect("authority directory");
        super::pure_authority(&source_dir, "source", &destination, true).expect("pure copy");
        let metadata = fs::symlink_metadata(&destination).expect("copy metadata");
        assert!(metadata.is_file());
        assert_ne!(
            metadata.ino(),
            fs::metadata(&source).expect("source metadata").ino()
        );
        assert_eq!(metadata.permissions().mode() & 0o777, 0o400);
        assert_eq!(fs::read(&destination).expect("copy"), b"synthetic-auth");
        fs::remove_file(&source).expect("remove source");
        assert!(super::pure_authority(&source_dir, "source", &destination, true).is_err());
        assert!(!destination.exists());
        let valid = directory.path().join("valid-source");
        fs::write(&valid, b"synthetic-auth").expect("valid symlink target");
        symlink(&valid, &source).expect("linked source");
        let refusal = super::pure_authority(&source_dir, "source", &destination, true)
            .expect_err("linked source refusal");
        assert!(refusal.contains("source"));
        assert!(!refusal.contains("is absent"));
        fs::remove_file(&source).expect("remove linked source");
        fs::write(&source, b"synthetic-auth").expect("restore source");
        symlink(&source, &destination).expect("linked destination");
        assert!(super::pure_authority(&source_dir, "source", &destination, true).is_err());
        fs::remove_file(&destination).expect("remove linked destination");
        fs::remove_file(&source).expect("remove source");
        nix::unistd::mkfifo(
            &source,
            nix::sys::stat::Mode::S_IRUSR | nix::sys::stat::Mode::S_IWUSR,
        )
        .expect("fifo");
        assert!(super::pure_authority(&source_dir, "source", &destination, true).is_err());
        fs::remove_file(&source).expect("remove fifo");
        fs::create_dir(&source).expect("directory source");
        assert!(super::pure_authority(&source_dir, "source", &destination, true).is_err());
        fs::remove_dir(&source).expect("remove directory");
        fs::write(
            &source,
            vec![
                b'x';
                usize::try_from(super::MAX_PURE_AUTHORITY_BYTES + 1).expect("bounded fixture")
            ],
        )
        .expect("large source");
        assert!(super::pure_authority(&source_dir, "source", &destination, true).is_err());
        assert!(!destination.exists());
    }

    /// # Panics
    /// Panics if a pure Agy init accepts an unexpected permission mode.
    /// ´claim:superlooplane:agy-pure-init-policy-requires-review-or-plan-mode´
    /// ´test:unit:agy-pure-init-policy-requires-review-or-plan-mode´
    #[test]
    fn agy_pure_init_policy_requires_review_or_plan_mode() {
        let backend = AgyBackend::default();
        let directory = tempfile::tempdir().expect("synthetic resume directory");
        let resume = directory.path().to_str().expect("UTF-8 resume directory");
        let config = lane_lifecycle::parse_args(vec![
            "-r",
            "session",
            "-d",
            resume,
            "-P",
            "-t60",
            "synthetic",
        ])
        .expect("synthetic configuration");
        assert_eq!(
            backend.stream_policy_refusal(
                &config,
                b"{\"event\":\"init\",\"init\":{\"permission_mode\":\"request-review\"}}\n"
            ),
            None
        );
        assert_eq!(
            backend.stream_policy_refusal(
                &config,
                b"{\"event\":\"init\",\"init\":{\"permission_mode\":\"plan\"}}\n"
            ),
            None
        );
        assert!(
            backend
                .stream_policy_refusal(
                    &config,
                    b"{\"event\":\"init\",\"init\":{\"permission_mode\":\"always-proceed\"}}\n"
                )
                .expect("unexpected permission")
                .starts_with("agy-unexpected-permission-mode:")
        );
        assert!(backend.stream_policy_refusal(&config, b"").is_some());
        assert!(
            backend
                .stream_policy_refusal(&config, b"{\"event\":\"init\",\"init\":{}}\n")
                .is_some()
        );
    }

    /// # Panics
    /// Panics if measured event shapes lose their selected thread, response or terminal meaning.
    /// ´test:unit:stream-reader-uses-result-and-latest-response-step´
    #[test]
    fn stream_reader_uses_result_and_latest_response_step() {
        let backend = AgyBackend::default();
        let events = b"{\"event\":\"init\",\"conversation_id\":\"session-1\"}\n{\"event\":\"step_update\",\"step_update\":{\"step_index\":1,\"step_type\":\"agent_response\",\"text_delta\":\"old\"}}\n{\"event\":\"step_update\",\"step_update\":{\"step_index\":2,\"step_type\":\"agent_response\",\"text_delta\":\"new\"}}\n{\"event\":\"step_update\",\"step_update\":{\"step_index\":2,\"step_type\":\"agent_response\",\"text_delta\":\" answer\"}}\n{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"\",\"duration_seconds\":1.25}}\n";
        assert_eq!(backend.thread_id(events).as_deref(), Some("session-1"));
        assert_eq!(backend.last_message(events), Some(b"new answer".to_vec()));
        let terminal = backend.terminal_result(events).expect("result event");
        assert!(!terminal.is_error());
        assert_eq!(terminal.duration_ms(), Some(1250));
        let mut incomplete = events.to_vec();
        incomplete.extend_from_slice(b"{\"event\":\"result\"");
        assert!(backend.terminal_result(&incomplete).is_some());
        assert!(backend.terminal_result(b"{\"event\":\"init\"}\n").is_none());
        assert!(
            backend
                .terminal_result(b"{\"event\":\"init\"}\n{\"event\":\"result\"")
                .is_none()
        );
    }

    /// # Panics
    /// Panics if a resumed attempt retains an earlier result or drops restarted deltas.
    /// ´test:unit:agy-reader-resets-result-and-deltas-on-init´
    #[test]
    fn agy_reader_resets_result_and_deltas_on_init() {
        let backend = AgyBackend::default();
        let events = b"{\"event\":\"init\",\"conversation_id\":\"first\"}\n{\"event\":\"step_update\",\"step_update\":{\"step_index\":8,\"step_type\":\"agent_response\",\"text_delta\":\"old\"}}\n{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"old result\"}}\n{\"event\":\"init\",\"conversation_id\":\"second\"}\n{\"event\":\"step_update\",\"step_update\":{\"step_index\":0,\"step_type\":\"agent_response\",\"text_delta\":\"new\"}}\n{\"event\":\"step_update\",\"step_update\":{\"step_index\":1,\"step_type\":\"agent_response\",\"text_delta\":\"answer\"}}\n{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"\"}}\n";
        assert_eq!(backend.last_message(events), Some(b"answer".to_vec()));
    }

    /// # Panics
    /// Panics if invalid Agy duration values become a measured duration.
    /// ´test:unit:agy-result-duration-refuses-negative-and-nonnumeric-values´
    #[test]
    fn agy_result_duration_refuses_negative_and_nonnumeric_values() {
        let backend = AgyBackend::default();
        for duration in ["-1", "\"NaN\""] {
            let events = format!(
                "{{\"event\":\"result\",\"result\":{{\"status\":\"SUCCESS\",\"duration_seconds\":{duration}}}}}\n"
            );
            assert_eq!(
                backend
                    .terminal_result(events.as_bytes())
                    .and_then(TerminalResult::duration_ms),
                None
            );
        }
    }
}
