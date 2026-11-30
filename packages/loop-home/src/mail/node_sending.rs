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

type Fallible<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[cfg(test)]
type BeforeSentHook = Box<dyn FnOnce() -> Result<(), String>>;

// Sixteen candidates and 100 ms bound one account's effect on the shared sender,
// including a clock that stops advancing between candidate milliseconds.
const FRESH_NAME_ATTEMPTS: usize = 16;
const FRESH_NAME_WALL: Duration = Duration::from_millis(100);

fn sync(file: &File, place: &'static str) -> io::Result<()> {
    file.sync_all()?;
    #[cfg(test)]
    TRACE.with(|trace| trace.borrow_mut().push(place));
    #[cfg(not(test))]
    let _ = place;
    Ok(())
}

#[cfg(test)]
thread_local! {
    static TRACE: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
    static AFTER_OPEN: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static AFTER_COPY: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static BEFORE_SENT: std::cell::RefCell<Option<BeforeSentHook>> = const { std::cell::RefCell::new(None) };
    static BEFORE_TAKE: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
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
}

impl SendOutcome {
    #[allow(clippy::needless_pass_by_value)]
    fn at(disposition: Disposition, place: Place, reason: impl ToString) -> Self {
        Self {
            disposition,
            place,
            reason: reason.to_string(),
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

fn checked_folder(root: &File, name: &str, service: Identity, account: Identity) -> Fallible<File> {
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

fn mailbox(accounts: &File, name: &str, service: Identity, account: Identity) -> Fallible<File> {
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

fn create(parent: &File, name: &str, mode: u32) -> nix::Result<File> {
    Ok(File::from(openat2(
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
    )?))
}

fn move_recipient_obstruction(inbox: &File, name: &str, parties: &Parties) -> Fallible<()> {
    let held = File::from(openat2(
        inbox,
        name,
        OpenHow::new()
            .flags(OFlag::O_PATH | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )?);
    let info = held.metadata()?;
    if !info.is_file() || info.nlink() != 1 || info.uid() != parties.recipient_id.uid {
        return Err(
            io::Error::other("occupied receiving name is not a recipient-owned letter").into(),
        );
    }
    rename_fresh(inbox, name, &parties.sender, true)?;
    inbox.sync_all()?;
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
        left -= n as u64;
    }
    if !lease.intact()? {
        return Err(io::Error::other("source lease break pending").into());
    }
    Ok(())
}

fn remove(parent: &File, name: &str) -> Fallible<()> {
    unlinkat(parent, name, UnlinkatFlags::NoRemoveDir)?;
    parent.sync_all()?;
    Ok(())
}

enum ReturnError {
    Protected(String),
    Returned(String),
}

fn return_source(source: &File, sender: Identity, service: Identity) -> Result<(), ReturnError> {
    fchmod(source, Mode::from_bits_truncate(0o600))
        .map_err(|error| ReturnError::Protected(error.to_string()))?;
    acl::install(source, service.uid, false)
        .map_err(|error| ReturnError::Protected(error.to_string()))?;
    fchown(
        source,
        Some(Uid::from_raw(sender.uid)),
        Some(Gid::from_raw(sender.gid)),
    )
    .map_err(|error| ReturnError::Protected(error.to_string()))?;
    sync(source, "source-return").map_err(|error| ReturnError::Returned(error.to_string()))
}

fn give_sent(source: &File, sender: Identity) -> Fallible<()> {
    restrict_source(source, true)?;
    fchown(
        source,
        Some(Uid::from_raw(sender.uid)),
        Some(Gid::from_raw(sender.gid)),
    )?;
    sync(source, "sent-letter")?;
    Ok(())
}

fn restrict_source(source: &File, remove_grants_first: bool) -> Fallible<()> {
    if remove_grants_first {
        acl::remove_grants(source)?;
        fchmod(source, Mode::from_bits_truncate(0o600))?;
    } else {
        fchmod(source, Mode::from_bits_truncate(0o600))?;
        acl::remove_grants(source)?;
    }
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

struct Work<'a> {
    endpoints: &'a Endpoints,
    source: &'a File,
    parties: &'a Parties,
    marker: MarkerState,
    receiving_created: bool,
    delivered: bool,
    source_state: SourceState,
    size_changed: bool,
}

impl Work<'_> {
    fn rollback(&mut self) -> Result<(), ReturnError> {
        if self.marker != MarkerState::Absent {
            let directory = if self.marker == MarkerState::Sent {
                &self.endpoints.sent
            } else {
                &self.endpoints.outbox
            };
            remove(directory, &self.parties.marker())
                .map_err(|error| ReturnError::Protected(error.to_string()))?;
            self.marker = MarkerState::Absent;
        }
        if self.receiving_created {
            remove(&self.endpoints.inbox, &self.parties.receiving())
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
            return Err(io::Error::other("fresh final name timed out after 100 ms").into());
        }
        let now = Instant::now()?;
        if after.is_none_or(|previous| now.millis() > previous) {
            let name = domain.delivery_name(address, &now)?;
            return Ok((name, now.millis()));
        }
        std::thread::yield_now();
    }
}

fn rename_fresh(parent: &File, source: &str, address: &str, missing_ok: bool) -> Fallible<()> {
    let started = MonotonicInstant::now();
    let domain = NodeAddressDomain;
    let mut previous = None;
    for _ in 0..FRESH_NAME_ATTEMPTS {
        let (final_name, millis) = next_name(&domain, address, previous, started)?;
        previous = Some(millis);
        match renameat2(
            parent,
            source,
            parent,
            final_name.as_str(),
            RenameFlags::RENAME_NOREPLACE,
        ) {
            Ok(()) => return Ok(()),
            Err(nix::errno::Errno::EEXIST) => {}
            Err(nix::errno::Errno::ENOENT) if missing_ok => return Ok(()),
            Err(error) => return Err(error.into()),
        }
    }
    Err(io::Error::other("no fresh final name after 16 candidates").into())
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
    fchown(
        work.source,
        Some(Uid::from_raw(work.parties.service_id.uid)),
        Some(Gid::from_raw(work.parties.service_id.gid)),
    )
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
    restrict_source(work.source, false).map_err(|error| at(Place::Source, error))?;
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

    // 3. An empty marker is not a sent letter.
    let marker_file = create(&work.endpoints.outbox, &marker, 0o600)
        .map_err(|error| (Place::OutboxMarker, error.to_string()))?;
    work.marker = MarkerState::Outbox;
    acl::remove_grants(&marker_file).map_err(|error| (Place::OutboxMarker, error.to_string()))?;
    fchmod(&marker_file, Mode::from_bits_truncate(0o600))
        .map_err(|error| (Place::OutboxMarker, error.to_string()))?;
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

    // 4. Reserve the full receiving size before publishing its directory entry.
    let mut receiving = match create(&work.endpoints.inbox, &receiving_name, 0o600) {
        Ok(file) => file,
        Err(nix::errno::Errno::EEXIST) => {
            move_recipient_obstruction(&work.endpoints.inbox, &receiving_name, work.parties)
                .map_err(|error| at(Place::Receiving, error))?;
            create(&work.endpoints.inbox, &receiving_name, 0o600)
                .map_err(|error| (Place::Receiving, error.to_string()))?
        }
        Err(error) => return Err((Place::Receiving, error.to_string())),
    };
    work.receiving_created = true;
    reserve(&receiving, size).map_err(|error| at(Place::Receiving, error))?;
    sync(&work.endpoints.inbox, "inbox-reserved")
        .map_err(|error| (Place::Receiving, error.to_string()))?;

    // 5. The marker becomes durable in sent before it leaves the outbox.
    renameat2(
        &work.endpoints.outbox,
        marker.as_str(),
        &work.endpoints.sent,
        marker.as_str(),
        RenameFlags::RENAME_NOREPLACE,
    )
    .map_err(|error| (Place::SentMarker, error.to_string()))?;
    work.marker = MarkerState::Sent;
    sync(&work.endpoints.sent, "sent-marker")
        .map_err(|error| (Place::SentMarker, error.to_string()))?;
    sync(&work.endpoints.outbox, "outbox-marker-moved")
        .map_err(|error| (Place::SentMarker, error.to_string()))?;

    // 6. Every read is guarded by the held lease; the copied file is synced.
    copy_exact(work.source, &mut receiving, size, lease).map_err(|error| at(Place::Copy, error))?;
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
    fchown(
        &receiving,
        Some(Uid::from_raw(work.parties.recipient_id.uid)),
        Some(Gid::from_raw(work.parties.recipient_id.gid)),
    )
    .map_err(|error| (Place::Delivery, error.to_string()))?;
    work.delivered = true;
    sync(&receiving, "receiving-given").map_err(|error| (Place::Delivery, error.to_string()))?;
    // The recipient may already have moved its owned receiving file.
    rename_fresh(
        &work.endpoints.inbox,
        receiving_name.as_str(),
        &work.parties.sender,
        true,
    )
    .map_err(|error| at(Place::Delivery, error))?;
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
    renameat2(
        &work.endpoints.outbox,
        work.parties.source_name.as_str(),
        &work.endpoints.sent,
        marker.as_str(),
        RenameFlags::empty(),
    )
    .map_err(|error| (Place::SentSource, error.to_string()))?;
    sync(&work.endpoints.sent, "sent-source")
        .map_err(|error| (Place::SentSource, error.to_string()))?;
    sync(&work.endpoints.outbox, "outbox-source-moved")
        .map_err(|error| (Place::SentSource, error.to_string()))?;

    // 9. A collision waits for the next actual millisecond.
    rename_fresh(
        &work.endpoints.sent,
        marker.as_str(),
        &work.parties.recipient,
        false,
    )
    .map_err(|error| at(Place::SentName, error))?;
    sync(&work.endpoints.sent, "sent-named")
        .map_err(|error| (Place::SentName, error.to_string()))?;

    // 10. The same held inode is given back after sender-side naming is durable.
    give_sent(work.source, work.parties.sender_id)
        .map_err(|error| at(Place::SenderCustody, error))?;
    Ok(())
}

fn admit_source(endpoints: &Endpoints, parties: &Parties) -> Result<(File, u64), SendOutcome> {
    match fstatat(
        &endpoints.sent,
        parties.marker().as_str(),
        AtFlags::AT_SYMLINK_NOFOLLOW,
    ) {
        Ok(_) => {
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
    let mut work = Work {
        endpoints: &endpoints,
        source: &source,
        parties,
        marker: MarkerState::Absent,
        receiving_created: false,
        delivered: false,
        source_state: SourceState::Untouched,
        size_changed: false,
    };
    let result = perform(&mut work, &lease, size);
    let outcome = match result {
        Ok(()) => SendOutcome::at(Disposition::Complete, Place::SenderCustody, "sent"),
        Err((place, reason)) if work.delivered => {
            SendOutcome::at(Disposition::CompletionPending, place, reason)
        }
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
            let text = "recipients = 'open'\naccounts = [{name='sender.team',uid=0},{name='reader.team',uid=1003}]";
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
            let resolver = NodeResolver::new(registration, &database, service).expect("resolver");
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
            assert_eq!(
                trace,
                [
                    "source-taken",
                    "outbox-source",
                    "inbox-reserved",
                    "sent-marker",
                    "outbox-marker-moved",
                    "receiving-bytes",
                    "receiving-given",
                    "inbox-delivered",
                    "sent-source",
                    "outbox-source-moved",
                    "sent-named",
                    "sent-letter",
                ]
            );
            let inbox: Vec<_> = std::fs::read_dir(fixture.inbox())
                .expect("inbox")
                .map(|entry| entry.expect("entry").path())
                .collect();
            assert_eq!(inbox.len(), 1);
            assert_eq!(std::fs::read(&inbox[0]).expect("delivered bytes"), bytes);
        }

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
}
