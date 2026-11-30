use super::*;
use std::fs;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "mail-journal-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).expect("fixture root");
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("private root");
        Self(root)
    }
    fn directory(&self) -> File {
        File::open(&self.0).expect("fixture root descriptor")
    }
    fn create(&self) -> Journal {
        Journal::create(self.directory()).expect("create journal")
    }
    fn open(&self) -> Journal {
        Journal::open(self.directory()).expect("recover journal")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).expect("remove owned fixture");
    }
}
fn instant(value: &str) -> Instant {
    Instant::parse(value).expect("fixture instant")
}
fn first() -> Instant {
    instant("2026-01-01T00:00:00.000Z")
}
fn later() -> Instant {
    instant("2026-02-01T00:00:00.000Z")
}
fn record(time: &Instant) -> Record {
    Record {
        version: 1,
        delivery: time.clone(),
        acceptance: time.clone(),
        sender: "alpha".into(),
        recipient: "beta+w".into(),
        outgoing: "beta+w.01.letter".into(),
        bytes: 3,
        digest: digest(b"\0\xff\n"),
        registry_digest: digest(b"registry"),
        configuration_digests: vec![digest(b"loop-config")],
        source_path: "/fixture/alpha/.mail-staging/source".into(),
        source_identity: Identity {
            device: 1,
            inode: 2,
        },
        recipient_temporary: Temporary {
            path: "/fixture/beta/workers/w/.mail-staging/payload".into(),
            identity: Identity {
                device: 1,
                inode: 3,
            },
        },
        sender_temporary: None,
        sent_name: format!("beta+w.{time}.letter"),
        inbox_name: format!("alpha.{time}.letter"),
        phase: Phase::Accepted,
        completed: None,
        pending_error: None,
        discard_disposition: None,
    }
}
fn present(record: &Record) -> Witness {
    Witness::Present {
        identity: record.recipient_temporary.identity.clone(),
        bytes: record.bytes,
        digest: record.digest.clone(),
    }
}
fn accept(journal: &mut Journal) -> Record {
    let record = record(&journal.reserve(first()).expect("reserve"));
    journal.accept(&record).expect("accept");
    record
}

#[derive(Debug)]
struct FixtureDomain;

impl crate::mail::AddressDomain for FixtureDomain {
    fn address(&self, value: &str) -> std::result::Result<(), crate::mail::NameError> {
        if matches!(value, "node_user" | "peer.one") {
            Ok(())
        } else {
            Err(crate::mail::NameError::Host)
        }
    }

    fn submission(
        &self,
        filename: &str,
    ) -> std::result::Result<crate::mail::names::Submission, crate::mail::NameError> {
        if filename == "peer.one.01.letter" {
            Ok(crate::mail::names::Submission {
                recipient: "peer.one".to_owned(),
                slug: "01".to_owned(),
            })
        } else {
            Err(crate::mail::NameError::Host)
        }
    }

    fn delivery_name(
        &self,
        address: &str,
        instant: &Instant,
    ) -> std::result::Result<String, crate::mail::NameError> {
        Ok(format!("{address}.{instant}.letter"))
    }
}

/// ´claim:loophome:journal-admission-uses-selected-address-domain´
/// ´test:unit:journal-admission-uses-its-address-domain´
#[test]
fn journal_admission_uses_its_address_domain() {
    let fixture = Fixture::new();
    let mut journal = Journal::create_in(fixture.directory(), std::sync::Arc::new(FixtureDomain))
        .expect("domain journal");
    let host = record(&journal.reserve(first()).expect("reserve"));
    host.validate().expect("host grammar admits this record");
    assert!(
        host.validate_in(&FixtureDomain).is_err(),
        "domain refuses host address"
    );
    assert!(
        journal.accept(&host).is_err(),
        "domain refuses host admission"
    );
    let mut selected = host;
    selected.sender = "node_user".into();
    selected.recipient = "peer.one".into();
    selected.outgoing = "peer.one.01.letter".into();
    selected.sent_name = format!("peer.one.{}.letter", selected.delivery);
    selected.inbox_name = format!("node_user.{}.letter", selected.delivery);
    assert!(
        selected.validate().is_err(),
        "host grammar refuses both names"
    );
    selected
        .validate_in(&FixtureDomain)
        .expect("domain validation");
    journal.accept(&selected).expect("domain admission");
    assert_eq!(journal.record(&first()).expect("domain record"), selected);

    drop(journal);
    assert!(
        Journal::open(fixture.directory()).is_err(),
        "host recovery refuses record"
    );
    let recovered = Journal::open_in(fixture.directory(), std::sync::Arc::new(FixtureDomain))
        .expect("domain recovery");
    assert_eq!(
        recovered.record(&first()).expect("recovered record"),
        selected
    );
}

/// ´claim:loophome:host-record-encoding-remains-byte-identical´
/// ´test:unit:host-record-encoding-remains-byte-identical´
#[test]
fn host_record_encoding_remains_byte_identical() {
    let encoded = store::encode(&record(&first())).expect("host record bytes");
    let previous = r#"version = 1
delivery = "2026-01-01T00:00:00.000Z"
acceptance = "2026-01-01T00:00:00.000Z"
sender = "alpha"
recipient = "beta+w"
outgoing = "beta+w.01.letter"
bytes = 3
digest = "712450d3c4a79eea9509e75dc1dacdeff58034df538536cfae2da882bd8a0c50"
registry_digest = "872491a30d60d598962de6e7b834ab76b2aa65fbab102c6ebaaae6acdc238822"
configuration_digests = ["7946526cf851ce208d73184ac6f2e1089eab9f78ae798ad943dd76991d8daba1"]
source_path = "/fixture/alpha/.mail-staging/source"
sent_name = "beta+w.2026-01-01T00:00:00.000Z.letter"
inbox_name = "alpha.2026-01-01T00:00:00.000Z.letter"
phase = "accepted"

[source_identity]
device = 1
inode = 2

[recipient_temporary]
path = "/fixture/beta/workers/w/.mail-staging/payload"

[recipient_temporary.identity]
device = 1
inode = 3
"#;
    assert_eq!(encoded, previous.as_bytes());
}
fn complete(journal: &mut Journal, record: &Record) {
    journal
        .advance(&record.delivery, Phase::Sent, &present(record), first())
        .expect("sent");
    journal
        .advance(&record.delivery, Phase::Inbox, &Witness::Absent, first())
        .expect("inbox");
    journal
        .advance(&record.delivery, Phase::Complete, &Witness::Absent, first())
        .expect("complete");
}

