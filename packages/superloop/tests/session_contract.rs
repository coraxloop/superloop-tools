use std::fs;
use std::io::Write as _;
use std::process::{Command, Stdio};

fn command(home: &std::path::Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_superloop"));
    command
        .env_clear()
        .env("HOME", home)
        .env("PWD", home)
        .current_dir(home);
    command
}

/// Status reads both session toggles without creating their absent state.
/// ´claim:session:status-keeps-absent-state-absent´
/// ´test:integration:session-status-does-not-create-absent-state´
#[test]
fn session_status_does_not_create_absent_state() {
    let home = tempfile::tempdir().expect("fixture");
    for subject in ["heartbeat", "orchestrator"] {
        let output = command(home.path()).arg(subject).output().expect("status");
        assert!(
            output.status.success(),
            "{subject}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let status = String::from_utf8_lossy(&output.stdout);
        assert!(status.contains("[claude]"));
        assert!(status.contains("[antigravity]"));
        assert!(!home.path().join(".local").exists());
    }
}

/// A later failed timer result wins in the neutral decision, and malformed delays remain violations.
/// ´claim:session:repeated-timer-result-and-unprompted-arm´
/// ´test:integration:neutral-heartbeat-repeated-result-and-missing-delay´
#[test]
fn neutral_heartbeat_repeated_result_and_missing_delay() {
    let home = tempfile::tempdir().expect("fixture");
    assert!(
        command(home.path())
            .args(["heartbeat", "on", "--harness", "claude"])
            .output()
            .expect("enable")
            .status
            .success()
    );
    let transcript = home.path().join("observations.jsonl");
    let input = home.path().join("decision.json");
    fs::write(&input, serde_json::to_vec(&serde_json::json!({"schema":1,"cwd":home.path(),"session":"fixture","observations":transcript,"retry":false,"letters":{"kind":"empty"}})).expect("record")).expect("input");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_secs_f64();
    for (delay, expected) in [
        (Some(1200.0), "BlockPrompt"),
        (None, "BlockViolationAndPrompt"),
    ] {
        let mut rows = vec![
            serde_json::json!({"sidechain":false,"timestamp":now,"role":"user","real_user":true,"feedback":false,"results":[],"timers":[]}),
        ];
        if delay.is_some() {
            rows.push(serde_json::json!({"sidechain":false,"timestamp":now,"role":"user","real_user":false,"feedback":true,"results":[],"timers":[]}));
        }
        rows.push(serde_json::json!({"sidechain":false,"timestamp":now,"role":"assistant","real_user":false,"feedback":false,"results":[],"timers":[["timer-a",false,delay]]}));
        rows.push(serde_json::json!({"sidechain":false,"timestamp":now,"role":"user","real_user":false,"feedback":false,"results":[["timer-a",true]],"timers":[]}));
        if delay.is_some() {
            rows.push(serde_json::json!({"sidechain":false,"timestamp":now,"role":"user","real_user":false,"feedback":false,"results":[["timer-a",false]],"timers":[]}));
        }
        fs::write(
            &transcript,
            rows.iter()
                .map(serde_json::Value::to_string)
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .expect("transcript");
        let output = command(home.path())
            .args(["heartbeat", "decide"])
            .arg(&input)
            .output()
            .expect("decide");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let result: serde_json::Value = serde_json::from_slice(&output.stdout).expect("decision");
        assert_eq!(result["terminal"], expected);
    }
}

/// Harness selection isolates flags and labels every status.
/// ´claim:session:harness-selection-isolates-flags´
/// ´test:integration:session-harness-selection-isolates-flags´
#[test]
fn session_harness_selection_isolates_flags() {
    let home = tempfile::tempdir().expect("fixture");
    let on = command(home.path())
        .args(["heartbeat", "on", "--harness", "antigravity"])
        .output()
        .expect("enable");
    assert!(on.status.success());
    assert!(String::from_utf8_lossy(&on.stdout).contains("ON [antigravity]"));
    let all = command(home.path())
        .args(["heartbeat", "status", "--all"])
        .output()
        .expect("both statuses");
    assert!(all.status.success());
    let text = String::from_utf8(all.stdout).expect("UTF-8");
    assert!(text.contains("OFF [claude]"));
    assert!(text.contains("ON [antigravity]"));
    let invalid = command(home.path())
        .args(["heartbeat", "off", "--all"])
        .output()
        .expect("invalid combination");
    assert_eq!(invalid.status.code(), Some(2));
}

/// Ambiguous automatic mutation refuses before creating state.
/// ´claim:session:ambiguous-auto-refuses-mutation´
/// ´test:integration:session-ambiguous-auto-refuses-mutation´
#[test]
fn session_ambiguous_auto_refuses_mutation() {
    let home = tempfile::tempdir().expect("fixture");
    for action in ["on", "off"] {
        let output = command(home.path())
            .args(["heartbeat", action])
            .output()
            .expect("ambiguous toggle");
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("--harness claude"));
        assert!(!home.path().join(".local").exists());
    }
    let selected = command(home.path())
        .args(["heartbeat", "on"])
        .env("ANTIGRAVITY_AGENT", "agent")
        .output()
        .expect("automatic selection");
    assert!(selected.status.success());
    assert!(String::from_utf8_lossy(&selected.stdout).contains("[antigravity]"));
}

/// Conflicting harness markers remain ambiguous even with a Claude state override.
/// ´claim:session:conflicting-auto-refuses-override´
/// ´test:integration:session-conflicting-auto-refuses-override´
#[test]
fn session_conflicting_auto_refuses_override() {
    let home = tempfile::tempdir().expect("fixture");
    let custom = home.path().join("configured-state");
    for action in ["on", "off"] {
        let output = command(home.path())
            .args(["orchestrator", action])
            .env("ANTIGRAVITY_AGENT", "agent")
            .env("CLAUDECODE", "active")
            .env("ORCHESTRATOR_STATE_DIR", &custom)
            .output()
            .expect("conflicting toggle");
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("--harness claude"));
        assert!(!custom.exists());
        assert!(!home.path().join(".local").exists());
    }
}

