//! Real owner protocol evidence for the request-lock view boundary.
use super::super::{publication_tests, tests::Fixture};
use super::*;
use std::cell::RefCell;
use std::io::Write as _;

type CommitHook = Box<dyn FnOnce(&Store)>;
type CommitInputHook = Box<dyn FnOnce(&mut Value)>;
type ReadHook = Box<dyn FnOnce(&Client)>;
type ReplyHook = Box<dyn FnOnce(&mut Value)>;
thread_local! { static READ: RefCell<Option<ReadHook>> = const { RefCell::new(None) }; }
thread_local! { static REPLY: RefCell<Option<ReplyHook>> = const { RefCell::new(None) }; }
thread_local! { static COMMIT_INPUT: RefCell<Option<CommitInputHook>> = const { RefCell::new(None) }; }
thread_local! { static SERVICE_BOUNDARIES: RefCell<Option<[Value; 4]>> = const { RefCell::new(None) }; }
pub(super) fn before_owner_commit(input: &mut Value) {
    let hook = COMMIT_INPUT.with(|slot| slot.borrow_mut().take());
    if let Some(hook) = hook {
        hook(input);
    }
}
pub(super) fn capture_service_before(preview: &Value, candidate: &Collection, input: &Value) {
    SERVICE_BOUNDARIES.with(|slot| {
        if slot.borrow().is_some() {
            slot.replace(Some([
                json!({"schema":1,"revision":preview["revision"],"requests":[preview["rows"][0]["record"]]}),
                serde_json::to_value(candidate).expect("candidate value"),
                json!({"schema":1,"revision":preview["revision"],"requests":input["publication"]}),
                Value::Null,
            ]));
        }
    });
}
pub(super) fn capture_service_boundaries(
    preview: &Value,
    candidate: &Collection,
    input: &Value,
    reply: &Value,
) {
    SERVICE_BOUNDARIES.with(|slot| {
        if slot.borrow().is_some() {
            slot.replace(Some([
                json!({"schema":1,"revision":preview["revision"],"requests":[preview["rows"][0]["record"]]}),
                serde_json::to_value(candidate).expect("candidate value"),
                json!({"schema":1,"revision":preview["revision"],"requests":input["publication"]}),
                json!({"schema":1,"revision":reply["revision"],"requests":[reply["rows"][0]["record"]]}),
            ]));
        }
    });
}
pub(super) fn after_reply(reply: &mut Value) {
    let hook = REPLY.with(|slot| slot.borrow_mut().take());
    if let Some(hook) = hook {
        hook(reply);
    }
}
pub(super) fn after_read(client: &Client) {
    let hook = READ.with(|slot| slot.borrow_mut().take());
    if let Some(hook) = hook {
        hook(client);
    }
}
thread_local! { static COMMITTED: RefCell<Option<CommitHook>> = const { RefCell::new(None) }; }
pub(super) fn after_commit(store: &Store) {
    let hook = COMMITTED.with(|slot| slot.borrow_mut().take());
    if let Some(hook) = hook {
        hook(store);
    }
}
struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        COMMITTED.with(|slot| slot.replace(None));
        READ.with(|slot| slot.replace(None));
        REPLY.with(|slot| slot.replace(None));
        COMMIT_INPUT.with(|slot| slot.replace(None));
        SERVICE_BOUNDARIES.with(|slot| slot.replace(None));
    }
}

fn seed() -> (Fixture, Store, Client) {
    let fixture = Fixture::new();
    let store = publication_tests::provision(&fixture);
    for nonce in ["aa", "bb"] {
        store
            .file(crate::requests::tests::waiting(
                "R",
                nonce,
                3000,
                crate::requests::Mode::Audit,
            ))
            .expect("seed local custody");
    }
    fixture
        .command(
            &["triage", "alpha", "R"],
            br#"[{"id":"R:bb","action":"mark","reason":"fixture"}]"#,
        )
        .expect("bind real owner helper");
    let client = store.bound_client().unwrap().unwrap();
    (fixture, store, client)
}

/// ´test:unit:held-door-rows-supply-tokens-without-a-second-named-query´
#[test]
fn held_door_rows_supply_tokens_without_a_second_named_query() {
    if !publication_tests::in_namespace() {
        return;
    }
    let (_fixture, store, client) = seed();
    let guard = store
        .write_lock("fixture_token_view")
        .expect("request lock");
    client::start_call_count();
    let view = store.channel_owner_read(&client).expect("door rows");
    let known = common_id("alpha", "R:bb");
    assert!(view.requests.iter().any(|row| row.id == known));
    assert!(
        store
            .channel_named(&client, &known)
            .expect("cached row")
            .is_some()
    );
    let absent = "c".repeat(64);
    assert!(
        store
            .channel_named(&client, &absent)
            .expect("missing row")
            .is_none()
    );
    assert_eq!(
        client::take_call_phases(),
        ["--owner-door-rows", "--owner-rows"]
    );
    drop(guard);
    client::start_call_count();
    store
        .collection_legacy_review("R:bb")
        .expect("review uses preview tokens");
    let phases = client::take_call_phases();
    assert!(phases.contains(&"--owner-scoped-preview".to_owned()));
    assert!(phases.contains(&"--owner-scoped-commit".to_owned()));
    assert!(!phases.contains(&"--owner-rows".to_owned()));
}

