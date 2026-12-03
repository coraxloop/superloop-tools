#[path = "support/temporary_root.rs"]
mod temporary_root;

mod support;
use std::os::unix::fs::PermissionsExt as _;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

fn invoke(arguments: &[&str], input: &Value) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_requests-helper"))
        .args(arguments)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start requests helper");
    support::write_payload(
        child.stdin.take().expect("stdin"),
        input.to_string().as_bytes(),
        "helper input",
    );
    child.wait_with_output().expect("helper completes")
}

fn evaluate(collection: &Value, action: &str, document: Value, id: Value) -> Output {
    let mut envelope = json!({"schema":1,"collection":collection,"document":null,"id":null,"pending":false,"now_ns":100});
    envelope["document"] = document;
    envelope["id"] = id;
    invoke(&["--snapshot", action], &envelope)
}

fn success(output: Output) -> Value {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_reader(std::io::Cursor::new(output.stdout)).expect("JSON output")
}

/// ´test:integration:requests-helper-dispatches-collection-transitions´
#[test]
fn requests_helper_dispatches_collection_transitions() {
    let id = "a".repeat(64);
    let second = "b".repeat(64);
    let rows = [&id, &second].map(|id| {
        request_core::Request::filed(
            id.clone(),
            "door-after-effect".to_owned(),
            json!({"source_id":id,"record":{"id":id}}),
            "worker".to_owned(),
            "run".to_owned(),
            0,
        )
    });
    let original = json!({"schema":1,"revision":0,"requests":rows});
    let listed = success(evaluate(&original, "list", Value::Null, Value::Null));
    assert_eq!(listed["collection"], original);
    assert_eq!(
        listed["result"]["requests"]
            .as_array()
            .expect("summaries")
            .len(),
        2
    );
    let status = success(evaluate(&original, "status", Value::Null, Value::Null));
    assert_eq!(status["collection"], original);
    assert_eq!(status["result"]["counts"][0]["count"], 2);
    let rejected = evaluate(
        &original,
        "triage",
        json!({"schema":1,"items":[{"id":id,"mark_for_review":true},{"id":second,"decision":{"answer":{"outcome":"invalid"},"reason":"bad"}}]}),
        Value::Null,
    );
    assert_eq!(rejected.status.code(), Some(2));
    assert_eq!(rejected.stdout, b"");
    let marked = success(evaluate(
        &original,
        "triage",
        json!({"schema":1,"items":[{"id":id,"mark_for_review":true},{"id":second,"decision":{"answer":{"outcome":"refuse"},"reason":"ordinary"}}]}),
        Value::Null,
    ));
    assert_eq!(
        marked["result"],
        json!({"applied":2,"marked":1,"decided":1})
    );
    assert_eq!(
        evaluate(&marked["collection"], "review", Value::Null, json!(second))
            .status
            .code(),
        Some(2)
    );
    let first = success(evaluate(
        &marked["collection"],
        "review",
        Value::Null,
        json!(id),
    ));
    let latest = success(evaluate(
        &first["collection"],
        "review",
        Value::Null,
        json!(id),
    ));
    assert_ne!(first["result"]["review"], latest["result"]["review"]);
    let mut document = json!({"schema":1,"id":id,"review_id":first["result"]["review"]["review_id"],"decision":{"answer":{"outcome":"allow"},"reason":"reviewed"}});
    assert_eq!(
        evaluate(
            &latest["collection"],
            "adjudicate",
            document.clone(),
            Value::Null
        )
        .status
        .code(),
        Some(2)
    );
    document["review_id"] = latest["result"]["review"]["review_id"].clone();
    let final_state = success(evaluate(
        &latest["collection"],
        "adjudicate",
        document.clone(),
        Value::Null,
    ));
    assert_eq!(final_state["result"]["state"], "adjudicated");
    assert_eq!(
        evaluate(
            &final_state["collection"],
            "adjudicate",
            document,
            Value::Null
        )
        .status
        .code(),
        Some(2)
    );
}

/// ´test:integration:requests-helper-rejects-unknown-authority-and-answers-version´
#[test]
fn requests_helper_rejects_unknown_authority_and_answers_version() {
    let output = invoke(
        &["triage", "--loop", "unknown"],
        &json!({"schema":1,"items":[]}),
    );
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(output.stdout, b"");
    let version = invoke(&["--version"], &Value::Null);
    assert!(version.status.success());
    assert_eq!(version.stdout, b"");
    let record: Value = serde_json::from_slice(&version.stderr).expect("version JSON");
    assert_eq!(record["command"], "requests-helper");
}

/// ´test:integration:requests-helper-keeps-before-effect-judgement-pending´
#[test]
fn requests_helper_keeps_before_effect_judgement_pending() {
    let id = "c".repeat(64);
    let request = request_core::Request::filed(
        id.clone(),
        "door-before-effect".to_owned(),
        json!({"source_id":id,"record":{"id":id}}),
        "worker".to_owned(),
        "run".to_owned(),
        0,
    );
    let collection = json!({"schema":1,"revision":0,"requests":[request]});
    let result = success(evaluate(
        &collection,
        "triage",
        json!({"schema":1,"items":[{"id":id,"decision":{"answer":{"outcome":"allow"},"reason":"approved"}}]}),
        Value::Null,
    ));
    let saved: request_core::Collection =
        serde_json::from_value(result["collection"].clone()).expect("saved collection");
    assert_eq!(saved.requests[0].state, request_core::State::ServicePending);
    assert_eq!(saved.requests[0].answer(), None);
}

struct OwnerFixture(std::path::PathBuf);

