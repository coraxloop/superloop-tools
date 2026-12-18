#![doc = include_str!("README.md")]

mod home;

use std::ffi::OsString;
use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub use lane_lifecycle::Backend;
pub use lane_lifecycle::{
    Config, LaneResult, TerminalResult, UsageError, fallback_report, fallback_result,
    internal_diagnostic, publication_diagnostic, publish, read_prompt, runtime_diagnostic,
    usage_diagnostic,
};
use lane_lifecycle::{last_complete_line, validate_resume};

/// A host Antigravity CLI step using the common durable lifecycle.
#[derive(Clone, Debug, Default)]
pub struct AgyBackend {
    home: Option<PathBuf>,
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

fn pure_authority(source: &Path, destination: &Path) -> Result<(), String> {
    match fs::symlink_metadata(destination) {
        Ok(metadata) if metadata.is_file() => fs::remove_file(destination)
            .map_err(|error| format!("{}: {error}", destination.display()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Ok(_) | Err(_) => return Err(format!("{} is not a regular file", destination.display())),
    }
    match fs::symlink_metadata(source) {
        Ok(metadata) if metadata.is_file() => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!(
                "source {} is absent in AGY_HOME/.gemini/antigravity-cli",
                source
                    .file_name()
                    .and_then(std::ffi::OsStr::to_str)
                    .unwrap_or("authority")
            ));
        }
        Ok(_) | Err(_) => return Err(format!("source {} is not a regular file", source.display())),
    }
    if fs::copy(source, destination).is_err()
        || fs::set_permissions(destination, Permissions::from_mode(0o400)).is_err()
    {
        let _ignored = fs::remove_file(destination);
        return Err(format!(
            "could not copy {} into pure home",
            source.display()
        ));
    }
    Ok(())
}

fn isolated_environment(command: &mut Command, selected: &Path) {
    command
        .env("HOME", selected)
        .env("XDG_CONFIG_HOME", selected.join(".config"))
        .env("XDG_DATA_HOME", selected.join(".local/share"))
        .env("XDG_STATE_HOME", selected.join(".local/state"))
        .env("XDG_CACHE_HOME", selected.join(".cache"))
        .env("BROWSER", "/usr/bin/false")
        .env("SUPERLOOP_HEADLESS_LANE", "1");
    for (name, _) in std::env::vars_os() {
        if name.as_encoded_bytes().starts_with(b"ANTIGRAVITY_") {
            command.env_remove(name);
        }
    }
}

fn auth_status(selected: &Path, cwd: &Path) -> Result<(), String> {
    const REFUSAL: &str =
        "agy-auth-absent: agy login --status reported not signed in for selected home";
    let mut command = lane_lifecycle::execution_settings::command("agy")?;
    command
        .args(["login", "--status"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    isolated_environment(&mut command, selected);
    let mut child = command.spawn().map_err(|_| REFUSAL.to_owned())?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return status
                    .success()
                    .then_some(())
                    .ok_or_else(|| REFUSAL.to_owned());
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            Ok(None) | Err(_) => {
                let group = nix::unistd::Pid::from_raw(child.id().cast_signed());
                let _ignored = nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL);
                let _ignored = child.kill();
                let _ignored = child.wait();
                return Err(REFUSAL.to_owned());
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
        let selected = if config.pure() {
            run_dir.join("agy-pure-home")
        } else {
            home.clone()
        };
        let session_settings = run_dir.join("agy-session-settings.json");
        lane_lifecycle::atomic_write(&session_settings, b"{}\n")
            .map_err(|error| format!("agy session settings: {error}"))?;
        auth_status(&selected, config.workdir())?;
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
        isolated_environment(&mut command, &selected);
        match (config.pure(), config.sandbox().to_str()) {
            (true, _) | (false, Some("read-only")) => {
                command.args(["--mode", "plan", "--sandbox"]);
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
        if !config.pure() && config.sandbox().to_str() != Some("read-only") {
            return None;
        }
        for line in events.split(|byte| *byte == b'\n') {
            let Some(value) = event(line, "init") else {
                continue;
            };
            let init = &value["init"];
            if init["permission_mode"].as_str() == Some("always-proceed") {
                return Some("agy-unexpected-permission-mode: pure or read-only run initialized always-proceed".into());
            }
            if let Some(expanded) = init.get("expanded_commands") {
                let expected = expanded.as_array().is_some_and(|commands| {
                    commands.iter().all(|command| {
                        command.as_object().is_some()
                            && command["name"] == "plan"
                            && command["type"] == "system"
                    })
                });
                if !expected {
                    return Some("agy-unexpected-command-expansion: unexpected expanded_commands on read-only/pure agy step".into());
                }
            }
        }
        None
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
            let source = home.join(".gemini/antigravity-cli");
            for name in ["jetski_state.pbtxt", "installation_id"] {
                pure_authority(&source.join(name), &cli.join(name))?;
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
    let backend = AgyBackend { home: Some(home) };
    let mut config = lane_lifecycle::parse_args(arguments).map_err(AgyUsageError::Shared)?;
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
        let source = directory.path().join("source");
        let destination = directory.path().join("copy");
        fs::write(&source, b"synthetic-auth").expect("source");
        super::pure_authority(&source, &destination).expect("pure copy");
        let metadata = fs::symlink_metadata(&destination).expect("copy metadata");
        assert!(metadata.is_file());
        assert_ne!(
            metadata.ino(),
            fs::metadata(&source).expect("source metadata").ino()
        );
        assert_eq!(metadata.permissions().mode() & 0o777, 0o400);
        assert_eq!(fs::read(&destination).expect("copy"), b"synthetic-auth");
        fs::remove_file(&source).expect("remove source");
        assert!(super::pure_authority(&source, &destination).is_err());
        assert!(!destination.exists());
        symlink(directory.path().join("elsewhere"), &source).expect("linked source");
        assert!(super::pure_authority(&source, &destination).is_err());
        fs::remove_file(&source).expect("remove linked source");
        fs::write(&source, b"synthetic-auth").expect("restore source");
        symlink(&source, &destination).expect("linked destination");
        assert!(super::pure_authority(&source, &destination).is_err());
    }

    /// # Panics
    /// Panics if a read-only Agy init accepts an unexpected permission or command expansion.
    /// ´claim:superlooplane:agy-read-only-init-policy-refuses-unexpected-expansion´
    /// ´test:unit:agy-read-only-init-policy-refuses-unexpected-expansion´
    #[test]
    fn agy_read_only_init_policy_refuses_unexpected_expansion() {
        let backend = AgyBackend::default();
        let directory = tempfile::tempdir().expect("synthetic resume directory");
        let resume = directory.path().to_str().expect("UTF-8 resume directory");
        for arguments in [
            vec![
                "-r",
                "session",
                "-d",
                resume,
                "-s",
                "read-only",
                "-t60",
                "synthetic",
            ],
            vec!["-r", "session", "-d", resume, "-P", "-t60", "synthetic"],
        ] {
            let config = lane_lifecycle::parse_args(arguments).expect("synthetic configuration");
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
                    b"{\"event\":\"init\",\"init\":{\"expanded_commands\":[{\"name\":\"plan\",\"type\":\"system\"}]}}\n"
                ),
                None
            );
            assert!(
                backend
                    .stream_policy_refusal(
                        &config,
                        b"{\"event\":\"init\",\"init\":{\"expanded_commands\":[{\"name\":\"compact\",\"type\":\"system\"}]}}\n"
                    )
                    .expect("unexpected command")
                    .starts_with("agy-unexpected-command-expansion:")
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
        }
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