/// ´claim:loophome:journal-clock-watermark-survives-restart-and-compaction´
/// ´test:unit:journal-clock-watermark-survives-restart-and-compaction´
#[test]
fn journal_clock_watermark_survives_restart_and_compaction() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let record = accept(&mut journal);
    complete(&mut journal, &record);
    assert_eq!(journal.prune(&later(), &Pins::default()).expect("prune"), 1);
    assert!(
        journal.accept(&record).is_err(),
        "compaction cannot make a reserved instant reusable"
    );
    drop(journal);
    let mut journal = fixture.open();
    for now in [first(), instant("2025-12-31T23:59:59.999Z")] {
        assert!(matches!(journal.reserve(now), Err(MailError::ClockWait)));
    }
    journal
        .reserve(instant("2026-01-01T00:00:00.001Z"))
        .expect("actual later tick");
}

/// ´claim:loophome:journal-calendar-checks-the-exact-mail-language´
/// ´test:unit:journal-calendar-checks-the-exact-mail-language´
#[test]
fn journal_calendar_checks_the_exact_mail_language() {
    for value in [
        "0001-01-01T00:00:00.000Z",
        "9999-12-31T23:59:59.999Z",
        "2000-02-29T12:00:00.001Z",
    ] {
        assert_eq!(instant(value).to_string(), value);
    }
    for value in [
        "0000-01-01T00:00:00.000Z",
        "1900-02-29T00:00:00.000Z",
        "2026-04-31T00:00:00.000Z",
        "2026-01-01T00:00:60.000Z",
        "2026-01-01T24:00:00.000Z",
        "2026-01-01T00:00:00.00Z",
        "2026-01-01t00:00:00.000Z",
    ] {
        assert!(Instant::parse(value).is_err(), "{value}");
    }
    assert_eq!(instant("0001-01-01T00:00:00.000Z").millis(), 0);
    assert_eq!(
        instant("2000-03-01T00:00:00.000Z").millis() - instant("2000-02-28T00:00:00.000Z").millis(),
        172_800_000
    );
}

/// ´claim:loophome:journal-witness-states-do-not-use-inbox-survival´
/// ´test:unit:journal-witness-states-do-not-use-inbox-survival´
#[test]
fn journal_witness_states_do_not_use_inbox_survival() {
    let mut record = record(&first());
    for phase in [Phase::Accepted, Phase::Sent] {
        record.phase = phase;
        assert_eq!(
            recover(&record, &present(&record)).expect("present"),
            Recovery::Publish
        );
        assert_eq!(
            recover(&record, &Witness::Absent).expect("renamed"),
            Recovery::Finish
        );
    }
    record.phase = Phase::Inbox;
    assert_eq!(
        recover(&record, &Witness::Absent).expect("already moved into read"),
        Recovery::Finish
    );
    assert!(recover(&record, &present(&record)).is_err());
    record.phase = Phase::Complete;
    record.completed = Some(first());
    assert_eq!(
        recover(&record, &Witness::Absent).expect("complete"),
        Recovery::Terminal
    );
    assert!(recover(&record, &Witness::Invalid).is_err());
}

/// ´claim:loophome:journal-discard-remains-discard-across-every-witness-state´
/// ´test:unit:journal-discard-remains-discard-across-every-witness-state´
#[test]
fn journal_discard_remains_discard_across_every_witness_state() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let record = accept(&mut journal);
    assert!(
        journal
            .discard(&first(), &Witness::Absent, "restore original outbox")
            .is_err()
    );
    journal
        .discard(
            &first(),
            &present(&record),
            "restore original outbox without overwrite",
        )
        .expect("durable discard");
    drop(journal);
    let mut journal = fixture.open();
    let discarded = journal.record(&first()).expect("record");
    for witness in [present(&record), Witness::Absent] {
        assert_eq!(
            recover(&discarded, &witness).expect("discard recovery"),
            Recovery::Discard
        );
    }
    journal
        .pending(&first(), "source restoration collision")
        .expect("pending repair");
    assert_eq!(
        journal
            .prune(&later(), &Pins::default())
            .expect("pending pin"),
        0
    );
    journal
        .finish_discard(&first(), first())
        .expect("restored and synced");
    drop(journal);
    let mut journal = fixture.open();
    assert_eq!(
        recover(&journal.record(&first()).expect("record"), &Witness::Absent).expect("terminal"),
        Recovery::Terminal
    );
    let terminal = journal.record(&first()).expect("terminal record");
    assert_eq!(terminal.completed, Some(later()));
    assert!(terminal.pending_error.is_none());
    assert_eq!(
        journal
            .prune(&later(), &Pins::default())
            .expect("age postponed"),
        0
    );
    assert_eq!(
        journal
            .prune(&instant("2026-03-03T00:00:00.000Z"), &Pins::default())
            .expect("history interval elapsed"),
        1
    );
}

/// ´claim:loophome:journal-provenance-requires-exact-scoped-publication-evidence´
/// ´test:unit:journal-provenance-requires-exact-scoped-publication-evidence´
#[test]
fn journal_provenance_requires_exact_scoped_publication_evidence() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let record = accept(&mut journal);
    let recipient = Address::parse(&record.recipient).expect("recipient");
    let verify = |j: &Journal, w: &Witness| {
        j.verify(
            &recipient,
            &first(),
            &record.inbox_name,
            record.bytes,
            &record.digest,
            w,
        )
        .expect("verification")
    };
    assert_eq!(
        verify(&journal, &present(&record)),
        Verification::ForgedLocalEntry
    );
    journal
        .advance(&first(), Phase::Sent, &present(&record), first())
        .expect("sent only");
    assert_eq!(
        verify(&journal, &present(&record)),
        Verification::ForgedLocalEntry
    );
    assert_eq!(
        verify(&journal, &Witness::Absent),
        Verification::Delivered,
        "rename witness proves publication before phase update"
    );
    for (actor, name, bytes, digest) in [
        (
            Address::parse("other").expect("address"),
            record.inbox_name.clone(),
            record.bytes,
            record.digest.clone(),
        ),
        (
            recipient.clone(),
            "forged.letter".into(),
            record.bytes,
            record.digest.clone(),
        ),
        (
            recipient.clone(),
            record.inbox_name.clone(),
            record.bytes + 1,
            record.digest.clone(),
        ),
        (
            recipient.clone(),
            record.inbox_name.clone(),
            record.bytes,
            digest(b"wrong"),
        ),
    ] {
        assert_eq!(
            journal
                .verify(&actor, &first(), &name, bytes, &digest, &Witness::Absent)
                .expect("verdict"),
            Verification::ForgedLocalEntry
        );
    }
    assert_eq!(
        journal
            .verify(
                &recipient,
                &later(),
                &record.inbox_name,
                3,
                &record.digest,
                &Witness::Absent
            )
            .expect("unknown"),
        Verification::ForgedLocalEntry
    );
    complete_from_sent(&mut journal);
    journal.prune(&later(), &Pins::default()).expect("prune");
    assert_eq!(
        journal.unrecorded_sent(&first()),
        Verification::CompactedHistory
    );
    assert_eq!(
        verify(&journal, &Witness::Absent),
        Verification::ForgedLocalEntry,
        "summary is not individual proof"
    );
}
fn complete_from_sent(journal: &mut Journal) {
    journal
        .advance(&first(), Phase::Inbox, &Witness::Absent, first())
        .expect("inbox");
    journal
        .advance(&first(), Phase::Complete, &Witness::Absent, first())
        .expect("complete");
}