/// Orchestrator selection respects its explicit Claude directory and Antigravity root.
/// ´claim:session:orchestrator-harness-state-is-isolated´
/// ´test:integration:orchestrator-harness-state-is-isolated´
#[test]
fn orchestrator_harness_state_is_isolated() {
    let home = tempfile::tempdir().expect("fixture");
    let custom = home.path().join("configured-state");
    let explicit = command(home.path())
        .args(["orchestrator", "off", "--harness", "antigravity"])
        .env("ORCHESTRATOR_STATE_DIR", &custom)
        .output()
        .expect("Antigravity toggle");
    assert!(explicit.status.success());
    assert!(String::from_utf8_lossy(&explicit.stdout).contains("[antigravity]"));
    assert!(!custom.exists());
    assert!(
        home.path()
            .join(".local/state/superloop-tools/hook/antigravity")
            .exists()
    );
    let all = command(home.path())
        .args(["orchestrator", "status", "--all"])
        .env("ORCHESTRATOR_STATE_DIR", &custom)
        .output()
        .expect("both statuses");
    assert!(all.status.success());
    let text = String::from_utf8(all.stdout).expect("UTF-8");
    assert!(text.contains("ON [claude]"));
    assert!(text.contains("harness: claude"));
    assert!(text.contains("OFF [antigravity]"));
    assert!(text.contains("harness: antigravity"));
    let auto = command(home.path())
        .args(["orchestrator", "on"])
        .env("ORCHESTRATOR_STATE_DIR", &custom)
        .output()
        .expect("configured Claude selection");
    assert!(auto.status.success());
    assert!(custom.exists());
    let invalid = command(home.path())
        .args(["orchestrator", "status", "--all", "--harness", "auto"])
        .output()
        .expect("invalid all selection");
    assert_eq!(invalid.status.code(), Some(2));
}

