#![doc = include_str!("README.md")]

mod home;
pub(crate) mod workspace;

use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use serde_json::{Value, json};

pub use lane_lifecycle::Backend;
pub use lane_lifecycle::{
    BudgetMonitor, ClockSample, Config, DEFAULT_POOL_THRESHOLD, LaneResult, MonitorDecision,
    RUNAWAY_MULTIPLIER, RateLimitRejection, RateLimitState, RateLimitWindow, STALL_WINDOW_SECONDS,
    SUSPEND_GAP_THRESHOLD_SECONDS, SuspendDetector, TerminalResult, UsageError, Verdict,
    fallback_report, fallback_result, internal_diagnostic, publication_diagnostic, publish,
    read_prompt, runtime_diagnostic, usage_diagnostic,
};
use lane_lifecycle::{
    json_strings, last_complete_line, object_value, top_level_bool_value, top_level_f64_value,
    top_level_string_value, top_level_u64_value, validate_resume,
};

/// Claude CLI command and event-stream backend.
#[derive(Debug, Default)]
pub struct ClaudeBackend {
    home: Option<PathBuf>,
    loop_name: Option<String>,
    private_home: Option<PathBuf>,
    private_custody: bool,
    workspace: Mutex<Option<workspace::WorkspaceGrant>>,
    charter_digest: Mutex<Option<String>>,
}

pub(crate) const SESSION_SETTINGS: &str = "{\"syncClaudeAiPlugins\":false,\"disableClaudeAiConnectors\":true,\"sandbox\":{\"enabled\":true,\"failIfUnavailable\":true}}\n";
pub(crate) const PRIVATE_SETTINGS: &str = "{\"syncClaudeAiPlugins\":false,\"disableClaudeAiConnectors\":true,\"sandbox\":{\"enabled\":true,\"failIfUnavailable\":true,\"allowUnsandboxedCommands\":false,\"filesystem\":{\"denyRead\":[\"~/lanes/claude\"]}},\"permissions\":{\"deny\":[\"Read(~/lanes/claude)\",\"Read(~/lanes/claude/**)\",\"Edit(~/lanes/claude)\",\"Edit(~/lanes/claude/**)\",\"Write(~/lanes/claude)\",\"Write(~/lanes/claude/**)\"]}}\n";

pub(crate) fn private_settings(destination: &Path) -> Result<String, String> {
    let mut settings: Value = serde_json::from_str(PRIVATE_SETTINGS)
        .map_err(|error| format!("invalid private settings template: {error}"))?;
    let denies = settings["permissions"]["deny"]
        .as_array_mut()
        .ok_or("private settings deny list absent")?;
    for path in [
        destination.join("session-settings.json"),
        destination.join(".claude/settings.json"),
    ] {
        let path = path.to_str().ok_or("private settings path is not UTF-8")?;
        for tool in ["Edit", "Write"] {
            denies.push(Value::String(format!("{tool}(/{path})")));
        }
    }
    serde_json::to_string(&settings)
        .map_err(|error| format!("private settings serialization: {error}"))
}