/// ´test:unit:scoped-owner-command-completes-departed-row-outside-named-batch´
#[test]
fn scoped_owner_command_completes_departed_row_outside_named_batch() {
    if !publication_tests::in_namespace() {
        return;
    }
    let (fixture, store, client) = seed();
    fixture
        .command(
            &["triage", "alpha", "R"],
            br#"[{"id":"R:aa","action":"adjudicate","treatment":"allow","reason":"fixture"}]"#,
        )
        .expect("first row awaits service");
    let id = common_id("alpha", "R:aa");
    {
        let _guard = store.write_lock("fixture_departed").expect("request lock");
        store
            .channel_service_locked(
                &client,
                "withdraw",
                &json!({"schema":1,"id":id}),
                None,
                None,
            )
            .expect("first waiter departed");
    }
    let pending = client
        .call(
            "--owner-rows",
            "",
            "alpha",
            Some(&json!({"schema":1,"ids":[id]})),
        )
        .expect("departed row");
    assert_eq!(pending["rows"][0]["record"]["state"], "service-pending");
    assert_eq!(pending["rows"][0]["record"]["waiter_gone"], true);
    fixture
        .command(
            &["triage", "alpha", "R"],
            br#"[{"id":"R:bb","action":"adjudicate","treatment":"allow","reason":"fixture"}]"#,
        )
        .expect("different named row commits");
    let completed = client
        .call(
            "--owner-rows",
            "",
            "alpha",
            Some(&json!({"schema":1,"ids":[id]})),
        )
        .expect("departed completion");
    assert_eq!(completed["rows"][0]["record"]["state"], "completed");
    assert_eq!(
        completed["rows"][0]["record"]["service_result"]["reason"],
        "waiter-gone"
    );
}

/// ´test:unit:changing-owner-command-works-with-more-than-scoped-limit-live-doors´
#[test]
fn changing_owner_command_works_with_more_than_scoped_limit_live_doors() {
    use std::os::unix::fs::PermissionsExt as _;

    if !publication_tests::in_namespace() {
        return;
    }

    let fixture = Fixture::new();
    let store = publication_tests::provision(&fixture);
    let third = fixture.home.join("runs/.launch-T");
    std::fs::create_dir(&third).expect("third run");
    std::fs::set_permissions(&third, std::fs::Permissions::from_mode(0o700))
        .expect("third run mode");
    for (run, count) in [("R", 2048), ("S", 2048), ("T", 1)] {
        let rows = (0..count)
            .map(|number| {
                crate::requests::tests::waiting(
                    run,
                    &format!("{number:04x}"),
                    3000,
                    crate::requests::Mode::Audit,
                )
            })
            .collect::<Vec<_>>();
        store
            .commit_run(run, None, 1, &rows)
            .expect("production run writer");
    }
    fixture
        .command(
            &["triage", "alpha", "R"],
            br#"[{"id":"R:0000","action":"mark","reason":"fixture"}]"#,
        )
        .expect("one addressed row is admitted");
    let client = store.bound_client().expect("binding").expect("client");
    let id = common_id("alpha", "R:0000");
    let row = client
        .call(
            "--owner-rows",
            "",
            "alpha",
            Some(&json!({"schema":1,"ids":[id]})),
        )
        .expect("named owner row");
    assert_eq!(row["rows"][0]["record"]["state"], "marked");
}

fn seed_compute(reason: &str) -> (Fixture, Store, Client) {
    let fixture = Fixture::new();
    let store = publication_tests::provision(&fixture);
    let mut value =
        crate::requests::tests::waiting("R", "aa", 3000, crate::requests::Mode::Audit).into_value();
    let words = vec![
        "./tools/check".to_owned(),
        "--root".to_owned(),
        ".".to_owned(),
    ];
    value["class"] = json!("compute");
    value["operation"] = json!("compute");
    value["shape_key"] = json!(execute_command::checks::compute::shape(&words));
    value["would_do"]["reason"] = json!(reason);
    value["effect"]
        .as_object_mut()
        .expect("effect")
        .remove("bound");
    value["effect"]
        .as_object_mut()
        .expect("effect")
        .remove("output_bytes");
    value["effect"]["compute"] = json!({"words":words,"checkout_path":null,
        "checkout_ref":null,"checkout_commit":null,"wrapper_exit_status":null,
        "wrapper_wall_seconds":null,"wrapper_user_cpu_seconds":null,
        "wrapper_system_cpu_seconds":null,"preparation_wall_seconds":null,
        "tree_clean":null,"tree_change_count":null,"discarded":null});
    let record = crate::requests::RequestRecord::decode(value).expect("compute intent");
    store.file(record).expect("seed compute custody");
    store
        .file(crate::requests::tests::waiting(
            "R",
            "bb",
            3000,
            crate::requests::Mode::Audit,
        ))
        .expect("seed second request");
    fixture
        .command(
            &["triage", "alpha", "R"],
            br#"[{"id":"R:bb","action":"mark","reason":"fixture"}]"#,
        )
        .expect("bind owner helper");
    let client = store.bound_client().unwrap().unwrap();
    (fixture, store, client)
}

fn first_value_difference(path: &str, left: &Value, right: &Value) -> Option<String> {
    match (left, right) {
        (Value::Object(a), Value::Object(b)) => {
            let keys = a
                .keys()
                .chain(b.keys())
                .collect::<std::collections::BTreeSet<_>>();
            for key in keys {
                if !a.contains_key(key) || !b.contains_key(key) {
                    return Some(format!(
                        "{path}.{key}: {:?} -> {:?}",
                        a.get(key),
                        b.get(key)
                    ));
                }
                if let Some(diff) =
                    first_value_difference(&format!("{path}.{key}"), &a[key], &b[key])
                {
                    return Some(diff);
                }
            }
            None
        }
        (Value::Array(a), Value::Array(b)) => {
            if a.len() != b.len() {
                return Some(format!("{path}.len: {} -> {}", a.len(), b.len()));
            }
            a.iter().zip(b).enumerate().find_map(|(index, (a, b))| {
                first_value_difference(&format!("{path}[{index}]"), a, b)
            })
        }
        (Value::Number(a), Value::Number(b)) if a.is_f64() && b.is_f64() => {
            let a = a.as_f64().expect("left float").to_bits();
            let b = b.as_f64().expect("right float").to_bits();
            (a != b).then(|| format!("{path}: {a:016x} -> {b:016x}"))
        }
        _ => (left != right).then(|| format!("{path}: {left:?} -> {right:?}")),
    }
}

fn collection_row<'a>(collection: &'a Value, id: &str) -> &'a Value {
    collection["requests"]
        .as_array()
        .expect("collection rows")
        .iter()
        .find(|row| row["id"] == id)
        .expect("compute request")
}