/// ´claim:loophome:journal-retention-preserves-live-pins-and-postpones-backward-time´
/// ´test:unit:journal-retention-preserves-live-pins-and-postpones-backward-time´
#[test]
fn journal_retention_preserves_live_pins_and_postpones_backward_time() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let record = accept(&mut journal);
    complete(&mut journal, &record);
    assert_eq!(
        journal
            .prune(&instant("2026-01-30T23:59:59.999Z"), &Pins::default())
            .expect("too young"),
        0
    );
    let mut pins = Pins::default();
    pins.active_inboxes.insert(first());
    assert_eq!(
        journal.prune(&later(), &pins).expect("active inbox pins"),
        0
    );
    pins.active_inboxes.clear();
    pins.reservations.insert(first());
    assert_eq!(journal.prune(&later(), &pins).expect("reservation pins"), 0);
    pins.reservations.clear();
    assert_eq!(
        journal
            .prune(&instant("2026-01-31T00:00:00.000Z"), &pins)
            .expect("backward time"),
        0
    );
    assert_eq!(
        journal
            .prune(&later(), &pins)
            .expect("retired/read/sent copies do not pin"),
        1
    );
    assert_eq!(journal.records().expect("records"), [] as [Record; 0]);
}

/// ´claim:loophome:journal-compaction-recovery-folds-each-record-once´
/// ´test:unit:journal-compaction-recovery-folds-each-record-once´
#[test]
fn journal_compaction_recovery_folds_each_record_once() {
    for deleted in [false, true] {
        let fixture = Fixture::new();
        let mut journal = fixture.create();
        let record = accept(&mut journal);
        complete(&mut journal, &record);
        CRASH_AFTER_CHECKPOINT.with(|flag| flag.set(true));
        assert!(journal.prune(&later(), &Pins::default()).is_err());
        let head = journal.checkpoint.head.clone();
        if deleted {
            store::remove(&journal.records, &format!("{}.toml", first()))
                .expect("deletion durable before crash");
        }
        drop(journal);
        let mut journal = fixture.open();
        assert_eq!(journal.checkpoint.count, 1);
        assert_eq!(journal.checkpoint.head, head);
        assert!(journal.checkpoint.pending.is_none());
        assert_eq!(
            journal
                .prune(&later(), &Pins::default())
                .expect("repeat prune"),
            0
        );
        assert!(
            fs::metadata(fixture.0.join("checkpoint.toml"))
                .expect("checkpoint")
                .len()
                <= SUMMARY_MAX_BYTES
        );
        assert_eq!(
            store::names(&journal.root).expect("bounded state"),
            [
                "checkpoint.toml",
                "deliveries",
                "reservation-pins.toml",
                "state.toml",
                "writer.lock"
            ]
        );
    }
}

/// ´claim:loophome:journal-capacity-includes-scratch-and-never-evicts-pins´
/// ´test:unit:journal-capacity-includes-scratch-and-never-evicts-pins´
#[test]
fn journal_capacity_includes_scratch_and_never_evicts_pins() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let record = accept(&mut journal);
    assert!(
        journal
            .capacity(STAGING_MAX_BYTES - MAX_LETTER_BYTES * 3)
            .is_ok()
    );
    assert!(matches!(
        journal.capacity(STAGING_MAX_BYTES - MAX_LETTER_BYTES * 3 + 1),
        Err(MailError::Capacity)
    ));
    let padding_path = fixture.0.join("pinned-capacity");
    let file = fs::File::create(&padding_path).expect("capacity fixture");
    fs::set_permissions(&padding_path, fs::Permissions::from_mode(0o600)).expect("private fixture");
    let current = store::size(&journal.root).expect("account journal bytes");
    let room = JOURNAL_MAX_BYTES
        - current
        - 3 * RECORD_MAX_BYTES
        - 3 * SUMMARY_MAX_BYTES
        - RESERVATION_PINS_MAX_BYTES;
    file.set_len(room).expect("inclusive capacity fixture");
    journal
        .remeasure()
        .expect("observe fixture-only outside writer");
    journal
        .capacity(0)
        .expect("inclusive journal cap reserves all scratch");
    file.set_len(room + 1).expect("one byte over capacity");
    journal
        .remeasure()
        .expect("observe fixture-only outside writer");
    assert!(matches!(journal.capacity(0), Err(MailError::Capacity)));
    assert_eq!(
        journal
            .record(&record.delivery)
            .expect("pending payload record preserved"),
        record
    );
}

/// ´claim:loophome:journal-refuses-corruption-unsafe-storage-and-concurrent-writers´
/// ´test:unit:journal-refuses-corruption-unsafe-storage-and-concurrent-writers´
#[test]
fn journal_refuses_corruption_unsafe_storage_and_concurrent_writers() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    assert!(
        Journal::open(fixture.directory()).is_err(),
        "exclusive writer"
    );
    let record = accept(&mut journal);
    let bad = Witness::Present {
        identity: Identity {
            device: 99,
            inode: 3,
        },
        bytes: 3,
        digest: record.digest.clone(),
    };
    assert!(recover(&record, &bad).is_err());
    drop(journal);
    let state = fixture.0.join("state.toml");
    let saved = fs::read(&state).expect("state");
    fs::write(&state, b"version = 2\n").expect("corrupt state");
    assert!(Journal::open(fixture.directory()).is_err());
    fs::write(&state, &saved).expect("restore fixture");
    fs::set_permissions(&state, fs::Permissions::from_mode(0o644)).expect("unsafe mode");
    assert!(Journal::open(fixture.directory()).is_err());
    fs::set_permissions(&state, fs::Permissions::from_mode(0o600)).expect("private again");
    fs::remove_file(&state).expect("remove state");
    assert!(
        Journal::open(fixture.directory()).is_err(),
        "missing state is never invented"
    );
    symlink("checkpoint.toml", &state).expect("symlink state");
    assert!(Journal::open(fixture.directory()).is_err());
}

