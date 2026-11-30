use super::super::HostAddressDomain;
use super::*;
use std::fs;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);
const DURABLE: Durability = Durability {
    crash_consistent_rename: true,
    durable_sync: true,
};
struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "mail-publication-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).expect("fixture root");
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("private fixture");
        Self { root }
    }
    fn endpoint(&self, name: &str, group: u32) -> Endpoint {
        let address = Address::parse(name).expect("fixture address");
        let mailbox = self.root.join(address.relative_mailbox());
        fs::create_dir_all(&mailbox).expect("mailbox");
        for (path, mode) in [
            (mailbox.clone(), 0o750),
            (mailbox.join("inbox"), 0o770),
            (mailbox.join("sent"), 0o770),
            (mailbox.join("outbox"), 0o700),
            (mailbox.join("read"), 0o700),
            (mailbox.join("draft"), 0o700),
        ] {
            if path != mailbox {
                fs::create_dir(&path).expect("folder");
            }
            let directory = File::open(&path).expect("directory");
            fchown(&directory, None, Some(Gid::from_raw(group)))
                .expect("fixture actor group is mapped to test account");
            fchmod(&directory, Mode::from_bits_truncate(mode)).expect("directory mode");
        }
        let staging = mailbox
            .parent()
            .expect("actor parent")
            .join(".mail-staging");
        fs::create_dir(&staging).expect("staging");
        fs::set_permissions(&staging, fs::Permissions::from_mode(0o700)).expect("private staging");
        Endpoint::open(&self.root, address, group, DURABLE)
            .expect("provisioned publication endpoint")
    }
    fn journal(&self) -> Journal {
        let root = self.root.join(".mail-service");
        fs::create_dir(&root).expect("journal");
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("private journal");
        Journal::create(File::open(root).expect("journal root")).expect("create journal")
    }
    fn reopen(&self) -> Journal {
        Journal::open(File::open(self.root.join(".mail-service")).expect("journal root"))
            .expect("recover journal")
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        STOP.with(|stop| stop.set(None));
        OBSERVE.with(|observer| *observer.borrow_mut() = None);
        fs::remove_dir_all(&self.root).expect("remove fixture-owned tree");
    }
}
fn now() -> Instant {
    Instant::parse("2026-01-01T00:00:00.001Z").expect("fixture instant")
}
fn group() -> u32 {
    nix::unistd::getegid().as_raw()
}
fn other_group() -> u32 {
    nix::unistd::getgroups()
        .expect("fixture groups")
        .into_iter()
        .map(Gid::as_raw)
        .find(|gid| *gid != group())
        .expect("publication copy fixture requires a second mapped supplementary group")
}
fn source(sender: &Endpoint, recipient: &Endpoint, bytes: &[u8]) -> String {
    let outgoing = format!("{}.01.letter", recipient.address);
    fs::write(sender.staging_path.join(&outgoing), bytes).expect("claimed source fixture");
    outgoing
}
fn accepted(
    journal: &mut Journal,
    sender: &Endpoint,
    recipient: &Endpoint,
    outgoing: &str,
) -> Record {
    journal
        .capacity(staging_bytes(&[sender, recipient]).expect("aggregate staging"))
        .expect("reserve full copies");
    prepare(journal, sender, recipient, outgoing)
        .expect("synced snapshots")
        .accept(
            journal,
            now(),
            digest(b"registry"),
            vec![digest(b"configuration")],
        )
        .expect("durable acceptance")
}
fn read(endpoint: &Endpoint, folder: &str, name: &str) -> Vec<u8> {
    fs::read(endpoint.mailbox_path.join(folder).join(name)).expect("published bytes")
}

#[derive(Debug)]
struct RefusingSubmission;

impl AddressDomain for RefusingSubmission {
    fn address(&self, value: &str) -> std::result::Result<(), super::super::NameError> {
        HostAddressDomain.address(value)
    }

    fn submission(
        &self,
        _: &str,
    ) -> std::result::Result<super::super::names::Submission, super::super::NameError> {
        Err(super::super::NameError::Host)
    }

    fn delivery_name(
        &self,
        address: &str,
        instant: &Instant,
    ) -> std::result::Result<String, super::super::NameError> {
        HostAddressDomain.delivery_name(address, instant)
    }
}

/// A claimed source is parsed by the journal's selected domain before preparation.
/// ´claim:loophome:publication-uses-selected-address-domain´
/// ´test:unit:mail-publication-uses-selected-address-domain´
#[test]
fn mail_publication_uses_selected_address_domain() {
    let fixture = Fixture::new();
    let endpoint = fixture.endpoint("alpha", group());
    let root = fixture.root.join(".mail-service");
    fs::create_dir(&root).expect("journal directory");
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).expect("private journal");
    let journal = Journal::create_in(
        File::open(root).expect("journal root"),
        std::sync::Arc::new(RefusingSubmission),
    )
    .expect("selected domain journal");
    let outgoing = source(&endpoint, &endpoint, b"body");
    assert!(matches!(
        prepare(&journal, &endpoint, &endpoint, &outgoing),
        Err(MailError::Invalid("invalid-name"))
    ));
    assert!(
        !journal
            .preparation_pending("alpha", &outgoing)
            .expect("no intent")
    );
}

