use super::*;
use crate::command::judgement::{self, HandoffError};
use execute_command::request::{Judgement, Request, Text, VerdictStatus};
use execute_command::snapshot::{
    BindingMember, LearnedManifestBinding, LearnedUnavailable, ObjectFault, SelectedLearned,
    SmallPolicySnapshot, Source,
};
use std::fs;
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::fs::PermissionsExt;

const ROOT: &str = "/fixture/root";

fn key() -> MatchKey {
    MatchKey {
        class: Text::try_from("compute".to_owned()).expect("class"),
        operation: Text::try_from("run".to_owned()).expect("operation"),
        shape_key: Text::try_from("shape".to_owned()).expect("shape"),
    }
}

fn snapshot(manifest: Option<String>) -> Vec<u8> {
    let registry = Source::new("one".to_owned(), json!({"root":ROOT})).expect("registry");
    let modes = Source::new("one".to_owned(), json!({})).expect("modes");
    let rubric = Source::new("one".to_owned(), json!({})).expect("rubric");
    let value = SmallPolicySnapshot {
        schema: 2,
        loop_name: "fixture".to_owned(),
        loop_uid: nix::unistd::geteuid().as_raw(),
        written_at: "2026-12-04T00:00:00Z".to_owned(),
        door: true,
        registry,
        modes,
        learned: LearnedManifestBinding {
            available: manifest.is_some(),
            manifest,
        },
        rubric,
    };
    serde_json::to_vec(&serde_json::to_value(value).expect("value")).expect("canonical snapshot")
}

struct Fixture {
    temp: tempfile::TempDir,
    reader: PolicyObjects,
    objects: PathBuf,
    manifest_path: PathBuf,
    group_path: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("fixture root");
        let policy_path = temp.path().join("policy");
        let objects = policy_path.join("objects");
        fs::create_dir(&policy_path).expect("policy");
        fs::create_dir(&objects).expect("objects");
        fs::set_permissions(&objects, fs::Permissions::from_mode(0o2750)).expect("objects mode");
        let group = serde_json::to_vec(&json!({"allow":1,"citations":["label"],"refuse":0}))
            .expect("group");
        let group_digest = execute_command::rubric::sha256_digest(&group);
        let group_path = objects.join(format!("{group_digest}.group"));
        fs::write(&group_path, group).expect("group file");
        fs::set_permissions(&group_path, fs::Permissions::from_mode(0o640)).expect("group mode");
        let manifest = serde_json::to_vec(&json!({
            "groups":[[["compute","run","shape"],group_digest]],"schema":1
        }))
        .expect("manifest");
        let manifest_digest = execute_command::rubric::sha256_digest(&manifest);
        let manifest_path = objects.join(format!("{manifest_digest}.manifest"));
        fs::write(&manifest_path, manifest).expect("manifest file");
        fs::set_permissions(&manifest_path, fs::Permissions::from_mode(0o640))
            .expect("manifest mode");
        let snapshot_bytes = snapshot(Some(manifest_digest));
        fs::write(policy_path.join("snapshot.json"), &snapshot_bytes).expect("snapshot file");
        let policy: OwnedFd = File::open(policy_path).expect("held policy").into();
        let reader = PolicyObjects {
            policy,
            snapshot_bytes,
            loop_name: "fixture".to_owned(),
            uid: nix::unistd::geteuid().as_raw(),
            root: ROOT.to_owned(),
            owner: nix::unistd::geteuid().as_raw(),
            gid: nix::unistd::getegid().as_raw(),
            inspect_first: None,
        };
        Self {
            temp,
            reader,
            objects,
            manifest_path,
            group_path,
        }
    }

    fn for_direct_request(request: &Request, floor: &str, include_group: bool) -> Self {
        let mut fixture = Self::new();
        let key = crate::command::judgement::key(request).expect("command key");
        let group = fs::read(&fixture.group_path).expect("group bytes");
        let group_digest = execute_command::rubric::sha256_digest(&group);
        let groups = if include_group {
            vec![json!([
                [
                    key.class.as_str(),
                    key.operation.as_str(),
                    key.shape_key.as_str()
                ],
                group_digest
            ])]
        } else {
            Vec::new()
        };
        let manifest =
            serde_json::to_vec(&json!({"groups":groups,"schema":1})).expect("command manifest");
        let manifest_digest = execute_command::rubric::sha256_digest(&manifest);
        fixture.manifest_path = fixture.objects.join(format!("{manifest_digest}.manifest"));
        fs::write(&fixture.manifest_path, manifest).expect("command manifest file");
        fs::set_permissions(&fixture.manifest_path, fs::Permissions::from_mode(0o640))
            .expect("command manifest mode");
        let mut snapshot: SmallPolicySnapshot =
            serde_json::from_slice(&fixture.reader.snapshot_bytes).expect("snapshot value");
        snapshot.registry =
            Source::new("one".into(), json!({"floor":floor,"root":ROOT})).expect("registry");
        snapshot.modes = Source::new(
            "one".into(),
            json!({"ledger":{"loop_settings":[],"classes":[]},"effective":{}}),
        )
        .expect("modes");
        snapshot.rubric = Source::new("one".into(), json!({"agent":null})).expect("rubric");
        snapshot.learned = LearnedManifestBinding {
            available: true,
            manifest: Some(manifest_digest),
        };
        fixture.reader.snapshot_bytes =
            serde_json::to_vec(&serde_json::to_value(snapshot).expect("snapshot JSON"))
                .expect("snapshot bytes");
        fs::write(
            fixture
                .objects
                .parent()
                .expect("policy directory")
                .join("snapshot.json"),
            &fixture.reader.snapshot_bytes,
        )
        .expect("published fixture snapshot");
        fixture
    }
}

