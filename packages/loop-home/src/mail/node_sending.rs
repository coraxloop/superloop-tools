//! Descriptor-bound, exclusive node mail delivery.
//!
//! A future service that installs a SIGURG handler must keep the lease-break
//! notification usable; this sender installs no handler or signal mask.

use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;
use std::time::{Duration, Instant as MonotonicInstant};

use nix::fcntl::{AtFlags, OFlag, OpenHow, RenameFlags, ResolveFlag, openat2, renameat2};
use nix::sys::stat::{Mode, SFlag, fchmod, fstatat};
use nix::unistd::{Gid, Uid, UnlinkatFlags, fchown, unlinkat};

use super::acl::{self, NodeRootAcl};
use super::instant::Instant;
use super::io as mail_io;
use super::journal::MAX_LETTER_BYTES;
use super::names::AddressDomain;
use super::node_lease::{LeaseAttempt, WriteLease, try_acquire};
use super::node_names::NodeAddressDomain;
use super::node_resolver::{Identity, NodeResolver};

pub(super) type Fallible<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[cfg(test)]
type BeforeSentHook = Box<dyn FnOnce() -> Result<(), String>>;

// Sixteen candidates and 100 ms bound one account's effect on the shared sender,
// including a clock that stops advancing between candidate milliseconds.
const FRESH_NAME_ATTEMPTS: usize = 16;
const FRESH_NAME_WALL: Duration = Duration::from_millis(100);

#[derive(Debug)]
struct FreshNameExhausted(&'static str);

impl std::fmt::Display for FreshNameExhausted {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output.write_str(self.0)
    }
}

impl std::error::Error for FreshNameExhausted {}

pub(super) fn sync(file: &File, place: &'static str) -> io::Result<()> {
    #[cfg(test)]
    if FAIL_SYNC.with(|slot| {
        let mut selected = slot.borrow_mut();
        if *selected == Some(place) {
            *selected = None;
            true
        } else {
            false
        }
    }) {
        return Err(io::Error::other("injected sync refusal"));
    }
    file.sync_all()?;
    point(place);
    Ok(())
}

#[cfg_attr(not(test), allow(clippy::missing_const_for_fn))]
#[allow(clippy::exit)]
fn point(place: &'static str) {
    #[cfg(test)]
    {
        TRACE.with(|trace| trace.borrow_mut().push(place));
        if std::env::var("NODE_SEND_STOP").is_ok_and(|name| name == place) {
            std::process::exit(73);
        }
    }
    #[cfg(not(test))]
    let _ = place;
}

#[cfg(test)]
thread_local! {
    static TRACE: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
    static AFTER_OPEN: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static AFTER_COPY: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static BEFORE_SENT: std::cell::RefCell<Option<BeforeSentHook>> = const { std::cell::RefCell::new(None) };
    static BEFORE_TAKE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static AFTER_FIRST_NAME: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static FAIL_SYNC: std::cell::RefCell<Option<&'static str>> = const { std::cell::RefCell::new(None) };
    static FRESH_COLLISIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
fn after_copy() {
    AFTER_COPY.with(|hook| {
        if let Some(hook) = hook.borrow_mut().take() {
            hook();
        }
    });
}

/// What a caller may do after the sender stops.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Disposition {
    Waiting,
    Returned,
    CompletionPending,
    ProtectedForRepair,
    Complete,
}

/// The durable boundary nearest the sender's last action.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Place {
    Admission,
    Source,
    OutboxMarker,
    Receiving,
    SentMarker,
    Copy,
    Delivery,
    SentSource,
    SentName,
    SenderCustody,
}

/// Outcome carries a disposition independently of the diagnostic.
#[derive(Debug)]
pub struct SendOutcome {
    pub disposition: Disposition,
    pub place: Place,
    pub reason: String,
    /// Held sent inode when the last ownership step must be retried in this process.
    pub(crate) pending_sent_file: Option<File>,
}

impl SendOutcome {
    #[allow(clippy::needless_pass_by_value)]
    pub(super) fn at(disposition: Disposition, place: Place, reason: impl ToString) -> Self {
        Self {
            disposition,
            place,
            reason: reason.to_string(),
            pending_sent_file: None,
        }
    }
}

/// The checked parties and their numeric owners for one submission.
pub struct Parties {
    sender: String,
    recipient: String,
    source_name: String,
    slug: String,
    sender_id: Identity,
    recipient_id: Identity,
    service_id: Identity,
}

impl Parties {
    /// Bind one submission to the exact current registration and policy.
    ///
    /// # Errors
    /// Refuses absent accounts, disallowed pairs and unsafe components.
    pub fn new(resolver: &NodeResolver, sender: &str, source_name: &str) -> Fallible<Self> {
        let domain = NodeAddressDomain;
        domain.address(sender)?;
        let submission = domain.submission(source_name)?;
        let recipient = submission.recipient;
        if !resolver.permits(sender, &recipient) {
            return Err(io::Error::other("registration does not permit this pair").into());
        }
        let sender_id = resolver
            .identity(sender)
            .ok_or_else(|| io::Error::other("sender identity absent"))?;
        let recipient_id = resolver
            .identity(&recipient)
            .ok_or_else(|| io::Error::other("recipient identity absent"))?;
        Ok(Self {
            sender: sender.to_owned(),
            recipient,
            source_name: source_name.to_owned(),
            slug: submission.slug,
            sender_id,
            recipient_id,
            service_id: resolver.service(),
        })
    }

    fn marker(&self) -> String {
        format!("sending-{}", self.source_name)
    }
    fn receiving(&self) -> String {
        format!("receiving-{}.{}.letter", self.sender, self.slug)
    }
}

struct Endpoints {
    outbox: File,
    sent: File,
    inbox: File,
}

pub(super) fn checked_folder(
    root: &File,
    name: &str,
    service: Identity,
    account: Identity,
) -> Fallible<File> {
    let folder = mail_io::child(root, Path::new(name), true)?;
    let info = folder.metadata()?;
    if !info.is_dir()
        || info.uid() != service.uid
        || info.gid() != service.gid
        || info.mode() & 0o7777 != 0o1770
    {
        return Err(io::Error::other(format!("{name}: mailbox folder custody differs")).into());
    }
    acl::node_exchange_verify(&folder, account.uid)?;
    if name == "outbox" {
        acl::node_outbox_default_verify(&folder, service.uid)?;
    } else {
        acl::node_no_default(&folder)?;
    }
    Ok(folder)
}

pub(super) fn mailbox(
    accounts: &File,
    name: &str,
    service: Identity,
    account: Identity,
) -> Fallible<File> {
    let root = mail_io::search_child(accounts, Path::new(name))?;
    let info = root.metadata()?;
    if !info.is_dir() || info.uid() != 0 || info.gid() != 0 || info.mode() & 0o7777 != 0o710 {
        return Err(io::Error::other(format!("{name}: mailbox root custody differs")).into());
    }
    if acl::node_root_state(&root, service.uid, account.uid)? != NodeRootAcl::Active {
        return Err(io::Error::other(format!("{name}: mailbox root is sealed")).into());
    }
    Ok(root)
}

fn endpoints(spool: &Path, parties: &Parties) -> Fallible<Endpoints> {
    let accounts =
        mail_io::search_child(&mail_io::search_directory(spool)?, Path::new("accounts"))?;
    let sender = mailbox(
        &accounts,
        &parties.sender,
        parties.service_id,
        parties.sender_id,
    )?;
    let recipient = mailbox(
        &accounts,
        &parties.recipient,
        parties.service_id,
        parties.recipient_id,
    )?;
    let outbox = checked_folder(&sender, "outbox", parties.service_id, parties.sender_id)?;
    let sent = checked_folder(&sender, "sent", parties.service_id, parties.sender_id)?;
    let inbox = checked_folder(
        &recipient,
        "inbox",
        parties.service_id,
        parties.recipient_id,
    )?;
    let device = outbox.metadata()?.dev();
    if sent.metadata()?.dev() != device || inbox.metadata()?.dev() != device {
        return Err(io::Error::other("mailboxes are not on one filesystem").into());
    }
    Ok(Endpoints {
        outbox,
        sent,
        inbox,
    })
}

pub(super) fn create(
    parent: &File,
    name: &str,
    mode: u32,
    place: &'static str,
) -> nix::Result<File> {
    let file = File::from(openat2(
        parent,
        name,
        OpenHow::new()
            .flags(
                OFlag::O_RDWR
                    | OFlag::O_CLOEXEC
                    | OFlag::O_CREAT
                    | OFlag::O_EXCL
                    | OFlag::O_NOFOLLOW,
            )
            .mode(Mode::from_bits_truncate(mode))
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )?);
    point(place);
    Ok(file)
}

pub(super) fn change_owner(file: &File, owner: Identity, place: &'static str) -> nix::Result<()> {
    fchown(
        file,
        Some(Uid::from_raw(owner.uid)),
        Some(Gid::from_raw(owner.gid)),
    )?;
    point(place);
    Ok(())
}

fn move_name(
    from: &File,
    source: &str,
    to: &File,
    target: &str,
    flags: RenameFlags,
    place: &'static str,
) -> nix::Result<()> {
    renameat2(from, source, to, target, flags)?;
    point(place);
    Ok(())
}