fn selected_collection(collection: &Value, id: &str) -> Value {
    json!({"schema":1,"revision":collection["revision"],"requests":[collection_row(collection, id)]})
}

fn current_named_collection(client: &Client, id: &str) -> Value {
    let reply = client
        .call(
            "--owner-rows",
            "",
            "alpha",
            Some(&json!({"schema":1,"ids":[id]})),
        )
        .expect("named owner row");
    json!({"schema":1,"revision":reply["revision"],"requests":[reply["rows"][0]["record"]]})
}

fn same_value(path: &str, left: &Value, right: &Value) {
    assert!(
        first_value_difference(path, left, right).is_none(),
        "{}",
        first_value_difference(path, left, right).unwrap_or_default()
    );
}

fn record_only_float_bits(row: &Value) -> u64 {
    row["body"]["record"]["effect"]["compute"]["preparation_wall_seconds"]
        .as_f64()
        .expect("record-only float")
        .to_bits()
}

fn assert_record_only_publication(
    boundaries: [&Value; 4],
    id: &str,
    original: u64,
    shifted: u64,
    mixed: bool,
) {
    let [preview, candidate, submitted, reply] = boundaries;
    let preview_row = collection_row(preview, id);
    let candidate_row = collection_row(candidate, id);
    let submitted_row = collection_row(submitted, id);
    let reply_row = collection_row(reply, id);
    assert_eq!(preview_row["state"], "completed");
    assert_eq!(reply_row["state"], "completed");
    assert_eq!(record_only_float_bits(candidate_row), original);
    assert_eq!(
        record_only_float_bits(submitted_row),
        if mixed { shifted } else { original }
    );
    assert_eq!(
        record_only_float_bits(reply_row),
        if mixed { shifted } else { original }
    );
    same_value(
        "evaluated service result",
        &candidate_row["service_result"],
        &submitted_row["service_result"],
    );
    same_value("submitted -> reply", submitted, reply);
}

struct ComputeCase {
    wall_ns: u64,
    cpu_ns: u64,
    output_bytes: u64,
    queue_ns: Option<u64>,
    reason: &'static str,
    path: &'static str,
}

fn finished_compute_effect(record: &crate::requests::RequestRecord, case: &ComputeCase) -> Value {
    let wall = std::time::Duration::from_nanos(case.wall_ns).as_secs_f64();
    let cpu = std::time::Duration::from_nanos(case.cpu_ns).as_secs_f64();
    let mut detail = record.value()["effect"]["compute"].clone();
    detail["checkout_path"] = json!(case.path);
    detail["checkout_ref"] = record.value()["mirror_ref"].clone();
    detail["checkout_commit"] = json!("a".repeat(40));
    detail["wrapper_exit_status"] = json!(0);
    detail["wrapper_wall_seconds"] = json!(wall + 0.25);
    detail["wrapper_user_cpu_seconds"] = json!(cpu);
    detail["wrapper_system_cpu_seconds"] = json!(cpu / 3.0);
    detail["preparation_wall_seconds"] = json!(wall / 7.0);
    detail["tree_clean"] = json!(true);
    detail["tree_change_count"] = json!(0);
    detail["discarded"] = json!({"tracked":0,"untracked":0});
    let reply = json!({"reason":"door-complete","status":0,"ref_check":"not-applicable",
        "stdin_bytes":0,"stdout_bytes":case.output_bytes,"stderr_bytes":0,
        "queue_wall_seconds":case.queue_ns.map(|ns| std::time::Duration::from_nanos(ns).as_secs_f64()),
        "mediation_wall_seconds":cpu,"compute_wall_seconds":wall,"compute":detail});
    crate::door::effect_from_final(&reply)
}

fn measure_compute_case(case: &ComputeCase) {
    let (_fixture, store, client) = seed_compute(case.reason);
    let id = common_id("alpha", "R:aa");
    store
        .collection_command(
            "triage",
            Some(&json!({"schema":1,"items":[{"id":id,
        "decision":{"answer":{"outcome":"allow"},"reason":"fixture"}}]})),
            None,
            false,
        )
        .expect("triage through owner");
    store
        .channel_service_locked(
            &client,
            "claim",
            &json!({"schema":1,"id":id,"claim":"fixture-compute"}),
            None,
            None,
        )
        .expect("claim through owner");
    let mut record = store.request("R:aa").expect("local compute record");
    let effect = finished_compute_effect(&record, case);
    record
        .record_effect(effect.clone())
        .expect("door effect record");
    let document = json!({"schema":1,"id":id,"claim":"fixture-compute","result":effect});
    SERVICE_BOUNDARIES.with(|slot| slot.replace(Some(std::array::from_fn(|_| Value::Null))));
    let _reset = Reset;
    let completion =
        store.channel_service_locked(&client, "complete", &document, Some(&record), None);
    let [preview, candidate, submitted, reply] =
        SERVICE_BOUNDARIES.with(|slot| slot.borrow_mut().take().expect("service boundaries"));
    let encoded = serde_json::to_vec(&submitted).expect("client publication encoding");
    let decoded: Value = serde_json::from_slice(&encoded).expect("helper publication decoding");
    let boundary_diff = first_value_difference("candidate -> submitted", &candidate, &submitted)
        .or_else(|| first_value_difference("submitted -> helper parse", &submitted, &decoded));
    assert!(
        completion.is_ok(),
        "completion={completion:?}; boundary={boundary_diff:?}"
    );
    let stored = current_named_collection(&client, &id);
    let preview_row = collection_row(&preview, &id);
    let candidate_row = collection_row(&candidate, &id);
    same_value(
        "record.effect -> preview.service_result",
        &effect,
        &preview_row["service_result"],
    );
    same_value(
        "record -> candidate.body.record",
        record.value(),
        &candidate_row["body"]["record"],
    );
    same_value(
        "preview.service_result -> candidate.service_result",
        &preview_row["service_result"],
        &candidate_row["service_result"],
    );
    same_value("candidate -> submitted", &candidate, &submitted);
    same_value("submitted -> reply", &submitted, &reply);
    same_value(
        "reply -> stored",
        &reply,
        &selected_collection(&stored, &id),
    );
}