fn direct_request(command: &str) -> Request {
    Request::from_json(
        &serde_json::to_vec(&json!({
            "schema":1,
            "binding":{"request_id":"fixture-request","context_digest":"fixture-context"},
            "command":{"representation":"bytes","bytes":command.as_bytes()},
            "context":{"cwd":"/fixture","requester":"fixture","loop_id":"fixture","lane":null,"run":null,"purpose":"policy fixture","deadline_unix_ms":4_102_444_800_000_u64,"snapshot":"fixture","registration":"fixture","resources":[],"authority":"caller-loop","checks":[],"rubric":"caller cannot select this","mode":"allow","floor":"allow","policy":"caller cannot select this"},
            "implications":{"effects":[],"resources":[],"principals":[],"reversibility":"unknown","scope_uncertainty":"unresolved","evidence":[]}
        }))
        .expect("request JSON"),
    )
    .expect("request shape")
}

fn read_fault(result: &SelectedPolicy<ObjectReadFault>) -> Option<ObjectReadFault> {
    match &result.learned {
        SelectedLearned::Unavailable(LearnedUnavailable::Read { cause, .. }) => Some(*cause),
        _ => None,
    }
}

/// ´claim:command:policy-objects-refuse-non-utf8-registered-root´
/// ´test:unit:policy-objects-refuse-non-utf8-registered-root´
#[test]
fn policy_objects_refuse_non_utf8_registered_root() {
    let fixture = Fixture::new();
    let policy_path = fixture.objects.parent().expect("policy directory");
    fs::set_permissions(
        policy_path.join("snapshot.json"),
        fs::Permissions::from_mode(0o640),
    )
    .expect("snapshot mode");
    let admission = PolicyAdmission {
        root: fixture
            .temp
            .path()
            .join(std::ffi::OsString::from_vec(b"non-utf8-\xff".to_vec())),
        root_fd: File::open(fixture.temp.path()).expect("held root").into(),
        policy: File::open(policy_path).expect("held policy").into(),
        owner: nix::unistd::geteuid().as_raw(),
        uid: nix::unistd::geteuid().as_raw(),
        gid: nix::unistd::getegid().as_raw(),
    };
    let refusal = PolicyObjects::capture_registered_with("fixture", |_| Ok(admission))
        .err()
        .expect("non-UTF-8 registered root must refuse");
    assert_eq!(refusal.rule, "execute-command-snapshot-custody");
    assert_eq!(refusal.detail, "registered root is not UTF-8");
}