/// ´claim:loophome:journal-metadata-interruption-preserves-committed-state´
/// ´test:unit:journal-metadata-interruption-preserves-committed-state´
#[test]
fn journal_metadata_interruption_preserves_committed_state() {
    for boundary in 1..=4 {
        let fixture = Fixture::new();
        let mut journal = fixture.create();
        let record = accept(&mut journal);
        store::INTERRUPT.with(|selected| selected.set(boundary));
        assert!(
            journal
                .discard(&first(), &present(&record), "restore source")
                .is_err()
        );
        drop(journal);
        let journal = fixture.open();
        let recovered = journal.record(&first()).expect("recover committed phase");
        let expected = if boundary < 3 {
            Recovery::Publish
        } else {
            Recovery::Discard
        };
        assert_eq!(
            recover(&recovered, &present(&record)).expect("decision"),
            expected
        );
        assert!(
            store::names(&journal.records)
                .expect("no scratch")
                .iter()
                .all(|n| !n.ends_with(".replace"))
        );
    }
}

/// ´claim:loophome:journal-uncommitted-acceptance-needs-source-reconciliation´
/// ´test:unit:journal-uncommitted-acceptance-needs-source-reconciliation´
#[test]
fn journal_uncommitted_acceptance_needs_source_reconciliation() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let record = record(&journal.reserve(first()).expect("reserve"));
    // Model a synced initial record interrupted before its no-replace rename.
    let scratch = format!(".{}.toml.replace", first());
    store::write(&journal.root, &journal.records, &scratch, &record, false)
        .expect("uncommitted metadata fixture");
    drop(journal);
    let mut journal = fixture.open();
    assert_eq!(journal.uncommitted(), vec![record.clone()]);
    assert_eq!(
        journal.records().expect("committed records"),
        [] as [Record; 0]
    );
    assert!(journal.reserve(later()).is_err());
    assert!(
        journal
            .reconcile_uncommitted(&first(), &record.outgoing, 3, &digest(b"wrong"))
            .is_err()
    );
    assert_eq!(journal.uncommitted().len(), 1);
    journal
        .reconcile_uncommitted(&first(), &record.outgoing, record.bytes, &record.digest)
        .expect("adapter proves durable source restoration");
    drop(journal);
    let mut journal = fixture.open();
    assert_eq!(journal.uncommitted(), [] as [Record; 0]);
    journal
        .reserve(later())
        .expect("admission resumes after reconciliation");
}

/// ´claim:loophome:journal-terminal-clock-rollback-postpones-uncertain-history´
/// ´test:unit:journal-terminal-clock-rollback-postpones-uncertain-history´
#[test]
fn journal_terminal_clock_rollback_postpones_uncertain_history() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let record = accept(&mut journal);
    journal
        .pending(&first(), "transient publication failure")
        .expect("pending repair");
    journal
        .advance(&first(), Phase::Inbox, &Witness::Absent, first())
        .expect("published");
    journal
        .advance(
            &first(),
            Phase::Complete,
            &Witness::Absent,
            instant("2025-01-01T00:00:00.000Z"),
        )
        .expect("cleanup remains terminal despite rollback");
    let terminal = journal.record(&record.delivery).expect("record");
    assert_eq!(terminal.completed, Some(first()));
    assert!(
        terminal.pending_error.is_none(),
        "resolved failure no longer pins"
    );
    assert_eq!(
        journal
            .prune(&instant("2026-01-30T23:59:59.999Z"), &Pins::default())
            .expect("age measured from the latest known instant"),
        0
    );
    assert_eq!(
        journal
            .prune(&later(), &Pins::default())
            .expect("eligible after the history interval"),
        1
    );
}

/// ´claim:loophome:journal-compaction-chain-commits-records-in-delivery-order´
/// ´test:unit:journal-compaction-chain-commits-records-in-delivery-order´
#[test]
fn journal_compaction_chain_commits_records_in_delivery_order() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let mut expected = ZERO_DIGEST.to_owned();
    for time in [
        first(),
        instant("2026-01-01T00:00:00.001Z"),
        instant("2026-01-01T00:00:00.002Z"),
    ] {
        let item = record(&journal.reserve(time.clone()).expect("reserve"));
        journal.accept(&item).expect("accept");
        journal
            .advance(&time, Phase::Inbox, &Witness::Absent, time.clone())
            .expect("publication witness");
        journal
            .advance(&time, Phase::Complete, &Witness::Absent, time.clone())
            .expect("terminal");
        let bytes = store::bytes(&journal.records, &format!("{time}.toml"), RECORD_MAX_BYTES)
            .expect("exact record bytes");
        expected = digest(format!("{expected}\n{}\n", digest(&bytes)).as_bytes());
    }
    assert_eq!(
        journal
            .prune(&later(), &Pins::default())
            .expect("sorted compaction"),
        3
    );
    assert_eq!(journal.checkpoint.count, 3);
    assert_eq!(journal.checkpoint.head, expected);
    drop(journal);
    assert_eq!(fixture.open().checkpoint.head, expected);
}

/// ´claim:loophome:journal-corruption-does-not-destroy-replacement-evidence´
/// ´test:unit:journal-corruption-does-not-destroy-replacement-evidence´
#[test]
fn journal_corruption_does_not_destroy_replacement_evidence() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let item = accept(&mut journal);
    store::INTERRUPT.with(|selected| selected.set(1));
    assert!(
        journal
            .discard(&first(), &present(&item), "restore source")
            .is_err()
    );
    let scratch = fixture
        .0
        .join("deliveries")
        .join(format!(".{}.toml.replace", first()));
    let retained = fs::read(&scratch).expect("replacement witness");
    fs::write(
        fixture
            .0
            .join("deliveries")
            .join(format!("{}.toml", first())),
        b"corrupt",
    )
    .expect("corrupt fixture");
    drop(journal);
    assert!(Journal::open(fixture.directory()).is_err());
    assert_eq!(
        fs::read(&scratch).expect("reconciliation evidence retained"),
        retained
    );
}

/// ´claim:loophome:journal-record-growth-preserves-compaction-scratch´
/// ´test:unit:journal-record-growth-preserves-compaction-scratch´
#[test]
fn journal_record_growth_preserves_compaction_scratch() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let item = accept(&mut journal);
    complete(&mut journal, &item);
    let padding_path = fixture.0.join("pinned-capacity");
    let padding = File::create(&padding_path).expect("capacity fixture");
    fs::set_permissions(&padding_path, fs::Permissions::from_mode(0o600)).expect("private padding");
    let current = store::size(&journal.root).expect("journal size");
    padding
        .set_len(JOURNAL_MAX_BYTES - current - 2 * SUMMARY_MAX_BYTES)
        .expect("reserve only compaction scratch");
    journal
        .remeasure()
        .expect("observe fixture-only outside writer");
    let terminal = journal.record(&first()).expect("terminal");
    assert!(matches!(
        journal.replace(&terminal),
        Err(MailError::Capacity)
    ));
    assert_eq!(
        journal
            .prune(&later(), &Pins::default())
            .expect("scratch remains available for compaction"),
        1
    );
    assert!(store::size(&journal.root).expect("bounded journal") <= JOURNAL_MAX_BYTES);
}