impl ClaudeBackend {
    fn private_execution_home(&self, config: &Config, run_dir: &Path) -> Result<PathBuf, String> {
        let entry = std::env::var_os("LANE_CLAUDE_ENTRY")
            .map(PathBuf::from)
            .ok_or("claude-custody-entry-absent")?;
        let loop_name = self
            .loop_name
            .as_deref()
            .ok_or("claude-custody-loop-absent")?;
        let run = run_dir
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or("claude-custody-run-invalid")?;
        let purpose = if config.pure() { "pure" } else { "ordinary" };
        let evidence = lane_lifecycle::execution_settings::evidence("claude")?;
        let driver = evidence["settings"]["driver_argv"][0]
            .as_str()
            .ok_or("claude-custody-driver-absent")?;
        let result = Command::new(&entry)
            .arg("driver-credential")
            .arg(loop_name)
            .arg("--driver-bin")
            .arg(driver)
            .arg("--request")
            .arg("publish")
            .arg("--run")
            .arg(run)
            .arg("--run-dir")
            .arg(run_dir)
            .arg("--purpose")
            .arg(purpose)
            .arg("--budget")
            .arg(config.budget().to_string())
            .output()
            .map_err(|error| format!("claude-custody-publish: {error}"))?;
        if !result.status.success() {
            return Err(format!("claude-custody-publish: refusal={}", result.status));
        }
        let report: Value = serde_json::from_slice(&result.stdout)
            .map_err(|_| "claude-custody-publish: invalid entry report")?;
        let path = report["home"]
            .as_str()
            .map(PathBuf::from)
            .ok_or("claude-custody-publish: home is absent")?;
        let expected = self
            .private_home
            .as_ref()
            .ok_or("claude-custody-home-absent")?
            .join("lanes/claude-execution")
            .join(format!("{purpose}-{run}"));
        if path != expected {
            return Err("claude-custody-publish: destination differs from run binding".into());
        }
        let digest = report["charter_sha256"]
            .as_str()
            .filter(|value| value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .ok_or("claude-custody-publish: charter digest is absent")?;
        *self
            .charter_digest
            .lock()
            .map_err(|_| "claude-custody-charter-observation: poisoned lock")? =
            Some(digest.to_owned());
        Ok(path)
    }
}

fn entered_vendor_command(
    vendor: &Command,
    entry: &Path,
    loop_name: &str,
    cwd: &Path,
    home: &Path,
) -> Command {
    let mut wrapped = Command::new(entry);
    wrapped
        .args([
            "enter",
            loop_name,
            "--",
            "/usr/bin/sh",
            "-c",
            "cd \"$1\" || exit 2; client=$2; socat=$3; shift 3; client_hash=$(/usr/bin/sha256sum \"$client\") || exit 2; socat_hash=$(/usr/bin/sha256sum \"$socat\") || exit 2; if [ \"${client_hash%% *}\" != 74c5538dddbdbacc701f55ada9b49f5b28790929678fcefe7e2e0c0331e48eb2 ] || [ \"${socat_hash%% *}\" != e29926706abe1df3580a466eeb3712fdab2c5d77419051ca3166ec724d0c8764 ]; then printf 'claude-custody-pin-digest: bound program changed\\n' >&2; exit 2; fi; exec \"$@\"",
            "sh",
        ])
        .arg(cwd)
        .arg(home.join(".local/lib/claude-pinned/2.1.355/claude"))
        .arg(home.join(".local/lib/sandbox-pinned/socat-1.8.1.1/socat"))
        .arg("/usr/bin/env");
    for (name, value) in vendor.get_envs() {
        if let Some(value) = value {
            let mut assignment = name.to_os_string();
            assignment.push("=");
            assignment.push(value);
            wrapped.arg(assignment);
        }
    }
    wrapped.arg(vendor.get_program()).args(vendor.get_args());
    wrapped.current_dir("/");
    wrapped
}

/// A shared argument refusal or a Claude home-selection refusal.
#[derive(Debug)]
pub enum ClaudeUsageError {
    /// Shared lifecycle argument or resume validation.
    Shared(UsageError),
    /// Home selection failed before spawning or allocating a run.
    Home(String, u64),
}

impl ClaudeUsageError {
    /// Reporting budget retained on refusal.
    #[must_use]
    pub const fn budget(&self) -> u64 {
        match self {
            Self::Shared(error) => error.budget(),
            Self::Home(_, budget) => *budget,
        }
    }

    /// Named diagnostic suitable for the driver's stderr.
    #[must_use]
    pub fn refusal_diagnostic(&self, backend: &str) -> Option<Vec<u8>> {
        match self {
            Self::Shared(error) => error.refusal_diagnostic(backend),
            Self::Home(error, _) => Some(format!("{backend}: {error}\n").into_bytes()),
        }
    }
}

impl Backend for ClaudeBackend {
    fn isolate_process_group(&self) -> bool {
        self.private_custody
    }

    fn hard_budget(&self) -> bool {
        self.private_custody
    }
    fn step_released(&self, run_dir: &Path) {
        let held = self
            .workspace
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Some(held) = held
            && let Err(error) = held.release()
        {
            let _written = lane_lifecycle::atomic_write(
                &run_dir.join("claude-workspace-cleanup-error.txt"),
                error.as_bytes(),
            );
        }
    }

    fn name(&self) -> &'static str {
        "claude-lane"
    }

    fn refusal_token(&self, reason: &str) -> Option<String> {
        let (code, _) = reason.split_once(':')?;
        matches!(
            code,
            "claude-charter-source"
                | "claude-charter-link"
                | "claude-home-path"
                | "claude-home-owner-mode"
                | "claude-home-locked"
                | "claude-workspace-grant"
        )
        .then(|| code.to_owned())
    }

    fn program(&self) -> Option<OsString> {
        lane_lifecycle::execution_settings::command("claude")
            .ok()
            .map(|command| command.get_program().to_owned())
    }

    fn execution_evidence(&self) -> Result<Option<serde_json::Value>, String> {
        lane_lifecycle::execution_settings::evidence("claude").map(Some)
    }