/// ´claim:loophome:mail-publication-links-only-readable-shared-inodes´
/// ´test:unit:mail-publication-links-only-readable-shared-inodes´
#[test]
fn mail_publication_links_only_readable_shared_inodes() {
    for bytes in [
        Vec::new(),
        vec![0, 255, 10],
        vec![42; usize::try_from(MAX_LETTER_BYTES).expect("fixture size")],
    ] {
        let fixture = Fixture::new();
        let endpoint = fixture.endpoint("0-loop", group());
        let mut journal = fixture.journal();
        let outgoing = source(&endpoint, &endpoint, &bytes);
        let record = accepted(&mut journal, &endpoint, &endpoint, &outgoing);
        assert!(record.sender_temporary.is_none());
        assert_eq!(
            staging_bytes(&[&endpoint, &endpoint]).expect("aliases count once"),
            bytes.len() as u64 * 2
        );
        publish(&mut journal, &endpoint, &endpoint, &record.delivery).expect("publish");
        assert_eq!(read(&endpoint, "inbox", &record.inbox_name), bytes);
        assert_eq!(read(&endpoint, "sent", &record.sent_name), bytes);
        let inbox = fs::metadata(endpoint.mailbox_path.join("inbox").join(&record.inbox_name))
            .expect("inbox identity");
        let sent = fs::metadata(endpoint.mailbox_path.join("sent").join(&record.sent_name))
            .expect("sent identity");
        assert_eq!(identity(&inbox), identity(&sent));
        assert_eq!(inbox.mode() & 0o777, 0o640);
        cleanup_source_in(
            &HostAddressDomain,
            &endpoint,
            &endpoint,
            &journal.record(&record.delivery).expect("phase"),
        )
        .expect("source cleanup");
        journal
            .advance(&record.delivery, Phase::Complete, &Witness::Absent, now())
            .expect("complete after sidecar cleanup");
        assert_eq!(
            staging_bytes(&[&endpoint]).expect("no temporary payloads"),
            0
        );
    }
}

struct DistinctReadCustody<'a>(&'a Endpoint);

impl PublicationEndpoint for DistinctReadCustody<'_> {
    fn key(&self) -> String {
        self.0.key()
    }
    fn read_custody_id(&self) -> String {
        "fixture-distinct-readers".to_owned()
    }
    fn staging_path(&self) -> &Path {
        self.0.staging_path()
    }
    fn inbox(&self) -> &File {
        self.0.inbox()
    }
    fn sent(&self) -> &File {
        self.0.sent()
    }
    fn outbox(&self) -> &File {
        self.0.outbox()
    }
    fn staging(&self) -> &File {
        self.0.staging()
    }
    fn fresh(&self) -> Result<()> {
        self.0.fresh()
    }
    fn grant_payload(&self, file: &File) -> Result<()> {
        self.0.grant_payload(file)
    }
    fn payload_access(&self, file: &File, info: &Metadata) -> Result<bool> {
        self.0.payload_access(file, info)
    }
    fn owns_unpublished(&self, file: &File) -> Result<bool> {
        self.0.owns_unpublished(file)
    }
}

/// Different declared readers force separate payloads even when host groups match.
/// ´claim:loophome:mail-publication-copies-for-distinct-custody-ids´
/// ´test:unit:mail-publication-copies-with-one-available-group´
#[test]
fn mail_publication_copies_with_one_available_group() {
    let fixture = Fixture::new();
    let sender = fixture.endpoint("alpha", group());
    let recipient = fixture.endpoint("beta", group());
    let recipient_custody = DistinctReadCustody(&recipient);
    let mut journal = fixture.journal();
    let outgoing = source(&sender, &recipient, b"copy-path");
    let record = prepare(&journal, &sender, &recipient_custody, &outgoing)
        .expect("prepare separate payloads")
        .accept(
            &mut journal,
            now(),
            digest(b"registry"),
            vec![digest(b"configuration")],
        )
        .expect("accept separate payloads");
    assert!(record.sender_temporary.is_some());
    publish(&mut journal, &sender, &recipient_custody, &record.delivery)
        .expect("publish separate payloads");
    let sent = fs::metadata(sender.mailbox_path.join("sent").join(&record.sent_name))
        .expect("sent payload");
    let inbox = fs::metadata(
        recipient
            .mailbox_path
            .join("inbox")
            .join(&record.inbox_name),
    )
    .expect("inbox payload");
    assert_ne!(identity(&sent), identity(&inbox));
    assert_eq!(read(&sender, "sent", &record.sent_name), b"copy-path");
    assert_eq!(read(&recipient, "inbox", &record.inbox_name), b"copy-path");
    publish(&mut journal, &sender, &recipient_custody, &record.delivery)
        .expect("recovery does not redeliver");
}

/// ´claim:loophome:mail-publication-copies-for-distinct-actor-read-groups´
/// ´test:unit:mail-publication-copies-for-distinct-actor-read-groups´
#[test]
fn mail_publication_copies_for_distinct_actor_read_groups() {
    let fixture = Fixture::new();
    let sender = fixture.endpoint("alpha", group());
    let recipient = fixture.endpoint("beta+worker", other_group());
    let mut journal = fixture.journal();
    let bytes = b"\0\xffopaque\n";
    let outgoing = source(&sender, &recipient, bytes);
    let record = accepted(&mut journal, &sender, &recipient, &outgoing);
    assert!(record.sender_temporary.is_some());
    assert_eq!(
        staging_bytes(&[&sender, &recipient]).expect("three independent copies"),
        bytes.len() as u64 * 3
    );
    publish(&mut journal, &sender, &recipient, &record.delivery).expect("copy path");
    let sent = fs::metadata(sender.mailbox_path.join("sent").join(&record.sent_name))
        .expect("sender copy");
    let inbox = fs::metadata(
        recipient
            .mailbox_path
            .join("inbox")
            .join(&record.inbox_name),
    )
    .expect("inbox");
    assert_ne!(identity(&sent), identity(&inbox));
    assert_eq!(sent.gid(), sender.group);
    assert_eq!(inbox.gid(), recipient.group);
    assert_eq!(sent.mode() & 0o777, 0o640);
    assert_eq!(inbox.mode() & 0o777, 0o640);
    assert_eq!(read(&sender, "sent", &record.sent_name), bytes);
    assert_eq!(read(&recipient, "inbox", &record.inbox_name), bytes);
}

