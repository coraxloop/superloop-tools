//! Caller-clocked observation and one-at-a-time admission of registered mail.
//!
//! Notifications select work; checked folders and the exclusive sender decide it.
//! No thread or timer is owned here. A caller supplies time and invokes `tick`.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs::File;
use std::io::Read as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::io as mail_io;
use super::node_provision::{inspect_snapshot_roots, inspect_spool, retained_roots_awaiting_seal};
use super::node_reason;
use super::node_registration::NodeRegistration;
use super::node_resolver::{AccountDatabase, Identity, NodeResolver};
use super::node_sending::{
    Disposition, Fallible, Parties, Place, RecoveryEvent, SendOutcome, checked_folder,
    finish_receiving, mailbox, named_stat, recover_one, recover_without_retry, send,
};
use super::notify::{Change, Notifications};
use super::retry::{Key, Queue, Work};

// A missing watch needs a bounded full pass; otherwise only known work is retried.
const UNCOVERED_SCAN: Duration = Duration::from_secs(60);

#[cfg(test)]
thread_local! {
    pub(super) static RECONCILE_FAILURE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct SourceStamp {
    device: u64,
    inode: u64,
    size: i64,
    change_seconds: i64,
    change_nanos: i64,
}

impl SourceStamp {
    const fn of(info: nix::libc::stat) -> Self {
        Self {
            device: info.st_dev,
            inode: info.st_ino,
            size: info.st_size,
            change_seconds: info.st_ctime,
            change_nanos: info.st_ctime_nsec,
        }
    }
}

struct Completion {
    place: Place,
    sent_file: Option<File>,
}

/// One checked attempt and its disposition.
#[derive(Debug)]
pub struct NodeAttempt {
    pub sender: String,
    pub name: String,
    pub outcome: SendOutcome,
}

/// A pass reports both restart decisions and ordinary attempts.
#[derive(Debug, Default)]
pub struct NodePass {
    pub recovery: Vec<RecoveryEvent>,
    pub attempts: Vec<NodeAttempt>,
}

/// A whole-file reload does not write registration or mailbox structure.
#[derive(Debug)]
pub enum ReloadOutcome {
    Unchanged {
        diagnostic: String,
    },
    /// `removed` is read afresh: every unsealed root absent from the active snapshot.
    Active {
        revision: u64,
        removed: Vec<String>,
    },
    /// `active_revision` distinguishes a failed preparation from failed reconciliation
    /// after activation. `awaiting_seal` is absent only if its folder read failed.
    Paused {
        reason: String,
        active_revision: Option<u64>,
        awaiting_seal: Option<Vec<String>>,
    },
}

/// The one mutable admission owner. A call completes before another may enter.
pub struct NodeObservation {
    spool: PathBuf,
    resolver: NodeResolver,
    notifications: Notifications,
    retries: Queue,
    pending: BTreeSet<Key>,
    completion: BTreeMap<Key, Completion>,
    refused: BTreeMap<Key, SourceStamp>,
    may_have_delivered: BTreeMap<Key, SourceStamp>,
    in_flight: Option<Key>,
    paused: Option<String>,
    reload_pause: bool,
    revision: u64,
    next_uncovered_scan: Option<Instant>,
}

impl NodeObservation {
    #[must_use]
    pub fn new(spool: PathBuf, resolver: NodeResolver) -> Self {
        Self {
            spool,
            resolver,
            notifications: Notifications::new_node(),
            retries: Queue::default(),
            pending: BTreeSet::new(),
            completion: BTreeMap::new(),
            refused: BTreeMap::new(),
            may_have_delivered: BTreeMap::new(),
            in_flight: None,
            paused: None,
            reload_pause: false,
            revision: 0,
            next_uncovered_scan: None,
        }
    }

    #[must_use]
    pub fn paused(&self) -> Option<&str> {
        self.paused.as_deref()
    }

    #[must_use]
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Reconcile durable work before first admission. A whole-pass error pauses admission.
    ///
    /// # Errors
    /// Reports an unsafe or unreadable spool while retaining the paused state.
    pub fn start(&mut self, now: Instant) -> Fallible<NodePass> {
        if let Err(error) = inspect_snapshot_roots(&self.spool, &self.resolver) {
            // Only a reload that activates and reconciles clears this pause, as for a
            // reload refused at inspection; a later pass does not inspect the roots again.
            self.paused = Some(format!("startup mailbox custody: {error}"));
            self.reload_pause = true;
            return Err(error.into());
        }
        self.reconcile(now, !self.reload_pause)
    }

    /// Read current unsealed retained roots without relying on a previous reload.
    ///
    /// # Errors
    /// Names unsafe or unreadable root custody instead of guessing its grant.
    pub fn awaiting_seal(&self) -> Fallible<Vec<String>> {
        Ok(retained_roots_awaiting_seal(&self.spool, &self.resolver)?)
    }

    fn accounts(&self) -> Fallible<File> {
        Ok(mail_io::search_child(
            &mail_io::search_directory(&self.spool)?,
            Path::new("accounts"),
        )?)
    }

    fn folder(&self, account: &str, name: &str) -> Fallible<File> {
        let identity = self
            .resolver
            .identity(account)
            .ok_or_else(|| std::io::Error::other(format!("{account}: account absent")))?;
        let root = mailbox(
            &self.accounts()?,
            account,
            self.resolver.service(),
            identity,
        )?;
        checked_folder(&root, name, self.resolver.service(), identity)
    }

    fn source_stamp(&self, key: &Key) -> Fallible<Option<SourceStamp>> {
        let Some(name) = key.1.to_str() else {
            return Ok(None);
        };
        Ok(named_stat(&self.folder(&key.0, "outbox")?, name)?.map(SourceStamp::of))
    }

    fn watch_and_scan(&mut self) {
        self.notifications.begin_scan();
        for row in self.resolver.accounts() {
            let account = row.name().to_owned();
            for folder in ["outbox", "inbox", "sent"] {
                let path = self.spool.join("accounts").join(&account).join(folder);
                let held = match self.folder(&account, folder) {
                    Ok(held) => held,
                    Err(error) => {
                        tracing::warn!(path = %path.display(), reason = %error,
                            "mailbox observation protected for repair");
                        continue;
                    }
                };
                if let Err(error) = self.notifications.add(&path, &held, Some(account.clone())) {
                    tracing::warn!(path = %path.display(), reason = %error,
                        "mailbox watch unavailable; checked fallback will retry");
                }
                if folder == "outbox" {
                    let entries = match mail_io::names(&held) {
                        Ok(entries) => entries,
                        Err(error) => {
                            tracing::warn!(path = %path.display(), reason = %error,
                                "mailbox listing protected for repair");
                            continue;
                        }
                    };
                    for entry in entries {
                        if entry.to_str().is_some_and(|name| {
                            name.ends_with(".letter") && !name.starts_with("sending-")
                        }) {
                            self.pending.insert((account.clone(), entry));
                        }
                    }
                }
            }
        }
        self.notifications.finish_scan();
    }

    fn reconcile(&mut self, now: Instant, admit: bool) -> Fallible<NodePass> {
        #[cfg(test)]
        if RECONCILE_FAILURE.with(std::cell::Cell::take) {
            let error = std::io::Error::other("injected reconciliation failure");
            self.paused = Some(format!("startup reconciliation: {error}"));
            return Err(error.into());
        }
        self.refused.clear();
        self.pending.clear();
        self.completion.clear();
        self.retries = Queue::default();
        if let Err(error) = inspect_spool(&self.spool) {
            self.paused = Some(format!("spool custody: {error}"));
            return Err(error.into());
        }
        let recovery = match recover_without_retry(&self.spool, &self.resolver) {
            Ok(events) => events,
            Err(error) => {
                self.paused = Some(format!("startup reconciliation: {error}"));
                return Err(error);
            }
        };
        for event in &recovery {
            if event.may_have_delivered
                && event.outcome.disposition == Disposition::Returned
                && !event.name.is_empty()
            {
                let key = (event.sender.clone(), OsString::from(event.name.as_str()));
                match self.source_stamp(&key) {
                    Ok(Some(stamp)) => {
                        self.may_have_delivered.insert(key, stamp);
                    }
                    Ok(None) => {}
                    Err(error) => tracing::warn!(sender = %event.sender, name = %event.name,
                        reason = %error, "returned source identity could not be checked"),
                }
            }
            if event.outcome.disposition == Disposition::ProtectedForRepair {
                tracing::warn!(sender = %event.sender, name = %event.name,
                    reason = %event.outcome.reason, "mailbox work protected for repair");
            }
        }
        self.watch_and_scan();
        self.next_uncovered_scan = self
            .notifications
            .degraded()
            .then_some(now + UNCOVERED_SCAN);
        let attempts = if admit {
            self.paused = None;
            self.drain(now)
        } else {
            Vec::new()
        };
        Ok(NodePass { recovery, attempts })
    }

    fn clear_gone_reason(&self, key: &Key) -> Fallible<()> {
        let Some(name) = key.1.to_str() else {
            return Ok(());
        };
        let outbox = self.folder(&key.0, "outbox")?;
        if named_stat(&outbox, name)?.is_none() {
            node_reason::clear(&outbox, name, self.resolver.service())?;
        }
        Ok(())
    }

    fn attempt(&mut self, key: &Key, now: Instant) -> Fallible<NodeAttempt> {
        if self.in_flight.is_some() {
            return Err(std::io::Error::other("another source attempt is active").into());
        }
        self.in_flight = Some(key.clone());
        let result = self.attempt_inner(key, now);
        self.in_flight = None;
        result
    }

    fn checked_attempt(&mut self, key: &Key, now: Instant) -> NodeAttempt {
        match self.attempt(key, now) {
            Ok(attempt) => attempt,
            Err(error) => {
                tracing::warn!(sender = %key.0, name = ?key.1, reason = %error,
                    "mailbox attempt protected for repair");
                NodeAttempt {
                    sender: key.0.clone(),
                    name: key.1.to_string_lossy().into_owned(),
                    outcome: SendOutcome::at(
                        Disposition::ProtectedForRepair,
                        Place::Admission,
                        error,
                    ),
                }
            }
        }
    }

    #[allow(clippy::too_many_lines)]
    fn attempt_inner(&mut self, key: &Key, now: Instant) -> Fallible<NodeAttempt> {
        let Some(name) = key.1.to_str() else {
            return Err(std::io::Error::other("submission name is not text").into());
        };
        if let Some(completion) = self.completion.remove(key) {
            let receiving_pending = completion.place == Place::Delivery
                && match finish_receiving(&self.spool, &self.resolver, &key.0, name) {
                    Ok(()) => false,
                    Err(error) => {
                        tracing::warn!(sender = %key.0, name, reason = %error,
                            "earlier receiving name remains pending; checking current submission");
                        true
                    }
                };
            if completion.place == Place::SenderCustody
                && let Some(held) = completion.sent_file.as_ref()
            {
                let sender = self.resolver.identity(&key.0).ok_or_else(|| {
                    std::io::Error::other("sender withdrawn during sent completion")
                })?;
                if let Err(error) = super::node_sending::give_sent(held, sender) {
                    self.completion.insert(key.clone(), completion);
                    return Ok(NodeAttempt {
                        sender: key.0.clone(),
                        name: name.to_owned(),
                        outcome: SendOutcome::at(
                            Disposition::CompletionPending,
                            Place::SenderCustody,
                            format!("pending sent ownership: {error}"),
                        ),
                    });
                }
            }
            self.completion.insert(key.clone(), completion);
            if !receiving_pending {
                // Recovery finishes the earlier sent side under the start table, even
                // when a new source now occupies this outbox name. The new source is
                // then admitted on its own checked descriptor, irrespective of inode reuse.
                let outcome = recover_one(&self.spool, &self.resolver, &key.0, name)?.outcome;
                if !matches!(
                    outcome.disposition,
                    Disposition::Complete | Disposition::Waiting
                ) {
                    return Ok(NodeAttempt {
                        sender: key.0.clone(),
                        name: name.to_owned(),
                        outcome,
                    });
                }
                self.completion.remove(key);
                self.retries.remove(key);
            }
        }
        let before = self.source_stamp(key)?;
        if before.is_none() {
            if self
                .completion
                .get(key)
                .is_some_and(|completion| completion.place == Place::Delivery)
            {
                self.retries.schedule(key.clone(), Work::Source, now);
                return Ok(NodeAttempt {
                    sender: key.0.clone(),
                    name: name.to_owned(),
                    outcome: SendOutcome::at(
                        Disposition::CompletionPending,
                        Place::Delivery,
                        "earlier receiving name remains pending",
                    ),
                });
            }
            self.retries.remove(key);
            self.refused.remove(key);
            self.completion.remove(key);
            self.may_have_delivered.remove(key);
            if let Err(error) = self.clear_gone_reason(key) {
                tracing::warn!(sender = %key.0, name, reason = %error, "stale mail reason remains");
            }
            return Ok(NodeAttempt {
                sender: key.0.clone(),
                name: name.to_owned(),
                outcome: SendOutcome::at(Disposition::Complete, Place::Admission, "source gone"),
            });
        }
        if self.refused.get(key) == before.as_ref() {
            return Ok(NodeAttempt {
                sender: key.0.clone(),
                name: name.to_owned(),
                outcome: SendOutcome::at(
                    Disposition::Waiting,
                    Place::Admission,
                    "unchanged refused source awaits a change or reconsideration",
                ),
            });
        }
        let mut outcome = match Parties::new(&self.resolver, &key.0, name) {
            Ok(parties) => send(&self.spool, &parties),
            Err(error) => SendOutcome::at(Disposition::Returned, Place::Admission, error),
        };
        match outcome.disposition {
            Disposition::Waiting => self.retries.schedule(key.clone(), Work::Source, now),
            Disposition::CompletionPending => {
                if before.is_some() {
                    self.completion.insert(
                        key.clone(),
                        Completion {
                            place: outcome.place,
                            sent_file: outcome.pending_sent_file.take(),
                        },
                    );
                }
                self.retries.schedule(key.clone(), Work::Source, now);
            }
            Disposition::Returned => {
                if let Some(stamp) = self.source_stamp(key)? {
                    self.refused.insert(key.clone(), stamp);
                    self.retries.reconsider(key.clone(), now);
                }
                if let Some(sender_id) = self.resolver.identity(&key.0)
                    && let Ok(outbox) = self.folder(&key.0, "outbox")
                {
                    match node_reason::write(
                        &outbox,
                        name,
                        sender_id,
                        self.resolver.service(),
                        &outcome.reason,
                        self.may_have_delivered.get(key) == before.as_ref(),
                    ) {
                        Ok(_) => {
                            self.may_have_delivered.remove(key);
                        }
                        Err(error) => tracing::warn!(sender = %key.0, name, reason = %error,
                            "mail reason projection failed"),
                    }
                }
            }
            Disposition::ProtectedForRepair => {
                tracing::warn!(sender = %key.0, name, reason = %outcome.reason,
                    "mailbox work protected for repair");
                self.retries.schedule(key.clone(), Work::Source, now);
            }
            Disposition::Complete => {
                self.retries.remove(key);
                self.refused.remove(key);
                self.completion.remove(key);
                self.may_have_delivered.remove(key);
            }
        }
        Ok(NodeAttempt {
            sender: key.0.clone(),
            name: name.to_owned(),
            outcome,
        })
    }

    fn drain(&mut self, now: Instant) -> Vec<NodeAttempt> {
        if self.paused.is_some() {
            return Vec::new();
        }
        let mut attempts = Vec::new();
        while let Some(key) = self.pending.pop_first() {
            if self.resolver.identity(&key.0).is_none() {
                self.drop_withdrawn(&key);
                continue;
            }
            let attempt = self.checked_attempt(&key, now);
            if attempt.outcome.disposition == Disposition::ProtectedForRepair {
                self.retries.schedule(key, Work::Source, now);
            }
            attempts.push(attempt);
        }
        for (key, entry) in self.retries.due(now) {
            if self.resolver.identity(&key.0).is_none() {
                self.drop_withdrawn(&key);
                continue;
            }
            if self.refused.contains_key(&key) {
                self.refused.remove(&key);
            }
            let attempt = self.checked_attempt(&key, now);
            if matches!(
                attempt.outcome.disposition,
                Disposition::Waiting
                    | Disposition::CompletionPending
                    | Disposition::ProtectedForRepair
            ) {
                self.retries.failed(key, entry, now);
            }
            attempts.push(attempt);
        }
        attempts
    }

    fn drop_withdrawn(&mut self, key: &Key) {
        self.retries.remove(key);
        self.refused.remove(key);
        self.completion.remove(key);
        self.may_have_delivered.remove(key);
    }

    fn enqueue_change(&mut self, change: Change, now: Instant) -> bool {
        match change {
            Change::Reconcile => true,
            Change::Timer => false,
            Change::ReadClose(path, account, name) => {
                if self.resolver.identity(&account).is_none() {
                    return false;
                }
                if path.file_name().is_some_and(|folder| folder == "outbox")
                    && self
                        .retries
                        .source_waiting_before(&(account.clone(), name.clone()), now)
                {
                    return false;
                }
                self.enqueue_change(Change::Outbox(path, account, name), now)
            }
            Change::Outbox(path, account, name) => {
                if self.resolver.identity(&account).is_none() {
                    return false;
                }
                let folder = path.file_name().and_then(|value| value.to_str());
                if let Some(text) = name.to_str() {
                    match folder {
                        // The service's own markers are not submissions, as in the folder scan.
                        Some("outbox")
                            if text.ends_with(".letter") && !text.starts_with("sending-") =>
                        {
                            self.pending.insert((account, name));
                        }
                        Some("sent") => {
                            if let Some(source) = text.strip_prefix("sending-") {
                                let key = (account, OsString::from(source));
                                if self.completion.contains_key(&key) {
                                    self.pending.insert(key);
                                }
                            }
                        }
                        Some("inbox") => {
                            if let Some(stem) = text
                                .strip_prefix("receiving-")
                                .and_then(|value| value.strip_suffix(".letter"))
                                && let Some((sender, slug)) = stem.rsplit_once('.')
                            {
                                let key = (
                                    sender.to_owned(),
                                    OsString::from(format!("{account}.{slug}.letter")),
                                );
                                if self
                                    .completion
                                    .get(&key)
                                    .is_some_and(|completion| completion.place == Place::Delivery)
                                {
                                    self.pending.insert(key);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                false
            }
        }
    }

    /// Consume queued kernel hints without waiting; the caller chooses when to call again.
    ///
    /// # Errors
    /// Reports a failed notification read or checked admission.
    pub fn observe(&mut self, now: Instant) -> Fallible<NodePass> {
        let mut full = false;
        for change in self.notifications.wait(Duration::ZERO)? {
            full |= self.enqueue_change(change, now);
        }
        if full {
            return self.reconcile(now, !self.reload_pause);
        }
        Ok(NodePass {
            recovery: Vec::new(),
            attempts: self.drain(now),
        })
    }

    /// Reconcile after a lost notification or an explicit overflow indication.
    ///
    /// # Errors
    /// Pauses admission if the whole folder pass cannot be read safely.
    pub fn overflow(&mut self, now: Instant) -> Fallible<NodePass> {
        self.reconcile(now, !self.reload_pause)
    }

    /// Reconsider only known work until a lost watch requires a full pass.
    ///
    /// # Errors
    /// Reports an unsafe checked folder or a failed reconciliation.
    pub fn tick(&mut self, now: Instant) -> Fallible<NodePass> {
        if self.notifications.degraded()
            && self
                .next_uncovered_scan
                .is_some_and(|deadline| now >= deadline)
        {
            return self.reconcile(now, !self.reload_pause);
        }
        Ok(NodePass {
            recovery: Vec::new(),
            attempts: self.drain(now),
        })
    }

    #[must_use]
    pub fn next_wait(&self, now: Instant) -> Option<Duration> {
        self.retries
            .wait(now)
            .into_iter()
            .chain(
                self.next_uncovered_scan
                    .map(|deadline| deadline.saturating_duration_since(now)),
            )
            .min()
    }

    #[must_use]
    pub const fn snapshot(&self) -> &NodeResolver {
        &self.resolver
    }

    fn registration_bytes(file: &Path) -> Fallible<Vec<u8>> {
        let mut held = mail_io::absolute(file, false)?;
        let before = held.metadata()?;
        if !before.is_file()
            || before.nlink() != 1
            || before.uid() != 0
            || before.mode() & 0o022 != 0
        {
            return Err(std::io::Error::other(format!(
                "registration {}: expected administrator-owned single file without group or other write",
                file.display()
            ))
            .into());
        }
        let mut bytes = Vec::new();
        held.read_to_end(&mut bytes)?;
        let after = held.metadata()?;
        if (
            before.dev(),
            before.ino(),
            before.len(),
            before.mtime(),
            before.mtime_nsec(),
            before.ctime(),
            before.ctime_nsec(),
        ) != (
            after.dev(),
            after.ino(),
            after.len(),
            after.mtime(),
            after.mtime_nsec(),
            after.ctime(),
            after.ctime_nsec(),
        ) {
            return Err(std::io::Error::other(format!(
                "registration {}: file changed while read; put a complete file in place",
                file.display()
            ))
            .into());
        }
        Ok(bytes)
    }

    /// Validate a complete candidate, inspect existing custody, then activate it.
    /// Admission is paused after a valid file whose required folders are not ready.
    /// A caller that receives `Active` may seal removed roots only after observing
    /// the returned revision as the active snapshot in this owner lifetime.
    pub fn reload(
        &mut self,
        file: &Path,
        database: &impl AccountDatabase,
        manager_service: Identity,
        now: Instant,
    ) -> ReloadOutcome {
        let bytes = match Self::registration_bytes(file) {
            Ok(bytes) => bytes,
            Err(error) => {
                let reason = format!("registration read: {error}");
                self.paused = Some(reason.clone());
                self.reload_pause = true;
                return ReloadOutcome::Paused {
                    reason,
                    active_revision: None,
                    awaiting_seal: None,
                };
            }
        };
        let source = file.to_string_lossy();
        let registration = match NodeRegistration::parse(&source, &bytes) {
            Ok(registration) => registration,
            Err(error) => {
                return ReloadOutcome::Unchanged {
                    diagnostic: error.to_string(),
                };
            }
        };
        let candidate = match NodeResolver::new(registration, database, manager_service) {
            Ok(candidate) => candidate,
            Err(error) => {
                return ReloadOutcome::Unchanged {
                    diagnostic: error.to_string(),
                };
            }
        };
        if let Err(error) = inspect_snapshot_roots(&self.spool, &candidate) {
            let reason = format!("candidate mailbox custody: {error}");
            self.paused = Some(reason.clone());
            self.reload_pause = true;
            return ReloadOutcome::Paused {
                reason,
                active_revision: None,
                awaiting_seal: None,
            };
        }
        self.resolver = candidate;
        self.revision = self.revision.wrapping_add(1);
        let reconciled = self.reconcile(now, false);
        match (reconciled, self.awaiting_seal()) {
            (Ok(_), Ok(removed)) => {
                self.reload_pause = false;
                self.paused = None;
                self.drain(now);
                ReloadOutcome::Active {
                    revision: self.revision,
                    removed,
                }
            }
            (result, roots) => {
                let mut reasons = Vec::new();
                if let Err(error) = result {
                    reasons.push(format!("reconciliation: {error}"));
                }
                if let Err(error) = &roots {
                    reasons.push(format!("retained roots: {error}"));
                }
                let reason = format!(
                    "candidate active but admission paused: {}",
                    reasons.join("; ")
                );
                self.paused = Some(reason.clone());
                self.reload_pause = true;
                ReloadOutcome::Paused {
                    reason,
                    active_revision: Some(self.revision),
                    awaiting_seal: roots.ok(),
                }
            }
        }
    }
}