    #[allow(clippy::too_many_lines)]
    fn command(&self, config: &Config, run_dir: &Path) -> Result<Command, String> {
        if !self.private_custody && !config.pure() && std::env::var_os("LANE_RUN_DIR").is_none() {
            let home = self.home.as_deref().ok_or("claude-home-absent")?;
            crate::signin_home::prepare_claude_charter(home)?;
        }
        if self.private_custody && !config.pure() {
            let owner_home = crate::caller_home().map_err(|error| error.to_string())?;
            let loop_name = self
                .loop_name
                .as_deref()
                .ok_or("claude-custody-loop-absent")?;
            let mut held = self
                .workspace
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if held.is_none() {
                *held = Some(workspace::WorkspaceGrant::begin(
                    &owner_home,
                    loop_name,
                    config.workdir(),
                )?);
            }
        }
        let private_home = if self.private_custody {
            Some(self.private_execution_home(config, run_dir)?)
        } else {
            None
        };
        let session_settings = private_home.as_ref().map_or_else(
            || run_dir.join("claude-session-settings.json"),
            |home| home.join("session-settings.json"),
        );
        if private_home.is_none() {
            lane_lifecycle::atomic_write(&session_settings, SESSION_SETTINGS.as_bytes())
                .map_err(|error| format!("session settings: {error}"))?;
        }
        let mut command = lane_lifecycle::execution_settings::command("claude")?;
        command
            .args([
                "-p",
                "--output-format",
                "stream-json",
                "--verbose",
                "--strict-mcp-config",
                "--settings",
            ])
            .arg(&session_settings)
            .current_dir(config.workdir())
            .env("ENABLE_CLAUDEAI_MCP_SERVERS", "false")
            .env(
                "CLAUDE_CONFIG_DIR",
                private_home
                    .as_ref()
                    .map(|home| home.join(".claude"))
                    .or_else(|| self.home.clone())
                    .ok_or("claude-home-unregistered-loop")?,
            );
        if config.pure() {
            command.args([
                "--tools",
                "",
                "--setting-sources",
                "",
                "--permission-mode",
                "plan",
            ]);
        } else {
            if self.private_custody {
                command.args(["--setting-sources", "user"]);
            }
            match config.sandbox().to_str().ok_or("sandbox is not UTF-8")? {
                "read-only" => {
                    command.args(["--permission-mode", "plan"]);
                }
                "workspace-write" => {
                    command.args(["--permission-mode", "acceptEdits"]);
                }
                "danger-full-access" => {
                    command.args([
                        "--permission-mode",
                        "bypassPermissions",
                        "--dangerously-skip-permissions",
                    ]);
                }
                _ => return Err("sandbox is unsupported".into()),
            }
        }
        if let Some(model) = config.model() {
            command.arg("--model").arg(model);
        }
        if let Some(effort) = config.effort() {
            command.arg("--effort").arg(effort);
        }
        if let Some(session) = config.session() {
            command.arg("--resume").arg(session);
        }
        for (name, _value) in std::env::vars_os() {
            if name == "CLAUDECODE" || name.as_encoded_bytes().starts_with(b"CLAUDE_CODE_") {
                command.env_remove(name);
            }
        }
        if config.pure() && !self.private_custody {
            let home = std::env::var_os("HOME")
                .map(PathBuf::from)
                .ok_or("HOME is absent")?;
            command.env("CLAUDE_CONFIG_DIR", home.join(".claude-pure"));
        }
        if self.private_custody {
            let entry = std::env::var_os("LANE_CLAUDE_ENTRY")
                .map(PathBuf::from)
                .ok_or("claude-custody-entry-absent")?;
            let loop_name = self
                .loop_name
                .as_deref()
                .ok_or("claude-custody-loop-absent")?;
            Ok(entered_vendor_command(
                &command,
                &entry,
                loop_name,
                config.workdir(),
                self.private_home
                    .as_deref()
                    .ok_or("claude-custody-home-absent")?,
            ))
        } else {
            Ok(command)
        }
    }

    fn thread_id(&self, events: &[u8]) -> Option<String> {
        events.split(|byte| *byte == b'\n').find_map(|line| {
            (top_level_string_value(line, "type").as_deref() == Some("system")
                && top_level_string_value(line, "subtype").as_deref() == Some("init"))
            .then(|| top_level_string_value(line, "session_id"))
            .flatten()
        })
    }

