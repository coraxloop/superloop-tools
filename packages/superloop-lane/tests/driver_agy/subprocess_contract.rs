//! Host Agy driver contracts exercised with a synthetic executable.

use std::collections::BTreeSet;
use std::fs;
use std::io::Write as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const MOCK: &[u8] = br#"#!/bin/sh
MOCK_ROOT=${0%/*}
if [ "$1" = --version ]; then
  umask > "$MOCK_ROOT/version-umask"
  if [ -f "$MOCK_ROOT/version-descendant" ]; then (sleep 30) & fi
  if [ -f "$MOCK_ROOT/version-case" ]; then cat "$MOCK_ROOT/version-case"; else printf '%s\n' '1.6.0'; fi
  exit 0
fi
if [ "$1" = login ] && [ "$2" = --status ]; then
  umask > "$MOCK_ROOT/auth-umask"
  cat /proc/$$/environ > "$MOCK_ROOT/auth-env0"
  printf '%s\n' "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$BROWSER" "$SUPERLOOP_HEADLESS_LANE" "${ANTIGRAVITY_CSRF_TOKEN:-}" "${ANTIGRAVITY_OTHER:-}" "$XDG_RUNTIME_DIR" "$TMPDIR" "${DBUS_SESSION_BUS_ADDRESS:-}" "${DISPLAY:-}" "${WAYLAND_DISPLAY:-}" "${GOOGLE_APPLICATION_CREDENTIALS:-}" "${GEMINI_API_KEY:-}" "${AGY_ADC_AUTH:-}" > "$MOCK_ROOT/auth-environment"
  if [ -f "$MOCK_ROOT/login-delay" ]; then sleep 10; fi
  if [ -f "$MOCK_ROOT/login-fail" ]; then printf '%s\n' 'synthetic sign-in absent' >&2; exit 1; fi
  if [ -f "$MOCK_ROOT/login-burst" ]; then head -c 131072 /dev/zero | tr '\000' x >&2; printf '%s\n' 'synthetic-tail-token' >&2; exit 1; fi
  exit 0
fi
printf '%s\n' "$@" > "$MOCK_ROOT/argv"
umask > "$MOCK_ROOT/step-umask"
cat /proc/$$/environ > "$MOCK_ROOT/step-env0"
stat -c '%a' "$XDG_RUNTIME_DIR" "$TMPDIR" > "$MOCK_ROOT/runtime-modes"
stat -c '%a' "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$XDG_RUNTIME_DIR" "$TMPDIR" > "$MOCK_ROOT/all-modes"
session=
while [ "$#" -gt 0 ]; do
  if [ "$1" = -r ]; then shift; session=$1; break; fi
  shift
done
if [ -n "$session" ]; then
  if [ ! -f "$HOME/.gemini/antigravity-cli/conversations/$session.db" ]; then
    printf 'error: conversation "%s" not found\n' "$session" >&2
    printf '%s\n' '{"event":"result","result":{"status":"ERROR","response":"conversation not found"}}'
    exit 1
  fi
else
  mkdir -p "$HOME/.gemini/antigravity-cli/conversations"
  : > "$HOME/.gemini/antigravity-cli/conversations/session-1.db"
fi
if [ -e "$HOME/.gemini/antigravity-cli/antigravity-oauth-token" ]; then : > "$MOCK_ROOT/saw-plain-token"; fi
if [ -f "$HOME/.gemini/antigravity-cli/jetski_state.pbtxt" ]; then
  stat -c '%i %a' "$HOME/.gemini/antigravity-cli/jetski_state.pbtxt" > "$MOCK_ROOT/copy-metadata"
  cat "$HOME/.gemini/antigravity-cli/jetski_state.pbtxt" > "$MOCK_ROOT/copy-bytes"
fi
printf '%s\n' "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$BROWSER" "$SUPERLOOP_HEADLESS_LANE" "${ANTIGRAVITY_CSRF_TOKEN:-}" "${ANTIGRAVITY_OTHER:-}" "$XDG_RUNTIME_DIR" "$TMPDIR" "${DBUS_SESSION_BUS_ADDRESS:-}" "${DISPLAY:-}" "${WAYLAND_DISPLAY:-}" "${GOOGLE_APPLICATION_CREDENTIALS:-}" "${GEMINI_API_KEY:-}" "${AGY_ADC_AUTH:-}" > "$MOCK_ROOT/environment"
if [ -f "$HOME/.gemini/config/agents/superloop-pure.md" ]; then
  cat "$HOME/.gemini/config/agents/superloop-pure.md" > "$MOCK_ROOT/agent-text"
  stat -c '%a' "$HOME/.gemini/config/agents/superloop-pure.md" > "$MOCK_ROOT/agent-mode"
fi
find "$HOME/.gemini/config" "$HOME/.config" "$HOME/.local" "$HOME/.cache" -maxdepth 3 -type f 2>/dev/null | sort > "$MOCK_ROOT/spawn-config-files"
if [ -f "$HOME/.gemini/antigravity-cli/settings.json" ]; then
  cp "$HOME/.gemini/antigravity-cli/settings.json" "$MOCK_ROOT/spawn-cli-settings"
fi
find "$HOME" -type f | sort > "$MOCK_ROOT/spawn-pure-files"
cat > "$MOCK_ROOT/input"
if [ -f "$MOCK_ROOT/dirty-cwd" ]; then : > "$PWD/dirty"; fi
MOCK_INIT_CASE=none
if [ -f "$MOCK_ROOT/init-case" ]; then MOCK_INIT_CASE=$(cat "$MOCK_ROOT/init-case"); fi
case "$MOCK_INIT_CASE" in
  plan) printf '%s\n' '{"event":"init","conversation_id":"session-1","init":{"agent":"superloop-pure","permission_mode":"request-review","expanded_commands":[{"name":"plan","type":"system"}]}}' ;;
  compact) printf '%s\n' '{"event":"init","conversation_id":"session-1","init":{"agent":"superloop-pure","permission_mode":"request-review","expanded_commands":[{"name":"compact","type":"system"}]}}' ;;
  always) printf '%s\n' '{"event":"init","conversation_id":"session-1","init":{"agent":"superloop-pure","permission_mode":"always-proceed"}}' ;;
  wrong-nonpure) printf '%s\n' '{"event":"init","conversation_id":"session-1","init":{"permission_mode":"always-proceed"}}' ;;
  missing-mode) printf '%s\n' '{"event":"init","conversation_id":"session-1","init":{"agent":"superloop-pure"}}' ;;
  missing-agent) printf '%s\n' '{"event":"init","conversation_id":"session-1","init":{"permission_mode":"request-review"}}' ;;
  wrong-agent) printf '%s\n' '{"event":"init","conversation_id":"session-1","init":{"agent":"other","permission_mode":"request-review"}}' ;;
  no-init) : ;;
  *) if grep -qx -- --dangerously-skip-permissions "$MOCK_ROOT/argv"; then printf '%s\n' '{"event":"init","conversation_id":"session-1","init":{"permission_mode":"always-proceed"}}'; elif grep -qx auto "$MOCK_ROOT/argv"; then printf '%s\n' '{"event":"init","conversation_id":"session-1","init":{"permission_mode":"request-review"}}'; else printf '%s\n' '{"event":"init","conversation_id":"session-1","init":{"agent":"superloop-pure","permission_mode":"request-review"}}'; fi ;;
esac
MOCK_RESULT=success
if [ -f "$MOCK_ROOT/result-case" ]; then MOCK_RESULT=$(cat "$MOCK_ROOT/result-case"); fi
case "$MOCK_RESULT" in
  empty-denied|whitespace-denied|empty-allowed) ;;
  *) printf '%s\n' '{"event":"step_update","step_update":{"step_index":1,"step_type":"agent_response","text_delta":"delta answer"}}' ;;
esac
case "$MOCK_RESULT" in
  success) printf '%s\n' '{"event":"result","result":{"conversation_id":"session-1","status":"SUCCESS","response":"final answer\n","duration_seconds":1.25}}' ;;
  empty-denied) printf '%s\n' '{"event":"result","result":{"conversation_id":"session-1","status":"SUCCESS","response":"","denied_actions":[{"action":"read_file"}]}}' ;;
  whitespace-denied) printf '%s\n' '{"event":"result","result":{"conversation_id":"session-1","status":"SUCCESS","response":"  \n  ","denied_actions":[{"action":"read_file"}]}}' ;;
  delta-denied) printf '%s\n' '{"event":"result","result":{"conversation_id":"session-1","status":"SUCCESS","response":"","denied_actions":[{"action":"read_file"}]}}' ;;
  empty-allowed) printf '%s\n' '{"event":"result","result":{"conversation_id":"session-1","status":"SUCCESS","response":"","denied_actions":[]}}' ;;
  answered-denied) printf '%s\n' '{"event":"result","result":{"conversation_id":"session-1","status":"SUCCESS","response":"final answer","denied_actions":[{"action":"read_file"}]}}' ;;
  error-denied) printf '%s\n' '{"event":"result","result":{"conversation_id":"session-1","status":"ERROR","response":"failure","denied_actions":[{"action":"read_file"}]}}' ;;
  nonzero-success-denied) printf '%s\n' '{"event":"result","result":{"conversation_id":"session-1","status":"SUCCESS","response":"final answer","denied_actions":[{"action":"read_file"}]}}' ;;
  undenied) printf '%s\n' '{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","tool_name":"write_file"}}' '{"event":"result","result":{"conversation_id":"session-1","status":"SUCCESS","response":"final answer"}}' ;;
  manage-task) printf '%s\n' '{"event":"step_update","step_update":{"step_type":"tool","tool_name":"manage_task","state":"DONE","output":"No background tasks are currently running."}}' '{"event":"result","result":{"conversation_id":"session-1","status":"SUCCESS","response":"final answer"}}' ;;
  denied) printf '%s\n' '{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","tool_name":"write_file"}}' '{"event":"result","result":{"conversation_id":"session-1","status":"SUCCESS","response":"final answer","denied_actions":[{"action":"write_file"}]}}' ;;
  unknown) printf '%s\n' '{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","tool_name":"future_tool"}}' '{"event":"result","result":{"status":"SUCCESS"}}' ;;
  unnamed) printf '%s\n' '{"event":"step_update","step_update":{"step_type":"tool","state":"DONE"}}' '{"event":"result","result":{"status":"SUCCESS","denied_actions":[{"action":"write_file"}]}}' ;;
  readonly) printf '%s\n' '{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","tool_name":"read_file"}}' '{"event":"result","result":{"status":"SUCCESS"}}' ;;
  error) printf '%s\n' '{"event":"result","result":{"conversation_id":"session-1","status":"ERROR","response":"failure","duration_seconds":0.5}}' ;;
  truncated) printf '%s' '{"event":"result"' ;;
esac
if [ "$MOCK_RESULT" = nonzero-success-denied ]; then exit 1; fi
"#;

fn driver() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_superloop-lane"))
}

/// # Panics
/// Panics if launched Agy steps omit fresh or resume charter evidence.
/// ´test:integration:agy-launch-records-charter-observation-forms´
#[test]
fn agy_launch_records_charter_observation_forms() {
    let fixture = Fixture::new();
    let charter = fixture.agy_home.join(".gemini/AGENTS.md");
    let publication = fixture
        .home
        .join(".local/share/orchestration-instance/docs/tools/worker-charter.md");
    fs::write(&publication, b"charter bytes\n").expect("charter publication");
    let fresh = fixture.run("start", &["-t60", "-nfirst", "hello"], b"");
    assert_eq!(fresh.status.code(), Some(0), "{fresh:?}");
    let run_dir = fixture.fresh_run_dir("first");
    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(run_dir.join("backend-settings.json")).expect("fresh evidence"),
    )
    .expect("fresh JSON");
    assert_eq!(saved["charter_observation"]["form"], "fresh");
    assert_eq!(saved["charter_observation"]["loaded"], "unknown");
    assert_eq!(saved["charter_observation"]["state"], "observed");
    assert_eq!(
        saved["charter_observation"]["source_path"],
        charter.to_string_lossy().as_ref()
    );
    assert_eq!(saved["charter_observation"]["byte_length"], 14);
    let resumed = fixture.run(
        "resume",
        &[
            "-t60",
            "-r",
            "session-1",
            "-d",
            run_dir.to_str().expect("run path"),
            "-nsecond",
            "hello",
        ],
        b"",
    );
    assert_eq!(resumed.status.code(), Some(0), "{resumed:?}");
    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(run_dir.join("backend-settings.json")).expect("resume evidence"),
    )
    .expect("resume JSON");
    assert_eq!(saved["charter_observation"]["form"], "resume");
    assert_eq!(saved["charter_observation"]["state"], "observed");
}

/// # Panics
/// Panics if a pure Agy launch hashes or names the ordinary-home charter.
/// ´test:integration:agy-pure-launch-excludes-ordinary-charter-observation´
#[test]
fn agy_pure_launch_excludes_ordinary_charter_observation() {
    let fixture = Fixture::new();
    fixture.seed_pure_authority();
    let result = fixture.run("start", &["-t60", "-nstep", "-P", "hello"], b"");
    assert_eq!(result.status.code(), Some(0), "{result:?}");
    let saved: serde_json::Value = serde_json::from_slice(
        &fs::read(fixture.fresh_run_dir("step").join("backend-settings.json"))
            .expect("pure evidence"),
    )
    .expect("pure JSON");
    assert_eq!(saved["charter_observation"]["state"], "excluded_pure");
    assert!(saved["charter_observation"].get("sha256_prefix").is_none());
    assert!(saved["charter_observation"].get("source_path").is_none());
}

/// # Panics
/// Panics if a prior Agy step without its mode is reconstructed as success or keeps a stale lock.
/// ´test:integration:agy-reconstruction-refuses-missing-mode-and-clears-dead-lock´
#[test]
fn agy_reconstruction_refuses_missing_mode_and_clears_dead_lock() {
    let fixture = Fixture::new();
    let first = fixture.run("start", &["-t60", "-nfirst", "hello"], b"");
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    let run_dir = fixture.fresh_run_dir("first");
    let settings = run_dir.join("backend-settings.json");
    let mut saved: serde_json::Value =
        serde_json::from_slice(&fs::read(&settings).expect("settings")).expect("JSON");
    saved.as_object_mut().expect("object").remove("step_policy");
    fs::write(&settings, saved.to_string()).expect("legacy settings");
    fs::remove_file(run_dir.join("run-report.txt")).expect("simulate lost report");
    let lock = run_dir.join(".agy-lane.lock");
    fs::write(&lock, b"4294967295\n").expect("dead holder");
    let resumed = fixture.run(
        "resume",
        &[
            "-t60",
            "-r",
            "session-1",
            "-d",
            run_dir.to_str().expect("run path"),
            "-nsecond",
            "hello",
        ],
        b"",
    );
    assert_eq!(resumed.status.code(), Some(2), "{resumed:?}");
    let diagnostic = format!(
        "{}{}",
        String::from_utf8_lossy(&resumed.stdout),
        String::from_utf8_lossy(&resumed.stderr)
    );
    assert!(
        diagnostic.contains("resume_step_policy_missing"),
        "{diagnostic}"
    );
    assert!(diagnostic.contains("retire a loop run"), "{diagnostic}");
    assert!(!lock.exists(), "dead lock remained");
    let report = fs::read_to_string(run_dir.join("run-report.txt")).expect("settled refusal");
    assert!(report.contains("verdict=FAILED"), "{report}");
    assert!(
        report.contains("refusal=agy-step-policy-missing"),
        "{report}"
    );
    let stderr = fs::read_to_string(run_dir.join("stderr.txt")).expect("recovery evidence");
    assert!(stderr.contains("dead holder pid 4294967295"), "{stderr}");
}

/// # Panics
/// Panics if an ERROR finish needs a missing prior mode to reconstruct failure.
/// ´test:integration:agy-error-reconstruction-needs-no-prior-mode´
#[test]
fn agy_error_reconstruction_needs_no_prior_mode() {
    let fixture = Fixture::new();
    let first = fixture.run("start", &["-t60", "-nfirst", "hello"], b"");
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    let run_dir = fixture.fresh_run_dir("first");
    let settings = run_dir.join("backend-settings.json");
    let mut saved: serde_json::Value =
        serde_json::from_slice(&fs::read(&settings).expect("settings")).expect("JSON");
    saved.as_object_mut().expect("object").remove("step_policy");
    fs::write(&settings, saved.to_string()).expect("legacy settings");
    let events_path = run_dir.join("events.jsonl");
    let events = fs::read_to_string(&events_path).expect("events");
    assert!(events.contains("\"status\":\"SUCCESS\""));
    fs::write(
        &events_path,
        events.replace("\"status\":\"SUCCESS\"", "\"status\":\"ERROR\""),
    )
    .expect("error result");
    fs::remove_file(run_dir.join("run-report.txt")).expect("simulate lost report");
    fs::write(run_dir.join(".agy-lane.lock"), b"4294967295\n").expect("dead holder");
    let resumed = fixture.run(
        "resume",
        &[
            "-t60",
            "-r",
            "session-1",
            "-d",
            run_dir.to_str().expect("run path"),
            "-nsecond",
            "hello",
        ],
        b"",
    );
    assert_eq!(resumed.status.code(), Some(0), "{resumed:?}");
    let report = fs::read_to_string(run_dir.join("steps/first/run-report.txt"))
        .expect("archived failed report");
    assert!(report.contains("verdict=FAILED"), "{report}");
}

/// # Panics
/// Panics if recovery publishes a denied terminal turn as a successful prior step.
/// ´test:integration:agy-reconstruction-reapplies-denied-turn-refusal´
#[test]
fn agy_reconstruction_reapplies_denied_turn_refusal() {
    let fixture = Fixture::new();
    let first = fixture.run("start", &["-t60", "-nfirst", "hello"], b"");
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    let run_dir = fixture.fresh_run_dir("first");
    fs::remove_file(run_dir.join("run-report.txt")).expect("simulate lost report");
    fs::write(run_dir.join(".agy-lane.lock"), b"4294967295\n").expect("dead holder");
    fs::write(
        run_dir.join("events.jsonl"),
        b"{\"event\":\"init\",\"conversation_id\":\"session-1\",\"init\":{\"permission_mode\":\"request-review\"}}\n{\"event\":\"result\",\"result\":{\"conversation_id\":\"session-1\",\"status\":\"SUCCESS\",\"response\":\"\",\"denied_actions\":[{\"action\":\"read_file\"}]}}\n",
    )
    .expect("finished denied stream");
    let resumed = fixture.run(
        "resume",
        &[
            "-t60",
            "-r",
            "session-1",
            "-d",
            run_dir.to_str().expect("run path"),
            "-nsecond",
            "hello",
        ],
        b"",
    );
    assert_eq!(resumed.status.code(), Some(0), "{resumed:?}");
    let prior = fs::read_to_string(run_dir.join("steps/first/run-report.txt"))
        .expect("reconstructed prior report");
    assert!(prior.contains("verdict=FAILED"), "{prior}");
    assert!(
        prior.contains("refusal=agy-denied-action-empty-result"),
        "{prior}"
    );
    assert!(!run_dir.join("steps/first/last-message.txt").exists());
}

/// # Panics
/// Panics if a reconstructed pure step checks a recorded path outside its run directory.
/// ´test:integration:agy-reconstruction-binds-pure-cwd-to-run-directory´
#[test]
fn agy_reconstruction_binds_pure_cwd_to_run_directory() {
    let fixture = Fixture::new();
    fixture.seed_pure_authority();
    let first = fixture.run("start", &["-t60", "-nfirst", "-P", "hello"], b"");
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    let run_dir = fixture.fresh_run_dir("first");
    let settings = run_dir.join("backend-settings.json");
    let mut saved: serde_json::Value =
        serde_json::from_slice(&fs::read(&settings).expect("settings")).expect("JSON");
    saved["step_policy"]["workdir"] =
        serde_json::json!(run_dir.join("other-cwd").as_os_str().as_encoded_bytes());
    fs::write(&settings, saved.to_string()).expect("changed prior mode");
    fs::remove_file(run_dir.join("run-report.txt")).expect("simulate lost report");
    fs::write(run_dir.join(".agy-lane.lock"), b"4294967295\n").expect("dead holder");
    let resumed = fixture.run(
        "resume",
        &[
            "-t60",
            "-r",
            "session-1",
            "-d",
            run_dir.to_str().expect("run path"),
            "-nsecond",
            "-P",
            "hello",
        ],
        b"",
    );
    assert_eq!(resumed.status.code(), Some(0), "{resumed:?}");
    let prior = fs::read_to_string(run_dir.join("steps/first/run-report.txt"))
        .expect("reconstructed prior report");
    assert!(prior.contains("verdict=FAILED"), "{prior}");
    assert!(
        prior.contains("refusal=agy-pure-custody-incomplete"),
        "{prior}"
    );
}

#[allow(unsafe_code)]
fn current_niceness() -> i32 {
    // SAFETY: this reads the current process's Linux niceness without changing state.
    unsafe { nix::libc::getpriority(nix::libc::PRIO_PROCESS, 0) }
}

struct Fixture {
    root: tempfile::TempDir,
    home: PathBuf,
    agy_home: PathBuf,
    runs: PathBuf,
    work: PathBuf,
    program: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().expect("fixture root");
        let home = root.path().join("owner");
        let agy_home = home.join(".config/loops/example/agy");
        let runs = root.path().join("runs");
        let work = root.path().join("work");
        fs::create_dir_all(&agy_home).expect("agy home");
        let charter = home.join(".local/share/orchestration-instance/docs/tools/worker-charter.md");
        fs::create_dir_all(charter.parent().expect("charter parent")).expect("charter directory");
        fs::write(&charter, b"synthetic charter\n").expect("charter");
        fs::create_dir_all(agy_home.join(".gemini/antigravity-cli")).expect("auth directory");
        fs::set_permissions(&agy_home, fs::Permissions::from_mode(0o700)).expect("agy home mode");
        fs::set_permissions(agy_home.join(".gemini"), fs::Permissions::from_mode(0o700))
            .expect("gemini mode");
        fs::write(
            agy_home.join(".gemini/antigravity-cli/antigravity-oauth-token-unified"),
            b"synthetic-token",
        )
        .expect("auth token");
        fs::create_dir(&work).expect("workdir");
        fs::write(home.join(".config/loops/registry.toml"), format!("namespace = \"org.superloop-tools.loophome.registry\"\nversion = [1, 0, 0]\nloops = [{{ name = \"example\", uid = 41001, launch = \"fixture\", runs_root = \"{}\" }}]\n", runs.display())).expect("registry");
        let program = root.path().join("agy");
        superloop_test_support::publish_new(&program, MOCK, 0o700).expect("mock executable");
        Self {
            root,
            home,
            agy_home,
            runs,
            work,
            program,
        }
    }

    fn command(&self, action: &str) -> Command {
        let driver = driver();
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "umask 077; exec \"$@\"", "sh"])
            .arg(driver)
            .args(["driver", action, "--backend", "agy"])
            .env_clear()
            .env("HOME", &self.home)
            .env("AGY_HOME", &self.agy_home)
            .env("PATH", "/usr/bin:/bin")
            .env("TMPDIR", self.root.path())
            .env("LANE_RUNS_ROOT", &self.runs)
            .env("LANE_DRIVER_ARGV", serde_json::json!([driver]).to_string())
            .env("LANE_BACKEND_ARGV", serde_json::json!({"agy":[self.program]}).to_string())
            .env("LANE_SETTINGS_EVIDENCE", serde_json::json!({"path":self.root.path().join("workers.toml"),"driver_argv":[driver],"backend_argv":{"agy":[self.program]}}).to_string())
            .env("ANTIGRAVITY_CSRF_TOKEN", "desktop")
            .env("ANTIGRAVITY_OTHER", "desktop");
        command
    }

    fn run(&self, action: &str, extra: &[&str], prompt: &[u8]) -> Output {
        let mut child = self
            .command(action)
            .args(extra)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("driver start");
        let write_result = child.stdin.take().expect("stdin").write_all(prompt);
        let output = child.wait_with_output().expect("driver output");
        if let Err(error) = write_result {
            // A pre-spawn refusal can close the pipe before draining an oversized prompt.
            assert_eq!(error.kind(), std::io::ErrorKind::BrokenPipe, "{error}");
            assert_ne!(output.status.code(), Some(0), "{output:?}");
        }
        output
    }

    fn run_dir(&self, name: &str) -> PathBuf {
        self.runs.join(name)
    }

    fn fresh_run_dir(&self, name: &str) -> PathBuf {
        fs::read_dir(&self.runs)
            .expect("runs root")
            .map(|entry| entry.expect("run entry").path())
            .find(|path| {
                path.file_name()
                    .and_then(|part| part.to_str())
                    .is_some_and(|part| part.ends_with(&format!("-{name}")))
            })
            .expect("fresh run directory")
    }

    fn argv(&self) -> String {
        fs::read_to_string(self.root.path().join("argv")).expect("argv")
    }

    fn seed_pure_authority(&self) {
        let cli = self.agy_home.join(".gemini/antigravity-cli");
        fs::create_dir_all(&cli).expect("synthetic authority directory");
        for name in ["installation_id", "jetski_state.pbtxt"] {
            fs::write(cli.join(name), format!("synthetic-{name}")).expect("source authority");
        }
    }
}

/// # Panics
/// Panics if the synthetic command loses the prompt, selected flags or isolation.
/// ´test:integration:host-argv-prompt-and-environment´
#[allow(clippy::too_many_lines)]
#[test]
fn host_argv_prompt_and_environment() {
    for (mode, flags) in [
        (
            "workspace-write",
            "--mode\nauto\n--sandbox\n--disable-slash-commands\n",
        ),
        (
            "danger-full-access",
            "--mode\nauto\n--dangerously-skip-permissions\n--disable-slash-commands\n",
        ),
    ] {
        let fixture = Fixture::new();
        let output = fixture.run(
            "start",
            &[
                "-t60",
                "-nstep",
                "-C",
                fixture.work.to_str().expect("work"),
                "-s",
                mode,
                "-m",
                "model",
                "-e",
                "high",
                "-",
            ],
            b"prompt from stdin",
        );
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        let argv = fixture.argv();
        assert!(!argv.contains("--agent\n"));
        assert!(
            argv.starts_with(
                "--no-server\n--input-format\nstream-json\n--output-format\nstream-json\n"
            ),
            "{argv}"
        );
        assert!(argv.contains(flags), "{argv}");
        let run_dir = fixture.fresh_run_dir("step");
        assert!(
            argv.contains(&format!(
                "--settings\n{}\n",
                run_dir.join("agy-session-settings.json").display()
            )),
            "{argv}"
        );
        assert_eq!(
            fs::read(run_dir.join("agy-session-settings.json")).expect("session settings"),
            b"{}\n"
        );
        assert!(argv.ends_with("--model\nmodel\n--effort\nhigh\n"), "{argv}");
        assert!(!argv.contains("prompt from stdin"));
        assert!(!argv.lines().any(|word| word == "-p" || word == "--print"));
        assert_eq!(
            fs::read_to_string(fixture.root.path().join("input")).expect("input"),
            "{\"event\":\"user\",\"message\":{\"content\":\"prompt from stdin\"}}\n"
        );
        let environment =
            fs::read_to_string(fixture.root.path().join("environment")).expect("environment");
        let lines = environment.lines().collect::<Vec<_>>();
        assert_eq!(lines[0], fixture.agy_home.to_str().expect("home"));
        assert_eq!(
            lines[1],
            fixture.agy_home.join(".config").to_str().expect("config")
        );
        assert_eq!(
            lines[2],
            fixture
                .agy_home
                .join(".local/share")
                .to_str()
                .expect("data")
        );
        assert_eq!(
            lines[3],
            fixture
                .agy_home
                .join(".local/state")
                .to_str()
                .expect("state")
        );
        assert_eq!(
            lines[4],
            fixture.agy_home.join(".cache").to_str().expect("cache")
        );
        assert_eq!(&lines[5..9], ["/usr/bin/false", "1", "", ""]);
        assert!(Path::new(lines[9]).starts_with(&run_dir));
        assert!(Path::new(lines[10]).starts_with(&run_dir));
        assert_eq!(&lines[11..], ["", "", "", "", "", ""]);
        assert_eq!(
            fs::read_to_string(fixture.root.path().join("auth-environment"))
                .expect("auth environment"),
            environment
        );
        assert_eq!(
            fs::read(fixture.fresh_run_dir("step").join("thread-id.txt")).expect("thread"),
            b"session-1\n"
        );
        assert_eq!(
            fs::read(fixture.fresh_run_dir("step").join("last-message.txt")).expect("last message"),
            b"final answer\n"
        );
        let report = String::from_utf8_lossy(&output.stdout);
        let fields = report.split_whitespace().collect::<Vec<_>>();
        assert_eq!(&fields[..3], ["RUN-REPORT", "lane=step", "exit=0"]);
        assert!(fields[3].starts_with("wall="), "{report}");
        assert_eq!(&fields[4..6], ["budget=60s", "verdict=ok"]);
        assert!(fields[6].starts_with("dir="), "{report}");
        assert!(report.contains(" backend_program="), "{report}");
        assert!(report.contains(" settings_sha256="), "{report}");
    }
}

/// # Panics
/// Panics if a desktop credential channel reaches the child or its private runtime is not private.
/// ´test:integration:agy-child-environment-excludes-desktop-credentials´
#[test]
fn agy_child_environment_excludes_desktop_credentials() {
    let fixture = Fixture::new();
    let output = fixture
        .command("start")
        .args(["-t60", "-nstep", "hello"])
        .env("DBUS_SESSION_BUS_ADDRESS", "desktop")
        .env("DISPLAY", ":0")
        .env("WAYLAND_DISPLAY", "desktop")
        .env("GOOGLE_APPLICATION_CREDENTIALS", "desktop")
        .env("GEMINI_API_KEY", "desktop")
        .env("AGY_ADC_AUTH", "desktop")
        .env("AGY_CDE_SEAMLESS_AUTH", "desktop")
        .env("ARBITRARY_SENTINEL_LEAK", "desktop")
        .env("XAUTHORITY", "desktop")
        .env("SSH_AUTH_SOCK", "desktop")
        .env("LANG", "C.UTF-8")
        .env("LC_CTYPE", "C.UTF-8")
        .env("TERM", "xterm")
        .env("TZ", "UTC")
        .env("SUPERLOOP_NICE_TARGET", "99")
        .env("HOST_NICENESS_CHAIN", "synthetic")
        .env("ANTIGRAVITY_AGENT", "desktop")
        .env("XDG_RUNTIME_DIR", fixture.root.path().join("outer-runtime"))
        .env("TMPDIR", fixture.root.path().join("outer-tmp"))
        .output()
        .expect("isolated step");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let environment =
        fs::read_to_string(fixture.root.path().join("environment")).expect("environment");
    let lines = environment.lines().collect::<Vec<_>>();
    assert_eq!(&lines[11..], ["", "", "", "", "", ""]);
    let expected = BTreeSet::from([
        "PATH",
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
        "XDG_RUNTIME_DIR",
        "TMPDIR",
        "BROWSER",
        "SUPERLOOP_HEADLESS_LANE",
        "AGY_CLI_DISABLE_AUTO_UPDATE",
        "LANG",
        "LC_CTYPE",
        "TERM",
        "TZ",
        "SUPERLOOP_NICE_TARGET",
        "HOST_NICENESS_CHAIN",
    ]);
    for file in ["auth-env0", "step-env0"] {
        let bytes = fs::read(fixture.root.path().join(file)).expect("exec environment");
        let names = bytes
            .split(|byte| *byte == 0)
            .filter(|entry| !entry.is_empty())
            .map(|entry| {
                std::str::from_utf8(entry)
                    .expect("UTF-8 environment")
                    .split_once('=')
                    .expect("environment pair")
                    .0
            })
            .collect::<BTreeSet<_>>();
        assert_eq!(names, expected, "{file}");
        let actual_nice = current_niceness();
        assert!(
            bytes
                .windows(format!("SUPERLOOP_NICE_TARGET={actual_nice}").len())
                .any(|window| window == format!("SUPERLOOP_NICE_TARGET={actual_nice}").as_bytes()),
            "{file}"
        );
    }
    assert_eq!(
        fs::read(fixture.root.path().join("runtime-modes")).expect("private modes"),
        b"700\n700\n"
    );
    for path in [&lines[9], &lines[10]] {
        assert!(Path::new(path).starts_with(fixture.fresh_run_dir("step")));
        assert!(!Path::new(path).exists());
    }
}

/// # Panics
/// Panics if a non-pure read-only request allocates a run before refusal.
/// ´test:integration:agy-non-pure-read-only-refuses-before-allocation´
#[test]
fn agy_non_pure_read_only_refuses_before_allocation() {
    let fixture = Fixture::new();
    let output = fixture
        .command("start")
        .args(["-t60", "-nstep", "-s", "read-only", "hello"])
        .output()
        .expect("read-only refusal");
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stderr).contains("agy-read-only-unavailable"));
    assert!(!fixture.runs.exists());
}

/// # Panics
/// Panics if a stalled preflight runs past its bound or starts an Agy step.
/// ´test:integration:agy-auth-preflight-timeout-is-bounded´
#[test]
fn agy_auth_preflight_timeout_is_bounded() {
    let fixture = Fixture::new();
    fs::write(fixture.root.path().join("login-delay"), b"").expect("delay marker");
    let started = std::time::Instant::now();
    let output = fixture
        .command("start")
        .args(["-t60", "-nstep", "hello"])
        .output()
        .expect("preflight timeout");
    assert!(started.elapsed().as_secs() < 9, "{output:?}");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("timed out"));
    assert!(!fixture.root.path().join("argv").exists());
    assert!(
        fs::read_to_string(fixture.fresh_run_dir("step").join("run-report.txt"))
            .expect("report")
            .contains(" refusal=agy-auth-absent\n")
    );
}

/// # Panics
/// Panics if the driver changes a positional prompt or accepts non-UTF-8 input.
/// ´test:integration:positional-and-non-utf8-prompts´
#[test]
fn positional_and_non_utf8_prompts() {
    let fixture = Fixture::new();
    let output = fixture.run("start", &["-t60", "-nstep", "literal prompt"], b"");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(
        fs::read_to_string(fixture.root.path().join("input"))
            .expect("input")
            .contains("literal prompt\\n")
    );
    let fixture = Fixture::new();
    let output = fixture.run("start", &["-t60", "-nstep", "-"], b"bad\xff");
    assert_ne!(output.status.code(), Some(0), "{output:?}");
    assert!(!fixture.root.path().join("argv").exists());
}

/// # Panics
/// Panics if the encoded input boundary truncates a prompt or starts an oversized child.
/// ´test:integration:agy-input-ceiling-refuses-before-child´
#[test]
fn agy_input_ceiling_refuses_before_child() {
    let overhead =
        serde_json::to_vec(&serde_json::json!({"event":"user","message":{"content":""}}))
            .expect("empty envelope")
            .len()
            + 1;
    let accepted = Fixture::new();
    let prompt = vec![b'x'; 191_580 - overhead];
    let output = accepted.run("start", &["-t60", "-nstep", "-"], &prompt);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(accepted.root.path().join("argv").exists());
    let refused = Fixture::new();
    let prompt = vec![b'x'; 191_581 - overhead];
    let output = refused.run("start", &["-t60", "-nstep", "-"], &prompt);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(!refused.root.path().join("argv").exists());
    assert!(
        !refused
            .fresh_run_dir("step")
            .join(".agy-input.jsonl")
            .exists()
    );
    assert!(
        fs::read_to_string(refused.fresh_run_dir("step").join("run-report.txt"))
            .expect("durable report")
            .contains(" refusal=agy-input-too-large\n")
    );
    let pure_refused = Fixture::new();
    pure_refused.seed_pure_authority();
    let output = pure_refused.run("start", &["-t60", "-nstep", "-P", "-"], &prompt);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(!pure_refused.root.path().join("argv").exists());
    assert!(
        !pure_refused
            .fresh_run_dir("step")
            .join(".agy-input.jsonl")
            .exists()
    );
    assert!(
        fs::read_to_string(pure_refused.fresh_run_dir("step").join("run-report.txt"))
            .expect("report")
            .contains(" refusal=agy-input-too-large\n")
    );
}

/// # Panics
/// Panics if a pure resume or retry carries stale agent or HOME config into the next step.
/// ´test:integration:agy-pure-resume-resets-config´
#[test]
#[allow(clippy::too_many_lines)]
fn agy_pure_resume_resets_config() {
    let fixture = Fixture::new();
    fixture.seed_pure_authority();
    let first = fixture.run("start", &["-t60", "-nstep", "-P", "-"], b"first");
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    assert_eq!(
        fs::read_to_string(fixture.root.path().join("version-umask")).expect("version umask"),
        "0077\n"
    );
    let run_dir = fixture.fresh_run_dir("step");
    let pure = run_dir.join("agy-pure-home");
    let brain = pure.join(".gemini/antigravity-cli/brain/memory");
    fs::create_dir_all(brain.parent().expect("brain parent")).expect("brain directory");
    fs::write(&brain, b"synthetic memory").expect("brain memory");
    for name in ["next", "retry"] {
        for marker in [
            "agent-text",
            "spawn-config-files",
            "spawn-cli-settings",
            "spawn-pure-files",
        ] {
            let _ignored = fs::remove_file(fixture.root.path().join(marker));
        }
        for path in [
            ".gemini/config/agents/stale.md",
            ".config/stale",
            ".local/share/stale",
            ".local/state/stale",
            ".cache/stale",
            "extra",
            ".gemini/extra",
            ".gemini/antigravity-cli/cache/stale",
            ".gemini/antigravity-cli/log/stale",
            ".gemini/antigravity-cli/presence/stale",
            ".gemini/antigravity-cli/extra",
        ] {
            let path = pure.join(path);
            fs::create_dir_all(path.parent().expect("parent")).expect("directory");
            fs::write(path, b"synthetic").expect("stale config");
        }
        fs::write(
            pure.join(".gemini/antigravity-cli/settings.json"),
            b"{\"stale\":true}\n",
        )
        .expect("stale settings");
        let output = fixture.run(
            "resume",
            &[
                "-t60",
                "-r",
                "session-1",
                "-d",
                run_dir.to_str().expect("run"),
                "-n",
                name,
                "-P",
                "-",
            ],
            b"next",
        );
        assert_eq!(output.status.code(), Some(0), "{output:?}");
        assert!(fixture.root.path().join("agent-text").exists());
        assert_eq!(
            fs::read(fixture.root.path().join("spawn-cli-settings")).expect("spawn settings"),
            b"{}\n"
        );
        assert_eq!(
            fs::read_to_string(fixture.root.path().join("spawn-config-files"))
                .expect("spawn config"),
            format!(
                "{}\n",
                pure.join(".gemini/config/agents/superloop-pure.md")
                    .display()
            )
        );
        let expected = [
            ".gemini/config/agents/superloop-pure.md",
            ".gemini/antigravity-cli/conversations/session-1.db",
            ".gemini/antigravity-cli/settings.json",
            ".gemini/antigravity-cli/jetski_state.pbtxt",
            ".gemini/antigravity-cli/installation_id",
            ".gemini/antigravity-cli/antigravity-oauth-token-unified",
            ".gemini/antigravity-cli/brain/memory",
        ];
        let mut expected = expected
            .map(|path| pure.join(path).display().to_string())
            .to_vec();
        expected.sort();
        assert_eq!(
            fs::read_to_string(fixture.root.path().join("spawn-pure-files"))
                .expect("spawn pure files"),
            format!("{}\n", expected.join("\n"))
        );
        assert!(
            !pure
                .join(".gemini/config/agents/superloop-pure.md")
                .exists()
        );
        for path in [
            ".gemini/config/agents/stale.md",
            ".config/stale",
            ".local/share/stale",
            ".local/state/stale",
            ".cache/stale",
            "extra",
            ".gemini/extra",
            ".gemini/antigravity-cli/cache",
            ".gemini/antigravity-cli/log",
            ".gemini/antigravity-cli/presence",
            ".gemini/antigravity-cli/extra",
        ] {
            assert!(!pure.join(path).exists(), "{path}");
        }
        assert!(
            pure.join(".gemini/antigravity-cli/conversations/session-1.db")
                .exists()
        );
        assert_eq!(fs::read(&brain).expect("brain memory"), b"synthetic memory");
    }
}

/// # Panics
/// Panics if absent authentication starts the Agy step or hides the refusal.
/// ´test:integration:agy-auth-preflight-refuses-before-child-step´
#[test]
fn agy_auth_preflight_refuses_before_child_step() {
    let fixture = Fixture::new();
    fs::write(fixture.root.path().join("login-fail"), b"").expect("login failure marker");
    let output = fixture
        .command("start")
        .args(["-t60", "-nstep", "hello"])
        .output()
        .expect("auth refusal");
    assert_ne!(output.status.code(), Some(0), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("RUN-REPORT lane=step exit=1"),
        "{output:?}"
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("agy-auth-absent"),
        "{output:?}"
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("synthetic sign-in absent"));
    assert!(
        fs::read_to_string(fixture.fresh_run_dir("step").join("run-report.txt"))
            .expect("durable report")
            .contains(" refusal=agy-auth-absent\n"),
        "{output:?}"
    );
    assert!(!fixture.root.path().join("argv").exists());
    let burst = Fixture::new();
    fs::write(burst.root.path().join("login-burst"), b"").expect("burst marker");
    let started = std::time::Instant::now();
    let output = burst.run("start", &["-t60", "-nstep", "hello"], b"");
    assert!(started.elapsed().as_secs() < 5, "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("synthetic-tail-token"));
}

/// # Panics
/// Panics if absent or non-regular file-backed sign-in starts preflight.
/// ´test:integration:agy-file-backed-auth-is-required-before-preflight´
#[test]
fn agy_file_backed_auth_is_required_before_preflight() {
    use std::os::unix::fs::symlink;
    for kind in ["absent", "symlink", "directory"] {
        let fixture = Fixture::new();
        let token = fixture
            .agy_home
            .join(".gemini/antigravity-cli/antigravity-oauth-token-unified");
        fs::remove_file(&token).expect("remove token");
        if kind == "symlink" {
            let target = fixture.root.path().join("valid-token");
            fs::write(&target, b"synthetic-token").expect("valid target");
            symlink(target, &token).expect("linked token");
        } else if kind == "directory" {
            fs::create_dir(&token).expect("directory token");
        }
        let output = fixture.run("start", &["-t60", "-nstep", "hello"], b"");
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .contains("agy-auth-absent: no file-backed sign-in")
        );
        assert!(!fixture.root.path().join("auth-env0").exists());
        assert!(!fixture.root.path().join("argv").exists());
    }
}

/// # Panics
/// Panics if a pure Agy step accepts an unexpected permission mode or loses its refusal.
/// ´claim:superlooplane:agy-stream-policy-refusal-reaches-durable-report´
/// ´test:integration:agy-stream-policy-refusal-reaches-durable-report´
#[test]
fn agy_stream_policy_refusal_reaches_durable_report() {
    for (case, expected) in [
        ("none", None),
        ("missing-mode", Some("agy-unexpected-permission-mode")),
        ("no-init", Some("agy-pure-undenied-action")),
        ("missing-agent", Some("agy-pure-undenied-action")),
        ("wrong-agent", Some("agy-pure-undenied-action")),
        ("plan", None),
        ("compact", None),
        ("always", Some("agy-unexpected-permission-mode")),
    ] {
        let fixture = Fixture::new();
        fixture.seed_pure_authority();
        fs::write(fixture.root.path().join("init-case"), case).expect("init marker");
        let output = fixture
            .command("start")
            .args(["-t60", "-nstep", "-P", "hello"])
            .output()
            .expect("synthetic step");
        let report = fs::read_to_string(fixture.fresh_run_dir("step").join("run-report.txt"))
            .expect("durable report");
        if let Some(code) = expected {
            assert_eq!(output.status.code(), Some(1), "{output:?}");
            assert!(report.contains("exit=1"), "{report}");
            assert!(report.contains("verdict=FAILED"), "{report}");
            assert!(report.contains(&format!(" refusal={code}\n")), "{report}");
            assert!(
                String::from_utf8_lossy(&output.stdout)
                    .contains(&format!("runtime_failure: {code}")),
                "{output:?}"
            );
            assert!(
                fs::read_to_string(fixture.fresh_run_dir("step").join("stderr.txt"))
                    .expect("durable stderr")
                    .contains(&format!("runtime_failure: {code}"))
            );
        } else {
            assert_eq!(output.status.code(), Some(0), "{output:?}");
            assert!(!report.contains(" refusal="), "{report}");
        }
    }
}

/// # Panics
/// Panics if a workspace-write step accepts a different reported permission mode.
/// ´test:integration:agy-workspace-mode-refuses-reported-drift´
#[test]
fn agy_workspace_mode_refuses_reported_drift() {
    for init_case in ["wrong-nonpure", "missing-mode", "no-init"] {
        let fixture = Fixture::new();
        fs::write(fixture.root.path().join("init-case"), init_case).expect("init marker");
        fs::write(fixture.root.path().join("result-case"), "empty-denied").expect("result marker");
        let output = fixture.run(
            "start",
            &[
                "-t60",
                "-nstep",
                "-C",
                fixture.work.to_str().expect("work"),
                "-s",
                "workspace-write",
                "hello",
            ],
            b"",
        );
        assert_eq!(output.status.code(), Some(1), "{init_case}: {output:?}");
        let run_dir = fixture.fresh_run_dir("step");
        let report = fs::read_to_string(run_dir.join("run-report.txt")).expect("durable report");
        assert!(
            report.contains("exit=1") && report.contains("verdict=FAILED"),
            "{init_case}: {report}"
        );
        assert!(
            report.contains(" refusal=agy-unexpected-permission-mode\n"),
            "{init_case}: {report}"
        );
        assert!(
            fs::read_to_string(run_dir.join("stderr.txt"))
                .expect("stderr")
                .contains("agy-unexpected-permission-mode")
        );
        assert!(String::from_utf8_lossy(&output.stdout).contains("RUN-REPORT lane=step exit=1"));
    }
}

/// # Panics
/// Panics if an unmeasured pure CLI or completed undenied edit reaches a successful report.
/// ´test:integration:agy-pure-version-and-action-refusals´
#[test]
fn agy_pure_version_and_action_refusals() {
    let version = Fixture::new();
    version.seed_pure_authority();
    fs::write(version.root.path().join("version-case"), b"9.9.9\n").expect("marker");
    let output = version
        .command("start")
        .args(["-t60", "-nstep", "-P", "hello"])
        .output()
        .expect("version refusal");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("agy-pure-unmeasured-version"));
    assert!(!version.root.path().join("argv").exists());
    let old = Fixture::new();
    old.seed_pure_authority();
    fs::write(old.root.path().join("version-case"), b"1.5.32\n").expect("old version");
    let output = old.run("start", &["-t60", "-nstep", "-P", "hello"], b"");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(!old.root.path().join("argv").exists());
    assert!(String::from_utf8_lossy(&output.stdout).contains("agy-pure-unmeasured-version"));
    assert!(
        fs::read_to_string(old.fresh_run_dir("step").join("run-report.txt"))
            .expect("report")
            .contains(" refusal=agy-pure-unmeasured-version\n")
    );
    let current = Fixture::new();
    current.seed_pure_authority();
    fs::write(current.root.path().join("version-case"), b"1.6.1\n").expect("current version");
    let output = current.run("start", &["-t60", "-nstep", "-P", "hello"], b"");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(current.root.path().join("argv").exists());
    let descendant = Fixture::new();
    descendant.seed_pure_authority();
    fs::write(descendant.root.path().join("version-descendant"), b"").expect("descendant marker");
    let started = std::time::Instant::now();
    let output = descendant.run("start", &["-t60", "-nstep", "-P", "hello"], b"");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(started.elapsed().as_secs() < 5, "{output:?}");
    for (case, expected) in [
        ("undenied", Some("agy-pure-undenied-action")),
        ("manage-task", Some("agy-pure-undenied-action")),
        ("denied", None),
        ("unknown", Some("agy-pure-undenied-action")),
        ("unnamed", Some("agy-pure-undenied-action")),
        ("readonly", None),
    ] {
        let fixture = Fixture::new();
        fixture.seed_pure_authority();
        fs::write(fixture.root.path().join("result-case"), case).expect("result case");
        let output = fixture.run("start", &["-t60", "-nstep", "-P", "hello"], b"");
        let report = fs::read_to_string(fixture.fresh_run_dir("step").join("run-report.txt"))
            .expect("report");
        if let Some(token) = expected {
            assert_eq!(output.status.code(), Some(1), "{output:?}");
            assert!(report.contains(&format!(" refusal={token}\n")), "{report}");
        } else {
            assert_eq!(output.status.code(), Some(0), "{output:?}");
        }
    }
    let dirty = Fixture::new();
    dirty.seed_pure_authority();
    fs::write(dirty.root.path().join("dirty-cwd"), b"").expect("dirty marker");
    let output = dirty.run("start", &["-t60", "-nstep", "-P", "hello"], b"");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(
        fs::read_to_string(dirty.fresh_run_dir("step").join("run-report.txt"))
            .expect("report")
            .contains(" refusal=agy-pure-undenied-action\n")
    );
}

/// # Panics
/// Panics if host home selection loses its distinct refusal classes.
/// ´test:integration:agy-home-selection-refusals-stay-classed´
#[test]
fn agy_home_selection_refusals_stay_classed() {
    let fixture = Fixture::new();
    let mismatch = fixture
        .command("start")
        .args(["-t60", "hello"])
        .env("AGY_HOME", fixture.root.path().join("other"))
        .output()
        .expect("mismatch");
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("agy-home-mismatch"));

    let fixture = Fixture::new();
    fs::remove_dir_all(&fixture.agy_home).expect("remove synthetic home");
    let absent = fixture
        .command("start")
        .args(["-t60", "hello"])
        .output()
        .expect("absent");
    assert!(String::from_utf8_lossy(&absent.stderr).contains("agy-home-absent"));

    let fixture = Fixture::new();
    let unregistered = fixture
        .command("start")
        .args(["-t60", "hello"])
        .env("LANE_RUNS_ROOT", fixture.root.path().join("unregistered"))
        .output()
        .expect("unregistered");
    assert!(String::from_utf8_lossy(&unregistered.stderr).contains("agy-home-unregistered-loop"));

    let fixture = Fixture::new();
    let run_dir = fixture.run_dir("R");
    fs::create_dir_all(&run_dir).expect("resume run");
    let root_mismatch = fixture
        .command("resume")
        .args([
            "-t60",
            "-r",
            "session-1",
            "-d",
            run_dir.to_str().expect("run"),
            "hello",
        ])
        .env("LANE_RUNS_ROOT", fixture.root.path().join("other-runs"))
        .output()
        .expect("root mismatch");
    assert!(String::from_utf8_lossy(&root_mismatch.stderr).contains("agy-home-runs-root-mismatch"));
}

/// # Panics
/// Panics if ordinary charter delivery fails to refuse or repair its boundary cases.
/// ´test:integration:agy-ordinary-charter-link-is-managed´
#[test]
fn agy_ordinary_charter_link_is_managed() {
    let fixture = Fixture::new();
    let charter = fixture
        .home
        .join(".local/share/orchestration-instance/docs/tools/worker-charter.md");
    let link = fixture.agy_home.join(".gemini/AGENTS.md");
    let first = fixture.run("start", &["-t60", "-nfirst", "hello"], b"");
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    assert_eq!(
        fs::read_to_string(fixture.root.path().join("step-umask")).expect("child umask"),
        "0077\n"
    );
    assert_eq!(
        fs::read_to_string(fixture.root.path().join("auth-umask")).expect("auth umask"),
        "0077\n"
    );
    assert_eq!(fs::read_link(&link).expect("managed link"), charter);

    fs::remove_file(&link).expect("remove managed link");
    std::os::unix::fs::symlink("/missing/old-charter", &link).expect("stale link");
    let repaired = fixture.run("start", &["-t60", "-nsecond", "hello"], b"");
    assert_eq!(repaired.status.code(), Some(0), "{repaired:?}");
    assert_eq!(fs::read_link(&link).expect("repaired link"), charter);

    fs::remove_file(&charter).expect("remove source");
    let absent = fixture.run("start", &["-t60", "-nthird", "hello"], b"");
    assert_ne!(absent.status.code(), Some(0));
    assert!(
        fs::read_to_string(fixture.fresh_run_dir("third").join("run-report.txt"))
            .expect("report")
            .contains("refusal=agy-charter-source")
    );
    assert_eq!(fs::read_link(&link).expect("retained link"), charter);

    fs::write(&charter, b"restored\n").expect("restore source");
    fs::remove_file(&link).expect("remove link");
    fs::write(&link, b"unexpected\n").expect("wrong object");
    let wrong = fixture.run("start", &["-t60", "-nfourth", "hello"], b"");
    assert_ne!(wrong.status.code(), Some(0));
    assert!(
        fs::read_to_string(fixture.fresh_run_dir("fourth").join("run-report.txt"))
            .expect("report")
            .contains("refusal=agy-charter-link")
    );
    assert_eq!(fs::read(&link).expect("retained object"), b"unexpected\n");

    fs::remove_file(&link).expect("remove wrong object");
    fs::set_permissions(&charter, fs::Permissions::from_mode(0o000)).expect("unreadable charter");
    let unreadable = fixture.run("start", &["-t60", "-nfifth", "hello"], b"");
    assert_ne!(unreadable.status.code(), Some(0));
    assert!(
        fs::read_to_string(fixture.fresh_run_dir("fifth").join("run-report.txt"))
            .expect("report")
            .contains("refusal=agy-charter-source")
    );

    fs::set_permissions(&charter, fs::Permissions::from_mode(0o644)).expect("restore mode");
    fs::set_permissions(
        fixture.agy_home.join(".gemini"),
        fs::Permissions::from_mode(0o770),
    )
    .expect("unsafe mode");
    let unsafe_mode = fixture.run("start", &["-t60", "-nsixth", "hello"], b"");
    assert_ne!(unsafe_mode.status.code(), Some(0));
    assert!(
        fs::read_to_string(fixture.fresh_run_dir("sixth").join("run-report.txt"))
            .expect("report")
            .contains("refusal=agy-gemini-unsafe")
    );
    fs::set_permissions(
        fixture.agy_home.join(".gemini"),
        fs::Permissions::from_mode(0o700),
    )
    .expect("restore gemini mode");

    let substituted = fixture.home.join("custom-worker-charter.md");
    fs::write(&substituted, b"substituted\n").expect("alternate charter");
    let codex = fixture.agy_home.with_file_name("codex");
    fs::create_dir_all(&codex).expect("codex home");
    std::os::unix::fs::symlink(&substituted, codex.join("AGENTS.md")).expect("alternate link");
    let seventh = fixture.run("start", &["-t60", "-nseventh", "hello"], b"");
    assert_eq!(seventh.status.code(), Some(0), "{seventh:?}");
    assert_eq!(fs::read_link(&link).expect("instance link"), charter);
    fs::set_permissions(&fixture.agy_home, fs::Permissions::from_mode(0o770))
        .expect("unsafe home mode");
    let unsafe_home = fixture.run("start", &["-t60", "-neighth", "hello"], b"");
    assert_ne!(unsafe_home.status.code(), Some(0));
    assert!(
        fs::read_to_string(fixture.fresh_run_dir("eighth").join("run-report.txt"))
            .expect("report")
            .contains("refusal=agy-home-unsafe")
    );
}

/// # Panics
/// Panics if pure preparation reads or seeds the ordinary charter.
/// ´test:integration:agy-pure-excludes-ordinary-charter´
#[test]
fn agy_pure_excludes_ordinary_charter() {
    let fixture = Fixture::new();
    let charter = fixture
        .home
        .join(".local/share/orchestration-instance/docs/tools/worker-charter.md");
    fs::remove_file(charter).expect("remove ordinary source");
    fixture.seed_pure_authority();
    let output = fixture.run("start", &["-t60", "-npure", "-P", "hello"], b"");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(
        !fixture
            .fresh_run_dir("pure")
            .join("agy-pure-home/.gemini/AGENTS.md")
            .exists()
    );
}

/// # Panics
/// Panics if a resume loses its conversation, or a terminal error succeeds.
/// ´test:integration:resume-and-terminal-states´
#[test]
fn resume_and_terminal_states() {
    let fixture = Fixture::new();
    let first = fixture.run("start", &["-t60", "-nstep", "-"], b"first");
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    let run_dir = fixture.fresh_run_dir("step");
    fs::write(fixture.root.path().join("result-case"), b"error").expect("result marker");
    let mut resumed = fixture.command("resume");
    let output = resumed
        .args([
            "-t60",
            "-r",
            "session-1",
            "-d",
            run_dir.to_str().expect("run"),
            "-nnext",
            "second",
        ])
        .output()
        .expect("resume");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(fixture.argv().contains("-r\nsession-1\n"));
    assert!(String::from_utf8_lossy(&output.stdout).contains("exit=1"));
    assert_eq!(
        fs::read(run_dir.join("last-message.txt")).expect("message"),
        b"failure"
    );
    let status = Command::new(driver())
        .args(["driver", "status", run_dir.to_str().expect("run")])
        .output()
        .expect("status");
    assert!(String::from_utf8_lossy(&status.stdout).contains("FAILED"));
    let follow = Command::new(driver())
        .args(["driver", "follow", run_dir.to_str().expect("run")])
        .output()
        .expect("follow");
    assert_eq!(follow.status.code(), Some(0), "{follow:?}");
    assert!(String::from_utf8_lossy(&follow.stdout).contains("\"kind\":\"finished\""));
    assert!(run_dir.join(".finished-step.json").exists());
}

/// # Panics
/// Panics if a denied headless read silently completes an empty Agy turn.
/// ´test:integration:agy-empty-denied-result-refuses´
#[test]
#[allow(clippy::too_many_lines)]
fn agy_empty_denied_result_refuses() {
    let fixture = Fixture::new();
    fs::write(fixture.root.path().join("result-case"), b"empty-denied").expect("result marker");
    let output = fixture.run(
        "start",
        &[
            "-t60",
            "-nstep",
            "-C",
            fixture.work.to_str().expect("work"),
            "-s",
            "workspace-write",
            "hello",
        ],
        b"",
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let run_dir = fixture.fresh_run_dir("step");
    let report = fs::read_to_string(run_dir.join("run-report.txt")).expect("report");
    assert!(report.contains("exit=1"), "{report}");
    assert!(report.contains("verdict=FAILED"), "{report}");
    assert!(
        report.contains(" refusal=agy-denied-action-empty-result\n"),
        "{report}"
    );
    assert!(report.contains(" denied_actions=1"), "{report}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("RUN-REPORT lane=step exit=1"));
    let stderr = fs::read_to_string(run_dir.join("stderr.txt")).expect("stderr evidence");
    assert!(stderr.contains("denied_actions=[read_file]"), "{stderr}");
    assert!(!run_dir.join("last-message.txt").exists());

    let whitespace = Fixture::new();
    fs::write(
        whitespace.root.path().join("result-case"),
        b"whitespace-denied",
    )
    .expect("whitespace marker");
    let output = whitespace.run(
        "start",
        &[
            "-t60",
            "-nstep",
            "-C",
            whitespace.work.to_str().expect("work"),
            "-s",
            "workspace-write",
            "hello",
        ],
        b"",
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report = fs::read_to_string(whitespace.fresh_run_dir("step").join("run-report.txt"))
        .expect("whitespace report");
    assert!(
        report.contains(" refusal=agy-denied-action-empty-result\n"),
        "{report}"
    );
    assert!(
        !whitespace
            .fresh_run_dir("step")
            .join("last-message.txt")
            .exists()
    );

    let pure = Fixture::new();
    pure.seed_pure_authority();
    fs::write(pure.root.path().join("result-case"), b"empty-denied").expect("pure marker");
    let output = pure.run("start", &["-t60", "-nstep", "-P", "hello"], b"");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report =
        fs::read_to_string(pure.fresh_run_dir("step").join("run-report.txt")).expect("pure report");
    assert!(
        report.contains(" refusal=agy-denied-action-empty-result\n"),
        "{report}"
    );

    let resume = Fixture::new();
    let first = resume.run(
        "start",
        &[
            "-t60",
            "-nstep",
            "-C",
            resume.work.to_str().expect("work"),
            "-s",
            "workspace-write",
            "hello",
        ],
        b"",
    );
    assert_eq!(first.status.code(), Some(0), "{first:?}");
    fs::write(resume.root.path().join("result-case"), b"empty-denied").expect("resume marker");
    let run_dir = resume.fresh_run_dir("step");
    let output = resume.run(
        "resume",
        &[
            "-t60",
            "-r",
            "session-1",
            "-d",
            run_dir.to_str().expect("run"),
            "-nnext",
            "-C",
            resume.work.to_str().expect("work"),
            "-s",
            "workspace-write",
            "hello",
        ],
        b"",
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report = fs::read_to_string(run_dir.join("run-report.txt")).expect("resume report");
    assert!(
        report.contains(" refusal=agy-denied-action-empty-result\n"),
        "{report}"
    );

    for (case, expected_message) in [
        ("delta-denied", b"delta answer".as_slice()),
        ("answered-denied", b"final answer".as_slice()),
    ] {
        let fixture = Fixture::new();
        fs::write(fixture.root.path().join("result-case"), case).expect("result marker");
        let output = fixture.run(
            "start",
            &[
                "-t60",
                "-nstep",
                "-C",
                fixture.work.to_str().expect("work"),
                "-s",
                "workspace-write",
                "hello",
            ],
            b"",
        );
        assert_eq!(output.status.code(), Some(0), "{case}: {output:?}");
        let run_dir = fixture.fresh_run_dir("step");
        assert_eq!(
            fs::read(run_dir.join("last-message.txt")).expect("message"),
            expected_message
        );
        let stderr = fs::read_to_string(run_dir.join("stderr.txt")).expect("stderr");
        assert!(
            stderr.contains("denied_actions=[read_file]"),
            "{case}: {stderr}"
        );
    }

    let empty = Fixture::new();
    fs::write(empty.root.path().join("result-case"), b"empty-allowed").expect("empty marker");
    let output = empty.run(
        "start",
        &[
            "-t60",
            "-nstep",
            "-C",
            empty.work.to_str().expect("work"),
            "-s",
            "workspace-write",
            "hello",
        ],
        b"",
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let run_dir = empty.fresh_run_dir("step");
    assert!(!run_dir.join("last-message.txt").exists());
    let stderr = fs::read_to_string(run_dir.join("stderr.txt")).unwrap_or_default();
    assert!(!stderr.contains("denied_actions="), "{stderr}");

    let failed = Fixture::new();
    fs::write(failed.root.path().join("result-case"), b"error-denied").expect("error marker");
    let output = failed.run(
        "start",
        &[
            "-t60",
            "-nstep",
            "-C",
            failed.work.to_str().expect("work"),
            "-s",
            "workspace-write",
            "hello",
        ],
        b"",
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr =
        fs::read_to_string(failed.fresh_run_dir("step").join("stderr.txt")).unwrap_or_default();
    assert!(!stderr.contains("denied_actions="), "{stderr}");
    assert!(
        !String::from_utf8_lossy(&output.stdout)
            .contains("child stderr: agy-lane: denied_actions=")
    );

    let nonzero = Fixture::new();
    fs::write(
        nonzero.root.path().join("result-case"),
        b"nonzero-success-denied",
    )
    .expect("nonzero marker");
    let output = nonzero.run(
        "start",
        &[
            "-t60",
            "-nstep",
            "-C",
            nonzero.work.to_str().expect("work"),
            "-s",
            "workspace-write",
            "hello",
        ],
        b"",
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr =
        fs::read_to_string(nonzero.fresh_run_dir("step").join("stderr.txt")).unwrap_or_default();
    let events = fs::read_to_string(nonzero.fresh_run_dir("step").join("events.jsonl"))
        .expect("nonzero terminal events");
    assert!(events.contains("\"status\":\"SUCCESS\""), "{events}");
    let report = fs::read_to_string(nonzero.fresh_run_dir("step").join("run-report.txt"))
        .expect("nonzero report");
    assert!(!report.contains("refusal="), "{report}");
    assert!(!stderr.contains("denied_actions="), "{stderr}");
    assert!(
        !String::from_utf8_lossy(&output.stdout)
            .contains("child stderr: agy-lane: denied_actions=")
    );

    let danger = Fixture::new();
    fs::write(danger.root.path().join("result-case"), b"empty-denied").expect("danger marker");
    let output = danger.run(
        "start",
        &[
            "-t60",
            "-nstep",
            "-C",
            danger.work.to_str().expect("work"),
            "-s",
            "danger-full-access",
            "hello",
        ],
        b"",
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report = fs::read_to_string(danger.fresh_run_dir("step").join("run-report.txt"))
        .expect("danger report");
    assert!(
        report.contains(" refusal=agy-denied-action-empty-result\n"),
        "{report}"
    );
}

/// # Panics
/// Panics if the pure home exposes stale instructions or the unfinished event is treated as terminal.
/// ´test:integration:pure-home-and-unfinished-result´
#[test]
#[allow(clippy::too_many_lines)]
fn pure_home_and_unfinished_result() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.agy_home.join(".gemini/antigravity-cli")).expect("source auth");
    for name in ["installation_id", "jetski_state.pbtxt"] {
        fs::write(
            fixture.agy_home.join(".gemini/antigravity-cli").join(name),
            format!("synthetic-{name}"),
        )
        .expect("source authority");
    }
    let output = fixture.run(
        "start",
        &["-t60", "-nstep", "-P", "-s", "danger-full-access", "hello"],
        b"",
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(
        fixture
            .argv()
            .contains("--mode\nplan\n--sandbox\n--disable-slash-commands\n")
    );
    assert!(fixture.argv().starts_with("--no-server\n"));
    assert!(fixture.argv().contains("--agent\nsuperloop-pure\n"));
    assert_eq!(
        fs::read(fixture.root.path().join("all-modes")).expect("pure directory modes"),
        b"700\n700\n700\n700\n700\n700\n700\n"
    );
    let run_dir = fixture.fresh_run_dir("step");
    let pure = run_dir.join("agy-pure-home");
    assert!(
        !pure
            .join(".gemini/config/agents/superloop-pure.md")
            .exists()
    );
    assert_eq!(
        fs::read(fixture.root.path().join("agent-mode")).expect("agent mode"),
        b"600\n"
    );
    let agent_text =
        fs::read_to_string(fixture.root.path().join("agent-text")).expect("agent text");
    assert!(agent_text.contains("tools: []\nexcludeDefaultComponents: true\n"));
    assert_eq!(
        fs::metadata(run_dir.join("cwd"))
            .expect("pure cwd")
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert!(!fixture.agy_home.join(".agy-pure").exists());
    assert!(
        pure.join(".gemini/antigravity-cli/conversations/session-1.db")
            .exists()
    );
    let copy_metadata = fs::read_to_string(fixture.root.path().join("copy-metadata"))
        .expect("copy metadata captured by child");
    let fields = copy_metadata.split_whitespace().collect::<Vec<_>>();
    assert_eq!(fields[1], "400");
    assert_ne!(
        fields[0],
        fs::metadata(
            fixture
                .agy_home
                .join(".gemini/antigravity-cli/jetski_state.pbtxt")
        )
        .expect("source metadata")
        .ino()
        .to_string()
    );
    assert_eq!(
        fs::read(fixture.root.path().join("copy-bytes")).expect("copied bytes"),
        b"synthetic-jetski_state.pbtxt"
    );
    for name in ["installation_id", "jetski_state.pbtxt"] {
        let source = fixture.agy_home.join(".gemini/antigravity-cli").join(name);
        let source_before = fs::metadata(&source).expect("source metadata");
        let source_after = fs::metadata(&source).expect("unchanged source metadata");
        assert_eq!(source_before.ino(), source_after.ino());
        assert_eq!(
            source_before.modified().expect("before mtime"),
            source_after.modified().expect("after mtime")
        );
    }
    for name in [
        "jetski_state.pbtxt",
        "installation_id",
        "antigravity-oauth-token",
        "antigravity-oauth-token-unified",
        "antigravity-oauth-token-unified-session",
    ] {
        assert!(
            !pure.join(".gemini/antigravity-cli").join(name).exists(),
            "{name}"
        );
    }
    assert!(!run_dir.join("agy-runtime").exists());
    assert!(!run_dir.join("agy-tmp").exists());
    fs::write(
        pure.join(".gemini/antigravity-cli/antigravity-oauth-token"),
        b"stale",
    )
    .expect("stale token");
    let resumed = fixture.run(
        "resume",
        &[
            "-t60",
            "-r",
            "session-1",
            "-d",
            run_dir.to_str().expect("run"),
            "-P",
            "hello",
        ],
        b"",
    );
    assert_eq!(resumed.status.code(), Some(0), "{resumed:?}");
    assert!(fixture.argv().contains("--agent\nsuperloop-pure\n"));
    assert!(!fixture.root.path().join("saw-plain-token").exists());
    assert!(
        pure.join(".gemini/antigravity-cli/conversations/session-1.db")
            .exists()
    );
    assert!(
        !pure
            .join(".gemini/antigravity-cli/antigravity-oauth-token-unified")
            .exists()
    );
    let refused = Fixture::new();
    refused.seed_pure_authority();
    let initial = refused.run("start", &["-t60", "-nstep", "-P", "hello"], b"");
    assert_eq!(initial.status.code(), Some(0), "{initial:?}");
    let refused_run = refused.fresh_run_dir("step");
    let refused_pure = refused_run.join("agy-pure-home");
    fs::write(refused_pure.join("AGENTS.md"), b"synthetic instruction").expect("instruction");
    let output = refused.run(
        "resume",
        &[
            "-t60",
            "-r",
            "session-1",
            "-d",
            refused_run.to_str().expect("run"),
            "-P",
            "hello",
        ],
        b"",
    );
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(
        !fs::read_to_string(refused.root.path().join("spawn-pure-files"))
            .expect("spawn files")
            .contains("AGENTS.md")
    );
    assert!(!refused_pure.join("AGENTS.md").exists());
    assert!(
        refused_pure
            .join(".gemini/antigravity-cli/conversations/session-1.db")
            .exists()
    );
    assert!(
        !refused_pure
            .join(".gemini/antigravity-cli/antigravity-oauth-token-unified")
            .exists()
    );
    let fixture = Fixture::new();
    fs::write(fixture.root.path().join("result-case"), b"truncated").expect("result marker");
    let output = fixture
        .command("start")
        .args(["-t60", "-nstep", "hello"])
        .output()
        .expect("unfinished result");
    assert!(!output.stdout.is_empty(), "{output:?}");
    assert_eq!(
        fs::read(fixture.fresh_run_dir("step").join("last-message.txt")).expect("delta fallback"),
        b"delta answer"
    );
}

/// # Panics
/// Panics if absent or linked pure authority starts a child or loses its refusal code.
/// ´test:integration:pure-authority-refuses-missing-and-linked-sources-before-spawn´
#[test]
fn pure_authority_refuses_missing_and_linked_sources_before_spawn() {
    use std::os::unix::fs::symlink;

    for (name, linked) in [
        ("jetski_state.pbtxt", false),
        ("installation_id", false),
        ("jetski_state.pbtxt", true),
        ("installation_id", true),
    ] {
        let fixture = Fixture::new();
        let source = fixture.agy_home.join(".gemini/antigravity-cli");
        fs::create_dir_all(&source).expect("source directory");
        let valid = fixture.root.path().join("linked-authority");
        fs::write(&valid, b"synthetic authority").expect("valid symlink target");
        for authority in ["jetski_state.pbtxt", "installation_id"] {
            if authority == name && !linked {
                continue;
            }
            let path = source.join(authority);
            if authority == name {
                symlink(fixture.root.path().join("linked-authority"), path).expect("linked source");
            } else {
                fs::write(path, b"synthetic authority").expect("regular source");
            }
        }
        let output = fixture.run("start", &["-t60", "-nstep", "-P", "hello"], b"");
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(!fixture.root.path().join("argv").exists());
        assert!(String::from_utf8_lossy(&output.stdout).contains("agy-pure-custody-incomplete"));
        if linked {
            let detail = String::from_utf8_lossy(&output.stdout);
            assert!(detail.contains(name), "{detail}");
            assert!(!detail.contains("is absent"), "{detail}");
        }
        let report = fs::read_to_string(fixture.fresh_run_dir("step").join("run-report.txt"))
            .expect("durable refusal");
        assert!(
            report.contains(" refusal=agy-pure-custody-incomplete\n"),
            "{report}"
        );
    }
    for linked in [".gemini", "antigravity-cli"] {
        let fixture = Fixture::new();
        let gemini = fixture.agy_home.join(".gemini");
        let target = fixture.root.path().join("valid-gemini");
        let target_cli = target.join("antigravity-cli");
        fs::create_dir_all(&target_cli).expect("valid linked directory");
        for name in [
            "jetski_state.pbtxt",
            "installation_id",
            "antigravity-oauth-token-unified",
        ] {
            fs::write(target_cli.join(name), b"synthetic authority").expect("target authority");
        }
        if linked == ".gemini" {
            fs::remove_dir_all(&gemini).expect("remove seeded gemini");
            symlink(&target, &gemini).expect("linked gemini");
        } else {
            fs::remove_dir_all(gemini.join("antigravity-cli")).expect("remove seeded cli");
            symlink(&target_cli, gemini.join("antigravity-cli")).expect("linked cli");
        }
        let output = fixture.run("start", &["-t60", "-nstep", "-P", "hello"], b"");
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains(linked));
        assert!(!String::from_utf8_lossy(&output.stdout).contains("is absent"));
        assert!(!fixture.root.path().join("argv").exists());
        assert!(
            fs::read_to_string(fixture.fresh_run_dir("step").join("run-report.txt"))
                .expect("report")
                .contains(" refusal=agy-pure-custody-incomplete\n")
        );
    }
}

/// # Panics
/// Panics if a FIFO or directory authority blocks or reaches the child.
/// ´test:integration:agy-pure-authority-refuses-nonregular-leaves´
#[test]
fn agy_pure_authority_refuses_nonregular_leaves() {
    for kind in ["fifo", "directory"] {
        let fixture = Fixture::new();
        fixture.seed_pure_authority();
        let leaf = fixture
            .agy_home
            .join(".gemini/antigravity-cli/jetski_state.pbtxt");
        fs::remove_file(&leaf).expect("remove seeded authority");
        if kind == "fifo" {
            nix::unistd::mkfifo(
                &leaf,
                nix::sys::stat::Mode::S_IRUSR | nix::sys::stat::Mode::S_IWUSR,
            )
            .expect("fifo");
        } else {
            fs::create_dir(&leaf).expect("directory");
        }
        let started = std::time::Instant::now();
        let output = fixture.run("start", &["-t60", "-nstep", "-P", "hello"], b"");
        assert!(started.elapsed().as_secs() < 5, "{output:?}");
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("agy-pure-custody-incomplete"));
        assert!(!fixture.root.path().join("argv").exists());
    }
}

/// # Panics
/// Panics if a linked pure-home component redirects cleanup into the registered authority.
/// ´test:integration:agy-pure-cleanup-refuses-linked-destination´
#[test]
fn agy_pure_cleanup_refuses_linked_destination() {
    use std::os::unix::fs::symlink;
    for component in ["agy-pure-home", ".gemini", "antigravity-cli"] {
        let fixture = Fixture::new();
        fixture.seed_pure_authority();
        let initial = fixture.run("start", &["-t60", "-nstep", "-P", "hello"], b"");
        assert_eq!(initial.status.code(), Some(0), "{initial:?}");
        let run_dir = fixture.fresh_run_dir("step");
        let source = fixture.agy_home.join(".gemini/antigravity-cli");
        let (destination, target) = match component {
            "agy-pure-home" => (run_dir.join("agy-pure-home"), fixture.agy_home.clone()),
            ".gemini" => (
                run_dir.join("agy-pure-home/.gemini"),
                fixture.agy_home.join(".gemini"),
            ),
            _ => (
                run_dir.join("agy-pure-home/.gemini/antigravity-cli"),
                source.clone(),
            ),
        };
        fs::remove_dir_all(&destination).expect("replace pure component");
        symlink(&target, &destination).expect("linked pure component");
        let output = fixture.run(
            "resume",
            &[
                "-t60",
                "-r",
                "session-1",
                "-d",
                run_dir.to_str().expect("run"),
                "-P",
                "hello",
            ],
            b"",
        );
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stdout).contains("agy-pure-custody-incomplete"));
        for (name, bytes) in [
            (
                "jetski_state.pbtxt",
                b"synthetic-jetski_state.pbtxt".as_slice(),
            ),
            ("installation_id", b"synthetic-installation_id".as_slice()),
            (
                "antigravity-oauth-token-unified",
                b"synthetic-token".as_slice(),
            ),
        ] {
            assert_eq!(
                fs::read(source.join(name)).expect("registered source"),
                bytes
            );
        }
    }
}

/// # Panics
/// Panics if the host-only backend advertises the boxed runtime contract.
/// ´test:integration:boxed-contract-is-unavailable´
#[test]
fn boxed_contract_is_unavailable() {
    let output = Command::new(driver())
        .args(["driver", "start", "--backend", "agy", "--runtime-contract"])
        .env_clear()
        .output()
        .expect("runtime query");
    assert_ne!(output.status.code(), Some(0), "{output:?}");
    assert_ne!(output.stdout, b"boxed-runtime 1\n");
}

/// # Panics
/// Panics if a boxed marker reaches run allocation through a registered Agy home.
/// ´test:integration:agy-boxed-markers-refuse-before-run-allocation´
#[test]
fn agy_boxed_markers_refuse_before_run_allocation() {
    for key in ["LANE_RUN_DIR", "LANE_BOXED_RUNTIME"] {
        let fixture = Fixture::new();
        let output = fixture
            .command("start")
            .args(["-t60", "-nstep", "hello"])
            .env(key, "synthetic-box")
            .output()
            .expect("boxed refusal");
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(String::from_utf8_lossy(&output.stderr).contains("backend-unavailable"));
        assert!(!fixture.runs.exists());
    }
}

/// # Panics
/// Panics if read-only monitors fail to recognize a live Agy driver lock.
/// ´test:integration:monitors-recognize-live-agy-lock´
#[test]
fn monitors_recognize_live_agy_lock() {
    let fixture = Fixture::new();
    let run_dir = fixture.run_dir("active");
    fs::create_dir_all(&run_dir).expect("run directory");
    fs::write(
        run_dir.join(".agy-lane.lock"),
        format!("{}\n", std::process::id()),
    )
    .expect("driver lock");
    fs::write(run_dir.join(".step-name"), b"active\n").expect("step");
    fs::write(
        run_dir.join("events.jsonl"),
        b"{\"event\":\"step_update\",\"step_update\":{}}\n",
    )
    .expect("events");
    let follow = Command::new(driver())
        .args([
            "driver",
            "follow",
            run_dir.to_str().expect("run"),
            "--wait",
            "0",
        ])
        .output()
        .expect("follow");
    assert_eq!(follow.status.code(), Some(0), "{follow:?}");
    assert!(
        String::from_utf8_lossy(&follow.stdout).contains(".agy-lane.lock"),
        "{follow:?}"
    );
    let status = Command::new(driver())
        .args(["driver", "status", run_dir.to_str().expect("run")])
        .output()
        .expect("status");
    assert_eq!(status.status.code(), Some(0), "{status:?}");
    assert!(
        String::from_utf8_lossy(&status.stdout).contains("last=step_update"),
        "{status:?}"
    );
}