/// The private helper selects only its loop journal, even when estate evidence is nearby.
/// ´test:integration:requests-helper-never-reads-estate-journals-or-outboxes´
#[test]
fn requests_helper_never_reads_estate_journals_or_outboxes() {
    use std::os::unix::fs::MetadataExt as _;
    let fixture = OwnerFixture::new();
    let estate = fixture.0.join("state/estate-escalations.jsonl");
    let outbox = fixture.0.join("outboxes/fixture");
    std::fs::create_dir_all(&outbox).expect("outbox");
    let outbox = outbox.join("unread.json");
    for path in [&estate, &outbox] {
        std::fs::write(path, b"malformed estate evidence must not be read\n")
            .expect("foreign evidence");
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o000))
            .expect("unreadable evidence");
    }
    let before: Vec<_> = [&estate, &outbox]
        .iter()
        .map(|path| {
            let metadata = std::fs::metadata(path).expect("metadata");
            (
                metadata.ino(),
                metadata.len(),
                metadata.mode(),
                metadata.mtime(),
                metadata.mtime_nsec(),
            )
        })
        .collect();
    for action in ["status", "list", "--owner-pending"] {
        let output = Command::new(env!("CARGO_BIN_EXE_requests-helper"))
            .args([action, "--loop", "fixture"])
            .env_clear()
            .env(
                "PERMISSION_TRIAGE_LOOP_REGISTRY",
                fixture.0.join("registry"),
            )
            .env(
                "PERMISSION_TRIAGE_STATE_ROOT",
                fixture.0.join("foreign-state"),
            )
            .output()
            .expect("helper");
        assert!(
            output.status.success(),
            "{action}: {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(!String::from_utf8_lossy(&output.stdout).contains("malformed estate evidence"));
    }
    let refused = Command::new(env!("CARGO_BIN_EXE_requests-helper"))
        .args(["list", "--loop", "fixture", "--scope", "estate"])
        .env_clear()
        .env(
            "PERMISSION_TRIAGE_LOOP_REGISTRY",
            fixture.0.join("registry"),
        )
        .output()
        .expect("removed scope refuses");
    assert_eq!(refused.status.code(), Some(2));
    assert!(!fixture.0.join("state/escalations.jsonl").exists());
    for (path, expected) in [&estate, &outbox].iter().zip(before) {
        let metadata = std::fs::metadata(path).expect("unchanged metadata");
        assert_eq!(
            (
                metadata.ino(),
                metadata.len(),
                metadata.mode(),
                metadata.mtime(),
                metadata.mtime_nsec()
            ),
            expected
        );
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .expect("restore fixture mode");
        assert_eq!(
            std::fs::read(path).expect("retained evidence"),
            b"malformed estate evidence must not be read\n"
        );
    }
}

impl OwnerFixture {
    fn new() -> Self {
        Self::at(&temporary_root::temporary_root())
    }

    fn at(base: &std::path::Path) -> Self {
        let path = base.join(format!(
            "requests-owner-{}-{}",
            std::process::id(),
            request_core::now_ns().expect("clock")
        ));
        for directory in [&path, &path.join("registry"), &path.join("state")] {
            std::fs::create_dir(directory).expect("fixture directory");
            std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700))
                .expect("private directory");
        }
        let row = path.join("registry/fixture.env");
        std::fs::write(
            &row,
            format!(
                "LOOP_NAME=fixture\nLOOP_SID=fixture\nLOOP_CWD={}\nLOOP_STATE_ROOT={}\n",
                path.display(),
                path.join("state").display()
            ),
        )
        .expect("registry row");
        std::fs::set_permissions(row, std::fs::Permissions::from_mode(0o600)).expect("private row");
        Self(path)
    }

    fn invoke(&self, phase: &str, action: &str, input: &Value) -> Output {
        self.invoke_with_context(phase, action, input, None)
    }

    fn invoke_with_context(
        &self,
        phase: &str,
        action: &str,
        input: &Value,
        context: Option<&std::path::Path>,
    ) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_requests-helper"));
        command.arg(phase);
        if !matches!(
            phase,
            "--owner-rows"
                | "--owner-pending"
                | "--owner-door-rows"
                | "--owner-gateway-rows"
                | "--owner-rewrite-rows"
                | "--owner-run-rows"
        ) {
            command.arg(action);
        }
        command
            .args(["--loop", "fixture"])
            .env_clear()
            .env("PERMISSION_TRIAGE_LOOP_REGISTRY", self.0.join("registry"));
        if let Some(context) = context {
            command.env("PERMISSION_TRIAGE_REQUEST_CONTEXT", context);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("owner helper");
        support::write_payload(
            child.stdin.take().expect("stdin"),
            input.to_string().as_bytes(),
            "owner input",
        );
        child.wait_with_output().expect("owner output")
    }

    fn scoped_input(action: &str, input: &Value) -> Value {
        let mut ids = std::collections::BTreeSet::new();
        if let Some(rows) = input["records"].as_array() {
            for row in rows {
                if let Some(id) = row["id"].as_str() {
                    ids.insert(id.to_owned());
                }
            }
        }
        if let Some(items) = input["document"]["items"].as_array() {
            for item in items {
                if let Some(id) = item["id"].as_str() {
                    ids.insert(id.to_owned());
                }
            }
        }
        for id in [input["id"].as_str(), input["document"]["id"].as_str()]
            .into_iter()
            .flatten()
        {
            ids.insert(id.to_owned());
        }
        let preimages = ids
            .into_iter()
            .map(|id| json!({"id":id,"token":null}))
            .collect::<Vec<_>>();
        json!({"schema":1,
            "scope":{"kinds":["permission-case","door-before-effect","door-after-effect","gateway-proposal"],"operations":[action]},
            "preimages":preimages,"records":input["records"],"document":input["document"],
            "id":input["id"],"pending":input["pending"],"now_ns":input["now_ns"],
            "publication":input["publication"]})
    }

    fn saved(&self) -> Value {
        let root = self.0.join("state");
        let directory = std::fs::File::open(&root).expect("state root");
        let journal = permission_triage::Journal::from_registered_descriptor_for_review(
            directory,
            &root,
            permission_triage::request::Scope::Loop,
        );
        serde_json::to_value(journal.owner_read().expect("validated saved collection"))
            .expect("saved collection JSON")
    }

    fn commit(&self, action: &str, input: &mut Value) -> Value {
        input["expected"] = Value::Null;
        let mut scoped = Self::scoped_input(action, input);
        let preview = success(self.invoke("--owner-scoped-preview", action, &scoped));
        scoped["preimages"] = preview["before_tokens"].clone();
        let mut committed = success(self.invoke("--owner-scoped-commit", action, &scoped));
        assert_eq!(committed["rows"], preview["rows"]);
        committed["collection"] = self.saved();
        committed
    }
}

/// ´test:integration:requests-owner-refuses-unrestricted-transport´
#[test]
fn requests_owner_refuses_unrestricted_transport() {
    let fixture = OwnerFixture::new();
    for (phase, action) in [
        ("--owner-read", ""),
        ("--owner-preview", "triage"),
        ("--owner-commit", "triage"),
    ] {
        assert_eq!(
            refusal_class(&fixture.invoke(phase, action, &Value::Null)),
            "requests-helper"
        );
    }
    assert!(!fixture.0.join("state/escalations.jsonl").exists());
}