/// ´claim:command:policy-objects-retain-admitted-snapshot-across-replacement´
/// ´test:unit:policy-objects-retain-admitted-snapshot-across-replacement´
#[test]
fn policy_objects_retain_admitted_snapshot_across_replacement() {
    let fixture = Fixture::new();
    let replacement = fixture
        .objects
        .parent()
        .expect("policy")
        .join("next-snapshot");
    fs::write(&replacement, b"different snapshot").expect("replacement");
    let selected = fixture
        .reader
        .select_observed(&key(), |kind| {
            if kind == PolicyObjectKind::Manifest {
                fs::rename(
                    &replacement,
                    fixture
                        .objects
                        .parent()
                        .expect("policy")
                        .join("snapshot.json"),
                )
                .expect("replace between object reads");
            }
        })
        .expect("retained admission");
    assert!(matches!(selected.learned, SelectedLearned::Checked(_)));
    assert!(fixture.manifest_path.exists());
}

/// ´claim:command:policy-objects-separate-missing-read-and-unsafe-custody´
/// ´test:unit:policy-objects-separate-missing-read-and-unsafe-custody´
#[test]
fn policy_objects_separate_missing_read_and_unsafe_custody() {
    let mut fixture = Fixture::new();
    fs::remove_dir_all(&fixture.objects).expect("remove objects");
    let selected = fixture.reader.select(&key()).expect("snapshot admitted");
    assert_eq!(
        read_fault(&selected),
        Some(ObjectReadFault::MissingObjectsDirectory)
    );
    assert!(matches!(
        fixture
            .reader
            .select_public(&key())
            .expect("typed unavailable")
            .learned,
        SelectedLearned::Unavailable(LearnedUnavailable::Read {
            cause: ObjectReadFault::MissingObjectsDirectory,
            ..
        })
    ));
    assert!(!fixture.objects.exists());
    assert_eq!(content_open_fault(Errno::EIO), ObjectReadFault::Read);

    fs::create_dir(&fixture.objects).expect("replace objects");
    fs::set_permissions(&fixture.objects, fs::Permissions::from_mode(0o2750))
        .expect("objects mode");
    fixture.reader.owner += 1;
    let selected = fixture.reader.select(&key()).expect("snapshot admitted");
    assert_eq!(
        read_fault(&selected),
        Some(ObjectReadFault::UnsafeCustody(CustodyFault::Observed))
    );
    fixture.reader.owner -= 1;
    fixture.reader.gid += 1;
    let selected = fixture.reader.select(&key()).expect("snapshot admitted");
    assert_eq!(
        read_fault(&selected),
        Some(ObjectReadFault::UnsafeCustody(CustodyFault::Observed))
    );
    fixture.reader.gid -= 1;
    fs::set_permissions(&fixture.objects, fs::Permissions::from_mode(0o750)).expect("wrong mode");
    let selected = fixture.reader.select(&key()).expect("snapshot admitted");
    assert_eq!(
        read_fault(&selected),
        Some(ObjectReadFault::UnsafeCustody(CustodyFault::Observed))
    );
}

/// ´claim:command:policy-objects-check-custody-before-content´
/// ´test:unit:policy-objects-check-custody-before-content´
#[test]
fn policy_objects_check_custody_before_content() {
    let fixture = Fixture::new();
    fs::set_permissions(&fixture.manifest_path, fs::Permissions::from_mode(0o600))
        .expect("wrong mode");
    let mode_before = fs::metadata(&fixture.manifest_path)
        .expect("object metadata")
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(mode_before, 0o600);
    let selected = fixture
        .reader
        .select_with_content(
            &key(),
            |_| {},
            |_, _| panic!("content must not open before the custody check"),
        )
        .expect("snapshot admitted");
    assert_eq!(
        read_fault(&selected),
        Some(ObjectReadFault::UnsafeCustody(CustodyFault::Observed))
    );
    let refusal = fixture.reader.select_public(&key()).unwrap_err();
    assert_eq!(
        refusal,
        PolicySelectionRefusal::Custody(CustodyFault::Observed)
    );
    let refusal = refusal.into_command_error();
    assert_eq!(refusal.rule, "execute-command-snapshot-custody");
    assert_eq!(
        refusal.detail,
        "published policy object custody check failed; ask the provisioning principal to restore the required custody"
    );
    assert_eq!(
        fs::metadata(&fixture.manifest_path)
            .expect("object retained")
            .permissions()
            .mode()
            & 0o7777,
        mode_before
    );
}