/// Equivalent neutral and harness observations reach the same heartbeat verdict.
/// ´claim:session:neutral-heartbeat-agrees-with-adapter´
/// ´test:integration:neutral-heartbeat-decisions-agree-with-adapter-verdicts´
#[test]
fn neutral_heartbeat_decisions_agree_with_adapter_verdicts() {
    let adapter = std::env::var_os("SUPERLOOP_TEST_CLAUDE_HOOK")
        .expect("SUPERLOOP_TEST_CLAUDE_HOOK must bind the built adapter");
    for enabled in [false, true] {
        let home = tempfile::tempdir().expect("fixture");
        let transcript = home.path().join("observations.jsonl");
        fs::write(&transcript, b"").expect("empty observations");
        if enabled {
            assert!(
                command(home.path())
                    .args(["heartbeat", "on", "--harness", "claude"])
                    .output()
                    .expect("toggle")
                    .status
                    .success()
            );
        }
        let input = home.path().join("decision.json");
        fs::write(&input,serde_json::to_vec(&serde_json::json!({"schema":1,"cwd":home.path(),"session":"neutral","observations":transcript,"retry":false,"letters":{"kind":"empty"}})).expect("record")).expect("input");
        for kind in ["unread", "history"] {
            let legacy = home.path().join("legacy.json");
            fs::write(&legacy, serde_json::to_vec(&serde_json::json!({"schema":1,"cwd":home.path(),"session":"legacy","observations":transcript,"retry":false,"letters":{"kind":kind,"text":"private correspondence metadata"}})).expect("legacy record")).expect("legacy input");
            let refused = command(home.path())
                .args(["heartbeat", "decide"])
                .arg(&legacy)
                .output()
                .expect("retired metadata form");
            assert!(
                !refused.status.success(),
                "retired {kind} metadata must not remain reachable"
            );
            assert!(!String::from_utf8_lossy(&refused.stdout).contains("private correspondence"));
        }
        let output = command(home.path())
            .args(["heartbeat", "decide"])
            .arg(&input)
            .output()
            .expect("decision");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let result: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("neutral decision");
        let terminal = result["terminal"].as_str().expect("terminal");
        if !enabled {
            assert_eq!(terminal, "AllowSilent");
        }
        let mut hook = Command::new(&adapter)
            .arg("stop")
            .env_clear()
            .env("HOME", home.path())
            .env("PWD", home.path())
            .current_dir(home.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("adapter");
        let payload=serde_json::to_vec(&serde_json::json!({"hook_event_name":"Stop","cwd":home.path(),"session_id":"adapter","transcript_path":transcript})).expect("harness input");
        hook.stdin
            .take()
            .expect("stdin")
            .write_all(&payload)
            .expect("payload");
        let reply = hook.wait_with_output().expect("reply");
        assert_eq!(
            terminal.starts_with("Block"),
            reply.status.code() == Some(2),
            "terminal={terminal} status={} stdout={} stderr={}",
            reply.status,
            String::from_utf8_lossy(&reply.stdout),
            String::from_utf8_lossy(&reply.stderr)
        );
    }
}

/// Equivalent neutral and harness observations publish the same rulebook injection.
/// ´claim:session:neutral-rulebook-agrees-with-adapter´
/// ´test:integration:neutral-orchestrator-and-adapter-publish-the-same-rulebook-decision´
#[test]
fn neutral_orchestrator_and_adapter_publish_the_same_rulebook_decision() {
    let home = tempfile::tempdir().expect("fixture");
    let rulebook = home.path().join("rules.md");
    fs::write(&rulebook, "# Rules\nKeep the measured evidence.\n").expect("rules");
    let input = home.path().join("decision.json");
    fs::write(&input, serde_json::to_vec(&serde_json::json!({"schema":1,"kind":"start","class":"fresh","session":"neutral","cwd":home.path(),"source":"startup"})).expect("record")).expect("input");
    let output = command(home.path())
        .args(["orchestrator", "decide"])
        .arg(&input)
        .env("ORCHESTRATION_FILE", &rulebook)
        .env("ORCHESTRATOR_STATE_DIR", home.path().join("neutral-state"))
        .output()
        .expect("neutral decision");
    assert!(output.status.success(), "{output:?}");
    let neutral: serde_json::Value = serde_json::from_slice(&output.stdout).expect("decision");
    let mut child = Command::new(
        std::env::var_os("SUPERLOOP_TEST_CLAUDE_HOOK").expect("SUPERLOOP_TEST_CLAUDE_HOOK"),
    )
    .arg("session-start")
    .env_clear()
    .env("HOME", home.path())
    .env("PWD", home.path())
    .env("ORCHESTRATION_FILE", &rulebook)
    .env("ORCHESTRATOR_STATE_DIR", home.path().join("adapter-state"))
    .env("ENTER_LOOP_REGISTRY", home.path().join("absent-registry"))
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .spawn()
    .expect("adapter");
    child.stdin.take().expect("stdin").write_all(&serde_json::to_vec(&serde_json::json!({"hook_event_name":"SessionStart","session_id":"adapter","cwd":home.path(),"source":"startup"})).expect("payload")).expect("write");
    let output = child.wait_with_output().expect("reply");
    assert!(output.status.success(), "{output:?}");
    let adapter: serde_json::Value = serde_json::from_slice(&output.stdout).expect("adapter reply");
    assert!(neutral["injection"].is_string(), "{neutral}");
    assert_eq!(
        neutral["injection"],
        adapter["hookSpecificOutput"]["additionalContext"]
    );
}

/// The public session interface rejects harness-shaped records and advertises its subjects.
/// ´claim:session:neutral-session-rejects-harness-shapes´
/// ´test:integration:neutral-session-rejects-harness-payload-and-help-lists-subjects´
#[test]
fn neutral_session_rejects_harness_payload_and_help_lists_subjects() {
    let home = tempfile::tempdir().expect("fixture");
    let input = home.path().join("harness.json");
    fs::write(&input, b"{\"hook_event_name\":\"Stop\"}").expect("input");
    for subject in ["heartbeat", "orchestrator"] {
        let output = command(home.path())
            .args([subject, "decide"])
            .arg(&input)
            .output()
            .expect("refusal");
        assert_eq!(output.status.code(), Some(2));
        assert!(!home.path().join(".local").exists());
    }
    let output = command(home.path()).arg("--help").output().expect("help");
    assert!(output.status.success());
    let help = String::from_utf8(output.stdout).expect("help text");
    for word in [
        "enter",
        "provision",
        "verify",
        "show",
        "run-bridge",
        "account",
        "heartbeat",
        "orchestrator",
    ] {
        assert!(help.contains(word), "missing {word}");
    }
}

/// Private bridges copy the root bytes, repeat unchanged and select bridge dispatch before version handling.
/// ´claim:session:bridges-copy-root-and-dispatch-by-name´
/// ´test:integration:bridge-install-copies-the-root-and-repeats-without-changes´
#[test]
fn bridge_install_copies_the_root_and_repeats_without_changes() {
    let home = tempfile::tempdir().expect("fixture");
    let registry = home.path().join("registry.toml");
    fs::write(&registry,"namespace = \"org.superloop-tools.loophome.registry\"\nversion = [1, 0, 0]\nloops = [{name = \"alpha\", uid = 41001, launch = \"dev/alpha\"}]\n").expect("registry");
    let destination = home.path().join("libexec/superloop");
    for changed in [2, 0] {
        let output = command(home.path())
            .arg("_install-bridges")
            .arg(&registry)
            .arg(&destination)
            .output()
            .expect("install");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let result: serde_json::Value = serde_json::from_slice(&output.stdout).expect("report");
        assert_eq!(result["changed"], changed);
        for kind in ["gpg", "ssh"] {
            assert_eq!(
                fs::read(destination.join(format!("alpha-{kind}"))).expect("bridge"),
                fs::read(env!("CARGO_BIN_EXE_superloop")).expect("binary")
            );
        }
    }
    let output = Command::new(destination.join("alpha-gpg"))
        .arg("--version")
        .env_clear()
        .env("HOME", home.path())
        .env("ENTER_LOOP_REGISTRY", &registry)
        .output()
        .expect("bridge dispatch");
    assert!(
        !String::from_utf8_lossy(&output.stderr).contains("\"kind\":\"version\""),
        "bridge must dispatch before root version handling"
    );
}