/// ´test:unit:service-claim-rereads-durable-row-after-scoped-conflict´
#[test]
fn service_claim_rereads_durable_row_after_scoped_conflict() {
    if !publication_tests::in_namespace() {
        return;
    }
    let (_fixture, store, client) = seed_compute("fixture claim");
    let id = common_id("alpha", "R:aa");
    store
        .collection_command(
            "triage",
            Some(&json!({"schema":1,"items":[{"id":id,
                "decision":{"answer":{"outcome":"allow"},"reason":"fixture"}}]})),
            None,
            false,
        )
        .expect("triage through owner");
    let other = client.clone();
    let other_id = id.clone();
    let _reset = Reset;
    COMMIT_INPUT.with(|slot| {
        slot.replace(Some(Box::new(move |_input| {
            let named = other
                .call(
                    "--owner-rows",
                    "",
                    "alpha",
                    Some(&json!({"schema":1,"ids":[other_id]})),
                )
                .expect("named row");
            other
                .call(
                    "--owner-scoped-commit",
                    "claim",
                    "alpha",
                    Some(&json!({"schema":1,
                        "scope":{"kinds":["door-before-effect"],"operations":["claim"]},
                        "preimages":[{"id":other_id,"token":named["rows"][0]["token"]}],
                        "records":[],"document":{"schema":1,"id":other_id,"claim":"same-claim"},
                        "id":null,"pending":false,"now_ns":request_core::now_ns().expect("clock"),
                        "publication":null})),
                )
                .expect("other claim commits first");
        })));
    });
    let result = store
        .channel_service_locked(
            &client,
            "claim",
            &json!({"schema":1,"id":id,"claim":"same-claim"}),
            None,
            None,
        )
        .expect("durable matching claim is recognized");
    assert_eq!(result["claimed"], false);
}

/// ´test:unit:held-door-token-refuses-a-stale-claim-after-another-helper-commit´
#[test]
fn held_door_token_refuses_a_stale_claim_after_another_helper_commit() {
    if !publication_tests::in_namespace() {
        return;
    }
    let (_fixture, store, client) = seed_compute("fixture held token");
    let id = common_id("alpha", "R:aa");
    store
        .collection_command(
            "triage",
            Some(&json!({"schema":1,"items":[{"id":id,
                "decision":{"answer":{"outcome":"allow"},"reason":"fixture"}}]})),
            None,
            false,
        )
        .expect("triage through owner");
    let key = store.channel_view_key().expect("request lock identity");
    let _held = super::super::view::Guard::acquired(key);
    store.channel_owner_read(&client).expect("held door answer");
    let token = super::super::view::token(key, &id).expect("held row token");
    let claim = |value: &str| {
        json!({"schema":1,
            "scope":{"kinds":["door-before-effect"],"operations":["claim"]},
            "preimages":[{"id":id,"token":token}],"records":[],
            "document":{"schema":1,"id":id,"claim":value},
            "id":null,"pending":false,
            "now_ns":request_core::now_ns().expect("clock"),"publication":null})
    };
    client
        .call(
            "--owner-scoped-commit",
            "claim",
            "alpha",
            Some(&claim("first-claim")),
        )
        .expect("another helper changes the row");
    let refusal = client
        .call(
            "--owner-scoped-commit",
            "claim",
            "alpha",
            Some(&claim("stale-claim")),
        )
        .expect_err("held token is stale");
    assert_eq!(refusal.kind, "requests-conflict");
    let observed = client
        .call(
            "--owner-rows",
            "",
            "alpha",
            Some(&json!({"schema":1,"ids":[id]})),
        )
        .expect("fresh named answer");
    assert_eq!(
        observed["rows"][0]["record"]["service_claim"],
        "first-claim"
    );
}

fn measure_record_only_float_change(mixed: bool) {
    let (fixture, store, client) = seed_compute("fixture record-only measurement");
    let id = common_id("alpha", "R:aa");
    store
        .collection_command(
            "triage",
            Some(&json!({"schema":1,"items":[{"id":id,
                "decision":{"answer":{"outcome":"allow"},"reason":"fixture"}}]})),
            None,
            false,
        )
        .expect("triage through owner");
    store
        .channel_service_locked(
            &client,
            "claim",
            &json!({"schema":1,"id":id,"claim":"fixture-record-only"}),
            None,
            None,
        )
        .expect("claim through owner");
    let mut record = store.request("R:aa").expect("local compute record");
    let mut effect = finished_compute_effect(
        &record,
        &ComputeCase {
            wall_ns: 1,
            cpu_ns: 2,
            output_bytes: 0,
            queue_ns: None,
            reason: "fixture record-only measurement",
            path: "/work/checkout",
        },
    );
    let original = 0x3de3_a256_c02c_62f3_u64;
    let shifted = original - 1;
    effect["compute"]["preparation_wall_seconds"] = json!(f64::from_bits(original));
    record
        .record_effect(effect.clone())
        .expect("door effect record");
    let document = json!({"schema":1,"id":id,"claim":"fixture-record-only","result":effect});
    let _reset = Reset;
    if mixed {
        let wanted = id.clone();
        COMMIT_INPUT.with(|slot| {
            slot.replace(Some(Box::new(move |input| {
                let row = input["publication"]
                    .as_array_mut()
                    .expect("published rows")
                    .iter_mut()
                    .find(|row| row["id"] == wanted)
                    .expect("door row");
                row["body"]["record"]["effect"]["compute"]["preparation_wall_seconds"] =
                    json!(f64::from_bits(shifted));
            })));
        });
    }
    SERVICE_BOUNDARIES.with(|slot| slot.replace(Some(std::array::from_fn(|_| Value::Null))));
    let completion =
        store.channel_service_locked(&client, "complete", &document, Some(&record), None);
    let [preview, candidate, submitted, reply] =
        SERVICE_BOUNDARIES.with(|slot| slot.borrow_mut().take().expect("service boundaries"));
    let stored = current_named_collection(&client, &id);
    same_value(
        "reply -> stored",
        &reply,
        &selected_collection(&stored, &id),
    );
    assert_record_only_publication(
        [&preview, &candidate, &submitted, &reply],
        &id,
        original,
        shifted,
        mixed,
    );
    let path = "body.record.effect.compute.preparation_wall_seconds";
    if mixed {
        let error = completion.expect_err("changed reply after successful commit");
        assert_eq!(error.kind, "requests-channel-refusal");
        assert_eq!(error.detail, "service publication reply differs");
        let difference = first_value_difference("collection", &candidate, &reply)
            .expect("record-only reply difference");
        assert!(difference.contains(path), "{difference}");
        assert!(difference.contains("3de3a256c02c62f3 -> 3de3a256c02c62f2"));
        store
            .record_incomplete("R", "R:aa", "requests-channel-refusal")
            .expect("door's incomplete marker");
        let status = fixture.command(&["status", "alpha"], b"").expect("status");
        assert_eq!(status["incomplete_attempt"]["phase"], "incomplete");
        assert_eq!(
            status["incomplete_attempt"]["reason"],
            "R:aa: requests-channel-refusal"
        );
    } else {
        completion.expect("matching helper publication");
        same_value("candidate -> reply", &candidate, &reply);
    }
}