/// ´test:integration:request-helper-refuses-foreign-registry-and-state-owners´
#[test]
#[ignore = "requires privileged namespace root with UID/GID 0, 41001 and 41002 mapped and dac_override for caller fixtures; podman unshare supplies the map"]
fn request_helper_refuses_foreign_registry_and_state_owners() {
    use nix::fcntl::{FcntlArg, FdFlag, fcntl};
    use nix::unistd::{Uid, chown};
    use std::os::fd::AsRawFd as _;
    assert!(
        Uid::effective().is_root(),
        "provisioned namespace root required"
    );
    // Only tiny custody records use /tmp; execute the held build artifact
    // through its inherited descriptor without copying a binary into tmpfs.
    let fixture = OwnerFixture::at(std::path::Path::new("/tmp"));
    let binary = std::fs::File::open(env!("CARGO_BIN_EXE_requests-helper")).expect("built helper");
    fcntl(&binary, FcntlArg::F_SETFD(FdFlag::empty())).expect("inherit executable descriptor");
    std::fs::set_permissions(&fixture.0, std::fs::Permissions::from_mode(0o711))
        .expect("searchable fixture");
    // Fixture-only DAC override reaches the application owner check through
    // foreign 0700 directories; an unprivileged caller can fail earlier in the kernel.
    let run = |uid, action: &str| {
        Command::new("/usr/bin/setpriv")
            .args([
                format!("--reuid={uid}"),
                format!("--regid={uid}"),
                "--clear-groups".into(),
                "--inh-caps=-all,+dac_override".into(),
                "--ambient-caps=-all,+dac_override".into(),
            ])
            .arg(format!("/proc/self/fd/{}", binary.as_raw_fd()))
            .args([action, "--loop", "fixture"])
            .env_clear()
            .env(
                "PERMISSION_TRIAGE_LOOP_REGISTRY",
                fixture.0.join("registry"),
            )
            .output()
            .expect("helper under mapped uid")
    };
    let own = |name: &str, uid| {
        chown(&fixture.0.join(name), Some(Uid::from_raw(uid)), None).expect("fixture ownership");
    };
    for caller in [41001, 41002] {
        let other = if caller == 41001 { 41002 } else { 41001 };
        own("registry", caller);
        own("registry/fixture.env", caller);
        own("state", caller);
        for action in ["status", "list"] {
            let accepted = run(caller, action);
            assert!(
                accepted.status.success(),
                "same-account acceptance: {accepted:?}"
            );
            own("state", other);
            let refusal = run(caller, action);
            assert_eq!(refusal.status.code(), Some(2));
            assert_eq!(refusal.stdout, b"");
            let detail = String::from_utf8_lossy(&refusal.stderr);
            let expected =
                format!("state-root owner uid is {other}, not process effective uid {caller}");
            assert!(detail.contains(&expected), "{action}: {detail}");
            own("state", caller);
            own("registry", other);
            let refusal = run(caller, action);
            assert_eq!(refusal.status.code(), Some(2));
            assert_eq!(refusal.stdout, b"");
            let detail = String::from_utf8_lossy(&refusal.stderr);
            let expected =
                format!("loop registry owner uid is {other}, not process effective uid {caller}");
            assert!(detail.contains(&expected), "{action}: {detail}");
            own("registry", caller);
        }
    }
}

/// ´test:integration:requests-helper-decodes-worker-context-before-permission-mutation´
#[test]
fn requests_helper_decodes_worker_context_before_permission_mutation() {
    let fixture = OwnerFixture::new();
    let context = fixture.0.join("worker-context.json");
    std::fs::write(&context, json!({"hook_event_name":"PreToolUse","permission_mode":"default","session_id":"fixture","cwd":fixture.0,"agent_id":"worker","transcript_path":"/fixture/subagents/agent-worker.jsonl","tool_name":"Bash","tool_use_id":"worker-use","tool_input":{"command":"true"}}).to_string()).expect("worker-shaped request");
    let mut child = Command::new(env!("CARGO_BIN_EXE_requests-helper"))
        .args(["triage", "--loop", "fixture"])
        .env_clear()
        .env(
            "PERMISSION_TRIAGE_LOOP_REGISTRY",
            fixture.0.join("registry"),
        )
        .env("PERMISSION_TRIAGE_REQUEST_CONTEXT", &context)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("worker context helper");
    support::write_payload(
        child.stdin.take().expect("stdin"),
        b"{\"schema\":1,\"items\":[]}",
        "worker document",
    );
    let output = child.wait_with_output().expect("worker refusal");
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(output.stdout, b"");
    let refusal: Value = serde_json::from_slice(&output.stderr).expect("refusal JSON");
    assert!(
        refusal["detail"]
            .as_str()
            .expect("detail")
            .contains("no registered loop authority"),
        "{refusal}"
    );
    assert_eq!(
        std::fs::read_dir(fixture.0.join("state"))
            .expect("unchanged state")
            .count(),
        0
    );
}

impl Drop for OwnerFixture {
    fn drop(&mut self) {
        let _removed = std::fs::remove_dir_all(&self.0);
    }
}