/// ´claim:command:policy-objects-separate-denied-content-from-custody´
/// ´test:unit:policy-objects-separate-denied-content-from-custody´
#[test]
fn policy_objects_separate_denied_content_from_custody() {
    let fixture = Fixture::new();
    let mut opens = 0;
    let selected = fixture
        .reader
        .select_with_content(
            &key(),
            |_| {},
            |_, _| {
                opens += 1;
                Err(Errno::EACCES)
            },
        )
        .expect("snapshot admitted");
    assert_eq!(opens, 1);
    assert_eq!(read_fault(&selected), Some(ObjectReadFault::AccessDenied));
    assert!(public_selection(selected).is_ok());
    assert_eq!(
        content_open_fault(Errno::EACCES),
        ObjectReadFault::AccessDenied
    );
    assert_eq!(
        content_open_fault(Errno::EPERM),
        ObjectReadFault::AccessDenied
    );
}

/// ´claim:command:policy-objects-refuse-unestablished-custody´
/// ´test:unit:policy-objects-refuse-unestablished-custody´
#[test]
fn policy_objects_refuse_unestablished_custody() {
    let fixture = Fixture::new();
    let replacement = File::open(&fixture.group_path).expect("different object");
    let selected = fixture
        .reader
        .select_with_content(
            &key(),
            |_| {},
            |_, _| {
                Ok(replacement
                    .try_clone()
                    .expect("replacement descriptor")
                    .into())
            },
        )
        .expect("snapshot admitted");
    assert_eq!(
        read_fault(&selected),
        Some(ObjectReadFault::UnsafeCustody(CustodyFault::Observed))
    );
    let refusal = public_selection(selected).unwrap_err();
    assert_eq!(
        refusal,
        PolicySelectionRefusal::Custody(CustodyFault::Observed)
    );
    assert_eq!(
        refusal.into_command_error().rule,
        "execute-command-snapshot-custody"
    );

    let next = fixture.objects.join("next-object");
    fs::write(&next, b"replacement").expect("new object");
    fs::set_permissions(&next, fs::Permissions::from_mode(0o640)).expect("new mode");
    let selected = fixture
        .reader
        .select_with_content(
            &key(),
            |_| {},
            |_, _| {
                fs::rename(&next, &fixture.manifest_path).expect("replace checked entry");
                Err(Errno::EACCES)
            },
        )
        .expect("snapshot admitted");
    assert_eq!(
        read_fault(&selected),
        Some(ObjectReadFault::UnsafeCustody(CustodyFault::Observed))
    );
}

/// ´claim:command:policy-objects-refuse-unestablished-metadata´
/// ´test:unit:policy-objects-refuse-unestablished-metadata´
#[test]
fn policy_objects_refuse_unestablished_metadata() {
    let mut fixture = Fixture::new();
    let selected = fixture
        .reader
        .select_with_checks(
            &key(),
            |_| {},
            |_, _| panic!("content must not open before metadata is established"),
            |_| Err(Errno::EIO),
        )
        .expect("snapshot admitted");
    assert_eq!(
        read_fault(&selected),
        Some(ObjectReadFault::UnsafeCustody(CustodyFault::Unestablished))
    );
    assert_eq!(
        public_selection(selected).unwrap_err(),
        PolicySelectionRefusal::Custody(CustodyFault::Unestablished)
    );
    fixture.reader.inspect_first = Some(|_| Err(Errno::EIO));
    let refusal = fixture.reader.select_public(&key()).unwrap_err();
    assert_eq!(
        refusal,
        PolicySelectionRefusal::Custody(CustodyFault::Unestablished)
    );
    let refusal = refusal.into_command_error();
    assert_eq!(refusal.rule, "execute-command-snapshot-custody");
    assert_eq!(
        refusal.detail,
        "published policy object custody could not be established; ask the provisioning principal to establish the required custody"
    );
}