    fn last_message(&self, events: &[u8]) -> Option<Vec<u8>> {
        let mut result = None;
        let mut assistant = None;
        for line in events.split(|byte| *byte == b'\n') {
            match top_level_string_value(line, "type").as_deref() {
                Some("result") => result = Some(top_level_string_value(line, "result")),
                Some("assistant") => {
                    if let Some(strings) = json_strings(line) {
                        for block in strings.windows(4) {
                            if block[0] == "type"
                                && block[1] == "text"
                                && block[2] == "text"
                                && !block[3].is_empty()
                            {
                                assistant = Some(block[3].as_bytes().to_vec());
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        result
            .flatten()
            .filter(|message| !message.is_empty())
            .map(String::into_bytes)
            .or(assistant)
    }

    fn session_start_evidence(&self, events: &[u8]) -> Option<Value> {
        let init = events.split(|byte| *byte == b'\n').find_map(|line| {
            let event: Value = serde_json::from_slice(line).ok()?;
            (event["type"] == "system" && event["subtype"] == "init").then_some(event)
        });
        let Some(init) = init else {
            return Some(json!({"state": "unmeasured", "reason": "start-record-absent"}));
        };
        let names = |field: &str| -> Option<Vec<String>> {
            init.get(field)?
                .as_array()?
                .iter()
                .map(|item| {
                    item.as_str()
                        .or_else(|| item.get("name").and_then(Value::as_str))
                        .map(str::to_owned)
                })
                .collect()
        };
        let plugins = names("plugins");
        let mcp_servers = names("mcp_servers");
        let skills = names("skills");
        let state = if plugins.is_some() && mcp_servers.is_some() {
            "measured"
        } else {
            "partial"
        };
        Some(
            json!({"state": state, "plugins": plugins, "mcp_servers": mcp_servers, "skills": skills}),
        )
    }

    fn terminal_result(&self, events: &[u8]) -> Option<TerminalResult> {
        let line = last_complete_line(events)?;
        if top_level_string_value(line, "type").as_deref() != Some("result") {
            return None;
        }
        Some(TerminalResult::new(
            top_level_bool_value(line, "is_error")?,
            top_level_u64_value(line, "duration_ms"),
        ))
    }

    /// The last refusal in the region, so this reader and the pool-state
    /// reader describe the same moment: the one the step ended on. An earlier
    /// refusal in the same region has already been superseded, and its reset
    /// time would send the next dispatch back before the window it names.
    fn rate_limit_rejection(&self, events: &[u8]) -> Option<RateLimitRejection> {
        events
            .split(|byte| *byte == b'\n')
            .filter_map(decode_rate_limit_line)
            .rfind(RateLimitState::rejected)
            .and_then(RateLimitRejection::from_state)
    }

    fn rate_limit_state(&self, events: &[u8]) -> Option<RateLimitState> {
        events
            .split(|byte| *byte == b'\n')
            .filter_map(decode_rate_limit_line)
            .next_back()
    }

    fn config_dir(&self) -> Option<PathBuf> {
        self.home.clone()
    }

    fn charter_path(&self) -> Option<PathBuf> {
        self.config_dir().map(|home| home.join("CLAUDE.md"))
    }

    fn charter_path_for_run(&self, config: &Config, run_dir: &Path) -> Option<PathBuf> {
        if !self.private_custody {
            return self.charter_path();
        }
        let run = run_dir.file_name()?.to_str()?;
        let purpose = if config.pure() { "pure" } else { "ordinary" };
        Some(
            self.private_home
                .as_ref()?
                .join("lanes/claude-execution")
                .join(format!("{purpose}-{run}"))
                .join(".claude/CLAUDE.md"),
        )
    }

    fn charter_digest_for_run(&self) -> Option<String> {
        self.charter_digest.lock().ok()?.clone()
    }

    fn backend_version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn lock_file(&self) -> &'static str {
        crate::driver::monitor_lock::CLAUDE_LOCK_FILE
    }

    fn configure_pure(&self, config: &mut Config, run_dir: &Path) -> Result<(), Option<String>> {
        if self.private_custody {
            let run = run_dir.file_name().ok_or(None)?;
            let home = self.private_home.as_ref().ok_or(None)?;
            config.force_pure_workdir(
                home.join("lanes/claude-execution")
                    .join(format!("pure-{}", run.to_string_lossy()))
                    .join("cwd"),
            );
            return Ok(());
        }
        let home = std::env::var_os("HOME").map(PathBuf::from).ok_or(None)?;
        let pure_home = home.join(".claude-pure");
        fs::create_dir_all(&pure_home).map_err(|_error| None)?;
        if pure_home.join("CLAUDE.md").exists() {
            return Err(None);
        }
        let credentials = pure_home.join(".credentials.json");
        if fs::symlink_metadata(&credentials).is_err() {
            let source_home = self.home.as_ref().ok_or(None)?;
            symlink(source_home.join(".credentials.json"), &credentials).map_err(|_error| None)?;
        }
        let settings = pure_home.join("settings.json");
        if !settings.exists() {
            lane_lifecycle::atomic_write(&settings, SESSION_SETTINGS.as_bytes())
                .map_err(|_error| None)?;
        }
        if !settings.is_file() {
            return Err(None);
        }
        let cwd = run_dir.join("cwd");
        fs::create_dir_all(&cwd).map_err(|_error| None)?;
        if fs::read_dir(&cwd).map_err(|_error| None)?.next().is_some() {
            return Err(None);
        }
        config.force_pure_workdir(cwd);
        Ok(())
    }
}

/// Decode one `rate_limit_event` line's nested pool state.
///
/// `rate_limit_info` is a nested object, so its members are read through that
/// object's own span rather than from the line as a whole: a reader that
/// searched the whole line would answer from whichever object happened to
/// carry the key. Each window table entry keeps its own utilization and reset;
/// top-level fields supply the named window only when its entry is absent.
fn decode_rate_limit_line(line: &[u8]) -> Option<RateLimitState> {
    if top_level_string_value(line, "type").as_deref() != Some("rate_limit_event") {
        return None;
    }
    let info = object_value(line, "rate_limit_info")?;
    let status = top_level_string_value(info, "status")?;
    let named = top_level_string_value(info, "rateLimitType");
    let table = object_value(info, "unifiedWindows");
    let mut windows = Vec::new();
    for name in ["five_hour", "seven_day"] {
        if let Some(window) = table.and_then(|table| object_value(table, name)) {
            let is_named = named.as_deref() == Some(name);
            windows.push(RateLimitWindow::new(
                name.to_owned(),
                top_level_string_value(window, "status").unwrap_or_else(|| {
                    if is_named {
                        status.clone()
                    } else {
                        String::from("allowed")
                    }
                }),
                top_level_f64_value(window, "utilization").or_else(|| {
                    if is_named {
                        top_level_f64_value(info, "utilization")
                    } else {
                        None
                    }
                }),
                top_level_u64_value(window, "resetsAt").or_else(|| {
                    if is_named {
                        top_level_u64_value(info, "resetsAt")
                    } else {
                        None
                    }
                }),
            ));
        }
    }
    let named_window = named
        .as_deref()
        .and_then(|name| windows.iter().find(|window| window.name() == name));
    let utilization = named_window
        .and_then(RateLimitWindow::utilization)
        .or_else(|| top_level_f64_value(info, "utilization"));
    let resets_at = named_window
        .and_then(RateLimitWindow::resets_at)
        .or_else(|| top_level_u64_value(info, "resetsAt"));
    if let Some(name) = named.as_deref()
        && named_window.is_none()
        && table.is_some()
    {
        windows.push(RateLimitWindow::new(
            name.to_owned(),
            status.clone(),
            utilization,
            resets_at,
        ));
    }
    Some(RateLimitState::new(status, named, utilization, resets_at).with_windows(windows))
}

/// Parse a Claude lane invocation and validate any durable resume boundary.
///
/// # Errors
///
/// Returns a classed usage error for invalid arguments or resume state.
pub fn parse_args<I, A>(arguments: I) -> Result<(Config, ClaudeBackend), ClaudeUsageError>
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
    let (home, loop_name, private_home) =
        home::resolve(&arguments).map_err(|error| ClaudeUsageError::Home(error, budget))?;
    let backend = ClaudeBackend {
        home: Some(home),
        loop_name,
        private_home,
        private_custody: std::env::var_os("LANE_CLAUDE_CUSTODY").as_deref()
            == Some(std::ffi::OsStr::new("private")),
        workspace: Mutex::default(),
        charter_digest: Mutex::default(),
    };
    let mut config = lane_lifecycle::parse_args(arguments).map_err(ClaudeUsageError::Shared)?;
    validate_resume(&backend, &mut config).map_err(ClaudeUsageError::Shared)?;
    Ok((config, backend))
}

/// Execute one Claude lane step and settle its durable marker.
#[must_use]
pub fn execute(backend: &ClaudeBackend, config: &Config, prompt: &[u8]) -> LaneResult {
    lane_lifecycle::execute(backend, config, prompt)
}

#[cfg(test)]
mod tests {
    /// Panics if private settings permit an excluded command or SSH allow rule.
    /// ´test:unit:private-settings-keep-command-exclusions-closed´
    #[test]
    fn private_settings_keep_command_exclusions_closed() {
        let value: serde_json::Value =
            serde_json::from_str(super::PRIVATE_SETTINGS).expect("private settings JSON");
        assert!(value["sandbox"].get("excludedCommands").is_none());
        assert!(value["permissions"]["allow"].is_null());
    }
    use super::{Backend as _, ClaudeBackend};

    /// # Panics
    /// Panics if the fixture cannot be made or a changed bound program reaches its child.
    /// ´test:unit:entered-claude-pin-digest-refuses-a-changed-program´
    #[test]
    fn entered_claude_pin_digest_refuses_a_changed_program() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt as _;
        use std::process::Command;
        let root = tempfile::tempdir().expect("fixture root");
        let entry = root.path().join("entry");
        fs::write(&entry, b"#!/bin/sh\nshift 3\nexec \"$@\"\n").expect("entry stub");
        fs::set_permissions(&entry, fs::Permissions::from_mode(0o700)).expect("entry mode");
        let client = root.path().join(".local/lib/claude-pinned/2.1.355/claude");
        let socat = root
            .path()
            .join(".local/lib/sandbox-pinned/socat-1.8.1.1/socat");
        for path in [&client, &socat] {
            fs::create_dir_all(path.parent().expect("pin parent")).expect("pin directory");
            fs::write(path, b"changed pin").expect("pin stub");
        }
        let vendor = Command::new("/usr/bin/true");
        let output =
            super::entered_vendor_command(&vendor, &entry, "alpha", root.path(), root.path())
                .output()
                .expect("entered stub");
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("claude-custody-pin-digest"));
    }

    const SESSION: &str = "22222222-2222-4222-8222-222222222222";

    /// The event a refused dispatch writes, as one transcript carried it.
    const REJECTED_EVENT: &str = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1789820400,"rateLimitType":"five_hour","overageStatus":"rejected","overageDisabledReason":"org_level_disabled","isUsingOverage":false,"unifiedWindows":{"five_hour":{"utilization":1,"resetsAt":1789820400},"seven_day":{"utilization":0.28,"resetsAt":1790301600}}},"uuid":"33333333-3333-4333-8333-333333333333","session_id":"22222222-2222-4222-8222-222222222222"}"#;