/// ´test:integration:requests-owner-answers-named-and-pending-rows´
#[test]
fn requests_owner_answers_named_and_pending_rows() {
    let fixture = OwnerFixture::new();
    let id = "a".repeat(64);
    let absent = "b".repeat(64);
    let terminal = "c".repeat(64);
    let query = json!({"schema":1,"ids":[id,absent,terminal]});
    let empty = success(fixture.invoke("--owner-rows", "", &query));
    assert_eq!(empty["rows"][0]["record"], Value::Null);
    assert_eq!(empty["rows"][0]["token"], Value::Null);
    assert_eq!(empty["rows"][1]["record"], Value::Null);
    let row = request_core::Request::filed(
        id.clone(),
        "door-before-effect".to_owned(),
        json!({"source_id":"run:a","record":{"id":"run:a"}}),
        "worker".to_owned(),
        "run".to_owned(),
        0,
    );
    let terminal_row = request_core::Request::filed(
        terminal.clone(),
        "door-before-effect".to_owned(),
        json!({"source_id":"run:c","record":{"id":"run:c"}}),
        "worker".to_owned(),
        "run".to_owned(),
        0,
    );
    let mut input = json!({"schema":1,"records":[row,terminal_row],"document":{"schema":1,"items":[{"id":id,"decision":{"answer":{"outcome":"allow"},"reason":"fixture decision"}},{"id":terminal,"decision":{"answer":{"outcome":"allow"},"reason":"terminal decision"}}]},"id":null,"pending":false,"now_ns":100,"expected":null,"publication":null});
    fixture.commit("triage", &mut input);
    input["records"] = json!([]);
    input["document"] = json!({"schema":1,"id":terminal,"claim":"terminal-claim"});
    fixture.commit("claim", &mut input);
    input["document"] =
        json!({"schema":1,"id":terminal,"claim":"terminal-claim","result":{"performed":true}});
    fixture.commit("complete", &mut input);
    let named = success(fixture.invoke("--owner-rows", "", &query));
    let pending = success(fixture.invoke("--owner-pending", "", &Value::Null));
    assert_eq!(named["rows"][0], pending["rows"][0]);
    assert_eq!(named["rows"][1]["record"], Value::Null);
    assert_eq!(named["rows"][1]["token"], Value::Null);
    assert_eq!(pending["rows"].as_array().expect("pending rows").len(), 1);
    assert_eq!(named["rows"][2]["record"]["state"], "completed");
    assert!(named["rows"][0]["token"].as_str().is_some());
    assert_eq!(named["rows"][0]["token"].as_str().expect("token").len(), 64);
    assert!(named.get("collection").is_none());
}

fn refusal_class(output: &Output) -> String {
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert_eq!(output.stdout, b"");
    let refusal: Value = serde_json::from_slice(&output.stderr).expect("helper refusal JSON");
    refusal["class"].as_str().expect("refusal class").to_owned()
}

/// ´test:integration:requests-owner-door-inventory-selects-runs´
#[test]
fn requests_owner_door_inventory_selects_runs() {
    let fixture = OwnerFixture::new();
    let rows = [("a".repeat(64), "run-a"), ("b".repeat(64), "run-b")].map(|(id, run)| {
        request_core::Request::filed(
            id,
            "door-before-effect".to_owned(),
            json!({"source_id":format!("{run}:a"),"record":{"id":format!("{run}:a")}}),
            "worker".to_owned(),
            run.to_owned(),
            0,
        )
    });
    let mut input = json!({"schema":1,"records":rows,"document":{"schema":1,"items":[{"id":"a".repeat(64),"decision":{"answer":{"outcome":"allow"},"reason":"first"}},{"id":"b".repeat(64),"decision":{"answer":{"outcome":"allow"},"reason":"second"}}]},"id":null,"pending":false,"now_ns":100,"expected":null,"publication":null});
    fixture.commit("triage", &mut input);
    let selected = success(fixture.invoke(
        "--owner-door-rows",
        "",
        &json!({"schema":1,"runs":["run-a"]}),
    ));
    assert_eq!(selected["rows"].as_array().expect("door rows").len(), 1);
    assert_eq!(selected["rows"][0]["run"], "run-a");
    let named = success(fixture.invoke(
        "--owner-rows",
        "",
        &json!({"schema":1,"ids":["a".repeat(64)]}),
    ));
    assert_eq!(selected["tokens"], json!([named["rows"][0]["token"]]));
    assert!(selected.get("collection").is_none());
    let complete =
        success(fixture.invoke("--owner-run-rows", "", &json!({"schema":1,"run":"run-a"})));
    assert_eq!(complete["complete"], true);
    assert_eq!(complete["selected"], 1);
    assert_eq!(complete["rows"][0]["run"], "run-a");
    assert_eq!(
        fixture
            .invoke(
                "--owner-door-rows",
                "",
                &json!({"schema":1,"runs":["run-a","run-a"]})
            )
            .status
            .code(),
        Some(2)
    );
}