/// ´claim:loophome:mail-publication-recovers-every-durable-boundary-without-redelivery´
/// ´test:unit:mail-publication-recovers-every-durable-boundary-without-redelivery´
#[test]
fn mail_publication_recovers_every_durable_boundary_without_redelivery() {
    for copy in [false, true] {
        for stop in 5..=10 {
            let fixture = Fixture::new();
            let sender = fixture.endpoint("alpha", group());
            let recipient = copy.then(|| fixture.endpoint("beta", other_group()));
            let receiver = recipient.as_ref().unwrap_or(&sender);
            let mut journal = fixture.journal();
            let outgoing = source(&sender, receiver, b"exact\0bytes");
            let record = accepted(&mut journal, &sender, receiver, &outgoing);
            let inbox = receiver.mailbox_path.join("inbox").join(&record.inbox_name);
            let history = receiver.mailbox_path.join("read/history");
            let moved = history.clone();
            OBSERVE.with(|observer| {
                *observer.borrow_mut() = Some(Box::new(move |point| {
                    if point == 8 {
                        fs::rename(&inbox, &moved).expect("actor moves inbox before phase update");
                    }
                }));
            });
            STOP.with(|selected| selected.set(Some(stop)));
            assert!(publish(&mut journal, &sender, receiver, &record.delivery).is_err());
            OBSERVE.with(|observer| *observer.borrow_mut() = None);
            drop(journal);
            let mut journal = fixture.reopen();
            publish(&mut journal, &sender, receiver, &record.delivery).expect("resume publication");
            if stop >= 8 {
                assert_eq!(fs::read(&history).expect("read history"), b"exact\0bytes");
                assert!(
                    !receiver
                        .mailbox_path
                        .join("inbox")
                        .join(&record.inbox_name)
                        .exists(),
                    "missing temporary proves rename, not redelivery"
                );
            } else {
                assert_eq!(read(receiver, "inbox", &record.inbox_name), b"exact\0bytes");
            }
            assert_eq!(
                journal.record(&record.delivery).expect("phase").phase,
                Phase::Inbox
            );
        }
    }
}

/// ´claim:loophome:mail-publication-refuses-collisions-and-changed-witnesses´
/// ´test:unit:mail-publication-refuses-collisions-and-changed-witnesses´
#[test]
fn mail_publication_refuses_collisions_and_changed_witnesses() {
    for folder in ["sent", "inbox"] {
        let fixture = Fixture::new();
        let endpoint = fixture.endpoint("alpha", group());
        let mut journal = fixture.journal();
        let outgoing = source(&endpoint, &endpoint, b"body");
        let record = accepted(&mut journal, &endpoint, &endpoint, &outgoing);
        let name = if folder == "sent" {
            &record.sent_name
        } else {
            &record.inbox_name
        };
        let collision = endpoint.mailbox_path.join(folder).join(name);
        fs::write(&collision, b"actor entry").expect("collision fixture");
        assert!(publish(&mut journal, &endpoint, &endpoint, &record.delivery).is_err());
        assert_eq!(
            fs::read(&collision).expect("collision retained"),
            b"actor entry"
        );
        assert!(matches!(
            endpoint.witness(&record).expect("witness retained"),
            Witness::Present { .. }
        ));
    }
    let fixture = Fixture::new();
    let endpoint = fixture.endpoint("alpha", group());
    let mut journal = fixture.journal();
    let outgoing = source(&endpoint, &endpoint, b"body");
    let record = accepted(&mut journal, &endpoint, &endpoint, &outgoing);
    fs::write(&record.recipient_temporary.path, b"evil").expect("corrupt protected fixture");
    assert_eq!(
        endpoint.witness(&record).expect("invalid witness"),
        Witness::Invalid
    );
    assert!(publish(&mut journal, &endpoint, &endpoint, &record.delivery).is_err());
    assert_eq!(
        fs::read(sender_source(&endpoint, &outgoing)).expect("source retained"),
        b"body"
    );
}
fn sender_source(endpoint: &Endpoint, outgoing: &str) -> PathBuf {
    endpoint.staging_path.join(outgoing)
}

/// ´claim:loophome:mail-discard-restores-before-removing-private-payloads´
/// ´test:unit:mail-discard-restores-before-removing-private-payloads´
#[test]
fn mail_discard_restores_before_removing_private_payloads() {
    for stop in 11..=13 {
        let fixture = Fixture::new();
        let sender = fixture.endpoint("alpha", group());
        let recipient = fixture.endpoint("beta", other_group());
        let mut journal = fixture.journal();
        let outgoing = source(&sender, &recipient, b"restore\0me");
        let record = accepted(&mut journal, &sender, &recipient, &outgoing);
        STOP.with(|selected| selected.set(Some(7)));
        assert!(publish(&mut journal, &sender, &recipient, &record.delivery).is_err());
        journal
            .discard(
                &record.delivery,
                &recipient.witness(&record).expect("present"),
                "restore original outbox without overwrite",
            )
            .expect("durable discard");
        STOP.with(|selected| selected.set(Some(stop)));
        assert!(discard(&mut journal, &sender, &recipient, &record.delivery).is_err());
        // Ordinary withdrawal after restoration cannot cause another restoration.
        fs::rename(
            sender.mailbox_path.join("outbox").join(&outgoing),
            sender.mailbox_path.join("draft/withdrawn"),
        )
        .expect("withdraw restored source");
        drop(journal);
        let mut journal = fixture.reopen();
        discard(&mut journal, &sender, &recipient, &record.delivery).expect("resume discard");
        assert_eq!(
            fs::read(sender.mailbox_path.join("draft/withdrawn")).expect("restored bytes"),
            b"restore\0me"
        );
        assert!(!sender.mailbox_path.join("outbox").join(&outgoing).exists());
        assert_eq!(
            staging_bytes(&[&sender, &recipient]).expect("no pending payloads"),
            0
        );
        assert!(
            journal
                .record(&record.delivery)
                .expect("restored")
                .completed
                .is_none()
        );
        journal
            .finish_discard(&record.delivery, now())
            .expect("service records terminal after refusal projection");
        assert!(
            journal
                .record(&record.delivery)
                .expect("terminal")
                .completed
                .is_some()
        );
    }
}