    /// A second refusal in the same region, whose window resets later.
    const LATER_REJECTED_EVENT: &str = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected","resetsAt":1789838400,"rateLimitType":"five_hour","overageStatus":"rejected","overageDisabledReason":"org_level_disabled","isUsingOverage":false,"unifiedWindows":{"five_hour":{"utilization":1,"resetsAt":1789838400},"seven_day":{"utilization":0.31,"resetsAt":1790301600}}},"uuid":"44444444-4444-4444-8444-444444444444","session_id":"22222222-2222-4222-8222-222222222222"}"#;

    /// The same event when the window is merely close to its limit.
    const WARNING_EVENT: &str = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","surpassedThreshold":0.9,"resetsAt":1789820400,"rateLimitType":"five_hour","overageStatus":"rejected","overageDisabledReason":"org_level_disabled","isUsingOverage":false,"unifiedWindows":{"five_hour":{"utilization":0.97,"resetsAt":1789820400},"seven_day":{"utilization":0.28,"resetsAt":1790301600}}},"uuid":"33333333-3333-4333-8333-333333333333","session_id":"22222222-2222-4222-8222-222222222222"}"#;

    /// Recorded Claude CLI event, 2026-12-10; unrelated fields omitted.
    const RECORDED_SEVEN_DAY_BOTH: &str = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","resetsAt":1796932800,"rateLimitType":"seven_day","utilization":0.85,"unifiedWindows":{"five_hour":{"utilization":0.9,"resetsAt":1796904000,"status":"allowed"},"seven_day":{"utilization":0.85,"resetsAt":1796932800,"status":"allowed_warning"}}}}"#;