/// ´claim:command:policy-objects-keep-forbidden-open-custody´
/// ´test:unit:policy-objects-keep-forbidden-open-custody´
#[test]
fn policy_objects_keep_forbidden_open_custody() {
    for error in [Errno::ELOOP, Errno::EXDEV, Errno::ENOTDIR] {
        let fixture = Fixture::new();
        let selected = fixture
            .reader
            .select_with_content(
                &key(),
                |_| {},
                |_, _| {
                    fs::remove_file(&fixture.manifest_path).expect("remove after failed open");
                    Err(error)
                },
            )
            .expect("snapshot admitted");
        assert_eq!(
            read_fault(&selected),
            Some(ObjectReadFault::UnsafeCustody(CustodyFault::Observed)),
            "{error}"
        );
        let refusal = public_selection(selected).unwrap_err();
        assert_eq!(
            refusal,
            PolicySelectionRefusal::Custody(CustodyFault::Observed)
        );
        let refusal = refusal.into_command_error();
        assert_eq!(refusal.rule, "execute-command-snapshot-custody");
        assert_eq!(
            refusal.detail,
            "published policy object custody check failed; ask the provisioning principal to restore the required custody"
        );
        assert!(!fixture.manifest_path.exists());
    }
}

/// ´claim:command:policy-objects-confirmed-absence-stays-unavailable´
/// ´test:unit:policy-objects-confirmed-absence-stays-unavailable´
#[test]
fn policy_objects_confirmed_absence_stays_unavailable() {
    let fixture = Fixture::new();
    let selected = fixture
        .reader
        .select_with_content(
            &key(),
            |_| {},
            |_, _| {
                fs::remove_file(&fixture.manifest_path).expect("remove checked entry");
                Err(Errno::ENOENT)
            },
        )
        .expect("snapshot admitted");
    assert_eq!(read_fault(&selected), Some(ObjectReadFault::MissingObject));
    assert!(public_selection(selected).is_ok());
}

/// ´claim:command:policy-objects-reject-unsafe-file-and-link´
/// ´test:unit:policy-objects-reject-unsafe-file-and-link´
#[test]
fn policy_objects_reject_unsafe_file_and_link() {
    let fixture = Fixture::new();
    let name = fixture
        .manifest_path
        .file_name()
        .expect("manifest name")
        .to_str()
        .expect("UTF-8 name");
    let digest = name.strip_suffix(".manifest").expect("manifest suffix");
    let held = checked_objects(
        &fixture.reader.policy,
        fixture.reader.owner,
        fixture.reader.gid,
    )
    .expect("held objects");
    for (owner, gid) in [
        (fixture.reader.owner + 1, fixture.reader.gid),
        (fixture.reader.owner, fixture.reader.gid + 1),
    ] {
        assert_eq!(
            checked_object_bytes(&held, PolicyObjectKind::Manifest, digest, 1024, owner, gid),
            Err(ObjectReadFault::UnsafeCustody(CustodyFault::Observed))
        );
    }
    fs::set_permissions(&fixture.manifest_path, fs::Permissions::from_mode(0o600))
        .expect("wrong file mode");
    let selected = fixture.reader.select(&key()).expect("snapshot admitted");
    assert_eq!(
        read_fault(&selected),
        Some(ObjectReadFault::UnsafeCustody(CustodyFault::Observed))
    );
    fs::remove_file(&fixture.manifest_path).expect("remove manifest");
    let selected = fixture.reader.select(&key()).expect("snapshot admitted");
    assert_eq!(read_fault(&selected), Some(ObjectReadFault::MissingObject));
    std::os::unix::fs::symlink(&fixture.group_path, &fixture.manifest_path).expect("manifest link");
    let selected = fixture.reader.select(&key()).expect("snapshot admitted");
    assert_eq!(
        read_fault(&selected),
        Some(ObjectReadFault::UnsafeCustody(CustodyFault::Observed))
    );
    fs::remove_file(&fixture.manifest_path).expect("remove link");
    fs::create_dir(&fixture.manifest_path).expect("wrong file type");
    let selected = fixture.reader.select(&key()).expect("snapshot admitted");
    assert_eq!(
        read_fault(&selected),
        Some(ObjectReadFault::UnsafeCustody(CustodyFault::Observed))
    );
    fs::remove_dir(&fixture.manifest_path).expect("remove directory");
    fs::remove_dir_all(&fixture.objects).expect("remove objects");
    let elsewhere = fixture.objects.parent().expect("policy").join("elsewhere");
    fs::create_dir(&elsewhere).expect("elsewhere");
    std::os::unix::fs::symlink(&elsewhere, &fixture.objects).expect("objects link");
    let selected = fixture.reader.select(&key()).expect("snapshot admitted");
    assert_eq!(
        read_fault(&selected),
        Some(ObjectReadFault::UnsafeCustody(CustodyFault::Observed))
    );
}