/// ´claim:loophome:mail-reservation-pins-survive-service-restart-until-explicit-release´
/// ´test:unit:mail-reservation-pins-survive-service-restart-until-explicit-release´
#[test]
fn mail_reservation_pins_survive_service_restart_until_explicit_release() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let record = accept(&mut journal);
    complete(&mut journal, &record);
    journal
        .pin_reservation("round-one", Some(record.delivery.clone()))
        .expect("pin before exposing binding");
    drop(journal);
    let mut journal = fixture.open();
    let pins = Pins {
        reservations: journal.reservation_pins().expect("protected projection"),
        ..Pins::default()
    };
    assert_eq!(journal.prune(&later(), &pins).expect("live reservation"), 0);
    journal
        .pin_reservation("round-one", None)
        .expect("release ended reservation");
    drop(journal);
    let mut journal = fixture.open();
    let pins = Pins {
        reservations: journal.reservation_pins().expect("released projection"),
        ..Pins::default()
    };
    assert_eq!(
        journal
            .prune(&later(), &pins)
            .expect("unreferenced terminal record"),
        1
    );
    assert!(
        journal
            .pin_reservation("invented", Some(record.delivery))
            .is_err()
    );
}

/// ´claim:loophome:missing-reservation-projection-never-means-no-live-references´
/// ´test:unit:missing-reservation-projection-never-means-no-live-references´
#[test]
fn missing_reservation_projection_never_means_no_live_references() {
    let fixture = Fixture::new();
    drop(fixture.create());
    fs::remove_file(fixture.0.join("reservation-pins.toml")).expect("lost protected projection");
    assert!(Journal::open(fixture.directory()).is_err());
    assert!(
        release_reservation_family(&fixture.directory(), "alpha:run").is_err(),
        "retirement cannot bless lost journal history"
    );
}

/// ´claim:loophome:reservation-admission-pins-before-exposure-and-blocks-pruning´
/// ´test:unit:reservation-admission-pins-before-exposure-and-blocks-pruning´
#[test]
fn reservation_admission_pins_before_exposure_and_blocks_pruning() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let record = record(&first());
    journal.reserve(first()).expect("instant");
    journal.accept(&record).expect("accept");
    complete(&mut journal, &record);
    let root = fixture.directory();
    let _binding = bind_reservation(&root, "alpha:run", "step", &first(), |record| {
        Ok(record.digest.clone())
    })
    .expect("verified pin");
    assert_eq!(journal.prune(&later(), &Pins::default()).expect("prune"), 0);
    assert!(journal.record(&first()).is_ok());
    drop(journal);
    let mut journal = Journal::open(fixture.directory()).expect("pin survives restart");
    assert_eq!(
        journal
            .prune(&later(), &Pins::default())
            .expect("restart prune"),
        0
    );
    assert!(
        bind_reservation::<()>(&root, "alpha:run", "another", &first(), |_| Err(
            MailError::Invalid("forged")
        ))
        .is_err()
    );
    drop(journal);
    let admission = reservation_admission(&root).expect("admission");
    let directory = fixture.directory();
    let waiter = std::thread::spawn(move || {
        let mut journal = Journal::open(directory).expect("open waits for admission");
        journal.prune(&later(), &Pins::default())
    });
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!waiter.is_finished(), "service waits instead of failing");
    drop(admission);
    assert_eq!(
        waiter
            .join()
            .expect("waiter")
            .expect("prune after admission"),
        0
    );
    let mut journal = fixture.open();
    release_reservation_family(&root, "alpha:run").expect("release after reservation retired");
    assert_eq!(journal.prune(&later(), &Pins::default()).expect("prune"), 1);
}

/// ´claim:loophome:reservation-verification-is-read-only´
/// ´test:unit:reservation-verification-is-read-only´
#[test]
fn reservation_verification_is_read_only() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let record = record(&first());
    journal.reserve(first()).expect("reserve");
    journal.accept(&record).expect("accept");
    complete(&mut journal, &record);
    let root = fixture.directory();
    bind_reservation(&root, "alpha:run", "review", &first(), |_| Ok(())).expect("bind");
    let path = fixture.0.join("reservation-pins.toml");
    let bytes = fs::read(&path).expect("bytes");
    let metadata = fs::metadata(&path).expect("metadata");
    verify_reservation(&root, "alpha:run", "review", &first(), |_| Ok(())).expect("verify");
    assert_eq!(bytes, fs::read(&path).expect("unchanged bytes"));
    assert_eq!(
        metadata.modified().expect("mtime"),
        fs::metadata(&path)
            .expect("metadata")
            .modified()
            .expect("mtime")
    );
    assert_eq!(metadata.ino(), fs::metadata(&path).expect("metadata").ino());
    assert!(verify_reservation(&root, "alpha:run", "missing", &first(), |_| Ok(())).is_err());
    assert_eq!(bytes, fs::read(&path).expect("refusal leaves bytes"));
}

/// ´claim:loophome:interrupted-binding-retries-the-same-pin-and-refuses-a-changed-delivery´
/// ´test:unit:interrupted-binding-retries-the-same-pin-and-refuses-a-changed-delivery´
#[test]
fn interrupted_binding_retries_the_same_pin_and_refuses_a_changed_delivery() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let second = instant("2026-01-01T00:00:00.001Z");
    for time in [first(), second.clone()] {
        let record = record(&time);
        journal.reserve(time).expect("reserve");
        journal.accept(&record).expect("accept");
        complete(&mut journal, &record);
    }
    let root = fixture.directory();
    for _ in 0..2 {
        bind_reservation(&root, "alpha:run", "steering:review", &first(), |_| Ok(()))
            .expect("pin then interrupted binding, retry");
    }
    assert!(
        bind_reservation(&root, "alpha:run", "steering:review", &second, |_| Ok(()))
            .expect_err("changed instant")
            .to_string()
            .starts_with("invalid-directory: reservation delivery changed")
    );
    let pins = Pins {
        reservations: BTreeSet::from([second]),
        ..Pins::default()
    };
    assert_eq!(journal.prune(&later(), &pins).expect("both pinned"), 0);
    release_reservation_family(&root, "alpha:run").expect("retired family");
    assert_eq!(
        journal
            .prune(&later(), &pins)
            .expect("only unreferenced first"),
        1
    );
}

