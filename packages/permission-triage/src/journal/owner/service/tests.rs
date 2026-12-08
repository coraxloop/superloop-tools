use super::*;
use request_core::State;
use request_core::serial::{DomainValue, KindSchemas, NestedSchemas};
use std::fs::File;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);

struct FixtureRoot(PathBuf);

impl FixtureRoot {
    fn new() -> Self {
        let sequence = NEXT_ROOT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "permission-gateway-stage-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir(&path).expect("unique fixture root");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
            .expect("private fixture root");
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for FixtureRoot {
    fn drop(&mut self) {
        let _cleanup = std::fs::remove_dir_all(&self.0);
    }
}

struct FixtureDomains;

impl NestedSchemas for FixtureDomains {
    fn kind(&self, name: &str) -> Option<bool> {
        kinds()
            .iter()
            .find(|kind| kind.name == name)
            .map(|kind| kind.service)
    }

    fn valid(&self, domain: DomainValue<'_>, value: &Value) -> bool {
        match domain {
            DomainValue::ModeSettings => value.as_array().is_some_and(Vec::is_empty),
            DomainValue::Payload { .. } | DomainValue::DecisionAnswer { .. } => value.is_object(),
            _ => false,
        }
    }

    fn body(&self, kind: &str, body: &Value) -> bool {
        kinds()
            .iter()
            .find(|registered| registered.name == kind)
            .is_some_and(|registered| (registered.body)(body))
    }

    fn answer(&self, kind: &str, body: &Value, answer: &Value) -> bool {
        kinds()
            .iter()
            .find(|registered| registered.name == kind)
            .is_some_and(|registered| (registered.answer)(body, answer))
    }

    fn door_class(&self, _: &str, _: &Value) -> Option<String> {
        None
    }
}

fn staged_fixture() -> (FixtureRoot, File, String) {
    let directory = FixtureRoot::new();
    let root = File::open(directory.path()).expect("registered fixture descriptor");
    let registry = kinds();
    let names: Vec<_> = registry.iter().map(|kind| kind.name).collect();
    request_core::serial::initialize_empty(&root, &names, &FixtureDomains)
        .expect("checked empty store");
    let store = request_core::serial::open(&root).expect("checked store");
    let domains = KindSchemas::new(&registry, &FixtureDomains);
    let mut write = store
        .begin_mutation_until(
            &domains,
            Instant::now() + Duration::from_secs(30),
            Duration::from_millis(10),
        )
        .expect("fixture mutation");
    let id = "a".repeat(64);
    let body = json!({"schema":1,"loop_name":"alpha","gateway_id":"b".repeat(64),
        "registration_digest":"c".repeat(64),"proposal":{
            "schema":1,"lane":"worker","seq":1,"argv":["true"],
            "reason":"fixture","queued_unix_ms":1,"timeout_seconds":1}});
    let current = json!({"id":id,"kind":"gateway-proposal","worker":"actor","run":"run",
        "filed_ns":1,"state":"service-pending","waiter_gone":false,"body":"body/0",
        "decision":{"answer":{"outcome":"approve"},"reason":"fixture"},
        "decision_state":"triage-decided","review":null,"service_claim":null,
        "service_result":null,"history_tip":0,"logical_bytes":0});
    let event = json!({"operation_id":"1".repeat(32),"previous":null,
        "current":current,"journal":null});
    write.add_payload(&id, "body/0", &body).expect("body");
    write.set_current(&id, None, &current).expect("current");
    write.append_history(&id, 0, &event).expect("initial event");
    write
        .set_gateway_member("alpha", &"b".repeat(64), "service-pending", 1, &id, true)
        .expect("gateway membership");
    write
        .set_pending("gateway-proposal", "service-pending", 1, &id, true)
        .expect("pending membership");
    write.add_run_member("run", &id).expect("run membership");
    write
        .adjust_kind_count("gateway-proposal", "service-pending", 1)
        .expect("kind count");
    write
        .set_run(
            "run",
            None,
            &json!({"state":"live","custody":".launch-run",
            "live":1,"pending":1,"corrections":0,"unpublished":0,"logical_bytes":0}),
        )
        .expect("run summary");
    write.adjust_live_count(1).expect("live count");
    write.commit().expect("fixture commit");
    drop(store);
    (directory, root, id)
}

fn pending() -> Request {
    let mut record = Request::filed(
        "a".repeat(64),
        "gateway-proposal".to_owned(),
        json!({"schema":1}),
        "worker".to_owned(),
        "run".to_owned(),
        1,
    );
    record.state = State::ServicePending;
    record
}

fn claim(id: &str, token: &str) -> ValidatedServiceCommand {
    ValidatedServiceCommand::parse(
        ServiceAction::GatewayClaim,
        &json!({"schema":1,"id":id,"claim":token}),
    )
    .expect("closed gateway claim")
}

fn completion(id: &str, token: &str, result: &Value) -> ValidatedServiceCommand {
    ValidatedServiceCommand::parse(
        ServiceAction::GatewayComplete,
        &json!({"schema":1,"id":id,"claim":token,"result":result}),
    )
    .expect("closed gateway completion")
}

fn withdrawal(id: &str) -> ValidatedServiceCommand {
    ValidatedServiceCommand::parse(ServiceAction::GatewayWithdraw, &json!({"schema":1,"id":id}))
        .expect("closed gateway withdrawal")
}

/// ´test:unit:gateway-claim-is-fresh-only-for-the-first-transition´
#[test]
fn gateway_claim_is_fresh_only_for_the_first_transition() {
    let before = pending();
    let command = claim(&before.id, "claim-one");
    let (claimed, first) = gateway::propose(&before, &command).expect("first claim");
    assert_eq!(claimed.service_claim.as_deref(), Some("claim-one"));
    assert!(first.newly_acquired);
    let (unchanged, again) = gateway::propose(&claimed, &command).expect("same claim");
    assert_eq!(unchanged, claimed);
    assert!(!again.newly_acquired);
}

/// ´test:unit:gateway-claim-refuses-another-identity´
#[test]
fn gateway_claim_refuses_another_identity() {
    let before = pending();
    let (claimed, _) =
        gateway::propose(&before, &claim(&before.id, "claim-one")).expect("first claim");
    let error = gateway::propose(&claimed, &claim(&before.id, "claim-two"))
        .expect_err("another claim must refuse");
    assert_eq!(error.class, "requests-service-claim");
}

/// ´test:unit:gateway-completion-requires-the-claimed-result´
#[test]
fn gateway_completion_requires_the_claimed_result() {
    let before = pending();
    let result = json!({"outcome":"complete","performed":true});
    let (claimed, _) =
        gateway::propose(&before, &claim(&before.id, "claim-one")).expect("first claim");
    let wrong = completion(&before.id, "claim-two", &result);
    assert_eq!(
        gateway::propose(&claimed, &wrong)
            .expect_err("another claim must refuse")
            .class,
        "requests-service-claim"
    );
    let right = completion(&before.id, "claim-one", &result);
    let (completed, _) = gateway::propose(&claimed, &right).expect("matching completion");
    assert_eq!(completed.state, State::Completed);
    assert_eq!(completed.service_result, Some(result));
    let (unchanged, _) = gateway::propose(&completed, &right).expect("matching retry");
    assert_eq!(unchanged, completed);
    let different = completion(&before.id, "claim-one", &json!({"outcome":"refused"}));
    assert_eq!(
        gateway::propose(&completed, &different)
            .expect_err("different result must refuse")
            .class,
        "requests-service-result"
    );
}

/// ´test:unit:gateway-waiter-departure-is-once-only´
#[test]
fn gateway_waiter_departure_is_once_only() {
    let before = pending();
    let command = withdrawal(&before.id);
    let (departed, _) = gateway::propose(&before, &command).expect("departure");
    assert!(departed.waiter_gone);
    let (unchanged, _) = gateway::propose(&departed, &command).expect("repeat departure");
    assert_eq!(unchanged, departed);
    let (claimed, answer) = gateway::propose(&departed, &claim(&before.id, "claim-one"))
        .expect("departed claim has a recorded refusal");
    assert!(!answer.newly_acquired);
    assert_eq!(claimed.state, State::Completed);
    assert_eq!(
        claimed
            .service_result
            .as_ref()
            .map(|value| &value["reason"]),
        Some(&json!("waiter-gone"))
    );
}

/// ´test:unit:gateway-stager-records-only-a-new-named-claim´
#[test]
fn gateway_stager_records_only_a_new_named_claim() {
    let (_directory, root, id) = staged_fixture();
    let store = request_core::serial::open(&root).expect("checked store");
    let registry = kinds();
    let domains = KindSchemas::new(&registry, &FixtureDomains);
    let command = claim(&id, "claim-one");
    let mut write = store
        .begin_mutation_until(
            &domains,
            Instant::now() + Duration::from_secs(30),
            Duration::from_millis(10),
        )
        .expect("claim mutation");
    let before = write.request(&id).expect("checked row").expect("named row");
    let operation = "2".repeat(32);
    let mut stage = OwnerStage::new(&mut write, &operation);
    let first = stage
        .stage_service(&GatewayService, &command, Some(&before))
        .expect("first claim staged");
    assert!(first.newly_acquired);
    assert!(stage.has_staged(&id));
    drop(stage);
    write.commit().expect("claim commit");

    let mut write = store
        .begin_mutation_until(
            &domains,
            Instant::now() + Duration::from_secs(30),
            Duration::from_millis(10),
        )
        .expect("replay mutation");
    let before = write.request(&id).expect("checked row").expect("named row");
    let operation = "3".repeat(32);
    let mut stage = OwnerStage::new(&mut write, &operation);
    let repeated = stage
        .stage_service(&GatewayService, &command, Some(&before))
        .expect("matching claim admitted without a new row");
    assert!(!repeated.newly_acquired);
    assert!(!stage.has_staged(&id));
}

/// ´test:unit:gateway-stager-commits-matching-completion´
#[test]
fn gateway_stager_commits_matching_completion() {
    let (_directory, root, id) = staged_fixture();
    let store = request_core::serial::open(&root).expect("checked store");
    let registry = kinds();
    let domains = KindSchemas::new(&registry, &FixtureDomains);
    let mut write = store
        .begin_mutation_until(
            &domains,
            Instant::now() + Duration::from_secs(30),
            Duration::from_millis(10),
        )
        .expect("claim mutation");
    let before = write.request(&id).expect("checked row").expect("named row");
    let operation = "4".repeat(32);
    let mut stage = OwnerStage::new(&mut write, &operation);
    assert!(
        stage
            .stage_service(&GatewayService, &claim(&id, "claim-one"), Some(&before))
            .expect("claim staged")
            .newly_acquired
    );
    assert!(stage.has_staged(&id));
    drop(stage);
    write.commit().expect("claim commit");

    let result = json!({"outcome":"complete","performed":true});
    let mut write = store
        .begin_mutation_until(
            &domains,
            Instant::now() + Duration::from_secs(30),
            Duration::from_millis(10),
        )
        .expect("completion mutation");
    let before = write.request(&id).expect("checked row").expect("named row");
    let operation = "5".repeat(32);
    let mut stage = OwnerStage::new(&mut write, &operation);
    stage
        .stage_service(
            &GatewayService,
            &completion(&id, "claim-one", &result),
            Some(&before),
        )
        .expect("matching completion staged");
    assert!(stage.has_staged(&id));
    drop(stage);
    write.commit().expect("completion commit");

    let read = store
        .begin_mutation_until(
            &domains,
            Instant::now() + Duration::from_secs(30),
            Duration::from_millis(10),
        )
        .expect("result read");
    let checked = read.request(&id).expect("checked row").expect("named row");
    let completed = checked_request(&checked).expect("validated completed request");
    assert_eq!(completed.state, State::Completed);
    assert_eq!(completed.service_claim.as_deref(), Some("claim-one"));
    assert_eq!(completed.service_result, Some(result));
}

/// ´test:unit:gateway-stager-commits-waiter-departure-once´
#[test]
fn gateway_stager_commits_waiter_departure_once() {
    let (_directory, root, id) = staged_fixture();
    let store = request_core::serial::open(&root).expect("checked store");
    let registry = kinds();
    let domains = KindSchemas::new(&registry, &FixtureDomains);
    let command = withdrawal(&id);
    let mut write = store
        .begin_mutation_until(
            &domains,
            Instant::now() + Duration::from_secs(30),
            Duration::from_millis(10),
        )
        .expect("withdrawal mutation");
    let before = write.request(&id).expect("checked row").expect("named row");
    let operation = "6".repeat(32);
    let mut stage = OwnerStage::new(&mut write, &operation);
    stage
        .stage_service(&GatewayService, &command, Some(&before))
        .expect("departure staged");
    assert!(stage.has_staged(&id));
    drop(stage);
    write.commit().expect("departure commit");

    let mut write = store
        .begin_mutation_until(
            &domains,
            Instant::now() + Duration::from_secs(30),
            Duration::from_millis(10),
        )
        .expect("repeated withdrawal mutation");
    let before = write.request(&id).expect("checked row").expect("named row");
    assert!(
        checked_request(&before)
            .expect("validated request")
            .waiter_gone
    );
    let operation = "7".repeat(32);
    let mut stage = OwnerStage::new(&mut write, &operation);
    stage
        .stage_service(&GatewayService, &command, Some(&before))
        .expect("repeated departure admitted");
    assert!(!stage.has_staged(&id));
    drop(stage);
    write.commit().expect("unchanged retry commit");
}
