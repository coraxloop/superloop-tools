use std::fs;
use std::io::Write as _;
use std::process::{Command, Output};

use serde_json::{Value, json};
use tempfile::TempDir;

const ENGINE: &str = r"#!/usr/bin/python3
import json,os,pathlib,sys
root=pathlib.Path(os.environ['FIXTURE'])
args=sys.argv[1:]
with (root/'calls').open('a') as f: f.write(json.dumps(args)+'\n')
with (root/'programs').open('a') as f: f.write(pathlib.Path(sys.argv[0]).name+'\n')
with (root/'environments').open('a') as f: f.write(json.dumps({'claude_config_dir':os.environ.get('CLAUDE_CONFIG_DIR')})+'\n')
state=root/'state'
s=json.loads(state.read_text()) if state.exists() else {}
def save(): state.write_text(json.dumps(s,sort_keys=True))
if args[:2]==['container','exists']: sys.exit(0 if s else 1)
if args[0]=='inspect' and os.environ.get('FIXTURE_NEVER_CREATED')=='1':
 assert not state.exists()
 print('no such container: superloop-runtime',file=sys.stderr);sys.exit(1)
if args[:3]==['inspect','--format','{{json .Config.Labels}}']:
 print(json.dumps({'superloop.runtime.identity':s['identity']}));sys.exit(0)
if args[:3]==['inspect','--format','{{.HostConfig.PidsLimit}}']:
 print(s.get('pids_limit',2048));sys.exit(0)
if args[0]=='inspect':
 if os.environ.get('FIXTURE_REMOVE_ENGINE_AFTER_INSPECT')=='1': os.unlink(sys.argv[0])
 print('true' if s.get('running') else 'false');sys.exit(0)
if args[0]=='create':
 s={'identity':args[args.index('--label')+1].split('=',1)[1],'running':False,'pids_limit':int(args[args.index('--pids-limit')+1]),'pids_current':42,'pids_refusals':0};save();sys.exit(0)
if args[:2]==['update','--pids-limit']:
 s['pids_limit']=int(args[2]);save();sys.exit(0)
if args[0]=='start':
 if os.environ.get('FIXTURE_START_REFUSE')=='1': print('engine refused',file=sys.stderr);sys.exit(1)
 s['running']=True;save();sys.exit(0)
if args[:5]==['exec','-u','root','superloop-runtime','cat']:
 if args[5]=='/sys/fs/cgroup/pids.current':
  if os.environ.get('FIXTURE_PIDS_HIT')=='1':
   print('Resource temporarily unavailable (os error 11)',file=sys.stderr);sys.exit(125)
  if os.environ.get('FIXTURE_PIDS_UNREADABLE')=='1':
   print('permission denied',file=sys.stderr);sys.exit(1)
  print(os.environ.get('FIXTURE_PIDS_CURRENT',s.get('pids_current',42)))
  print(os.environ.get('FIXTURE_PIDS_MAX',s.get('pids_limit',2048)))
  print('max '+str(s.get('pids_refusals',0)));sys.exit(0)
 if 'ready' not in s: sys.exit(1)
 print(s['ready']);sys.exit(0)
if args[:5]==['exec','-u','root','superloop-runtime','/bin/sh']:
 s['ready']=args[-1];save();sys.exit(0)
if args[0]=='exec':
 if os.environ.get('FIXTURE_LIVE')=='1':
  for index,word in enumerate(args):
   if word=='-e':
    name,value=args[index+1].split('=',1);os.environ[name]=value
  command=args[args.index('/bin/bash'):];os.execv(command[0],command)
 print('agent stdout');print('agent stderr',file=sys.stderr);sys.exit(23)
if args==['--host','true']:sys.exit(0)
print('portal stdout');print('portal stderr',file=sys.stderr);sys.exit(17)
";