/// ´test:unit:record-only-float-shift-commits-before-reply-refusal´
#[test]
fn record_only_float_shift_commits_before_reply_refusal() {
    if !publication_tests::in_namespace() {
        return;
    }
    measure_record_only_float_change(false);
    measure_record_only_float_change(true);
}

/// ´test:unit:compute-record-survives-owner-service-publication´
#[test]
fn compute_record_survives_owner_service_publication() {
    if !publication_tests::in_namespace() {
        return;
    }
    for case in [
        ComputeCase {
            wall_ns: 1,
            cpu_ns: 2,
            output_bytes: 0,
            queue_ns: None,
            reason: "learned: ./tools/check --root .",
            path: "/work/checkout",
        },
        ComputeCase {
            wall_ns: 123_456,
            cpu_ns: 789,
            output_bytes: 1,
            queue_ns: Some(0),
            reason: "agent: allowed ~ ^ @ % #",
            path: "/work/space #1",
        },
        ComputeCase {
            wall_ns: 1_234_567_890,
            cpu_ns: 987_654_321,
            output_bytes: 65_536,
            queue_ns: Some(12_345),
            reason: r#"agent: path with "quote" and backslash \"#,
            path: "/work/%23@^",
        },
        ComputeCase {
            wall_ns: 86_400_000_000_000,
            cpu_ns: 3_600_000_000_000,
            output_bytes: 16_777_216,
            queue_ns: None,
            reason: "agent: accented café",
            path: "/work/checkout with space",
        },
    ] {
        measure_compute_case(&case);
    }
}

/// ´test:unit:compute-record-measurements-survive-owner-service-sweep´
#[test]
fn compute_record_measurements_survive_owner_service_sweep() {
    if !publication_tests::in_namespace() {
        return;
    }
    let mut state = 0x243f_6a88_85a3_08d3_u64;
    for scale in [
        10,
        1_000,
        1_000_000,
        1_000_000_000,
        60_000_000_000,
        86_400_000_000_000,
    ] {
        for index in 0..16 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let case = ComputeCase {
                wall_ns: 1 + state % scale,
                cpu_ns: 1 + state.rotate_left(19) % scale,
                output_bytes: [0, 1, 65_536, 16_777_216][index % 4],
                queue_ns: (index % 2 == 0).then_some(state % 1_000_000),
                reason: "agent: command path ./tools/check @%#",
                path: "/work/checkout with space",
            };
            measure_compute_case(&case);
        }
    }
}

fn duration_measurements() -> Vec<f64> {
    let mut measurements = Vec::new();
    let mut state = 0x6a09_e667_f3bc_c909_u64;
    for scale in [
        1_u64,
        10,
        1_000,
        1_000_000,
        1_000_000_000,
        86_400_000_000_000,
    ] {
        for _ in 0..1_024 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let nanos = 1 + state % scale;
            measurements.push(std::time::Duration::from_nanos(nanos).as_secs_f64());
        }
    }
    measurements
}

fn differing_bits(before: &[u64], after: &[u64]) -> Vec<(usize, u64, u64)> {
    before
        .iter()
        .zip(after)
        .enumerate()
        .filter_map(|(index, (&old, &new))| (old != new).then_some((index, old, new)))
        .collect()
}