/// ´claim:loophome:mail-publication-refuses-unsafe-storage-and-source-mutation´
/// ´test:unit:mail-publication-refuses-unsafe-storage-and-source-mutation´
#[test]
fn mail_publication_refuses_unsafe_storage_and_source_mutation() {
    let fixture = Fixture::new();
    let endpoint = fixture.endpoint("alpha", group());
    let journal = fixture.journal();
    for durability in [
        Durability {
            crash_consistent_rename: false,
            durable_sync: true,
        },
        Durability {
            crash_consistent_rename: true,
            durable_sync: false,
        },
    ] {
        assert!(
            Endpoint::open(&fixture.root, endpoint.address.clone(), group(), durability).is_err()
        );
    }
    let outgoing = source(&endpoint, &endpoint, b"original");
    let path = sender_source(&endpoint, &outgoing);
    let changed = path.clone();
    OBSERVE.with(|observer| {
        *observer.borrow_mut() = Some(Box::new(move |point| {
            if point == 0 {
                fs::write(&changed, b"changed length").expect("retained writer mutation");
            }
        }));
    });
    assert!(prepare(&journal, &endpoint, &endpoint, &outgoing).is_err());
    OBSERVE.with(|observer| *observer.borrow_mut() = None);
    fs::remove_file(&path).expect("remove fixture source");
    symlink("missing", &path).expect("symlink source");
    assert!(prepare(&journal, &endpoint, &endpoint, &outgoing).is_err());
    fs::remove_file(&path).expect("remove fixture symlink");
    fs::write(
        &path,
        vec![0; usize::try_from(MAX_LETTER_BYTES).expect("fixture size") + 1],
    )
    .expect("oversize source");
    assert!(prepare(&journal, &endpoint, &endpoint, &outgoing).is_err());
    fs::write(&path, b"linked").expect("source");
    fs::hard_link(&path, endpoint.staging_path.join("extra-link")).expect("multiply linked source");
    assert!(prepare(&journal, &endpoint, &endpoint, &outgoing).is_err());
}

/// ´claim:loophome:mail-unaccepted-snapshot-cleanup-preserves-the-source´
/// ´test:unit:mail-unaccepted-snapshot-cleanup-preserves-the-source´
#[test]
fn mail_unaccepted_snapshot_cleanup_preserves_the_source() {
    for stop in 1..=4 {
        let fixture = Fixture::new();
        let endpoint = fixture.endpoint("alpha", group());
        let mut journal = fixture.journal();
        let outgoing = source(&endpoint, &endpoint, b"unpublished\0body");
        STOP.with(|selected| selected.set(Some(stop)));
        assert!(prepare(&journal, &endpoint, &endpoint, &outgoing).is_err());
        drop(journal);
        journal = fixture.reopen();
        reconcile_unpublished(&mut journal, &endpoint, &endpoint, &outgoing)
            .expect("prove restoration before deleting unaccepted payload");
        assert_eq!(read(&endpoint, "outbox", &outgoing), b"unpublished\0body");
        assert_eq!(
            staging_bytes(&[&endpoint]).expect("all orphan snapshots reaped"),
            0
        );
        assert_eq!(journal.records().expect("no delivery"), [] as [Record; 0]);
    }
}

/// ´claim:loophome:mail-unpublished-restoration-survives-withdrawal-after-rename´
/// ´test:unit:mail-unpublished-restoration-survives-withdrawal-after-rename´
#[test]
fn mail_unpublished_restoration_survives_withdrawal_after_rename() {
    for stop in 14..=16 {
        let fixture = Fixture::new();
        let endpoint = fixture.endpoint("alpha", group());
        let mut journal = fixture.journal();
        let outgoing = source(&endpoint, &endpoint, b"restore once");
        let _prepared =
            prepare(&journal, &endpoint, &endpoint, &outgoing).expect("snapshot before acceptance");
        STOP.with(|selected| selected.set(Some(stop)));
        assert!(reconcile_unpublished(&mut journal, &endpoint, &endpoint, &outgoing).is_err());
        assert!(
            journal.reserve(now()).is_err(),
            "unfinished restoration blocks admission"
        );
        if stop >= 15 {
            fs::rename(
                endpoint.mailbox_path.join("outbox").join(&outgoing),
                endpoint.mailbox_path.join("draft/withdrawn"),
            )
            .expect("ordinary withdrawal");
        }
        drop(journal);
        let mut journal = fixture.reopen();
        assert_eq!(
            pending_restoration_keys(&journal)
                .expect("startup inventory")
                .len(),
            1
        );
        reconcile_unpublished(&mut journal, &endpoint, &endpoint, &outgoing)
            .expect("finish restoration from intent witness");
        if stop >= 15 {
            assert_eq!(read(&endpoint, "draft", "withdrawn"), b"restore once");
            assert!(
                !endpoint
                    .mailbox_path
                    .join("outbox")
                    .join(&outgoing)
                    .exists()
            );
        }
        assert_eq!(staging_bytes(&[&endpoint]).expect("reaped payloads"), 0);
        assert_eq!(
            pending_restoration_keys(&journal).expect("no retained cleanup records"),
            [] as [(String, String, String); 0]
        );
        journal.reserve(now()).expect("admission resumes");
    }
}