/// ´test:integration:requests-owner-bulk-rewrite-binds-complete-door-selection´
#[test]
#[allow(clippy::too_many_lines)]
fn requests_owner_bulk_rewrite_binds_complete_door_selection() {
    let fixture = OwnerFixture::new();
    let mut rows = (0..4097)
        .map(|index| {
            let id = format!("{index:064x}");
            request_core::Request::filed(
                id,
                "door-before-effect".to_owned(),
                json!({"source_id":format!("run:{index}"),"record":{"id":format!("run:{index}")}}),
                "worker".to_owned(),
                "run".to_owned(),
                0,
            )
        })
        .collect::<Vec<_>>();
    let last = rows.pop().expect("last row");
    let mut setup = json!({"schema":1,"records":rows,"document":{"schema":1,"items":[{"id":format!("{:064x}", 0),"decision":{"answer":{"outcome":"allow"},"reason":"fixture"}}]},"id":null,
        "pending":false,"now_ns":100,"expected":null,"publication":null});
    fixture.commit("triage", &mut setup);
    let last_id = last.id.clone();
    let mut remainder = json!({"schema":1,"records":[last],
        "document":{"schema":1,"items":[{"id":last_id,"mark_for_review":true}]},"id":null,
        "pending":false,"now_ns":101,"expected":null,"publication":null});
    fixture.commit("triage", &mut remainder);
    let selection = success(fixture.invoke("--owner-rewrite-rows", "", &Value::Null));
    let rows = selection["rows"].as_array().expect("complete selection");
    assert_eq!(rows.len(), 4097);
    let mut publication = rows
        .iter()
        .map(|row| row["record"].clone())
        .collect::<Vec<_>>();
    publication[0]["body"]["record"]["note"] = json!("rewritten");
    let input = json!({"schema":1,
        "scope":{"kinds":["door-before-effect","door-after-effect"],"operations":["rewrite-door"]},
        "preimages":rows.iter().map(|row| json!({"id":row["id"],"token":row["token"]})).collect::<Vec<_>>(),
        "records":[],"document":null,"id":null,"pending":false,"now_ns":101,
        "publication":publication});
    let preview = success(fixture.invoke("--owner-bulk-preview", "rewrite-door", &input));
    assert_eq!(preview["selection"], selection["rows"]);
    assert_eq!(preview["rows"].as_array().expect("changed rows").len(), 1);
    let gateway = request_core::Request::filed(
        "f".repeat(64),
        "gateway-proposal".to_owned(),
        json!({"schema":1,"loop_name":"fixture","gateway_id":"a".repeat(64),
            "registration_digest":"b".repeat(64),"proposal":{"schema":1,"lane":"lane",
            "seq":1,"argv":["/bin/true"],"reason":"fixture",
            "queued_unix_ms":1,"timeout_seconds":60}}),
        "lane".to_owned(),
        "1".to_owned(),
        1_000_000,
    );
    let other = json!({"schema":1,"scope":{"kinds":["gateway-proposal"],"operations":["file"]},
        "preimages":[{"id":"f".repeat(64),"token":null}],"records":[gateway],
        "document":null,"id":null,"pending":false,"now_ns":102,"publication":null});
    success(fixture.invoke("--owner-scoped-commit", "file", &other));
    let applied = success(fixture.invoke("--owner-bulk-commit", "rewrite-door", &input));
    assert_eq!(applied["selection"], preview["selection"]);
    assert_eq!(applied["rows"], preview["rows"]);
    assert_ne!(applied["revision"], preview["revision"]);
    assert_eq!(
        refusal_class(&fixture.invoke("--owner-bulk-commit", "rewrite-door", &input)),
        "requests-conflict"
    );
    assert_eq!(
        success(fixture.invoke("--owner-rewrite-rows", "", &Value::Null))["rows"][0]["record"]["body"]
            ["record"]["note"],
        "rewritten"
    );
    let latest = success(fixture.invoke("--owner-rewrite-rows", "", &Value::Null));
    let named = latest["rows"].as_array().expect("latest rows");
    let current = json!({"schema":1,
        "scope":{"kinds":["door-before-effect","door-after-effect"],"operations":["rewrite-door"]},
        "preimages":named.iter().map(|row| json!({"id":row["id"],"token":row["token"]})).collect::<Vec<_>>(),
        "records":[],"document":null,"id":null,"pending":false,"now_ns":103,
        "publication":named.iter().map(|row| row["record"].clone()).collect::<Vec<_>>()});
    success(fixture.invoke("--owner-bulk-preview", "rewrite-door", &current));
    let added = request_core::Request::filed(
        "e".repeat(64),
        "door-before-effect".to_owned(),
        json!({"source_id":"run:added","record":{"id":"run:added"}}),
        "worker".to_owned(),
        "run".to_owned(),
        0,
    );
    let mut add = json!({"schema":1,"records":[added],
        "document":{"schema":1,"items":[{"id":"e".repeat(64),
            "decision":{"answer":{"outcome":"allow"},"reason":"fixture"}}]},
        "id":null,"pending":false,"now_ns":104,"expected":null,"publication":null});
    fixture.commit("triage", &mut add);
    let changed_membership = fixture.invoke("--owner-bulk-commit", "rewrite-door", &current);
    assert_eq!(refusal_class(&changed_membership), "requests-conflict");
    assert!(
        String::from_utf8_lossy(&changed_membership.stderr)
            .contains("bulk door membership changed")
    );
    let latest = success(fixture.invoke("--owner-rewrite-rows", "", &Value::Null));
    let selected = latest["rows"].as_array().expect("selection after addition");
    let mut invalid_last = json!({"schema":1,
        "scope":{"kinds":["door-before-effect","door-after-effect"],"operations":["rewrite-door"]},
        "preimages":selected.iter().map(|row| json!({"id":row["id"],"token":row["token"]})).collect::<Vec<_>>(),
        "records":[],"document":null,"id":null,"pending":false,"now_ns":105,
        "publication":selected.iter().map(|row| row["record"].clone()).collect::<Vec<_>>()});
    invalid_last["publication"][0]["body"]["record"]["note"] = json!("must-not-publish");
    invalid_last["publication"]
        .as_array_mut()
        .expect("publication")
        .last_mut()
        .expect("last row")["body"]["source_id"] = json!("changed-source");
    assert_eq!(
        refusal_class(&fixture.invoke("--owner-bulk-commit", "rewrite-door", &invalid_last)),
        "requests-conflict"
    );
    let unchanged = success(fixture.invoke("--owner-rewrite-rows", "", &Value::Null));
    assert_eq!(
        unchanged["rows"], latest["rows"],
        "last-row refusal changes no member"
    );
}

/// ´test:integration:requests-owner-query-returns-only-requested-answer´
#[test]
fn requests_owner_query_returns_only_requested_answer() {
    let fixture = OwnerFixture::new();
    let id = "a".repeat(64);
    let row = request_core::Request::filed(
        id.clone(),
        "door-before-effect".to_owned(),
        json!({"source_id":"run:a","record":{"id":"run:a"}}),
        "worker".to_owned(),
        "run".to_owned(),
        0,
    );
    let mut input = json!({"schema":1,"records":[row],"document":{"schema":1,"items":[{"id":id,"mark_for_review":true}]},"id":null,"pending":false,"now_ns":100,"expected":null,"publication":null});
    fixture.commit("triage", &mut input);
    let empty =
        json!({"schema":1,"records":[],"document":null,"id":null,"pending":false,"now_ns":101});
    let status = success(fixture.invoke(
        "--owner-query",
        "status",
        &json!({"envelope":empty,"state":null}),
    ));
    assert!(status["counts"].is_array());
    assert!(status.get("collection").is_none());
    let selected = success(fixture.invoke(
        "--owner-query",
        "list",
        &json!({"envelope":empty,"state":"marked"}),
    ));
    assert_eq!(
        selected["requests"].as_array().expect("marked rows").len(),
        1
    );
    assert_eq!(selected["requests"][0]["id"], id);
    assert!(selected.get("collection").is_none());
    let other = success(fixture.invoke(
        "--owner-query",
        "list",
        &json!({"envelope":empty,"state":"waiting"}),
    ));
    assert_eq!(other["requests"].as_array().expect("other rows").len(), 0);
}