/// ´claim:loophome:reservation-projection-bound-preserves-existing-bindings´
/// ´test:unit:reservation-projection-bound-preserves-existing-bindings´
#[test]
fn reservation_projection_bound_preserves_existing_bindings() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let record = record(&first());
    journal.reserve(first()).expect("reserve");
    journal.accept(&record).expect("accept");
    complete(&mut journal, &record);
    let root = fixture.directory();
    bind_reservation(&root, "alpha:run", "review", &first(), |_| Ok(())).expect("first pin");
    let mut pins: ReservationPins =
        store::read(&root, "reservation-pins.toml", RESERVATION_PINS_MAX_BYTES).expect("pins");
    let initial_size = store::encode(&pins).expect("encode").len();
    let key = |index: usize| {
        format!(
            "{}:{}",
            digest(b"filler"),
            digest(index.to_string().as_bytes())
        )
    };
    pins.deliveries.insert(key(0), first());
    let entry_size = store::encode(&pins).expect("encode").len() - initial_size;
    let fillers =
        (usize::try_from(RESERVATION_PINS_MAX_BYTES).expect("size") - initial_size) / entry_size;
    for index in 1..fillers {
        pins.deliveries.insert(key(index), first());
    }
    let size = store::encode(&pins).expect("encode").len() as u64;
    assert!(
        size <= RESERVATION_PINS_MAX_BYTES && size + entry_size as u64 > RESERVATION_PINS_MAX_BYTES
    );
    store::write(&root, &root, "reservation-pins.toml", &pins, true).expect("full projection");
    assert!(matches!(
        bind_reservation(&root, "alpha:run", "new", &first(), |_| Ok(())),
        Err(MailError::Capacity)
    ));
    bind_reservation(&root, "alpha:run", "review", &first(), |_| Ok(()))
        .expect("existing binding fits");
    assert_eq!(
        journal.reservation_pins().expect("large projection"),
        BTreeSet::from([first()])
    );
}

/// # Panics
/// Panics if a private fixture cannot be pinned and validated under the live UID map.
fn reservation_anchor(path: &std::path::Path) -> crate::anchor::Anchor {
    use crate::anchor::{
        HostVerifier, Kind, Manifest, ModePolicy, Owner, Policy, Receiver, Requirement, Transport,
    };
    let policy = Policy {
        kind: Kind::Directory,
        owner: Owner::Mapped(nix::unistd::geteuid().as_raw()),
        mode: ModePolicy::Exact(0o700),
    };
    let pin = HostVerifier::current()
        .expect("host verifier")
        .pin(path, "journal-storage", 0, policy)
        .expect("journal pin");
    let manifest = Manifest {
        version: 1,
        transport: Transport::Rights,
        operation: "mail-binding".into(),
        loop_name: "alpha".into(),
        records: vec![pin.record()],
    };
    Receiver::current()
        .expect("receiver")
        .validate(
            &manifest,
            vec![pin.into_fd()],
            "mail-binding",
            "alpha",
            Transport::Rights,
            &[Requirement {
                purpose: "journal-storage".into(),
                policy,
                alias_group: None,
            }],
        )
        .expect("validated journal")
        .pop()
        .expect("journal capability")
}

#[derive(Debug, PartialEq, Eq)]
struct ReservationState {
    entries: Vec<std::ffi::OsString>,
    inode: u64,
    mode: u32,
    modified: (i64, i64),
    changed: (i64, i64),
    directory_modified: (i64, i64),
}

/// # Panics
/// Panics if the retained projection or directory cannot be inspected.
fn reservation_state(root: &std::path::Path) -> ReservationState {
    let mut entries = fs::read_dir(root)
        .expect("journal entries")
        .map(|entry| entry.expect("journal entry").file_name())
        .collect::<Vec<_>>();
    entries.sort();
    let pin = fs::metadata(root.join("reservation-pins.toml")).expect("pin metadata");
    let directory = fs::metadata(root).expect("journal metadata");
    ReservationState {
        entries,
        inode: pin.ino(),
        mode: pin.mode(),
        modified: (pin.mtime(), pin.mtime_nsec()),
        changed: (pin.ctime(), pin.ctime_nsec()),
        directory_modified: (directory.mtime(), directory.mtime_nsec()),
    }
}

/// # Panics
/// Panics if binding follows a replacement path or verification changes durable state.
/// ´claim:loophome:journal-reservation-binding-retains-custody´
/// ´test:unit:journal-reservation-binding-retains-custody´
#[test]
fn journal_reservation_binding_retains_custody() {
    let fixture = Fixture::new();
    let path = fixture.0.join("journal");
    fs::create_dir(&path).expect("journal directory");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).expect("mode");
    let mut journal = Journal::create(File::open(&path).expect("root")).expect("journal");
    let record = record(&first());
    journal.reserve(first()).expect("reserve");
    journal.accept(&record).expect("accept");
    complete(&mut journal, &record);
    let anchor = reservation_anchor(&path);
    let retained = fixture.0.join("retained");
    fs::rename(&path, &retained).expect("retain journal");
    fs::create_dir(&path).expect("replacement");
    fs::write(path.join("checkpoint.toml"), b"not a journal").expect("replacement sentinel");
    let value = bind_reservation_beneath(&anchor, "alpha:run", "step", &first(), |record| {
        Ok(record.digest.clone())
    })
    .expect("bind through received journal while the service writer remains open");
    assert_eq!(value, record.digest);
    let pins = retained.join("reservation-pins.toml");
    let before = fs::read(&pins).expect("pins");
    File::open(&retained)
        .expect("retained directory")
        .set_times(std::fs::FileTimes::new().set_modified(std::time::SystemTime::UNIX_EPOCH))
        .expect("old directory timestamp distinguishes transient writes");
    let state = reservation_state(&retained);
    verify_reservation_beneath(&anchor, "alpha:run", "step", &first(), |_| Ok(()))
        .expect("verify received journal");
    assert_eq!(fs::read(&pins).expect("unchanged pins"), before);
    assert_eq!(reservation_state(&retained), state);
    assert!(!path.join("reservation-pins.toml").exists());
    assert_eq!(
        fs::read(path.join("checkpoint.toml")).expect("sentinel"),
        b"not a journal"
    );
    assert_eq!(
        journal
            .prune(&later(), &Pins::default())
            .expect("pinned history"),
        0
    );
    fs::remove_file(&pins).expect("remove pin projection");
    assert!(!pins.exists());
    let missing = verify_reservation_beneath(&anchor, "alpha:run", "step", &first(), |_| Ok(()))
        .expect_err("missing projection");
    let absent = Some(nix::errno::Errno::ENOENT as i32);
    assert!(
        matches!(missing, MailError::Io(ref error) if error.raw_os_error() == absent),
        "{missing}"
    );
    assert!(
        !pins.exists(),
        "verification does not recreate the projection"
    );
    fs::write(&pins, &before).expect("restore projection");
    fs::set_permissions(&pins, fs::Permissions::from_mode(0o600)).expect("projection mode");
    verify_reservation_beneath(&anchor, "alpha:run", "step", &first(), |_| Ok(()))
        .expect("restored projection verifies");
    fs::set_permissions(&retained, fs::Permissions::from_mode(0o750)).expect("widen root");
    for verify_only in [false, true] {
        let callback = |_: &Record| -> Result<()> { panic!("unsafe root reached verification") };
        let error = if verify_only {
            verify_reservation_beneath(&anchor, "alpha:run", "step", &first(), callback)
        } else {
            bind_reservation_beneath(&anchor, "alpha:run", "step", &first(), callback)
        }
        .expect_err("changed journal mode refused");
        assert!(
            matches!(error, MailError::Entry(ref detail) if detail.contains("anchor-mode")
            && detail.contains("purpose=journal-storage")),
            "{error}"
        );
    }
    fs::set_permissions(&retained, fs::Permissions::from_mode(0o700)).expect("restore mode");
}