/// ´claim:loophome:mail-uncommitted-record-reconciles-through-the-filesystem-adapter´
/// ´test:unit:mail-uncommitted-record-reconciles-through-the-filesystem-adapter´
#[test]
fn mail_uncommitted_record_reconciles_through_the_filesystem_adapter() {
    let fixture = Fixture::new();
    let endpoint = fixture.endpoint("alpha", group());
    let mut journal = fixture.journal();
    let outgoing = source(&endpoint, &endpoint, b"unaccepted snapshot");
    let prepared = prepare(&journal, &endpoint, &endpoint, &outgoing).expect("prepare");
    STOP.with(|selected| selected.set(Some(17)));
    assert!(
        prepared
            .accept(&mut journal, now(), digest(b"registry"), vec![])
            .is_err()
    );
    let record = journal
        .record(&now())
        .expect("acceptance bytes before intent cleanup");
    let deliveries = fixture.root.join(".mail-service/deliveries");
    // Model the same synced bytes immediately before the initial record rename.
    fs::rename(
        deliveries.join(format!("{}.toml", record.delivery)),
        deliveries.join(format!(".{}.toml.replace", record.delivery)),
    )
    .expect("pre-acceptance crash state");
    drop(journal);
    let mut journal = fixture.reopen();
    assert_eq!(journal.uncommitted().len(), 1);
    reconcile_unpublished(&mut journal, &endpoint, &endpoint, &outgoing)
        .expect("restore exact source and clear unpublished metadata");
    assert_eq!(read(&endpoint, "outbox", &outgoing), b"unaccepted snapshot");
    assert_eq!(journal.uncommitted(), [] as [Record; 0]);
    assert_eq!(staging_bytes(&[&endpoint]).expect("reaped snapshots"), 0);
}

/// ´claim:loophome:mail-terminal-cleanup-never-removes-a-reused-outgoing-name´
/// ´test:unit:mail-terminal-cleanup-never-removes-a-reused-outgoing-name´
#[test]
fn mail_terminal_cleanup_never_removes_a_reused_outgoing_name() {
    let fixture = Fixture::new();
    let endpoint = fixture.endpoint("alpha", group());
    let mut journal = fixture.journal();
    let outgoing = source(&endpoint, &endpoint, b"first");
    let record = accepted(&mut journal, &endpoint, &endpoint, &outgoing);
    publish(&mut journal, &endpoint, &endpoint, &record.delivery).expect("first delivery");
    cleanup_source_in(
        &HostAddressDomain,
        &endpoint,
        &endpoint,
        &journal.record(&record.delivery).expect("inbox"),
    )
    .expect("cleanup");
    journal
        .advance(&record.delivery, Phase::Complete, &Witness::Absent, now())
        .expect("terminal");
    source(&endpoint, &endpoint, b"second");
    cleanup_source_in(
        &HostAddressDomain,
        &endpoint,
        &endpoint,
        &journal.record(&record.delivery).expect("terminal"),
    )
    .expect("terminal cleanup is already durable");
    assert_eq!(
        fs::read(sender_source(&endpoint, &outgoing)).expect("new source retained"),
        b"second"
    );
    let _prepared =
        prepare(&journal, &endpoint, &endpoint, &outgoing).expect("new unpublished attempt");
    reconcile_unpublished(&mut journal, &endpoint, &endpoint, &outgoing)
        .expect("old terminal history does not pin new preparation");
    assert_eq!(read(&endpoint, "outbox", &outgoing), b"second");
}

/// ´claim:loophome:mail-retained-witness-names-are-not-reused-by-later-submissions´
/// ´test:unit:mail-retained-witness-names-are-not-reused-by-later-submissions´
#[test]
fn mail_retained_witness_names_are_not_reused_by_later_submissions() {
    let fixture = Fixture::new();
    let endpoint = fixture.endpoint("alpha", group());
    let mut journal = fixture.journal();
    let outgoing = source(&endpoint, &endpoint, b"first");
    let first = accepted(&mut journal, &endpoint, &endpoint, &outgoing);
    publish(&mut journal, &endpoint, &endpoint, &first.delivery).expect("publish first");
    cleanup_source_in(
        &HostAddressDomain,
        &endpoint,
        &endpoint,
        &journal.record(&first.delivery).expect("inbox"),
    )
    .expect("clean source");
    journal
        .advance(&first.delivery, Phase::Complete, &Witness::Absent, now())
        .expect("complete");
    drop(journal);
    let journal = fixture.reopen();
    source(&endpoint, &endpoint, b"second");
    let prepared = prepare(&journal, &endpoint, &endpoint, &outgoing).expect("new snapshot");
    assert_ne!(
        prepared.recipient_temporary.path,
        first.recipient_temporary.path
    );
    assert_eq!(
        endpoint
            .witness(&first)
            .expect("retained witness remains absent"),
        Witness::Absent
    );
    assert_eq!(
        journal
            .verify(
                &endpoint.address,
                &first.delivery,
                &first.inbox_name,
                first.bytes,
                &first.digest,
                &Witness::Absent
            )
            .expect("old live inbox remains verifiable"),
        super::super::journal::Verification::Delivered
    );
}

