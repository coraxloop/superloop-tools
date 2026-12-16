//! Host Agy driver contracts exercised with a synthetic executable.

use std::fs;
use std::io::Write as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const MOCK: &[u8] = br#"#!/bin/sh
MOCK_ROOT=${0%/*}
if [ "$1" = login ] && [ "$2" = --status ]; then
  printf '%s\n' "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$BROWSER" "$SUPERLOOP_HEADLESS_LANE" "${ANTIGRAVITY_CSRF_TOKEN:-}" "${ANTIGRAVITY_OTHER:-}" "$XDG_RUNTIME_DIR" "$TMPDIR" "${DBUS_SESSION_BUS_ADDRESS:-}" "${DISPLAY:-}" "${WAYLAND_DISPLAY:-}" "${GOOGLE_APPLICATION_CREDENTIALS:-}" "${GEMINI_API_KEY:-}" "${AGY_ADC_AUTH:-}" > "$MOCK_ROOT/auth-environment"
  if [ -f "$MOCK_ROOT/login-delay" ]; then sleep 10; fi
  if [ -f "$MOCK_ROOT/login-fail" ]; then printf '%s\n' 'synthetic sign-in absent' >&2; exit 1; fi
  exit 0
fi
printf '%s\n' "$@" > "$MOCK_ROOT/argv"
if [ -f "$HOME/.gemini/antigravity-cli/jetski_state.pbtxt" ]; then
  stat -c '%i %a' "$HOME/.gemini/antigravity-cli/jetski_state.pbtxt" > "$MOCK_ROOT/copy-metadata"
  cat "$HOME/.gemini/antigravity-cli/jetski_state.pbtxt" > "$MOCK_ROOT/copy-bytes"
fi
printf '%s\n' "$HOME" "$XDG_CONFIG_HOME" "$XDG_DATA_HOME" "$XDG_STATE_HOME" "$XDG_CACHE_HOME" "$BROWSER" "$SUPERLOOP_HEADLESS_LANE" "${ANTIGRAVITY_CSRF_TOKEN:-}" "${ANTIGRAVITY_OTHER:-}" "$XDG_RUNTIME_DIR" "$TMPDIR" "${DBUS_SESSION_BUS_ADDRESS:-}" "${DISPLAY:-}" "${WAYLAND_DISPLAY:-}" "${GOOGLE_APPLICATION_CREDENTIALS:-}" "${GEMINI_API_KEY:-}" "${AGY_ADC_AUTH:-}" > "$MOCK_ROOT/environment"
cat > "$MOCK_ROOT/input"
MOCK_INIT_CASE=none
if [ -f "$MOCK_ROOT/init-case" ]; then MOCK_INIT_CASE=$(cat "$MOCK_ROOT/init-case"); fi
case "$MOCK_INIT_CASE" in
  plan) printf '%s\n' '{"event":"init","conversation_id":"session-1","init":{"permission_mode":"request-review","expanded_commands":[{"name":"plan","type":"system"}]}}' ;;
  compact) printf '%s\n' '{"event":"init","conversation_id":"session-1","init":{"permission_mode":"request-review","expanded_commands":[{"name":"compact","type":"system"}]}}' ;;
  always) printf '%s\n' '{"event":"init","conversation_id":"session-1","init":{"permission_mode":"always-proceed"}}' ;;
  *) printf '%s\n' '{"event":"init","conversation_id":"session-1"}' ;;
esac
printf '%s\n' '{"event":"step_update","step_update":{"step_index":1,"step_type":"agent_response","text_delta":"delta answer"}}'
MOCK_RESULT=success
if [ -f "$MOCK_ROOT/result-case" ]; then MOCK_RESULT=$(cat "$MOCK_ROOT/result-case"); fi
case "$MOCK_RESULT" in
  success) printf '%s\n' '{"event":"result","result":{"conversation_id":"session-1","status":"SUCCESS","response":"final answer\n","duration_seconds":1.25}}' ;;
  error) printf '%s\n' '{"event":"result","result":{"conversation_id":"session-1","status":"ERROR","response":"failure","duration_seconds":0.5}}' ;;
  truncated) printf '%s' '{"event":"result"' ;;
esac
"#;

fn driver() -> &'static Path {
    Path::new(env!("CARGO_BIN_EXE_superloop-lane"))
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
        let mut command = Command::new(driver);
        command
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
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(prompt)
            .expect("prompt");
        child.wait_with_output().expect("driver output")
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
            "--mode\naccept-edits\n--sandbox\n--disable-slash-commands\n",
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
        assert!(
            argv.starts_with("--input-format\nstream-json\n--output-format\nstream-json\n"),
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
}

/// # Panics
/// Panics if a pure Agy step accepts an unexpected permission mode or loses its refusal.
/// ´claim:superlooplane:agy-stream-policy-refusal-reaches-durable-report´
/// ´test:integration:agy-stream-policy-refusal-reaches-durable-report´
#[test]
fn agy_stream_policy_refusal_reaches_durable_report() {
    for (case, expected) in [
        ("none", None),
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
/// Panics if the pure home exposes instructions or the unfinished event is treated as terminal.
/// ´test:integration:pure-home-and-unfinished-result´
#[test]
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
    let run_dir = fixture.fresh_run_dir("step");
    let pure = run_dir.join("agy-pure-home");
    assert!(!fixture.agy_home.join(".agy-pure").exists());
    assert!(!pure.exists());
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
    assert!(!pure.exists());
    let argv_before = fixture.argv();
    fs::create_dir_all(&pure).expect("pure home for refusal");
    fs::write(pure.join("AGENTS.md"), b"synthetic instruction").expect("instruction");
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
    assert_ne!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(String::from_utf8_lossy(&output.stdout).contains("agy-pure-custody-incomplete"));
    assert!(
        fs::read_to_string(run_dir.join("run-report.txt"))
            .expect("durable pure refusal")
            .contains(" refusal=agy-pure-custody-incomplete\n")
    );
    assert_eq!(fixture.argv(), argv_before);
    assert!(!pure.exists());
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
        if linked == ".gemini" {
            symlink(fixture.root.path(), &gemini).expect("linked gemini");
        } else {
            fs::create_dir(&gemini).expect("gemini");
            symlink(fixture.root.path(), gemini.join("antigravity-cli")).expect("linked cli");
        }
        let output = fixture.run("start", &["-t60", "-nstep", "-P", "hello"], b"");
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(!fixture.root.path().join("argv").exists());
        assert!(
            fs::read_to_string(fixture.fresh_run_dir("step").join("run-report.txt"))
                .expect("report")
                .contains(" refusal=agy-pure-custody-incomplete\n")
        );
        assert!(!fixture.fresh_run_dir("step").join("agy-pure-home").exists());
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