/// ´claim:command:policy-objects-bound-read-and-preserve-typed-faults´
/// ´test:unit:policy-objects-bound-read-and-preserve-typed-faults´
#[test]
fn policy_objects_bound_read_and_preserve_typed_faults() {
    let mut fixture = Fixture::new();
    let oversized = vec![b'x'; 5 * 1_048_576];
    let digest = execute_command::rubric::sha256_digest(&oversized);
    let path = fixture.objects.join(format!("{digest}.manifest"));
    fs::write(&path, oversized).expect("oversized manifest");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).expect("manifest mode");
    fixture.reader.snapshot_bytes = snapshot(Some(digest));
    let selected = fixture.reader.select(&key()).expect("snapshot admitted");
    assert_eq!(read_fault(&selected), Some(ObjectReadFault::ByteBound));
    assert!(matches!(
        public_selection(selected)
            .expect("typed unavailable")
            .learned,
        SelectedLearned::Unavailable(LearnedUnavailable::Read {
            cause: ObjectReadFault::ByteBound,
            ..
        })
    ));
    fixture.reader.snapshot_bytes = snapshot(None);
    let selected = fixture
        .reader
        .select(&key())
        .expect("unavailable projection");
    assert!(matches!(
        selected.learned,
        SelectedLearned::Unavailable(LearnedUnavailable::Projection)
    ));
    let empty = serde_json::to_vec(&json!({"groups":[],"schema":1})).expect("empty manifest");
    let digest = execute_command::rubric::sha256_digest(&empty);
    let empty_path = fixture.objects.join(format!("{digest}.manifest"));
    fs::write(&empty_path, b"substituted").expect("substituted manifest");
    fs::set_permissions(&empty_path, fs::Permissions::from_mode(0o640)).expect("manifest mode");
    fixture.reader.snapshot_bytes = snapshot(Some(digest));
    let selected = fixture.reader.select(&key()).expect("snapshot admitted");
    assert!(matches!(
        selected.learned,
        SelectedLearned::Unavailable(LearnedUnavailable::Invalid {
            kind: PolicyObjectKind::Manifest,
            fault: ObjectFault::DigestMismatch,
            ..
        })
    ));
    fs::write(&empty_path, empty).expect("restore manifest");
    let selected = fixture.reader.select(&key()).expect("snapshot admitted");
    assert!(matches!(selected.learned, SelectedLearned::Absent));
    fixture.reader.root = "/different/root".to_owned();
    fs::remove_dir_all(&fixture.objects).expect("remove objects after admission");
    assert!(matches!(
        fixture.reader.select(&key()),
        Err(SnapshotRefusal::Binding(BindingMember::Root))
    ));
    assert_eq!(
        fixture.reader.select_public(&key()).unwrap_err(),
        PolicySelectionRefusal::Snapshot(SnapshotRefusal::Binding(BindingMember::Root))
    );
    assert!(!fixture.objects.exists());
    assert!(matches!(
        public_snapshot_refusal(SnapshotRefusal::Shape),
        Error { rule, .. } if rule == "execute-command-record-shape"
    ));
    for member in [
        BindingMember::Loop,
        BindingMember::LoopUid,
        BindingMember::Root,
    ] {
        let refusal = public_snapshot_refusal(SnapshotRefusal::Binding(member));
        assert_eq!(refusal.rule, "execute-command-snapshot-identity");
        assert_eq!(
            refusal.detail,
            "published policy snapshot differs from its admitted loop binding; ask the owner to republish it"
        );
    }
}