/// ´test:unit:owner-service-reply-preserves-duration-measurement-bits´
#[test]
fn owner_service_reply_preserves_duration_measurement_bits() {
    if !publication_tests::in_namespace() {
        return;
    }
    let (_fixture, store, client) = seed();
    let id = common_id("alpha", "R:aa");
    store
        .collection_command(
            "triage",
            Some(&json!({"schema":1,"items":[{"id":id,"decision":{
                "answer":{"outcome":"allow"},"reason":"fixture"}}]})),
            None,
            false,
        )
        .expect("triage through owner");
    store
        .channel_service_locked(
            &client,
            "claim",
            &json!({"schema":1,"id":id,"claim":"fixture-measurement"}),
            None,
            None,
        )
        .expect("claim through owner");
    let measurements = duration_measurements();
    let original_bits = measurements
        .iter()
        .map(|value| value.to_bits())
        .collect::<Vec<_>>();
    let document = json!({"schema":1,"id":id,"claim":"fixture-measurement",
        "result":{"effect":{"compute_wall_seconds":measurements}}});
    let mut input = json!({"schema":1,
        "scope":{"kinds":["door-before-effect"],"operations":["complete"]},
        "preimages":[{"id":id,"token":null}],"records":[],"document":document,
        "id":null,"pending":false,"now_ns":request_core::now_ns().expect("fixture clock"),
        "publication":null});
    let preview = client
        .call("--owner-scoped-preview", "complete", "alpha", Some(&input))
        .expect("preview through helper");
    let next = decode(json!({"schema":1,"revision":preview["revision"],
        "requests":[preview["rows"][0]["record"]]}))
    .expect("preview row");
    input["preimages"] = preview["before_tokens"].clone();
    let committed = client
        .call("--owner-scoped-commit", "complete", "alpha", Some(&input))
        .expect("commit through helper");
    let returned = decode(json!({"schema":1,"revision":committed["revision"],
        "requests":[committed["rows"][0]["record"]]}))
    .expect("returned row");
    let submitted = next
        .requests
        .iter()
        .find(|row| row.id == id)
        .and_then(|row| row.service_result.as_ref())
        .expect("submitted result");
    let received = returned
        .requests
        .iter()
        .find(|row| row.id == id)
        .and_then(|row| row.service_result.as_ref())
        .expect("returned result");
    let submitted = submitted["effect"]["compute_wall_seconds"]
        .as_array()
        .expect("submitted measurements");
    let received = received["effect"]["compute_wall_seconds"]
        .as_array()
        .expect("returned measurements");
    assert_eq!(submitted.len(), received.len());
    let submitted_bits = submitted
        .iter()
        .map(|value| value.as_f64().expect("submitted float").to_bits())
        .collect::<Vec<_>>();
    let received_bits = received
        .iter()
        .map(|value| value.as_f64().expect("returned float").to_bits())
        .collect::<Vec<_>>();
    let preview_differences = differing_bits(&original_bits, &submitted_bits);
    let differences = differing_bits(&submitted_bits, &received_bits);
    let preview_first = preview_differences.first().map(|(index, before, after)| {
        format!("effect.compute_wall_seconds[{index}]: {before:016x} -> {after:016x}")
    });
    let commit_first = differences.first().map(|(index, before, after)| {
        format!("effect.compute_wall_seconds[{index}]: {before:016x} -> {after:016x}")
    });
    assert_eq!(
        preview_differences.len() + differences.len(),
        0,
        "{} of {} values changed at preview, first {preview_first:?}; {} changed at commit, first {commit_first:?}",
        preview_differences.len(),
        submitted.len(),
        differences.len(),
    );
    assert_eq!(next, returned, "owner collection differs after commit");
}

/// ´test:unit:status-names-incomplete-attempt-after-successful-owner-commit´
#[test]
fn status_names_incomplete_attempt_after_successful_owner_commit() {
    if !publication_tests::in_namespace() {
        return;
    }
    let (fixture, store, client) = seed();
    let id = common_id("alpha", "R:aa");
    store
        .collection_command(
            "triage",
            Some(&json!({"schema":1,"items":[{"id":id,"decision":{
                "answer":{"outcome":"allow"},"reason":"fixture"}}]})),
            None,
            false,
        )
        .expect("triage through owner");
    store
        .channel_service_locked(
            &client,
            "claim",
            &json!({"schema":1,"id":id,"claim":"fixture-status"}),
            None,
            None,
        )
        .expect("claim through owner");
    let document = json!({"schema":1,"id":id,"claim":"fixture-status",
        "result":{"reason":"door-complete","compute_exit_status":0}});
    let wanted = id.clone();
    let _reset = Reset;
    REPLY.with(|slot| {
        slot.replace(Some(Box::new(move |reply| {
            let rows = reply["rows"].as_array_mut().expect("owner rows");
            let row = rows
                .iter_mut()
                .find(|row| row["id"] == wanted)
                .expect("request");
            row["record"]["service_result"] = json!({"reason":"changed"});
        })));
    });
    let error = store
        .channel_service_locked(&client, "complete", &document, None, None)
        .expect_err("changed publication reply");
    assert_eq!(error.kind, "requests-channel-refusal");
    assert_eq!(error.detail, "service publication reply differs");
    let saved = store
        .channel_owner_read(&client)
        .expect("owner committed despite reply mismatch");
    assert_eq!(
        saved
            .requests
            .iter()
            .find(|row| row.id == id)
            .expect("request")
            .state,
        State::Completed
    );
    store
        .record_incomplete("R", "R:aa", "requests-channel-refusal")
        .expect("door's incomplete marker");
    let status = fixture
        .command(&["status", "alpha"], b"")
        .expect("production status");
    assert_eq!(status["incomplete_attempt"]["phase"], "incomplete");
    assert_eq!(status["incomplete_attempt"]["run"], "R");
    assert_eq!(
        status["incomplete_attempt"]["reason"],
        "R:aa: requests-channel-refusal"
    );
    assert!(
        status["counts"]
            .as_array()
            .expect("status counts")
            .iter()
            .any(|row| {
                row["kind"] == "door-before-effect"
                    && row["state"] == "completed"
                    && row["count"] == 1
            })
    );
    let listed = fixture
        .command(&["list", "alpha"], b"")
        .expect("production list");
    assert_eq!(
        listed["requests"]
            .as_array()
            .expect("owner rows")
            .iter()
            .find(|row| row["id"] == id)
            .expect("completed row")["state"],
        "completed"
    );
}