    /// Recorded Claude CLI event, 2026-12-10; unrelated fields omitted.
    const RECORDED_FIVE_HOUR_BOTH: &str = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","resetsAt":1796904000,"rateLimitType":"five_hour","utilization":0.9,"unifiedWindows":{"five_hour":{"utilization":0.9,"resetsAt":1796904000,"status":"allowed_warning"},"seven_day":{"utilization":0.85,"resetsAt":1796932800,"status":"allowed_warning"}}}}"#;

    /// Recorded Claude CLI event, 2026-12-10; unrelated fields omitted.
    const RECORDED_SEVEN_DAY_ONLY: &str = r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","resetsAt":1797465600,"rateLimitType":"seven_day","unifiedWindows":{"seven_day":{"utilization":0.01,"resetsAt":1797465600,"status":"allowed"}}}}"#;

    /// ´test:unit:recorded-seven-day-event-keeps-both-window-pairs´
    #[test]
    fn recorded_seven_day_event_keeps_both_window_pairs() {
        let state =
            super::decode_rate_limit_line(RECORDED_SEVEN_DAY_BOTH.as_bytes()).expect("state");
        assert_eq!(state.rate_limit_type(), Some("seven_day"));
        assert_eq!(state.utilization(), Some(0.85));
        assert_eq!(state.resets_at(), Some(1_796_932_800));
        assert_eq!(state.windows().len(), 2);
        assert_eq!(state.windows()[0].name(), "five_hour");
        assert_eq!(state.windows()[0].utilization(), Some(0.9));
        assert_eq!(state.windows()[0].resets_at(), Some(1_796_904_000));
        assert_eq!(state.windows()[1].name(), "seven_day");
        assert_eq!(state.windows()[1].utilization(), Some(0.85));
        assert_eq!(state.windows()[1].resets_at(), Some(1_796_932_800));
        assert!(
            state
                .refusing_window(1_796_903_900, 1_796_904_800, 0.88)
                .is_none()
        );
        assert_eq!(
            state
                .refusing_window(1_796_903_900, 1_796_904_800, 0.84)
                .expect("seven-day refusal")
                .0
                .name(),
            "seven_day"
        );
    }