/// ´claim:command:selected-policy-handoff-keeps-exact-match-and-hygiene´
/// ´test:unit:direct-selected-policy-preserves-hygiene-and-exact-match´
#[test]
fn direct_selected_policy_preserves_hygiene_and_exact_match() {
    let request = direct_request("printf fixture");
    let fixture = Fixture::for_direct_request(&request, "enforce", true);
    let judged = judgement::judge_selected(&fixture.reader, &request).expect("selected judgement");
    assert_eq!(judged.verdict.judgement, Judgement::Allow);
    assert_eq!(
        judged.snapshot_sha256,
        execute_command::rubric::sha256_digest(&fixture.reader.snapshot_bytes)
    );
    assert!(
        judged
            .verdict
            .evidence
            .as_slice()
            .iter()
            .any(|value| value.as_str() == "label")
    );

    let unsafe_request = direct_request("rm -rf \"$TARGET\"");
    let fixture = Fixture::for_direct_request(&unsafe_request, "allow", true);
    let judged =
        judgement::judge_selected(&fixture.reader, &unsafe_request).expect("hygiene judgement");
    assert_eq!(judged.verdict.judgement, Judgement::Refuse);
    assert!(judged.verdict.correction.is_some());
}

/// ´claim:command:selected-policy-handoff-preserves-absent-and-unavailable´
/// ´test:unit:policy-objects-handoff-distinguishes-absence-and-unavailability´
#[test]
fn policy_objects_handoff_distinguishes_absence_and_unavailability() {
    let request = direct_request("printf fixture");
    let absent = Fixture::for_direct_request(&request, "enforce", false);
    let absent = judgement::judge_selected(&absent.reader, &request).expect("absent judgement");
    assert_eq!(absent.verdict.status, VerdictStatus::AgentFailure);
    assert!(
        !absent
            .verdict
            .evidence
            .as_slice()
            .iter()
            .any(|value| value.as_str() == "learned:unavailable")
    );

    let unavailable = Fixture::for_direct_request(&request, "enforce", true);
    fs::remove_file(&unavailable.group_path).expect("remove required group");
    let unavailable =
        judgement::judge_selected(&unavailable.reader, &request).expect("unavailable judgement");
    assert_eq!(unavailable.verdict.status, VerdictStatus::AgentFailure);
    assert!(
        unavailable
            .verdict
            .evidence
            .as_slice()
            .iter()
            .any(|value| value.as_str() == "learned:unavailable")
    );
}

/// ´claim:command:selected-policy-handoff-retains-custody-subcause´
/// ´test:unit:direct-selected-policy-preserves-custody-refusal´
#[test]
fn direct_selected_policy_preserves_custody_refusal() {
    let request = direct_request("printf fixture");
    let mut fixture = Fixture::for_direct_request(&request, "enforce", true);
    fs::set_permissions(&fixture.objects, fs::Permissions::from_mode(0o2770))
        .expect("unsafe objects mode");
    let HandoffError::Selection(refusal) =
        judgement::judge_selected(&fixture.reader, &request).unwrap_err()
    else {
        panic!("custody refusal must precede judgement");
    };
    assert_eq!(
        refusal,
        PolicySelectionRefusal::Custody(CustodyFault::Observed)
    );
    assert_eq!(
        refusal.into_command_error().detail,
        "published policy object custody check failed; ask the provisioning principal to restore the required custody"
    );

    fs::set_permissions(&fixture.objects, fs::Permissions::from_mode(0o2750))
        .expect("restore objects mode");
    fixture.reader.inspect_first = Some(|_| Err(Errno::EIO));
    let HandoffError::Selection(refusal) =
        judgement::judge_selected(&fixture.reader, &request).unwrap_err()
    else {
        panic!("unestablished custody must precede judgement");
    };
    assert_eq!(
        refusal,
        PolicySelectionRefusal::Custody(CustodyFault::Unestablished)
    );
    assert_eq!(
        refusal.into_command_error().detail,
        "published policy object custody could not be established; ask the provisioning principal to establish the required custody"
    );
}