/// ´test:unit:collection-view-triage-refreshes-before-claim´
#[test]
fn collection_view_triage_refreshes_before_claim() {
    if !publication_tests::in_namespace() {
        return;
    }
    let (_fixture, store, client) = seed();
    let id = common_id("alpha", "R:aa");
    let wanted = id.clone();
    let _reset = Reset;
    COMMITTED.with(|slot| {
        slot.replace(Some(Box::new(move |store| {
            let key = store.channel_view_key().unwrap();
            assert!(
                super::super::view::get(key).is_none(),
                "a scoped commit clears its partial held view"
            );
            let committed = store.channel_owner_read(&client).expect("fresh door rows");
            let row = committed
                .requests
                .iter()
                .find(|row| row.id == wanted)
                .unwrap();
            assert_eq!(
                row.state,
                State::ServicePending,
                "triage must precede the claim"
            );
            assert!(row.service_claim.is_none());
            let result = store
                .channel_service_locked(
                    &client,
                    "claim",
                    &json!({"schema":1,"id":wanted,"claim":"fixture-held-claim"}),
                    None,
                    None,
                )
                .unwrap();
            assert_eq!(result["claimed"], true);
            let claimed = store.channel_owner_read(&client).unwrap();
            assert_eq!(
                claimed
                    .requests
                    .iter()
                    .find(|row| row.id == wanted)
                    .unwrap()
                    .service_claim
                    .as_deref(),
                Some("fixture-held-claim")
            );
            assert!(Arc::ptr_eq(
                &claimed,
                &super::super::view::get(key).unwrap()
            ));
        })))
    });
    let decision = json!({"schema":1,"items":[{"id":id,"decision":{
        "answer":{"outcome":"allow"},"reason":"fixture"}}]});
    store
        .collection_command("triage", Some(&decision), None, false)
        .unwrap();
    assert!(
        COMMITTED.with(|slot| slot.borrow().is_none()),
        "commit hook ran"
    );
    assert!(
        store
            .channel_read()
            .unwrap()
            .unwrap()
            .requests
            .iter()
            .any(|row| row.id == id && row.service_claim.as_deref() == Some("fixture-held-claim"))
    );
}

fn append_permission(client: &Client, name: &str) -> Vec<u8> {
    let value = json!({"classification":"suspicious","command":"printf fixture",
        "cwd":"/workspace/project","domain_rubric_digest":null,"emitted_decision":"deny",
        "event":"escalated","event_id":name,"general_rubric_digest":"general-fixed",
        "loop_name":null,"mode":"enforce","model_status":"success","model_wall_ms":0,
        "owner_rubric_digest":null,"reason":"fixture reason",
        "recorded_at":"2026-09-03T00:00:00.000000000Z","request_digest":"request-fixed",
        "role":"unknown","schema":2,"scope":"estate","stale_session":false,
        "tool":"Bash","tool_use_id":"use-fixed","wall_ms":0,"would_be_decision":"deny"});
    let mut bytes = serde_json::to_vec(&value).unwrap();
    bytes.push(b'\n');
    let path = client
        .registry
        .parent()
        .unwrap()
        .join("permission-state/escalations.jsonl");
    let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    file.write_all(&bytes).unwrap();
    file.sync_all().unwrap();
    bytes
}

/// ´test:unit:collection-view-permission-append-stays-live-at-commit´
#[test]
fn collection_view_permission_append_stays_live_at_commit() {
    if !publication_tests::in_namespace() {
        return;
    }
    let (_fixture, store, client) = seed();
    append_permission(&client, "permission-before-hold");
    let guard = store.write_lock("view_permission_append").unwrap();
    let first = store.channel_owner_read(&client).unwrap();
    assert_eq!(
        first
            .requests
            .iter()
            .filter(|row| row.kind == "permission-case")
            .count(),
        0
    );
    let before = projection(&store);
    let id = common_id("alpha", "R:bb");
    let mut input = json!({"schema":1,
        "scope":{"kinds":["door-before-effect"],"operations":["review"]},
        "preimages":[{"id":id,"token":null}],"records":[],"document":null,
        "id":id,"pending":false,"now_ns":request_core::now_ns().unwrap(),
        "publication":null});
    let preview = client
        .call("--owner-scoped-preview", "review", "alpha", Some(&input))
        .unwrap();
    input["preimages"] = preview["before_tokens"].clone();
    // The helper evaluates the named transition and retains concurrent permission lines.
    let legacy = append_permission(&client, "permission-during-hold");
    assert!(Arc::ptr_eq(
        &first,
        &store.channel_owner_read(&client).unwrap()
    ));
    assert_eq!(
        before,
        projection(&store),
        "permission append leaves door projection identical"
    );
    assert_fresh_projection(&store, &client, &before);
    let committed = client
        .call("--owner-scoped-commit", "review", "alpha", Some(&input))
        .unwrap();
    assert_eq!(committed["rows"][0]["record"]["state"], "marked");
    let permission_id = request_core::request_id(b"permission-during-hold");
    let retained = client
        .call(
            "--owner-rows",
            "",
            "alpha",
            Some(&json!({"schema":1,"ids":[permission_id]})),
        )
        .expect("production reader keeps appended permission");
    assert_eq!(retained["rows"][0]["record"]["kind"], "permission-case");
    assert_eq!(retained["rows"][0]["record"]["state"], "filed");
    assert_eq!(
        retained["rows"][0]["record"]["body"]["event_id"],
        "permission-during-hold"
    );
    let path = client
        .registry
        .parent()
        .unwrap()
        .join("permission-state/escalations.jsonl");
    assert_eq!(
        std::fs::read(&path)
            .unwrap()
            .windows(legacy.len())
            .filter(|part| *part == legacy)
            .count(),
        1,
        "named commit preserves the appended permission exactly once"
    );
    drop(guard);
    let latest = store.channel_owner_read(&client).unwrap();
    assert!(
        latest
            .requests
            .iter()
            .any(|row| row.id == id && row.state == State::Marked)
    );
    publish_with_permission_append(&store, &client, &id);
}