pub(super) fn move_recipient_obstruction(
    inbox: &File,
    name: &str,
    sender: &str,
    recipient_uid: u32,
) -> Fallible<()> {
    let held = File::from(openat2(
        inbox,
        name,
        OpenHow::new()
            .flags(OFlag::O_PATH | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )?);
    let info = held.metadata()?;
    if !info.is_file() || info.nlink() != 1 || info.uid() != recipient_uid {
        return Err(
            io::Error::other("occupied receiving name is not a recipient-owned letter").into(),
        );
    }
    rename_fresh(inbox, name, sender, true, "obstruction-named")?;
    sync(inbox, "obstruction-inbox")?;
    Ok(())
}

#[allow(unsafe_code)]
fn reserve(file: &File, size: u64) -> Fallible<()> {
    if size == 0 {
        return Ok(());
    }
    let length = i64::try_from(size)?;
    // SAFETY: the live file descriptor and bounded nonnegative length are valid.
    if unsafe { libc::fallocate(std::os::fd::AsRawFd::as_raw_fd(file), 0, 0, length) } != 0 {
        return Err(io::Error::last_os_error().into());
    }
    point("receiving-reserved");
    Ok(())
}

fn same_source(outbox: &File, name: &str, source: &File, size: u64) -> Fallible<bool> {
    let named = fstatat(outbox, name, AtFlags::AT_SYMLINK_NOFOLLOW)?;
    let pinned = source.metadata()?;
    if !pinned.is_file()
        || pinned.nlink() != 1
        || SFlag::from_bits_truncate(named.st_mode) & SFlag::S_IFMT != SFlag::S_IFREG
        || (pinned.dev(), pinned.ino()) != (named.st_dev as u64, named.st_ino as u64)
    {
        return Err(io::Error::other("source identity, kind or links changed").into());
    }
    Ok(pinned.len() == size)
}

fn copy_exact(
    source: &File,
    receiving: &mut File,
    size: u64,
    lease: &WriteLease<'_>,
) -> Fallible<()> {
    let mut reader = source;
    let mut left = size;
    let mut buffer = vec![0u8; 64 * 1024].into_boxed_slice();
    while left != 0 {
        if !lease.intact()? {
            return Err(io::Error::other("source lease break pending").into());
        }
        let want = usize::try_from(left.min(buffer.len() as u64))?;
        let n = reader.read(&mut buffer[..want])?;
        if n == 0 {
            return Err(io::Error::other("source ended during copy").into());
        }
        receiving.write_all(&buffer[..n])?;
        if left == size {
            point("copy-partial");
        }
        left -= n as u64;
    }
    if !lease.intact()? {
        return Err(io::Error::other("source lease break pending").into());
    }
    Ok(())
}

pub(super) fn remove(
    parent: &File,
    name: &str,
    place: &'static str,
    sync_place: &'static str,
) -> Fallible<()> {
    unlinkat(parent, name, UnlinkatFlags::NoRemoveDir)?;
    point(place);
    sync(parent, sync_place)?;
    Ok(())
}

enum ReturnError {
    Protected(String),
    Returned(String),
}

fn return_source(source: &File, sender: Identity, service: Identity) -> Result<(), ReturnError> {
    fchmod(source, Mode::from_bits_truncate(0o600))
        .map_err(|error| ReturnError::Protected(error.to_string()))?;
    point("source-return-mode");
    acl::install(source, service.uid, false)
        .map_err(|error| ReturnError::Protected(error.to_string()))?;
    point("source-return-grant");
    change_owner(source, sender, "source-return-owner")
        .map_err(|error| ReturnError::Protected(error.to_string()))?;
    sync(source, "source-return").map_err(|error| ReturnError::Returned(error.to_string()))
}

pub(super) fn give_sent(source: &File, sender: Identity) -> Fallible<()> {
    change_owner(source, sender, "sent-owner")?;
    sync(source, "sent-letter")?;
    Ok(())
}

fn mask_source(source: &File) -> Fallible<()> {
    fchmod(source, Mode::from_bits_truncate(0o600))?;
    point("source-mode");
    Ok(())
}

#[allow(clippy::needless_pass_by_value)]
fn at(place: Place, error: impl ToString) -> (Place, String) {
    (place, error.to_string())
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum MarkerState {
    Absent,
    Outbox,
    Sent,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum SourceState {
    Untouched,
    Taken,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum InboxNameState {
    Named,
    Pending,
}

struct Work<'a> {
    endpoints: &'a Endpoints,
    source: &'a File,
    parties: &'a Parties,
    marker: MarkerState,
    receiving_created: bool,
    delivered: bool,
    source_state: SourceState,
    size_changed: bool,
    inbox_name: InboxNameState,
}

impl Work<'_> {
    fn rollback(&mut self) -> Result<(), ReturnError> {
        if self.marker != MarkerState::Absent {
            let directory = if self.marker == MarkerState::Sent {
                &self.endpoints.sent
            } else {
                &self.endpoints.outbox
            };
            remove(
                directory,
                &self.parties.marker(),
                "rollback-marker-removed",
                "rollback-marker-directory",
            )
            .map_err(|error| ReturnError::Protected(error.to_string()))?;
            self.marker = MarkerState::Absent;
        }
        if self.receiving_created {
            remove(
                &self.endpoints.inbox,
                &self.parties.receiving(),
                "rollback-receiving-removed",
                "rollback-inbox",
            )
            .map_err(|error| ReturnError::Protected(error.to_string()))?;
            self.receiving_created = false;
        }
        if self.source_state == SourceState::Taken {
            return_source(self.source, self.parties.sender_id, self.parties.service_id)?;
        }
        Ok(())
    }
}

fn next_name(
    domain: &dyn AddressDomain,
    address: &str,
    after: Option<u64>,
    started: MonotonicInstant,
) -> Fallible<(String, u64)> {
    loop {
        if started.elapsed() >= FRESH_NAME_WALL {
            return Err(FreshNameExhausted("fresh final name timed out after 100 ms").into());
        }
        let now = Instant::now()?;
        if after.is_none_or(|previous| now.millis() > previous) {
            let name = domain.delivery_name(address, &now)?;
            return Ok((name, now.millis()));
        }
        std::thread::yield_now();
    }
}

fn rename_fresh(
    parent: &File,
    source: &str,
    address: &str,
    missing_ok: bool,
    place: &'static str,
) -> Fallible<()> {
    let started = MonotonicInstant::now();
    let domain = NodeAddressDomain;
    let mut previous = None;
    for _ in 0..FRESH_NAME_ATTEMPTS {
        let (final_name, millis) = next_name(&domain, address, previous, started)?;
        previous = Some(millis);
        #[cfg(test)]
        if FRESH_COLLISIONS.with(|count| {
            let remaining = count.get();
            if remaining == 0 {
                false
            } else {
                count.set(remaining - 1);
                true
            }
        }) {
            continue;
        }
        match move_name(
            parent,
            source,
            parent,
            final_name.as_str(),
            RenameFlags::RENAME_NOREPLACE,
            place,
        ) {
            Ok(()) => return Ok(()),
            Err(nix::errno::Errno::EEXIST) => {}
            Err(nix::errno::Errno::ENOENT) if missing_ok => return Ok(()),
            Err(error) => return Err(error.into()),
        }
    }
    Err(FreshNameExhausted("no fresh final name after 16 candidates").into())
}

// Both ordinary completion and restart finish the same held sent inode in this order.
fn finish_sent(
    sent: &File,
    name: &str,
    recipient: &str,
    source: &File,
    sender: Identity,
    rename_point: &'static str,
    sync_point: &'static str,
) -> Result<(), (Place, String)> {
    rename_fresh(sent, name, recipient, false, rename_point)
        .map_err(|error| at(Place::SentName, error))?;
    sync(sent, sync_point).map_err(|error| at(Place::SentName, error))?;
    give_sent(source, sender).map_err(|error| at(Place::SenderCustody, error))
}

// Keep the ten ordered transitions together for review against the record.
#[allow(clippy::too_many_lines)]
fn perform(work: &mut Work<'_>, lease: &WriteLease<'_>, size: u64) -> Result<(), (Place, String)> {
    let marker = work.parties.marker();
    let receiving_name = work.parties.receiving();

    // 2. Ownership stops new renames in the sticky outbox. Check the name before the
    // grant goes, so a stop leaves a moved letter visible; a rename the sender began
    // earlier finishes under the outbox lock, so step 3 checks the name once more.
    #[cfg(test)]
    BEFORE_TAKE.with(|hook| {
        if let Some(hook) = hook.borrow_mut().take() {
            hook();
        }
    });
    change_owner(work.source, work.parties.service_id, "source-taken-owner")
        .map_err(|error| (Place::Source, format!("take ownership: {error}")))?;
    work.source_state = SourceState::Taken;
    match same_source(
        &work.endpoints.outbox,
        &work.parties.source_name,
        work.source,
        size,
    ) {
        Ok(true) => {}
        Ok(false) => {
            work.size_changed = true;
            return Err((
                Place::Source,
                "source size changed since admission; wait for the writer to close".to_owned(),
            ));
        }
        Err(error) => return Err((Place::Source, format!("source name: {error}"))),
    }
    #[cfg(test)]
    AFTER_FIRST_NAME.with(|hook| {
        if let Some(hook) = hook.borrow_mut().take() {
            hook();
        }
    });
    mask_source(work.source).map_err(|error| at(Place::Source, error))?;
    if !lease
        .intact()
        .map_err(|error| (Place::Source, format!("lease query: {error}")))?
    {
        return Err((Place::Source, "source lease break pending".to_owned()));
    }
    sync(work.source, "source-taken")
        .map_err(|error| (Place::Source, format!("source sync: {error}")))?;
    sync(&work.endpoints.outbox, "outbox-source")
        .map_err(|error| (Place::Source, format!("outbox sync: {error}")))?;
    if let Err(error) = super::node_reason::clear(
        &work.endpoints.outbox,
        &work.parties.source_name,
        work.parties.service_id,
    ) {
        tracing::warn!(reason = %error, "node mail reason cleanup failed");
    }

    // 3. An empty marker is not a sent letter.
    let marker_file = create(&work.endpoints.outbox, &marker, 0o600, "marker-created")
        .map_err(|error| (Place::OutboxMarker, error.to_string()))?;
    work.marker = MarkerState::Outbox;
    change_owner(&marker_file, work.parties.service_id, "marker-owned")
        .map_err(|error| at(Place::OutboxMarker, error))?;
    acl::remove_grants(&marker_file).map_err(|error| (Place::OutboxMarker, error.to_string()))?;
    point("marker-grants-removed");
    fchmod(&marker_file, Mode::from_bits_truncate(0o600))
        .map_err(|error| (Place::OutboxMarker, error.to_string()))?;
    point("marker-mode");
    // Creating the marker took the outbox lock, under which a rename or unlink of the
    // source checked before the takeover has finished; only from here does the name hold.
    match same_source(
        &work.endpoints.outbox,
        &work.parties.source_name,
        work.source,
        size,
    ) {
        Ok(true) => {}
        Ok(false) => return Err((Place::OutboxMarker, "source size changed".to_owned())),
        Err(error) => return Err((Place::OutboxMarker, format!("source name: {error}"))),
    }
    acl::remove_grants(work.source).map_err(|error| at(Place::OutboxMarker, error))?;
    point("source-grants-removed");
    sync(work.source, "source-grant-synced").map_err(|error| at(Place::OutboxMarker, error))?;

    // 4. Reserve the full receiving size before publishing its directory entry.
    let mut receiving = match create(
        &work.endpoints.inbox,
        &receiving_name,
        0o600,
        "receiving-created",
    ) {
        Ok(file) => file,
        Err(nix::errno::Errno::EEXIST) => {
            move_recipient_obstruction(
                &work.endpoints.inbox,
                &receiving_name,
                &work.parties.sender,
                work.parties.recipient_id.uid,
            )
            .map_err(|error| at(Place::Receiving, error))?;
            create(
                &work.endpoints.inbox,
                &receiving_name,
                0o600,
                "receiving-created",
            )
            .map_err(|error| (Place::Receiving, error.to_string()))?
        }
        Err(error) => return Err((Place::Receiving, error.to_string())),
    };
    work.receiving_created = true;
    change_owner(&receiving, work.parties.service_id, "receiving-owned")
        .map_err(|error| at(Place::Receiving, error))?;
    reserve(&receiving, size).map_err(|error| at(Place::Receiving, error))?;
    sync(&work.endpoints.inbox, "inbox-reserved")
        .map_err(|error| (Place::Receiving, error.to_string()))?;

    // 5. The marker becomes durable in sent before it leaves the outbox.
    move_name(
        &work.endpoints.outbox,
        marker.as_str(),
        &work.endpoints.sent,
        marker.as_str(),
        RenameFlags::RENAME_NOREPLACE,
        "marker-moved",
    )
    .map_err(|error| (Place::SentMarker, error.to_string()))?;
    work.marker = MarkerState::Sent;
    sync(&work.endpoints.sent, "sent-marker")
        .map_err(|error| (Place::SentMarker, error.to_string()))?;
    sync(&work.endpoints.outbox, "outbox-marker-moved")
        .map_err(|error| (Place::SentMarker, error.to_string()))?;

    // 6. Every read is guarded by the held lease; the copied file is synced.
    copy_exact(work.source, &mut receiving, size, lease).map_err(|error| at(Place::Copy, error))?;
    point("copy-complete");
    sync(&receiving, "receiving-bytes").map_err(|error| (Place::Copy, error.to_string()))?;
    #[cfg(test)]
    after_copy();
    if !lease
        .intact()
        .map_err(|error| (Place::Copy, error.to_string()))?
    {
        return Err((Place::Copy, "source lease break pending".to_owned()));
    }

    // 7. Giving the receiving inode is delivery. From here no error is unsent.
    change_owner(
        &receiving,
        work.parties.recipient_id,
        "receiving-given-owner",
    )
    .map_err(|error| (Place::Delivery, error.to_string()))?;
    work.delivered = true;
    sync(&receiving, "receiving-given").map_err(|error| (Place::Delivery, error.to_string()))?;
    // The recipient may already have moved its owned receiving file.
    match rename_fresh(
        &work.endpoints.inbox,
        receiving_name.as_str(),
        &work.parties.sender,
        true,
        "inbox-named",
    ) {
        Ok(()) => {}
        Err(error) if error.is::<FreshNameExhausted>() => {
            work.inbox_name = InboxNameState::Pending;
        }
        Err(error) => return Err(at(Place::Delivery, error)),
    }
    sync(&work.endpoints.inbox, "inbox-delivered")
        .map_err(|error| (Place::Delivery, error.to_string()))?;

    // 8. This replacement is only of the marker made by this attempt.
    #[cfg(test)]
    BEFORE_SENT.with(|hook| {
        if let Some(hook) = hook.borrow_mut().take() {
            hook().map_err(|error| at(Place::SentSource, error))?;
        }
        Ok::<(), (Place, String)>(())
    })?;
    move_name(
        &work.endpoints.outbox,
        work.parties.source_name.as_str(),
        &work.endpoints.sent,
        marker.as_str(),
        RenameFlags::empty(),
        "source-replaced-marker",
    )
    .map_err(|error| (Place::SentSource, error.to_string()))?;
    sync(&work.endpoints.sent, "sent-source")
        .map_err(|error| (Place::SentSource, error.to_string()))?;
    sync(&work.endpoints.outbox, "outbox-source-moved")
        .map_err(|error| (Place::SentSource, error.to_string()))?;

    // 9. A collision waits for the next actual millisecond.
    finish_sent(
        &work.endpoints.sent,
        marker.as_str(),
        &work.parties.recipient,
        work.source,
        work.parties.sender_id,
        "sent-final-named",
        "sent-named",
    )?;
    Ok(())
}

fn admit_source(endpoints: &Endpoints, parties: &Parties) -> Result<(File, u64), SendOutcome> {
    match fstatat(
        &endpoints.sent,
        parties.marker().as_str(),
        AtFlags::AT_SYMLINK_NOFOLLOW,
    ) {
        Ok(info) => {
            if info.st_uid != parties.service_id.uid {
                tracing::warn!(sender = %parties.sender, name = %parties.source_name,
                    marker_owner = info.st_uid,
                    "account-made sent sending name holds submission at admission");
            }
            return Err(SendOutcome::at(
                Disposition::Waiting,
                Place::Admission,
                "the earlier sending name still stands in sent",
            ));
        }
        Err(nix::errno::Errno::ENOENT) => {}
        Err(error) => {
            return Err(SendOutcome::at(
                Disposition::Returned,
                Place::Admission,
                error,
            ));
        }
    }
    let source = match mail_io::child(&endpoints.outbox, Path::new(&parties.source_name), false) {
        Ok(value) => value,
        // Another holder's lease refuses the nonblocking open; the letter is held, not refused.
        Err(super::journal::MailError::Io(error))
            if error.raw_os_error() == Some(libc::EWOULDBLOCK) =>
        {
            return Err(SendOutcome::at(
                Disposition::Waiting,
                Place::Source,
                "source lease held elsewhere",
            ));
        }
        Err(error) => {
            return Err(SendOutcome::at(
                Disposition::Returned,
                Place::Admission,
                error,
            ));
        }
    };
    let info = match source.metadata() {
        Ok(value) => value,
        Err(error) => {
            return Err(SendOutcome::at(
                Disposition::Returned,
                Place::Admission,
                error,
            ));
        }
    };
    if !info.is_file()
        || info.nlink() != 1
        || info.uid() != parties.sender_id.uid
        || info.gid() != parties.sender_id.gid
        || info.len() > MAX_LETTER_BYTES
    {
        return Err(SendOutcome::at(
            Disposition::Returned,
            Place::Admission,
            "source kind, owner, links or size refused",
        ));
    }
    if let Err(error) = acl::verify(&source, parties.service_id.uid, false) {
        return Err(SendOutcome::at(
            Disposition::Returned,
            Place::Admission,
            error,
        ));
    }
    Ok((source, info.len()))
}

/// A checked startup decision for one submission or retained work entry.
#[derive(Debug)]
pub struct RecoveryEvent {
    pub sender: String,
    pub name: String,
    pub outcome: SendOutcome,
    pub may_have_delivered: bool,
    retry: bool,
}

fn recovery_event(
    sender: &str,
    name: &str,
    disposition: Disposition,
    place: Place,
    reason: impl ToString,
    may_have_delivered: bool,
) -> RecoveryEvent {
    RecoveryEvent {
        sender: sender.to_owned(),
        name: name.to_owned(),
        outcome: SendOutcome::at(disposition, place, reason),
        may_have_delivered,
        retry: false,
    }
}

pub(super) fn named_stat(parent: &File, name: &str) -> Fallible<Option<nix::libc::stat>> {
    match fstatat(parent, name, AtFlags::AT_SYMLINK_NOFOLLOW) {
        Ok(info) => Ok(Some(info)),
        Err(nix::errno::Errno::ENOENT) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn checked_recovery_file(parent: &File, name: &str, owner: u32) -> Fallible<File> {
    let before = named_stat(parent, name)?.ok_or_else(|| io::Error::other("work name vanished"))?;
    if SFlag::from_bits_truncate(before.st_mode) & SFlag::S_IFMT != SFlag::S_IFREG
        || before.st_nlink != 1
        || before.st_uid != owner
    {
        return Err(io::Error::other(format!("{name}: work kind, links or owner differ")).into());
    }
    let held = mail_io::child(parent, Path::new(name), false)?;
    let actual = held.metadata()?;
    if (actual.dev(), actual.ino(), actual.uid())
        != (before.st_dev as u64, before.st_ino as u64, owner)
    {
        return Err(io::Error::other(format!("{name}: work identity changed")).into());
    }
    Ok(held)
}

mod recovery;
#[cfg(test)]
use recovery::final_delivery_name;
pub(super) use recovery::finish_receiving;
pub use recovery::recover;
pub(super) use recovery::recover_one;
pub(super) use recovery::recover_without_retry;

/// Send one closed submission through the ten exclusive transitions.
///
/// # Errors
/// Errors are returned as a typed disposition with the last reached place.
#[must_use]
pub fn send(spool: &Path, parties: &Parties) -> SendOutcome {
    let endpoints = match endpoints(spool, parties) {
        Ok(value) => value,
        Err(error) => return SendOutcome::at(Disposition::Returned, Place::Admission, error),
    };
    let (source, size) = match admit_source(&endpoints, parties) {
        Ok(value) => value,
        Err(outcome) => return outcome,
    };
    #[cfg(test)]
    AFTER_OPEN.with(|hook| {
        if let Some(hook) = hook.borrow_mut().take() {
            hook();
        }
    });
    let lease = match try_acquire(&source) {
        Ok(LeaseAttempt::Waiting) => {
            return SendOutcome::at(Disposition::Waiting, Place::Source, "source remains open");
        }
        Ok(LeaseAttempt::Acquired(value)) => value,
        Err(error) => {
            return SendOutcome::at(
                Disposition::Returned,
                Place::Source,
                format!(
                    "service could not acquire the exclusive lease: {error}; ask the administrator to repair its lease access"
                ),
            );
        }
    };
    match same_source(&endpoints.outbox, &parties.source_name, &source, size) {
        Ok(true) => {}
        Ok(false) => {
            return SendOutcome::at(
                Disposition::Waiting,
                Place::Admission,
                "source size changed since admission; wait for the writer to close",
            );
        }
        Err(error) => return SendOutcome::at(Disposition::Returned, Place::Admission, error),
    }
    let pending_sent_file = match source.try_clone() {
        Ok(file) => file,
        Err(error) => return SendOutcome::at(Disposition::Returned, Place::Source, error),
    };
    let mut work = Work {
        endpoints: &endpoints,
        source: &source,
        parties,
        marker: MarkerState::Absent,
        receiving_created: false,
        delivered: false,
        source_state: SourceState::Untouched,
        size_changed: false,
        inbox_name: InboxNameState::Named,
    };
    let result = perform(&mut work, &lease, size);
    let pending_inbox = format!(
        "accounts/{}/inbox/{}",
        parties.recipient,
        parties.receiving()
    );
    let mut outcome = match result {
        Ok(()) if work.inbox_name == InboxNameState::Pending => SendOutcome::at(
            Disposition::CompletionPending,
            Place::Delivery,
            format!("final name pending in recipient inbox at {pending_inbox}"),
        ),
        Ok(()) => SendOutcome::at(Disposition::Complete, Place::SenderCustody, "sent"),
        Err((place, reason)) if work.delivered => SendOutcome::at(
            Disposition::CompletionPending,
            place,
            if work.inbox_name == InboxNameState::Pending {
                format!("{reason}; final name pending in recipient inbox at {pending_inbox}")
            } else {
                reason
            },
        ),
        Err((place, reason)) => match work.rollback() {
            Ok(()) if work.size_changed => SendOutcome::at(Disposition::Waiting, place, reason),
            Ok(()) => SendOutcome::at(Disposition::Returned, place, reason),
            Err(ReturnError::Returned(sync_error)) => SendOutcome::at(
                Disposition::Returned,
                place,
                format!("{reason}; source returned but its sync failed: {sync_error}"),
            ),
            Err(ReturnError::Protected(cleanup)) => SendOutcome::at(
                Disposition::ProtectedForRepair,
                place,
                format!("{reason}; cleanup: {cleanup}"),
            ),
        },
    };
    if outcome.disposition == Disposition::CompletionPending
        && outcome.place == Place::SenderCustody
    {
        outcome.pending_sent_file = Some(pending_sent_file);
    }
    // Closing the source right after this ends any lease left. A release that fails,
    // as it does once the kernel has broken the lease, changes nothing on disk.
    let _release = lease.release();
    outcome
}

#[cfg(test)]
mod tests {
    use super::super::node_provision::NodeProvisioner;
    use super::super::node_registration::NodeRegistration;
    use super::super::node_resolver::AccountDatabase;
    use super::*;
    use std::collections::BTreeMap;
    use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Database(BTreeMap<String, Identity>);

    impl AccountDatabase for Database {
        fn identity(&self, name: &str) -> Result<Option<Identity>, String> {
            Ok(self.0.get(name).copied())
        }
    }

    struct Fixture {
        root: std::path::PathBuf,
        resolver: NodeResolver,
    }

    impl Fixture {
        fn resolver() -> NodeResolver {
            let text = "recipients = 'open'\naccounts = [{name='sender.team',uid=0},{name='reader.team',uid=1003}]";
            Self::resolver_with(text)
        }

        fn resolver_with(text: &str) -> NodeResolver {
            let registration =
                NodeRegistration::parse("fixture", text.as_bytes()).expect("registration");
            let service = Identity {
                uid: 1001,
                gid: 1001,
            };
            let database = Database(BTreeMap::from([
                ("superloop-node-mail".to_owned(), service),
                ("sender.team".to_owned(), Identity { uid: 0, gid: 0 }),
                (
                    "reader.team".to_owned(),
                    Identity {
                        uid: 1003,
                        gid: 1003,
                    },
                ),
            ]));
            NodeResolver::new(registration, &database, service).expect("resolver")
        }

        fn new(bytes: &[u8]) -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            assert!(nix::unistd::geteuid().is_root());
            let root = std::env::temp_dir().join(format!(
                "node-mail-send-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&root).expect("spool");
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o711))
                .expect("spool mode");
            std::fs::create_dir(root.join("accounts")).expect("accounts");
            std::fs::set_permissions(
                root.join("accounts"),
                std::fs::Permissions::from_mode(0o711),
            )
            .expect("accounts mode");
            let resolver = Self::resolver();
            let service = resolver.service();
            NodeProvisioner::open(&root)
                .expect("provisioner")
                .prepare_all(&resolver)
                .expect("mailboxes");
            let source_path = root.join("accounts/sender.team/outbox/reader.team.note-1.letter");
            std::fs::write(&source_path, bytes).expect("source bytes");
            let source = File::options()
                .read(true)
                .write(true)
                .open(&source_path)
                .expect("source");
            fchmod(&source, Mode::from_bits_truncate(0o600)).expect("source mode");
            acl::install(&source, service.uid, false).expect("source read grant");
            fchown(&source, Some(Uid::from_raw(0)), Some(Gid::from_raw(0))).expect("source owner");
            source.sync_all().expect("source sync");
            drop(source);
            Self { root, resolver }
        }

        fn parties(&self) -> Parties {
            Parties::new(&self.resolver, "sender.team", "reader.team.note-1.letter")
                .expect("parties")
        }

        fn source(&self) -> std::path::PathBuf {
            self.root
                .join("accounts/sender.team/outbox/reader.team.note-1.letter")
        }

        fn inbox(&self) -> std::path::PathBuf {
            self.root.join("accounts/reader.team/inbox")
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.root));
        }
    }

    const SEND_STOPS: &[&str] = &[
        "source-taken-owner",
        "source-mode",
        "source-taken",
        "outbox-source",
        "marker-created",
        "marker-owned",
        "marker-grants-removed",
        "marker-mode",
        "source-grants-removed",
        "source-grant-synced",
        "receiving-created",
        "receiving-owned",
        "receiving-reserved",
        "inbox-reserved",
        "marker-moved",
        "sent-marker",
        "outbox-marker-moved",
        "copy-partial",
        "copy-complete",
        "receiving-bytes",
        "receiving-given-owner",
        "receiving-given",
        "inbox-named",
        "inbox-delivered",
        "source-replaced-marker",
        "sent-source",
        "outbox-source-moved",
        "sent-final-named",
        "sent-named",
        "sent-owner",
        "sent-letter",
    ];
    const ROLLBACK_STOPS: &[&str] = &[
        "rollback-marker-removed",
        "rollback-marker-directory",
        "rollback-receiving-removed",
        "rollback-inbox",
        "source-return-mode",
        "source-return-grant",
        "source-return-owner",
        "source-return",
    ];

    fn stop_child(point: &str, rollback: bool, fixture: &Fixture) {
        let output =
            std::process::Command::new(std::env::current_exe().expect("node mail test image"))
                .arg("--exact")
                .arg("mail::node_sending::tests::sending_restart_interprets_each_folder_state")
                .arg("--ignored")
                .arg("--nocapture")
                .env("NODE_RECOVERY_CHILD", "1")
                .env("NODE_RECOVERY_ROOT", &fixture.root)
                .env("NODE_SEND_STOP", point)
                .env("NODE_RECOVERY_ROLLBACK", if rollback { "1" } else { "0" })
                .output()
                .expect("isolated sender");
        assert_eq!(output.status.code(), Some(73), "stop {point}: {output:?}");
    }

    fn stop_recovery(point: &str, fixture: &Fixture) {
        let output =
            std::process::Command::new(std::env::current_exe().expect("node mail test image"))
                .arg("--exact")
                .arg("mail::node_sending::tests::sending_restart_interprets_each_folder_state")
                .arg("--ignored")
                .arg("--nocapture")
                .env("NODE_RECOVERY_CHILD", "1")
                .env("NODE_RECOVERY_RUN", "1")
                .env("NODE_RECOVERY_ROOT", &fixture.root)
                .env("NODE_SEND_STOP", point)
                .output()
                .expect("isolated recovery");
        assert_eq!(output.status.code(), Some(73), "stop {point}: {output:?}");
    }

    #[allow(clippy::exit)]
    fn child_send() {
        if std::env::var_os("NODE_RECOVERY_CHILD").is_none() {
            return;
        }
        let root =
            std::path::PathBuf::from(std::env::var_os("NODE_RECOVERY_ROOT").expect("spool path"));
        if std::env::var_os("NODE_RECOVERY_RUN").is_some() {
            drop(recover(&root, &Fixture::resolver()));
            std::process::exit(91);
        }
        if std::env::var("NODE_RECOVERY_ROLLBACK").is_ok_and(|value| value == "1") {
            let source = root.join("accounts/sender.team/outbox/reader.team.note-1.letter");
            AFTER_COPY.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    let result = std::thread::spawn(move || {
                        File::options()
                            .write(true)
                            .custom_flags(libc::O_NONBLOCK)
                            .open(source)
                    })
                    .join()
                    .expect("opener thread");
                    assert_eq!(result.unwrap_err().raw_os_error(), Some(libc::EWOULDBLOCK));
                }));
            });
        }
        let resolver = Fixture::resolver();
        let parties =
            Parties::new(&resolver, "sender.team", "reader.team.note-1.letter").expect("parties");
        drop(send(&root, &parties));
        std::process::exit(91);
    }

    fn normalize_fixture_work(fixture: &Fixture) {
        for path in [
            fixture
                .root
                .join("accounts/sender.team/outbox/sending-reader.team.note-1.letter"),
            fixture
                .root
                .join("accounts/sender.team/sent/sending-reader.team.note-1.letter"),
            fixture
                .root
                .join("accounts/reader.team/inbox/receiving-sender.team.note-1.letter"),
        ] {
            if path.exists() && std::fs::metadata(&path).expect("work entry").uid() == 0 {
                let file = File::options()
                    .read(true)
                    .write(true)
                    .open(&path)
                    .expect("work file");
                change_owner(
                    &file,
                    Identity {
                        uid: 1001,
                        gid: 1001,
                    },
                    "fixture-service-owner",
                )
                .expect("fixture service owner");
            }
        }
    }

    fn assert_no_false_sent(fixture: &Fixture) {
        let sent = fixture.root.join("accounts/sender.team/sent");
        let has_final = std::fs::read_dir(sent)
            .expect("sent directory")
            .map(|entry| entry.expect("sent entry").file_name())
            .any(|name| final_delivery_name(name.to_str().expect("sent name")));
        if has_final {
            let inbox = std::fs::read_dir(fixture.inbox())
                .expect("inbox")
                .map(|entry| entry.expect("inbox entry").path())
                .any(|path| std::fs::metadata(path).expect("inbox file").uid() == 1003);
            assert!(inbox, "sent final name requires delivered recipient file");
        }
    }

    fn assert_finished_after_restart(fixture: &Fixture, point: &str) {
        let sent = fixture.root.join("accounts/sender.team/sent");
        let completed: Vec<_> = std::fs::read_dir(sent)
            .expect("sent directory")
            .map(|entry| entry.expect("sent entry").path())
            .filter(|path| {
                final_delivery_name(path.file_name().expect("name").to_str().expect("utf8"))
            })
            .collect();
        assert_eq!(completed.len(), 1, "stop {point}: one final sent letter");
        assert_eq!(
            std::fs::metadata(&completed[0]).expect("sent owner").uid(),
            0
        );
        assert!(
            !fixture.source().exists(),
            "stop {point}: source left in outbox"
        );
        assert!(
            std::fs::read_dir(fixture.inbox())
                .expect("inbox")
                .map(|entry| entry.expect("inbox entry").path())
                .any(|path| std::fs::metadata(path).expect("inbox owner").uid() == 1003),
            "stop {point}: recipient has no delivery"
        );
    }

    fn assert_returned_after_restart(fixture: &Fixture, point: &str) {
        let source = fixture.source();
        assert_eq!(
            std::fs::metadata(&source).expect("returned source").uid(),
            0,
            "stop {point}"
        );
        let held = File::open(&source).expect("returned source descriptor");
        assert!(
            acl::submission_grant_present(&held, fixture.resolver.service().uid).expect("grant")
        );
        assert!(
            std::fs::read_dir(fixture.root.join("accounts/sender.team/sent"))
                .expect("sent directory")
                .next()
                .is_none(),
            "stop {point}: false sent"
        );
    }

    /// A child stops at every persistent sending boundary; the parent reads the folders anew.
    /// ´claim:loophome:sending-restart-interprets-each-folder-state´
    /// ´test:unit:sending-restart-interprets-each-folder-state´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    #[allow(clippy::too_many_lines)]
    fn sending_restart_interprets_each_folder_state() {
        if std::env::var_os("NODE_RECOVERY_CHILD").is_some() {
            child_send();
        }
        for point in SEND_STOPS {
            let fixture = Fixture::new(&vec![7; 70_000]);
            stop_child(point, false, &fixture);
            normalize_fixture_work(&fixture);
            let events = recover(&fixture.root, &fixture.resolver).expect("reconcile");
            assert!(
                !events
                    .iter()
                    .any(|event| event.outcome.disposition == Disposition::ProtectedForRepair),
                "stop {point}: {events:?}"
            );
            assert_no_false_sent(&fixture);
            assert_finished_after_restart(&fixture, point);
        }

        let recovery_finish = Fixture::new(b"finish a stopped sent name");
        stop_child("source-replaced-marker", false, &recovery_finish);
        normalize_fixture_work(&recovery_finish);
        stop_recovery("recovery-sent-final-named", &recovery_finish);
        let events = recover(&recovery_finish.root, &recovery_finish.resolver)
            .expect("finish after recovery stop");
        assert!(
            events
                .iter()
                .all(|event| { event.outcome.disposition != Disposition::ProtectedForRepair }),
            "{events:?}"
        );
        assert_finished_after_restart(&recovery_finish, "recovery-sent-final-named");

        let masked = Fixture::new(b"grant still in raw access list");
        let marker = masked
            .root
            .join("accounts/sender.team/sent/sending-reader.team.note-1.letter");
        std::fs::rename(masked.source(), &marker).expect("sender moves before take");
        let held = File::options()
            .read(true)
            .write(true)
            .open(&marker)
            .expect("moved source");
        change_owner(&held, masked.resolver.service(), "fixture-service-owner")
            .expect("take source");
        fchmod(&held, Mode::from_bits_truncate(0o600)).expect("mask grant");
        assert!(
            acl::submission_grant_present(&held, masked.resolver.service().uid).expect("raw grant")
        );
        let events = recover(&masked.root, &masked.resolver).expect("grant recovery");
        assert!(
            !events
                .iter()
                .any(|event| event.outcome.disposition == Disposition::ProtectedForRepair),
            "{events:?}"
        );
        assert_no_false_sent(&masked);

        let foreign_acl = Fixture::new(b"unexpected access list");
        let file = File::options()
            .read(true)
            .write(true)
            .open(foreign_acl.source())
            .expect("source with unexpected access list");
        acl::install(&file, 1002, false).expect("different named user");
        assert!(acl::submission_grant_present(&file, foreign_acl.resolver.service().uid).is_err());

        let occupied_marker = Fixture::new(b"marker has no usable contents");
        let marker = occupied_marker
            .root
            .join("accounts/sender.team/outbox/sending-reader.team.note-1.letter");
        std::fs::write(&marker, b"not an empty marker").expect("occupied marker");
        let held = File::options()
            .read(true)
            .write(true)
            .open(&marker)
            .expect("held marker");
        change_owner(
            &held,
            occupied_marker.resolver.service(),
            "fixture-marker-owner",
        )
        .expect("marker custody");
        fchmod(&held, Mode::from_bits_truncate(0o600)).expect("marker mode");
        drop(held);
        std::fs::remove_file(occupied_marker.source()).expect("remove fixture source");
        let events = recover(&occupied_marker.root, &occupied_marker.resolver)
            .expect("protect changed marker");
        assert!(
            events.iter().any(|event| {
                event.outcome.disposition == Disposition::ProtectedForRepair
                    && event.outcome.reason.contains("marker has bytes")
            }),
            "{events:?}"
        );
        assert!(marker.exists(), "uncertain marker remains for repair");

        let unprovisioned = Fixture::new(b"ordinary undeliverable submission");
        std::fs::remove_dir_all(unprovisioned.root.join("accounts/reader.team"))
            .expect("remove unused recipient root");
        let events = recover(&unprovisioned.root, &unprovisioned.resolver)
            .expect("ordinary submission remains admissible");
        assert!(events.iter().any(|event| {
            event.outcome.disposition == Disposition::Waiting
                && event.name == "reader.team.note-1.letter"
        }));
        assert!(unprovisioned.source().exists());

        let withdrawn_sender = Fixture::new(b"retained sender work");
        stop_child("receiving-created", false, &withdrawn_sender);
        normalize_fixture_work(&withdrawn_sender);
        NodeProvisioner::open(&withdrawn_sender.root)
            .expect("provisioner")
            .seal(&withdrawn_sender.resolver, "sender.team")
            .expect("seal sender");
        let without_sender = Fixture::resolver_with(
            "recipients = 'open'\naccounts = [{name='reader.team',uid=1003}]",
        );
        let events = recover(&withdrawn_sender.root, &without_sender).expect("withdrawn sender");
        assert!(
            events
                .iter()
                .any(|event| event.outcome.disposition == Disposition::ProtectedForRepair),
            "{events:?}"
        );
        assert_eq!(
            std::fs::metadata(withdrawn_sender.source())
                .expect("retained source")
                .uid(),
            1001
        );
        assert!(
            !withdrawn_sender
                .inbox()
                .join("receiving-sender.team.note-1.letter")
                .exists()
        );

        let withdrawn_recipient = Fixture::new(b"return to active sender");
        stop_child("receiving-created", false, &withdrawn_recipient);
        normalize_fixture_work(&withdrawn_recipient);
        NodeProvisioner::open(&withdrawn_recipient.root)
            .expect("provisioner")
            .seal(&withdrawn_recipient.resolver, "reader.team")
            .expect("seal recipient");
        let without_recipient =
            Fixture::resolver_with("recipients = 'open'\naccounts = [{name='sender.team',uid=0}]");
        let events =
            recover(&withdrawn_recipient.root, &without_recipient).expect("withdrawn recipient");
        assert!(
            events
                .iter()
                .any(|event| event.outcome.disposition == Disposition::Returned),
            "{events:?}"
        );
        assert_eq!(
            std::fs::metadata(withdrawn_recipient.source())
                .expect("returned source")
                .uid(),
            0
        );
        assert!(
            !withdrawn_recipient
                .inbox()
                .join("receiving-sender.team.note-1.letter")
                .exists()
        );
        let reason = withdrawn_recipient
            .root
            .join("accounts/sender.team/outbox/reader.team.note-1.letter.error");
        let reason_file = File::open(&reason).expect("reason file");
        assert_eq!(reason_file.metadata().expect("reason owner").uid(), 1001);
        acl::verify(&reason_file, 0, false).expect("sender read grant");
        assert!(
            std::fs::read_to_string(reason)
                .expect("reason")
                .contains("This attempt was not delivered.")
        );
    }

    /// Cleanup precedes giving the source back at every stopped rollback operation.
    /// ´claim:loophome:sending-rollback-precedes-source-return´
    /// ´test:unit:sending-rollback-precedes-source-return´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn sending_rollback_precedes_source_return() {
        for point in ROLLBACK_STOPS {
            let fixture = Fixture::new(b"rollback before source return");
            stop_child(point, true, &fixture);
            normalize_fixture_work(&fixture);
            let events = recover(&fixture.root, &fixture.resolver).expect("reconcile rollback");
            assert!(
                !events
                    .iter()
                    .any(|event| event.outcome.disposition == Disposition::ProtectedForRepair),
                "stop {point}: {events:?}"
            );
            assert_no_false_sent(&fixture);
            if matches!(*point, "source-return-owner" | "source-return") {
                assert_returned_after_restart(&fixture, point);
            } else {
                assert_finished_after_restart(&fixture, point);
            }
        }
    }

    /// A reused name waits for completion of the older source's sent marker.
    /// ´claim:loophome:sending-restart-handles-reused-submission-name´
    /// ´test:unit:sending-restart-handles-reused-submission-name´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn sending_restart_handles_reused_submission_name() {
        let fixture = Fixture::new(b"older delivery");
        stop_child("source-replaced-marker", false, &fixture);
        std::fs::write(fixture.source(), b"new submission with the same name").expect("new source");
        let source = File::options()
            .read(true)
            .write(true)
            .open(fixture.source())
            .expect("source");
        fchmod(&source, Mode::from_bits_truncate(0o600)).expect("source mode");
        acl::install(&source, fixture.resolver.service().uid, false).expect("submission grant");
        source.sync_all().expect("source sync");
        drop(source);
        let events = recover(&fixture.root, &fixture.resolver).expect("reconcile older delivery");
        assert!(
            events
                .iter()
                .any(|event| event.outcome.disposition == Disposition::Waiting),
            "{events:?}"
        );
        assert_eq!(
            std::fs::read(fixture.source()).expect("new source"),
            b"new submission with the same name"
        );
        assert_no_false_sent(&fixture);
        let outcome = send(&fixture.root, &fixture.parties());
        assert_eq!(outcome.disposition, Disposition::Complete, "{outcome:?}");

        let collision = Fixture::new(b"delivery may already have happened");
        stop_child("inbox-delivered", false, &collision);
        normalize_fixture_work(&collision);
        NodeProvisioner::open(&collision.root)
            .expect("provisioner")
            .seal(&collision.resolver, "reader.team")
            .expect("seal recipient");
        let direct = collision
            .root
            .join("accounts/sender.team/outbox/reader.team.note-1.letter.error");
        std::fs::write(&direct, b"actor-owned name").expect("actor collision");
        let without_recipient =
            Fixture::resolver_with("recipients = 'open'\naccounts = [{name='sender.team',uid=0}]");
        let events = recover(&collision.root, &without_recipient).expect("collision recovery");
        assert!(
            events.iter().any(|event| event.may_have_delivered
                && event.outcome.disposition == Disposition::Returned),
            "{events:?}"
        );
        assert_eq!(
            std::fs::read(&direct).expect("actor file"),
            b"actor-owned name"
        );
        let outbox = collision.root.join("accounts/sender.team/outbox");
        let reason = std::fs::read_dir(outbox)
            .expect("outbox")
            .map(|entry| entry.expect("entry").path())
            .find(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().starts_with("reason-"))
            })
            .expect("noncolliding reason");
        let reason_file = File::open(&reason).expect("noncolliding reason file");
        assert_eq!(reason_file.metadata().expect("reason owner").uid(), 1001);
        acl::verify(&reason_file, 0, false).expect("sender read grant");
        assert!(
            std::fs::read_to_string(reason)
                .expect("reason text")
                .contains("may have delivered")
        );
    }

    /// A competing open changes the held lease before the sender gives bytes.
    /// ´claim:loophome:sending-rechecks-lease-after-copy´
    /// ´test:unit:sending-rechecks-lease-after-copy´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn sending_rechecks_lease_after_copy() {
        let fixture = Fixture::new(b"lease guarded bytes");
        let source = fixture.source();
        AFTER_COPY.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                let result = std::thread::spawn(move || {
                    File::options()
                        .write(true)
                        .custom_flags(libc::O_NONBLOCK)
                        .open(source)
                })
                .join()
                .expect("opener thread");
                assert_eq!(result.unwrap_err().raw_os_error(), Some(libc::EWOULDBLOCK));
            }));
        });
        let outcome = send(&fixture.root, &fixture.parties());
        assert_eq!(outcome.disposition, Disposition::Returned, "{outcome:?}");
        assert_eq!(outcome.place, Place::Copy, "{outcome:?}");
        assert_eq!(
            std::fs::metadata(fixture.source())
                .expect("returned source")
                .uid(),
            0
        );

        let substituted = Fixture::new(b"original inode");
        let source = substituted.source();
        AFTER_OPEN.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                std::fs::rename(&source, source.with_extension("held"))
                    .expect("move opened source");
                std::fs::write(&source, b"replacement inode").expect("replace source name");
            }));
        });
        let outcome = send(&substituted.root, &substituted.parties());
        assert_eq!(outcome.disposition, Disposition::Returned, "{outcome:?}");
        assert_eq!(outcome.place, Place::Admission, "{outcome:?}");
        assert!(outcome.reason.contains("identity"), "{outcome:?}");
    }

    /// An error after giving cannot report the source as unsent.
    /// ´claim:loophome:sending-delivers-before-sent´
    /// ´test:unit:sending-delivers-before-sent´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn sending_delivers_before_sent() {
        let fixture = Fixture::new(b"delivered before sender completion");
        BEFORE_SENT.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(|| {
                Err("injected sender completion failure".to_owned())
            }));
        });
        let outcome = send(&fixture.root, &fixture.parties());
        assert_eq!(
            outcome.disposition,
            Disposition::CompletionPending,
            "{outcome:?}"
        );
        assert_eq!(outcome.place, Place::SentSource);
        let names: Vec<_> = std::fs::read_dir(fixture.inbox())
            .expect("inbox")
            .map(|entry| entry.expect("entry").path())
            .collect();
        assert_eq!(names.len(), 1);
        assert_eq!(
            std::fs::metadata(&names[0])
                .expect("delivered letter")
                .uid(),
            1003
        );
        assert_eq!(
            std::fs::read(&names[0]).expect("delivered bytes"),
            b"delivered before sender completion"
        );
        let marker = fixture
            .root
            .join("accounts/sender.team/sent/sending-reader.team.note-1.letter");
        assert_eq!(std::fs::metadata(&marker).expect("empty marker").len(), 0);
        assert_eq!(
            std::fs::metadata(fixture.source())
                .expect("outbox source")
                .uid(),
            1001
        );

        let lease_broken = Fixture::new(b"delivered despite later lease break");
        let source = lease_broken.source();
        BEFORE_SENT.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                let result = std::thread::spawn(move || {
                    File::options()
                        .write(true)
                        .custom_flags(libc::O_NONBLOCK)
                        .open(source)
                })
                .join()
                .expect("opener thread");
                assert_eq!(result.unwrap_err().raw_os_error(), Some(libc::EWOULDBLOCK));
                Ok(())
            }));
        });
        let outcome = send(&lease_broken.root, &lease_broken.parties());
        assert_eq!(outcome.disposition, Disposition::Complete, "{outcome:?}");
    }

    /// The actual send syncs each file and directory before its next transition.
    /// ´claim:loophome:sending-orders-syncs´
    /// ´test:unit:sending-orders-syncs´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    #[allow(clippy::too_many_lines)]
    fn sending_orders_syncs() {
        for bytes in [
            Vec::new(),
            vec![0, 255, 1, 0],
            vec![7; usize::try_from(MAX_LETTER_BYTES).expect("bounded size")],
        ] {
            let fixture = Fixture::new(&bytes);
            TRACE.with(|trace| trace.borrow_mut().clear());
            let outcome = send(&fixture.root, &fixture.parties());
            assert_eq!(outcome.disposition, Disposition::Complete, "{outcome:?}");
            let trace = TRACE.with(|trace| trace.borrow().clone());
            let mut expected = vec![
                "source-taken-owner",
                "source-mode",
                "source-taken",
                "outbox-source",
                "marker-created",
                "marker-owned",
                "marker-grants-removed",
                "marker-mode",
                "source-grants-removed",
                "source-grant-synced",
                "receiving-created",
                "receiving-owned",
            ];
            if !bytes.is_empty() {
                expected.push("receiving-reserved");
            }
            expected.extend([
                "inbox-reserved",
                "marker-moved",
                "sent-marker",
                "outbox-marker-moved",
            ]);
            if !bytes.is_empty() {
                expected.push("copy-partial");
            }
            expected.extend([
                "copy-complete",
                "receiving-bytes",
                "receiving-given-owner",
                "receiving-given",
                "inbox-named",
                "inbox-delivered",
                "source-replaced-marker",
                "sent-source",
                "outbox-source-moved",
                "sent-final-named",
                "sent-named",
                "sent-owner",
                "sent-letter",
            ]);
            assert_eq!(trace, expected);
            let inbox: Vec<_> = std::fs::read_dir(fixture.inbox())
                .expect("inbox")
                .map(|entry| entry.expect("entry").path())
                .collect();
            assert_eq!(inbox.len(), 1);
            assert_eq!(std::fs::read(&inbox[0]).expect("delivered bytes"), bytes);
        }

        let bounded = Fixture::new(b"inbox naming is bounded");
        FRESH_COLLISIONS.with(|count| count.set(FRESH_NAME_ATTEMPTS));
        let outcome = send(&bounded.root, &bounded.parties());
        FRESH_COLLISIONS.with(|count| count.set(0));
        assert_eq!(
            outcome.disposition,
            Disposition::CompletionPending,
            "{outcome:?}"
        );
        assert_eq!(outcome.place, Place::Delivery);
        assert!(
            outcome
                .reason
                .contains("accounts/reader.team/inbox/receiving-sender.team.note-1.letter"),
            "{outcome:?}"
        );
        let receiving = bounded.inbox().join("receiving-sender.team.note-1.letter");
        assert_eq!(
            std::fs::metadata(&receiving)
                .expect("given receiving file")
                .uid(),
            1003
        );
        assert!(
            std::fs::read_dir(bounded.root.join("accounts/sender.team/sent"))
                .expect("sender sent directory")
                .any(|entry| std::fs::metadata(entry.expect("sent entry").path())
                    .expect("sent file")
                    .uid()
                    == 0)
        );
        recover(&bounded.root, &bounded.resolver).expect("finish inbox naming");
        assert!(!receiving.exists());

        let occupied = Fixture::new(b"source kept on collision");
        let marker = occupied
            .root
            .join("accounts/sender.team/outbox/sending-reader.team.note-1.letter");
        std::fs::write(&marker, b"previous attempt").expect("occupied marker");
        let outcome = send(&occupied.root, &occupied.parties());
        assert_eq!(outcome.disposition, Disposition::Returned, "{outcome:?}");
        assert_eq!(outcome.place, Place::OutboxMarker, "{outcome:?}");
        assert_eq!(
            std::fs::read(marker).expect("unreplaced marker"),
            b"previous attempt"
        );

        let pending = Fixture::new(b"held while older marker stands");
        let marker = pending
            .root
            .join("accounts/sender.team/sent/sending-reader.team.note-1.letter");
        std::fs::write(&marker, b"older attempt").expect("sent marker");
        let outcome = send(&pending.root, &pending.parties());
        assert_eq!(outcome.disposition, Disposition::Waiting, "{outcome:?}");
        assert_eq!(outcome.place, Place::Admission);
        assert_eq!(
            std::fs::read(pending.source()).expect("source"),
            b"held while older marker stands"
        );

        let renamed = Fixture::new(b"name moved at takeover");
        let source = renamed.source();
        let renamed_path = renamed
            .root
            .join("accounts/sender.team/sent/sending-reader.team.note-1.letter");
        let moved_path = renamed_path.clone();
        BEFORE_TAKE.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                std::fs::rename(source, moved_path).expect("move source before take");
            }));
        });
        let outcome = send(&renamed.root, &renamed.parties());
        assert_eq!(outcome.disposition, Disposition::Returned, "{outcome:?}");
        assert_eq!(outcome.place, Place::Source);
        assert_eq!(
            std::fs::metadata(&renamed_path)
                .expect("renamed source")
                .uid(),
            0
        );
        assert_eq!(
            std::fs::read(&renamed_path).expect("renamed bytes"),
            b"name moved at takeover"
        );

        let late = Fixture::new(b"name changed after first check");
        let source = late.source();
        let moved = late
            .root
            .join("accounts/sender.team/outbox/moved-by-sender");
        let moved_by_hook = moved.clone();
        AFTER_FIRST_NAME.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                std::fs::rename(source, moved_by_hook).expect("late source rename");
            }));
        });
        let outcome = send(&late.root, &late.parties());
        assert_eq!(outcome.disposition, Disposition::Returned, "{outcome:?}");
        assert_eq!(outcome.place, Place::OutboxMarker, "{outcome:?}");
        assert_eq!(std::fs::metadata(&moved).expect("returned source").uid(), 0);
        assert!(
            std::fs::read_dir(late.root.join("accounts/sender.team/sent"))
                .expect("sent directory")
                .next()
                .is_none()
        );

        let changed = Fixture::new(b"original size");
        let source = changed.source();
        AFTER_OPEN.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                std::fs::write(source, b"a different size").expect("change source size");
            }));
        });
        let outcome = send(&changed.root, &changed.parties());
        assert_eq!(outcome.disposition, Disposition::Waiting, "{outcome:?}");
        assert_eq!(
            std::fs::metadata(changed.source())
                .expect("waiting source")
                .uid(),
            0
        );

        let failed_sync = Fixture::new(b"return stays with sender");
        let source = failed_sync.source();
        let moved = failed_sync
            .root
            .join("accounts/sender.team/outbox/moved-before-take");
        let moved_by_hook = moved.clone();
        BEFORE_TAKE.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                std::fs::rename(source, moved_by_hook).expect("move before take");
            }));
        });
        FAIL_SYNC.with(|slot| *slot.borrow_mut() = Some("source-return"));
        let outcome = send(&failed_sync.root, &failed_sync.parties());
        assert_eq!(outcome.disposition, Disposition::Returned, "{outcome:?}");
        assert!(outcome.reason.contains("sync failed"), "{outcome:?}");
        assert_eq!(std::fs::metadata(&moved).expect("returned owner").uid(), 0);
        let file = File::open(&moved).expect("returned file");
        assert!(
            acl::submission_grant_present(&file, failed_sync.resolver.service().uid)
                .expect("returned grant")
        );

        let sealed = Fixture::new(b"not delivered to a sealed mailbox");
        NodeProvisioner::open(&sealed.root)
            .expect("provisioner")
            .seal(&sealed.resolver, "reader.team")
            .expect("seal recipient");
        let outcome = send(&sealed.root, &sealed.parties());
        assert_eq!(outcome.disposition, Disposition::Returned, "{outcome:?}");
        assert_eq!(outcome.place, Place::Admission, "{outcome:?}");
        assert!(outcome.reason.contains("sealed"), "{outcome:?}");
    }

    /// A lost hint causes a fresh checked pass over registered outboxes.
    /// ´claim:loophome:node-watch-reconciles-overflow´
    /// ´test:unit:node-watch-reconciles-overflow´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn node_watch_reconciles_overflow() {
        use super::super::node_observation::NodeObservation;
        let fixture = Fixture::new(b"first letter");
        let mut owner = NodeObservation::new(fixture.root.clone(), Fixture::resolver());
        let now = MonotonicInstant::now();
        let first = owner.start(now).expect("start pass");
        assert!(
            first
                .attempts
                .iter()
                .any(|attempt| { attempt.outcome.disposition == Disposition::Complete })
        );

        let next = fixture
            .root
            .join("accounts/sender.team/outbox/reader.team.note-2.letter");
        std::fs::write(&next, b"second letter").expect("new submission");
        let held = File::options()
            .read(true)
            .write(true)
            .open(&next)
            .expect("new source");
        fchmod(&held, Mode::from_bits_truncate(0o600)).expect("new source mode");
        acl::install(&held, fixture.resolver.service().uid, false).expect("service read grant");
        held.sync_all().expect("new source sync");
        drop(held);
        let pass = owner.overflow(now).expect("overflow pass");
        assert!(
            pass.attempts.iter().any(|attempt| {
                attempt.name == "reader.team.note-2.letter"
                    && attempt.outcome.disposition == Disposition::Complete
            }),
            "{pass:?}"
        );
    }

    /// A held source retries by its deadline without scanning other mailboxes.
    /// ´claim:loophome:node-retry-tracks-only-known-work´
    /// ´test:unit:node-retry-tracks-only-known-work´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn node_retry_tracks_only_known_work() {
        use super::super::node_observation::NodeObservation;
        let fixture = Fixture::new(b"wait for a reader");
        let reader = File::open(fixture.source()).expect("held read");
        let mut owner = NodeObservation::new(fixture.root.clone(), Fixture::resolver());
        let now = MonotonicInstant::now();
        let first = owner.start(now).expect("start pass");
        assert!(
            first
                .attempts
                .iter()
                .any(|attempt| { attempt.outcome.disposition == Disposition::Waiting }),
            "{first:?}"
        );
        let scans = mail_io::NAME_SCANS.with(std::cell::Cell::get);
        for _ in 0..4 {
            let hinted = owner.observe(now).expect("own read-close hint");
            assert!(
                hinted.attempts.is_empty(),
                "read-close retried early: {hinted:?}"
            );
        }
        assert_eq!(mail_io::NAME_SCANS.with(std::cell::Cell::get), scans);
        let still_held = owner
            .tick(now + Duration::from_secs(1))
            .expect("known retry");
        assert!(
            still_held
                .attempts
                .iter()
                .any(|attempt| { attempt.outcome.disposition == Disposition::Waiting }),
            "{still_held:?}"
        );
        assert_eq!(mail_io::NAME_SCANS.with(std::cell::Cell::get), scans);
        for _ in 0..4 {
            let hinted = owner
                .observe(now + Duration::from_secs(1))
                .expect("retry read-close hint");
            assert!(
                hinted.attempts.is_empty(),
                "read-close retried early: {hinted:?}"
            );
        }
        assert_eq!(mail_io::NAME_SCANS.with(std::cell::Cell::get), scans);
        drop(reader);
        let after_close = owner
            .tick(now + Duration::from_secs(3))
            .expect("bounded retry after read close");
        assert!(
            after_close
                .attempts
                .iter()
                .any(|attempt| { attempt.outcome.disposition == Disposition::Complete }),
            "{after_close:?}"
        );
    }

    fn reload_database() -> Database {
        Database(BTreeMap::from([
            (
                "superloop-node-mail".to_owned(),
                Identity {
                    uid: 1001,
                    gid: 1001,
                },
            ),
            ("sender.team".to_owned(), Identity { uid: 0, gid: 0 }),
            (
                "reader.team".to_owned(),
                Identity {
                    uid: 1003,
                    gid: 1003,
                },
            ),
            (
                "third.team".to_owned(),
                Identity {
                    uid: 1004,
                    gid: 1004,
                },
            ),
        ]))
    }

    /// A withdrawn sender's held-open source remains its own while admission changes.
    /// ´claim:loophome:node-held-open-withdrawal-keeps-source´
    /// ´test:unit:node-held-open-withdrawal-keeps-source´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn node_held_open_withdrawal_keeps_source() {
        use super::super::node_observation::{NodeObservation, ReloadOutcome};
        let fixture = Fixture::new(b"held before withdrawal");
        let source = fixture.source();
        let reader = File::open(&source).expect("held source");
        let mut owner = NodeObservation::new(fixture.root.clone(), Fixture::resolver());
        let now = MonotonicInstant::now();
        assert!(
            owner
                .start(now)
                .expect("start")
                .attempts
                .iter()
                .any(|attempt| { attempt.outcome.disposition == Disposition::Waiting })
        );
        let file = fixture.root.join("registration.toml");
        std::fs::write(
            &file,
            b"recipients = 'open'\naccounts = [{name='reader.team',uid=1003}]",
        )
        .expect("withdrawn sender registration");
        assert!(matches!(
            owner.reload(&file, &reload_database(), fixture.resolver.service(), now),
            ReloadOutcome::Active { .. }
        ));
        drop(reader);
        let observed = owner.observe(now).expect("read-close after withdrawal");
        assert!(
            observed.attempts.is_empty(),
            "withdrawn source was attempted: {observed:?}"
        );
        assert!(
            owner
                .tick(now + Duration::from_secs(60))
                .expect("retry after withdrawal")
                .attempts
                .is_empty()
        );
        assert_eq!(
            std::fs::read(source).expect("source kept"),
            b"held before withdrawal"
        );
    }

    /// An invalid registration preserves admission; an unprepared valid one pauses it.
    /// ´claim:loophome:node-reload-preserves-valid-snapshot-on-refusal´
    /// ´test:unit:node-reload-preserves-valid-snapshot-on-refusal´
    #[test]
    #[allow(clippy::too_many_lines)]
    #[ignore = "requires namespace root with UID/GID 0, 1001, 1003 and 1004 mapped"]
    fn node_reload_preserves_valid_snapshot_on_refusal() {
        use super::super::node_observation::{NodeObservation, ReloadOutcome};
        let fixture = Fixture::new(b"reload admission");
        let mut owner = NodeObservation::new(fixture.root.clone(), Fixture::resolver());
        let now = MonotonicInstant::now();
        let file = fixture.root.join("registration.toml");
        std::fs::write(&file, b"invalid = true\n").expect("invalid candidate");
        match owner.reload(&file, &reload_database(), fixture.resolver.service(), now) {
            ReloadOutcome::Unchanged { diagnostic } => assert!(diagnostic.contains("registration")),
            other => panic!("invalid candidate changed admission: {other:?}"),
        }
        assert_eq!(owner.revision(), 0);
        assert!(owner.paused().is_none());
        let first = owner.start(now).expect("old snapshot still admits");
        assert!(
            first
                .attempts
                .iter()
                .any(|attempt| attempt.outcome.disposition == Disposition::Complete)
        );

        std::fs::remove_file(&file).expect("remove candidate");
        match owner.reload(&file, &reload_database(), fixture.resolver.service(), now) {
            ReloadOutcome::Paused { reason, .. } => assert!(reason.contains("registration read")),
            other => panic!("failed candidate read did not pause: {other:?}"),
        }
        assert_eq!(owner.revision(), 0);

        std::fs::write(&file, b"recipients = 'open'\naccounts = [{name='sender.team',uid=0},{name='reader.team',uid=1003},{name='third.team',uid=1004}]")
            .expect("unprepared candidate");
        match owner.reload(&file, &reload_database(), fixture.resolver.service(), now) {
            ReloadOutcome::Paused { reason, .. } => {
                assert!(reason.contains("third.team"), "{reason}");
            }
            other => panic!("unprepared candidate was admitted: {other:?}"),
        }
        assert!(owner.paused().is_some());
        assert_eq!(owner.revision(), 0);

        let waiting = fixture
            .root
            .join("accounts/sender.team/outbox/reader.team.note-2.letter");
        std::fs::write(&waiting, b"held through reload pause").expect("waiting source");
        let held = File::options()
            .read(true)
            .write(true)
            .open(&waiting)
            .expect("waiting file");
        fchmod(&held, Mode::from_bits_truncate(0o600)).expect("waiting mode");
        acl::install(&held, fixture.resolver.service().uid, false).expect("waiting grant");
        held.sync_all().expect("waiting sync");
        drop(held);
        for pass in [
            owner.start(now).expect("paused start"),
            owner.overflow(now).expect("paused overflow"),
            owner.observe(now).expect("paused observation"),
            owner
                .tick(now + Duration::from_secs(60))
                .expect("paused retry"),
        ] {
            assert!(pass.attempts.is_empty(), "paused admission: {pass:?}");
            assert!(waiting.exists(), "paused pass took a new submission");
            assert!(owner.paused().is_some());
        }

        std::fs::write(&file, b"recipients = 'open'\naccounts = [{name='sender.team',uid=0},{name='reader.team',uid=1003}]")
            .expect("restored registration");
        match owner.reload(&file, &reload_database(), fixture.resolver.service(), now) {
            ReloadOutcome::Active { revision, removed } => {
                assert_eq!(revision, 1);
                assert_eq!(removed.len(), 0);
            }
            other => panic!("prepared candidate did not resume: {other:?}"),
        }
        assert!(owner.paused().is_none());
        assert!(
            !waiting.exists(),
            "restored active snapshot admits waiting work"
        );
        let withdrawn = fixture.root.join("accounts/reader.team");
        let before = File::open(&withdrawn).expect("active root before removal");
        let before_state = acl::node_root_state(&before, fixture.resolver.service().uid, 1003)
            .expect("active root state");
        std::fs::write(
            &file,
            b"recipients = 'open'\naccounts = [{name='sender.team',uid=0}]",
        )
        .expect("withdrawn row");
        match owner.reload(&file, &reload_database(), fixture.resolver.service(), now) {
            ReloadOutcome::Active { revision, removed } => {
                assert_eq!(revision, 2);
                assert_eq!(removed, ["reader.team"]);
            }
            other => panic!("withdrawal did not activate: {other:?}"),
        }
        let after = File::open(&withdrawn).expect("unsealed root after removal");
        assert_eq!(
            acl::node_root_state(&after, fixture.resolver.service().uid, 1003)
                .expect("retained root state"),
            before_state,
            "reload must leave sealing to the administrator"
        );
        assert_eq!(
            owner.awaiting_seal().expect("current retained roots"),
            ["reader.team"]
        );
        let mut restarted = NodeObservation::new(
            fixture.root.clone(),
            Fixture::resolver_with("recipients = 'open'\naccounts = [{name='sender.team',uid=0}]"),
        );
        assert_eq!(
            restarted.awaiting_seal().expect("restarted retained roots"),
            ["reader.team"]
        );
        let draft =
            File::open(fixture.root.join("accounts/sender.team/draft")).expect("active draft");
        fchmod(&draft, Mode::from_bits_truncate(0o755)).expect("drift active folder");
        assert_eq!(
            restarted
                .awaiting_seal()
                .expect("retained roots despite active drift"),
            ["reader.team"]
        );
        assert!(
            restarted.start(now).is_err(),
            "active drift must pause admission"
        );
        assert!(restarted.paused().is_some());
    }

    /// A reused numeric identity waits until the earlier name's root is sealed.
    /// ´claim:loophome:node-reload-refuses-unsealed-identity-reuse´
    /// ´test:unit:node-reload-refuses-unsealed-identity-reuse´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn node_reload_refuses_unsealed_identity_reuse() {
        use super::super::node_observation::{NodeObservation, ReloadOutcome};
        let fixture = Fixture::new(b"retained root grant");
        let mut database = reload_database();
        database.0.insert(
            "third.team".to_owned(),
            Identity {
                uid: 1003,
                gid: 1003,
            },
        );
        let text = "recipients = 'open'\naccounts = [{name='sender.team',uid=0},{name='third.team',uid=1003}]";
        let registration =
            NodeRegistration::parse("candidate", text.as_bytes()).expect("registration");
        let candidate = NodeResolver::new(registration, &database, fixture.resolver.service())
            .expect("candidate resolver");
        NodeProvisioner::open(&fixture.root)
            .expect("provisioner")
            .prepare_all(&candidate)
            .expect("prepared new root");
        let file = fixture.root.join("registration.toml");
        std::fs::write(&file, text).expect("complete candidate");
        let mut owner = NodeObservation::new(fixture.root.clone(), Fixture::resolver());
        match owner.reload(
            &file,
            &database,
            fixture.resolver.service(),
            MonotonicInstant::now(),
        ) {
            ReloadOutcome::Paused {
                reason,
                active_revision,
                ..
            } => {
                assert!(
                    reason.contains("reader.team") && reason.contains("third.team"),
                    "{reason}"
                );
                assert_eq!(active_revision, None);
            }
            other => panic!("uid reuse activated before sealing: {other:?}"),
        }
        assert_eq!(owner.revision(), 0);
    }

    /// An earlier completion finishes before a new source at the same name is sent.
    /// ´claim:loophome:node-completion-keeps-new-submission-separate´
    /// ´test:unit:node-completion-keeps-new-submission-separate´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn node_completion_keeps_new_submission_separate() {
        use super::super::node_observation::NodeObservation;
        let fixture = Fixture::new(b"first submission");
        let old_inode = std::fs::metadata(fixture.source())
            .expect("first source")
            .ino();
        let mut owner = NodeObservation::new(fixture.root.clone(), Fixture::resolver());
        FAIL_SYNC.with(|slot| *slot.borrow_mut() = Some("sent-named"));
        let now = MonotonicInstant::now();
        let first = owner.start(now).expect("first pass");
        assert!(
            first
                .attempts
                .iter()
                .any(|attempt| { attempt.outcome.disposition == Disposition::CompletionPending }),
            "{first:?}"
        );

        let source = fixture.source();
        std::fs::write(&source, b"new submission").expect("reused name");
        let held = File::options()
            .read(true)
            .write(true)
            .open(&source)
            .expect("new source");
        fchmod(&held, Mode::from_bits_truncate(0o600)).expect("new source mode");
        acl::install(&held, fixture.resolver.service().uid, false).expect("service grant");
        held.sync_all().expect("new source sync");
        assert_ne!(held.metadata().expect("new inode").ino(), old_inode);
        drop(held);

        let retry = owner
            .tick(now + Duration::from_secs(1))
            .expect("completion retry");
        assert!(
            retry
                .attempts
                .iter()
                .any(|attempt| { attempt.outcome.disposition == Disposition::Complete }),
            "{retry:?}"
        );
        assert!(!source.exists(), "new source remains in the outbox");
        for folder in [
            fixture.root.join("accounts/sender.team/sent"),
            fixture.inbox(),
        ] {
            let mut delivered = std::fs::read_dir(folder)
                .expect("delivered folder")
                .map(|entry| std::fs::read(entry.expect("delivered entry").path()).expect("bytes"))
                .collect::<Vec<_>>();
            delivered.sort();
            assert_eq!(
                delivered,
                [b"first submission".to_vec(), b"new submission".to_vec()]
            );
        }
    }

    /// Two failed sent naming attempts remain pending until the next retry succeeds.
    /// ´claim:loophome:node-sent-naming-retries-keep-completion´
    /// ´test:unit:node-sent-naming-retries-keep-completion´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn node_sent_naming_retries_keep_completion() {
        use super::super::node_observation::NodeObservation;
        let fixture = Fixture::new(b"sent naming remains pending");
        BEFORE_SENT.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(|| {
                FRESH_COLLISIONS.with(|count| count.set(FRESH_NAME_ATTEMPTS));
                Ok(())
            }));
        });
        let mut owner = NodeObservation::new(fixture.root.clone(), Fixture::resolver());
        let now = MonotonicInstant::now();
        let first = owner.start(now).expect("first attempt");
        assert!(
            first.attempts.iter().any(|attempt| {
                attempt.outcome.disposition == Disposition::CompletionPending
                    && attempt.outcome.place == Place::SentName
            }),
            "{first:?}"
        );
        FRESH_COLLISIONS.with(|count| count.set(FRESH_NAME_ATTEMPTS));
        let second = owner
            .tick(now + Duration::from_secs(31))
            .expect("second attempt");
        assert!(
            second.attempts.iter().any(|attempt| {
                attempt.outcome.disposition == Disposition::CompletionPending
                    && attempt.outcome.place == Place::SentName
            }),
            "{second:?}"
        );
        FRESH_COLLISIONS.with(|count| count.set(0));
        let third = owner
            .tick(now + Duration::from_secs(120))
            .expect("third attempt");
        assert!(
            third
                .attempts
                .iter()
                .any(|attempt| { attempt.outcome.disposition == Disposition::Complete }),
            "{third:?}"
        );
        assert!(!fixture.source().exists(), "source has its final sent name");
        let sent = std::fs::read_dir(fixture.root.join("accounts/sender.team/sent"))
            .expect("sent directory")
            .map(|entry| entry.expect("sent entry").path())
            .collect::<Vec<_>>();
        assert_eq!(sent.len(), 1, "one completed sent letter");
        assert!(
            sent[0]
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| !name.starts_with("sending-")),
            "sent letter keeps its working name"
        );
        assert_eq!(
            std::fs::read(&sent[0]).expect("sent bytes"),
            b"sent naming remains pending"
        );
    }

    /// A failed final ownership sync is retried on the held sent inode.
    /// ´claim:loophome:node-pending-sent-ownership-finishes-without-a-source-name´
    /// ´test:unit:node-pending-sent-ownership-finishes-without-a-source-name´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn node_pending_sent_ownership_finishes_without_a_source_name() {
        use super::super::node_observation::NodeObservation;
        let fixture = Fixture::new(b"sent ownership pending");
        let mut owner = NodeObservation::new(fixture.root.clone(), Fixture::resolver());
        FAIL_SYNC.with(|slot| *slot.borrow_mut() = Some("sent-letter"));
        let now = MonotonicInstant::now();
        let first = owner.start(now).expect("first pass");
        assert!(
            first.attempts.iter().any(|attempt| {
                attempt.outcome.disposition == Disposition::CompletionPending
                    && attempt.outcome.place == Place::SenderCustody
            }),
            "{first:?}"
        );
        assert!(!fixture.source().exists(), "source has its final sent name");

        let next = owner
            .tick(now + Duration::from_secs(30))
            .expect("ownership retry");
        assert!(
            next.attempts
                .iter()
                .any(|attempt| { attempt.outcome.disposition == Disposition::Complete }),
            "{next:?}"
        );
        let sent = std::fs::read_dir(fixture.root.join("accounts/sender.team/sent"))
            .expect("sent directory")
            .next()
            .expect("sent letter")
            .expect("sent entry")
            .path();
        assert_eq!(
            std::fs::read(&sent).expect("sent bytes"),
            b"sent ownership pending"
        );
        assert_eq!(std::fs::metadata(sent).expect("sent owner").uid(), 0);
    }

    /// A naming failure for delivered work does not suppress the next source.
    /// ´claim:loophome:node-pending-receiving-name-checks-reused-source´
    /// ´test:unit:node-pending-receiving-name-checks-reused-source´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn node_pending_receiving_name_checks_reused_source() {
        use super::super::node_observation::NodeObservation;
        let fixture = Fixture::new(b"earlier delivery");
        let mut owner = NodeObservation::new(fixture.root.clone(), Fixture::resolver());
        FRESH_COLLISIONS.with(|count| count.set(FRESH_NAME_ATTEMPTS));
        let now = MonotonicInstant::now();
        let first = owner.start(now).expect("first pass");
        assert!(
            first.attempts.iter().any(|attempt| {
                attempt.outcome.disposition == Disposition::CompletionPending
                    && attempt.outcome.place == Place::Delivery
            }),
            "{first:?}"
        );
        let source = fixture.source();
        std::fs::write(&source, b"new submission").expect("new source");
        let held = File::options()
            .read(true)
            .write(true)
            .open(&source)
            .expect("source");
        fchmod(&held, Mode::from_bits_truncate(0o600)).expect("source mode");
        acl::install(&held, fixture.resolver.service().uid, false).expect("service grant");
        held.sync_all().expect("source sync");
        drop(held);
        FRESH_COLLISIONS.with(|count| count.set(FRESH_NAME_ATTEMPTS));
        let next = owner
            .tick(now + Duration::from_secs(30))
            .expect("new source pass");
        assert!(
            next.attempts.iter().any(|attempt| {
                attempt.outcome.reason != "earlier receiving name remains pending"
            }),
            "new source was not attempted: {next:?}"
        );
    }

    /// An owner's later refusal retains recovery's possible earlier delivery.
    /// ´claim:loophome:node-recovered-reason-retains-delivery-possibility´
    /// ´test:unit:node-recovered-reason-retains-delivery-possibility´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn node_recovered_reason_retains_delivery_possibility() {
        use super::super::node_observation::NodeObservation;
        let fixture = Fixture::new(b"delivery before interruption");
        stop_child("inbox-delivered", false, &fixture);
        normalize_fixture_work(&fixture);
        FAIL_SYNC.with(|slot| *slot.borrow_mut() = Some("outbox-source"));
        let mut owner = NodeObservation::new(fixture.root.clone(), Fixture::resolver());
        let pass = owner
            .start(MonotonicInstant::now())
            .expect("recovered pass");
        assert!(
            pass.recovery.iter().any(|event| event.may_have_delivered),
            "{pass:?}"
        );
        assert!(
            pass.attempts
                .iter()
                .any(|attempt| { attempt.outcome.disposition == Disposition::Returned }),
            "{pass:?}"
        );
        let reason = fixture
            .root
            .join("accounts/sender.team/outbox/reader.team.note-1.letter.error");
        let text = std::fs::read_to_string(reason).expect("returned reason");
        assert!(text.contains("This attempt was not delivered."), "{text}");
        assert!(
            text.contains("An earlier attempt may have delivered this letter."),
            "{text}"
        );
    }

    /// A reused name does not pass the earlier letter's delivery warning to a new source.
    /// ´claim:loophome:node-recovered-warning-binds-returned-source´
    /// ´test:unit:node-recovered-warning-binds-returned-source´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn node_recovered_warning_binds_returned_source() {
        use super::super::node_observation::NodeObservation;
        let fixture = Fixture::new(b"earlier delivery");
        stop_child("sent-source", false, &fixture);
        normalize_fixture_work(&fixture);
        let source = fixture.source();
        std::fs::write(&source, vec![b'x'; 1_048_577]).expect("new oversized source");
        let held = File::options()
            .read(true)
            .write(true)
            .open(&source)
            .expect("new source");
        fchmod(&held, Mode::from_bits_truncate(0o600)).expect("source mode");
        acl::install(&held, fixture.resolver.service().uid, false).expect("service grant");
        held.sync_all().expect("source sync");
        drop(held);
        let mut owner = NodeObservation::new(fixture.root.clone(), Fixture::resolver());
        let pass = owner
            .start(MonotonicInstant::now())
            .expect("recovered pass");
        assert!(
            pass.recovery.iter().any(|event| event.may_have_delivered),
            "{pass:?}"
        );
        assert!(
            pass.attempts
                .iter()
                .any(|attempt| { attempt.outcome.disposition == Disposition::Returned }),
            "{pass:?}"
        );
        let reason = fixture
            .root
            .join("accounts/sender.team/outbox/reader.team.note-1.letter.error");
        let text = std::fs::read_to_string(reason).expect("new source reason");
        assert!(
            !text.contains("An earlier attempt may have delivered this letter."),
            "{text}"
        );
    }

    /// A failed pass after activation still names its active snapshot and retained roots.
    /// ´claim:loophome:node-reload-reports-activated-pause´
    /// ´test:unit:node-reload-reports-activated-pause´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn node_reload_reports_activated_pause() {
        use super::super::node_observation::{NodeObservation, RECONCILE_FAILURE, ReloadOutcome};
        let fixture = Fixture::new(b"retained source");
        let mut owner = NodeObservation::new(fixture.root.clone(), Fixture::resolver());
        let file = fixture.root.join("registration.toml");
        std::fs::write(
            &file,
            b"recipients = 'open'\naccounts = [{name='sender.team',uid=0}]",
        )
        .expect("withdrawal candidate");
        RECONCILE_FAILURE.with(|failure| failure.set(true));
        let now = MonotonicInstant::now();
        match owner.reload(&file, &reload_database(), fixture.resolver.service(), now) {
            ReloadOutcome::Paused {
                reason,
                active_revision,
                awaiting_seal,
            } => {
                assert!(reason.contains("reconciliation"), "{reason}");
                assert_eq!(active_revision, Some(1));
                assert_eq!(
                    awaiting_seal.expect("checked retained roots"),
                    ["reader.team"]
                );
            }
            other => panic!("activated pause omitted its snapshot: {other:?}"),
        }
        assert_eq!(
            owner.awaiting_seal().expect("later root read"),
            ["reader.team"]
        );
        assert!(
            owner
                .overflow(now)
                .expect("paused pass")
                .attempts
                .is_empty()
        );
        assert!(owner.paused().is_some());
        let restarted = NodeObservation::new(
            fixture.root.clone(),
            Fixture::resolver_with("recipients = 'open'\naccounts = [{name='sender.team',uid=0}]"),
        );
        assert_eq!(
            restarted.awaiting_seal().expect("restart root read"),
            ["reader.team"]
        );
        match owner.reload(&file, &reload_database(), fixture.resolver.service(), now) {
            ReloadOutcome::Active { revision, removed } => {
                assert_eq!(revision, 2);
                assert_eq!(removed, ["reader.team"]);
            }
            other => panic!("repaired reload stayed paused: {other:?}"),
        }
    }

    /// An attempt already under way retains its parties across a later policy change.
    /// ´claim:loophome:node-reload-finishes-running-binding´
    /// ´test:unit:node-reload-finishes-running-binding´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1003 mapped"]
    fn node_reload_finishes_running_binding() {
        use super::super::node_observation::{NodeObservation, ReloadOutcome};
        let fixture = Fixture::new(b"in-flight binding");
        let root = fixture.root.clone();
        let service = fixture.resolver.service();
        let owner = std::sync::Arc::new(std::sync::Mutex::new(NodeObservation::new(
            root.clone(),
            Fixture::resolver(),
        )));
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let running = std::sync::Arc::clone(&owner);
        let thread = std::thread::spawn(move || {
            AFTER_COPY.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    entered_tx.send(()).expect("entered copy");
                    release_rx.recv().expect("resume copy");
                }));
            });
            running
                .lock()
                .expect("owner")
                .start(MonotonicInstant::now())
                .expect("running pass")
        });
        entered_rx.recv().expect("copy reached");
        assert!(
            owner.try_lock().is_err(),
            "reload must wait for the active attempt"
        );
        let file = root.join("registration.toml");
        std::fs::write(&file, b"recipients = 'listed'\npairs = []\naccounts = [{name='sender.team',uid=0},{name='reader.team',uid=1003}]")
            .expect("new policy");
        release_tx.send(()).expect("release copy");
        let pass = thread.join().expect("attempt thread");
        assert!(
            pass.attempts
                .iter()
                .any(|attempt| attempt.outcome.disposition == Disposition::Complete)
        );
        let mut guard = owner.lock().expect("owner after attempt");
        match guard.reload(&file, &reload_database(), service, MonotonicInstant::now()) {
            ReloadOutcome::Active { revision, .. } => assert_eq!(revision, 1),
            other => panic!("new policy did not activate: {other:?}"),
        }
        assert!(
            Parties::new(guard.snapshot(), "sender.team", "reader.team.note-2.letter").is_err()
        );
        drop(guard);
    }
}