/// ´test:integration:requests-owner-scoped-batch-binds-named-content´
#[test]
#[allow(clippy::too_many_lines)]
fn requests_owner_scoped_batch_binds_named_content() {
    let fixture = OwnerFixture::new();
    let first = "a".repeat(64);
    let second = "b".repeat(64);
    let rows = [&first, &second].map(|id| {
        request_core::Request::filed(
            (*id).clone(),
            "door-before-effect".to_owned(),
            json!({"source_id":id,"record":{"id":id}}),
            "worker".to_owned(),
            "run".to_owned(),
            0,
        )
    });
    let setup = json!({"schema":1,"scope":{"kinds":["door-before-effect"],"operations":["triage"]},"preimages":[{"id":first,"token":null},{"id":second,"token":null}],"records":rows,"document":{"schema":1,"items":[{"id":first,"decision":{"answer":{"outcome":"allow"},"reason":"first"}},{"id":second,"decision":{"answer":{"outcome":"allow"},"reason":"second"}}]},"id":null,"pending":false,"now_ns":100,"publication":null});
    let mut missing_token = setup.clone();
    missing_token["preimages"][0]
        .as_object_mut()
        .expect("preimage")
        .remove("token");
    assert_eq!(
        fixture
            .invoke("--owner-scoped-commit", "triage", &missing_token)
            .status
            .code(),
        Some(2)
    );
    assert!(!fixture.0.join("state/escalations.jsonl").exists());
    let created = success(fixture.invoke("--owner-scoped-commit", "triage", &setup));
    assert_eq!(created["rows"].as_array().expect("created rows").len(), 2);
    let query = json!({"schema":1,"ids":[first,second]});
    let initial = success(fixture.invoke("--owner-rows", "", &query));
    let first_token = initial["rows"][0]["token"].clone();
    let second_token = initial["rows"][1]["token"].clone();
    let mut absent_token = setup;
    absent_token["preimages"] = json!([{"id":"c".repeat(64),"token":first_token}]);
    absent_token["records"] = json!([]);
    absent_token["document"] = json!({"schema":1,"id":"c".repeat(64),"claim":"absent"});
    absent_token["scope"]["operations"] = json!(["claim"]);
    assert_eq!(
        refusal_class(&fixture.invoke("--owner-scoped-commit", "claim", &absent_token)),
        "requests-conflict"
    );
    let mut present_null = absent_token.clone();
    present_null["preimages"] = json!([{"id":first,"token":null}]);
    present_null["document"]["id"] = json!(first);
    assert_eq!(
        refusal_class(&fixture.invoke("--owner-scoped-commit", "claim", &present_null)),
        "requests-conflict"
    );
    let mut undeclared = present_null.clone();
    undeclared["preimages"] = json!([{"id":first,"token":first_token}]);
    undeclared["scope"]["operations"] = json!(["withdraw"]);
    assert_eq!(
        refusal_class(&fixture.invoke("--owner-scoped-commit", "claim", &undeclared)),
        "requests-permission"
    );
    let mut unrelated = json!({"schema":1,"records":[],"document":{"schema":1,"id":second,"claim":"other-claim"},"id":null,"pending":false,"now_ns":101,"expected":null,"publication":null});
    fixture.commit("claim", &mut unrelated);
    let mut scoped = json!({"schema":1,"scope":{"kinds":["door-before-effect"],"operations":["claim"]},"preimages":[{"id":first,"token":first_token}],"records":[],"document":{"schema":1,"id":first,"claim":"first-claim"},"id":null,"pending":false,"now_ns":102,"publication":null});
    let mut unbound_preview = scoped.clone();
    unbound_preview["preimages"][0]["token"] = Value::Null;
    let preview = success(fixture.invoke("--owner-scoped-preview", "claim", &unbound_preview));
    assert_eq!(preview["rows"].as_array().expect("changed rows").len(), 1);
    assert_eq!(
        preview["before_rows"]
            .as_array()
            .expect("named before rows")
            .len(),
        1
    );
    assert_eq!(preview["before_rows"][0]["id"], first);
    assert_eq!(preview["before_tokens"][0]["id"], first);
    assert_eq!(preview["before_tokens"][0]["token"], first_token);
    assert!(preview["before_tokens"][0].get("record").is_none());
    assert!(preview.get("collection").is_none());
    assert_eq!(
        success(fixture.invoke("--owner-scoped-commit", "claim", &scoped)),
        preview
    );
    let after_claim = success(fixture.invoke("--owner-rows", "", &query));
    let current_token = after_claim["rows"][0]["token"].clone();
    assert_ne!(current_token, first_token);
    let mut repeat_claim = scoped.clone();
    repeat_claim["preimages"] = json!([{"id":first,"token":current_token}]);
    assert_eq!(
        success(fixture.invoke("--owner-scoped-commit", "claim", &repeat_claim))["result"]["claimed"],
        false
    );
    let mut unbound = scoped.clone();
    unbound["preimages"] = json!([]);
    assert_eq!(
        fixture
            .invoke("--owner-scoped-commit", "claim", &unbound)
            .status
            .code(),
        Some(2)
    );
    scoped["scope"]["operations"] = json!(["withdraw"]);
    scoped["document"] = json!({"schema":1,"id":first});
    let saved = std::fs::read(fixture.0.join("state/escalations.jsonl")).expect("saved journal");
    assert_eq!(
        fixture
            .invoke("--owner-scoped-commit", "withdraw", &scoped)
            .status
            .code(),
        Some(2)
    );
    scoped["preimages"] =
        json!([{"id":first,"token":current_token},{"id":second,"token":second_token}]);
    assert_eq!(
        fixture
            .invoke("--owner-scoped-commit", "withdraw", &scoped)
            .status
            .code(),
        Some(2)
    );
    scoped["preimages"] = json!([{"id":first,"token":current_token}]);
    scoped["scope"]["kinds"] = json!(["gateway-proposal"]);
    assert_eq!(
        fixture
            .invoke("--owner-scoped-commit", "withdraw", &scoped)
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        std::fs::read(fixture.0.join("state/escalations.jsonl")).expect("unchanged journal"),
        saved
    );
    let mut missing_publication = scoped.clone();
    missing_publication["scope"]["operations"] = json!(["rewrite-door"]);
    missing_publication["document"] = Value::Null;
    assert_eq!(
        fixture
            .invoke(
                "--owner-scoped-commit",
                "rewrite-door",
                &missing_publication
            )
            .status
            .code(),
        Some(2)
    );
    scoped["scope"]["kinds"] = json!(["door-before-effect"]);
    for add_note in [true, false] {
        let selection = success(fixture.invoke("--owner-rewrite-rows", "", &Value::Null));
        let rows = selection["rows"].as_array().expect("door selection");
        let mut rewrite = json!({"schema":1,
            "scope":{"kinds":["door-before-effect","door-after-effect"],"operations":["rewrite-door"]},
            "preimages":rows.iter().map(|row| json!({"id":row["id"],"token":row["token"]})).collect::<Vec<_>>(),
            "records":[],"document":null,"id":null,"pending":false,"now_ns":103,
            "publication":rows.iter().map(|row| row["record"].clone()).collect::<Vec<_>>()});
        let record = rewrite["publication"][0]["body"]["record"]
            .as_object_mut()
            .expect("door record");
        if add_note {
            record.insert("note".to_owned(), json!("changed"));
        } else {
            record.remove("note");
        }
        success(fixture.invoke("--owner-bulk-commit", "rewrite-door", &rewrite));
    }
    let restored = success(fixture.invoke("--owner-rows", "", &query));
    assert_eq!(restored["rows"][0]["token"], current_token);
    let applied = success(fixture.invoke("--owner-scoped-commit", "withdraw", &scoped));
    assert_eq!(applied["rows"][0]["record"]["waiter_gone"], true);
}