/// ´claim:loophome:mail-publication-rechecks-custody-and-filesystem-identity´
/// ´test:unit:mail-publication-rechecks-custody-and-filesystem-identity´
#[test]
fn mail_publication_rechecks_custody_and_filesystem_identity() {
    let fixture = Fixture::new();
    let endpoint = fixture.endpoint("alpha", group());
    let mut journal = fixture.journal();
    let outgoing = source(&endpoint, &endpoint, b"private");
    let mut prepared = prepare(&journal, &endpoint, &endpoint, &outgoing).expect("prepare");
    prepared.recipient_temporary.identity.device += 1;
    let record = prepared
        .accept(&mut journal, now(), digest(b"registry"), vec![])
        .expect("mismatch fixture");
    assert_eq!(
        endpoint.witness(&record).expect("device mismatch"),
        Witness::Invalid
    );
    assert!(publish(&mut journal, &endpoint, &endpoint, &record.delivery).is_err());
    fs::set_permissions(&endpoint.staging_path, fs::Permissions::from_mode(0o770))
        .expect("unsafe stage fixture");
    assert!(
        endpoint.witness(&record).is_err(),
        "an unprotected staging directory cannot attest absence"
    );
}

/// ´claim:loophome:mail-preparation-intent-recovery-preserves-accepted-delivery´
/// ´test:unit:mail-preparation-intent-recovery-preserves-accepted-delivery´
#[test]
fn mail_preparation_intent_recovery_preserves_accepted_delivery() {
    let fixture = Fixture::new();
    let endpoint = fixture.endpoint("alpha", group());
    let mut journal = fixture.journal();
    let outgoing = source(&endpoint, &endpoint, b"accepted once");
    let prepared = prepare(&journal, &endpoint, &endpoint, &outgoing).expect("prepare");
    STOP.with(|selected| selected.set(Some(17)));
    assert!(
        prepared
            .accept(&mut journal, now(), digest(b"registry"), vec![])
            .is_err()
    );
    drop(journal);
    let mut journal = fixture.reopen();
    assert_eq!(
        pending_preparation_keys(&journal).expect("inventory").len(),
        1
    );
    assert!(reconcile_unpublished(&mut journal, &endpoint, &endpoint, &outgoing).is_err());
    let delivery = reconcile_accepted_preparation(&journal, &endpoint, &endpoint, &outgoing)
        .expect("retain acceptance and retire only intent");
    publish(&mut journal, &endpoint, &endpoint, &delivery)
        .expect("publish from accepted snapshots");
    let record = journal.record(&delivery).expect("record");
    assert_eq!(
        read(&endpoint, "inbox", &record.inbox_name),
        b"accepted once"
    );
    assert_eq!(
        pending_preparation_keys(&journal).expect("intent retired"),
        [] as [(String, String, String); 0]
    );
}

/// ´claim:loophome:mail-private-temporaries-do-not-narrow-public-name-capacity´
/// ´test:unit:mail-private-temporaries-do-not-narrow-public-name-capacity´
#[test]
fn mail_private_temporaries_do_not_narrow_public_name_capacity() {
    let fixture = Fixture::new();
    let name = "a".repeat(180);
    let endpoint = fixture.endpoint(&name, group());
    let mut journal = fixture.journal();
    let outgoing = format!("{name}.{}.letter", "s".repeat(64));
    assert!(outgoing.len() <= 255);
    fs::write(sender_source(&endpoint, &outgoing), b"long public names")
        .expect("representable outgoing name");
    let record = accepted(&mut journal, &endpoint, &endpoint, &outgoing);
    publish(&mut journal, &endpoint, &endpoint, &record.delivery)
        .expect("short internal names preserve routable public grammar");
    assert_eq!(
        read(&endpoint, "inbox", &record.inbox_name),
        b"long public names"
    );
}

/// ´claim:loophome:steering-binds-only-an-unchanged-own-loop-delivery´
/// ´test:unit:steering-binds-only-an-unchanged-own-loop-delivery´
#[test]
fn steering_binds_only_an_unchanged_own_loop_delivery() {
    use crate::mail::{directory::Actor, steering::verified_payload};
    let fixture = Fixture::new();
    let sender = fixture.endpoint("alpha", group());
    let recipient = fixture.endpoint("alpha+worker", other_group());
    let mut journal = fixture.journal();
    let bytes = b"opaque\0\xffbrief";
    let outgoing = source(&sender, &recipient, bytes);
    let record = accepted(&mut journal, &sender, &recipient, &outgoing);
    publish(&mut journal, &sender, &recipient, &record.delivery).expect("publication");
    cleanup_source_in(
        &HostAddressDomain,
        &sender,
        &recipient,
        &journal.record(&record.delivery).expect("record"),
    )
    .expect("cleanup");
    journal
        .advance(&record.delivery, Phase::Complete, &Witness::Absent, now())
        .expect("complete");
    let record = journal.record(&record.delivery).expect("terminal record");
    let actor = Actor {
        outbox: recipient.outbox.try_clone().expect("outbox"),
        staging: recipient.staging.try_clone().expect("staging"),
        inbox: recipient.inbox.try_clone().expect("inbox"),
        uid: nix::unistd::geteuid().as_raw(),
        group: recipient.group,
        active: true,
        endpoint: recipient,
    };
    let address = Address::parse("alpha+worker").expect("address");
    let service = nix::unistd::geteuid().as_raw();
    assert_eq!(
        verified_payload(&actor, service, "alpha", &address, &record)
            .expect("own-loop bytes")
            .1,
        bytes
    );
    assert!(
        verified_payload(&actor, service, "beta", &address, &record).is_err(),
        "peer sender remains data"
    );
    let inbox = actor
        .endpoint
        .mailbox_path
        .join("inbox")
        .join(&record.inbox_name);
    fs::rename(&inbox, actor.endpoint.mailbox_path.join("read/moved")).expect("recipient read");
    assert!(
        verified_payload(&actor, service, "alpha", &address, &record).is_err(),
        "moved inbox blocks resume"
    );
    fs::write(&inbox, bytes).expect("forged same bytes");
    fs::set_permissions(&inbox, fs::Permissions::from_mode(0o640)).expect("forged mode");
    nix::unistd::chown(&inbox, None, Some(Gid::from_raw(actor.group)))
        .expect("matching forged group");
    assert!(
        verified_payload(&actor, service, "alpha", &address, &record).is_err(),
        "digest and filename alone confer no provenance"
    );
}