    /// ´test:unit:recorded-five-hour-event-keeps-both-window-pairs´
    #[test]
    fn recorded_five_hour_event_keeps_both_window_pairs() {
        let state =
            super::decode_rate_limit_line(RECORDED_FIVE_HOUR_BOTH.as_bytes()).expect("state");
        assert_eq!(state.rate_limit_type(), Some("five_hour"));
        assert_eq!(state.utilization(), Some(0.9));
        assert_eq!(state.resets_at(), Some(1_796_904_000));
        assert_eq!(state.windows()[0].utilization(), Some(0.9));
        assert_eq!(state.windows()[0].resets_at(), Some(1_796_904_000));
        assert_eq!(state.windows()[1].utilization(), Some(0.85));
        assert_eq!(state.windows()[1].resets_at(), Some(1_796_932_800));
        assert!(
            state
                .refusing_window(1_796_903_900, 1_796_904_800, 0.95)
                .is_none()
        );
        assert_eq!(
            state
                .refusing_window(1_796_903_900, 1_796_904_800, 0.84)
                .expect("seven-day refusal")
                .0
                .name(),
            "seven_day"
        );
    }

    /// ´test:unit:recorded-seven-day-only-event-uses-its-window-table´
    #[test]
    fn recorded_seven_day_only_event_uses_its_window_table() {
        let state =
            super::decode_rate_limit_line(RECORDED_SEVEN_DAY_ONLY.as_bytes()).expect("state");
        assert_eq!(state.rate_limit_type(), Some("seven_day"));
        assert_eq!(state.utilization(), Some(0.01));
        assert_eq!(state.resets_at(), Some(1_797_465_600));
        assert_eq!(state.windows().len(), 1);
        assert_eq!(state.windows()[0].name(), "seven_day");
        assert_eq!(state.windows()[0].utilization(), Some(0.01));
        assert_eq!(state.windows()[0].resets_at(), Some(1_797_465_600));
        assert!(
            state
                .refusing_window(1_796_904_800, 1_796_905_000, 0.95)
                .is_none()
        );
    }

    /// ´claim:claudelane:thread-identity-comes-only-from-the-first-system-init-line´
    /// ´test:unit:captured-init-line-yields-session-id´
    #[test]
    fn captured_init_line_yields_session_id() {
        let line = br#"{"type":"system","subtype":"init","cwd":"/x","session_id":"22222222-2222-4222-8222-222222222222","tools":[],"mcp_servers":[],"model":"claude-haiku-4-5-20251001","permissionMode":"auto"}"#;
        assert_eq!(
            ClaudeBackend::default().thread_id(line).as_deref(),
            Some(SESSION)
        );
    }

    /// ´claim:claudelane:result-key-order-cannot-confuse-terminal-message-extraction´
    /// ´test:unit:captured-result-line-yields-final-text´
    #[test]
    fn captured_result_line_yields_final_text() {
        let line = br#"{"duration_api_ms":0,"stop_reason":"stop_sequence","session_id":"22222222-2222-4222-8222-222222222222","total_cost_usd":0,"type":"result","subtype":"success","is_error":true,"duration_ms":415,"num_turns":1,"result":"final text"}"#;
        assert_eq!(
            ClaudeBackend::default().last_message(line),
            Some(b"final text".to_vec())
        );
    }

    /// ´claim:claudelane:a-terminal-result-line-carries-the-finish-a-dead-driver-never-recorded´
    /// ´test:unit:captured-result-line-yields-the-terminal-result´
    #[test]
    fn captured_result_line_yields_the_terminal_result() {
        let events = br#"{"type":"system","subtype":"init","session_id":"22222222-2222-4222-8222-222222222222"}
{"duration_api_ms":0,"session_id":"22222222-2222-4222-8222-222222222222","type":"result","subtype":"success","is_error":false,"duration_ms":415,"result":"final text"}
"#;
        let terminal = ClaudeBackend::default()
            .terminal_result(events)
            .expect("terminal result");

        assert!(!terminal.is_error());
        assert_eq!(terminal.duration_ms(), Some(415));
    }