/// ´test:integration:requests-owner-scoped-gateway-keeps-caller-authority´
#[test]
fn requests_owner_scoped_gateway_keeps_caller_authority() {
    let fixture = OwnerFixture::new();
    let id = request_core::request_id(b"scoped-gateway");
    let row = request_core::Request::filed(
        id.clone(),
        "gateway-proposal".to_owned(),
        json!({"schema":1,"loop_name":"fixture","gateway_id":"a".repeat(64),
            "registration_digest":"b".repeat(64),"proposal":{"schema":1,"lane":"lane",
            "seq":1,"argv":["/bin/true"],"reason":"fixture",
            "queued_unix_ms":1,"timeout_seconds":60}}),
        "lane".to_owned(),
        "1".to_owned(),
        1_000_000,
    );
    let file = json!({"schema":1,"scope":{"kinds":["gateway-proposal"],"operations":["file"]},
        "preimages":[{"id":id,"token":null}],"records":[row],"document":null,
        "id":null,"pending":false,"now_ns":100,"publication":null});
    success(fixture.invoke("--owner-scoped-commit", "file", &file));
    let selected = success(fixture.invoke(
        "--owner-gateway-rows",
        "",
        &json!({"schema":1,"gateway_id":"a".repeat(64)}),
    ));
    assert_eq!(selected["rows"].as_array().expect("selected rows").len(), 1);
    assert_eq!(selected["rows"][0]["id"], id);
    assert!(selected.get("collection").is_none());
    assert_eq!(
        success(fixture.invoke(
            "--owner-gateway-rows",
            "",
            &json!({"schema":1,"gateway_id":"c".repeat(64)}),
        ))["rows"],
        json!([])
    );
    let named = success(fixture.invoke("--owner-rows", "", &json!({"schema":1,"ids":[id]})));
    let saved = std::fs::read(fixture.0.join("state/escalations.jsonl")).expect("journal");
    let mark = json!({"schema":1,"scope":{"kinds":["gateway-proposal"],"operations":["triage"]},
        "preimages":[{"id":id,"token":named["rows"][0]["token"]}],"records":[],
        "document":{"schema":1,"items":[{"id":id,"mark_for_review":true}]},
        "id":null,"pending":false,"now_ns":101,"publication":null});
    assert_eq!(
        refusal_class(&fixture.invoke("--owner-scoped-commit", "triage", &mark)),
        "requests-authority"
    );
    assert_eq!(
        std::fs::read(fixture.0.join("state/escalations.jsonl")).expect("unchanged journal"),
        saved
    );
    let context = fixture.0.join("orchestrator-context.json");
    std::fs::write(
        &context,
        json!({"hook_event_name":"PreToolUse","permission_mode":"default",
        "session_id":"fixture","cwd":fixture.0,"tool_name":"Bash","tool_use_id":"owner-use",
        "tool_input":{"command":"true"}})
        .to_string(),
    )
    .expect("orchestrator context");
    let accepted = success(fixture.invoke_with_context(
        "--owner-scoped-commit",
        "triage",
        &mark,
        Some(&context),
    ));
    assert_eq!(accepted["rows"][0]["record"]["state"], "marked");
}

/// ´test:integration:requests-owner-scoped-adjudication-refuses-stale-review´
#[test]
fn requests_owner_scoped_adjudication_refuses_stale_review() {
    let fixture = OwnerFixture::new();
    let id = "d".repeat(64);
    let row = request_core::Request::filed(
        id.clone(),
        "door-before-effect".to_owned(),
        json!({"source_id":"run:d","record":{"id":"run:d"}}),
        "worker".to_owned(),
        "run".to_owned(),
        0,
    );
    let marked = success(fixture.invoke(
        "--owner-scoped-commit",
        "triage",
        &json!({"schema":1,"scope":{"kinds":["door-before-effect"],"operations":["triage"]},
            "preimages":[{"id":id,"token":null}],"records":[row],
            "document":{"schema":1,"items":[{"id":id,"mark_for_review":true}]},
            "id":null,"pending":false,"now_ns":100,"publication":null}),
    ));
    let mut token = marked["rows"][0]["token"].clone();
    let mut first_review = Value::Null;
    for turn in 0..2 {
        let reviewed = success(fixture.invoke(
            "--owner-scoped-commit",
            "review",
            &json!({"schema":1,"scope":{"kinds":["door-before-effect"],"operations":["review"]},
                "preimages":[{"id":id,"token":token}],"records":[],"document":null,
                "id":id,"pending":false,"now_ns":101+turn,"publication":null}),
        ));
        if turn == 0 {
            first_review = reviewed["result"]["review"]["review_id"].clone();
        }
        token = reviewed["rows"][0]["token"].clone();
    }
    let stale = json!({"schema":1,"scope":{"kinds":["door-before-effect"],"operations":["adjudicate"]},
        "preimages":[{"id":id,"token":token}],"records":[],
        "document":{"schema":1,"id":id,"review_id":first_review,
            "decision":{"answer":{"outcome":"allow"},"reason":"fixture"}},
        "id":null,"pending":false,"now_ns":104,"publication":null});
    assert_eq!(
        refusal_class(&fixture.invoke("--owner-scoped-commit", "adjudicate", &stale)),
        "requests-review-id"
    );
}