/// ´claim:loophome:retired-custody-finishes-pending-publication-with-mailbox-sealed´
/// ´test:unit:retired-custody-finishes-pending-publication-with-mailbox-sealed´
#[test]
fn retired_custody_finishes_pending_publication_with_mailbox_sealed() {
    for retire_sender in [false, true] {
        let fixture = Fixture::new();
        let sender = fixture.endpoint("alpha+sender", group());
        let recipient = fixture.endpoint("alpha+recipient", other_group());
        let mut journal = fixture.journal();
        let outgoing = source(&sender, &recipient, b"retained pending bytes");
        let record = accepted(&mut journal, &sender, &recipient, &outgoing);
        let selected = if retire_sender { &sender } else { &recipient };
        let root = File::open(&selected.mailbox_path).expect("retired root");
        fchown(&root, None, Some(Gid::from_raw(geteuid().as_raw())))
            .expect("service group custody");
        fchmod(&root, Mode::from_bits_truncate(0o700)).expect("sealed root");
        assert!(
            Endpoint::open(
                &fixture.root,
                selected.address.clone(),
                selected.group,
                DURABLE
            )
            .is_err()
        );
        let retired = Endpoint::open_retired(
            &fixture.root,
            selected.address.clone(),
            selected.group,
            DURABLE,
        )
        .expect("service-only recovery endpoint");
        let (sender, recipient) = if retire_sender {
            (&retired, &recipient)
        } else {
            (&sender, &retired)
        };
        publish(&mut journal, sender, recipient, &record.delivery)
            .expect("pending publication finishes");
        let current = journal.record(&record.delivery).expect("published record");
        cleanup_source_in(&HostAddressDomain, sender, recipient, &current).expect("source cleanup");
        journal
            .advance(&record.delivery, Phase::Complete, &Witness::Absent, now())
            .expect("complete");
        assert_eq!(
            read(recipient, "inbox", &record.inbox_name),
            b"retained pending bytes"
        );
        assert_eq!(
            root.metadata().expect("sealed custody").mode() & 0o7777,
            0o700
        );
        assert_eq!(
            root.metadata().expect("sealed group").gid(),
            geteuid().as_raw()
        );
    }
}

/// # Panics
/// Panics if the fixture cannot receive its real host-verified loop storage.
fn endpoint_storage(path: &Path) -> crate::anchor::Anchor {
    use crate::anchor::{
        HostVerifier, Kind, Manifest, ModePolicy, Owner, Policy, Receiver, Requirement, Transport,
    };
    let policy = Policy {
        kind: Kind::Directory,
        owner: Owner::Host,
        mode: ModePolicy::Exact(0o711),
    };
    let pin = HostVerifier::current()
        .expect("host map")
        .pin(path, "loop-storage", 0, policy)
        .expect("storage pin");
    let manifest = Manifest {
        version: 1,
        transport: Transport::Rights,
        operation: "mail-bind".into(),
        loop_name: "alpha".into(),
        records: vec![pin.record()],
    };
    Receiver::current()
        .expect("receiver map")
        .validate(
            &manifest,
            vec![pin.into_fd()],
            "mail-bind",
            "alpha",
            Transport::Rights,
            &[Requirement {
                purpose: "loop-storage".into(),
                policy,
                alias_group: None,
            }],
        )
        .expect("storage receipt")
        .pop()
        .expect("capability")
}

/// # Panics
/// Panics if replacement children or widened custody evade freshness checks.
fn endpoint_freshness_refusals(endpoint: &Endpoint, mailbox: &Path, staging: &Path) {
    let inbox = mailbox.join("inbox");
    let retained = mailbox.join("retained-inbox");
    fs::rename(&inbox, &retained).expect("retain inbox");
    fs::create_dir(&inbox).expect("substitute inbox");
    fs::set_permissions(&inbox, fs::Permissions::from_mode(0o770)).expect("inbox mode");
    assert!(matches!(
        endpoint.fresh(),
        Err(MailError::Invalid("endpoint identity changed"))
    ));
    fs::remove_dir(&inbox).expect("remove substitute");
    symlink("retained-inbox", &inbox).expect("linked inbox");
    let linked = endpoint
        .fresh()
        .expect_err("freshness must not follow a link");
    let loop_errno = Some(nix::errno::Errno::ELOOP as i32);
    assert!(matches!(linked, MailError::Io(ref error) if error.raw_os_error() == loop_errno));
    fs::remove_file(&inbox).expect("remove link");
    fs::rename(&retained, &inbox).expect("restore inbox");
    let retained = staging.with_file_name("retained-staging");
    fs::rename(staging, &retained).expect("retain staging");
    fs::create_dir(staging).expect("substitute staging");
    fs::set_permissions(staging, fs::Permissions::from_mode(0o700)).expect("staging mode");
    assert!(matches!(
        endpoint.fresh(),
        Err(MailError::Invalid("staging identity changed"))
    ));
    fs::remove_dir(staging).expect("remove substitute");
    fs::rename(&retained, staging).expect("restore staging");
    fs::set_permissions(mailbox, fs::Permissions::from_mode(0o770)).expect("widen mailbox");
    assert!(matches!(
        endpoint.fresh(),
        Err(MailError::Invalid("unsafe-storage: mailbox root custody"))
    ));
    fs::set_permissions(mailbox, fs::Permissions::from_mode(0o750)).expect("restore mailbox");
    endpoint.fresh().expect("restored endpoint");
}