    /// ´claim:claudelane:a-transcript-whose-last-complete-line-is-not-a-result-has-no-finish´
    /// ´test:unit:a-trailing-assistant-line-has-no-terminal-result´
    #[test]
    fn a_trailing_assistant_line_has_no_terminal_result() {
        let events = br#"{"type":"result","subtype":"success","is_error":false,"duration_ms":415,"result":"final text"}
{"type":"assistant","message":{"content":[{"type":"text","text":"still working"}]}}
"#;

        assert_eq!(ClaudeBackend::default().terminal_result(events), None);
        assert_eq!(ClaudeBackend::default().terminal_result(b""), None);
    }

    /// ´claim:claudelane:a-nested-rejection-status-carries-the-window-and-its-reset´
    /// ´test:unit:a-captured-rejection-event-yields-its-window-and-reset´
    #[test]
    fn a_captured_rejection_event_yields_its_window_and_reset() {
        let events = format!("{REJECTED_EVENT}\n");
        let rejection = ClaudeBackend::default()
            .rate_limit_rejection(events.as_bytes())
            .expect("rejection");

        assert_eq!(rejection.state().status(), "rejected");
        assert_eq!(rejection.state().rate_limit_type(), Some("five_hour"));
        assert_eq!(rejection.state().resets_at(), Some(1_789_820_400));
        assert_eq!(rejection.state().utilization(), Some(1.0));
    }

    /// ´claim:claudelane:the-last-rejection-in-a-region-is-the-one-that-ended-the-step´
    /// ´test:unit:the-last-rejection-in-the-region-describes-the-step´
    #[test]
    fn the_last_rejection_in_the_region_describes_the_step() {
        let events = format!("{REJECTED_EVENT}\n{LATER_REJECTED_EVENT}\n");
        let rejection = ClaudeBackend::default()
            .rate_limit_rejection(events.as_bytes())
            .expect("rejection");
        let state = ClaudeBackend::default()
            .rate_limit_state(events.as_bytes())
            .expect("pool state");

        assert_eq!(rejection.state().resets_at(), Some(1_789_838_400));
        assert_eq!(rejection.state().resets_at(), state.resets_at());
    }

    /// ´claim:claudelane:an-allowed-warning-is-pool-state-and-never-a-rejection´
    /// ´test:unit:a-captured-warning-event-is-the-last-pool-state´
    #[test]
    fn a_captured_warning_event_is_the_last_pool_state() {
        let events = format!("{REJECTED_EVENT}\n{WARNING_EVENT}\n");

        assert!(
            ClaudeBackend::default()
                .rate_limit_rejection(format!("{WARNING_EVENT}\n").as_bytes())
                .is_none()
        );
        let state = ClaudeBackend::default()
            .rate_limit_state(events.as_bytes())
            .expect("pool state");
        assert_eq!(state.status(), "allowed_warning");
        assert_eq!(state.utilization(), Some(0.97));
        assert_eq!(state.resets_at(), Some(1_789_820_400));
    }

    /// ´claim:claudelane:a-line-without-the-nested-object-carries-no-pool-state´
    /// ´test:unit:a-line-without-rate-limit-info-has-no-state´
    #[test]
    fn a_line_without_rate_limit_info_has_no_state() {
        let events = b"{\"type\":\"rate_limit_event\",\"status\":\"rejected\",\"resetsAt\":1789820400}\n{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"final text\"}\n";

        assert_eq!(ClaudeBackend::default().rate_limit_rejection(events), None);
        assert_eq!(ClaudeBackend::default().rate_limit_state(events), None);
    }

    /// ´claim:claudelane:assistant-text-is-the-fallback-for-an-empty-terminal-result´
    /// ´test:unit:captured-assistant-line-survives-empty-result´
    #[test]
    fn captured_assistant_line_survives_empty_result() {
        let events = br#"{"type":"assistant","message":{"id":"m1","role":"assistant","type":"message","content":[{"type":"text","text":"kept answer"}]},"session_id":"22222222-2222-4222-8222-222222222222"}
{"duration_api_ms":0,"type":"result","result":""}"#;
        assert_eq!(
            ClaudeBackend::default().last_message(events),
            Some(b"kept answer".to_vec())
        );
    }
}

mod entry;

pub(super) use entry::main as command;