/// ´test:integration:requests-owner-preview-commit-and-service-claims´
#[test]
#[allow(clippy::too_many_lines)]
fn requests_owner_preview_commit_and_service_claims() {
    let fixture = OwnerFixture::new();
    let id = "e".repeat(64);
    let row = request_core::Request::filed(
        id.clone(),
        "door-before-effect".to_owned(),
        json!({"source_id":"run:e","record":{"id":"run:e"}}),
        "worker".to_owned(),
        "run".to_owned(),
        0,
    );
    let mut input = json!({"schema":1,"records":[row],"document":{"schema":1,"items":[{"id":id,"decision":{"answer":{"outcome":"allow"},"reason":"fixture decision"}}]},"id":null,"pending":false,"now_ns":100,"expected":null,"publication":null});
    let mut scoped = OwnerFixture::scoped_input("triage", &input);
    let preview = success(fixture.invoke("--owner-scoped-preview", "triage", &scoped));
    assert!(!fixture.0.join("state/escalations.jsonl").exists());
    scoped["preimages"] = preview["before_tokens"].clone();
    scoped["publication"] = json!([preview["rows"][0]["record"]]);
    scoped["publication"][0]["decision"]["answer"]["outcome"] = json!("refuse");
    assert_eq!(
        fixture
            .invoke("--owner-scoped-commit", "triage", &scoped)
            .status
            .code(),
        Some(2)
    );
    assert!(!fixture.0.join("state/escalations.jsonl").exists());
    scoped["publication"] = Value::Null;
    let applied = success(fixture.invoke("--owner-scoped-commit", "triage", &scoped));
    assert_eq!(applied["rows"][0]["record"]["state"], "service-pending");
    let bytes = std::fs::read(fixture.0.join("state/escalations.jsonl")).expect("durable journal");
    assert_eq!(
        fixture
            .invoke("--owner-scoped-commit", "triage", &scoped)
            .status
            .code(),
        Some(2)
    );
    assert_eq!(
        std::fs::read(fixture.0.join("state/escalations.jsonl")).expect("unchanged journal"),
        bytes
    );
    input["records"] = json!([]);
    input["document"] = json!({"schema":1,"id":id,"claim":"service-e"});
    let claimed = fixture.commit("claim", &mut input);
    assert_eq!(claimed["result"]["claimed"], true);
    assert_eq!(
        fixture.commit("claim", &mut input)["result"]["claimed"],
        false
    );
    input["document"]["result"] = json!({"outcome":"completed","performed":true});
    fixture.commit("complete", &mut input);
    let exported = fixture.saved();
    assert_eq!(exported["requests"][0]["state"], "completed");
    let collection: request_core::Collection =
        serde_json::from_value(exported).expect("collection");
    assert!(collection.requests[0].answer().is_some());
    let gone_id = "f".repeat(64);
    let gone = request_core::Request::filed(
        gone_id.clone(),
        "door-before-effect".to_owned(),
        json!({"source_id":"run:f","record":{"id":"run:f"}}),
        "worker".to_owned(),
        "run".to_owned(),
        0,
    );
    input["records"] = json!([gone]);
    input["document"] = json!({"schema":1,"id":gone_id});
    fixture.commit("withdraw", &mut input);
    input["records"] = json!([]);
    input["document"] = json!({"schema":1,"items":[{"id":gone_id,"decision":{"answer":{"outcome":"allow"},"reason":"late judgement"}}]});
    fixture.commit("triage", &mut input);
    input["document"] = json!({"schema":1,"id":gone_id,"claim":"service-f"});
    let gone_result = fixture.commit("claim", &mut input);
    assert_eq!(gone_result["result"]["claimed"], false);
    let gone_row = &gone_result["collection"]["requests"][1];
    assert_eq!(gone_row["state"], "completed");
    assert_eq!(gone_row["service_result"]["performed"], false);
}

/// ´test:integration:gateway-filing-cannot-supply-judgement-or-another-loop´
#[test]
fn gateway_filing_cannot_supply_judgement_or_another_loop() {
    let fixture = OwnerFixture::new();
    let id = request_core::request_id(b"gateway-fixture");
    let body = json!({"schema":1,"loop_name":"fixture","gateway_id":"a".repeat(64),
        "registration_digest":"b".repeat(64),"proposal":{"schema":1,"lane":"lane",
        "seq":1,"argv":["/bin/true"],"reason":"fixture","queued_unix_ms":1,"timeout_seconds":60}});
    let mut row = request_core::Request::filed(
        id.clone(),
        "gateway-proposal".into(),
        body,
        "lane".into(),
        "1".into(),
        1_000_000,
    );
    let envelope = |row: &request_core::Request| {
        json!({"schema":1,"records":[row],"document":null,"id":null,
        "pending":false,"now_ns":100,"expected":null,"publication":null})
    };
    let original = row.clone();
    row.state = request_core::State::ServicePending;
    row.decision_state = Some(request_core::State::TriageDecided);
    row.decision = Some(request_core::Decision {
        answer: json!({"outcome":"approve"}),
        reason: "forged".into(),
    });
    assert_eq!(
        fixture
            .invoke(
                "--owner-scoped-preview",
                "file",
                &OwnerFixture::scoped_input("file", &envelope(&row))
            )
            .status
            .code(),
        Some(2)
    );
    row = original.clone();
    row.body["loop_name"] = json!("another-loop");
    assert_eq!(
        fixture
            .invoke(
                "--owner-scoped-preview",
                "file",
                &OwnerFixture::scoped_input("file", &envelope(&row))
            )
            .status
            .code(),
        Some(2)
    );
    let mut input = envelope(&original);
    fixture.commit("file", &mut input);
    let saved = fixture.saved();
    let mut repeated = envelope(&original);
    fixture.commit("file", &mut repeated);
    assert_eq!(fixture.saved(), saved);
    for document in [
        json!({"schema":1,"items":[{"id":id,"mark_for_review":true}]}),
        json!({"schema":1,"items":[{"id":id,"decision":{"answer":{"outcome":"approve"},"reason":"forged"}}]}),
    ] {
        let input = json!({"schema":1,"records":[],"document":document,"id":null,"pending":false,
            "now_ns":100,"expected":null,"publication":null});
        assert_eq!(
            fixture
                .invoke(
                    "--owner-scoped-preview",
                    "triage",
                    &OwnerFixture::scoped_input("triage", &input)
                )
                .status
                .code(),
            Some(2)
        );
        assert_eq!(fixture.saved(), saved);
    }
    let mut obsolete = OwnerFixture::scoped_input("file", &envelope(&original));
    obsolete
        .as_object_mut()
        .expect("envelope")
        .remove("records");
    obsolete["doors"] = json!([]);
    assert_eq!(
        fixture
            .invoke("--owner-scoped-preview", "file", &obsolete)
            .status
            .code(),
        Some(2)
    );
}