/// # Panics
/// Panics if opening or freshness uses a replaced absolute path or loses custody checks.
/// ´claim:loophome:endpoint-opening-and-freshness-retain-loop-storage´
/// ´test:unit:endpoint-opening-and-freshness-retain-loop-storage´
#[test]
fn endpoint_opening_and_freshness_retain_loop_storage() {
    for name in ["alpha", "alpha+worker"] {
        let fixture = Fixture::new();
        drop(fixture.endpoint(name, group()));
        let original = fixture.root.join("alpha");
        fs::set_permissions(&original, fs::Permissions::from_mode(0o711)).expect("storage mode");
        let row = crate::registry::LoopRecord {
            name: "alpha".into(),
            uid: geteuid().as_raw(),
            home: original.clone(),
            launch: original.clone(),
            session: None,
            door_floor: None,
        };
        let storage = endpoint_storage(&original);
        let retained = fixture.root.join("retained");
        fs::rename(&original, &retained).expect("retain storage");
        fs::create_dir(&original).expect("replacement storage");
        fs::write(original.join("mail"), b"not an endpoint").expect("replacement sentinel");
        let address = Address::parse(name).expect("address");
        let relative = address
            .relative_mailbox()
            .strip_prefix("alpha")
            .expect("relative")
            .to_owned();
        let endpoint = Endpoint::open_beneath(storage, &row, address, group(), DURABLE)
            .expect("open received storage after replacement");
        endpoint.fresh().expect("freshness keeps storage");
        let mailbox = retained.join(relative);
        let staging = mailbox.parent().expect("parent").join(".mail-staging");
        let temporary = endpoint
            .temporary("custody-probe", b"held storage")
            .expect("held write");
        assert_eq!(
            Path::new(&temporary.path),
            endpoint.staging_path.join("custody-probe")
        );
        assert_eq!(
            fs::read(staging.join("custody-probe")).expect("held bytes"),
            b"held storage"
        );
        assert_eq!(
            fs::read(original.join("mail")).expect("untouched sentinel"),
            b"not an endpoint"
        );
        endpoint_freshness_refusals(&endpoint, &mailbox, &staging);
        fs::set_permissions(&retained, fs::Permissions::from_mode(0o731)).expect("widen storage");
        assert!(matches!(endpoint.fresh(), Err(MailError::Entry(ref detail))
            if detail.contains("anchor-mode") && detail.contains("purpose=loop-storage")));
        fs::set_permissions(&retained, fs::Permissions::from_mode(0o711)).expect("restore storage");
        endpoint.fresh().expect("restored storage");
        endpoint_admission_refusals(&row, &retained, name);
    }
}

/// # Panics
/// Panics if the held route omits scope, canonical-home, group or durability admission.
fn endpoint_admission_refusals(row: &crate::registry::LoopRecord, root: &Path, name: &str) {
    for case in ["loop", "relative", "parent", "group", "durability"] {
        let mut row = row.clone();
        if case == "relative" {
            row.home = PathBuf::from("relative");
        }
        if case == "parent" {
            row.home.push("..");
        }
        let address = Address::parse(if case == "loop" { "beta" } else { name }).expect("address");
        let actor_group = if case == "group" {
            group().wrapping_add(1)
        } else {
            group()
        };
        let durability = Durability {
            durable_sync: case != "durability",
            ..DURABLE
        };
        let error = Endpoint::open_beneath(
            endpoint_storage(root),
            &row,
            address,
            actor_group,
            durability,
        )
        .err()
        .expect("admission refusal");
        let expected = match case {
            "group" => "unsafe-storage: mailbox root custody",
            "durability" => "unsafe-storage: durability is not established",
            _ => "unsafe-storage: endpoint loop binding",
        };
        assert!(
            matches!(error, MailError::Invalid(detail) if detail == expected),
            "{case}: {error}"
        );
    }
}

/// ´claim:loophome:mail-preparation-index-refuses-duplicate-without-history´
/// ´test:unit:mail-preparation-index-refuses-duplicate-without-history´
#[test]
fn mail_preparation_index_refuses_duplicate_without_history() {
    let fixture = Fixture::new();
    let endpoint = fixture.endpoint("alpha", group());
    let mut journal = fixture.journal();
    let outgoing = source(&endpoint, &endpoint, b"pending");
    accepted(&mut journal, &endpoint, &endpoint, &outgoing);
    super::super::journal::RECORD_SCANS.with(|count| count.set(0));
    assert!(matches!(
        prepare(&journal, &endpoint, &endpoint, &outgoing),
        Err(MailError::Invalid("source preparation requires recovery"))
    ));
    assert_eq!(
        super::super::journal::RECORD_SCANS.with(std::cell::Cell::get),
        0
    );
}