struct Fixture(TempDir);
impl Fixture {
    fn new() -> Self {
        let directory = tempfile::tempdir().expect("fixture");
        let script = directory.path().join("engine");
        superloop_test_support::publish_new(&script, ENGINE.as_bytes(), 0o755)
            .expect("publish engine");
        Self(directory)
    }
    fn toolbox(&self) {
        let script = self.0.path().join("toolbox");
        superloop_test_support::publish_new(&script, ENGINE.as_bytes(), 0o755)
            .expect("publish toolbox");
    }
    fn command(&self, verb: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_superloop-runtime"));
        command
            .arg(verb)
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", self.0.path().display()))
            .env("HOME", self.0.path())
            .env("FIXTURE", self.0.path())
            .env(
                "SUPERLOOP_RUNTIME_ENGINE_ARGV",
                json!([self.0.path().join("engine")]).to_string(),
            )
            .env("SUPERLOOP_RUNTIME_PORTAL", self.0.path().join("engine"))
            .env(
                "SUPERLOOP_RUNTIME_CONTAINER_MARKER",
                self.0.path().join("container"),
            );
        command
    }
    fn calls(&self) -> Vec<Value> {
        fs::read_to_string(self.0.path().join("calls"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).expect("recorded argv"))
            .collect()
    }
}
fn success(output: &Output) {
    assert!(
        output.status.success(),
        "status={} stdout={} stderr={}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn assert_status(output: &Output, expected: i32) {
    assert_eq!(
        output.status.code(),
        Some(expected),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// # Panics
/// Panics only if the fixture or its priority and continuation assertions fail.
/// ´test:integration:container-priority-is-set-before-worker-and-failure-continues´
#[test]
fn container_priority_is_set_before_worker_and_failure_continues() {
    let fixture = Fixture::new();
    let script = format!(
        "renice() {{ printf 'renice %s\\n' \"$*\" >>\"$FIXTURE/priority.log\"; return \"$REJECT_PRIORITY\"; }}\n{}exec \"$@\"\n",
        superloop_cli_common::host_priority::CONTAINER_PRIORITY_SHELL
    );
    let run = |reject: bool| {
        Command::new("/bin/bash")
            .args(["-c", &script, "--"])
            .args([
                "/bin/sh",
                "-c",
                "printf 'worker\\n' >>\"$FIXTURE/priority.log\"",
            ])
            .env("FIXTURE", fixture.0.path())
            .env("SUPERLOOP_NICE_TARGET", "10")
            .env("REJECT_PRIORITY", if reject { "1" } else { "0" })
            .output()
            .expect("priority entry")
    };
    success(&run(false));
    let refused = run(true);
    success(&refused);
    assert!(
        String::from_utf8_lossy(&refused.stderr)
            .contains("could not set container niceness 10; continuing")
    );
    let lines = fs::read_to_string(fixture.0.path().join("priority.log")).expect("priority log");
    let lines = lines.lines().collect::<Vec<_>>();
    assert!(lines[0].starts_with("renice --priority 10 -p "));
    assert_eq!(lines[1], "worker");
    assert!(lines[2].starts_with("renice --priority 10 -p "));
    assert_eq!(lines[3], "worker");
}

/// # Panics
/// Panics only if the fixture or carried driver-priority assertions fail.
/// ´test:integration:runtime-carries-driver-priority-into-both-agent-routes´
#[test]
fn runtime_carries_driver_priority_into_both_agent_routes() {
    let fixture = Fixture::new();
    fixture.toolbox();
    fs::write(fixture.0.path().join("state"), r#"{"running":true}"#).expect("running container");
    let current =
        superloop_cli_common::host_priority::current_niceness().expect("runtime starting niceness");
    if current == 19 {
        drop(writeln!(
            std::io::stderr().lock(),
            "priority is 19; setpriority raise is not exercised"
        ));
    }
    let target = (current + 3).min(19);
    let marker = format!("1:alpha:{target}");
    for (verb, settings) in [
        ("exec", None),
        ("run-toolbox", Some(("fixture box", "/lane home"))),
    ] {
        for with_marker in [false, true] {
            let mut command = fixture.command(verb);
            command.env("SUPERLOOP_NICE_TARGET", target.to_string());
            if with_marker {
                command.env("HOST_NICENESS_CHAIN", &marker);
            }
            if let Some((toolbox, home)) = settings {
                command
                    .env("CLAUDE_TOOLBOX", toolbox)
                    .env("CLAUDE_CONFIG_DIR", home);
            }
            let output = command.output().expect("runtime route");
            assert_status(&output, if verb == "exec" { 23 } else { 17 });
            let calls = fixture.calls();
            let entered = calls
                .last()
                .expect("entered command")
                .as_array()
                .expect("argv");
            assert!(entered.contains(&json!(format!("SUPERLOOP_NICE_TARGET={target}"))));
            if with_marker {
                assert!(entered.contains(&json!(format!("HOST_NICENESS_CHAIN={marker}"))));
            } else {
                assert!(!entered.iter().any(|word| {
                    word.as_str()
                        .is_some_and(|word| word.starts_with("HOST_NICENESS_CHAIN="))
                }));
            }
        }
    }
}

/// # Panics
/// Panics only if the fixture or portal target and marker assertions fail.
/// ´test:integration:run-host-portal-carries-priority-before-agent-start´
#[test]
fn run_host_portal_carries_priority_before_agent_start() {
    let fixture = Fixture::new();
    fs::write(fixture.0.path().join("container"), b"").expect("container marker");
    let current =
        superloop_cli_common::host_priority::current_niceness().expect("runtime starting niceness");
    if current == 19 {
        drop(writeln!(
            std::io::stderr().lock(),
            "priority is 19; setpriority raise is not exercised"
        ));
    }
    let target = (current + 3).min(19);
    let marker = format!("1:alpha:{target}");
    let output = fixture
        .command("run-host")
        .env("SUPERLOOP_NICE_TARGET", target.to_string())
        .env("HOST_NICENESS_CHAIN", &marker)
        .arg("--version")
        .output()
        .expect("portal route");
    assert_status(&output, 17);
    let calls = fixture.calls();
    let entered = calls[1].as_array().expect("host portal command");
    assert!(entered.contains(&json!(format!("--env=SUPERLOOP_NICE_TARGET={target}"))));
    assert!(entered.contains(&json!(format!("--env=HOST_NICENESS_CHAIN={marker}"))));
    assert!(entered.iter().any(|word| {
        word.as_str()
            .is_some_and(|word| word.contains("renice --priority"))
    }));
}

/// # Panics
/// Panics only if the fixture or either toolbox launch contract fails.
/// ´test:integration:run-toolbox-selects-host-or-portal-executable´
#[test]
fn run_toolbox_selects_host_or_portal_executable() {
    let current =
        superloop_cli_common::host_priority::current_niceness().expect("runtime starting niceness");
    let target = (current + 3).min(19);
    let marker = format!("1:alpha:{target}");
    let script = format!(
        "{}exec \"$@\"\n",
        superloop_cli_common::host_priority::CONTAINER_PRIORITY_SHELL
    );
    for inside in [true, false] {
        let fixture = Fixture::new();
        if inside {
            fs::write(fixture.0.path().join("container"), b"").expect("container marker");
        } else {
            fixture.toolbox();
        }
        let output = fixture
            .command("run-toolbox")
            .env("CLAUDE_TOOLBOX", "fixture box")
            .env("CLAUDE_CONFIG_DIR", "/lane home")
            .env("TMPDIR", "/disk tmp")
            .env("HOST_NICENESS_CHAIN", &marker)
            .env("SUPERLOOP_NICE_TARGET", target.to_string())
            .args(["--", "--version", "two words"])
            .output()
            .expect("toolbox launch");
        assert_status(&output, 17);
        let program = if inside { "engine" } else { "toolbox" };
        assert_eq!(
            fs::read_to_string(fixture.0.path().join("programs")).expect("started program"),
            format!("{program}\n")
        );
        let mut expected = if inside {
            vec!["--host", "toolbox", "run", "-c"]
        } else {
            vec!["run", "-c"]
        }
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
        expected.extend([
            "fixture box".to_owned(),
            "env".to_owned(),
            "CLAUDE_CONFIG_DIR=/lane home".to_owned(),
            "TMPDIR=/disk tmp".to_owned(),
            format!("HOST_NICENESS_CHAIN={marker}"),
            format!("SUPERLOOP_NICE_TARGET={target}"),
            "/bin/bash".to_owned(),
            "-c".to_owned(),
            script.clone(),
            "--".to_owned(),
            "claude".to_owned(),
            "--version".to_owned(),
            "two words".to_owned(),
        ]);
        assert_eq!(fixture.calls(), vec![json!(expected)]);
        let environment: Value = serde_json::from_str(
            fs::read_to_string(fixture.0.path().join("environments"))
                .expect("client environment")
                .lines()
                .next()
                .expect("client invocation"),
        )
        .expect("environment record");
        assert!(environment["claude_config_dir"].is_null());
    }
}

/// # Panics
/// Panics only if the missing-toolbox refusal omits the selected program.
/// ´test:integration:run-toolbox-missing-host-program-is-named´
#[test]
fn run_toolbox_missing_host_program_is_named() {
    let fixture = Fixture::new();
    let empty_path = fixture.0.path().join("empty-path");
    fs::create_dir(&empty_path).expect("empty search path");
    let output = fixture
        .command("run-toolbox")
        .env("PATH", empty_path)
        .env("CLAUDE_TOOLBOX", "fixture box")
        .env("CLAUDE_CONFIG_DIR", "/lane home")
        .output()
        .expect("runtime refusal");
    assert_status(&output, 1);
    assert!(String::from_utf8_lossy(&output.stderr).contains("runtime exec toolbox:"));
    assert_eq!(fixture.calls(), [] as [Value; 0]);
}

/// # Panics
/// Panics only if fixture setup or the asserted runtime contract fails.
/// ´test:integration:version-and-usage-do-not-open-runtime-state´
#[test]
fn version_and_usage_do_not_open_runtime_state() {
    let fixture = Fixture::new();
    let output = fixture.command("--version").output().expect("version");
    success(&output);
    assert_eq!(output.stdout, [] as [u8; 0]);
    let record: Value = serde_json::from_slice(&output.stderr).expect("JSON version");
    assert_eq!(
        record["fields"]["version"],
        concat!("superloop-runtime ", env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(record["command"], "superloop-runtime");
    assert_eq!(
        fixture
            .command("create")
            .arg("unexpected")
            .output()
            .expect("usage")
            .status
            .code(),
        Some(2)
    );
    assert_eq!(fixture.calls(), [] as [Value; 0]);
}

/// # Panics
/// Panics only if fixture setup or the asserted runtime contract fails.
/// ´test:integration:host-agent-keeps-arguments-streams-and-exit-status´
#[test]
fn host_agent_keeps_arguments_streams_and_exit_status() {
    let fixture = Fixture::new();
    let script = fixture.0.path().join("agent");
    superloop_test_support::publish_new(
        &script,
        b"#!/bin/sh\nprintf '%s\\n' \"$@\"\nprintf 'agent error\\n' >&2\nexit 19\n",
        0o755,
    )
    .expect("publish agent");
    let output = fixture
        .command("run-host")
        .env("CODEX_REAL_BIN", script)
        .args(["--", "--version", "two words"])
        .output()
        .expect("host");
    assert_status(&output, 19);
    assert_eq!(output.stdout, b"--version\ntwo words\n");
    assert_eq!(output.stderr, b"agent error\n");
    assert_eq!(fixture.calls(), [] as [Value; 0]);
}

/// # Panics
/// Panics only if fixture setup or the asserted runtime contract fails.
/// ´test:integration:host-escape-and-toolbox-forward-only-declared-environment´
#[test]
fn host_escape_and_toolbox_forward_only_declared_environment() {
    let fixture = Fixture::new();
    fs::write(fixture.0.path().join("container"), b"").expect("marker");
    let output = fixture
        .command("run-host")
        .env("CODEX_REAL_BIN", "/agent path")
        .env("CODEX_HOME", "/home path")
        .arg("--version")
        .output()
        .expect("escape");
    assert_status(&output, 17);
    assert_eq!(output.stdout, b"portal stdout\n");
    assert_eq!(output.stderr, b"portal stderr\n");
    let calls = fixture.calls();
    assert_eq!(calls[0], json!(["--host", "true"]));
    let argv = calls[1].as_array().expect("argv");
    assert!(argv.contains(&json!("--env=CODEX_HOME=/home path")));
    assert_eq!(
        &argv[argv.len() - 2..],
        &[json!("/agent path"), json!("--version")]
    );
    let count = calls.len();
    let refused = fixture.command("run-toolbox").output().expect("refusal");
    assert!(
        !refused.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&refused.stdout),
        String::from_utf8_lossy(&refused.stderr)
    );
    assert!(String::from_utf8_lossy(&refused.stderr).contains("CLAUDE_TOOLBOX"));
    assert_eq!(fixture.calls().len(), count);
    let output = fixture
        .command("run-toolbox")
        .env("CLAUDE_TOOLBOX", "fixture box")
        .env("CLAUDE_CONFIG_DIR", "/lane home")
        .env("TMPDIR", "/disk tmp")
        .args(["--version", "two words"])
        .output()
        .expect("toolbox");
    assert_status(&output, 17);
    let toolbox = fixture.calls();
    let toolbox = toolbox
        .last()
        .expect("toolbox argv")
        .as_array()
        .expect("argv");
    assert_eq!(
        &toolbox[..5],
        &[
            json!("--host"),
            json!("toolbox"),
            json!("run"),
            json!("-c"),
            json!("fixture box")
        ]
    );
    assert!(toolbox.contains(&json!("CLAUDE_CONFIG_DIR=/lane home")));
    assert!(toolbox.contains(&json!("TMPDIR=/disk tmp")));
    assert!(toolbox.iter().any(|arg| {
        arg.as_str()
            .is_some_and(|word| word.starts_with("HOST_NICENESS_CHAIN=1:*:"))
    }));
    assert!(toolbox.iter().any(|arg| {
        arg.as_str()
            .is_some_and(|word| word.starts_with("SUPERLOOP_NICE_TARGET="))
    }));
    assert_eq!(
        &toolbox[toolbox.len() - 3..],
        &[json!("claude"), json!("--version"), json!("two words")]
    );
    assert!(
        !fixture.0.path().join(".config/loops").exists(),
        "runtime forwards the caller's explicit home without creating a registered home"
    );
}

/// # Panics
/// Panics only if fixture setup or the asserted runtime contract fails.
/// ´test:integration:container-exec-starts-once-and-preserves-agent-contract´
#[test]
fn container_exec_starts_once_and_preserves_agent_contract() {
    let fixture = Fixture::new();
    fs::write(fixture.0.path().join("state"), r#"{"running":false}"#).expect("stopped container");
    let output = fixture
        .command("exec")
        .env("CODEX_REAL_BIN", "/agent path")
        .env("CODEX_HOME", "/lane home")
        .args(["--", "--version", "two words"])
        .output()
        .expect("exec");
    assert_status(&output, 23);
    assert_eq!(output.stdout, b"agent stdout\n");
    assert_eq!(output.stderr, b"agent stderr\n");
    let calls = fixture.calls();
    assert_eq!(calls[1], json!(["start", "superloop-runtime"]));
    assert_eq!(calls[2][0], "exec");
    assert_eq!(calls[2][5], "/sys/fs/cgroup/pids.current");
    let args = calls[3].as_array().expect("argv");
    assert!(args.contains(&json!("CODEX_HOME=/lane home")));
    assert!(args.iter().any(|arg| {
        arg.as_str()
            .is_some_and(|word| word.starts_with("HOST_NICENESS_CHAIN=1:*:"))
    }));
    assert!(args.iter().any(|arg| {
        arg.as_str()
            .is_some_and(|word| word.starts_with("SUPERLOOP_NICE_TARGET="))
    }));
    assert!(args.iter().any(|arg| {
        arg.as_str()
            .is_some_and(|word| word.contains("renice --priority"))
    }));
    assert!(args.iter().any(|arg| {
        arg.as_str()
            .is_some_and(|arg| arg.starts_with("CALLER_PID="))
    }));
    assert_eq!(
        &args[args.len() - 3..],
        &[json!("/agent path"), json!("--version"), json!("two words")]
    );
    assert!(args.iter().any(|arg| {
        arg.as_str()
            .is_some_and(|arg| arg.contains("kill -TERM \"$p\""))
    }));
    fixture
        .command("exec")
        .arg("--version")
        .output()
        .expect("second exec");
    assert_eq!(
        fixture
            .calls()
            .iter()
            .filter(|args| args[0] == "start")
            .count(),
        1
    );
}

/// # Panics
/// Panics only if fixture setup or the asserted runtime contract fails.
/// ´test:integration:create-repeats-without-mutation-and-refuses-foreign-shape´
#[test]
fn create_repeats_without_mutation_and_refuses_foreign_shape() {
    let fixture = Fixture::new();
    let output = fixture.command("create").output().expect("create");
    success(&output);
    assert_ready_report(&output, "prepared-ready-record");
    let state = fixture.0.path().join("state");
    let bytes = fs::read(&state).expect("state");
    let modified = fs::metadata(&state)
        .expect("stat")
        .modified()
        .expect("mtime");
    let first = fixture.calls();
    assert!(first.iter().any(|args| args[0] == "create"));
    let output = fixture.command("create").output().expect("repeat");
    success(&output);
    assert_ready_report(&output, "existing-ready-record");
    assert_eq!(fs::read(&state).expect("state"), bytes);
    assert_eq!(
        fs::metadata(&state)
            .expect("stat")
            .modified()
            .expect("mtime"),
        modified
    );
    let calls = fixture.calls();
    assert!(
        calls[first.len()..]
            .iter()
            .all(|args| args[0] == "inspect" || args[0] == "container" || args[4] == "cat")
    );
    let changed = fixture
        .command("create")
        .env("SUPERLOOP_RUNTIME_IMAGE", "different:image")
        .output()
        .expect("foreign shape");
    assert!(
        !changed.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&changed.stdout),
        String::from_utf8_lossy(&changed.stderr)
    );
    assert!(String::from_utf8_lossy(&changed.stderr).contains("differs"));
    assert_eq!(fs::read(state).expect("state"), bytes);
}

/// # Panics
/// Panics only if the fake engine does not preserve the requested task limit.
/// ´test:integration:create-raises-task-limit-without-restarting-or-lowering´
#[test]
fn create_raises_task_limit_without_restarting_or_lowering() {
    let fixture = Fixture::new();
    let first = fixture.command("create").output().expect("first create");
    success(&first);
    assert!(String::from_utf8_lossy(&first.stdout).contains("pids_limit=8192"));
    assert!(fixture.calls().iter().any(|args| {
        args.as_array().is_some_and(|words| {
            words.iter().any(|word| word == "--pids-limit")
                && words.iter().any(|word| word == "8192")
        })
    }));
    let state_path = fixture.0.path().join("state");
    let mut state: Value =
        serde_json::from_slice(&fs::read(&state_path).expect("state")).expect("JSON state");
    state["pids_limit"] = json!(2048);
    fs::write(
        &state_path,
        serde_json::to_vec(&state).expect("state bytes"),
    )
    .expect("lower limit");
    let before = fixture.calls().len();
    let raised = fixture
        .command("create")
        .output()
        .expect("adopt lower limit");
    success(&raised);
    assert!(String::from_utf8_lossy(&raised.stdout).contains("pids_limit=8192"));
    let calls = fixture.calls();
    assert_eq!(
        calls[before..]
            .iter()
            .filter(|args| args[0] == "update")
            .collect::<Vec<_>>(),
        vec![&json!([
            "update",
            "--pids-limit",
            "8192",
            "superloop-runtime"
        ])]
    );
    assert!(!calls[before..].iter().any(|args| args[0] == "start"));
    state["pids_limit"] = json!(10_000);
    fs::write(
        &state_path,
        serde_json::to_vec(&state).expect("state bytes"),
    )
    .expect("higher limit");
    let before = fixture.calls().len();
    let kept = fixture
        .command("create")
        .env("SUPERLOOP_RUNTIME_PIDS_LIMIT", "9000")
        .output()
        .expect("adopt higher limit");
    success(&kept);
    assert!(String::from_utf8_lossy(&kept.stdout).contains("pids_limit=10000"));
    assert!(
        !fixture.calls()[before..]
            .iter()
            .any(|args| args[0] == "update")
    );
    let invalid = fixture
        .command("create")
        .env("SUPERLOOP_RUNTIME_PIDS_LIMIT", "0")
        .output()
        .expect("invalid limit");
    assert_status(&invalid, 1);
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("SUPERLOOP_RUNTIME_PIDS_LIMIT"));
    let custom = Fixture::new();
    let created = custom
        .command("create")
        .env("SUPERLOOP_RUNTIME_PIDS_LIMIT", "4096")
        .output()
        .expect("custom limit");
    success(&created);
    assert!(String::from_utf8_lossy(&created.stdout).contains("pids_limit=4096"));
    assert!(custom.calls().iter().any(|args| {
        args.as_array().is_some_and(|words| {
            words.iter().any(|word| word == "--pids-limit")
                && words.iter().any(|word| word == "4096")
        })
    }));
}

/// A stopped matching container starts before its lower limit is raised.
///
/// # Panics
/// Panics only if the fixture or creation order and readiness differ.
/// ´test:integration:create-starts-stopped-container-before-limit-update´
#[test]
fn create_starts_stopped_container_before_limit_update() {
    let fixture = Fixture::new();
    success(&fixture.command("create").output().expect("initial create"));
    let state_path = fixture.0.path().join("state");
    let mut state: Value =
        serde_json::from_slice(&fs::read(&state_path).expect("state")).expect("JSON state");
    state["running"] = json!(false);
    state["pids_limit"] = json!(1024);
    fs::write(
        &state_path,
        serde_json::to_vec(&state).expect("state bytes"),
    )
    .expect("stopped lower limit");
    let before = fixture.calls().len();
    success(
        &fixture
            .command("create")
            .output()
            .expect("start before update"),
    );
    let calls = fixture.calls();
    let new_calls = &calls[before..];
    let start = new_calls
        .iter()
        .position(|args| args[0] == "start")
        .expect("start stopped container");
    let update = new_calls
        .iter()
        .position(|args| args[0] == "update")
        .expect("raise limit");
    assert!(start < update);

    let too_small = fixture
        .command("create")
        .env("SUPERLOOP_RUNTIME_PIDS_LIMIT", "127")
        .output()
        .expect("too-small limit");
    assert_status(&too_small, 1);
    assert!(String::from_utf8_lossy(&too_small.stderr).contains("refuse every launch"));

    let unreadable = fixture
        .command("create")
        .env("FIXTURE_PIDS_UNREADABLE", "1")
        .output()
        .expect("unreadable readiness count");
    success(&unreadable);
    assert!(String::from_utf8_lossy(&unreadable.stdout).contains("pids_limit=unknown"));
}

/// # Panics
/// Panics only if status or the prelaunch task-limit verdict differs.
/// ´test:integration:runtime-task-limit-status-and-prelaunch-refusal´
#[test]
fn runtime_task_limit_status_and_prelaunch_refusal() {
    let fixture = Fixture::new();
    success(&fixture.command("create").output().expect("create"));
    let state_path = fixture.0.path().join("state");
    let mut state: Value =
        serde_json::from_slice(&fs::read(&state_path).expect("state")).expect("JSON state");
    state["pids_current"] = json!(8_100);
    state["pids_refusals"] = json!(416);
    fs::write(
        &state_path,
        serde_json::to_vec(&state).expect("state bytes"),
    )
    .expect("load");
    let status = fixture.command("status").output().expect("status");
    success(&status);
    assert!(
        String::from_utf8_lossy(&status.stdout)
            .contains("pids.current=8100 pids.max=8192 pids.events.max=416")
    );
    let before = fixture.calls().len();
    let refused = fixture.command("exec").output().expect("preflight");
    assert_status(&refused, 1);
    let diagnostic = String::from_utf8_lossy(&refused.stderr);
    assert!(diagnostic.contains("8100"));
    assert!(diagnostic.contains("8192"));
    assert!(diagnostic.contains("wait for lanes to end"));
    assert!(diagnostic.contains("above 8192"));
    assert!(!fixture.calls()[before..].iter().any(|args| {
        args.as_array()
            .is_some_and(|words| words.iter().any(|word| word == "-i"))
    }));
    let unreadable = fixture
        .command("exec")
        .env("FIXTURE_PIDS_UNREADABLE", "1")
        .output()
        .expect("unreadable count");
    assert_status(&unreadable, 23);
    let hit = fixture
        .command("exec")
        .env("FIXTURE_PIDS_HIT", "1")
        .output()
        .expect("count probe at limit");
    assert_status(&hit, 1);
    assert!(String::from_utf8_lossy(&hit.stderr).contains("could not start the count probe"));
    assert!(String::from_utf8_lossy(&hit.stderr).contains("or its host"));
    let status_hit = fixture
        .command("status")
        .env("FIXTURE_PIDS_HIT", "1")
        .output()
        .expect("status at limit");
    assert_status(&status_hit, 1);
    assert!(String::from_utf8_lossy(&status_hit.stderr).contains("wait for lanes to end"));

    let missing_client = Fixture::new();
    success(
        &missing_client
            .command("create")
            .output()
            .expect("create for missing client"),
    );
    let attempted = missing_client
        .command("exec")
        .env("FIXTURE_REMOVE_ENGINE_AFTER_INSPECT", "1")
        .output()
        .expect("engine removed after inspect");
    assert_status(&attempted, 1);
    let attempted_error = String::from_utf8_lossy(&attempted.stderr);
    assert!(attempted_error.contains("runtime exec"));
    assert!(!attempted_error.contains("runtime-pids-limit"));
}

/// # Panics
/// Panics only if fixture setup or the asserted runtime contract fails.
/// ´test:integration:caller-death-terminates-the-container-agent-by-rendezvous´
#[test]
fn caller_death_terminates_the_container_agent_by_rendezvous() {
    use nix::sys::signal::{Signal, killpg};
    use nix::sys::stat::Mode;
    use nix::unistd::{Pid, mkfifo};
    use std::io::{BufRead as _, Write as _};
    use std::os::unix::process::CommandExt as _;
    use std::process::Stdio;

    struct Group(std::process::Child);
    impl Drop for Group {
        fn drop(&mut self) {
            if let Ok(pid) = i32::try_from(self.0.id()) {
                let _ = killpg(Pid::from_raw(pid), Signal::SIGKILL);
            }
            drop(self.0.wait());
        }
    }
    let fixture = Fixture::new();
    for name in ["sleep-ready", "sleep-release", "agent-ended"] {
        mkfifo(&fixture.0.path().join(name), Mode::S_IRUSR | Mode::S_IWUSR).expect("rendezvous");
    }
    let sleep = fixture.0.path().join("sleep");
    superloop_test_support::publish_new(
        &sleep,
        b"#!/bin/sh\nprintf '%s\\n' \"$1\" >\"$FIXTURE/sleep-ready\"\nread -r reply <\"$FIXTURE/sleep-release\"\n",
        0o755,
    )
    .expect("publish controlled sleep");
    let agent = fixture.0.path().join("agent");
    superloop_test_support::publish_new(
        &agent,
        r"#!/usr/bin/python3
import os,pathlib,signal
root=pathlib.Path(os.environ['FIXTURE'])
def ended(sig,frame):
 (root/'agent-ended').write_text('terminated\n')
 raise SystemExit(0)
signal.signal(signal.SIGTERM,ended)
print('ready',flush=True)
signal.pause()
"
        .as_bytes(),
        0o755,
    )
    .expect("publish agent");
    fs::write(fixture.0.path().join("state"), r#"{"running":true}"#).expect("container");
    let mut group = Group(
        fixture
            .command("exec")
            .env("FIXTURE_LIVE", "1")
            .env("CODEX_REAL_BIN", agent)
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", fixture.0.path().display()),
            )
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .expect("runtime"),
    );
    let mut ready = String::new();
    std::io::BufReader::new(group.0.stdout.take().expect("stdout"))
        .read_line(&mut ready)
        .expect("agent ready");
    assert_eq!(ready, "ready\n");
    assert_eq!(
        fs::read_to_string(fixture.0.path().join("sleep-ready")).expect("watchdog ready"),
        "3\n"
    );
    group.0.kill().expect("caller death");
    group.0.wait().expect("reap caller");
    fs::OpenOptions::new()
        .write(true)
        .open(fixture.0.path().join("sleep-release"))
        .expect("release watcher")
        .write_all(b"continue\n")
        .expect("release");
    assert_eq!(
        fs::read_to_string(fixture.0.path().join("sleep-ready")).expect("termination sent"),
        "10\n"
    );
    assert_eq!(
        fs::read_to_string(fixture.0.path().join("agent-ended")).expect("agent disposition"),
        "terminated\n"
    );
    fs::OpenOptions::new()
        .write(true)
        .open(fixture.0.path().join("sleep-release"))
        .expect("release cleanup")
        .write_all(b"continue\n")
        .expect("release");
}

fn assert_ready_report(output: &Output, evidence: &str) {
    let text = std::str::from_utf8(&output.stdout).expect("readiness text");
    assert!(text.starts_with("RUNTIME-READY container=superloop-runtime wall="));
    assert!(text.contains("readiness=/var/lib/superloop-runtime/ready identity="));
    assert!(text.contains(&format!("evidence={evidence}")));
    let wall = text
        .split("wall=")
        .nth(1)
        .expect("wall")
        .split('s')
        .next()
        .expect("seconds");
    assert!(wall.parse::<f64>().expect("numeric wall") >= 0.0);
}

/// # Panics
/// Panics only if fixture setup fails or a start refusal loses its identity or status.
/// ´test:integration:stopped-container-start-refusal-is-distinct-from-agent-failure´
#[test]
fn stopped_container_start_refusal_is_distinct_from_agent_failure() {
    let fixture = Fixture::new();
    fs::write(fixture.0.path().join("state"), r#"{"running":false}"#).expect("stopped container");
    let output = fixture
        .command("exec")
        .env("FIXTURE_START_REFUSE", "1")
        .output()
        .expect("refusal");
    assert_status(&output, 125);
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(text.contains("runtime-start-refused"));
    assert!(text.contains("superloop-runtime create"));
    assert!(text.contains("engine refused"));
    assert!(!fixture.calls().iter().any(|args| args[0] == "exec"));
}

/// # Panics
/// Panics only if fixture setup fails or an absent container loses its named refusal.
/// ´test:integration:never-created-container-has-the-runtime-start-refusal´
#[test]
fn never_created_container_has_the_runtime_start_refusal() {
    let fixture = Fixture::new();
    let output = fixture
        .command("exec")
        .env("FIXTURE_NEVER_CREATED", "1")
        .output()
        .expect("missing container refusal");
    assert_status(&output, 125);
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(text.contains("runtime-start-refused"));
    assert!(text.contains("superloop-runtime create"));
    assert!(text.contains("no such container: superloop-runtime"));
    assert!(fixture.calls().iter().all(|args| args[0] == "inspect"));
    assert!(!fixture.0.path().join("state").exists());
}