/// ´claim:loophome:reply-designation-query-retains-custody´
/// ´test:unit:journal-reply-designation-query-retains-custody´
#[test]
#[allow(clippy::too_many_lines)] // One fixture exercises all query custody boundaries.
fn journal_reply_designation_query_retains_custody() {
    let fixture = Fixture::new();
    let path = fixture.0.join("journal");
    fs::create_dir(&path).expect("journal directory");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o700)).expect("mode");
    let mut journal = Journal::create(File::open(&path).expect("root")).expect("journal");
    let outgoing = "beta.final-0123456789abcdef0123456789abcdef.letter";
    for (time, sender, name, completed) in [
        ("2026-01-01T00:00:00.000Z", "alpha+w", outgoing, true),
        ("2026-01-01T00:00:00.001Z", "alpha+w", outgoing, false),
        ("2026-01-01T00:00:00.002Z", "alpha+other", outgoing, true),
        (
            "2026-01-01T00:00:00.003Z",
            "alpha+w",
            "beta.progress.letter",
            true,
        ),
        ("2026-01-01T00:00:00.004Z", "alpha+w", outgoing, false),
    ] {
        let instant = instant(time);
        let mut item = record(&instant);
        item.sender = sender.into();
        item.recipient = "beta".into();
        item.outgoing = name.into();
        item.sent_name = format!("beta.{instant}.letter");
        item.inbox_name = format!("{sender}.{instant}.letter");
        journal.reserve(instant).expect("reserve");
        journal.accept(&item).expect("accept");
        if time == "2026-01-01T00:00:00.004Z" {
            journal
                .discard(&item.delivery, &present(&item), "restore original outbox")
                .expect("discard same-name record");
        }
        if completed {
            journal
                .advance(
                    &item.delivery,
                    Phase::Sent,
                    &present(&item),
                    item.delivery.clone(),
                )
                .expect("sent");
            journal
                .advance(
                    &item.delivery,
                    Phase::Inbox,
                    &Witness::Absent,
                    item.delivery.clone(),
                )
                .expect("inbox");
            journal
                .advance(
                    &item.delivery,
                    Phase::Complete,
                    &Witness::Absent,
                    item.delivery.clone(),
                )
                .expect("complete");
        }
    }
    let anchor = reservation_anchor(&path);
    let before = reservation_state(&path);
    let found = reply_designation_deliveries_beneath(&anchor, "alpha+w", "beta", outgoing)
        .expect("query exact name");
    assert_eq!(
        found,
        vec![
            (first(), Phase::Complete),
            (instant("2026-01-01T00:00:00.001Z"), Phase::Accepted)
        ]
    );
    assert_eq!(
        reservation_state(&path),
        before,
        "query writes no journal state"
    );
    assert_eq!(
        reply_designation_deliveries_beneath(&anchor, "alpha+w", "beta", "beta.other.letter")
            .expect("other name"),
        Vec::new()
    );
    let invalid =
        reply_designation_deliveries_beneath(&anchor, "alpha+w", "beta", "alpha.other.letter")
            .expect_err("recipient mismatch");
    assert!(invalid.to_string().contains("outgoing recipient"));
    let retained = fixture.0.join("retained");
    fs::rename(&path, &retained).expect("retain journal");
    fs::create_dir(&path).expect("replacement");
    fs::write(path.join("checkpoint.toml"), b"not a journal").expect("replacement sentinel");
    assert_eq!(
        reply_designation_deliveries_beneath(&anchor, "alpha+w", "beta", outgoing)
            .expect("held anchor follows retained journal"),
        found
    );
    for ordinal in 5..260 {
        let time = instant(&format!("2026-01-01T00:00:01.{ordinal:03}Z"));
        let mut item = record(&time);
        item.sender = "alpha+w".into();
        item.recipient = "beta".into();
        item.outgoing = outgoing.into();
        item.sent_name = format!("beta.{time}.letter");
        item.inbox_name = format!("alpha+w.{time}.letter");
        journal.reserve(time).expect("reserve matching record");
        journal.accept(&item).expect("accept matching record");
    }
    let overflow = reply_designation_deliveries_beneath(&anchor, "alpha+w", "beta", outgoing)
        .expect_err("257 matches refuse without a partial result");
    assert!(
        overflow.to_string().contains("query bound exceeded"),
        "{overflow}"
    );
    fs::write(
        retained.join("deliveries/2026-01-01T00:00:00.000Z.toml"),
        b"corrupt record",
    )
    .expect("corrupt retained record");
    reply_designation_deliveries_beneath(&anchor, "alpha+w", "beta", "beta.other.letter")
        .expect_err("corrupt record refuses");
}

/// ´claim:loophome:journal-running-bytes-follow-writes-and-compaction´
/// ´test:unit:journal-running-bytes-follow-writes-and-compaction´
#[test]
fn journal_running_bytes_follow_writes_and_compaction() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    store::SIZE_SCANS.with(|count| count.set(0));
    let item = accept(&mut journal);
    complete(&mut journal, &item);
    journal.capacity(0).expect("capacity");
    assert_eq!(
        store::SIZE_SCANS.with(std::cell::Cell::get),
        0,
        "writes and admission do not census retained history"
    );
    assert_eq!(
        journal.journal_bytes().expect("running bytes"),
        store::size(&journal.root).expect("independent census")
    );
    journal.prune(&later(), &Pins::default()).expect("compact");
    assert_eq!(
        journal.journal_bytes().expect("after deletion"),
        store::size(&journal.root).expect("independent census")
    );
    drop(journal);
    let journal = fixture.open();
    assert_eq!(
        journal.journal_bytes().expect("restart"),
        store::size(&journal.root).expect("independent census")
    );
}