/// ´test:unit:collection-view-provisioned-paths-read-once´
#[test]
fn collection_view_provisioned_paths_read_once() {
    if !publication_tests::in_namespace() {
        return;
    }
    let (fixture, _store, _) = seed();
    fixture.set_floor("allow");
    let store = fixture.store();
    store
        .set_mode(
            &super::super::ModeTarget::Loop,
            crate::requests::Mode::Allow,
            "owner",
            "fixture",
            "1",
            &[],
        )
        .unwrap();
    for class in ["git", "build", "lint"] {
        store
            .set_mode(
                &super::super::ModeTarget::class(class).unwrap(),
                crate::requests::Mode::Allow,
                "owner",
                "fixture",
                "2",
                &[],
            )
            .unwrap();
    }
    let id = common_id("alpha", "R:aa");
    store
        .collection_command(
            "triage",
            Some(&json!({"schema":1,"items":[{
        "id":id,"decision":{"answer":{"outcome":"allow"},"reason":"fixture"}}]})),
            None,
            false,
        )
        .unwrap();
    assert!(store.claim_request("R:aa").unwrap());
    let request = crate::requests::tests::waiting("R", "cc", 3000, crate::requests::Mode::Allow);
    let mut value = request.into_value();
    let setting = store.effective_mode("git").unwrap();
    value["class_setting"] = setting["class"].clone();
    value["loop_setting"] = setting["loop"].clone();
    value["mode"] = setting["mode"].clone();
    value["state"] = Value::Null;
    let request = RequestRecord::decode(value).unwrap();
    store.file(request.clone()).unwrap();
    let outcome = crate::door::agent::RunnerOutcome::referral(
        "failure",
        "fixture",
        std::time::Instant::now(),
    );
    store
        .record_agent("R:cc", &outcome, None, None, None)
        .unwrap();
    let mut effect = request.value()["effect"].clone();
    effect["state"] = json!("completed");
    effect["reason"] = json!("door-complete");
    effect["exit_status"] = json!(0);
    effect["ref_check"] = json!("not-applicable");
    store.record_effect("R:cc", effect.clone()).unwrap();
    // Keep the channel-backed completion last: the parent pins its release line.
    store.record_effect("R:aa", effect).unwrap();
    store.publish_waiting("R:cc").unwrap();
    assert_eq!(store.publish_snapshot().unwrap()["published"], true);
    let rows = store.channel_read().unwrap().unwrap();
    assert_eq!(
        rows.requests.iter().find(|row| row.id == id).unwrap().state,
        State::Completed
    );
}

/// ´test:unit:collection-view-next-hold-sees-owner-change´
#[test]
fn collection_view_next_hold_sees_owner_change() {
    if !publication_tests::in_namespace() {
        return;
    }
    let (_fixture, store, client) = seed();
    shared_views(&store, &client);
    // The scoped triage in seed publishes R:bb, not the untouched local R:aa.
    let id = common_id("alpha", "R:bb");
    let first_review = {
        let _guard = store.write_lock("view_before_owner").unwrap();
        let first = store.channel_owner_read(&client).unwrap();
        let row = first.requests.iter().find(|row| row.id == id).unwrap();
        assert_eq!(row.state, State::Marked);
        row.review.as_ref().map(|review| review.review_id.clone())
    };
    // The helper is another process; do not call the lane's view-refresh path.
    let mut input = json!({"schema":1,
        "scope":{"kinds":["door-before-effect"],"operations":["review"]},
        "preimages":[{"id":id,"token":null}],"records":[],"document":null,
        "id":id,"pending":false,"now_ns":request_core::now_ns().unwrap(),
        "publication":null});
    let preview = client
        .call("--owner-scoped-preview", "review", "alpha", Some(&input))
        .unwrap();
    input["preimages"] = preview["before_tokens"].clone();
    client
        .call("--owner-scoped-commit", "review", "alpha", Some(&input))
        .unwrap();
    let _guard = store.write_lock("view_after_owner").unwrap();
    let next = store.channel_owner_read(&client).unwrap();
    let row = next.requests.iter().find(|row| row.id == id).unwrap();
    assert_eq!(row.state, State::Marked);
    assert_ne!(
        row.review.as_ref().map(|review| &review.review_id),
        first_review.as_ref()
    );
}

fn projection(store: &Store) -> Vec<u8> {
    serde_json::to_vec(
        &store
            .read_run("R")
            .unwrap()
            .2
            .iter()
            .map(RequestRecord::value)
            .collect::<Vec<_>>(),
    )
    .unwrap()
}

fn assert_fresh_projection(store: &Store, client: &Client, expected: &[u8]) {
    let selected = client
        .call(
            "--owner-door-rows",
            "",
            "alpha",
            Some(&json!({"schema":1,"runs":["R"]})),
        )
        .unwrap();
    let fresh = decode(json!({"schema":1,"revision":selected["revision"],
        "requests":selected["rows"]}))
    .unwrap();
    let mut records = store.read_run("R").unwrap().2;
    store.channel_project(&mut records, Some(&fresh)).unwrap();
    let values = records.iter().map(RequestRecord::value).collect::<Vec<_>>();
    assert_eq!(serde_json::to_vec(&values).unwrap(), expected);
}

fn publish_with_permission_append(store: &Store, client: &Client, id: &str) {
    let _reset = Reset;
    READ.with(|slot| {
        slot.replace(Some(Box::new(|client| {
            append_permission(client, "permission-before-live-preview");
        })))
    });
    let reviewed = store
        .collection_command("review", None, Some(id), false)
        .unwrap();
    assert!(
        reviewed["review"].is_object(),
        "real production command published the review"
    );
    assert!(READ.with(|slot| slot.borrow().is_none()), "read hook ran");
    let current = client.call("--owner-pending", "", "alpha", None).unwrap();
    assert_eq!(
        current["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["record"]["kind"] == "permission-case")
            .count(),
        3,
        "publication must use the helper's live collection, never the held copy"
    );
}

fn shared_views(store: &Store, client: &Client) {
    let first_guard = store.lock(false).unwrap();
    let first = store.channel_owner_read(client).unwrap();
    assert!(
        !first
            .requests
            .iter()
            .any(|row| row.kind == "permission-case")
    );
    append_permission(client, "permission-between-shared-holds");
    let second_guard = store.lock(false).unwrap();
    let second = store.channel_owner_read(client).unwrap();
    assert!(
        !Arc::ptr_eq(&first, &second),
        "real shared holds own separate views"
    );
    assert_eq!(
        second
            .requests
            .iter()
            .filter(|row| row.kind == "permission-case")
            .count(),
        0
    );
    drop(second_guard);
    assert!(Arc::ptr_eq(
        &first,
        &store.channel_owner_read(client).unwrap()
    ));
    drop(first_guard);
}