/// ´claim:loophome:journal-running-bytes-count-interrupted-replacements´
/// ´test:unit:journal-running-bytes-count-interrupted-replacements´
#[test]
fn journal_running_bytes_count_interrupted_replacements() {
    for boundary in 1..=4 {
        let fixture = Fixture::new();
        let mut journal = fixture.create();
        let item = accept(&mut journal);
        store::INTERRUPT.with(|selected| selected.set(boundary));
        assert!(
            journal
                .discard(&first(), &present(&item), "restore source")
                .is_err()
        );
        assert_eq!(
            journal.journal_bytes().expect("account even on error"),
            store::size(&journal.root).expect("committed and scratch bytes")
        );
        drop(journal);
        let journal = fixture.open();
        assert_eq!(
            journal.journal_bytes().expect("after recovery"),
            store::size(&journal.root).expect("cleaned census")
        );
    }
}

/// ´claim:loophome:journal-running-bytes-observe-external-reservations-under-lock´
/// ´test:unit:journal-running-bytes-observe-external-reservations-under-lock´
#[test]
fn journal_running_bytes_observe_external_reservations_under_lock() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    accept(&mut journal);
    let admission = journal.usage.admit(&journal.root).expect("hold exclusion");
    assert!(
        Flock::lock(
            store::open(&journal.root, ".", true).expect("independent description"),
            FlockArg::LockExclusiveNonblock
        )
        .is_err()
    );
    journal.capacity(0).expect("nested writer accounting");
    drop(admission);
    for add in [true, false] {
        let admission = reservation_admission(&journal.root).expect("outside writer lock");
        let mut pins = journal.read_reservation_pins().expect("pins");
        if add {
            pins.deliveries
                .insert("synthetic:reservation".into(), first());
        } else {
            pins.deliveries.clear();
        }
        store::write(
            &journal.root,
            &journal.root,
            "reservation-pins.toml",
            &pins,
            true,
        )
        .expect("outside reservation writer");
        drop(admission);
        store::SIZE_SCANS.with(|count| count.set(0));
        let accounted = journal.journal_bytes().expect("outside delta");
        assert_eq!(store::SIZE_SCANS.with(std::cell::Cell::get), 0);
        assert_eq!(
            accounted,
            store::size(&journal.root).expect("independent census")
        );
    }
}

/// ´claim:loophome:journal-preparation-index-follows-durable-lifecycle´
/// ´test:unit:journal-preparation-index-follows-durable-lifecycle´
#[test]
fn journal_preparation_index_follows_durable_lifecycle() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let mut item = record(&journal.reserve(first()).expect("reserve"));
    item.recipient_temporary.path = "/fixture/.mail-staging/payload-999999".into();
    journal.accept(&item).expect("accept");
    RECORD_SCANS.with(|count| count.set(0));
    assert!(
        journal
            .preparation_pending(&item.sender, &item.outgoing)
            .expect("pending")
    );
    assert!(
        journal
            .temporary_reserved(std::path::Path::new(&item.recipient_temporary.path))
            .expect("reserved")
    );
    assert_eq!(
        journal.preparation_serial().expect("constant-time cursor"),
        1_000_000
    );
    complete(&mut journal, &item);
    assert!(
        !journal
            .preparation_pending(&item.sender, &item.outgoing)
            .expect("terminal")
    );
    assert!(
        journal
            .temporary_reserved(std::path::Path::new(&item.recipient_temporary.path))
            .expect("retained")
    );
    assert_eq!(
        RECORD_SCANS.with(std::cell::Cell::get),
        0,
        "ordinary queries and transitions never read history"
    );
    drop(journal);
    let mut journal = fixture.open();
    assert!(
        !journal
            .preparation_pending(&item.sender, &item.outgoing)
            .expect("rebuilt terminal")
    );
    assert_eq!(
        journal.preparation_serial().expect("rebuilt cursor"),
        1_000_000
    );
    assert_eq!(journal.prune(&later(), &Pins::default()).expect("prune"), 1);
    assert!(
        !journal
            .temporary_reserved(std::path::Path::new(&item.recipient_temporary.path))
            .expect("removed")
    );
}

/// ´claim:loophome:journal-preparation-index-invalidates-on-interrupted-write´
/// ´test:unit:journal-preparation-index-invalidates-on-interrupted-write´
#[test]
fn journal_preparation_index_invalidates_on_interrupted_write() {
    for boundary in 1..=4 {
        let fixture = Fixture::new();
        let mut journal = fixture.create();
        let item = accept(&mut journal);
        journal
            .discard(&first(), &present(&item), "restore source")
            .expect("discard");
        store::INTERRUPT.with(|selected| selected.set(boundary));
        assert!(journal.finish_discard(&first(), first()).is_err());
        let result = journal.preparation_pending(&item.sender, &item.outgoing);
        if boundary < 3 {
            assert!(result.is_err(), "unresolved scratch refuses a rebuild");
        } else {
            assert!(
                !result.expect("terminal rename is visible"),
                "failed sync cannot leave a stale pending index"
            );
        }
        drop(journal);
        let journal = fixture.open();
        assert_eq!(
            journal
                .preparation_pending(&item.sender, &item.outgoing)
                .expect("recovered index"),
            journal
                .record(&first())
                .expect("durable state")
                .completed
                .is_none()
        );
    }
}

/// ´claim:loophome:journal-preparation-index-retains-shared-paths´
/// ´test:unit:journal-preparation-index-retains-shared-paths´
#[test]
fn journal_preparation_index_retains_shared_paths() {
    let fixture = Fixture::new();
    let mut journal = fixture.create();
    let old = accept(&mut journal);
    complete(&mut journal, &old);
    let newer = record(
        &journal
            .reserve(instant("2026-01-01T00:00:00.001Z"))
            .expect("later reservation"),
    );
    journal.accept(&newer).expect("second accepted record");
    assert_eq!(
        journal
            .prune(&later(), &Pins::default())
            .expect("prune old"),
        1
    );
    assert!(
        journal
            .temporary_reserved(std::path::Path::new(&newer.recipient_temporary.path))
            .expect("remaining reference")
    );
    assert!(
        journal
            .preparation_pending(&newer.sender, &newer.outgoing)
            .expect("remaining incomplete source")
    );
    complete(&mut journal, &newer);
    assert_eq!(
        journal
            .prune(&instant("2026-03-10T00:00:00.000Z"), &Pins::default())
            .expect("prune second"),
        1
    );
    assert!(
        !journal
            .temporary_reserved(std::path::Path::new(&newer.recipient_temporary.path))
            .expect("last reference removed")
    );
}
