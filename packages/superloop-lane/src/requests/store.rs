//! Descriptor-pinned request custody and per-loop shape evidence.

#[path = "channel.rs"]
mod channel;
pub(super) mod hold;
#[cfg(test)]
mod publication_tests;
mod queue;
#[path = "rewrite.rs"]
mod rewrite;
mod snapshot;
#[cfg(test)]
#[path = "test_helper.rs"]
pub(super) mod test_helper;
mod view;

use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{Read as _, Write as _};
use std::os::fd::{AsFd, AsRawFd as _, OwnedFd};
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nix::dir::Dir;
use nix::errno::Errno;
use nix::fcntl::{OFlag, OpenHow, ResolveFlag, openat2, renameat};
use nix::sys::stat::{Mode as FileMode, SFlag, fchmod, fstat};
use nix::unistd::{UnlinkatFlags, unlinkat};
use serde_json::{Value, json};

use super::{
    Mode, RequestRecord,
    modes::{ModeLedger, ModeTarget},
};
use crate::error::LaneError;

const RUN_FILE: &str = "door-requests.json";
const SHAPES_FILE: &str = "door-shapes.json";
const LEARNED_FILE: &str = "door-learned.json";
const MAX_LEARNED_BYTES: usize = 4 * 1_048_576;
const MAX_LEARNED_HISTORY_BYTES: usize = 65_536;
const LOCK_FILE: &str = "door-requests.lock";
// A writer holds the lock through every leaf and directory sync, and loaded-disk
// journal waits can exceed two seconds; readers get the writers' 15-second
// acquisition allowance. This bounds acquisition, not a stalled kernel sync.
const READER_LOCK_WAIT: Duration = Duration::from_secs(15);
const WRITER_LOCK_WAIT: Duration = Duration::from_secs(15);
const ATTEMPT_FILE: &str = "door-requests-attempt.json";
const MODES_FILE: &str = "door-modes.json";
const MAX_RUN_BYTES: usize = 8 * 1_048_576;
const MAX_SHAPES_BYTES: usize = 16 * 1_048_576;
const MAX_ATTEMPT_BYTES: usize = 12_288;
const MAX_MODES_BYTES: usize = 1_048_576;
const MAX_REQUESTS_PER_RUN: usize = 2048;
const MAX_RUNS: usize = 512;
const MAX_REQUESTS: usize = 16_384;
pub(crate) const RUN_CAP_REMEDY: &str = "this run is at its own cap; once its round ends, retire LOOP RUN and continue the work in a new run";
pub(crate) const LOOP_CAP_REMEDY: &str = "retire LOOP RUN for a finished run to free room";
#[cfg(test)]
type WriterPollHook = Box<dyn FnOnce(bool)>;
static STAGE_SEQUENCE: AtomicU64 = AtomicU64::new(0);
type RunSnapshot = (Option<Vec<u8>>, u64, Vec<RequestRecord>);

#[cfg(not(test))]
pub(super) const fn reader_lock_wait() -> Duration {
    READER_LOCK_WAIT
}

#[cfg(test)]
pub(super) fn reader_lock_wait() -> Duration {
    if let Some(wait) = READER_LOCK_WAIT_OVERRIDE.with(std::cell::Cell::get) {
        return wait;
    }
    READER_LOCK_WAIT
}

#[cfg(not(test))]
const fn writer_lock_wait() -> Duration {
    WRITER_LOCK_WAIT
}

#[cfg(test)]
fn writer_lock_wait() -> Duration {
    if let Some(wait) = WRITER_LOCK_WAIT_OVERRIDE.with(std::cell::Cell::get) {
        return wait;
    }
    WRITER_LOCK_WAIT
}

// Diagnostic only: flock remains authoritative. Never infer a kernel holder
// from ticket metadata or claim to know a reader in another process.
static LOCK_HOLDERS: Mutex<BTreeMap<(u64, u64), String>> = Mutex::new(BTreeMap::new());
static READ_HOLDERS: Mutex<BTreeMap<(u64, u64), BTreeMap<u64, ReaderHold>>> =
    Mutex::new(BTreeMap::new());
static READ_SEQUENCE: AtomicU64 = AtomicU64::new(1);
static WRITER_QUEUE: queue::Queue = queue::Queue::new();
static JOIN_ORDER: Mutex<()> = Mutex::new(());
const TURN_META_WAIT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
struct ReaderHold {
    request_id: Option<String>,
    acquired_unix_ms: u64,
}

#[derive(Debug)]
struct ReaderObservation {
    key: (u64, u64),
    sequence: u64,
    loop_name: String,
    request_id: Option<String>,
    acquired_unix_ms: u64,
    started: Instant,
    logged_acquisition: bool,
}

fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| u64::try_from(duration.as_millis()).ok())
        .unwrap_or_default()
}

fn local_readers(key: (u64, u64)) -> Vec<ReaderHold> {
    READ_HOLDERS
        .lock()
        .ok()
        .and_then(|holders| {
            holders
                .get(&key)
                .map(|rows| rows.values().cloned().collect())
        })
        .unwrap_or_default()
}

fn emit_lock_event(value: &Value) {
    #[cfg(test)]
    LOCK_EVENTS.with(|events| events.borrow_mut().push(value.clone()));
    let _logged = writeln!(std::io::stderr().lock(), "door-request-lock {value}");
}

#[derive(Debug)]
pub(crate) struct StoreLock {
    file: Option<File>,
    holder: Option<(u64, u64)>,
    reader: Option<ReaderObservation>,
    observation: Option<hold::Guard>,
    view: Option<view::Guard>,
    turn: Option<queue::SharedTicket>,
    #[cfg(test)]
    read_started: Option<Instant>,
}

impl Drop for StoreLock {
    fn drop(&mut self) {
        #[cfg(test)]
        if let Some(started) = self.read_started {
            READ_HOLD_WALLS.with(|walls| walls.borrow_mut().push(started.elapsed()));
        }
        drop(self.view.take());
        if let Some(observation) = &mut self.observation {
            observation.releasing();
        }
        drop(self.file.take());
        drop(self.turn.take());
        if let Some(reader) = self.reader.take() {
            if let Ok(mut holders) = READ_HOLDERS.lock()
                && let Some(rows) = holders.get_mut(&reader.key)
            {
                rows.remove(&reader.sequence);
                if rows.is_empty() {
                    holders.remove(&reader.key);
                }
            }
            if reader.logged_acquisition {
                emit_lock_event(&json!({
                    "loop":reader.loop_name,"request_id":reader.request_id,"lock":LOCK_FILE,
                    "operation":"read","outcome":"released","read_hold_id":reader.sequence,
                    "acquired_unix_ms":reader.acquired_unix_ms,
                    "hold_seconds":reader.started.elapsed().as_secs_f64()
                }));
            }
        }
        if let Some(key) = self.holder
            && let Ok(mut holders) = LOCK_HOLDERS.lock()
        {
            holders.remove(&key);
        }
        drop(self.observation.take());
    }
}

pub(super) enum ReadFailure {
    Contended(LaneError),
    Other(LaneError),
}

impl ReadFailure {
    pub(super) const fn is_contention(&self) -> bool {
        matches!(self, Self::Contended(_))
    }

    pub(super) fn into_error(self) -> LaneError {
        match self {
            Self::Contended(error) | Self::Other(error) => error,
        }
    }
}

impl From<LaneError> for ReadFailure {
    fn from(error: LaneError) -> Self {
        Self::Other(error)
    }
}

fn problem(kind: &'static str, detail: impl Into<String>) -> LaneError {
    LaneError::input(kind, detail)
}

#[allow(dead_code)] // The serving caller selects the claim in the next cut.
fn workspace_claim_ground(
    record: &RequestRecord,
    request: &crate::door::WorkspaceRequest,
    immediate: bool,
) -> Result<(), LaneError> {
    let value = record.value();
    let detail = &value["effect"]["workspace"];
    if value["schema"] != 7
        || value["operation"] != "compute-workspace"
        || value["class"] != "compute"
        || value["effect"]["state"] != "pending"
        || value["state"] == "marked"
        || value["label"]["treatment"] == "refuse"
        || detail["envelope"] != json!(request.envelope())
        || detail["grant"] != json!(request.grant())
        || detail["policy_revision"] != request.grant().quick_policy_digest
    {
        return Err(problem(
            "door-workspace-context-differs",
            "workspace claim and protected request differ",
        ));
    }
    let state = value["state"].as_str();
    let label_allow = state == Some("adjudicated") && value["label"]["treatment"] == "allow";
    let agent_allow =
        value["would_do_source"] == "agent" && value["would_do"]["decision"] == "allow";
    let exact_allow = value["would_do"]["decision"] == "allow"
        && (value["would_do_source"] == "quick-rule"
            || (value["would_do_source"] == "fast-lane" && !value["matched_rule"].is_null()));
    let allowed = match value["mode"].as_str() {
        Some("allow") => immediate && state.is_none(),
        Some("enforce") => {
            (immediate && state.is_none() && exact_allow)
                || (!immediate && state == Some("waiting") && agent_allow)
                || (!immediate && label_allow)
        }
        Some("audit") => !immediate && ((state == Some("waiting") && agent_allow) || label_allow),
        _ => false,
    };
    if !allowed {
        return Err(problem(
            "requests-state-refusal",
            "workspace request has no claimable mode ground",
        ));
    }
    Ok(())
}

pub(crate) fn is_lock_contention(error: &LaneError) -> bool {
    error.kind == "requests-record-refusal"
        && error.detail.starts_with(&format!(
            "request lock: {}",
            std::io::Error::from_raw_os_error(libc::EAGAIN)
        ))
}

fn open_child(
    parent: &impl AsFd,
    name: &str,
    flags: OFlag,
    mode: u32,
) -> Result<OwnedFd, LaneError> {
    openat2(
        parent,
        Path::new(name),
        OpenHow::new()
            .flags(flags | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW)
            .mode(FileMode::from_bits_truncate(mode))
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )
    .map_err(|error| problem("requests-record-refusal", format!("{name}: {error}")))
}

fn checked_dir(fd: &OwnedFd, owner: u32) -> Result<(), LaneError> {
    let stat = fstat(fd).map_err(|error| problem("requests-record-refusal", error.to_string()))?;
    if SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT != SFlag::S_IFDIR
        || stat.st_uid != owner
        || stat.st_mode & 0o7777 != 0o700
    {
        return Err(problem(
            "requests-record-refusal",
            "directory owner or mode differs",
        ));
    }
    Ok(())
}

pub(super) fn read_leaf(
    parent: &impl AsFd,
    name: &str,
    owner: u32,
    limit: usize,
) -> Result<Option<Vec<u8>>, LaneError> {
    let fd = match openat2(
        parent,
        Path::new(name),
        OpenHow::new()
            .flags(OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    ) {
        Ok(fd) => fd,
        Err(Errno::ENOENT) => return Ok(None),
        Err(error) => {
            return Err(problem(
                "requests-record-refusal",
                format!("{name}: {error}"),
            ));
        }
    };
    let stat = fstat(&fd).map_err(|error| problem("requests-record-refusal", error.to_string()))?;
    if SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT != SFlag::S_IFREG
        || stat.st_uid != owner
        || stat.st_mode & 0o7777 != 0o600
        || usize::try_from(stat.st_size)
            .ok()
            .is_none_or(|size| size > limit)
    {
        return Err(problem(
            "requests-record-refusal",
            format!("{name} owner, mode or size differs"),
        ));
    }
    let mut bytes = Vec::new();
    let read = File::from(fd)
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes);
    hold::read_bytes(bytes.len());
    read.map_err(|error| problem("requests-record-refusal", error.to_string()))?;
    if bytes.len() > limit {
        return Err(problem(
            "requests-record-refusal",
            format!("{name} exceeds reader limit"),
        ));
    }
    Ok(Some(bytes))
}

pub(super) fn replace_leaf(
    parent: &OwnedFd,
    name: &str,
    bytes: &[u8],
    owner: u32,
    limit: usize,
) -> Result<(), LaneError> {
    replace_leaf_inner(parent, name, bytes, owner, limit, true)
}

pub(super) fn replace_leaf_without_sync(
    parent: &OwnedFd,
    name: &str,
    bytes: &[u8],
    owner: u32,
    limit: usize,
) -> Result<(), LaneError> {
    replace_leaf_inner(parent, name, bytes, owner, limit, false)
}

fn replace_leaf_inner(
    parent: &OwnedFd,
    name: &str,
    bytes: &[u8],
    owner: u32,
    limit: usize,
    durable: bool,
) -> Result<(), LaneError> {
    if bytes.len() > limit {
        return Err(problem(
            "requests-record-refusal",
            format!("{name} exceeds reader limit"),
        ));
    }
    let _prior = read_leaf(parent, name, owner, limit)?;
    let sequence = STAGE_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let temporary = format!(".{name}.{}.{sequence}.tmp", std::process::id());
    let fd = open_child(
        parent,
        &temporary,
        OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL,
        0o600,
    )?;
    let mut file = File::from(fd);
    let result = (|| {
        file.set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(|error| problem("requests-record-refusal", error.to_string()))?;
        file.write_all(bytes)
            .map_err(|error| problem("requests-record-refusal", error.to_string()))?;
        if durable {
            #[cfg(test)]
            if name != queue::TURN_STATE {
                BEFORE_LEAF_SYNC.with(|hook| {
                    if let Some(action) = hook.borrow_mut().take() {
                        action();
                    }
                });
            }
            file.sync_data()
                .map_err(|error| problem("requests-record-refusal", error.to_string()))?;
        }
        renameat(parent, temporary.as_str(), parent, name)
            .map_err(|error| problem("requests-record-refusal", error.to_string()))?;
        if durable {
            File::from(
                nix::unistd::dup(parent)
                    .map_err(|error| problem("requests-record-refusal", error.to_string()))?,
            )
            .sync_data()
            .map_err(|error| problem("requests-record-refusal", error.to_string()))?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _removed = unlinkat(parent, temporary.as_str(), UnlinkatFlags::NoRemoveDir);
    }
    result
}

#[cfg(test)]
type ReaderAttemptHook = Box<dyn FnOnce(Option<Instant>)>;

#[cfg(test)]
thread_local! {
    static BEFORE_READER_LOCK_SLEEP: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    pub(crate) static BEFORE_READER_LOCK_ATTEMPT: std::cell::RefCell<Option<ReaderAttemptHook>> = const { std::cell::RefCell::new(None) };
    pub(crate) static WRITER_LOCK_WAIT_OVERRIDE: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
    pub(crate) static READER_LOCK_WAIT_OVERRIDE: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
    pub(crate) static BEFORE_LEAF_SYNC: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    pub(crate) static WRITE_ACQUISITIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static FAIL_SHAPE_WRITE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    pub(crate) static CHECK_ACTIVE_FILING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAIL_MODE_WRITE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FILE_CAP: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    static LOOP_CAP: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    static RUN_CAP: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    static FAIL_WAIT_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAIL_EFFECT_WRITE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAIL_WAITING_WRITE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAIL_OBSERVED_WRITE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static CHANGE_FILE_SNAPSHOT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static FAIL_INCOMPLETE_ID: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static AFTER_READER_RECORDS: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static AFTER_FIRST_LOCK_MISS: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    pub(crate) static AFTER_READER_LOCK_CONTENTION: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static AFTER_READER_LOCK_TIMEOUT: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static AFTER_READER_LOCK_ACQUIRED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static READ_ACQUISITIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(crate) static READ_HOLD_WALLS: std::cell::RefCell<Vec<Duration>> = const { std::cell::RefCell::new(Vec::new()) };
    static LOCK_EVENTS: std::cell::RefCell<Vec<Value>> = const { std::cell::RefCell::new(Vec::new()) };
    static TURN_EVENTS: std::cell::RefCell<Vec<Value>> = const { std::cell::RefCell::new(Vec::new()) };
    static AFTER_WRITER_POLL: std::cell::RefCell<Option<WriterPollHook>> = const { std::cell::RefCell::new(None) };
    pub(crate) static AFTER_WRITER_LOCK_CONTENTION: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    pub(crate) static AFTER_WRITER_LOCK_RETRY: std::cell::RefCell<Option<Box<dyn FnMut()>>> = const { std::cell::RefCell::new(None) };
    pub(crate) static AFTER_WRITER_LOCK_ACQUIRED: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    pub(crate) static AFTER_WRITER_LOCK_TIMEOUT: std::cell::RefCell<Option<Box<dyn FnOnce()>>> = const { std::cell::RefCell::new(None) };
    static STRETCH_SHARED_HOLD: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
    static LOCK_RETRY_CLOCK: std::cell::RefCell<Option<std::rc::Rc<FixtureLockClock>>> = const { std::cell::RefCell::new(None) };
    static FIRST_LOCK_SLEEP_USED_LOCAL_TICKET: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
struct FixtureLockClock {
    now: std::cell::Cell<Instant>,
    waited: std::cell::Cell<Duration>,
}

#[cfg(test)]
struct RestoreLockClock(Option<std::rc::Rc<FixtureLockClock>>);

#[cfg(test)]
impl Drop for RestoreLockClock {
    fn drop(&mut self) {
        LOCK_RETRY_CLOCK.with(|slot| {
            slot.replace(self.0.take());
        });
    }
}

#[cfg(test)]
fn with_fixture_lock_clock<T>(f: impl FnOnce() -> T) -> (T, std::rc::Rc<FixtureLockClock>) {
    let clock = std::rc::Rc::new(FixtureLockClock {
        now: std::cell::Cell::new(Instant::now()),
        waited: std::cell::Cell::new(Duration::ZERO),
    });
    let _restore =
        RestoreLockClock(LOCK_RETRY_CLOCK.with(|slot| slot.replace(Some(clock.clone()))));
    (f(), clock)
}

#[cfg(test)]
fn lock_retry_now() -> Instant {
    LOCK_RETRY_CLOCK.with(|slot| {
        slot.borrow()
            .as_ref()
            .map_or_else(Instant::now, |clock| clock.now.get())
    })
}

#[cfg(not(test))]
fn lock_retry_now() -> Instant {
    Instant::now()
}

fn lock_retry_sleep(bound: Duration, ticket: Option<&queue::Ticket<'_>>) {
    #[cfg(test)]
    FIRST_LOCK_SLEEP_USED_LOCAL_TICKET.with(|slot| {
        if slot.get().is_none() {
            slot.set(Some(ticket.is_some()));
        }
    });
    #[cfg(test)]
    if LOCK_RETRY_CLOCK.with(|slot| {
        let Some(clock) = slot.borrow().as_ref().cloned() else {
            return false;
        };
        clock.now.set(clock.now.get() + bound);
        clock.waited.set(clock.waited.get() + bound);
        true
    }) {
        return;
    }
    if let Some(ticket) = ticket {
        ticket.wait_turn(bound);
    } else {
        std::thread::sleep(bound);
    }
}

pub(super) fn wait_now() -> Instant {
    lock_retry_now()
}

pub(super) fn wait_pause(bound: Duration) {
    lock_retry_sleep(bound, None);
}

#[cfg(test)]
fn after_reader_records() {
    AFTER_READER_RECORDS.with(|hook| {
        if let Some(action) = hook.borrow_mut().take() {
            action();
        }
    });
}

#[cfg(test)]
fn after_first_lock_miss() {
    AFTER_FIRST_LOCK_MISS.with(|hook| {
        if let Some(action) = hook.borrow_mut().take() {
            action();
        }
    });
}

#[cfg(test)]
fn after_reader_lock_contention() {
    AFTER_READER_LOCK_CONTENTION.with(|hook| {
        if let Some(action) = hook.borrow_mut().take() {
            action();
        }
    });
}

#[cfg(test)]
fn after_reader_lock_timeout() {
    AFTER_READER_LOCK_TIMEOUT.with(|hook| {
        if let Some(action) = hook.borrow_mut().take() {
            action();
        }
    });
}

#[cfg(test)]
fn after_reader_lock_acquired() {
    READ_ACQUISITIONS.with(|count| count.set(count.get() + 1));
    AFTER_READER_LOCK_ACQUIRED.with(|hook| {
        if let Some(action) = hook.borrow_mut().take() {
            action();
        }
    });
}

#[cfg(test)]
fn stretch_shared_hold() {
    STRETCH_SHARED_HOLD.with(|duration| {
        if let Some(duration) = duration.get() {
            std::thread::sleep(duration);
        }
    });
}

#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) enum FixtureFault {
    WaitRead,
    EffectWrite,
    WaitingWrite,
    ObservedWrite,
    ChangedSnapshot,
    LoopFull,
    RunsFull,
    InvalidIncomplete,
}

#[cfg(test)]
pub(crate) fn fixture_fault(fault: Option<FixtureFault>) {
    FAIL_WAIT_READ.with(|value| value.set(matches!(fault, Some(FixtureFault::WaitRead))));
    FAIL_EFFECT_WRITE.with(|value| value.set(matches!(fault, Some(FixtureFault::EffectWrite))));
    FAIL_WAITING_WRITE.with(|value| value.set(matches!(fault, Some(FixtureFault::WaitingWrite))));
    FAIL_OBSERVED_WRITE.with(|value| value.set(matches!(fault, Some(FixtureFault::ObservedWrite))));
    CHANGE_FILE_SNAPSHOT
        .with(|value| value.set(matches!(fault, Some(FixtureFault::ChangedSnapshot))));
    FAIL_INCOMPLETE_ID
        .with(|value| value.set(matches!(fault, Some(FixtureFault::InvalidIncomplete))));
    if matches!(fault, Some(FixtureFault::InvalidIncomplete)) {
        FILE_CAP.with(|cap| cap.set(Some(0)));
    }
    LOOP_CAP.with(|value| {
        value.set(if matches!(fault, Some(FixtureFault::LoopFull)) {
            Some(0)
        } else {
            None
        });
    });
    RUN_CAP.with(|value| {
        value.set(if matches!(fault, Some(FixtureFault::RunsFull)) {
            Some(0)
        } else {
            None
        });
    });
}

#[cfg(test)]
fn file_cap() -> usize {
    #[cfg(test)]
    if let Some(limit) = FILE_CAP.with(std::cell::Cell::get) {
        return limit;
    }
    MAX_REQUESTS_PER_RUN
}

#[cfg(not(test))]
const fn file_cap() -> usize {
    MAX_REQUESTS_PER_RUN
}

#[cfg(test)]
pub(crate) fn fixture_file_cap(limit: Option<usize>) {
    FILE_CAP.with(|cap| cap.set(limit));
}

fn write_shapes_after_run(
    parent: &OwnedFd,
    name: &str,
    bytes: &[u8],
    owner: u32,
    limit: usize,
) -> Result<(), LaneError> {
    #[cfg(test)]
    if FAIL_SHAPE_WRITE.with(|fail| fail.replace(false)) {
        return Err(problem(
            "requests-record-refusal",
            "fixture shape write failure",
        ));
    }
    replace_leaf(parent, name, bytes, owner, limit)
}

fn decode_run(bytes: Option<&[u8]>, run: &str) -> Result<(u64, Vec<RequestRecord>), LaneError> {
    let Some(bytes) = bytes else {
        return Ok((0, Vec::new()));
    };
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| problem("requests-record-refusal", "run record is not JSON"))?;
    let object = value
        .as_object()
        .ok_or_else(|| problem("requests-record-refusal", "run record is not an object"))?;
    if object.len() != 4
        || !["schema", "run", "revision", "requests"]
            .iter()
            .all(|key| object.contains_key(*key))
        || value["schema"] != 1
        || value["run"] != run
    {
        return Err(problem(
            "requests-record-refusal",
            "run record shape differs",
        ));
    }
    let revision = value["revision"]
        .as_u64()
        .filter(|revision| *revision > 0)
        .ok_or_else(|| problem("requests-record-refusal", "run revision is invalid"))?;
    let rows = value["requests"]
        .as_array()
        .filter(|rows| rows.len() <= MAX_REQUESTS_PER_RUN)
        .ok_or_else(|| {
            problem(
                "requests-record-refusal",
                format!("run request list exceeds limit; {RUN_CAP_REMEDY}"),
            )
        })?;
    let mut seen = HashSet::new();
    let mut requests = Vec::with_capacity(rows.len());
    for row in rows {
        let request = RequestRecord::decode(row.clone())?;
        if request.run() != run || !seen.insert(request.id().to_owned()) {
            return Err(problem(
                "requests-record-refusal",
                "run request identity differs",
            ));
        }
        requests.push(request);
    }
    Ok((revision, requests))
}

fn encode_run(run: &str, revision: u64, requests: &[RequestRecord]) -> Result<Vec<u8>, LaneError> {
    let bytes = serde_json::to_vec(&json!({"schema":1,"run":run,"revision":revision,
        "requests":requests.iter().map(RequestRecord::value).collect::<Vec<_>>()}))
    .map_err(|error| problem("requests-record-refusal", error.to_string()))?;
    if bytes.len() > MAX_RUN_BYTES || requests.len() > MAX_REQUESTS_PER_RUN {
        return Err(problem(
            "requests-store-full",
            format!("run request list exceeds limit; {RUN_CAP_REMEDY}"),
        ));
    }
    Ok(bytes)
}

/// Project validated lane rows into the shared door contribution calculation.
/// The receiving owner supplies the checked mode and learned rows from its live
/// mutation; this projection neither reads custody nor stages a write.
#[allow(dead_code)] // Reserved for the addressed owner stage; no production caller yet.
fn checked_door_contribution(
    before: Option<&RequestRecord>,
    after: &RequestRecord,
    settings: execute_command::learning::CheckedContributionRows,
    learned: execute_command::learning::CheckedLearnedRows<'_>,
) -> Result<
    execute_command::learning::DoorContribution,
    execute_command::learning::DoorContributionError,
> {
    use execute_command::learning::{
        ContributionSide, DoorContributionView, calculate_door_contributions,
    };

    calculate_door_contributions(
        DoorContributionView {
            before: before
                .map(|row| door_request_view(row.value(), ContributionSide::Committed))
                .transpose()?,
            after: door_request_view(after.value(), ContributionSide::Proposed)?,
        },
        settings,
        learned,
    )
}

/// Interpret one side of the door calculation. The entry above supplies only
/// validated records; the value seam lets fixtures distinguish malformed sides.
fn door_request_view(
    value: &Value,
    side: execute_command::learning::ContributionSide,
) -> Result<
    execute_command::learning::DoorRequestView<'_>,
    execute_command::learning::DoorContributionError,
> {
    use execute_command::learning::{
        ContributionSide, DoorContributionError, DoorEffect, DoorRequestView,
    };

    let fault = match side {
        ContributionSide::Committed => DoorContributionError::InvalidCommittedState,
        ContributionSide::Proposed => DoorContributionError::ProposedValueConflict,
    };
    let effect = match value["effect"]["state"].as_str() {
        Some("pending") => DoorEffect::Pending,
        Some("completed") => DoorEffect::Completed,
        Some("refused") => DoorEffect::Refused,
        Some("interrupted") => DoorEffect::Interrupted,
        Some("not-started") => DoorEffect::NotStarted,
        Some("incomplete") => DoorEffect::Incomplete,
        Some("unknown") => DoorEffect::Unknown,
        _ => return Err(fault),
    };
    Ok(DoorRequestView {
        id: value["id"].as_str().ok_or(fault)?,
        run: value["run"].as_str().ok_or(fault)?,
        class: value["class"].as_str().ok_or(fault)?,
        operation: value["operation"].as_str().ok_or(fault)?,
        shape_key: value["shape_key"].as_str().ok_or(fault)?,
        feedback: super::command::feedback(value),
        effect,
        owner_state: value["state"].as_str(),
    })
}

/// One checked request's contribution to the legacy `door-shapes` group.
/// This legacy view keys by class and shape key; the shared door calculation
/// keys by class, operation and shape key.
#[derive(Clone, Debug)]
struct ShapeContribution {
    key: (String, String),
    counts: Vec<&'static str>,
    request_id: Value,
    settings: Value,
}

impl ShapeContribution {
    fn from_request(request: &RequestRecord) -> Self {
        let value = request.value();
        let mut counts = vec!["requests"];
        counts.push(
            match value["would_do"]["decision"].as_str().unwrap_or_default() {
                "allow" => "would_allow",
                "refuse" => "would_refuse",
                "refer" => "would_refer",
                _ => "would_undecided",
            },
        );
        if let Some(treatment) = value["label"]["treatment"].as_str() {
            counts.push(if treatment == "allow" {
                "labels_allow"
            } else {
                "labels_refuse"
            });
            if let Some(name) = super::command::feedback(value).comparison_group() {
                counts.push(name);
            }
        }
        counts.push(match value["effect"]["state"].as_str() {
            Some("completed") => "effect_completed",
            Some("refused") => "effect_refused",
            Some("interrupted") => "effect_interrupted",
            Some("not-started") => "effect_not_started",
            Some("incomplete") => "effect_incomplete",
            Some("unknown") => "effect_unknown",
            _ => "effect_pending",
        });
        Self {
            key: (
                value["class"].as_str().unwrap_or_default().to_owned(),
                value["shape_key"].as_str().unwrap_or_default().to_owned(),
            ),
            counts,
            request_id: value["id"].clone(),
            settings: json!({"class":value["class_setting"],"loop":value["loop_setting"],"floor":value["floor"]}),
        }
    }

    fn add_to(&self, group: &mut Value) {
        for name in &self.counts {
            group[*name] = json!(group[*name].as_u64().unwrap_or(0) + 1);
        }
        if let Some(ids) = group["request_ids"].as_array_mut() {
            ids.push(self.request_id.clone());
        }
        if let Some(saved) = group["settings"].as_array_mut()
            && !saved.contains(&self.settings)
        {
            saved.push(self.settings.clone());
        }
    }
}

/// An owner-held per-loop door store. The run's custody owns its requests.
pub struct Store {
    runs: OwnedFd,
    state: OwnedFd,
    owner: u32,
    loop_uid: u32,
    loop_name: String,
    floor: Mode,
    state_path: PathBuf,
    loop_root: PathBuf,
    registry_digest: String,
    reader_deadline: Option<Instant>,
    reader_budget: Option<Duration>,
    writer_deadline: Option<Instant>,
    strict_writer_deadline: bool,
    request_id: Option<String>,
    wait_credit: Option<std::sync::Arc<crate::door::RequestWait>>,
    stop_observer: Option<std::sync::Arc<crate::door::RequestWait>>,
}

impl Store {
    /// Pin a request's store view with one deadline for all of its lock waits.
    pub(crate) fn for_request(&self, deadline: Instant) -> Result<Self, LaneError> {
        Ok(Self {
            runs: self
                .runs
                .try_clone()
                .map_err(|error| problem("requests-record-refusal", error.to_string()))?,
            state: self
                .state
                .try_clone()
                .map_err(|error| problem("requests-record-refusal", error.to_string()))?,
            owner: self.owner,
            loop_uid: self.loop_uid,
            loop_name: self.loop_name.clone(),
            floor: self.floor,
            state_path: self.state_path.clone(),
            loop_root: self.loop_root.clone(),
            registry_digest: self.registry_digest.clone(),
            reader_deadline: Some(deadline),
            reader_budget: None,
            writer_deadline: Some(deadline),
            strict_writer_deadline: false,
            request_id: None,
            wait_credit: None,
            stop_observer: None,
        })
    }

    /// Publish after the reply under a fresh, uncredited lock-admission bound.
    pub(crate) fn publish_after_reply(&self, id: &str) -> Result<RequestRecord, LaneError> {
        self.publication_view(self.publication_deadline(Instant::now()))?
            .with_request_id(id)
            .publish_waiting(id)
    }

    fn publication_deadline(&self, now: Instant) -> Instant {
        let floor = now + Duration::from_secs(300);
        let credit = self
            .wait_credit
            .as_ref()
            .map_or(Duration::ZERO, |wait| wait.maximum_credit());
        self.writer_deadline
            .map_or(floor, |deadline| floor.max(deadline + credit))
    }

    fn publication_view(&self, deadline: Instant) -> Result<Self, LaneError> {
        let mut view = self.for_request(deadline)?;
        view.strict_writer_deadline = true;
        Ok(view)
    }

    pub(crate) fn with_wait_credit(
        mut self,
        wait: std::sync::Arc<crate::door::RequestWait>,
    ) -> Self {
        self.stop_observer = Some(std::sync::Arc::clone(&wait));
        self.wait_credit = Some(wait);
        self
    }

    /// Observe the request ending during a lock wait without sending credit frames.
    pub(crate) fn with_stop_observer(
        mut self,
        wait: std::sync::Arc<crate::door::RequestWait>,
    ) -> Self {
        self.stop_observer = Some(wait);
        self
    }

    pub(crate) fn request_deadline(&self, base: Instant) -> Instant {
        self.wait_credit
            .as_ref()
            .map_or(base, |wait| wait.deadline(base))
    }

    fn credited_wait(&self) -> Duration {
        self.wait_credit
            .as_ref()
            .map_or(Duration::ZERO, |wait| wait.elapsed())
    }

    pub(crate) fn with_request_id(mut self, id: &str) -> Self {
        self.request_id = Some(id.to_owned());
        self
    }

    /// Retry only shared-lock contention until this caller's absolute deadline.
    /// Record validation errors and writer acquisition retain their own rules.
    pub(crate) const fn with_reader_deadline(mut self, deadline: Instant) -> Self {
        self.reader_deadline = Some(deadline);
        self.reader_budget = None;
        self
    }

    /// Give each measurement read a fresh budget for retrying shared-lock contention.
    pub(crate) const fn with_reader_budget(mut self, budget: Duration) -> Self {
        self.reader_budget = Some(budget);
        self.reader_deadline = None;
        self
    }

    fn read_deadline(&self) -> Option<Instant> {
        self.reader_budget
            .map(|budget| Instant::now() + budget)
            .or(self.reader_deadline)
    }

    /// Resolve the registry grant and pin both roots in the entry namespace.
    ///
    /// # Errors
    ///
    /// Refuses unsafe ancestry, an invalid grant, or a changed state directory.
    pub fn open(owner_home: &Path, loop_name: &str, _create: bool) -> Result<Self, LaneError> {
        Self::open_inner(owner_home, loop_name, false)
    }

    /// Open policy inputs for any registered loop, including one without a door grant.
    ///
    /// # Errors
    /// Refuses unsafe standard roots or invalid owner-held configuration.
    pub fn open_for_snapshot(owner_home: &Path, loop_name: &str) -> Result<Self, LaneError> {
        Self::open_inner(owner_home, loop_name, true)
    }

    fn open_inner(owner_home: &Path, loop_name: &str, snapshot: bool) -> Result<Self, LaneError> {
        loop_home::validate_name(loop_name)
            .map_err(|error| problem("requests-record-refusal", error.message()))?;
        let owner = nix::unistd::Uid::effective().as_raw();
        let registry_parent = owner_home.join(".config/loops");
        let registry_dir = crate::home::pin_parent(&registry_parent, owner)?;
        let registry_fd = open_child(&registry_dir, "registry.toml", OFlag::O_RDONLY, 0)?;
        let stat = fstat(&registry_fd)
            .map_err(|error| problem("requests-record-refusal", error.to_string()))?;
        if SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT != SFlag::S_IFREG
            || stat.st_uid != owner
            || stat.st_mode & 0o7777 != loop_home::mail::acl::preserved_mode(&registry_fd, 0o600)
        {
            return Err(problem(
                "requests-record-refusal",
                "registry owner or mode differs",
            ));
        }
        let registry = loop_home::registry::load_registry_from_file(&mut File::from(registry_fd))
            .map_err(|error| problem("requests-record-refusal", error.message()))?;
        let row = registry
            .row(loop_name, owner_home)
            .map_err(|error| problem("requests-record-refusal", error.message()))?;
        let standard_runs = row.home.join("runs");
        let runs_root = registry
            .runs_root(loop_name)
            .or_else(|| snapshot.then_some(standard_runs.as_path()))
            .ok_or_else(|| problem("requests-record-refusal", "runs root is absent"))?;
        let runs = crate::home::pin_parent(runs_root, owner)?;
        let config_path = registry_parent.join(loop_name);
        let config = crate::home::pin_parent(&config_path, owner)?;
        let state = config;
        let floor = row.door_floor.map_or(Mode::Audit, |floor| match floor {
            loop_home::registry::DoorFloor::Audit => Mode::Audit,
            loop_home::registry::DoorFloor::Enforce => Mode::Enforce,
            loop_home::registry::DoorFloor::Allow => Mode::Allow,
        });
        Ok(Self {
            reader_deadline: None,
            reader_budget: None,
            writer_deadline: None,
            strict_writer_deadline: false,
            request_id: None,
            wait_credit: None,
            stop_observer: None,
            runs,
            state,
            owner,
            loop_uid: row.uid,
            loop_name: loop_name.to_owned(),
            floor,
            state_path: config_path.join(SHAPES_FILE),
            loop_root: row.home.clone(),
            registry_digest: execute_command::rubric::sha256_digest(
                row.to_registry_json().as_bytes(),
            ),
        })
    }

    /// Path of the per-loop shape record, for host reporting only.
    #[must_use]
    pub fn shape_path(&self) -> &Path {
        &self.state_path
    }

    /// The registry's most permissive admitted mode.
    #[must_use]
    pub const fn floor(&self) -> Mode {
        self.floor
    }

    pub(crate) fn retirement_guard(
        &self,
        run: &str,
        runs: &impl AsFd,
        dry_run: bool,
    ) -> Result<Option<StoreLock>, LaneError> {
        let held =
            fstat(runs).map_err(|error| problem("requests-record-refusal", error.to_string()))?;
        let opened = fstat(&self.runs)
            .map_err(|error| problem("requests-record-refusal", error.to_string()))?;
        if (held.st_dev, held.st_ino) != (opened.st_dev, opened.st_ino) {
            return Err(problem(
                "requests-record-refusal",
                "retirement runs descriptor differs from request custody",
            ));
        }
        if !dry_run {
            self.recover_if_unpublished(run)?;
        }
        let guard =
            if dry_run && read_leaf(self.state_dir(), LOCK_FILE, self.owner, 4096)?.is_none() {
                None
            } else {
                Some(if dry_run {
                    self.lock(false)?
                } else {
                    self.write_lock("retirement_guard")?
                })
            };
        let collection = self.channel_run_rows(run)?;
        let mut rows = match openat2(
            &self.runs,
            format!(".launch-{run}").as_str(),
            OpenHow::new()
                .flags(OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
                .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
        ) {
            Err(Errno::ENOENT) => Vec::new(),
            Err(error) => return Err(problem("requests-record-refusal", error.to_string())),
            Ok(custody) => {
                self.read_run_from_custody(run, &custody, collection.as_ref())?
                    .2
            }
        };
        if let Some(collection) = &collection {
            let local_ids = rows
                .iter()
                .map(|row| row.id().to_owned())
                .collect::<HashSet<_>>();
            for row in &collection.requests {
                let record = channel::source(row)?;
                if !local_ids.contains(record.id()) {
                    let projected_at =
                        request_core::utc_time(request_core::now_ns().map_err(|error| {
                            problem("requests-record-refusal", error.to_string())
                        })?);
                    rows.push(channel::project(&record, row, &projected_at)?);
                }
            }
        }
        let ledger = self.read_modes()?;
        let mut waiting = Vec::new();
        let mut corrections = Vec::new();
        let mut unpublished = Vec::new();
        for request in &rows {
            let value = request.value();
            if matches!(value["state"].as_str(), Some("waiting" | "marked")) {
                waiting.push(request.id());
            }
            if request.publication_pending() {
                unpublished.push(request.id());
            }
            if correction_pending(request, &ledger)? {
                corrections.push(request.id());
            }
        }
        if !waiting.is_empty() || !corrections.is_empty() || !unpublished.is_empty() {
            return Err(problem(
                "retire-requests-pending",
                format!(
                    "waiting request ids: {}; pending correction ids: {}; unpublished effect ids: {}; inspect requests status {} for unfinished publication; use requests triage {} {} or requests adjudicate for waiting ids, and requests correct-mode {} for corrections before retire",
                    waiting.join(", "),
                    corrections.join(", "),
                    unpublished.join(", "),
                    self.loop_name,
                    self.loop_name,
                    run,
                    self.loop_name
                ),
            ));
        }
        Ok(guard)
    }

    const fn state_dir(&self) -> &OwnedFd {
        &self.state
    }

    fn read_modes(&self) -> Result<ModeLedger, LaneError> {
        let bytes = read_leaf(self.state_dir(), MODES_FILE, self.owner, MAX_MODES_BYTES)?;
        bytes.map_or_else(
            || Ok(ModeLedger::empty(&self.loop_name)),
            |bytes| {
                let value: Value = serde_json::from_slice(&bytes)
                    .map_err(|_| problem("door-mode-record-refusal", "mode history is not JSON"))?;
                ModeLedger::decode(&value, &self.loop_name)
            },
        )
    }

    fn write_modes(&self, ledger: &ModeLedger) -> Result<Value, LaneError> {
        let _phase = hold::phase(hold::Phase::Modes);
        #[cfg(test)]
        if FAIL_MODE_WRITE.with(|fail| fail.replace(false)) {
            return Err(problem(
                "door-mode-record-refusal",
                "fixture mode write failure",
            ));
        }
        self.withdraw_snapshot_for_write();
        let bytes = serde_json::to_vec(&ledger.value())
            .map_err(|error| problem("door-mode-record-refusal", error.to_string()))?;
        replace_leaf(
            self.state_dir(),
            MODES_FILE,
            &bytes,
            self.owner,
            MAX_MODES_BYTES,
        )?;
        Ok(self.publish_after_write())
    }

    /// Read the protected class and loop-wide mode history without changing it.
    ///
    /// # Errors
    ///
    /// Refuses a changed mode record or lock.
    pub fn modes(&self) -> Result<Value, LaneError> {
        if read_leaf(self.state_dir(), LOCK_FILE, self.owner, 4096)?.is_none() {
            let initial = read_leaf(self.state_dir(), MODES_FILE, self.owner, MAX_MODES_BYTES)?;
            #[cfg(test)]
            after_reader_records();
            if read_leaf(self.state_dir(), LOCK_FILE, self.owner, 4096)?.is_none() {
                if initial.is_some() {
                    return Err(problem(
                        "door-mode-record-refusal",
                        "mode history exists without lock",
                    ));
                }
                return Ok(ModeLedger::empty(&self.loop_name).value());
            }
        }
        let _lock = self.lock(false)?;
        Ok(self.read_modes()?.value())
    }

    /// Read the effective mode and both setting snapshots for a class.
    ///
    /// # Errors
    ///
    /// Refuses a class lacking either required first setting.
    pub fn effective_mode(&self, class: &str) -> Result<Value, LaneError> {
        let _lock = self.lock(false)?;
        let ledger = self.read_modes()?;
        self.effective_locked(&ledger, class)
    }

    fn effective_locked(&self, ledger: &ModeLedger, class: &str) -> Result<Value, LaneError> {
        let effective = self.base_effective(ledger, class)?;
        let runs = if effective["mode"] == "audit" {
            Vec::new()
        } else {
            self.all_runs(None)?
        };
        Self::effective_from_runs(ledger, class, effective, &runs, self.floor)
    }

    fn base_effective(&self, ledger: &ModeLedger, class: &str) -> Result<Value, LaneError> {
        ledger.effective(class, self.floor).ok_or_else(|| {
            problem(
                "door-mode-setting-refusal",
                "class or loop first setting is absent",
            )
        })
    }

    fn effective_from_runs(
        ledger: &ModeLedger,
        class: &str,
        mut effective: Value,
        runs: &[(String, u64, Vec<RequestRecord>)],
        floor: Mode,
    ) -> Result<Value, LaneError> {
        if effective["mode"] != "audit" {
            let pending = runs
                .iter()
                .flat_map(|(_, _, rows)| rows)
                .filter(|request| request.value()["class"] == class)
                .try_fold(false, |pending, request| -> Result<bool, LaneError> {
                    Ok(pending || correction_pending(request, ledger)?)
                })?;
            if pending {
                let mode =
                    execute_command::policy::DoorMode::from_record(effective["mode"].as_str())
                        .map_err(super::command::shape)?;
                effective["mode"] = json!(
                    execute_command::policy::effective_mode(mode, mode, floor.domain(), true)
                        .as_str()
                );
                effective["correction_pending"] = json!(true);
            }
        }
        Ok(effective)
    }

    /// Record floor-derived absent settings before a new class files a request.
    ///
    /// # Errors
    ///
    /// Refuses a changed history or an invalid class without filing a request.
    pub fn ensure_first_mode(&self, class: &str) -> Result<Value, LaneError> {
        let target = ModeTarget::class(class)?;
        let _lock = self.write_lock("ensure_first_mode")?;
        let mut ledger = self.read_modes()?;
        let initial = execute_command::policy::initial_setting(None, self.floor.domain())
            .map_err(super::command::shape)?
            .ok_or_else(|| problem("door-mode-record-refusal", "absent initial setting"))?;
        let evidence = initial.evidence.as_str();
        let at = now_nanos().to_string();
        let loop_changed = if ledger.current(&ModeTarget::Loop).is_none() {
            ledger.set(
                &ModeTarget::Loop,
                self.floor,
                self.floor,
                "door-service",
                evidence,
                &at,
                &[],
            )?;
            true
        } else {
            false
        };
        let class_changed = if ledger.current(&target).is_none() {
            ledger.set(
                &target,
                self.floor,
                self.floor,
                "door-service",
                evidence,
                &at,
                &[],
            )?;
            true
        } else {
            false
        };
        if loop_changed || class_changed {
            self.write_modes(&ledger)?;
        }
        self.effective_locked(&ledger, class)
    }

    fn apply_corrections_locked(&self, rows: &[RequestRecord], at: &str) -> Vec<Value> {
        let corrections = rows
            .iter()
            .filter(|request| is_correction(request))
            .collect::<Vec<_>>();
        if corrections.is_empty() {
            return Vec::new();
        }
        let outcome = (|| -> Result<Vec<Value>, LaneError> {
            if read_leaf(self.state_dir(), MODES_FILE, self.owner, MAX_MODES_BYTES)?.is_none() {
                return Ok(corrections
                    .iter()
                    .filter(|request| !is_enforce_correction(request))
                    .map(|request| rubric_row_report(request))
                    .collect());
            }
            let mut ledger = self.read_modes()?;
            let mut reports = Vec::new();
            for request in &corrections {
                let value = request.value();
                let class = value["class"].as_str().unwrap_or_default();
                let id = request.id();
                if !is_enforce_correction(request) {
                    reports.push(rubric_row_report(request));
                    continue;
                }
                let target = ModeTarget::class(class)?;
                let Some(current) = ledger.current(&target) else {
                    continue;
                };
                if current.value()["mode"] == "audit" {
                    continue;
                }
                let evidence = format!("rubric correction on {id}");
                let mut report = ledger.set(
                    &target,
                    Mode::Audit,
                    self.floor,
                    "owner-adjudicate",
                    &evidence,
                    at,
                    &[id.to_owned()],
                )?;
                report["changed"] = json!(true);
                report["correction_request"] = json!(id);
                report["reason"] = value["label"]["reason"].clone();
                reports.push(report);
            }
            if reports.iter().any(|report| report["changed"] == true) {
                self.write_modes(&ledger)?;
            }
            Ok(reports)
        })();
        match outcome {
            Ok(reports) => reports,
            Err(error) => corrections.iter().map(|request| {
                if is_enforce_correction(request) {
                    json!({"target":request.value()["class"],"mode":"audit","changed":false,
                        "record":"pending","correction_request":request.id(),"reason":request.value()["label"]["reason"],"error_kind":error.kind})
                } else {
                    rubric_row_report(request)
                }
            }).collect(),
        }
    }

    fn preflight_correction_modes(&self, rows: &[RequestRecord]) -> Result<(), LaneError> {
        if rows.iter().any(is_enforce_correction)
            && read_leaf(self.state_dir(), MODES_FILE, self.owner, MAX_MODES_BYTES)?.is_some()
        {
            let _ledger = self.read_modes()?;
        }
        Ok(())
    }

    fn check_citations(
        &self,
        target: &ModeTarget,
        citations: &[String],
        require_agreement: bool,
    ) -> Result<(), LaneError> {
        if citations.len() > 32 {
            return Err(problem(
                "door-mode-evidence-refusal",
                "citation list exceeds limit",
            ));
        }
        let runs = self.all_runs(None)?;
        let requests = runs.iter().flat_map(|(_, _, rows)| rows);
        let by_id = requests
            .map(|request| (request.id(), request))
            .collect::<BTreeMap<_, _>>();
        let labels = citations
            .iter()
            .filter_map(|id| by_id.get(id.as_str()))
            .map(|record| super::command::label(record))
            .collect::<Result<Vec<_>, _>>()?;
        let class = match target {
            ModeTarget::Loop => None,
            ModeTarget::Class(name) => Some(super::command::text(name)?),
        };
        let binding = super::command::binding(&json!({"citations":citations,"class":class}));
        super::command::accept(
            execute_command::policy::citation_evidence(
                &binding,
                class.as_ref(),
                citations,
                &labels,
                require_agreement,
            )
            .map_err(super::command::shape)?,
        )
    }

    /// Recover an interrupted agent exercise under the mode lock.
    pub(crate) fn recover_agent_loop(&self) -> Result<Value, LaneError> {
        let _lock = self.write_lock("recover_agent_loop")?;
        let mut ledger = self.read_modes()?;
        let report = ledger.recover_agent_loop(self.floor, &now_nanos().to_string())?;
        if report["status"] == "restored" {
            self.write_modes(&ledger)?;
        }
        Ok(report)
    }

    /// Record a first mode or a move under the current registry floor.
    ///
    /// # Errors
    ///
    /// Refuses a changed record, below-floor choice or unsupported relaxation.
    #[allow(clippy::too_many_arguments)]
    pub fn set_mode(
        &self,
        target: &ModeTarget,
        mode: Mode,
        setter: &str,
        evidence: &str,
        at: &str,
        citations: &[String],
    ) -> Result<Value, LaneError> {
        mode.within(self.floor)?;
        let _lock = self.write_lock("set_mode")?;
        let mut ledger = self.read_modes()?;
        if !citations.is_empty() {
            let relaxing = ledger
                .current(target)
                .and_then(|prior| prior.value()["mode"].as_str())
                .and_then(Mode::parse)
                .is_some_and(|previous| mode.domain() > previous.domain());
            self.check_citations(target, citations, relaxing)?;
        }
        let mut report = ledger.set(target, mode, self.floor, setter, evidence, at, citations)?;
        report["direct_policy"] = self.write_modes(&ledger)?;
        Ok(report)
    }

    /// Return a corrected class to audit and report the cited wrong rubric row.
    ///
    /// # Errors
    ///
    /// Refuses a missing, unadjudicated or non-correcting request.
    pub fn correct_mode(
        &self,
        class: &str,
        id: &str,
        setter: &str,
        at: &str,
    ) -> Result<Value, LaneError> {
        let target = ModeTarget::class(class)?;
        let _lock = self.write_lock("correct_mode")?;
        hold::request(id);
        let runs = self.all_runs(None)?;
        let request = runs
            .iter()
            .flat_map(|(_, _, rows)| rows)
            .find(|request| request.id() == id)
            .ok_or_else(|| problem("door-mode-evidence-refusal", "correction request is absent"))?;
        let value = request.value();
        let binding = super::command::binding(value);
        super::command::accept(
            execute_command::checks::correction_evidence(
                &binding,
                &super::command::text(class)?,
                &super::command::text(id)?,
                Some(&super::command::label(request)?),
            )
            .map_err(super::command::shape)?,
        )?;
        if !is_enforce_correction(request) {
            return Ok(rubric_row_report(request));
        }
        let mut ledger = self.read_modes()?;
        let current = ledger
            .current(&target)
            .ok_or_else(|| problem("door-mode-setting-refusal", "class first setting is absent"))?;
        if current.value()["mode"] == "audit" {
            return Ok(
                json!({"target":class,"mode":"audit","changed":false,"correction_request":id,"reason":value["label"]["reason"]}),
            );
        }
        let evidence = format!("rubric correction on {id}");
        let mut report = ledger.set(
            &target,
            Mode::Audit,
            self.floor,
            setter,
            &evidence,
            at,
            &[id.to_owned()],
        )?;
        report["direct_policy"] = self.write_modes(&ledger)?;
        report["changed"] = json!(true);
        report["correction_request"] = json!(id);
        report["reason"] = value["label"]["reason"].clone();
        Ok(report)
    }

    fn lock_inner(&self, changing: bool) -> Result<StoreLock, ReadFailure> {
        self.lock_retry(
            changing,
            if changing {
                self.writer_deadline
            } else {
                self.read_deadline()
            },
        )
    }

    fn request_stop(&self, waiting: Option<(Instant, Option<&str>)>) -> Option<ReadFailure> {
        let deadline = self.writer_deadline.or(self.reader_deadline)?;
        let reason = self.stop_observer.as_ref()?.stop_reason(deadline)?;
        let detail = waiting.map_or_else(
            || reason.to_owned(),
            |(started, holder)| {
                format!(
                    "request lock stopped: {reason}; wait_seconds={:.3}; holder_request_id={}",
                    started.elapsed().as_secs_f64(),
                    holder.unwrap_or("unknown")
                )
            },
        );
        Some(ReadFailure::Contended(problem(
            "requests-record-refusal",
            detail,
        )))
    }

    fn turn_unavailable(
        &self,
        error: &LaneError,
        ticket: &mut Option<queue::Ticket<'static>>,
        turn: &mut Option<queue::SharedTicket>,
        unavailable: &mut bool,
    ) {
        drop(ticket.take());
        drop(turn.take());
        if !*unavailable {
            let report = json!({"loop":self.loop_name.as_str(),"request_id":self.request_id.as_deref(),
                "reason":error.detail.as_str(),"action":"request lock continues without turn ordering"});
            #[cfg(test)]
            TURN_EVENTS.with(|events| events.borrow_mut().push(report.clone()));
            let _written = writeln!(
                std::io::stderr().lock(),
                "door-request-turn-unavailable {report}"
            );
        }
        *unavailable = true;
    }

    fn lock_retry(
        &self,
        changing: bool,
        deadline: Option<Instant>,
    ) -> Result<StoreLock, ReadFailure> {
        let mut ticket = None;
        let mut turn = None;
        let mut turn_unavailable = false;
        let started = Instant::now();
        let initial_credit = self.credited_wait();
        let deadline = deadline.map(|end| end + initial_credit);
        // A late effect, deadline outcome or agent publication still gets the
        // base writer allowance. Fix this bound once, never at each retry.
        let base_deadline = if changing && !self.strict_writer_deadline {
            deadline.map(|end| end.max(lock_retry_now() + writer_lock_wait()))
        } else {
            deadline
        };
        loop {
            if let Some(error) = self.request_stop(None) {
                return Err(error);
            }
            let deadline =
                base_deadline.map(|end| end + self.credited_wait().saturating_sub(initial_credit));
            let result = self.lock_attempt(
                changing,
                deadline,
                true,
                &mut ticket,
                &mut turn,
                &mut turn_unavailable,
            );
            let deadline =
                base_deadline.map(|end| end + self.credited_wait().saturating_sub(initial_credit));
            match result {
                Err(ReadFailure::Contended(_))
                    if self.request_stop(None).is_none()
                        && deadline.is_some_and(|end| lock_retry_now() < end) =>
                {
                    // Yield between bounded acquisitions just as wait callers do.
                    let waiting = lock_retry_now();
                    let bound = Duration::from_millis(10).min(
                        deadline
                            .unwrap_or_else(lock_retry_now)
                            .saturating_duration_since(lock_retry_now()),
                    );
                    lock_retry_sleep(bound, None);
                    if let Some(credit) = &self.wait_credit {
                        credit.credit(lock_retry_now().saturating_duration_since(waiting));
                    }
                }
                Err(ReadFailure::Contended(mut error)) => {
                    use std::fmt::Write as _;
                    let _written = write!(
                        error.detail,
                        "; total_wait_seconds={:.3}",
                        started.elapsed().as_secs_f64()
                    );
                    return Err(ReadFailure::Contended(error));
                }
                Ok(mut guard) => {
                    if let Some(observation) = &mut guard.observation {
                        observation.waited(started);
                    }
                    return Ok(guard);
                }
                result => return result,
            }
        }
    }

    #[allow(unsafe_code, clippy::too_many_lines)]
    fn lock_attempt(
        &self,
        changing: bool,
        caller_deadline: Option<Instant>,
        retry: bool,
        ticket: &mut Option<queue::Ticket<'static>>,
        turn: &mut Option<queue::SharedTicket>,
        turn_unavailable: &mut bool,
    ) -> Result<StoreLock, ReadFailure> {
        #[cfg(test)]
        if !changing {
            let hook = BEFORE_READER_LOCK_ATTEMPT.with(|slot| slot.borrow_mut().take());
            if let Some(hook) = hook {
                hook(caller_deadline);
            }
        }
        let state = self.state_dir();
        let flags = if changing {
            OFlag::O_RDWR
        } else {
            OFlag::O_RDONLY
        };
        let fd = match openat2(
            state,
            Path::new(LOCK_FILE),
            OpenHow::new()
                .flags(flags | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW)
                .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
        ) {
            Ok(fd) => fd,
            Err(Errno::ENOENT) if changing => {
                #[cfg(test)]
                after_first_lock_miss();
                match openat2(
                    state,
                    Path::new(LOCK_FILE),
                    OpenHow::new()
                        .flags(
                            OFlag::O_RDWR
                                | OFlag::O_CREAT
                                | OFlag::O_EXCL
                                | OFlag::O_CLOEXEC
                                | OFlag::O_NOFOLLOW,
                        )
                        .mode(FileMode::from_bits_truncate(0o600))
                        .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
                ) {
                    Ok(created) => {
                        fchmod(&created, FileMode::from_bits_truncate(0o600)).map_err(|error| {
                            problem("requests-record-refusal", error.to_string())
                        })?;
                        created
                    }
                    Err(Errno::EEXIST) => openat2(
                        state,
                        Path::new(LOCK_FILE),
                        OpenHow::new()
                            .flags(OFlag::O_RDWR | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW)
                            .resolve(
                                ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS,
                            ),
                    )
                    .map_err(|error| {
                        problem("requests-record-refusal", format!("{LOCK_FILE}: {error}"))
                    })?,
                    Err(error) => {
                        return Err(problem(
                            "requests-record-refusal",
                            format!("{LOCK_FILE}: {error}"),
                        )
                        .into());
                    }
                }
            }
            Err(error) => {
                return Err(
                    problem("requests-record-refusal", format!("{LOCK_FILE}: {error}")).into(),
                );
            }
        };
        let stat =
            fstat(&fd).map_err(|error| problem("requests-record-refusal", error.to_string()))?;
        if SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT != SFlag::S_IFREG
            || stat.st_uid != self.owner
            || stat.st_mode & 0o7777 != 0o600
        {
            return Err(problem(
                "requests-record-refusal",
                "request lock owner or mode differs",
            )
            .into());
        }
        let key = (stat.st_dev, stat.st_ino);
        let reader_wait = reader_lock_wait();
        let writer_wait = writer_lock_wait();
        let attempt_deadline = lock_retry_now() + if changing { writer_wait } else { reader_wait };
        if changing && ticket.as_ref().is_some_and(|held| held.key() != key) {
            return Err(problem(
                "requests-record-refusal",
                "request lock identity changed during retry",
            )
            .into());
        }
        if !*turn_unavailable && turn.is_none() {
            // Local writers must enter both queues in the same order. An
            // interleaved remote reader would otherwise make them wait in a
            // cycle, one on the reader and the other on its local predecessor.
            let joined = {
                let _join = JOIN_ORDER
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let shared = queue::SharedTicket::join(
                    state,
                    self.owner,
                    if changing {
                        queue::Access::Write
                    } else {
                        queue::Access::Read
                    },
                    Instant::now() + TURN_META_WAIT,
                );
                match shared {
                    Ok(shared) => {
                        if changing {
                            *ticket = Some(WRITER_QUEUE.join(key));
                        }
                        *turn = Some(shared);
                        Ok(())
                    }
                    Err(error) => Err(error),
                }
            };
            if let Err(error) = joined {
                self.turn_unavailable(&error, ticket, turn, turn_unavailable);
            }
        } else if !*turn_unavailable
            && let Err(error) = turn
                .as_ref()
                .expect("registered turn")
                .renew_wait(Instant::now() + TURN_META_WAIT)
        {
            self.turn_unavailable(&error, ticket, turn, turn_unavailable);
        }
        let mut observation = changing.then(|| hold::Guard::prepare(self.request_id.as_deref()));
        let operation = if changing {
            libc::LOCK_EX
        } else {
            libc::LOCK_SH
        } | libc::LOCK_NB;
        // A full run can make concurrent shared reads last several seconds; the
        // answer writer must remain eligible while bounded waiters back off.
        let started = Instant::now();
        let mut contended = false;
        let mut holder = None;
        let initial_credit = self.credited_wait();
        loop {
            if let Some(error) =
                self.request_stop(contended.then_some((started, holder.as_deref())))
            {
                self.log_lock_wait(changing, started, "stopped", holder.as_deref(), None, &[]);
                return Err(error);
            }
            let caller_deadline = caller_deadline
                .map(|end| end + self.credited_wait().saturating_sub(initial_credit));
            let deadline =
                caller_deadline.map_or(attempt_deadline, |end| end.min(attempt_deadline));
            let local_head = ticket.as_ref().is_none_or(queue::Ticket::is_head);
            let head = if *turn_unavailable {
                true
            } else if !local_head {
                false
            } else {
                match turn
                    .as_ref()
                    .expect("registered turn")
                    .ready(Instant::now() + TURN_META_WAIT)
                {
                    Ok(ready) => ready,
                    Err(error) => {
                        self.turn_unavailable(&error, ticket, turn, turn_unavailable);
                        true
                    }
                }
            };
            // SAFETY: flock receives a live file descriptor and a fixed operation.
            let status = if head {
                unsafe { libc::flock(fd.as_raw_fd(), operation) }
            } else {
                -1
            };
            #[cfg(test)]
            let poll_error = std::io::Error::last_os_error();
            #[cfg(test)]
            if changing {
                AFTER_WRITER_POLL.with(|slot| {
                    if let Some(hook) = slot.borrow_mut().take() {
                        hook(status == 0);
                    }
                });
            }
            if status == 0 {
                let acquired = Instant::now();
                let acquired_turn = turn.take();
                drop(ticket.take());
                let reader = (!changing).then(|| {
                    let sequence = READ_SEQUENCE.fetch_add(1, Ordering::Relaxed);
                    let acquired_unix_ms = unix_millis();
                    if let Ok(mut holders) = READ_HOLDERS.lock() {
                        holders.entry(key).or_default().insert(
                            sequence,
                            ReaderHold {
                                request_id: self.request_id.clone(),
                                acquired_unix_ms,
                            },
                        );
                    }
                    ReaderObservation {
                        key,
                        sequence,
                        loop_name: self.loop_name.clone(),
                        request_id: self.request_id.clone(),
                        acquired_unix_ms,
                        started: acquired,
                        logged_acquisition: contended,
                    }
                });
                if contended {
                    self.log_lock_wait(
                        changing,
                        started,
                        "acquired",
                        holder.as_deref(),
                        reader.as_ref().map(|value| value.sequence),
                        &[],
                    );
                }
                let holder_key = if changing && let Some(id) = &self.request_id {
                    if let Ok(mut holders) = LOCK_HOLDERS.lock() {
                        holders.insert(key, id.clone());
                    }
                    Some(key)
                } else {
                    None
                };
                if let Some(observation) = &mut observation {
                    observation.acquired(acquired);
                }
                let guard = StoreLock {
                    file: Some(File::from(fd)),
                    holder: holder_key,
                    reader,
                    observation,
                    view: Some(view::Guard::acquired(key)),
                    turn: acquired_turn,
                    #[cfg(test)]
                    read_started: (!changing).then_some(acquired),
                };
                #[cfg(test)]
                if changing {
                    AFTER_WRITER_LOCK_ACQUIRED.with(|hook| {
                        if let Some(action) = hook.borrow_mut().take() {
                            action();
                        }
                    });
                }
                #[cfg(test)]
                if !changing {
                    after_reader_lock_acquired();
                }
                return Ok(guard);
            }
            let error = if head {
                #[cfg(test)]
                {
                    poll_error
                }
                #[cfg(not(test))]
                {
                    std::io::Error::last_os_error()
                }
            } else {
                std::io::Error::from_raw_os_error(libc::EAGAIN)
            };
            if error.kind() == std::io::ErrorKind::WouldBlock {
                contended = true;
                holder = LOCK_HOLDERS
                    .lock()
                    .ok()
                    .and_then(|holders| holders.get(&key).cloned());
            }
            #[cfg(test)]
            if !changing && error.kind() == std::io::ErrorKind::WouldBlock {
                after_reader_lock_contention();
            }
            #[cfg(test)]
            if changing && error.kind() == std::io::ErrorKind::WouldBlock {
                AFTER_WRITER_LOCK_CONTENTION.with(|hook| {
                    if let Some(action) = hook.borrow_mut().take() {
                        action();
                    }
                });
                AFTER_WRITER_LOCK_RETRY.with(|hook| {
                    if let Some(action) = hook.borrow_mut().as_mut() {
                        action();
                    }
                });
            }
            if error.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            if error.kind() == std::io::ErrorKind::WouldBlock && lock_retry_now() < deadline {
                #[cfg(test)]
                if !changing {
                    BEFORE_READER_LOCK_SLEEP.with(|slot| {
                        if let Some(hook) = slot.borrow_mut().take() {
                            hook();
                        }
                    });
                }
                let sleep_started = lock_retry_now();
                let bound = Duration::from_millis(10)
                    .min(deadline.saturating_duration_since(lock_retry_now()));
                lock_retry_sleep(bound, if local_head { None } else { ticket.as_ref() });
                if let Some(wait) = &self.wait_credit {
                    wait.credit(lock_retry_now().saturating_duration_since(sleep_started));
                }
                continue;
            }
            let known = if changing {
                local_readers(key)
            } else {
                Vec::new()
            };
            let known_text = known
                .iter()
                .map(|reader| {
                    format!(
                        "{}@{}",
                        reader.request_id.as_deref().unwrap_or("unknown"),
                        reader.acquired_unix_ms
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            let absence = if changing && holder.is_none() && known.is_empty() {
                "; no known holder in this process"
            } else {
                ""
            };
            let refusal = problem(
                "requests-record-refusal",
                format!(
                    "request lock: {error}; wait_seconds={:.3}; holder_request_id={}; known_readers=[{known_text}]{absence}",
                    started.elapsed().as_secs_f64(),
                    holder.as_deref().unwrap_or("unknown")
                ),
            );
            if error.kind() == std::io::ErrorKind::WouldBlock {
                let outcome = if retry && caller_deadline.is_some_and(|end| lock_retry_now() < end)
                {
                    "retry"
                } else {
                    "timeout"
                };
                self.log_lock_wait(changing, started, outcome, holder.as_deref(), None, &known);
                #[cfg(test)]
                if changing {
                    AFTER_WRITER_LOCK_TIMEOUT.with(|hook| {
                        if let Some(action) = hook.borrow_mut().take() {
                            action();
                        }
                    });
                }
                #[cfg(test)]
                if !changing {
                    after_reader_lock_timeout();
                }
                return Err(ReadFailure::Contended(refusal));
            }
            return Err(ReadFailure::Other(refusal));
        }
    }

    fn log_lock_wait(
        &self,
        changing: bool,
        started: Instant,
        outcome: &str,
        holder: Option<&str>,
        read_hold_id: Option<u64>,
        known_readers: &[ReaderHold],
    ) {
        emit_lock_event(&json!({
            "loop":self.loop_name,"request_id":self.request_id,"lock":LOCK_FILE,
            "operation":if changing {"write"} else {"read"},"outcome":outcome,
            "wait_seconds":started.elapsed().as_secs_f64(),"holder_request_id":holder,
            "read_hold_id":read_hold_id,
            "known_readers":known_readers.iter().map(|reader| json!({
                "request_id":reader.request_id,"acquired_unix_ms":reader.acquired_unix_ms
            })).collect::<Vec<_>>(),
            "holder_note":if changing && holder.is_none() && known_readers.is_empty() {
                Some("no known holder in this process")
            } else { None }
        }));
    }

    fn lock(&self, changing: bool) -> Result<StoreLock, LaneError> {
        self.lock_inner(changing).map_err(ReadFailure::into_error)
    }

    fn write_lock(&self, path: &'static str) -> Result<StoreLock, LaneError> {
        let guard = self.lock(true)?;
        hold::name(path);
        #[cfg(test)]
        WRITE_ACQUISITIONS.with(|count| count.set(count.get() + 1));
        Ok(guard)
    }

    fn custody(&self, run: &str) -> Result<OwnedFd, LaneError> {
        if !crate::valid_run_name(run) {
            return Err(problem("requests-request-refusal", "run name is invalid"));
        }
        let fd = open_child(
            &self.runs,
            &format!(".launch-{run}"),
            OFlag::O_RDONLY | OFlag::O_DIRECTORY,
            0,
        )?;
        checked_dir(&fd, self.owner)?;
        Ok(fd)
    }

    fn read_run(&self, run: &str) -> Result<RunSnapshot, LaneError> {
        let collection = self.channel_read()?;
        self.read_run_with_channel(run, collection.as_deref())
    }

    fn read_run_with_channel(
        &self,
        run: &str,
        collection: Option<&request_core::Collection>,
    ) -> Result<RunSnapshot, LaneError> {
        let index = collection.map(Self::channel_projection_index);
        self.read_run_with_index(run, index.as_ref())
    }

    fn read_run_with_index(
        &self,
        run: &str,
        index: Option<&channel::ProjectionIndex<'_>>,
    ) -> Result<RunSnapshot, LaneError> {
        let custody = self.custody(run)?;
        self.read_run_from_custody_indexed(run, &custody, index)
    }

    fn read_run_from_custody(
        &self,
        run: &str,
        custody: &OwnedFd,
        collection: Option<&request_core::Collection>,
    ) -> Result<RunSnapshot, LaneError> {
        let index = collection.map(Self::channel_projection_index);
        self.read_run_from_custody_indexed(run, custody, index.as_ref())
    }

    fn read_run_from_custody_indexed(
        &self,
        run: &str,
        custody: &OwnedFd,
        index: Option<&channel::ProjectionIndex<'_>>,
    ) -> Result<RunSnapshot, LaneError> {
        checked_dir(custody, self.owner)?;
        let bytes = read_leaf(custody, RUN_FILE, self.owner, MAX_RUN_BYTES)?;
        let (revision, mut requests) = decode_run(bytes.as_deref(), run)?;
        for request in &requests {
            if request.value()["loop"] != self.loop_name
                || request.value()["worker_uid"] == self.owner
                || request.value()["worker_uid"] == self.loop_uid
            {
                return Err(problem("requests-record-refusal", "request grant differs"));
            }
        }
        self.channel_project_indexed(&mut requests, index)?;
        Ok((bytes, revision, requests))
    }

    fn all_runs(
        &self,
        candidate: Option<(&str, u64, &[RequestRecord])>,
    ) -> Result<Vec<(String, u64, Vec<RequestRecord>)>, LaneError> {
        let collection = self.channel_read()?;
        self.all_runs_with_collection(candidate, collection.as_deref())
    }

    fn all_runs_with_collection(
        &self,
        candidate: Option<(&str, u64, &[RequestRecord])>,
        collection: Option<&request_core::Collection>,
    ) -> Result<Vec<(String, u64, Vec<RequestRecord>)>, LaneError> {
        let _phase = hold::inventory();
        let names = self.run_names()?;
        let mut runs = Vec::new();
        let mut candidate_found = false;
        let index = collection.map(Self::channel_projection_index);
        for run in names {
            let (_, revision, requests) = self.read_run_with_index(&run, index.as_ref())?;
            if let Some((wanted, next_revision, next_requests)) = candidate
                && run == wanted
            {
                candidate_found = true;
                runs.push((run, next_revision, next_requests.to_vec()));
            } else if revision > 0 {
                runs.push((run, revision, requests));
            }
        }
        if let Some((run, revision, requests)) = candidate
            && !candidate_found
        {
            runs.push((run.to_owned(), revision, requests.to_vec()));
        }
        runs.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(runs)
    }

    fn run_names(&self) -> Result<Vec<String>, LaneError> {
        let mut directory = Dir::openat(
            &self.runs,
            ".",
            OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
            FileMode::empty(),
        )
        .map_err(|error| problem("requests-record-refusal", error.to_string()))?;
        let mut runs = Vec::new();
        for entry in directory.iter() {
            let entry =
                entry.map_err(|error| problem("requests-record-refusal", error.to_string()))?;
            let Some(name) = entry.file_name().to_str().ok() else {
                continue;
            };
            let Some(run) = name.strip_prefix(".launch-") else {
                continue;
            };
            if !crate::valid_run_name(run) {
                return Err(problem(
                    "requests-record-refusal",
                    "custody name is invalid",
                ));
            }
            runs.push(run.to_owned());
            if runs.len() > MAX_RUNS {
                return Err(problem(
                    "requests-store-full",
                    format!("run list exceeds limit; {LOOP_CAP_REMEDY}"),
                ));
            }
        }
        runs.sort();
        Ok(runs)
    }

    fn shapes(runs: &[(String, u64, Vec<RequestRecord>)]) -> Result<Value, LaneError> {
        let mut revisions = serde_json::Map::new();
        let mut groups: BTreeMap<(String, String), Value> = BTreeMap::new();
        let mut total = 0;
        for (run, revision, requests) in runs {
            revisions.insert(run.clone(), json!(revision));
            for request in requests {
                total += 1;
                if total > MAX_REQUESTS {
                    return Err(problem(
                        "requests-store-full",
                        format!("loop request list exceeds limit; {LOOP_CAP_REMEDY}"),
                    ));
                }
                let contribution = ShapeContribution::from_request(request);
                let group = groups.entry(contribution.key.clone()).or_insert_with(|| {
                    json!({
                        "class":&contribution.key.0,"shape_key":&contribution.key.1,"requests":0,"would_allow":0,
                        "would_refuse":0,"would_undecided":0,"would_refer":0,"labels_allow":0,"labels_refuse":0,
                        "agreements":0,"corrections":0,"labels_after_undecided":0,"labels_after_refer":0,"effect_completed":0,"effect_refused":0,"effect_interrupted":0,"effect_not_started":0,"effect_incomplete":0,"effect_unknown":0,"effect_pending":0,
                        "request_ids":[],"settings":[]
                    })
                });
                contribution.add_to(group);
            }
        }
        let groups = groups.into_values().collect::<Vec<_>>();
        Ok(json!({"schema":1,"revisions":revisions,"groups":groups}))
    }

    fn shape_status(&self, runs: &[(String, u64, Vec<RequestRecord>)]) -> Result<bool, LaneError> {
        let expected = Self::shapes(runs)?;
        let actual = read_leaf(self.state_dir(), SHAPES_FILE, self.owner, MAX_SHAPES_BYTES)?;
        if runs.is_empty() && actual.is_none() {
            return Ok(false);
        }
        Ok(actual
            .as_deref()
            .and_then(|bytes| serde_json::from_slice::<Value>(bytes).ok())
            != Some(expected))
    }

    fn attempt_journal(&self) -> Result<Value, LaneError> {
        let prior = read_leaf(
            self.state_dir(),
            ATTEMPT_FILE,
            self.owner,
            MAX_ATTEMPT_BYTES,
        )?;
        let journal: Value = if let Some(bytes) = prior {
            serde_json::from_slice(&bytes)
                .map_err(|_| problem("requests-record-refusal", "attempt journal is not JSON"))?
        } else {
            json!({"schema":2,"latest":{}})
        };
        if journal["schema"] != 2 || journal.as_object().is_none_or(|object| object.len() != 2) {
            return Err(problem(
                "requests-record-refusal",
                "attempt journal shape differs",
            ));
        }
        let latest = journal["latest"]
            .as_object()
            .ok_or_else(|| problem("requests-record-refusal", "attempt journal latest differs"))?;
        if latest.len() > 4
            || latest.keys().any(|key| {
                !matches!(
                    key.as_str(),
                    "withdrawn" | "withdrawal-failed" | "repaired" | "incomplete"
                )
            })
        {
            return Err(problem(
                "requests-record-refusal",
                "attempt journal phases differ",
            ));
        }
        for (saved_phase, saved) in latest {
            let keys = ["phase", "run", "reason", "rollback", "at_unix_ns"];
            if saved.as_object().is_none_or(|row| {
                row.len() != keys.len() || keys.iter().any(|key| !row.contains_key(*key))
            }) || saved["phase"] != *saved_phase
                || saved["reason"]
                    .as_str()
                    .is_none_or(|reason| reason.is_empty() || reason.len() > 256)
                || saved["at_unix_ns"].as_u64().is_none()
                || (saved_phase == "repaired"
                    && (!saved["run"].is_null() || !saved["rollback"].is_null()))
                || (saved_phase != "repaired"
                    && (saved["run"]
                        .as_str()
                        .is_none_or(|run| run.is_empty() || run.len() > 64)
                        || (saved_phase == "incomplete" && saved["rollback"] != "not-required")
                        || (saved_phase != "incomplete"
                            && !matches!(
                                saved["rollback"].as_str(),
                                Some("completed" | "failed")
                            ))))
            {
                return Err(problem(
                    "requests-record-refusal",
                    "attempt journal event differs",
                ));
            }
        }
        Ok(journal)
    }

    pub(super) fn incomplete_attempt(&self) -> Result<Value, LaneError> {
        Ok(self.attempt_journal()?["latest"]["incomplete"].clone())
    }

    fn record_attempt(&self, event: Value) -> Result<(), LaneError> {
        let _phase = hold::phase(hold::Phase::AttemptJournal);
        let phase = event["phase"]
            .as_str()
            .ok_or_else(|| problem("requests-record-refusal", "attempt phase is absent"))?;
        if !matches!(
            phase,
            "withdrawn" | "withdrawal-failed" | "repaired" | "incomplete"
        ) {
            return Err(problem(
                "requests-record-refusal",
                "attempt phase is invalid",
            ));
        }
        let mut journal = self.attempt_journal()?;
        let latest = journal["latest"]
            .as_object_mut()
            .expect("validated attempt journal latest");
        latest.insert(phase.to_owned(), event);
        let bytes = serde_json::to_vec(&journal)
            .map_err(|error| problem("requests-record-refusal", error.to_string()))?;
        replace_leaf(
            self.state_dir(),
            ATTEMPT_FILE,
            &bytes,
            self.owner,
            MAX_ATTEMPT_BYTES,
        )
    }

    /// Keep the latest request that could not be durably completed, even when the run is full.
    ///
    /// # Errors
    ///
    /// Refuses a changed attempt journal or a record that cannot be published.
    pub fn record_incomplete(&self, run: &str, id: &str, reason: &str) -> Result<(), LaneError> {
        #[cfg(test)]
        if FAIL_INCOMPLETE_ID.with(|fault| fault.replace(false)) {
            return self.record_incomplete(run, "S:fixture", reason);
        }
        if id.len() > 128 || reason.len() > 96 || !id.starts_with(&format!("{run}:")) {
            return Err(problem(
                "requests-record-refusal",
                "incomplete outcome identity differs",
            ));
        }
        let _lock = self.write_lock("record_incomplete")?;
        hold::request(id);
        self.record_attempt(json!({"phase":"incomplete","run":run,
            "reason":format!("{id}: {reason}"),"rollback":"not-required",
            "at_unix_ns":now_nanos()}))
    }

    fn repair_shapes(&self, runs: &[(String, u64, Vec<RequestRecord>)]) -> Result<(), LaneError> {
        let _phase = hold::phase(hold::Phase::Shapes);
        if self.shape_status(runs)? {
            let expected = Self::shapes(runs)?;
            let bytes = serde_json::to_vec(&expected)
                .map_err(|error| problem("requests-record-refusal", error.to_string()))?;
            replace_leaf(
                self.state_dir(),
                SHAPES_FILE,
                &bytes,
                self.owner,
                MAX_SHAPES_BYTES,
            )?;
            self.record_attempt(json!({"phase":"repaired","run":null,"reason":"shape record differed from run custody","rollback":null,"at_unix_ns":now_nanos()}))?;
        }
        Ok(())
    }

    fn updated_learned(
        &self,
        run: &str,
        old: Option<&[u8]>,
        requests: &[RequestRecord],
    ) -> Result<Value, LaneError> {
        let index = hold::phase(hold::Phase::Learned);
        let mut learned = self.learned_for_write_locked().unwrap_or_else(|error| {
            json!({"unavailable":true,"reason":format!("index rebuild refused: {}", error.kind)})
        });
        let old_rows = decode_run(old, run)?.1;
        for row in requests {
            let prior = old_rows.iter().find(|old| old.id() == row.id());
            Self::index_judgement(&mut learned, row.value(), prior.map(RequestRecord::value));
        }
        drop(index);
        Ok(learned)
    }

    fn rollback_run(
        &self,
        custody: &OwnedFd,
        run: &str,
        old: Option<&[u8]>,
        prior_shapes: Option<&[u8]>,
        error: &LaneError,
    ) -> Result<(), LaneError> {
        let rollback = old.map_or_else(
            || {
                unlinkat(custody, RUN_FILE, UnlinkatFlags::NoRemoveDir)
                    .map_err(|failure| problem("requests-record-refusal", failure.to_string()))
            },
            |bytes| replace_leaf(custody, RUN_FILE, bytes, self.owner, MAX_RUN_BYTES),
        );
        let shape_rollback = prior_shapes.map_or_else(
            || match unlinkat(self.state_dir(), SHAPES_FILE, UnlinkatFlags::NoRemoveDir) {
                Ok(()) | Err(Errno::ENOENT) => Ok(()),
                Err(failure) => Err(problem("requests-record-refusal", failure.to_string())),
            },
            |bytes| {
                replace_leaf(
                    self.state_dir(),
                    SHAPES_FILE,
                    bytes,
                    self.owner,
                    MAX_SHAPES_BYTES,
                )
            },
        );
        let withdrawn = rollback.is_ok() && shape_rollback.is_ok();
        let attempt = json!({"run":run,"phase":if withdrawn {"withdrawn"} else {"withdrawal-failed"},"reason":error.kind,
            "rollback":if withdrawn {"completed"} else {"failed"},"at_unix_ns":now_nanos()});
        self.record_attempt(attempt)?;
        rollback?;
        shape_rollback?;
        Ok(())
    }

    fn commit_run(
        &self,
        run: &str,
        old: Option<&[u8]>,
        revision: u64,
        requests: &[RequestRecord],
    ) -> Result<(), LaneError> {
        let custody = self.custody(run)?;
        let prior_runs = {
            let _phase = hold::phase(hold::Phase::InventoryBefore);
            self.all_runs(None)?
        };
        self.repair_shapes(&prior_runs)?;
        let learned = self.updated_learned(run, old, requests)?;
        let prior_shapes = read_leaf(self.state_dir(), SHAPES_FILE, self.owner, MAX_SHAPES_BYTES)?;
        let next = encode_run(run, revision, requests)?;
        let runs = {
            let _phase = hold::phase(hold::Phase::InventoryAfter);
            self.all_runs(Some((run, revision, requests)))?
        };
        let shapes = {
            let _phase = hold::phase(hold::Phase::Shapes);
            serde_json::to_vec(&Self::shapes(&runs)?)
                .map_err(|error| problem("requests-record-refusal", error.to_string()))?
        };
        if shapes.len() > MAX_SHAPES_BYTES {
            return Err(problem(
                "requests-store-full",
                format!("shape record exceeds limit; {LOOP_CAP_REMEDY}"),
            ));
        }
        // Invalidate before changing custody. A crash or failed publication
        // leaves a miss, never an index that can grant from stale labels.
        self.withdraw_snapshot_for_write();
        {
            let _phase = hold::phase(hold::Phase::Tombstone);
            replace_leaf(
                self.state_dir(),
                LEARNED_FILE,
                b"{\"unavailable\":true}",
                self.owner,
                MAX_LEARNED_BYTES,
            )?;
        }
        {
            let _phase = hold::phase(hold::Phase::RunWrite);
            replace_leaf(&custody, RUN_FILE, &next, self.owner, MAX_RUN_BYTES)?;
        }
        let shape_write = hold::phase(hold::Phase::ShapeWrite);
        if let Err(error) = write_shapes_after_run(
            self.state_dir(),
            SHAPES_FILE,
            &shapes,
            self.owner,
            MAX_SHAPES_BYTES,
        ) {
            self.rollback_run(&custody, run, old, prior_shapes.as_deref(), &error)?;
            return Err(error);
        }
        drop(shape_write);
        // Index publication is optional for recording a request. Its tombstone
        // survives failure; the one-time rewrite can rebuild it from custody.
        if !self.write_learned(&learned).unwrap_or(false) {
            self.publish_after_write();
        }
        Ok(())
    }

    /// File a new service-derived request before the service proceeds.
    ///
    /// # Errors
    ///
    /// Refuses duplicate IDs, changed grants or a full record before any effect.
    pub fn file(&self, request: RequestRecord) -> Result<(), LaneError> {
        let _lock = self.write_lock("file")?;
        self.file_locked(request)
    }

    /// File a handler intent and retain its lease before exposing the record to a sweep.
    pub(crate) fn file_active(
        &self,
        request: RequestRecord,
    ) -> Result<PublicationActivity, LaneError> {
        let _lock = self.write_lock("file")?;
        let activity = self.publication_activity(request.id())?;
        self.file_locked(request)?;
        Ok(activity)
    }

    /// File an immediate workspace intent and take its collection claim under one store lock.
    #[allow(dead_code)] // The serving caller selects the claim in the next cut.
    pub(crate) fn file_active_workspace_claim(
        &self,
        record: RequestRecord,
        request: &crate::door::WorkspaceRequest,
    ) -> Result<PublicationActivity, LaneError> {
        let _lock = self.write_lock("file_workspace_claim")?;
        workspace_claim_ground(&record, request, true)?;
        let id = record.id().to_owned();
        let activity = self.publication_activity(&id)?;
        self.file_locked(record)?;
        if !self.claim_request_locked(&id)? {
            return Err(problem(
                "requests-state-refusal",
                "workspace claim was already taken",
            ));
        }
        Ok(activity)
    }

    /// Re-read one waiting or labelled workspace request and claim it before execution.
    pub(crate) fn claim_workspace(
        &self,
        activity: &PublicationActivity,
        request: &crate::door::WorkspaceRequest,
    ) -> Result<RequestRecord, LaneError> {
        if activity.lock.is_none() {
            return Err(problem(
                "requests-record-refusal",
                "workspace publication lease is absent",
            ));
        }
        let id = activity.id.as_str();
        let _lock = self.write_lock("claim_workspace")?;
        hold::request(id);
        let (run, _) = publication_identity(id)?;
        let (old, revision, mut records) = self.read_run(run)?;
        let record = records
            .iter_mut()
            .find(|record| record.id() == id)
            .ok_or_else(|| problem("requests-request-refusal", "request is absent"))?;
        workspace_claim_ground(record, request, false)?;
        if !self.claim_request_locked(id)? {
            return Err(problem(
                "requests-state-refusal",
                "workspace claim was already taken",
            ));
        }
        if record.value()["state"] == "waiting" {
            let mut value = record.value().clone();
            value["state"] = Value::Null;
            *record = RequestRecord::decode(value)?;
            let claimed = record.clone();
            self.commit_run(run, old.as_deref(), revision + 1, &records)?;
            Ok(claimed)
        } else {
            Ok(record.clone())
        }
    }

    fn file_locked(&self, request: RequestRecord) -> Result<(), LaneError> {
        hold::request(request.id());
        let run = request.run().to_owned();
        let (old, revision, mut requests) = self.read_run(&run)?;
        #[cfg(test)]
        if CHANGE_FILE_SNAPSHOT.with(|fault| fault.replace(false)) {
            let mut changed = self.read_modes()?;
            changed.set(
                &ModeTarget::class("ssh")?,
                Mode::Enforce,
                self.floor,
                "fixture owner",
                "fixture changed snapshot",
                "2",
                &[],
            )?;
            self.write_modes(&changed)?;
        }
        if read_leaf(self.state_dir(), MODES_FILE, self.owner, MAX_MODES_BYTES)?.is_some() {
            let class = request.value()["class"].as_str().unwrap_or_default();
            let snapshot = self.effective_locked(&self.read_modes()?, class)?;
            if request.value()["class_setting"] != snapshot["class"]
                || request.value()["loop_setting"] != snapshot["loop"]
                || request.value()["mode"] != snapshot["mode"]
            {
                return Err(problem(
                    "requests-record-refusal",
                    "request mode snapshot differs",
                ));
            }
        }
        if request.value()["loop"] != self.loop_name
            || request.value()["floor"] != self.floor.as_str()
            || request.value()["worker_uid"] == self.owner
            || request.value()["worker_uid"] == self.loop_uid
            || requests.iter().any(|saved| saved.id() == request.id())
        {
            return Err(problem(
                "requests-record-refusal",
                "request grant or identifier differs",
            ));
        }
        let runs = self.all_runs(None)?;
        #[cfg(test)]
        let loop_limit = LOOP_CAP.with(|cap| cap.get().unwrap_or(MAX_REQUESTS));
        #[cfg(not(test))]
        let loop_limit = MAX_REQUESTS;
        #[cfg(test)]
        let run_limit = RUN_CAP.with(|cap| cap.get().unwrap_or(MAX_RUNS));
        #[cfg(not(test))]
        let run_limit = MAX_RUNS;
        if requests.len() >= file_cap() {
            return Err(problem(
                "requests-store-full",
                format!("run request capacity is full; {RUN_CAP_REMEDY}"),
            ));
        }
        if runs.iter().map(|(_, _, rows)| rows.len()).sum::<usize>() >= loop_limit
            || (old.is_none() && runs.len() >= run_limit)
        {
            return Err(problem(
                "requests-store-full",
                format!("loop request capacity is full; {LOOP_CAP_REMEDY}"),
            ));
        }
        #[cfg(test)]
        if CHECK_ACTIVE_FILING.with(|check| check.replace(false)) {
            assert!(
                matches!(self.try_publication_activity(request.id(), false), Ok(None)),
                "handler lease precedes visible filing"
            );
        }
        requests.push(request);
        self.commit_run(&run, old.as_deref(), revision + 1, &requests)
    }

    /// Persist the observed effect without making an immediate allow intent waiting yet.
    ///
    /// # Errors
    ///
    /// Refuses a missing request, repeated outcome or changed custody.
    pub fn record_effect(&self, id: &str, effect: Value) -> Result<RequestRecord, LaneError> {
        #[cfg(test)]
        if FAIL_EFFECT_WRITE.with(|fault| fault.replace(false)) {
            return Err(problem(
                "requests-record-refusal",
                "fixture effect write failure",
            ));
        }
        let _lock = self.write_lock("record_effect")?;
        hold::request(id);
        if let Some(record) = self.channel_record_effect(id, &effect)? {
            return Ok(record);
        }
        self.change_one_locked(id, false, |request| request.record_effect(effect))
            .map(|(request, _)| request)
    }

    /// Persist the observed local final write without revising the execution outcome.
    pub(crate) fn finish_request(
        &self,
        id: &str,
        effect: Option<Value>,
        ending: &Value,
    ) -> Result<(), LaneError> {
        let view = self.publication_view(self.publication_deadline(Instant::now()))?;
        let _lock = view.write_lock("finish_request")?;
        hold::request(id);
        let run = id
            .split_once(':')
            .map(|(run, _)| run)
            .ok_or_else(|| problem("requests-request-refusal", "request identifier is invalid"))?;
        let record = view
            .read_run(run)?
            .2
            .into_iter()
            .find(|row| row.id() == id)
            .ok_or_else(|| problem("requests-request-refusal", "request is absent"))?;
        if record.value()["effect"]["state"] == "pending" {
            let effect = effect.unwrap_or_else(|| {
                let mut fallback = abandoned_effect(
                    &record,
                    if std::thread::panicking() {
                        "door-handler-panicked"
                    } else {
                        "door-handler-ended"
                    },
                );
                let cause = fallback["ending"]["cause"].clone();
                fallback["ending"] = ending.clone();
                if fallback["ending"]["cause"] == "unobserved" {
                    fallback["ending"]["cause"] = cause;
                }
                fallback
            });
            if view.channel_record_effect(id, &effect)?.is_none() {
                view.change_one_locked(id, false, |row| row.record_effect(effect))?;
            }
        }
        let (record, _) = view.change_one_locked(id, false, |row| {
            let mut value = row.value().clone();
            value["effect"]["ending"]["final_write"] = ending["final_write"].clone();
            if ending.get("workspace_route").is_some() {
                value["effect"]["ending"]["workspace_route"] = ending["workspace_route"].clone();
            }
            *row = RequestRecord::decode(value)?;
            Ok(())
        })?;
        request_end(&record);
        Ok(())
    }

    /// Mark stranded filed requests only while their publication lease is free.
    pub(crate) fn abandon_at_start(&self) -> Result<(), LaneError> {
        let view = self.publication_view(self.publication_deadline(Instant::now()))?;
        let _lock = view.write_lock("abandon_at_start")?;
        let mut failure = None;
        for (_, _, records) in view.all_runs(None)? {
            for record in records
                .iter()
                .filter(|row| row.value()["effect"]["state"] == "pending")
            {
                let activity = match view.try_publication_activity(record.id(), false) {
                    Ok(activity) => activity,
                    Err(error) => {
                        crate::door::post_reply_event(record.id(), "abandon-activity", error.kind);
                        failure.get_or_insert(error);
                        continue;
                    }
                };
                let Some(_activity) = activity else {
                    continue;
                };
                hold::request(record.id());
                let effect = abandoned_effect(record, "door-abandoned");
                let changed =
                    view.channel_record_effect(record.id(), &effect)
                        .and_then(|changed| {
                            changed.map_or_else(
                                || {
                                    view.change_one_locked(record.id(), false, |row| {
                                        row.record_effect(effect)
                                    })
                                    .map(|(row, _)| row)
                                },
                                Ok,
                            )
                        });
                match changed {
                    Ok(changed) => request_end(&changed),
                    Err(error) => {
                        crate::door::post_reply_event(record.id(), "abandon-record", error.kind);
                        failure.get_or_insert(error);
                    }
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }

    /// Merge one agent result under the same lock as effect and label changes.
    ///
    /// # Errors
    /// Refuses missing custody or invalid judgement evidence.
    pub fn record_agent(
        &self,
        id: &str,
        result: &crate::door::agent::RunnerOutcome,
        digest: Option<&str>,
        model: Option<&str>,
        workspace_input: Option<&Value>,
    ) -> Result<RequestRecord, LaneError> {
        self.change_one("record_agent", id, false, |request| {
            let mut value = request.value().clone();
            super::judgement::apply(&mut value, result, digest, model);
            if let Some(input) = workspace_input {
                value["workspace_agent_input"] = input.clone();
            }
            if value["state"].is_null()
                && (value["mode"] == "audit"
                    || (value["mode"] == "enforce" && result.verdict == "refer"))
            {
                value["state"] = json!("waiting");
            }
            *request = RequestRecord::decode(value)?;
            Ok(())
        })
        .map(|(request, _)| request)
    }

    fn read_learned(&self) -> Result<Value, LaneError> {
        let bytes = read_leaf(
            self.state_dir(),
            LEARNED_FILE,
            self.owner,
            MAX_LEARNED_BYTES,
        )?;
        let index: Value = bytes
            .as_deref()
            .map(serde_json::from_slice)
            .transpose()
            .map_err(|error| problem("requests-learned-index", format!("index damaged: {error}")))?
            .unwrap_or(Value::Null);
        if index.is_null() || index["unavailable"] == true {
            return Ok(index);
        }
        if index["schema"] != 1
            || index["groups"].as_object().is_none_or(|groups| {
                groups.len() > 512
                    || groups.iter().any(|(key, group)| {
                        serde_json::from_str::<Vec<String>>(key)
                            .ok()
                            .is_none_or(|parts| parts.len() != 3)
                            || !super::exact(group, &["allow", "refuse", "history", "citations"])
                            || group["allow"].as_u64().is_none()
                            || group["refuse"].as_u64().is_none()
                            || group["history"].as_array().is_none_or(|rows| {
                                rows.len() > 8
                                    || serde_json::to_vec(rows)
                                        .is_ok_and(|bytes| bytes.len() > MAX_LEARNED_HISTORY_BYTES)
                            })
                            || group["citations"].as_array().is_none_or(|ids| {
                                ids.len() > 8
                                    || ((group["allow"] != 0 || group["refuse"] != 0)
                                        && ids.is_empty())
                                    || ids.iter().any(|id| !super::word(id, 160))
                            })
                    })
            })
        {
            return Err(problem(
                "requests-learned-index",
                "index damaged: shape differs",
            ));
        }
        Ok(index)
    }

    fn write_learned(&self, value: &Value) -> Result<bool, LaneError> {
        let _phase = hold::phase(if value["unavailable"] == true {
            hold::Phase::Tombstone
        } else {
            hold::Phase::Learned
        });
        self.withdraw_snapshot_for_write();
        let bytes = serde_json::to_vec(value)
            .map_err(|error| problem("requests-learned-index", error.to_string()))?;
        let bounded = if bytes.len() > MAX_LEARNED_BYTES {
            b"{\"unavailable\":true,\"reason\":\"index byte capacity\"}".as_slice()
        } else {
            &bytes
        };
        #[cfg(test)]
        publication_tests::learned_write()?;
        replace_leaf(
            self.state_dir(),
            LEARNED_FILE,
            bounded,
            self.owner,
            MAX_LEARNED_BYTES,
        )?;
        Ok(self.publish_after_write()["published"] == true)
    }

    fn index_judgement(index: &mut Value, row: &Value, prior: Option<&Value>) {
        if index["schema"] != 1 {
            return;
        }
        let key = json!([row["class"], row["operation"], row["shape_key"]]).to_string();
        let Some(groups) = index["groups"].as_object_mut() else {
            return;
        };
        if !groups.contains_key(&key) && groups.len() >= 512 {
            *index = json!({"unavailable":true,"reason":"shape index capacity"});
            return;
        }
        let group = groups
            .entry(key)
            .or_insert_with(|| json!({"allow":0,"refuse":0,"history":[],"citations":[]}));
        if !row["label"].is_null() && prior.is_none_or(|old| old["label"].is_null()) {
            let treatment = row["label"]["treatment"].as_str().unwrap_or("refuse");
            group[treatment] = json!(group[treatment].as_u64().unwrap_or(0).saturating_add(1));
            if let Some(ids) = group["citations"].as_array_mut() {
                ids.insert(0, row["id"].clone());
                ids.truncate(8);
            }
        }
        let history_over_capacity = group["history"].as_array_mut().is_some_and(|history| {
            history.retain(|old| old["id"] != row["id"]);
            // Only bounded judgement evidence enters the prompt, never a full
            // request, environment, effect, or an unbounded custody history.
            history.push(json!({"id":row["id"],"filed_at":row["filed_at"],"would_do":row["would_do"],"label":row["label"]}));
            history.sort_by(|a, b| {
                let time = |v: &Value| {
                    v["filed_at"]
                        .as_str()
                        .and_then(|s| s.parse::<u128>().ok())
                        .unwrap_or(0)
                };
                time(b)
                    .cmp(&time(a))
                    .then_with(|| b["id"].as_str().cmp(&a["id"].as_str()))
            });
            history.truncate(8);
            serde_json::to_vec(history).is_ok_and(|bytes| bytes.len() > MAX_LEARNED_HISTORY_BYTES)
        });
        if history_over_capacity {
            *index = json!({"unavailable":true,"reason":"group history byte capacity"});
        }
    }

    /// Read the bounded label index, including labels retained after retirement.
    ///
    /// # Errors
    /// Refuses an absent, invalid or interrupted index, which the door files as a miss; lock contention past the reader deadline is returned to the caller unfiled.
    pub fn learned_judgement(
        &self,
        class: &str,
        operation: &str,
        shape: &str,
    ) -> Result<(Value, Value, Value), LaneError> {
        let _lock = self.lock(false)?;
        let index = self.read_learned().map_err(|error| {
            if error.detail.starts_with("index damaged:") {
                problem(
                    "requests-learned-index",
                    format!(
                        "{}; stop the door service and run requests rebuild-index LOOP",
                        error.detail
                    ),
                )
            } else {
                error
            }
        })?;
        if index["unavailable"] == true
            && matches!(
                index["reason"].as_str(),
                Some(
                    "shape index capacity" | "index byte capacity" | "group history byte capacity"
                )
            )
        {
            return Err(problem(
                "requests-learned-index",
                format!(
                    "index capacity exhausted ({}); rebuilding unchanged custody cannot reduce this limit",
                    index["reason"].as_str().unwrap_or_default()
                ),
            ));
        }
        if index["unavailable"] == true
            && index["reason"]
                .as_str()
                .is_some_and(|reason| reason.starts_with("index rebuild refused"))
        {
            return Err(problem(
                "requests-learned-index",
                format!(
                    "{}; correct the named custody or read failure before rebuilding",
                    index["reason"].as_str().unwrap_or_default()
                ),
            ));
        }
        if index["schema"] != 1 || !index["groups"].is_object() {
            return Err(problem(
                "requests-learned-index",
                "index unavailable; requests rebuild-index LOOP rebuilds schema-six and schema-seven custody; older records need requests rewrite",
            ));
        }
        let key = json!([class, operation, shape]).to_string();
        let group = &index["groups"][key];
        let match_key = super::command::key(class, operation, shape)?;
        let observation = execute_command::request::LearnedGroup {
            key: match_key.clone(),
            allow: group["allow"].as_u64().unwrap_or(0),
            refuse: group["refuse"].as_u64().unwrap_or(0),
            citations: super::command::texts(
                &serde_json::from_value::<Vec<String>>(group["citations"].clone())
                    .unwrap_or_default(),
            )?,
        };
        let binding = super::command::binding(
            &json!({"class":class,"operation":operation,"shape_key":shape}),
        );
        let evaluation =
            execute_command::checks::learned_exact_match(&binding, &match_key, Some(&observation))
                .map_err(super::command::shape)?;
        let evidence = if matches!(
            evaluation,
            execute_command::request::MatchEvaluation::Decided(_)
        ) {
            json!({"class":class,"operation":operation,"shape_key":shape,"request_ids":group["citations"]})
        } else {
            Value::Null
        };
        let would_do = super::command::would_do(evaluation);
        let history = group["history"].as_array().cloned().unwrap_or_default();
        Ok((would_do, evidence, json!(history)))
    }

    /// File a completed immediate effect for later adjudication.
    ///
    /// # Errors
    ///
    /// Refuses an unfinished intent or changed custody.
    pub fn publish_waiting(&self, id: &str) -> Result<RequestRecord, LaneError> {
        #[cfg(test)]
        if FAIL_WAITING_WRITE.with(|fault| fault.replace(false)) {
            return Err(problem(
                "requests-record-refusal",
                "fixture waiting write failure",
            ));
        }
        let _lock = self.write_lock("publish_waiting")?;
        hold::request(id);
        self.publish_waiting_locked(id)
    }

    fn publish_waiting_locked(&self, id: &str) -> Result<RequestRecord, LaneError> {
        self.publish_locked(id, RequestRecord::publish_waiting)
    }

    fn publish_locked(
        &self,
        id: &str,
        publish: fn(&mut RequestRecord) -> Result<(), LaneError>,
    ) -> Result<RequestRecord, LaneError> {
        let (run, _) = publication_identity(id)?;
        let (old, revision, mut records) = self.read_run(run)?;
        let record = records
            .iter_mut()
            .find(|record| record.id() == id)
            .ok_or_else(|| problem("requests-request-refusal", "request is absent"))?;
        if !record.value()["state"].is_null() && record.value()["effect"]["state"] != "pending" {
            return Ok(record.clone());
        }
        publish(record)?;
        let result = record.clone();
        self.commit_run(run, old.as_deref(), revision + 1, &records)?;
        Ok(result)
    }

    /// Publish a decided enforced outcome without a waiting request.
    ///
    /// # Errors
    ///
    /// Refuses an unfinished or changed request.
    pub fn publish_observed(&self, id: &str) -> Result<RequestRecord, LaneError> {
        #[cfg(test)]
        if FAIL_OBSERVED_WRITE.with(|fault| fault.replace(false)) {
            return Err(problem(
                "requests-record-refusal",
                "fixture observed write failure",
            ));
        }
        self.change_one(
            "publish_observed",
            id,
            false,
            RequestRecord::publish_observed,
        )
        .map(|(request, _)| request)
    }

    /// Read only one run while a filed request waits for its answer.
    ///
    /// # Errors
    ///
    /// Refuses a changed run or absent request.
    pub fn waiting_request(&self, id: &str) -> Result<RequestRecord, LaneError> {
        self.waiting_request_inner(id, self.read_deadline(), true)
    }

    pub(crate) fn waiting_request_until(
        &self,
        id: &str,
        deadline: Instant,
    ) -> Result<RequestRecord, LaneError> {
        self.waiting_request_inner(id, Some(deadline), false)
    }

    fn waiting_request_inner(
        &self,
        id: &str,
        deadline: Option<Instant>,
        retry: bool,
    ) -> Result<RequestRecord, LaneError> {
        #[cfg(test)]
        if FAIL_WAIT_READ.with(|fault| fault.replace(false)) {
            return Err(problem(
                "requests-record-refusal",
                "fixture waiting read failure",
            ));
        }
        let run = id
            .split_once(':')
            .map(|(run, _)| run)
            .ok_or_else(|| problem("requests-request-refusal", "request identifier is invalid"))?;
        // wait_answer owns the retry and its timeout observation; cap this one
        // acquisition to its remaining budget without swallowing contention.
        let _lock = if retry {
            self.lock_retry(false, deadline)
        } else {
            self.lock_attempt(false, deadline, false, &mut None, &mut None, &mut false)
        }
        .map_err(ReadFailure::into_error)?;
        self.read_run(run)?
            .2
            .into_iter()
            .find(|request| request.id() == id)
            .ok_or_else(|| problem("requests-request-refusal", "request is absent"))
    }

    /// List one run's protected requests under one shared lock.
    ///
    /// # Errors
    ///
    /// Refuses an invalid run or changed custody.
    pub fn list_run(&self, run: &str) -> Result<Vec<RequestRecord>, LaneError> {
        self.list_run_inner(run, self.read_deadline())
            .map(|(rows, _)| rows)
            .map_err(ReadFailure::into_error)
    }

    pub(crate) fn list_run_until(
        &self,
        run: &str,
        deadline: Instant,
    ) -> Result<Vec<RequestRecord>, LaneError> {
        self.list_run_inner(run, Some(deadline))
            .map(|(rows, _)| rows)
            .map_err(ReadFailure::into_error)
    }

    pub(super) fn list_run_for_wait(
        &self,
        run: &str,
    ) -> Result<(Vec<RequestRecord>, Duration), ReadFailure> {
        self.list_run_inner(run, self.read_deadline())
    }

    fn list_run_inner(
        &self,
        run: &str,
        deadline: Option<Instant>,
    ) -> Result<(Vec<RequestRecord>, Duration), ReadFailure> {
        if !crate::valid_run_name(run) {
            return Err(problem("requests-request-refusal", "run name is invalid").into());
        }
        if read_leaf(self.state_dir(), LOCK_FILE, self.owner, 4096)?.is_none() {
            let (initial, _, rows) = self.read_run(run)?;
            #[cfg(test)]
            after_reader_records();
            if read_leaf(self.state_dir(), LOCK_FILE, self.owner, 4096)?.is_none() {
                if initial.is_some() {
                    return Err(problem(
                        "requests-record-refusal",
                        "request custody exists without lock",
                    )
                    .into());
                }
                return Ok((rows, Duration::ZERO));
            }
        }
        let _lock = self.lock_retry(false, deadline)?;
        let started = Instant::now();
        #[cfg(test)]
        stretch_shared_hold();
        let rows = self.read_run(run)?.2;
        Ok((rows, started.elapsed()))
    }

    #[cfg(test)]
    pub(crate) fn fixture_replace_run_bytes(
        &self,
        run: &str,
        bytes: &[u8],
    ) -> Result<(), LaneError> {
        let _lock = self.write_lock("fixture_replace_run_bytes")?;
        let custody = self.custody(run)?;
        replace_leaf(&custody, RUN_FILE, bytes, self.owner, MAX_RUN_BYTES)
    }

    #[cfg(test)]
    pub(crate) fn fixture_edit_run(
        &self,
        run: &str,
        edit: impl FnOnce(&mut Value),
    ) -> Result<(), LaneError> {
        let _lock = self.write_lock("fixture_edit_run")?;
        let (bytes, _, _) = self.read_run(run)?;
        let bytes =
            bytes.ok_or_else(|| problem("requests-record-refusal", "fixture run is absent"))?;
        let mut value: Value = serde_json::from_slice(&bytes)
            .map_err(|_| problem("requests-record-refusal", "fixture run is not JSON"))?;
        edit(&mut value);
        let next = serde_json::to_vec(&value)
            .map_err(|error| problem("requests-record-refusal", error.to_string()))?;
        decode_run(Some(&next), run)?;
        let custody = self.custody(run)?;
        {
            let _phase = hold::phase(hold::Phase::RunWrite);
            replace_leaf(&custody, RUN_FILE, &next, self.owner, MAX_RUN_BYTES)?;
        }
        let runs = self.all_runs(None)?;
        self.repair_shapes(&runs)
    }

    #[cfg(test)]
    pub(crate) fn fixture_edit_modes(
        &self,
        edit: impl FnOnce(&mut Value),
    ) -> Result<(), LaneError> {
        let _lock = self.write_lock("fixture_edit_modes")?;
        let mut value = self.read_modes()?.value();
        edit(&mut value);
        let ledger = ModeLedger::decode(&value, &self.loop_name)?;
        self.write_modes(&ledger).map(|_| ())
    }

    #[cfg(test)]
    pub(crate) fn fixture_exclusive_lock(&self) -> Result<StoreLock, LaneError> {
        self.write_lock("fixture_exclusive_lock")
    }

    /// Read one request selected by its service-generated ID.
    ///
    /// # Errors
    ///
    /// Refuses a missing request or inconsistent shape record.
    pub fn request(&self, id: &str) -> Result<RequestRecord, LaneError> {
        let run = id
            .split_once(':')
            .map(|(run, _)| run)
            .ok_or_else(|| problem("requests-request-refusal", "request identifier is invalid"))?;
        if read_leaf(&self.state, LOCK_FILE, self.owner, 4096)?.is_none() {
            let initial_runs = self.all_runs(None)?;
            let initial_shapes = read_leaf(&self.state, SHAPES_FILE, self.owner, MAX_SHAPES_BYTES)?;
            #[cfg(test)]
            after_reader_records();
            if read_leaf(&self.state, LOCK_FILE, self.owner, 4096)?.is_none() {
                if initial_runs.is_empty() && initial_shapes.is_none() {
                    return Err(problem("requests-request-refusal", "request is absent"));
                }
                return Err(problem(
                    "requests-record-refusal",
                    "shape record exists without lock",
                ));
            }
        }
        let _lock = self.lock(false)?;
        let runs = self.all_runs(None)?;
        let _stale = self.shape_status(&runs)?;
        runs.into_iter()
            .find(|(name, _, _)| name == run)
            .and_then(|(_, _, requests)| requests.into_iter().find(|request| request.id() == id))
            .ok_or_else(|| problem("requests-request-refusal", "request is absent"))
    }

    /// Read all bounded requests and the per-loop shape record.
    ///
    /// # Errors
    ///
    /// Refuses a missing or inconsistent record.
    pub fn list(&self) -> Result<(Vec<RequestRecord>, Value), LaneError> {
        self.list_with_status()
            .map(|(requests, shapes, _)| (requests, shapes))
    }

    /// Read request rows and report whether the durable shape copy is stale.
    ///
    /// # Errors
    ///
    /// Refuses an invalid authoritative run record.
    pub fn list_with_status(&self) -> Result<(Vec<RequestRecord>, Value, bool), LaneError> {
        self.list_with_status_inner()
            .map(|(rows, shapes, stale, _)| (rows, shapes, stale))
            .map_err(ReadFailure::into_error)
    }

    pub(super) fn list_with_status_for_wait(
        &self,
    ) -> Result<(Vec<RequestRecord>, Value, bool, Duration), ReadFailure> {
        self.list_with_status_inner()
    }

    fn list_with_status_inner(
        &self,
    ) -> Result<(Vec<RequestRecord>, Value, bool, Duration), ReadFailure> {
        if read_leaf(&self.state, LOCK_FILE, self.owner, 4096)?.is_none() {
            let initial_runs = self.all_runs(None)?;
            let initial_shapes = read_leaf(&self.state, SHAPES_FILE, self.owner, MAX_SHAPES_BYTES)?;
            #[cfg(test)]
            after_reader_records();
            if read_leaf(&self.state, LOCK_FILE, self.owner, 4096)?.is_none() {
                if !initial_runs.is_empty() || initial_shapes.is_some() {
                    return Err(problem(
                        "requests-record-refusal",
                        "shape record exists without lock",
                    )
                    .into());
                }
                return Ok((Vec::new(), Self::shapes(&[])?, false, Duration::ZERO));
            }
        }
        let _lock = self.lock_inner(false)?;
        let started = Instant::now();
        #[cfg(test)]
        stretch_shared_hold();
        let runs = self.all_runs(None)?;
        let (rows, shapes, stale) = self.list_with_status_from_runs(&runs)?;
        Ok((rows, shapes, stale, started.elapsed()))
    }

    fn list_with_status_from_runs(
        &self,
        runs: &[(String, u64, Vec<RequestRecord>)],
    ) -> Result<(Vec<RequestRecord>, Value, bool), LaneError> {
        let stale = self.shape_status(runs)?;
        let shapes = Self::shapes(runs)?;
        let records = runs
            .iter()
            .flat_map(|(_, _, rows)| rows.iter().cloned())
            .collect();
        Ok((records, shapes, stale))
    }

    /// Apply one validated batch to one run, with no write on any refusal.
    ///
    /// # Errors
    ///
    /// Refuses the whole batch if any member is malformed, duplicate or stale.
    pub fn triage(
        &self,
        run: &str,
        decisions: &[Value],
        adjudicator: &str,
        at: &str,
    ) -> Result<usize, LaneError> {
        self.triage_with_reports(run, decisions, adjudicator, at)
            .map(|(count, _)| count)
    }

    /// Apply one batch and return any immediate rubric correction reports.
    ///
    /// # Errors
    ///
    /// Refuses a malformed batch before changing any request.
    pub fn triage_with_reports(
        &self,
        run: &str,
        decisions: &[Value],
        adjudicator: &str,
        at: &str,
    ) -> Result<(usize, Vec<Value>), LaneError> {
        if decisions.is_empty() || decisions.len() > MAX_REQUESTS_PER_RUN {
            return Err(problem("requests-batch-refusal", "batch size is invalid"));
        }
        let guard = self.write_lock("triage_with_reports")?;
        if self.channel_bound()? {
            drop(guard);
            return self
                .collection_legacy_triage(run, decisions)
                .map(|count| (count, Vec::new()));
        }
        let (old, revision, mut requests) = self.read_run(run)?;
        let mut ids = HashSet::new();
        for decision in decisions {
            let object = decision
                .as_object()
                .ok_or_else(|| problem("requests-batch-refusal", "decision is not an object"))?;
            let id = decision["id"]
                .as_str()
                .ok_or_else(|| problem("requests-batch-refusal", "request identifier is absent"))?;
            if !ids.insert(id) || !id.starts_with(&format!("{run}:")) {
                return Err(problem(
                    "requests-batch-refusal",
                    "duplicate or cross-run request",
                ));
            }
            let request = requests
                .iter_mut()
                .find(|request| request.id() == id)
                .ok_or_else(|| problem("requests-batch-refusal", "request is absent"))?;
            match decision["action"].as_str() {
                Some("mark") if object.len() == 3 && object.contains_key("reason") => {
                    request
                        .mark(decision["reason"].as_str().unwrap_or_default())
                        .map_err(|error| problem("requests-batch-refusal", error.line()))?;
                }
                Some("adjudicate")
                    if object.len() == 4
                        && object.contains_key("treatment")
                        && object.contains_key("reason") =>
                {
                    request
                        .triage(
                            decision["treatment"].as_str().unwrap_or_default(),
                            decision["reason"].as_str().unwrap_or_default(),
                            adjudicator,
                            at,
                        )
                        .map_err(|error| problem("requests-batch-refusal", error.line()))?;
                }
                _ => return Err(problem("requests-batch-refusal", "decision shape differs")),
            }
        }
        let changed = requests
            .iter()
            .filter(|request| ids.contains(request.id()))
            .cloned()
            .collect::<Vec<_>>();
        self.preflight_correction_modes(&changed)?;
        self.commit_run(run, old.as_deref(), revision + 1, &requests)?;
        let reports = self.apply_corrections_locked(&changed, &now_nanos().to_string());
        Ok((decisions.len(), reports))
    }

    /// Save a fresh review ID while preserving the marked request state.
    ///
    /// # Errors
    ///
    /// Refuses an unknown or unmarked request.
    pub fn review(&self, id: &str, at: &str) -> Result<RequestRecord, LaneError> {
        let guard = self.write_lock("review")?;
        hold::request(id);
        if self.channel_bound()? {
            drop(guard);
            return self.collection_legacy_review(id);
        }
        self.change_one_locked(id, false, |request| {
            if request.value()["state"] == "observed" {
                request.mark_observed()?;
            }
            let review_id = format!(
                "{:x}{:x}",
                now_nanos(),
                STAGE_SEQUENCE.fetch_add(1, Ordering::Relaxed)
            );
            request.review(&review_id, at)
        })
        .map(|(request, _)| request)
    }

    /// Adjudicate exactly one marked request with its current review ID.
    ///
    /// # Errors
    ///
    /// Refuses an unknown request, old review ID or wrong state.
    pub fn adjudicate(
        &self,
        id: &str,
        review_id: &str,
        treatment: &str,
        reason: &str,
        adjudicator: &str,
        at: &str,
    ) -> Result<RequestRecord, LaneError> {
        self.adjudicate_with_reports(id, review_id, treatment, reason, adjudicator, at)
            .map(|(request, _)| request)
    }

    /// Adjudicate one request and return its immediate mode correction report.
    ///
    /// # Errors
    ///
    /// Refuses a stale review or changed protected record.
    pub fn adjudicate_with_reports(
        &self,
        id: &str,
        review_id: &str,
        treatment: &str,
        reason: &str,
        adjudicator: &str,
        at: &str,
    ) -> Result<(RequestRecord, Vec<Value>), LaneError> {
        let guard = self.write_lock("adjudicate_with_reports")?;
        hold::request(id);
        if self.channel_bound()? {
            drop(guard);
            return self
                .collection_legacy_adjudicate(id, review_id, treatment, reason)
                .map(|record| (record, Vec::new()));
        }
        self.change_one_locked(id, true, |request| {
            request.adjudicate(review_id, treatment, reason, adjudicator, at)
        })
    }

    fn change_one(
        &self,
        path: &'static str,
        id: &str,
        apply_correction: bool,
        change: impl FnOnce(&mut RequestRecord) -> Result<(), LaneError>,
    ) -> Result<(RequestRecord, Vec<Value>), LaneError> {
        let _lock = self.write_lock(path)?;
        hold::request(id);
        self.change_one_locked(id, apply_correction, change)
    }

    fn change_one_locked(
        &self,
        id: &str,
        apply_correction: bool,
        change: impl FnOnce(&mut RequestRecord) -> Result<(), LaneError>,
    ) -> Result<(RequestRecord, Vec<Value>), LaneError> {
        let run = id
            .split_once(':')
            .map(|(run, _)| run)
            .ok_or_else(|| problem("requests-request-refusal", "request identifier is invalid"))?;
        let (old, revision, mut requests) = self.read_run(run)?;
        let request = requests
            .iter_mut()
            .find(|request| request.id() == id)
            .ok_or_else(|| problem("requests-request-refusal", "request is absent"))?;
        change(request)?;
        let result = request.clone();
        if apply_correction {
            self.preflight_correction_modes(std::slice::from_ref(&result))?;
        }
        self.commit_run(run, old.as_deref(), revision + 1, &requests)?;
        let reports = if apply_correction {
            self.apply_corrections_locked(std::slice::from_ref(&result), &now_nanos().to_string())
        } else {
            Vec::new()
        };
        Ok((result, reports))
    }
}

// Missing activity files belong to older records and mean no current lease.
// A lease is never unlinked: all contenders keep using the same inode.
pub(crate) struct PublicationActivity {
    id: String,
    lock: Option<nix::fcntl::Flock<File>>,
}

fn publication_identity(id: &str) -> Result<(&str, &str), LaneError> {
    let (run, nonce) = id
        .split_once(':')
        .ok_or_else(|| problem("requests-request-refusal", "request identifier is invalid"))?;
    if id.len() > 160
        || !crate::valid_run_name(run)
        || nonce.is_empty()
        || !nonce.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(problem(
            "requests-request-refusal",
            "request identifier is invalid",
        ));
    }
    Ok((run, nonce))
}

impl Store {
    /// Hold before any effect or advisory work; process exit releases it.
    pub(crate) fn publication_activity(&self, id: &str) -> Result<PublicationActivity, LaneError> {
        self.try_publication_activity(id, true)?.ok_or_else(|| {
            problem(
                "requests-record-refusal",
                "publication activity is already held",
            )
        })
    }

    fn try_publication_activity(
        &self,
        id: &str,
        create: bool,
    ) -> Result<Option<PublicationActivity>, LaneError> {
        let (run, nonce) = publication_identity(id)?;
        let custody = self.custody(run)?;
        let name = format!("door-publication-{nonce}.lock");
        let flags = OFlag::O_RDWR | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW;
        let open = |creating| {
            openat2(
                &custody,
                Path::new(&name),
                OpenHow::new()
                    .flags(if creating {
                        flags | OFlag::O_CREAT | OFlag::O_EXCL
                    } else {
                        flags
                    })
                    .mode(FileMode::from_bits_truncate(if creating {
                        0o600
                    } else {
                        0
                    }))
                    .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
            )
        };
        let fd = match open(create) {
            Ok(fd) => {
                if create {
                    fchmod(&fd, FileMode::from_bits_truncate(0o600))
                        .map_err(|error| problem("requests-record-refusal", error.to_string()))?;
                }
                fd
            }
            Err(Errno::EEXIST) if create => open(false)
                .map_err(|error| problem("requests-record-refusal", error.to_string()))?,
            Err(Errno::ENOENT) if !create => {
                return Ok(Some(PublicationActivity {
                    id: id.into(),
                    lock: None,
                }));
            }
            Err(error) => return Err(problem("requests-record-refusal", error.to_string())),
        };
        let stat =
            fstat(&fd).map_err(|error| problem("requests-record-refusal", error.to_string()))?;
        if SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT != SFlag::S_IFREG
            || stat.st_uid != self.owner
            || stat.st_mode & 0o7777 != 0o600
            || stat.st_nlink != 1
            || stat.st_size != 0
        {
            return Err(problem(
                "requests-record-refusal",
                "publication activity custody differs",
            ));
        }
        let operation = if create {
            nix::fcntl::FlockArg::LockExclusiveNonblock
        } else {
            nix::fcntl::FlockArg::LockSharedNonblock
        };
        match nix::fcntl::Flock::lock(File::from(fd), operation) {
            Ok(lock) => Ok(Some(PublicationActivity {
                id: id.into(),
                lock: Some(lock),
            })),
            Err((_, Errno::EWOULDBLOCK)) => Ok(None),
            Err((_, error)) => Err(problem("requests-record-refusal", error.to_string())),
        }
    }

    pub(crate) fn unpublished_status(&self, record: &RequestRecord) -> Value {
        let mut value = record.value().clone();
        match self.try_publication_activity(record.id(), false) {
            Ok(activity) => {
                value["publication_status"] = json!(if activity.is_some() {
                    "awaiting-recovery"
                } else {
                    "running"
                });
            }
            Err(error) => {
                value["publication_status"] = json!("recovery-refused");
                value["publication_refusal"] = json!({"request_id":record.id(),
                    "kind":error.kind,"detail":error.detail});
            }
        }
        value
    }

    /// Avoid an exclusive recovery hold without an idle or malformed unpublished effect.
    pub(crate) fn recover_if_unpublished(&self, run: &str) -> Result<(), LaneError> {
        if !crate::valid_run_name(run) {
            return Err(problem("requests-record-refusal", "run name is invalid"));
        }
        let pending = {
            let _lock = if read_leaf(self.state_dir(), LOCK_FILE, self.owner, 4096)?.is_none() {
                self.write_lock("recovery_initialize")?
            } else {
                self.lock(false)?
            };
            let custody = match openat2(
                &self.runs,
                format!(".launch-{run}").as_str(),
                OpenHow::new()
                    .flags(OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
                    .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
            ) {
                Ok(custody) => custody,
                Err(Errno::ENOENT) => return Ok(()),
                Err(error) => return Err(problem("requests-record-refusal", error.to_string())),
            };
            checked_dir(&custody, self.owner)?;
            let collection = self.channel_read()?;
            self.read_run_from_custody(run, &custody, collection.as_deref())?
                .2
                .iter()
                .any(|record| {
                    record.publication_pending()
                        && !matches!(self.try_publication_activity(record.id(), false), Ok(None))
                })
        };
        if pending {
            self.recover_unpublished(Some(run))?;
        }
        Ok(())
    }

    /// Recover only completed effects, without supplying missing advice or rerunning work.
    pub(crate) fn recover_unpublished(&self, run: Option<&str>) -> Result<(), LaneError> {
        let view = self.publication_view(self.publication_deadline(Instant::now()))?;
        let _lock = view.write_lock("recover_unpublished")?;
        let runs = if let Some(run) = run {
            let (_, revision, records) = view.read_run(run)?;
            vec![(run.to_owned(), revision, records)]
        } else {
            view.all_runs(None)?
        };
        let mut failure = None;
        for (_, _, records) in runs {
            for record in records.iter().filter(|record| record.publication_pending()) {
                // Nonblocking under the store lock: a live handler may need that lock.
                let activity = match view.try_publication_activity(record.id(), false) {
                    Ok(activity) => activity,
                    Err(error) => {
                        crate::door::post_reply_event(record.id(), "recovery-activity", error.kind);
                        failure.get_or_insert(error);
                        continue;
                    }
                };
                let Some(_activity) = activity else {
                    continue;
                };
                hold::request(record.id());
                let publish = if super::decided_enforce(
                    record.value()["mode"].as_str().unwrap_or_default(),
                    &record.value()["would_do"]["decision"],
                ) {
                    RequestRecord::publish_observed
                } else {
                    RequestRecord::publish_waiting
                };
                if let Err(error) = view.publish_locked(record.id(), publish) {
                    crate::door::post_reply_event(record.id(), "recovery-publication", error.kind);
                    return Err(error);
                }
            }
        }
        failure.map_or(Ok(()), Err)
    }
}

fn abandoned_effect(record: &RequestRecord, reason: &str) -> Value {
    let mut effect = record.value()["effect"].clone();
    super::unknown_effect_measurements(&mut effect);
    effect["state"] = json!("interrupted");
    effect["reason"] = json!(reason);
    effect["ref_check"] = json!("unrecorded");
    effect["ending"] = super::unobserved_ending();
    effect["ending"]["cause"] = json!(if reason == "door-abandoned" {
        "abandoned"
    } else {
        "handler-failure"
    });
    effect
}

fn request_end(record: &RequestRecord) {
    let effect = &record.value()["effect"];
    crate::door::request_end_event(&json!({"request_id":record.id(),
        "cause":effect["ending"]["cause"],"reason":effect["reason"]}));
}

fn correction_pending(request: &RequestRecord, ledger: &ModeLedger) -> Result<bool, LaneError> {
    if !is_enforce_correction(request) {
        return Ok(false);
    }
    let value = request.value();
    let target = ModeTarget::class(value["class"].as_str().unwrap_or_default())?;
    Ok(
        super::command::feedback(value).correction_pending(ledger.current(&target).map(
            |setting| {
                (
                    setting.value()["mode"] == "audit",
                    setting.value()["set_at"]
                        .as_str()
                        .and_then(|at| at.parse().ok()),
                )
            },
        )),
    )
}

fn is_correction(request: &RequestRecord) -> bool {
    super::command::feedback(request.value()).is_correction()
}

fn is_enforce_correction(request: &RequestRecord) -> bool {
    is_correction(request) && request.value()["mode"] == "enforce"
}

fn rubric_row_report(request: &RequestRecord) -> Value {
    let value = request.value();
    json!({"target":value["class"],"mode":value["mode"],"changed":false,
        "action":execute_command::learning::correction_action(),"correction_request":request.id(),"reason":value["label"]["reason"]})
}

fn now_nanos() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos())
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs::{self, File};
    use std::os::fd::AsRawFd as _;
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use serde_json::json;

    use super::{
        AFTER_FIRST_LOCK_MISS, AFTER_READER_LOCK_ACQUIRED, AFTER_READER_LOCK_CONTENTION,
        AFTER_READER_LOCK_TIMEOUT, AFTER_READER_RECORDS, ATTEMPT_FILE, FAIL_MODE_WRITE,
        FAIL_SHAPE_WRITE, LOCK_FILE, LOOP_CAP, LOOP_CAP_REMEDY, READ_ACQUISITIONS, RUN_FILE,
        SHAPES_FILE, Store,
    };
    use crate::requests::{Mode, RequestRecord, modes::ModeTarget, tests::waiting};

    pub fn with_shape_write_failure<T>(f: impl FnOnce() -> T) -> T {
        FAIL_SHAPE_WRITE.with(|fail| fail.set(true));
        let result = f();
        FAIL_SHAPE_WRITE.with(|fail| fail.set(false));
        result
    }

    pub fn arm_mode_write_failure() {
        FAIL_MODE_WRITE.with(|fail| fail.set(true));
    }

    /// ´test:unit:request-lock-clock-credits-exact-contention-and-expires´
    #[test]
    fn request_lock_clock_credits_exact_contention_and_expires() {
        use std::os::unix::net::UnixStream;
        use std::sync::Arc;
        use std::time::{Duration, Instant};

        let fixture = Fixture::new();
        let holder = fixture.store().with_request_id("R:holder");
        let held = holder.fixture_exclusive_lock().expect("held writer");
        let (server, _peer) = UnixStream::pair().expect("credit pair");
        let credit = Arc::new(crate::door::RequestWait::new(&server).expect("wait credit"));
        let waiter = fixture.store().with_wait_credit(Arc::clone(&credit));
        let (result, clock) = super::with_fixture_lock_clock(|| {
            super::WRITER_LOCK_WAIT_OVERRIDE
                .with(|slot| slot.set(Some(Duration::from_millis(120))));
            let mut ticket = None;
            let result = waiter.lock_attempt(true, None, false, &mut ticket, &mut None, &mut false);
            super::WRITER_LOCK_WAIT_OVERRIDE.with(|slot| slot.set(None));
            result
        });
        assert!(result.expect_err("expired lock wait").is_contention());
        assert_eq!(clock.waited.get(), Duration::from_millis(120));
        assert_eq!(credit.elapsed(), clock.waited.get());
        let base = Instant::now();
        assert_eq!(credit.deadline(base), base + Duration::from_millis(120));
        drop(held);
    }

    /// ´test:unit:interrupted-effects-preserve-unknown-measurements-and-history´
    #[test]
    fn interrupted_effects_preserve_unknown_measurements_and_history() {
        let fixture = Fixture::new();
        let store = fixture.store();
        for nonce in ["1a", "2b"] {
            store
                .file(waiting("R", nonce, 3000, Mode::Audit))
                .expect("file");
        }
        let active = store.publication_activity("R:2b").expect("second active");
        store.abandon_at_start().expect("sweep");
        let record = store.request("R:1a").expect("interrupted");
        assert_eq!(
            record.value()["effect"]["ending"]["wall_clock"],
            "unobserved"
        );
        let mut unlabelled = record.value().clone();
        unlabelled["effect"]["ending"]
            .as_object_mut()
            .expect("ending")
            .remove("wall_clock");
        assert!(
            RequestRecord::decode(unlabelled.clone()).is_err(),
            "clock is required"
        );
        let converted =
            super::rewrite::convert_record(&unlabelled).expect("explicit clock rewrite");
        assert_eq!(
            converted.value()["effect"]["ending"]["wall_clock"],
            "unobserved"
        );
        unlabelled["effect"]["ending"]["wall_clock"] = json!("boottime");
        assert!(
            RequestRecord::decode(unlabelled).is_err(),
            "no invented clock"
        );
        for key in [
            "stdin_bytes",
            "stdout_bytes",
            "stderr_bytes",
            "output_bytes",
            "mediation_wall_seconds",
            "compute_wall_seconds",
            "queue_wall_seconds",
            "exit_status",
        ] {
            assert!(
                record.value()["effect"][key].is_null(),
                "{key} was not measured"
            );
        }
        let shapes = Store::shapes(&store.all_runs(None).expect("inventory")).expect("shapes");
        assert_eq!(shapes["groups"][0]["effect_interrupted"], 1);
        assert_eq!(shapes["groups"][0]["effect_pending"], 1);
        let mut measured = record.value().clone();
        measured["effect"]["stdin_bytes"] = json!(0);
        assert!(
            RequestRecord::decode(measured.clone()).is_ok(),
            "measured zero remains distinct"
        );
        let current =
            super::rewrite::convert_record(&measured).expect("current record remains measured");
        assert_eq!(current.value()["effect"]["stdin_bytes"], 0);
        let mut historical = measured.clone();
        historical["effect"]
            .as_object_mut()
            .expect("effect")
            .remove("ending");
        let rewritten =
            super::rewrite::convert_record(&historical).expect("explicit interrupted rewrite");
        assert!(
            rewritten.value()["effect"]["stdin_bytes"].is_null(),
            "legacy interrupted placeholder is unknown"
        );
        measured["effect"]["state"] = json!("completed");
        assert!(
            RequestRecord::decode(measured).is_err(),
            "completed counters cannot silently become unknown"
        );
        drop(active);
        let mut ending = crate::requests::unobserved_ending();
        ending["local_child"] = json!("reaped");
        store
            .finish_request("R:2b", None, &ending)
            .expect("handler fallback");
        let fallback = store.request("R:2b").expect("fallback");
        assert_eq!(
            fallback.value()["effect"]["ending"]["local_child"],
            "reaped"
        );
        assert!(fallback.value()["effect"]["stdout_bytes"].is_null());
        assert!(fallback.value()["effect"]["compute_wall_seconds"].is_null());
        #[allow(clippy::print_stderr)]
        {
            eprintln!("INTERRUPTED-RECORD {}", fallback.value());
        }
    }

    /// ´test:unit:request-ending-sweep-respects-live-publication-activity´
    #[test]
    fn request_ending_sweep_respects_live_publication_activity() {
        let fixture = Fixture::new();
        let store = fixture.store();
        super::CHECK_ACTIVE_FILING.with(|check| check.set(true));
        let activity = store
            .file_active(waiting("R", "1a", 3000, Mode::Audit))
            .expect("file with live handler lease");
        store.abandon_at_start().expect("live sweep");
        assert_eq!(
            store.request("R:1a").expect("live").value()["effect"]["state"],
            "pending"
        );
        drop(activity);
        store.abandon_at_start().expect("idle sweep");
        let record = store.request("R:1a").expect("abandoned");
        assert_eq!(record.value()["effect"]["state"], "interrupted");
        assert_eq!(record.value()["effect"]["ending"]["cause"], "abandoned");
        assert_eq!(record.value()["effect"]["ending"]["final_write"], "unknown");
        #[allow(clippy::print_stderr)] // Captured fixture evidence for the terminal record.
        {
            eprintln!("ENDING-ABANDONED {}", record.value());
        }
        store.abandon_at_start().expect("idempotent sweep");
        assert_eq!(
            store.request("R:1a").expect("unchanged").value(),
            record.value()
        );
    }

    /// ´test:unit:request-ending-sweep-isolates-write-failure-and-retries´
    #[test]
    fn request_ending_sweep_isolates_write_failure_and_retries() {
        let fixture = Fixture::new();
        let store = fixture.store();
        for nonce in ["1a", "2b"] {
            store
                .file(waiting("R", nonce, 3000, Mode::Audit))
                .expect("file");
        }
        FAIL_SHAPE_WRITE.with(|fail| fail.set(true));
        assert!(
            store.abandon_at_start().is_err(),
            "report the failed record"
        );
        assert_eq!(
            store.request("R:1a").expect("first").value()["effect"]["state"],
            "pending"
        );
        assert_eq!(
            store.request("R:2b").expect("second").value()["effect"]["state"],
            "interrupted",
            "later records survive an earlier publication failure"
        );
        store.abandon_at_start().expect("retry next startup");
        assert_eq!(
            store.request("R:1a").expect("retried").value()["effect"]["state"],
            "interrupted"
        );
    }

    /// ´test:unit:request-ending-delivery-survives-common-owner-projection´
    #[test]
    fn request_ending_delivery_survives_common_owner_projection() {
        if !super::publication_tests::in_namespace() {
            return;
        }
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = super::publication_tests::provision(&fixture);
        store
            .file(waiting("S", "aa", 3000, Mode::Allow))
            .expect("seed");
        fixture
            .command(
                &["triage", "alpha", "S"],
                br#"[{"id":"S:aa","action":"mark","reason":"bind owner"}]"#,
            )
            .expect("bind");
        unpublished_fixture(&store, "1a");
        store
            .recover_unpublished(Some("R"))
            .expect("publish outcome");
        let before = store.request("R:1a").expect("outcome");
        store
            .finish_request("R:1a", None, &{
                let mut ending = crate::requests::unobserved_ending();
                ending["final_write"] = json!("failed");
                ending
            })
            .expect("delivery fact");
        let after = store.request("R:1a").expect("projected delivery");
        assert_eq!(after.value()["effect"]["ending"]["final_write"], "failed");
        assert_eq!(
            after.value()["effect"]["reason"],
            before.value()["effect"]["reason"]
        );
        let status = fixture
            .command(&["status", "alpha"], b"")
            .expect("owner status");
        let end = status["request_endings"]
            .as_array()
            .expect("endings")
            .iter()
            .find(|row| row["id"] == "R:1a")
            .expect("request ending");
        assert_eq!(end["ending"]["final_write"], "failed");
        store
            .file(waiting("R", "ab", 3000, Mode::Allow))
            .expect("before-effect intent");
        fixture
            .command(
                &["triage", "alpha", "R"],
                br#"[{"id":"R:ab","action":"mark","reason":"import before effect"}]"#,
            )
            .expect("import before effect");
        store.abandon_at_start().expect("common owner abandonment");
        let abandoned = store.request("R:ab").expect("retained abandonment");
        assert_eq!(abandoned.value()["effect"]["reason"], "door-abandoned");
        assert_eq!(abandoned.value()["effect"]["ending"]["cause"], "abandoned");
        let mut observation = crate::requests::unobserved_ending();
        observation["final_write"] = json!("failed");
        store
            .finish_request("R:ab", None, &observation)
            .expect("before-effect delivery");
        assert_eq!(
            store
                .request("R:ab")
                .expect("common completed projection")
                .value()["effect"]["ending"]["final_write"],
            "failed"
        );
    }

    /// ´test:unit:request-ending-rewrite-preserves-unobserved-history´
    #[test]
    fn request_ending_rewrite_preserves_unobserved_history() {
        let mut old = waiting("R", "1a", 3000, Mode::Audit).into_value();
        old["effect"]
            .as_object_mut()
            .expect("effect")
            .remove("ending");
        assert_eq!(
            RequestRecord::decode(old.clone())
                .expect_err("no compatibility reader")
                .kind,
            "requests-rewrite-required"
        );
        let converted = super::rewrite::convert_record(&old).expect("explicit conversion");
        assert_eq!(
            converted.value()["effect"]["ending"],
            crate::requests::unobserved_ending()
        );
        assert_eq!(
            super::rewrite::convert_record(converted.value())
                .expect("repeat")
                .value(),
            converted.value()
        );
    }

    /// ´test:unit:request-ending-rewrite-is-preview-bound-and-stopped´
    #[test]
    fn request_ending_rewrite_is_preview_bound_and_stopped() {
        let fixture = Fixture::new();
        let store = fixture.store();
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("current record");
        let path = fixture.runs.join(".launch-R/door-requests.json");
        let mut old: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).expect("run bytes")).expect("run");
        old["requests"][0]["effect"]
            .as_object_mut()
            .expect("effect")
            .remove("ending");
        fs::write(&path, serde_json::to_vec(&old).expect("historical bytes"))
            .expect("historical run");
        let before = fs::read(&path).expect("before");
        let service = nix::fcntl::Flock::lock(
            File::open(fixture.configure_door()).expect("service directory"),
            nix::fcntl::FlockArg::LockExclusiveNonblock,
        )
        .expect("service active");
        let preview = fixture
            .command(&["rewrite", "alpha", "--dry-run"], b"")
            .expect("live preview");
        assert_eq!(preview["changed"], 1);
        assert_eq!(fs::read(&path).expect("after preview"), before);
        let digest = preview["preview_sha256"].as_str().expect("digest");
        assert_eq!(
            fixture
                .command(&["rewrite", "alpha", "--expect-digest", digest], b"")
                .expect_err("live apply refuses")
                .kind,
            "requests-rewrite-idle"
        );
        drop(service);
        assert_eq!(
            fixture
                .command(&["rewrite", "alpha", "--expect-digest", "wrong"], b"")
                .expect_err("changed authority refuses")
                .kind,
            "requests-rewrite-digest"
        );
        assert_eq!(fs::read(&path).expect("after refusals"), before);
        let fresh = fixture
            .command(&["rewrite", "alpha", "--dry-run"], b"")
            .expect("stopped preview");
        #[allow(clippy::print_stderr)] // Captured fixture evidence for the terminal record.
        {
            eprintln!("ENDING-REWRITE-PREVIEW {fresh}");
        }
        let applied = fixture
            .command(
                &[
                    "rewrite",
                    "alpha",
                    "--expect-digest",
                    fresh["preview_sha256"].as_str().expect("fresh digest"),
                ],
                b"",
            )
            .expect("apply");
        assert_eq!(applied["complete"], true);
        assert_eq!(
            store.request("R:1a").expect("converted").value()["effect"]["ending"],
            crate::requests::unobserved_ending()
        );
        assert_eq!(store.rewrite(None).expect("done")["changed"], 0);
    }

    /// ´test:unit:requests-registry-reader-validates-the-named-acl-mask´
    #[test]
    fn requests_registry_reader_validates_the_named_acl_mask() {
        let fixture = Fixture::new();
        let path = fixture.home.join(".config/loops/registry.toml");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).expect("group read");
        assert!(Store::open(&fixture.home, "alpha", false).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("private mode");
        loop_home::mail::acl::install(
            &File::open(&path).expect("registry"),
            nix::unistd::Uid::effective().as_raw() + 1,
            false,
        )
        .expect("real read ACL");
        Store::open(&fixture.home, "alpha", false).expect("named read grant");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o660)).expect("widen mask");
        let error = Store::open(&fixture.home, "alpha", false)
            .err()
            .expect("widened mask refuses");
        assert_eq!(error.kind, "requests-record-refusal");
    }

    /// # Panics
    /// Panics only if the synchronized fixture fails to preserve both completed effects.
    /// ´test:unit:request-writers-retry-record-until-request-deadline´
    #[test]
    fn request_writers_retry_record_until_request_deadline() {
        use std::time::{Duration, Instant};
        let fixture = Fixture::new();
        let store = fixture.store();
        let first = waiting("R", "1a", 3000, Mode::Audit);
        let second = waiting("S", "2b", 3001, Mode::Audit);
        let mut effect = first.value()["effect"].clone();
        effect["state"] = json!("completed");
        effect["reason"] = json!("door-complete");
        effect["exit_status"] = json!(0);
        effect["ref_check"] = json!("not-applicable");
        store.file(first).expect("first reservation");
        store.file(second).expect("second reservation");
        let deadline = Instant::now() + Duration::from_secs(5);
        let first = store
            .for_request(deadline)
            .expect("first view")
            .with_request_id("R:1a");
        let second = store
            .for_request(deadline)
            .expect("second view")
            .with_request_id("S:2b");
        let (held_tx, held_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let effect = &effect;
            let first = scope.spawn(move || {
                super::BEFORE_LEAF_SYNC.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move || {
                        held_tx.send(()).expect("first syncing");
                        release_rx
                            .recv_timeout(Duration::from_secs(4))
                            .expect("second exhausted one wait");
                    }));
                });
                first
                    .record_effect("R:1a", effect.clone())
                    .expect("first completed")
            });
            held_rx
                .recv_timeout(Duration::from_secs(4))
                .expect("first holds record lock");
            super::WRITER_LOCK_WAIT_OVERRIDE
                .with(|bound| bound.set(Some(Duration::from_millis(20))));
            super::AFTER_WRITER_LOCK_TIMEOUT.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    release_tx.send(()).expect("release first after timeout");
                }));
            });
            second
                .record_effect("S:2b", effect.clone())
                .expect("retry preserves second completed effect");
            super::WRITER_LOCK_WAIT_OVERRIDE.with(|bound| bound.set(None));
            first.join().expect("first writer");
        });
        for id in ["R:1a", "S:2b"] {
            assert_eq!(
                store.request(id).expect("durable effect").value()["effect"],
                effect
            );
        }
    }

    /// # Panics
    /// Panics only if contention ignores the request deadline or masks a different refusal.
    /// ´test:unit:request-writer-deadline-names-lock-wait-and-holder´
    #[test]
    fn request_writer_deadline_names_lock_wait_and_holder() {
        use std::time::{Duration, Instant};
        let fixture = Fixture::new();
        let store = fixture.store().with_request_id("R:holder");
        let held = store.fixture_exclusive_lock().expect("holder");
        let started = Instant::now();
        let waiter = store
            .for_request(started + Duration::from_millis(30))
            .expect("waiter");
        for fd in [&waiter.runs, &waiter.state] {
            let flags =
                nix::fcntl::fcntl(fd, nix::fcntl::FcntlArg::F_GETFD).expect("descriptor flags");
            assert_ne!(
                flags & libc::FD_CLOEXEC,
                0,
                "request custody must not reach spawned commands"
            );
        }
        super::WRITER_LOCK_WAIT_OVERRIDE.with(|bound| bound.set(Some(Duration::from_millis(30))));
        let error = waiter.ensure_first_mode("ssh").expect_err("deadline");
        super::WRITER_LOCK_WAIT_OVERRIDE.with(|bound| bound.set(None));
        assert!(super::is_lock_contention(&error));
        assert!(error.detail.contains("wait_seconds="));
        assert!(error.detail.contains("holder_request_id=R:holder"));
        drop(held);
        store
            .ensure_first_mode("ssh")
            .expect("record after holder release");
        assert!(!super::is_lock_contention(&crate::error::LaneError::input(
            "requests-record-refusal",
            "request lock owner or mode differs"
        )));
    }

    /// ´test:unit:request-writer-timeout-names-known-local-reader´
    #[test]
    fn request_writer_timeout_names_known_local_reader() {
        let fixture = Fixture::new();
        drop(
            fixture
                .store()
                .fixture_exclusive_lock()
                .expect("create request lock"),
        );
        let held = fixture
            .store()
            .with_request_id("R:reader")
            .lock(false)
            .expect("reader holds shared lock");
        let writer = fixture.store().with_request_id("R:writer");
        super::WRITER_LOCK_WAIT_OVERRIDE.with(|bound| bound.set(Some(Duration::from_millis(30))));
        let error = writer
            .fixture_exclusive_lock()
            .expect_err("writer waits for reader");
        super::WRITER_LOCK_WAIT_OVERRIDE.with(|bound| bound.set(None));
        assert!(
            error.detail.contains("known_readers=[R:reader@"),
            "{error:?}"
        );
        assert!(!error.detail.contains("no known holder in this process"));
        drop(held);
    }

    /// # Panics
    /// Panics if a writer deferred by an older reader waits on its own local queue.
    /// ´test:unit:request-writer-deferred-by-shared-reader-sleeps-outside-local-queue´
    #[test]
    fn request_writer_deferred_by_shared_reader_sleeps_outside_local_queue() {
        let fixture = Fixture::new();
        let store = fixture.store();
        drop(store.fixture_exclusive_lock().expect("create request lock"));
        let reader = store.lock(false).expect("older reader holds its turn");
        super::FIRST_LOCK_SLEEP_USED_LOCAL_TICKET.with(|slot| slot.set(None));
        super::WRITER_LOCK_WAIT_OVERRIDE.with(|bound| bound.set(Some(Duration::from_millis(100))));
        let result = store.fixture_exclusive_lock();
        super::WRITER_LOCK_WAIT_OVERRIDE.with(|bound| bound.set(None));
        assert!(super::is_lock_contention(
            &result.expect_err("reader still holds custody")
        ));
        assert_eq!(
            super::FIRST_LOCK_SLEEP_USED_LOCAL_TICKET.with(std::cell::Cell::take),
            Some(false),
            "a local-head writer must sleep while an older shared reader has the turn"
        );
        drop(reader);
    }

    /// ´test:unit:request-turn-malformed-state-keeps-plain-lock-available´
    #[test]
    fn request_turn_malformed_state_keeps_plain_lock_available() {
        let fixture = Fixture::new();
        let store = fixture.store();
        drop(store.fixture_exclusive_lock().expect("create request lock"));
        let state = PathBuf::from(format!("/proc/self/fd/{}", store.state.as_raw_fd()))
            .join(super::queue::TURN_STATE);
        fs::write(state, b"not json").expect("malformed turn state");
        super::TURN_EVENTS.with(|events| events.borrow_mut().clear());
        drop(store.lock(false).expect("plain read lock"));
        drop(store.fixture_exclusive_lock().expect("plain write lock"));
        let events = super::TURN_EVENTS.with(|slot| std::mem::take(&mut *slot.borrow_mut()));
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|value| {
            value["reason"]
                .as_str()
                .is_some_and(|reason| reason.contains("metadata record"))
        }));
    }

    /// ´test:unit:request-turn-wrong-custody-keeps-plain-lock-available´
    #[test]
    fn request_turn_wrong_custody_keeps_plain_lock_available() {
        let fixture = Fixture::new();
        let store = fixture.store();
        drop(store.fixture_exclusive_lock().expect("create request lock"));
        let state = PathBuf::from(format!("/proc/self/fd/{}", store.state.as_raw_fd()))
            .join(super::queue::TURN_STATE);
        fs::set_permissions(state, fs::Permissions::from_mode(0o644))
            .expect("wrong turn-state mode");
        super::TURN_EVENTS.with(|events| events.borrow_mut().clear());
        drop(store.lock(false).expect("plain read lock"));
        drop(store.fixture_exclusive_lock().expect("plain write lock"));
        let events = super::TURN_EVENTS.with(|slot| std::mem::take(&mut *slot.borrow_mut()));
        assert_eq!(events.len(), 2);
        assert!(events.iter().all(|value| {
            value["reason"]
                .as_str()
                .is_some_and(|reason| reason.contains("owner, mode or size differs"))
        }));
    }

    /// # Panics
    /// Panics if the fixture reader cannot take its shared lock within the
    /// distant guard or if the writer timeout reports the wrong holder.
    /// ´test:unit:request-writer-timeout-names-no-known-local-holder´
    #[test]
    fn request_writer_timeout_names_no_known_local_holder() {
        use std::time::Instant;

        let fixture = Fixture::new();
        let store = fixture.store();
        drop(store.fixture_exclusive_lock().expect("create request lock"));
        let path = PathBuf::from(format!("/proc/self/fd/{}", store.state.as_raw_fd()))
            .join(super::LOCK_FILE);
        let mut reader = File::open(path).expect("separate reader descriptor");
        let started = Instant::now();
        let kernel_reader = loop {
            match nix::fcntl::Flock::lock(reader, nix::fcntl::FlockArg::LockSharedNonblock) {
                Ok(lock) => break lock,
                Err((returned, nix::errno::Errno::EWOULDBLOCK)) => {
                    assert!(
                        started.elapsed() < Duration::from_secs(120),
                        "separate kernel reader: timed out waiting for shared lock"
                    );
                    reader = returned;
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err((_, error)) => panic!("separate kernel reader: {error}"),
            }
        };
        super::WRITER_LOCK_WAIT_OVERRIDE.with(|bound| bound.set(Some(Duration::from_millis(30))));
        let error = store
            .fixture_exclusive_lock()
            .expect_err("writer waits for unknown reader");
        super::WRITER_LOCK_WAIT_OVERRIDE.with(|bound| bound.set(None));
        assert!(
            error.detail.contains("no known holder in this process"),
            "{error:?}"
        );
        drop(kernel_reader);
    }

    /// ´test:unit:contended-read-journal-pairs-acquisition-and-release´
    #[test]
    fn contended_read_journal_pairs_acquisition_and_release() {
        let fixture = Fixture::new();
        let held = fixture
            .store()
            .fixture_exclusive_lock()
            .expect("writer holds lock");
        let (contended, noticed) = std::sync::mpsc::channel();
        let reader = fixture.store().with_request_id("R:reader");
        let worker = std::thread::spawn(move || {
            super::AFTER_READER_LOCK_CONTENTION.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(move || {
                    contended.send(()).expect("contention signal");
                }));
            });
            let guard = reader.lock(false).expect("reader acquires after writer");
            drop(guard);
            super::LOCK_EVENTS.with(|slot| std::mem::take(&mut *slot.borrow_mut()))
        });
        noticed
            .recv_timeout(Duration::from_secs(120))
            .expect("reader contended");
        drop(held);
        let events = worker.join().expect("reader worker");
        let reads: Vec<_> = events
            .iter()
            .filter(|value| value["operation"] == "read" && !value["read_hold_id"].is_null())
            .collect();
        assert_eq!(reads.len(), 2, "{events:?}");
        assert_eq!(reads[0]["outcome"], "acquired");
        assert_eq!(reads[1]["outcome"], "released");
        assert_eq!(reads[0]["read_hold_id"], reads[1]["read_hold_id"]);
    }

    /// # Panics
    /// Panics only if a completed effect loses its base wait after the request deadline.
    /// ´test:unit:request-effect-after-deadline-retains-writer-allowance´
    #[test]
    fn request_effect_after_deadline_retains_writer_allowance() {
        use std::time::{Duration, Instant};
        let fixture = Fixture::new();
        let store = fixture.store();
        let request = waiting("R", "1a", 3000, Mode::Audit);
        let mut effect = request.value()["effect"].clone();
        effect["state"] = json!("completed");
        effect["reason"] = json!("door-complete");
        effect["exit_status"] = json!(0);
        effect["ref_check"] = json!("not-applicable");
        store.file(request).expect("reservation");
        let expired = Instant::now()
            .checked_sub(Duration::from_millis(1))
            .expect("past deadline");
        let waiter = store
            .for_request(expired)
            .expect("expired view")
            .with_request_id("R:1a");
        let holder = store.with_request_id("S:holder");
        let held = holder.fixture_exclusive_lock().expect("sibling holder");
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            scope.spawn(move || {
                release_rx
                    .recv_timeout(Duration::from_secs(4))
                    .expect("late writer contends");
                drop(held);
            });
            super::WRITER_LOCK_WAIT_OVERRIDE.with(|bound| bound.set(Some(Duration::from_secs(2))));
            super::AFTER_WRITER_LOCK_CONTENTION.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    release_tx.send(()).expect("release after contention");
                }));
            });
            waiter
                .record_effect("R:1a", effect.clone())
                .expect("late completed effect");
            super::WRITER_LOCK_WAIT_OVERRIDE.with(|bound| bound.set(None));
        });
        assert_eq!(
            holder.request("R:1a").expect("durable effect").value()["effect"],
            effect
        );
    }

    /// # Panics
    /// Panics if post-reply admission renews an expired bound or inherits credit.
    /// ´test:unit:post-reply-publication-keeps-absolute-uncredited-admission´
    #[test]
    fn post_reply_publication_keeps_absolute_uncredited_admission() {
        use std::time::{Duration, Instant};
        let fixture = Fixture::new();
        let store = fixture.store().with_request_id("R:1a");
        let (server, _peer) = std::os::unix::net::UnixStream::pair().expect("pair");
        let credit = std::sync::Arc::new(crate::door::RequestWait::new(&server).expect("wait"));
        credit.credit(Duration::from_secs(30));
        let store = store.with_wait_credit(credit);
        let expired = Instant::now()
            .checked_sub(Duration::from_secs(1))
            .expect("past");
        let view = store.publication_view(expired).expect("publication view");
        assert!(
            view.wait_credit.is_none(),
            "post-reply admission inherits no credit"
        );
        // A never-held lock comes first: a dropped guard's descriptor can outlive it in a
        // child that a sibling test forked before exec, and an expired bound cannot wait.
        drop(
            view.write_lock("publication-released")
                .expect("uncontended acquisition remains first"),
        );
        let held = store.fixture_exclusive_lock().expect("holder");
        super::AFTER_WRITER_LOCK_CONTENTION.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || drop(held)));
        });
        let error = view
            .write_lock("publication-bound")
            .expect_err("expired bound stays expired");
        assert!(super::is_lock_contention(&error));
    }

    fn unpublished_fixture(store: &Store, nonce: &str) {
        let mut request = waiting("R", nonce, 3000, Mode::Allow).into_value();
        request["state"] = serde_json::Value::Null;
        request["effect"]["state"] = json!("completed");
        request["effect"]["reason"] = json!("door-complete");
        request["effect"]["exit_status"] = json!(0);
        request["effect"]["ref_check"] = json!("not-applicable");
        let request = RequestRecord::decode(request).expect("unpublished effect");
        assert!(request.publication_pending());
        store.file(request).expect("file effect");
    }

    fn recovery_outcome(store: &Store, nonce: &str, mode: &str, decision: &str) {
        let mut row = waiting("R", nonce, 3000, Mode::Allow).into_value();
        row["mode"] = json!(mode);
        row["class_setting"]["mode"] = json!(mode);
        row["loop_setting"]["mode"] = json!(mode);
        row["would_do"]["decision"] = json!(decision);
        row["state"] = serde_json::Value::Null;
        row["effect"]["state"] = json!("completed");
        row["effect"]["reason"] = json!("door-complete");
        row["effect"]["exit_status"] = json!(0);
        row["effect"]["ref_check"] = json!("not-applicable");
        if decision == "refuse" {
            row["effect"]["state"] = json!("refused");
            row["effect"]["reason"] = json!("door-rubric-refusal");
            row["effect"]["exit_status"] = json!(125);
            row["effect"]["ref_check"] = json!("not-reached");
        }
        crate::requests::judgement::initialize(&mut row);
        store
            .file(RequestRecord::decode(row).expect("outcome"))
            .expect("file outcome");
    }

    /// ´test:unit:publication-recovery-preserves-decided-enforce-outcomes´
    #[test]
    fn publication_recovery_preserves_decided_enforce_outcomes() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        for (nonce, mode, decision) in [
            ("1a", "enforce", "allow"),
            ("2b", "enforce", "refuse"),
            ("3c", "enforce", "undecided"),
            ("4d", "allow", "allow"),
        ] {
            recovery_outcome(&store, nonce, mode, decision);
        }
        store
            .recover_unpublished(Some("R"))
            .expect("recover outcomes");
        for (id, expected) in [
            ("R:1a", "observed"),
            ("R:2b", "observed"),
            ("R:3c", "waiting"),
            ("R:4d", "waiting"),
        ] {
            assert_eq!(
                store.request(id).expect("recovered").value()["state"],
                expected,
                "{id}"
            );
        }
    }

    /// ´test:unit:publication-status-probe-does-not-exclude-recovery´
    #[test]
    fn publication_status_probe_does_not_exclude_recovery() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        unpublished_fixture(&store, "1a");
        drop(store.publication_activity("R:1a").expect("create lease"));
        let _probe = store
            .try_publication_activity("R:1a", false)
            .expect("status probe")
            .expect("idle");
        store
            .recover_unpublished(Some("R"))
            .expect("recover while probe lives");
        assert_eq!(
            store.request("R:1a").expect("published").value()["state"],
            "waiting"
        );
    }

    /// ´test:unit:publication-recovery-isolates-malformed-activity´
    #[test]
    fn publication_recovery_isolates_malformed_activity() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        for nonce in ["1a", "2b"] {
            unpublished_fixture(&store, nonce);
        }
        drop(store.publication_activity("R:1a").expect("create lease"));
        fs::set_permissions(
            fixture.runs.join(".launch-R/door-publication-1a.lock"),
            fs::Permissions::from_mode(0o644),
        )
        .expect("malformed lease");
        let status = fixture
            .command(&["status", "alpha"], b"")
            .expect("status remains usable");
        let rows = status["unpublished_effects"].as_array().expect("rows");
        assert_eq!(rows.len(), 2);
        let bad = rows
            .iter()
            .find(|row| row["id"] == "R:1a")
            .expect("bad row");
        assert_eq!(bad["publication_status"], "recovery-refused");
        assert_eq!(bad["publication_refusal"]["request_id"], "R:1a");
        assert!(
            store.recover_unpublished(Some("R")).is_err(),
            "aggregate failure"
        );
        assert!(
            store
                .request("R:1a")
                .expect("bad retained")
                .publication_pending()
        );
        assert_eq!(
            store.request("R:2b").expect("good completed").value()["state"],
            "waiting"
        );
    }

    /// ´test:unit:retirement-recovers-last-decided-effect-without-restart´
    #[test]
    fn retirement_recovers_last_decided_effect_without_restart() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        recovery_outcome(&store, "1a", "enforce", "allow");
        let runs = File::open(&fixture.runs).expect("runs");
        assert!(
            store.retirement_guard("R", &runs, true).is_err(),
            "dry run unchanged"
        );
        assert!(
            store
                .request("R:1a")
                .expect("still unpublished")
                .publication_pending()
        );
        let live = store.publication_activity("R:1a").expect("live handler");
        assert!(
            store.retirement_guard("R", &runs, false).is_err(),
            "live work protected"
        );
        drop(live);
        drop(
            store
                .retirement_guard("R", &runs, false)
                .expect("real retirement recovers"),
        );
        assert_eq!(
            store.request("R:1a").expect("completed").value()["state"],
            "observed"
        );
    }

    /// ´test:unit:retirement-inspects-complete-selected-run-after-local-row-departs´
    #[test]
    fn retirement_inspects_complete_selected_run_after_local_row_departs() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        store.ensure_first_mode("fixture").expect("mode snapshot");
        store
            .file(fixture_request_with_mode(
                &store,
                "R",
                "1a",
                3000,
                Mode::Allow,
                "undecided",
            ))
            .expect("file local row");
        fixture
            .command(
                &["triage", "alpha", "R"],
                br#"[{"id":"R:1a","action":"mark","reason":"fixture"}]"#,
            )
            .expect("publish marked row through helper");
        let path = fixture.run_file("R");
        let mut local: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).expect("local run")).expect("JSON");
        local["requests"] = json!([]);
        fs::write(&path, serde_json::to_vec(&local).expect("empty run")).expect("empty local run");
        let runs = File::open(&fixture.runs).expect("runs");
        let refusal = super::channel::with_test_client(
            super::test_helper::binary(),
            &fixture.permission_registry,
            || store.retirement_guard("R", &runs, true),
        )
        .expect_err("last common row blocks retirement");
        assert_eq!(refusal.kind, "retire-requests-pending");
        assert!(refusal.detail.contains("R:1a"));
    }

    /// ´test:unit:retirement-projects-common-decision-for-row-missing-locally´
    #[test]
    fn retirement_projects_common_decision_for_row_missing_locally() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        store.ensure_first_mode("fixture").expect("mode snapshot");
        store
            .file(fixture_request_with_mode(
                &store,
                "R",
                "1a",
                3000,
                Mode::Allow,
                "undecided",
            ))
            .expect("file local row");
        fixture
            .command(
                &["triage", "alpha", "R"],
                br#"[{"id":"R:1a","action":"adjudicate","treatment":"allow","reason":"fixture"}]"#,
            )
            .expect("publish common decision");
        let path = fixture.run_file("R");
        let mut local: serde_json::Value =
            serde_json::from_slice(&fs::read(&path).expect("local run")).expect("JSON");
        local["requests"] = json!([]);
        fs::write(&path, serde_json::to_vec(&local).expect("empty run")).expect("empty local run");
        let runs = File::open(&fixture.runs).expect("runs");
        super::channel::with_test_client(
            super::test_helper::binary(),
            &fixture.permission_registry,
            || store.retirement_guard("R", &runs, true),
        )
        .expect("common decision clears missing local wait");
    }

    /// ´test:unit:publication-recovery-skips-live-and-completes-abandoned-effects´
    #[test]
    fn publication_recovery_skips_live_and_completes_abandoned_effects() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        unpublished_fixture(&store, "1a");
        let activity = store.publication_activity("R:1a").expect("live lease");
        let before = fs::read(fixture.runs.join(".launch-R/door-requests.json")).expect("before");
        let row = store.request("R:1a").expect("record");
        assert_eq!(
            store.unpublished_status(&row)["publication_status"],
            "running"
        );
        store
            .recover_unpublished(None)
            .expect("startup skips live work");
        assert_eq!(
            fs::read(fixture.runs.join(".launch-R/door-requests.json")).expect("unchanged"),
            before
        );
        drop(activity);
        assert_eq!(
            store.unpublished_status(&row)["publication_status"],
            "awaiting-recovery"
        );
        store
            .recover_unpublished(Some("R"))
            .expect("later completion");
        let waiting = store.request("R:1a").expect("waiting");
        assert_eq!(waiting.value()["state"], "waiting");
        assert_eq!(waiting.value()["effect"], row.value()["effect"]);
        let committed =
            fs::read(fixture.runs.join(".launch-R/door-requests.json")).expect("committed");
        store.recover_unpublished(None).expect("repeat startup");
        store
            .publish_waiting("R:1a")
            .expect("uncertain earlier success is harmless");
        assert_eq!(
            fs::read(fixture.runs.join(".launch-R/door-requests.json")).expect("repeat bytes"),
            committed
        );
        store
            .triage(
                "R",
                &[json!({"id":"R:1a","action":"adjudicate",
            "treatment":"allow","reason":"owner accepts recorded effect"})],
                "owner",
                "2",
            )
            .expect("owner can now finish adjudication");
        let labelled =
            fs::read(fixture.runs.join(".launch-R/door-requests.json")).expect("labelled");
        store
            .publish_waiting("R:1a")
            .expect("repeat retains owner label");
        assert_eq!(
            fs::read(fixture.runs.join(".launch-R/door-requests.json")).expect("label unchanged"),
            labelled
        );
        let runs = File::open(&fixture.runs).expect("runs");
        let _retirement = store
            .retirement_guard("R", &runs, true)
            .expect("retirement unblocked");
    }

    /// ´test:unit:publication-recovery-preserves-pending-and-failed-commits´
    #[test]
    fn publication_recovery_preserves_pending_and_failed_commits() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        unpublished_fixture(&store, "1a");
        let mut pending = waiting("R", "2b", 3000, Mode::Allow).into_value();
        pending["state"] = serde_json::Value::Null;
        pending["effect"]["state"] = json!("pending");
        store
            .file(RequestRecord::decode(pending).expect("pending intent"))
            .expect("file intent");
        let pending = store.request("R:2b").expect("intent");
        let failure = with_shape_write_failure(|| store.recover_unpublished(None));
        assert!(failure.is_err(), "failed publication remains recoverable");
        assert!(
            store
                .request("R:1a")
                .expect("retained")
                .publication_pending()
        );
        store
            .recover_unpublished(Some("R"))
            .expect("retry after failure");
        assert_eq!(
            store.request("R:1a").expect("completed").value()["state"],
            "waiting"
        );
        assert_eq!(
            store.request("R:2b").expect("still pending").value(),
            pending.value()
        );
    }

    /// ´test:unit:publication-recovery-commits-through-the-provisioned-owner´
    #[test]
    fn publication_recovery_commits_through_the_provisioned_owner() {
        if !super::publication_tests::in_namespace() {
            return;
        }
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = super::publication_tests::provision(&fixture);
        store
            .file(waiting("S", "aa", 3000, Mode::Allow))
            .expect("seed");
        fixture
            .command(
                &["triage", "alpha", "S"],
                br#"[{"id":"S:aa","action":"mark","reason":"bind real owner"}]"#,
            )
            .expect("bind helper");
        assert!(store.channel_bound().expect("bound owner"));
        unpublished_fixture(&store, "1a");
        store
            .recover_unpublished(Some("R"))
            .expect("owner completion");
        assert_eq!(
            store
                .request("R:1a")
                .expect("owner-projected record")
                .value()["state"],
            "waiting"
        );
        let journal = fixture
            .permission_registry
            .parent()
            .expect("fixture root")
            .join("permission-state/escalations.jsonl");
        let before = fs::read(&journal).expect("owner journal");
        store
            .recover_unpublished(None)
            .expect("idempotent owner completion");
        store
            .publish_waiting("R:1a")
            .expect("idempotent publication");
        assert_eq!(fs::read(&journal).expect("same journal"), before);
    }

    /// ´test:unit:publication-activity-unwind-releases-and-custody-refuses´
    #[test]
    fn publication_activity_unwind_releases_and_custody_refuses() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        unpublished_fixture(&store, "1a");
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _lease = store.publication_activity("R:1a").expect("activity");
            assert!(
                store
                    .try_publication_activity("R:1a", false)
                    .expect("contender")
                    .is_none()
            );
            panic!("handler unwinds");
        }));
        assert!(result.is_err());
        let row = store.request("R:1a").expect("record");
        assert_eq!(
            store.unpublished_status(&row)["publication_status"],
            "awaiting-recovery"
        );
        let path = fixture.runs.join(".launch-R/door-publication-1a.lock");
        assert_eq!(fs::read(&path).expect("empty lease"), [] as [u8; 0]);
        assert_eq!(
            fs::metadata(&path)
                .expect("private lease")
                .permissions()
                .mode()
                & 0o7777,
            0o600
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("widen lease");
        assert!(
            store.recover_unpublished(None).is_err(),
            "unsafe lease refuses recovery"
        );
        assert!(
            store
                .request("R:1a")
                .expect("retained")
                .publication_pending()
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("restore lease");
        store
            .recover_unpublished(None)
            .expect("retry corrected custody");
        assert_eq!(
            store.request("R:1a").expect("completed").value()["state"],
            "waiting"
        );
    }

    /// ´test:unit:publication-admission-retains-request-budget-and-generous-floor´
    #[test]
    fn publication_admission_retains_request_budget_and_generous_floor() {
        use std::time::{Duration, Instant};
        let fixture = Fixture::new();
        let store = fixture.store();
        let now = Instant::now();
        assert_eq!(
            store.publication_deadline(now),
            now + Duration::from_secs(300)
        );
        let deadline = now + Duration::from_secs(900);
        let store = store.for_request(deadline).expect("request view");
        let (server, _peer) = std::os::unix::net::UnixStream::pair().expect("pair");
        let credit = std::sync::Arc::new(crate::door::RequestWait::new(&server).expect("credit"));
        let maximum = credit.maximum_credit();
        let store = store.with_wait_credit(credit);
        assert_eq!(store.publication_deadline(now), deadline + maximum);
        let view = store
            .publication_view(store.publication_deadline(now))
            .expect("view");
        assert!(view.wait_credit.is_none());
        assert!(view.strict_writer_deadline);
    }

    /// # Panics
    /// Panics if an allow-mode agent's opposing advice creates a mode correction.
    /// ´test:unit:allow-agent-advice-keeps-owner-label-authority´
    #[test]
    fn allow_agent_advice_keeps_owner_label_authority() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        store.ensure_first_mode("fixture").expect("mode");
        let before = store.effective_mode("fixture").expect("before");
        let request = fixture_request_with_mode(&store, "R", "1a", 3000, Mode::Allow, "undecided");
        assert_eq!(request.value()["mode"], "allow");
        store.file(request).expect("file");
        let mut advice = crate::door::agent::RunnerOutcome::referral(
            "verdict",
            "fixture refusal",
            std::time::Instant::now(),
        );
        advice.verdict = "refuse".into();
        advice.scope = "loop".into();
        store
            .record_agent("R:1a", &advice, None, None, None)
            .expect("advice");
        assert!(store.request("R:1a").expect("unlabelled").value()["label"].is_null());
        store.triage("R", &[json!({"id":"R:1a","action":"adjudicate","treatment":"allow","reason":"owner decision"})], "owner", "2").expect("opposing owner label");
        let request = store.request("R:1a").expect("labelled");
        assert_eq!(request.value()["label"]["would_do"]["decision"], "refuse");
        assert!(
            !super::correction_pending(&request, &store.read_modes().expect("ledger"))
                .expect("correction")
        );
        assert_eq!(store.effective_mode("fixture").expect("after"), before);
        // Owner-label learning itself is pinned by learned_rubric_keeps_retired_conflicts_and_citations.
    }

    /// ´test:unit:rewrite-upgrades-helper-copies-and-resumes-after-custody-publication´
    #[test]
    fn rewrite_upgrades_helper_copies_and_resumes_after_custody_publication() {
        rewrite_helper_resume(false);
    }

    /// ´test:unit:rewrite-resume-refreshes-changed-helper-preimage´
    #[test]
    fn rewrite_resume_refreshes_changed_helper_preimage() {
        rewrite_helper_resume(true);
    }

    fn older_door_record(record: &mut serde_json::Value) {
        record["schema"] = json!(4);
        record
            .as_object_mut()
            .expect("record")
            .remove("agent_observations");
    }

    fn rewrite_helper_fixture() -> (Fixture, Vec<u8>, PathBuf, String) {
        use serde_json::Value;
        use std::fmt::Write as _;
        let fixture = Fixture::new();
        let store = fixture.store();
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("file");
        fixture
            .command(
                &["triage", "alpha", "R"],
                br#"[{"id":"R:1a","action":"mark","reason":"fixture"}]"#,
            )
            .expect("publish helper copy");
        let path = fixture.run_file("R");
        let mut custody: Value =
            serde_json::from_slice(&fs::read(&path).expect("custody")).expect("JSON");
        older_door_record(&mut custody["requests"][0]);
        let before = serde_json::to_vec(&custody).expect("old custody");
        fs::write(&path, &before).expect("downgrade fixture");
        let journal = fixture
            .permission_registry
            .parent()
            .expect("root")
            .join("permission-state/escalations.jsonl");
        let mut old_journal = String::new();
        for line in fs::read_to_string(&journal).expect("journal").lines() {
            let mut value: Value = serde_json::from_str(line).expect("journal JSON");
            if let Some(rows) = value["collection"]["requests"].as_array_mut() {
                for row in rows {
                    older_door_record(&mut row["body"]["record"]);
                }
            }
            writeln!(old_journal, "{value}").expect("fixture line");
        }
        fs::write(&journal, &old_journal).expect("old helper copy");
        assert_eq!(
            fixture
                .command(&["list", "alpha"], b"")
                .expect_err("strict helper reader")
                .kind,
            "requests-rewrite-required"
        );
        (fixture, before, journal, old_journal)
    }

    /// ´test:unit:rewrite-refuses-helper-input-before-publication´
    #[test]
    fn rewrite_refuses_helper_input_before_publication() {
        let (fixture, before, journal, old_journal) = rewrite_helper_fixture();
        let store = fixture.store();
        let preview = store.rewrite(None).expect("older preview");
        let bytes = store
            .rewrite_channel_input(&preview["plan"]["channel"], u64::MAX)
            .expect("commit bytes")
            .len() as u64;
        let cap = bytes - 1;
        for expected in [None, preview["preview_sha256"].as_str(), Some("wrong")] {
            let error = store
                .rewrite_with_channel_cap(expected, cap)
                .expect_err("helper input cap precedes publication and digest");
            assert_eq!(error.kind, "requests-rewrite-refusal");
            assert_eq!(
                error.detail,
                format!(
                    "collection=alpha selected=1 commit input bytes={bytes} exceeds cap={cap}; this atomic rewrite cannot fit the helper-stage envelope; do not retry its pieces as an equivalent; no row changed"
                )
            );
            assert_eq!(fs::read(fixture.run_file("R")).expect("custody"), before);
            assert_eq!(fs::read_to_string(&journal).expect("helper"), old_journal);
            assert!(
                super::read_leaf(
                    &store.state,
                    "door-rewrite.json",
                    store.owner,
                    super::rewrite::PLAN_LIMIT,
                )
                .expect("journal absence")
                .is_none()
            );
        }
        let accepted = store
            .rewrite_with_channel_cap(None, bytes)
            .expect("input at the inclusive cap");
        store
            .rewrite_with_channel_cap(accepted["preview_sha256"].as_str(), bytes)
            .expect("convert at the cap");
        assert_eq!(store.rewrite(None).expect("repeat")["changed"], 0);
        fixture
            .command(&["list", "alpha"], b"")
            .expect("helper converted");
    }

    /// ´test:unit:rewrite-pending-helper-cap-retains-all-images´
    #[test]
    fn rewrite_pending_helper_cap_retains_all_images() {
        let (fixture, _before, helper, old_helper) = rewrite_helper_fixture();
        let store = fixture.store();
        let preview = store.rewrite(None).expect("original preview");
        let bytes = store
            .rewrite_channel_input(&preview["plan"]["channel"], u64::MAX)
            .expect("commit input")
            .len() as u64;
        let cap = bytes - 1;
        let pending = serde_json::to_vec(&json!({"schema":1,"phase":"pending",
            "digest":preview["preview_sha256"],"plan":preview["plan"]}))
        .expect("journal");
        super::replace_leaf(
            &store.state,
            "door-rewrite.json",
            &pending,
            store.owner,
            super::rewrite::PLAN_LIMIT,
        )
        .expect("pending journal");
        let custody = serde_json::to_vec(&preview["plan"]["files"][0]["after"])
            .expect("already published target");
        fs::write(fixture.run_file("R"), &custody).expect("partial conversion");
        for expected in [None, preview["preview_sha256"].as_str(), Some("wrong")] {
            let error = store
                .rewrite_with_channel_cap(expected, cap)
                .expect_err("pending helper cap precedes every write");
            assert_eq!(error.status, 2);
            assert_eq!(error.kind, "requests-rewrite-refusal");
            assert_eq!(
                error.detail,
                format!(
                    "collection=alpha selected=1 commit input bytes={bytes} exceeds cap={cap}; this atomic rewrite cannot fit the helper-stage envelope; do not retry its pieces as an equivalent; no row changed"
                )
            );
            assert_eq!(fs::read(fixture.run_file("R")).expect("custody"), custody);
            assert_eq!(fs::read_to_string(&helper).expect("helper"), old_helper);
            assert_eq!(
                super::read_leaf(
                    &store.state,
                    "door-rewrite.json",
                    store.owner,
                    super::rewrite::PLAN_LIMIT
                )
                .expect("journal")
                .expect("still pending"),
                pending
            );
        }
        store
            .rewrite_with_channel_cap(preview["preview_sha256"].as_str(), bytes)
            .expect("resume at inclusive cap");
        assert_eq!(store.rewrite(None).expect("repeat")["changed"], 0);
        fixture
            .command(&["list", "alpha"], b"")
            .expect("helper converted");
    }

    fn rewrite_helper_resume(helper_arrival: bool) {
        let (fixture, before, journal, old_journal) = rewrite_helper_fixture();
        let store = fixture.store();
        let path = fixture.run_file("R");
        let preview = store.rewrite(None).expect("complete preview");
        assert_eq!(preview["changed"], 2);
        assert_eq!(preview["plan"]["files"][0]["changed"], true);
        assert_eq!(preview["plan"]["channel"]["changed"], 1);
        assert_eq!(fs::read(&path).expect("preview custody"), before);
        assert_eq!(
            fs::read_to_string(&journal).expect("preview helper"),
            old_journal
        );
        assert_eq!(
            store.rewrite(Some("wrong")).expect_err("wrong digest").kind,
            "requests-rewrite-digest"
        );
        assert_eq!(
            fs::read_to_string(&journal).expect("refused helper"),
            old_journal
        );
        let pending = json!({"schema":1,"phase":"pending","digest":preview["preview_sha256"],"plan":preview["plan"]});
        super::replace_leaf(
            &store.state,
            "door-rewrite.json",
            &serde_json::to_vec(&pending).expect("pending"),
            store.owner,
            super::rewrite::PLAN_LIMIT,
        )
        .expect("pending journal");
        fs::write(
            &path,
            serde_json::to_vec(&preview["plan"]["files"][0]["after"]).expect("published custody"),
        )
        .expect("partial publication");
        let resumed = if helper_arrival {
            refresh_helper_preview(&store, &journal, &old_journal, &path, &preview)
        } else {
            preview
        };
        store
            .rewrite(resumed["preview_sha256"].as_str())
            .expect("resume helper publication");
        let row = store.request("R:1a").expect("read converted");
        assert_eq!(row.value()["schema"], 6);
        assert_eq!(row.value()["state"], "marked");
        assert!(row.value()["agent_observations"].is_null());
        fixture
            .command(&["list", "alpha"], b"")
            .expect("converted helper reader");
        let after = fs::read(&journal).expect("converted helper bytes");
        let repeat = store.rewrite(None).expect("repeat");
        assert_eq!(repeat["changed"], 0);
        store
            .rewrite(repeat["preview_sha256"].as_str())
            .expect("no-op");
        assert_eq!(fs::read(&journal).expect("no-op helper"), after);
    }

    /// ´test:unit:rewrite-resumes-after-helper-publication-with-original-plan´
    #[test]
    fn rewrite_resumes_after_helper_publication_with_original_plan() {
        let (fixture, _before, _journal, _old_journal) = rewrite_helper_fixture();
        let store = fixture.store();
        let preview = store.rewrite(None).expect("complete preview");
        let pending = json!({"schema":1,"phase":"pending","digest":preview["preview_sha256"],"plan":preview["plan"]});
        super::replace_leaf(
            &store.state,
            "door-rewrite.json",
            &serde_json::to_vec(&pending).expect("pending"),
            store.owner,
            super::rewrite::PLAN_LIMIT,
        )
        .expect("pending journal");
        let channel = &preview["plan"]["channel"];
        let input = store
            .rewrite_channel_input(channel, request_core::OWNER_INPUT_CAP)
            .expect("bulk input");
        store
            .rewrite_channel_apply(channel, input)
            .expect("helper half published");
        let resumed = store.rewrite(None).expect("resume preview");
        assert_eq!(resumed["preview_sha256"], preview["preview_sha256"]);
        store
            .rewrite(preview["preview_sha256"].as_str())
            .expect("resume with original approval");
    }

    fn refresh_helper_preview(
        store: &Store,
        journal: &Path,
        old_journal: &str,
        path: &Path,
        preview: &serde_json::Value,
    ) -> serde_json::Value {
        use serde_json::Value;
        use std::fmt::Write as _;
        let mut entries: Vec<Value> = old_journal
            .lines()
            .map(|line| serde_json::from_str(line).expect("journal row"))
            .collect();
        let collection = &mut entries.last_mut().expect("last snapshot")["collection"];
        let changed_filed_ns = collection["requests"][0]["filed_ns"]
            .as_u64()
            .expect("filing instant")
            + 1;
        collection["requests"][0]["filed_ns"] = json!(changed_filed_ns);
        collection["revision"] = json!(collection["revision"].as_u64().expect("revision") + 1);
        let mut arrived = String::new();
        for row in entries {
            writeln!(arrived, "{row}").expect("fixture journal row");
        }
        fs::write(journal, &arrived).expect("selected row changed after custody publication");
        let custody_before_retry = fs::read(path).expect("partial custody");
        assert_eq!(
            store
                .rewrite(preview["preview_sha256"].as_str())
                .expect_err("stale helper-inclusive digest")
                .kind,
            "requests-rewrite-digest"
        );
        assert_eq!(
            fs::read(path).expect("refused custody"),
            custody_before_retry
        );
        assert_eq!(
            fs::read_to_string(journal).expect("refused helper"),
            arrived
        );
        let resumed = store.rewrite(None).expect("renewed preview");
        assert_ne!(resumed["preview_sha256"], preview["preview_sha256"]);
        assert_eq!(resumed["plan"]["files"], preview["plan"]["files"]);
        assert_eq!(
            resumed["plan"]["channel"]["after"][0]["filed_ns"],
            changed_filed_ns
        );
        resumed
    }

    /// ´test:unit:agent-merge-preserves-effect-and-supervisory-label´
    #[test]
    fn agent_merge_preserves_effect_and_supervisory_label() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let request = waiting("R", "1a", 3000, Mode::Audit);
        let mut effect = request.value()["effect"].clone();
        effect["state"] = json!("completed");
        effect["reason"] = json!("door-complete");
        effect["exit_status"] = json!(0);
        effect["ref_check"] = json!("not-applicable");
        store.file(request).expect("intent");
        let mut result = crate::door::agent::RunnerOutcome::referral(
            "timeout",
            "deadline",
            std::time::Instant::now(),
        );
        result.observations = json!({"children_reaped":true,"agent_calls":1});
        std::thread::scope(|scope| {
            let judgement =
                scope.spawn(|| store.record_agent("R:1a", &result, None, Some("configured"), None));
            let completion = scope.spawn(|| store.record_effect("R:1a", effect.clone()));
            let supervision = scope.spawn(|| store.triage("R", &[json!({"id":"R:1a","action":"adjudicate","treatment":"allow","reason":"supervisory answer"})], "superloop", "2"));
            judgement
                .join()
                .expect("judgement thread")
                .expect("judgement");
            completion.join().expect("effect thread").expect("effect");
            supervision
                .join()
                .expect("supervision thread")
                .expect("supervision");
        });
        let record = store.list_run("R").expect("merged").remove(0).into_value();
        assert_eq!(record["effect"], effect);
        assert_eq!(record["label"]["treatment"], "allow");
        assert_eq!(record["label"]["would_do"]["decision"], "refer");
        assert_eq!(record["decision_tier"], "superloop");
        assert_eq!(record["would_do_source"], "agent");
        assert_eq!(record["agent_status"], "timeout");
        assert_eq!(record["agent_observations"], result.observations);
    }

    /// ´test:unit:learned-rubric-keeps-retired-conflicts-and-citations´
    #[test]
    fn learned_rubric_keeps_retired_conflicts_and_citations() {
        let fixture = Fixture::new();
        let store = fixture.store();
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("first request");
        assert_eq!(
            store
                .learned_judgement("git", "git-upload", "git:upload")
                .expect("miss")
                .0["decision"],
            "undecided"
        );
        store.triage("R", &[json!({"id":"R:1a","action":"adjudicate","treatment":"allow","reason":"read-only"})], "superloop", "2").expect("label");
        let (decision, evidence, _) = store
            .learned_judgement("git", "git-upload", "git:upload")
            .expect("hit");
        assert_eq!(decision["decision"], "allow");
        assert_eq!(evidence["request_ids"], json!(["R:1a"]));
        store
            .file(waiting("S", "2b", 3001, Mode::Audit))
            .expect("second uid");
        store.triage("S", &[json!({"id":"S:2b","action":"adjudicate","treatment":"refuse","reason":"conflicting evidence"})], "superloop", "3").expect("correction");
        fs::rename(
            fixture.runs.join(".launch-S"),
            fixture.runs.join(".retired-S-custody"),
        )
        .expect("retained custody");
        let (decision, evidence, history) = store
            .learned_judgement("git", "git-upload", "git:upload")
            .expect("retired conflict");
        assert_eq!(decision["decision"], "undecided");
        assert!(evidence.is_null());
        assert_eq!(history.as_array().expect("history").len(), 2);
        fs::write(
            fixture.runs.join(".retired-S-custody").join(RUN_FILE),
            b"broken retired JSON",
        )
        .expect("damaged archive");
        assert_eq!(
            store
                .learned_judgement("git", "git-upload", "git:upload")
                .expect("index independent of archive")
                .0["decision"],
            "undecided"
        );
        let mut index = store.read_learned().expect("index");
        for sequence in 0..16_400 {
            let mut row = waiting("R", "1a", 3000, Mode::Audit).into_value();
            row["id"] = json!(format!("R:{sequence}"));
            row["filed_at"] = json!(sequence.to_string());
            Store::index_judgement(&mut index, &row, None);
        }
        store.write_learned(&index).expect("bounded index");
        let (_, _, history) = store
            .learned_judgement("git", "git-upload", "git:upload")
            .expect("busy shape remains a miss");
        assert_eq!(history.as_array().expect("slice").len(), 8);
        assert_eq!(history[0]["id"], "R:16399");
        assert!(history.to_string().len() < 32_768);
        fs::write(
            fixture
                .home
                .join(".config/loops/alpha")
                .join(super::LEARNED_FILE),
            b"bad JSON",
        )
        .expect("bad index");
        assert!(
            store
                .learned_judgement("git", "git-upload", "git:upload")
                .is_err()
        );
        store
            .file(waiting("R", "3c", 3000, Mode::Audit))
            .expect("lookup failure does not prevent filing");
        let malformed = json!({"schema":1,"groups":{"[\"git\",\"git-upload\",\"git:upload\"]":{"allow":1,"refuse":0,"history":[],"citations":null}}});
        store
            .write_learned(&malformed)
            .expect("malformed index fixture");
        assert_eq!(
            store
                .learned_judgement("git", "git-upload", "git:upload")
                .expect_err("malformed citation is a lookup miss")
                .kind,
            "requests-learned-index"
        );
        store
            .file(waiting("R", "4d", 3000, Mode::Audit))
            .expect("malformed index does not prevent filing");
        store
            .write_learned(&json!({"oversized":"x".repeat(super::MAX_LEARNED_BYTES)}))
            .expect("oversized index becomes unavailable");
        assert!(
            store
                .learned_judgement("git", "git-upload", "git:upload")
                .is_err()
        );
    }

    /// ´test:unit:learned-index-status-and-rebuild-retain-retired-labels´
    #[test]
    fn learned_index_status_and_rebuild_retain_retired_labels() {
        let fixture = Fixture::new();
        fixture.configure_door();
        let store = fixture.store();
        assert_eq!(
            fixture.command(&["status", "alpha"], b"").expect("status")["learned_index"]["state"],
            "absent"
        );
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("request");
        store.triage("R", &[json!({"id":"R:1a","action":"adjudicate","treatment":"refuse","reason":"retained refusal"})], "superloop", "2").expect("label");
        let retained = fs::read(fixture.run_file("R")).expect("retained bytes");
        fs::rename(
            fixture.runs.join(".launch-R"),
            fixture.runs.join(".retired-R-custody"),
        )
        .expect("retire all recorded runs");
        let index = fixture
            .home
            .join(".config/loops/alpha")
            .join(super::LEARNED_FILE);
        fs::remove_file(&index).expect("missing index");
        store
            .file(waiting("S", "2b", 3001, Mode::Audit))
            .expect("filing remains available");
        assert_eq!(
            fixture.command(&["status", "alpha"], b"").expect("status")["learned_index"]["state"],
            "current"
        );
        assert_eq!(
            store
                .learned_judgement("git", "git-upload", "git:upload")
                .expect("retired label restored by filing")
                .0["decision"],
            "refuse"
        );
        assert_eq!(
            fixture
                .command(&["rebuild-index", "alpha"], b"")
                .expect("rebuild")["state"],
            "current"
        );
        assert_eq!(
            store
                .learned_judgement("git", "git-upload", "git:upload")
                .expect("retired label")
                .0["decision"],
            "refuse"
        );
        store.triage("S", &[json!({"id":"S:2b","action":"adjudicate","treatment":"allow","reason":"conflicting label"})], "superloop", "3").expect("label");
        fs::write(&index, b"broken JSON").expect("damage index");
        assert_eq!(
            fixture.command(&["status", "alpha"], b"").expect("status")["learned_index"]["state"],
            "invalid"
        );
        fixture
            .command(&["rebuild-index", "alpha"], b"")
            .expect("repair damaged index");
        assert_eq!(
            store
                .learned_judgement("git", "git-upload", "git:upload")
                .expect("retired conflict")
                .0["decision"],
            "undecided"
        );
        assert_eq!(
            fs::read(fixture.runs.join(".retired-R-custody").join(RUN_FILE))
                .expect("unchanged custody"),
            retained
        );
        fs::write(
            fixture.runs.join(".retired-R-custody").join(RUN_FILE),
            b"broken custody",
        )
        .expect("invalid archive");
        assert!(fixture.command(&["rebuild-index", "alpha"], b"").is_err());
        assert_eq!(store.learned_status()["state"], "unavailable");
        fs::write(
            fixture.runs.join(".retired-R-custody").join(RUN_FILE),
            retained,
        )
        .expect("repair archive");
        assert_eq!(
            fixture
                .command(&["rebuild-index", "alpha"], b"")
                .expect("retry rebuild")["state"],
            "current"
        );
    }

    /// ´test:unit:fixture-rebuild-projection-cost´
    #[test]
    #[ignore = "measurement fixture for the owner projection"]
    fn fixture_rebuild_projection_cost() {
        use sha2::Digest as _;
        use std::io::Write;
        let fixture = Fixture::new();
        fixture.configure_door();
        let store = fixture.store();
        let rows = (0..1024)
            .map(|number| waiting("R", &format!("{number:04x}"), 3000, Mode::Audit))
            .collect::<Vec<_>>();
        store
            .fixture_replace_run_bytes("R", &super::encode_run("R", 1, &rows).expect("custody"))
            .expect("fixture custody");
        let document = json!([{"id":"R:0000","action":"mark","reason":"measurement"}]);
        fixture
            .command(
                &["triage", "alpha", "R"],
                &serde_json::to_vec(&document).expect("decision"),
            )
            .expect("bind common collection");
        assert_eq!(
            store
                .channel_read()
                .expect("collection")
                .expect("bound")
                .requests
                .len(),
            1024
        );
        let rebuilt = fixture
            .command(&["rebuild-index", "alpha"], b"")
            .expect("rebuild");
        let bytes = serde_json::to_vec(&store.read_learned().expect("index")).expect("index JSON");
        std::io::stderr()
            .write_all(
                format!(
                    "REBUILD_MEASURE rows=1024 wall_ms={} index_sha256={:?}\n",
                    rebuilt["wall_ms"],
                    sha2::Sha256::digest(&bytes)
                )
                .as_bytes(),
            )
            .expect("measurement output");
        fixture
            .command(&["rebuild-index", "alpha"], b"")
            .expect("repeat rebuild");
        assert_eq!(
            fs::read(fixture.home.join(".config/loops/alpha/door-learned.json"))
                .expect("published index"),
            bytes,
            "unchanged custody gives byte-identical index"
        );
    }

    /// ´test:unit:rebuild-and-rewrite-accept-retirement-mixed-root´
    #[test]
    #[allow(clippy::too_many_lines)]
    fn rebuild_and_rewrite_accept_retirement_mixed_root() {
        use serde_json::Value;
        use std::os::unix::fs::{FileTypeExt as _, MetadataExt as _};
        use std::os::unix::net::UnixListener;

        let fixture = Fixture::new();
        fixture.configure_door();
        let store = fixture.store();
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("request");
        store.triage("R", &[json!({"id":"R:1a","action":"adjudicate","treatment":"refuse","reason":"retired refusal"})], "superloop", "2").expect("label");
        store
            .file(waiting("S", "2b", 3001, Mode::Audit))
            .expect("second worker request");
        store.triage("S", &[json!({"id":"S:2b","action":"adjudicate","treatment":"refuse","reason":"live refusal"})], "superloop", "3").expect("second label");
        let driver = fixture.runs.join("R");
        fs::create_dir(&driver).expect("driver");
        fs::set_permissions(&driver, fs::Permissions::from_mode(0o755)).expect("driver mode");
        let worker_home = fixture.home.join("worker-R");
        fs::create_dir(&worker_home).expect("worker home");
        fs::write(driver.join("evidence"), b"driver evidence").expect("driver evidence");
        fs::write(worker_home.join("evidence"), b"home evidence").expect("home evidence");
        let identity = crate::plan::protected_identity_dir(&driver).expect("identity path");
        let observed = fixture.runs.join(".observed-R.txt");
        fs::write(&observed, b"observed host").expect("observed file");
        let mut sources = vec![
            (driver.clone(), 0),
            (worker_home.clone(), 1),
            (identity, 2),
            (observed, 3),
        ];
        for (path, index) in [
            (
                crate::container_helper::socket_path(&driver).expect("helper path"),
                4,
            ),
            (
                crate::container_helper::control_socket_path(&driver).expect("control path"),
                5,
            ),
        ] {
            let slot = crate::SocketSlot::pinned(&path, nix::unistd::Uid::effective().as_raw())
                .expect("socket slot");
            drop(UnixListener::bind(slot.address()).expect("ended helper socket"));
            assert!(
                fs::symlink_metadata(&path)
                    .expect("socket metadata")
                    .file_type()
                    .is_socket()
            );
            sources.push((path, index));
        }
        for attempt in 1..=4 {
            let path =
                crate::plan::protected_identifier_path(&driver, attempt).expect("identifier path");
            fs::write(&path, format!("container-{attempt}")).expect("identifier file");
            sources.push((path, attempt + 5));
        }
        let held: std::os::fd::OwnedFd = fs::File::open(&fixture.runs).expect("runs root").into();
        let initial = json!({"schema":1,"command":"launch","dry_run":false,"observe":false,"enforcing":true,"observed":null,"home":worker_home,"driver_dir":driver,"round_dir":driver.join("first-dispatch"),"preparation":"ready","credential_publication":{"source_inode":42,"published_unix_ns":100},"driver_report":"driver","settlement":{},"evidence":"driver directory outside home","wall_seconds":1.0});
        crate::launch::report::publish(&held, "R", None, &initial).expect("initial report");
        let resumed = json!({"schema":1,"command":"launch","dry_run":false,"round":"review","round_dir":driver.join("review"),"budget_seconds":3600,"letter":"letter.md","letter_reconciliation":[],"thread_id":"thread","credential_publication":{"source_inode":42,"published_unix_ns":100},"driver_report":"driver","settlement":{},"wall_seconds":2.0});
        crate::launch::report::publish(&held, "R", Some("review"), &resumed)
            .expect("resumed report");
        for (step, index) in [(None, 21), (Some("review"), 22)] {
            sources.push((
                fixture
                    .runs
                    .join(crate::launch::report::name("R", step).expect("report name")),
                index,
            ));
        }
        let snapshots: Vec<_> = sources
            .iter()
            .map(|(path, index)| {
                let metadata = fs::symlink_metadata(path).expect("source metadata");
                let bytes = metadata
                    .is_file()
                    .then(|| fs::read(path).expect("source bytes"));
                (path.clone(), *index, metadata, bytes)
            })
            .collect();
        let record = json!({"schema":1,"phase":"started","loop":"alpha","run":"R","worker_uid":3000,"imports":[],"harvest_agreement":null,"collection":null,"rounds":[{"step":"dispatch"},{"step":"review"}],"plan":{"home":worker_home,"driver_dir":driver,"runtime_argv":["/usr/bin/podman"]},"launcher_pid":321,"launcher_start":88,"helper_pid":322,"helper_start":89,"helper_parent_pid":325,"helper_parent_start":92,"driver_entry_pid":323,"driver_entry_start":90,"observer_pid":324,"observer_start":91,"observer_state":"running"});
        crate::launch::publish_reservation(
            &crate::launch::reservation_path(&fixture.runs, "R"),
            &record,
        )
        .expect("reservation");
        let retired = crate::launch::retire::retire_record_with(
            &fixture.runs,
            "R",
            &worker_home,
            &record,
            false,
            |_, _| crate::container_helper::ProcessPresence::Absent,
            || Ok(true),
        )
        .expect("production retirement");
        let paths = retired["journal"]["planned_paths"]
            .as_array()
            .expect("paths");
        let target = |source: &Path| {
            PathBuf::from(
                paths
                    .iter()
                    .find(|pair| pair["source"] == json!(source))
                    .expect("retired source")["target"]
                    .as_str()
                    .expect("target"),
            )
        };
        let custody = target(&fixture.runs.join(".launch-R"));
        let retired_driver = target(&driver);
        assert_eq!(paths.len(), snapshots.len());
        let check_artifacts = || {
            for (source, index, before, bytes) in &snapshots {
                let destination = target(source);
                assert_eq!(
                    destination,
                    source.parent().expect("parent").join(format!(
                        ".retired-R-{index}-{}-{}",
                        before.dev(),
                        before.ino()
                    ))
                );
                assert!(!source.exists(), "source moved: {}", source.display());
                let after = fs::symlink_metadata(&destination).expect("retired metadata");
                assert_eq!(after.file_type(), before.file_type());
                assert_eq!(
                    (after.dev(), after.ino(), after.mode(), after.uid()),
                    (before.dev(), before.ino(), before.mode(), before.uid())
                );
                if let Some(bytes) = bytes {
                    assert_eq!(&fs::read(&destination).expect("retired bytes"), bytes);
                }
            }
            assert_eq!(
                fs::read(target(&driver).join("evidence")).expect("driver retained"),
                b"driver evidence"
            );
            assert_eq!(
                fs::read(target(&worker_home).join("evidence")).expect("home retained"),
                b"home evidence"
            );
        };
        check_artifacts();
        let check_index = || {
            let index = store.read_learned().expect("complete index");
            let groups = index["groups"].as_object().expect("groups");
            assert_eq!(groups.len(), 1);
            let group = groups.values().next().expect("shape");
            assert_eq!(group["allow"], 0);
            assert_eq!(group["refuse"], 2);
            let mut ids: Vec<_> = group["citations"]
                .as_array()
                .expect("citations")
                .iter()
                .map(|id| id.as_str().expect("id"))
                .collect();
            ids.sort_unstable();
            assert_eq!(ids, ["R:1a", "S:2b"]);
        };
        let archive = PathBuf::from(retired["record"].as_str().expect("archive"));
        assert!(
            archive
                .file_name()
                .expect("name")
                .to_string_lossy()
                .starts_with(".retired-R-20-")
        );
        assert!(fs::metadata(&archive).expect("archive metadata").is_file());
        assert_eq!(
            fs::metadata(&archive).expect("archive mode").mode() & 0o7777,
            0o600
        );
        assert_eq!(
            fs::metadata(&custody).expect("custody mode").mode() & 0o7777,
            0o700
        );
        assert_eq!(
            fs::metadata(&retired_driver).expect("driver mode").mode() & 0o7777,
            0o755
        );
        let archive_bytes = fs::read(&archive).expect("archive bytes");
        let request_path = custody.join(RUN_FILE);
        let retained = fs::read(&request_path).expect("retained");
        assert_eq!(
            fixture
                .command(&["rebuild-index", "alpha"], b"")
                .expect("rebuild")["state"],
            "current"
        );
        check_artifacts();
        check_index();
        assert_eq!(
            fs::read(&request_path).expect("unchanged custody"),
            retained
        );
        assert_eq!(
            store
                .learned_judgement("git", "git-upload", "git:upload")
                .expect("retired label")
                .0["decision"],
            "refuse"
        );
        let mut historical: Value = serde_json::from_slice(&retained).expect("record");
        for row in historical["requests"].as_array_mut().expect("rows") {
            for key in crate::requests::judgement::KEYS {
                row.as_object_mut().expect("row").remove(key);
            }
            row["schema"] = json!(3);
        }
        fs::write(
            &request_path,
            serde_json::to_vec(&historical).expect("old bytes"),
        )
        .expect("schema three");
        let preview = fixture
            .command(&["rewrite", "alpha", "--dry-run"], b"")
            .expect("rewrite plan");
        assert_eq!(preview["plan"]["files"].as_array().expect("files").len(), 2);
        fixture
            .command(
                &[
                    "rewrite",
                    "alpha",
                    "--expect-digest",
                    preview["preview_sha256"].as_str().expect("digest"),
                ],
                b"",
            )
            .expect("rewrite");
        check_artifacts();
        check_index();
        assert_eq!(
            store
                .learned_judgement("git", "git-upload", "git:upload")
                .expect("rewritten label")
                .0["decision"],
            "refuse"
        );
        let converted: Value =
            serde_json::from_slice(&fs::read(&request_path).expect("converted")).expect("JSON");
        assert_eq!(converted["requests"][0]["schema"], 6);
        assert_eq!(
            fs::read(&archive).expect("archive unchanged"),
            archive_bytes
        );
        fs::write(&request_path, b"broken custody").expect("real failure");
        assert!(fixture.command(&["rebuild-index", "alpha"], b"").is_err());
        assert_eq!(store.learned_status()["reason"], "index rebuild incomplete");
        assert_eq!(store.learned_status()["state"], "unavailable");
    }

    /// ´test:unit:learned-index-capacity-status-names-limit´
    #[test]
    fn learned_index_capacity_status_names_limit() {
        let fixture = Fixture::new();
        let store = fixture.store();
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("create the ordinary request lock");
        for (reason, limit) in [
            ("shape index capacity", json!({"shapes":512})),
            (
                "index byte capacity",
                json!({"bytes":super::MAX_LEARNED_BYTES}),
            ),
            (
                "group history byte capacity",
                json!({"history_bytes":65_536}),
            ),
        ] {
            store
                .write_learned(&json!({"unavailable":true,"reason":reason}))
                .expect("capacity fixture");
            let status = fixture
                .command(&["status", "alpha"], b"")
                .expect("capacity status");
            assert_eq!(status["learned_index"]["limit"], limit);
            assert!(status["learned_index"]["rebuild"].is_null());
            assert_eq!(status["learned_index"]["reason"], reason);
            assert!(status["learned_index"]["remedy"]
                .as_str()
                .is_some_and(|text| text.contains("rebuilding unchanged custody cannot reduce")));
            let refusal = store
                .learned_judgement("git", "git-upload", "git:upload")
                .expect_err("capacity is not a readable learned group");
            assert!(
                refusal.detail.contains(reason),
                "reason={reason}; detail={}",
                refusal.detail
            );
            assert_eq!(
                store
                    .heal_learned_at_start()
                    .expect("capacity stays unavailable")["reason"],
                reason
            );
        }
    }

    /// ´test:unit:rebuild-history-capacity-keeps-custody-and-names-capacity´
    #[test]
    fn rebuild_history_capacity_keeps_custody_and_names_capacity() {
        for (extra, expected_bytes) in [("", 65_536), ("d", 65_537)] {
            let fixture = Fixture::new();
            fixture.configure_door();
            let store = fixture.store();
            store
                .file(waiting("R", "01", 3000, Mode::Audit))
                .expect("initial custody");
            let mut records = Vec::new();
            let mut history = Vec::new();
            for ordinal in 1..=8 {
                let mut value =
                    waiting("R", &format!("{ordinal:02x}"), 3000, Mode::Audit).into_value();
                value["filed_at"] = json!(ordinal.to_string());
                value["would_do"]["reason"] = json!("\u{0001}".repeat(211));
                let mut row = RequestRecord::decode(value).expect("valid proposed request");
                let mut reason = "\u{0001}".repeat(if ordinal == 1 { 910 } else { 900 });
                if ordinal == 1 {
                    reason.push_str("abc");
                    reason.push_str(extra);
                }
                row.triage("allow", &reason, "owner", "2")
                    .expect("valid direct label");
                let row = RequestRecord::decode(row.value().clone())
                    .expect("labelled request validates as stored");
                crate::requests::command::validate_label(row.value())
                    .expect("label bindings validate");
                history.push(json!({
                    "id":row.value()["id"],
                    "filed_at":row.value()["filed_at"],
                    "would_do":row.value()["would_do"],
                    "label":row.value()["label"],
                }));
                records.push(row);
            }
            assert_eq!(
                serde_json::to_vec(&history)
                    .expect("independent history encoding")
                    .len(),
                expected_bytes
            );
            let custody = super::encode_run("R", 1, &records).expect("bounded custody");
            store
                .fixture_replace_run_bytes("R", &custody)
                .expect("fixture custody");
            let before = fs::read(fixture.run_file("R")).expect("custody before rebuild");
            let result = fixture
                .command(&["rebuild-index", "alpha"], b"")
                .expect("rebuild result");
            let after = fs::read(fixture.run_file("R")).expect("custody after rebuild");
            assert_eq!(before, after, "rebuild keeps canonical custody");
            let status = fixture
                .command(&["status", "alpha"], b"")
                .expect("status after rebuild");
            if expected_bytes == super::MAX_LEARNED_HISTORY_BYTES {
                assert_eq!(result["state"], "current");
                assert_eq!(status["learned_index"]["state"], "current");
                assert_eq!(store.read_learned().expect("bounded index")["schema"], 1);
            } else {
                assert_eq!(result["state"], "unavailable");
                assert_eq!(status["learned_index"]["state"], "unavailable");
                assert_eq!(result["reason"], "group history byte capacity");
                assert_eq!(
                    status["learned_index"]["reason"],
                    "group history byte capacity"
                );
                assert_eq!(
                    status["learned_index"]["limit"],
                    json!({"history_bytes":65_536})
                );
                assert!(status["learned_index"]["rebuild"].is_null());
                assert_eq!(
                    store.read_learned().expect("capacity index")["reason"],
                    "group history byte capacity"
                );
                let refusal = store
                    .learned_judgement("git", "git-upload", "git:upload")
                    .expect_err("capacity lookup");
                assert!(refusal.detail.contains("group history byte capacity"));
                assert!(!refusal.detail.contains("index damaged"));
                assert!(!refusal.detail.contains("rebuild-index"));
            }
        }
    }

    /// ´test:unit:live-history-capacity-commits-request-and-names-capacity´
    #[test]
    fn live_history_capacity_commits_request_and_names_capacity() {
        let fixture = Fixture::new();
        fixture.configure_door();
        let store = fixture.store();
        let mut history = Vec::new();
        for ordinal in 1..=8 {
            let mut value = waiting("R", &format!("{ordinal:02x}"), 3000, Mode::Audit).into_value();
            value["filed_at"] = json!(ordinal.to_string());
            value["would_do"]["reason"] = json!("\u{0001}".repeat(211));
            let mut row = RequestRecord::decode(value).expect("valid request");
            let mut reason = "\u{0001}".repeat(if ordinal == 1 { 910 } else { 900 });
            if ordinal == 1 {
                reason.push_str("abcd");
            }
            row.triage("allow", &reason, "owner", "2")
                .expect("valid direct label");
            let row = RequestRecord::decode(row.value().clone()).expect("stored row schema");
            crate::requests::command::validate_label(row.value()).expect("label bindings");
            history.push(json!({
                "id":row.value()["id"],
                "filed_at":row.value()["filed_at"],
                "would_do":row.value()["would_do"],
                "label":row.value()["label"],
            }));
            if ordinal == 8 {
                assert_eq!(
                    serde_json::to_vec(&history)
                        .expect("independent history encoding")
                        .len(),
                    super::MAX_LEARNED_HISTORY_BYTES + 1
                );
            }
            store.file(row.clone()).expect("live filing commits");
            assert_eq!(
                store.request(row.id()).expect("custody row").value(),
                row.value()
            );
            if ordinal == 7 {
                assert_eq!(store.read_learned().expect("bounded index")["schema"], 1);
            }
        }
        let custody: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.run_file("R")).expect("custody bytes"))
                .expect("custody JSON");
        assert_eq!(custody["requests"].as_array().expect("requests").len(), 8);
        let index = store.read_learned().expect("capacity index is readable");
        assert_eq!(index["unavailable"], true);
        assert_eq!(index["reason"], "group history byte capacity");
        assert!(index["groups"].is_null(), "no oversized group is installed");
        let status = fixture.command(&["status", "alpha"], b"").expect("status");
        assert_eq!(status["learned_index"]["state"], "unavailable");
        assert_eq!(
            status["learned_index"]["reason"],
            "group history byte capacity"
        );
        assert_eq!(
            status["learned_index"]["limit"],
            json!({"history_bytes":65_536})
        );
        assert!(status["learned_index"]["rebuild"].is_null());
        let refusal = store
            .learned_judgement("git", "git-upload", "git:upload")
            .expect_err("capacity lookup");
        assert!(refusal.detail.contains("group history byte capacity"));
        assert!(!refusal.detail.contains("index damaged"));
        assert!(!refusal.detail.contains("rebuild-index"));
    }

    /// ´test:unit:shared-history-capacity-counts-valid-escaped-door-rows´
    #[test]
    #[allow(clippy::too_many_lines)] // The eight validated inputs and independent byte counts stay together.
    fn shared_history_capacity_counts_valid_escaped_door_rows() {
        use execute_command::learning::{
            CheckedContributionRows, CheckedLabelRecording, CheckedLearnedRows,
            DoorContributionView, DoorEffect, DoorLearnedHistoryRow, DoorRequestView, Feedback,
            LearnedCapacityOutcome, LearnedCapacityReason, calculate_door_contributions,
        };
        use execute_command::request::Judgement;

        for (extra, expected_bytes) in [("", 65_536), ("d", 65_537)] {
            let mut records = Vec::new();
            let mut history = Vec::new();
            for ordinal in 1..=8 {
                let mut value =
                    waiting("R", &format!("{ordinal:02x}"), 3000, Mode::Audit).into_value();
                value["filed_at"] = json!(ordinal.to_string());
                value["would_do"]["reason"] = json!("\u{0001}".repeat(211));
                let mut row = RequestRecord::decode(value).expect("valid proposed request");
                let mut reason = "\u{0001}".repeat(if ordinal == 1 { 910 } else { 900 });
                if ordinal == 1 {
                    reason.push_str("abc");
                    reason.push_str(extra);
                }
                row.triage("allow", &reason, "owner", "2")
                    .expect("valid direct label");
                let row = RequestRecord::decode(row.value().clone())
                    .expect("labelled request validates as stored");
                crate::requests::command::validate_label(row.value())
                    .expect("label bindings validate");
                history.push(json!({
                    "id":row.value()["id"],
                    "filed_at":row.value()["filed_at"],
                    "would_do":row.value()["would_do"],
                    "label":row.value()["label"],
                }));
                records.push(row);
            }
            history.reverse();
            assert_eq!(
                serde_json::to_vec(&history).expect("compact JSON").len(),
                expected_bytes,
                "the brackets, separators and escaped strings are counted independently"
            );
            let prior = json!({
                "allow":7,
                "refuse":0,
                "history":history[1..].to_vec(),
                "citations":(1..=7).rev().map(|n| format!("R:{n:02x}")).collect::<Vec<_>>(),
            });
            let key = json!(["git", "git-upload", "git:upload"]).to_string();
            let encoded_key = serde_json::to_string(&key).expect("index key");
            let index_bytes = u64::try_from(
                24 + encoded_key.len() + serde_json::to_vec(&prior).expect("prior group").len(),
            )
            .expect("bounded index");
            let after = records.last().expect("eighth request").value();
            let view = DoorRequestView {
                id: after["id"].as_str().expect("id"),
                run: after["run"].as_str().expect("run"),
                class: after["class"].as_str().expect("class"),
                operation: after["operation"].as_str().expect("operation"),
                shape_key: after["shape_key"].as_str().expect("shape"),
                feedback: Feedback {
                    adjudicated: true,
                    enforced: false,
                    would_do: Some(Judgement::Allow),
                    treatment: Some(Judgement::Allow),
                    labelled_at: Some(2),
                },
                effect: DoorEffect::Pending,
                owner_state: Some("adjudicated"),
            };
            let result = calculate_door_contributions(
                DoorContributionView {
                    before: None,
                    after: view,
                },
                CheckedContributionRows {
                    before_mode_setting: None,
                    after_mode_setting: None,
                },
                CheckedLearnedRows {
                    before: None,
                    after: DoorLearnedHistoryRow {
                        filed_at: after["filed_at"].as_str().expect("filed time"),
                        would_do: &after["would_do"],
                        label: &after["label"],
                        source_ordinal: 1,
                    },
                    label_recording: CheckedLabelRecording::NewlyRecordedLabel {
                        request_id: view.id,
                        history_ordinal: 1,
                    },
                    prior_group: Some(&prior),
                    available: true,
                    group_count: Some(1),
                    index_bytes: Some(index_bytes),
                    retirement: false,
                },
            )
            .expect("checked shared calculation");
            if expected_bytes == 65_536 {
                assert!(matches!(
                    result.learned.capacity,
                    LearnedCapacityOutcome::Updated { .. }
                ));
                assert_eq!(
                    result.learned.group.expect("bounded group")["history"],
                    json!(history)
                );
            } else {
                assert_eq!(
                    result.learned.capacity,
                    LearnedCapacityOutcome::Unavailable(
                        LearnedCapacityReason::GroupHistoryByteCapacity
                    )
                );
                assert!(result.learned.group.is_none());
            }
        }
    }

    /// ´test:unit:refused-learned-rebuild-is-not-rescanned-on-each-write´
    #[test]
    fn refused_learned_rebuild_is_not_rescanned_on_each_write() {
        let fixture = Fixture::new();
        let store = fixture.store();
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("first");
        store
            .write_learned(&json!({"unavailable":true,"reason":"index rebuild refused: fixture"}))
            .expect("refused fixture");
        store
            .file(waiting("R", "2b", 3001, Mode::Audit))
            .expect("filing keeps the named miss");
        assert_eq!(
            store.learned_status()["reason"],
            "index rebuild refused: fixture"
        );
    }

    /// ´test:unit:rebuild-requires-idle-and-measures-retired-scan´
    #[test]
    fn rebuild_requires_idle_and_measures_retired_scan() {
        use std::io::Write as _;

        let fixture = Fixture::new();
        let door = fixture.configure_door();
        let service = nix::fcntl::Flock::lock(
            File::open(&door).expect("service directory"),
            nix::fcntl::FlockArg::LockExclusiveNonblock,
        )
        .expect("live service lock");
        let writer = fixture.store();
        let barrier = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            let filing = scope.spawn(|| {
                barrier.wait();
                let setting = writer.ensure_first_mode("git").expect("request mode");
                let mut row = waiting("R", "1a", 3000, Mode::Audit).into_value();
                row["class_setting"] = setting["class"].clone();
                row["loop_setting"] = setting["loop"].clone();
                row["mode"] = setting["mode"].clone();
                writer
                    .file(RequestRecord::decode(row).expect("request snapshot"))
                    .expect("concurrent request filed");
            });
            barrier.wait();
            let refusal = fixture
                .command(&["rebuild-index", "alpha"], b"")
                .expect_err("live rebuild refused before store lock");
            assert_eq!(refusal.kind, "requests-rebuild-idle");
            assert!(refusal.detail.contains("rebuild_wall_ms="));
            filing.join().expect("filing thread");
        });
        assert_eq!(writer.list_run("R").expect("filed request").len(), 1);
        drop(service);
        for sequence in 0..320 {
            let run = format!("archive{sequence}");
            let custody = fixture.runs.join(format!(".retired-{run}-custody"));
            fs::create_dir(&custody).expect("retired directory");
            fs::set_permissions(&custody, fs::Permissions::from_mode(0o700)).expect("custody mode");
            let mut row = waiting(&run, "1a", 3000 + sequence % 2, Mode::Audit);
            row.mark("review").expect("mark");
            row.review("review-1", "2").expect("review");
            row.adjudicate("review-1", "allow", "retained label", "superloop", "3")
                .expect("label");
            let path = custody.join(RUN_FILE);
            fs::write(
                &path,
                super::encode_run(&run, 1, &[row]).expect("run bytes"),
            )
            .expect("retired file");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("record mode");
        }
        let report = fixture
            .command(&["rebuild-index", "alpha"], b"")
            .expect("idle rebuild");
        assert_eq!(report["state"], "current");
        assert!(report["wall_ms"].as_f64().is_some_and(|wall| wall > 0.0));
        writeln!(
            std::io::stderr().lock(),
            "rebuild_retired_runs=320 rebuild_wall_ms={}",
            report["wall_ms"]
        )
        .expect("rebuild measurement");
        assert_eq!(
            writer
                .learned_judgement("git", "git-upload", "git:upload")
                .expect("rebuilt labels")
                .0["decision"],
            "allow"
        );
    }

    /// ´test:unit:rebuild-projects-common-label-for-retired-custody´
    #[test]
    fn rebuild_projects_common_label_for_retired_custody() {
        if !super::publication_tests::in_namespace() {
            return;
        }
        let fixture = Fixture::new();
        let store = super::publication_tests::provision(&fixture);
        store
            .file(waiting("R", "aa", 3000, Mode::Audit))
            .expect("production filing");
        let filed = store.read_run("R").expect("filed custody").2;
        fixture
            .command(
                &["triage", "alpha", "R"],
                br#"[{"id":"R:aa","action":"adjudicate","treatment":"allow","reason":"fixture"}]"#,
            )
            .expect("common label");
        let retired = fixture.runs.join(".retired-R-custody");
        fs::rename(fixture.runs.join(".launch-R"), &retired).expect("retired custody");
        let record = retired.join(RUN_FILE);
        fs::write(
            &record,
            super::encode_run("R", 1, &filed).expect("filed bytes"),
        )
        .expect("older local custody");
        fs::set_permissions(&record, fs::Permissions::from_mode(0o600)).expect("record mode");
        fixture.configure_door();
        let report = fixture
            .command(&["rebuild-index", "alpha"], b"")
            .expect("rebuild with retired custody");
        assert_eq!(report["state"], "current");
        assert_eq!(
            store
                .learned_judgement("git", "git-upload", "git:upload")
                .expect("projected common label")
                .0["decision"],
            "allow"
        );
    }

    pub struct Fixture {
        _temp: tempfile::TempDir,
        _namespace: crate::home::PrivateHomeGuard,
        pub home: PathBuf,
        runs: PathBuf,
        permission_registry: PathBuf,
    }

    impl Fixture {
        fn configure_door(&self) -> PathBuf {
            let socket = self.home.join("socket");
            let door = socket.join("door");
            for path in [&socket, &door] {
                fs::create_dir(path).expect("socket directory");
                fs::set_permissions(path, fs::Permissions::from_mode(0o700)).expect("socket mode");
            }
            let settings = self.home.join(".config/loops/alpha/workers.toml");
            fs::write(&settings, format!("socket_dir = {}\n", json!(socket))).expect("settings");
            fs::set_permissions(&settings, fs::Permissions::from_mode(0o600))
                .expect("settings mode");
            door
        }

        pub fn new() -> Self {
            Self::with_temp(tempfile::tempdir().expect("temporary fixture"))
        }

        pub fn with_temp(temp: tempfile::TempDir) -> Self {
            let home = std::env::var_os("SUPERLOOP_TEST_DIRECT_HOME")
                .map_or_else(|| temp.path().join("owner"), PathBuf::from);
            let runs = home.join("runs");
            for path in [
                home.clone(),
                home.join(".config"),
                home.join(".config/loops"),
                home.join(".config/loops/alpha"),
                runs.clone(),
                runs.join(".launch-R"),
                runs.join(".launch-S"),
            ] {
                fs::create_dir_all(&path).expect("fixture directory");
                fs::set_permissions(
                    &path,
                    fs::Permissions::from_mode(
                        if path == home && std::env::var_os("SUPERLOOP_TEST_DIRECT_HOME").is_some()
                        {
                            0o711
                        } else {
                            0o700
                        },
                    ),
                )
                .expect("fixture mode");
            }
            let registry = format!(
                "namespace = \"org.superloop-tools.loophome.registry\"\nversion = [1, 0, 0]\nloops = [{{ name = \"alpha\", uid = 41001, launch = \"dev/alpha\", runs_root = \"{}\" }}]\n",
                runs.display()
            );
            let registry_path = home.join(".config/loops/registry.toml");
            fs::write(&registry_path, registry).expect("registry");
            fs::set_permissions(&registry_path, fs::Permissions::from_mode(0o600))
                .expect("registry mode");
            let home_fd = File::open(&home).expect("inherited home");
            let runs_fd = File::open(&runs).expect("inherited runs");
            let owner = nix::unistd::Uid::effective().as_raw();
            let namespace =
                crate::home::activate_private_launch(&home, &home_fd, &runs, &runs_fd, None, owner)
                    .expect("private namespace fixture");
            let permission_registry = super::test_helper::registry(temp.path(), "alpha");
            Self {
                _temp: temp,
                _namespace: namespace,
                home,
                runs,
                permission_registry,
            }
        }

        pub fn store(&self) -> Store {
            Store::open(&self.home, "alpha", true).expect("store")
        }

        pub fn snapshot_store(&self) -> Store {
            let store = self.store();
            for path in [
                self.home.join(".var"),
                self.home.join(".var/loops"),
                store.loop_root.clone(),
            ] {
                fs::create_dir_all(&path).expect("owner loop root");
                fs::set_permissions(&path, fs::Permissions::from_mode(0o711)).expect("root mode");
            }
            fs::create_dir_all(store.loop_root.join("policy")).expect("policy tier");
            fs::set_permissions(
                store.loop_root.join("policy"),
                fs::Permissions::from_mode(0o2750),
            )
            .expect("policy mode");
            store
        }

        fn run_file(&self, run: &str) -> PathBuf {
            self.runs.join(format!(".launch-{run}/{RUN_FILE}"))
        }
        fn shape_file(&self) -> PathBuf {
            self.home.join(".config/loops/alpha").join(SHAPES_FILE)
        }

        pub(crate) fn command(
            &self,
            args: &[&str],
            mut input: &[u8],
        ) -> Result<serde_json::Value, crate::error::LaneError> {
            let mut output = Vec::new();
            let args = args.iter().map(|arg| (*arg).to_owned()).collect::<Vec<_>>();
            if args.first().is_some_and(|action| {
                matches!(
                    action.as_str(),
                    "status" | "list" | "triage" | "review" | "adjudicate"
                )
            }) {
                super::channel::with_test_client(
                    super::test_helper::binary(),
                    &self.permission_registry,
                    || crate::requests::commands::run(&self.home, &args, &mut input, &mut output),
                )?;
            } else {
                crate::requests::commands::run(&self.home, &args, &mut input, &mut output)?;
            }
            Ok(serde_json::from_slice(&output).expect("command JSON"))
        }

        pub fn set_floor(&self, floor: &str) {
            let registry = format!(
                "namespace = \"org.superloop-tools.loophome.registry\"\nversion = [1, 0, 0]\nloops = [{{ name = \"alpha\", uid = 41001, launch = \"dev/alpha\", runs_root = \"{}\", door_floor = \"{floor}\" }}]\n",
                self.runs.display()
            );
            fs::write(self.home.join(".config/loops/registry.toml"), registry).expect("floor edit");
        }
    }

    fn fixture_request(
        run: &str,
        nonce: &str,
        worker: u32,
        floor: Mode,
        decision: &str,
    ) -> RequestRecord {
        let mut value = waiting(run, nonce, worker, floor).into_value();
        value["class"] = json!("fixture");
        value["shape_key"] = json!("fixture:read");
        value["would_do"]["decision"] = json!(decision);
        value["would_do"]["reason"] = json!("fixture rubric reason");
        crate::requests::judgement::initialize(&mut value);
        RequestRecord::decode(value).expect("fixture request")
    }

    /// ´test:unit:triage-hash-bytes-grow-with-unrelated-waiting-records´
    #[test]
    fn triage_hash_bytes_grow_with_unrelated_waiting_records() {
        let mut counts = Vec::new();
        for unrelated in [1_usize, 3] {
            let fixture = Fixture::new();
            let store = fixture.store();
            store
                .file(fixture_request("R", "1a", 3000, Mode::Audit, "undecided"))
                .expect("addressed request");
            for index in 0..unrelated {
                store
                    .file(fixture_request(
                        "S",
                        &format!("{index:04x}"),
                        3001,
                        Mode::Audit,
                        "undecided",
                    ))
                    .expect("unrelated request");
            }
            let decision = json!([{"id":"R:1a","action":"mark","reason":"hash witness"}]);
            let changed = fixture
                .command(
                    &["triage", "alpha", "R"],
                    &serde_json::to_vec(&decision).expect("decision"),
                )
                .expect("triage");
            assert_eq!(changed["changed"], 1);
            let line = super::hold::take_last_release().expect("triage hold release");
            let observation: serde_json::Value = serde_json::from_str(
                line.strip_prefix("door-request-lock ")
                    .expect("lock prefix")
                    .trim_end(),
            )
            .expect("lock observation");
            assert_eq!(observation["path"], "collection_triage");
            counts.push(observation["hashed_bytes"].as_u64().expect("hashed bytes"));
        }
        assert!(
            counts[1] >= counts[0] + 4 * b"door\0alpha\0S:0000".len() as u64,
            "one to three unrelated records must add at least two request-id digests per record: {counts:?}"
        );
    }

    /// Build requests-helper and bind `SUPERLOOP_TEST_REQUESTS_HELPER` before running this ignored test.
    /// This fixture measures the production requests status and triage command paths.
    /// ´test:unit:door-p0-measurement-b-fixture´
    #[test]
    #[ignore = "operator measurement fixture; constructs independent request histories"]
    fn door_p0_measurement_b_fixture() {
        use std::io::Write as _;

        const SAMPLES_PER_POPULATION: usize = 4;
        let build_profile = std::env::current_exe()
            .expect("test executable")
            .ancestors()
            .filter_map(|path| path.file_name().and_then(|name| name.to_str()))
            .find(|name| matches!(*name, "debug" | "release" | "gate"))
            .unwrap_or("unknown")
            .to_owned();
        let helper_executable = std::env::var("SUPERLOOP_TEST_REQUESTS_HELPER")
            .expect("registered requests helper path");
        let helper_build_profile = std::path::Path::new(&helper_executable)
            .ancestors()
            .filter_map(|path| path.file_name().and_then(|name| name.to_str()))
            .find(|name| matches!(*name, "debug" | "release" | "gate"))
            .unwrap_or("unknown")
            .to_owned();
        let mut roots = Vec::new();
        let mut addressed = Vec::new();
        for sample_index in 0..SAMPLES_PER_POPULATION {
            for unrelated in if sample_index % 2 == 0 {
                [8_usize, 80]
            } else {
                [80, 8]
            } {
                let fixture = Fixture::new();
                roots.push(fixture.home.clone());
                let store = fixture.store();
                let target = fixture_request("R", "1a", 3000, Mode::Audit, "undecided");
                addressed.push(serde_json::to_vec(target.value()).expect("target bytes"));
                store.file(target).expect("addressed request");
                let mut unrelated_payload_bytes = 0_usize;
                for index in 0..unrelated {
                    let nonce = format!("{index:04x}");
                    let row = fixture_request("S", &nonce, 3001, Mode::Audit, "undecided");
                    unrelated_payload_bytes +=
                        serde_json::to_vec(row.value()).expect("row bytes").len();
                    store.file(row).expect("unrelated request");
                }
                let started = std::time::Instant::now();
                let read = fixture
                    .command(&["status", "alpha"], b"")
                    .expect("status command");
                let read_us = started.elapsed().as_micros();
                assert_eq!(
                    read["door_judgements"]
                        .as_array()
                        .expect("status rows")
                        .len(),
                    unrelated + 1
                );
                let decision =
                    json!([{"id":"R:1a","action":"mark","reason":"measurement fixture"}]);
                let input = serde_json::to_vec(&decision).expect("decision bytes");
                let started = std::time::Instant::now();
                let changed = fixture
                    .command(&["triage", "alpha", "R"], &input)
                    .expect("triage command");
                let change_us = started.elapsed().as_micros();
                assert_eq!(changed["changed"], 1);
                let target_rows = store.list_run("R").expect("target read");
                assert_eq!(target_rows.len(), 1);
                assert_eq!(target_rows[0].value()["state"], "marked");
                writeln!(std::io::stderr().lock(), "B_FIXTURE {}", json!({
                "kind":"request-command-fixture","request_count":unrelated + 1,
                "build_profile":build_profile,"debug_assertions":cfg!(debug_assertions),
                    "helper_executable":helper_executable,"helper_build_profile":helper_build_profile,
                "sample_index":sample_index,"samples_per_population":SAMPLES_PER_POPULATION,
                "unrelated_records":unrelated,"unrelated_payload_bytes":unrelated_payload_bytes,
                "addressed_payload_bytes":addressed.last().expect("target").len(),
                "read_command":"requests status alpha","read_us":read_us,
                "change_command":"requests triage alpha R < DECISION_JSON","change_us":change_us,
                "decision_bytes":input.len(),"root":fixture.home
            })).expect("measurement output");
            }
        }
        assert_eq!(
            roots.iter().collect::<std::collections::HashSet<_>>().len(),
            roots.len()
        );
        assert!(addressed.iter().all(|bytes| bytes == &addressed[0]));
    }

    /// ´test:unit:snapshot-failure-preserves-durable-door-filings´
    #[test]
    fn snapshot_failure_preserves_durable_door_filings() {
        let fixture = Fixture::new();
        let store = fixture.snapshot_store();
        if std::env::var_os("SUPERLOOP_TEST_DIRECT_HOME").is_some() {
            store.publish_snapshot().expect("initial policy");
        }
        super::replace_leaf(
            store.state_dir(),
            "door.toml",
            b"rubric_root = '/absent-rubric'\nexecutable = '/usr/bin/true'\nmodel = 'fixture'\n",
            store.owner,
            65_536,
        )
        .expect("unavailable rubric configuration");
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("durable filing succeeds despite publication failure");
        let referral = crate::door::agent::RunnerOutcome::referral(
            "failure",
            "door-rubric-unavailable",
            std::time::Instant::now(),
        );
        store
            .record_agent("R:1a", &referral, None, None, None)
            .expect("durable referral");
        let (rows, _) = store.list().expect("read committed filing");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].value()["would_do"]["decision"], "refer");
        assert!(!store.loop_root.join("policy/snapshot.json").exists());
        let report = store
            .set_mode(
                &ModeTarget::Loop,
                Mode::Audit,
                "owner",
                "retain audit",
                "2",
                &[],
            )
            .expect("mode source committed");
        assert_eq!(report["direct_policy"]["published"], false);
        assert!(report["direct_policy"]["rule"].as_str().is_some());
        if std::env::var_os("SUPERLOOP_TEST_DIRECT_HOME").is_some() {
            assert_eq!(report["direct_policy"]["rule"], "door-rubric-unavailable");
        }
        assert_eq!(
            store.modes().expect("durable ledger")["loop_settings"][0]["mode"],
            "audit"
        );
    }

    /// ´test:unit:request-retirement-read-retains-probed-custody´
    #[test]
    fn request_retirement_read_retains_probed_custody() {
        let fixture = Fixture::new();
        let store = fixture.store();
        store
            .file(fixture_request("R", "1a", 3000, Mode::Audit, "allow"))
            .expect("request");
        let custody = store.custody("R").expect("probed custody");
        let collection = store.channel_read().expect("channel");
        let before = store
            .read_run_from_custody("R", &custody, collection.as_deref())
            .expect("initial");
        fs::rename(
            fixture.runs.join(".launch-R"),
            fixture.runs.join(".retained-R"),
        )
        .expect("replace name");
        fs::create_dir(fixture.runs.join(".launch-R")).expect("replacement");
        fs::set_permissions(
            fixture.runs.join(".launch-R"),
            fs::Permissions::from_mode(0o700),
        )
        .expect("private replacement");
        let after = store
            .read_run_from_custody("R", &custody, collection.as_deref())
            .expect("held custody");
        assert_eq!(before.0, after.0);
        assert_eq!(after.2[0].id(), "R:1a");
        assert!(
            store
                .read_run("R")
                .expect("new custody is empty")
                .2
                .is_empty()
        );
    }

    /// ´test:unit:request-loop-cap-is-freed-by-production-retirement´
    #[test]
    fn request_loop_cap_is_freed_by_production_retirement() {
        let fixture = Fixture::new();
        let store = fixture.store();
        store
            .file(fixture_request("R", "1a", 3000, Mode::Audit, "allow"))
            .expect("first run request");
        store
            .triage(
                "R",
                &[json!({"id":"R:1a","action":"adjudicate","treatment":"allow","reason":"owner answer"})],
                "owner",
                "2",
            )
            .expect("adjudicated custody");
        let original = fs::read(fixture.run_file("R")).expect("original custody");
        LOOP_CAP.with(|cap| cap.set(Some(1)));
        let error = store
            .file(fixture_request("S", "2b", 3000, Mode::Audit, "allow"))
            .expect_err("loop-wide cap");
        assert_eq!(error.kind, "requests-store-full");
        assert!(error.detail.contains(LOOP_CAP_REMEDY));

        let driver = fixture.runs.join("R");
        fs::create_dir(&driver).expect("driver directory");
        let identity = crate::plan::protected_identity_dir(&driver).expect("identity path");
        assert_eq!(identity, fixture.runs.join(".launch-R"));
        let home = fixture.home.join("home-R");
        fs::create_dir(&home).expect("worker home");
        let record = json!({"schema":1,"phase":"settled","loop":"alpha","run":"R","worker_uid":3000,"imports":[],"harvest_agreement":null,"collection":null,"plan":{"home":home,"driver_dir":driver,"runtime_argv":["/usr/bin/podman"]},"launcher_pid":321,"launcher_start":88,"helper_pid":322,"helper_start":89,"helper_parent_pid":325,"helper_parent_start":92,"driver_entry_pid":323,"driver_entry_start":90,"observer_pid":324,"observer_start":91,"observer_state":"ended"});
        crate::launch::publish_reservation(
            &crate::launch::reservation_path(&fixture.runs, "R"),
            &record,
        )
        .expect("reservation");
        let retired = crate::launch::retire::retire_record_with(
            &fixture.runs,
            "R",
            &home,
            &record,
            false,
            |_, _| crate::container_helper::ProcessPresence::Absent,
            || Ok(true),
        )
        .expect("production retirement");
        let custody = retired["journal"]["planned_paths"]
            .as_array()
            .expect("planned paths")
            .iter()
            .find(|path| path["source"] == fixture.runs.join(".launch-R").display().to_string())
            .expect("request custody move");
        let target = custody["target"].as_str().expect("retired target");
        assert!(target.contains(".retired-R-2-"));
        assert_eq!(
            fs::read(Path::new(target).join(RUN_FILE)).expect("retired custody"),
            original
        );
        assert!(!fixture.runs.join(".launch-R").exists());
        store
            .file(fixture_request("S", "2b", 3000, Mode::Audit, "allow"))
            .expect("filing after retirement");
        LOOP_CAP.with(|cap| cap.set(None));
    }

    /// ´test:unit:request-list-run-reads-empty-store-before-lock-creation´
    #[test]
    fn request_list_run_reads_empty_store_before_lock_creation() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let lock = fixture.home.join(".config/loops/alpha/door-requests.lock");
        assert!(!lock.exists());
        assert!(store.list_run("R").expect("empty read").is_empty());
        assert!(!lock.exists());
    }

    /// ´test:unit:request-readers-survive-first-request-between-record-and-lock-reads´
    #[test]
    fn request_readers_survive_first_request_between_record_and_lock_reads() {
        for reader in ["modes", "list_run", "request", "list_with_status"] {
            let fixture = Fixture::new();
            let store = fixture.store();
            let home = fixture.home.clone();
            AFTER_READER_RECORDS.with(|hook| {
                *hook.borrow_mut() = Some(Box::new(move || {
                    let writer = Store::open(&home, "alpha", true).expect("writer store");
                    if reader == "modes" {
                        writer
                            .ensure_first_mode("fixture")
                            .expect("first mode setting");
                    } else {
                        writer
                            .file(fixture_request("R", "1a", 3000, Mode::Audit, "undecided"))
                            .expect("first request");
                    }
                }));
            });
            match reader {
                "modes" => {
                    assert_eq!(
                        store.modes().expect("first mode reader")["classes"][0]["class"],
                        "fixture"
                    );
                }
                "list_run" => {
                    assert_eq!(store.list_run("R").expect("run reader").len(), 1);
                }
                "request" => {
                    assert_eq!(store.request("R:1a").expect("request reader").id(), "R:1a");
                }
                _ => {
                    assert_eq!(store.list_with_status().expect("list reader").0.len(), 1);
                }
            }
            assert!(
                fixture
                    .home
                    .join(".config/loops/alpha/door-requests.lock")
                    .exists()
            );
            AFTER_READER_RECORDS.with(|hook| assert!(hook.borrow().is_none()));
        }
    }

    /// ´test:unit:request-first-writers-reopen-the-created-lock´
    #[test]
    fn request_first_writers_reopen_the_created_lock() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let home = fixture.home;
        AFTER_FIRST_LOCK_MISS.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                let writer = Store::open(&home, "alpha", true).expect("competing writer");
                let lock = super::open_child(
                    writer.state_dir(),
                    LOCK_FILE,
                    nix::fcntl::OFlag::O_RDWR
                        | nix::fcntl::OFlag::O_CREAT
                        | nix::fcntl::OFlag::O_EXCL,
                    0o600,
                )
                .expect("competing lock creation");
                nix::sys::stat::fchmod(&lock, nix::sys::stat::Mode::from_bits_truncate(0o600))
                    .expect("lock mode");
            }));
        });
        let _lock = store
            .fixture_exclusive_lock()
            .expect("losing writer reopens lock");
        AFTER_FIRST_LOCK_MISS.with(|hook| assert!(hook.borrow().is_none()));
    }

    fn fixture_request_with_mode(
        store: &Store,
        run: &str,
        nonce: &str,
        worker: u32,
        floor: Mode,
        decision: &str,
    ) -> RequestRecord {
        let mut value = fixture_request(run, nonce, worker, floor, decision).into_value();
        let setting = store.effective_mode("fixture").expect("mode snapshot");
        value["class_setting"] = setting["class"].clone();
        value["loop_setting"] = setting["loop"].clone();
        value["mode"] = setting["mode"].clone();
        RequestRecord::decode(value).expect("mode-bound request")
    }

    /// ´test:unit:mode-setting-cites-labels-and-correction-returns-to-audit´
    #[test]
    fn mode_setting_cites_labels_and_correction_returns_to_audit() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        store
            .file(fixture_request("R", "1a", 3000, Mode::Allow, "allow"))
            .expect("agreeing request");
        store
            .triage(
                "R",
                &[json!({"id":"R:1a","action":"adjudicate","treatment":"allow","reason":"agrees"})],
                "owner",
                "2",
            )
            .expect("agreeing label");
        let loop_first = store
            .set_mode(
                &ModeTarget::Loop,
                Mode::Allow,
                "owner",
                "row floor admits fixture",
                "1",
                &[],
            )
            .expect("loop first");
        assert_eq!(loop_first["direction"], "first");
        let class = ModeTarget::class("fixture").expect("class");
        store
            .set_mode(
                &class,
                Mode::Audit,
                "owner",
                "first fixture audit",
                "2",
                &[],
            )
            .expect("class first");
        assert_eq!(
            store.effective_mode("fixture").expect("effective")["mode"],
            "audit"
        );
        let move_report = store
            .set_mode(
                &class,
                Mode::Enforce,
                "owner",
                "cited agreement",
                "3",
                &["R:1a".to_owned()],
            )
            .expect("cited fixture move");
        assert_eq!(move_report["direction"], "relaxed");
        assert_eq!(
            store.effective_mode("fixture").expect("effective")["mode"],
            "enforce"
        );
        store
            .file(fixture_request_with_mode(
                &store,
                "R",
                "2b",
                3001,
                Mode::Allow,
                "refuse",
            ))
            .expect("correction request");
        let (_, reports) = store.triage_with_reports("R", &[json!({"id":"R:2b","action":"adjudicate","treatment":"allow","reason":"rubric wrong"})], "owner", "4").expect("correction label");
        assert_eq!(reports.len(), 1);
        assert_eq!(reports[0]["mode"], "audit");
        assert_eq!(
            store.effective_mode("fixture").expect("immediate audit")["mode"],
            "audit"
        );
        let report = store
            .correct_mode("fixture", "R:2b", "owner", "5")
            .expect("return to audit");
        assert_eq!(report["mode"], "audit");
        assert_eq!(report["correction_request"], "R:2b");
        assert_eq!(report["reason"], "rubric wrong");
        assert_eq!(
            store.effective_mode("fixture").expect("effective")["mode"],
            "audit"
        );
        let history = store.modes().expect("history");
        assert_eq!(
            history["classes"][0]["settings"]
                .as_array()
                .expect("settings")
                .len(),
            3
        );
        let (_, shapes) = store.list().expect("shape counts");
        assert_eq!(shapes["groups"][0]["requests"], 2);
        assert_eq!(shapes["groups"][0]["agreements"], 1);
        assert_eq!(shapes["groups"][0]["corrections"], 1);
        assert_eq!(shapes["groups"][0]["request_ids"], json!(["R:1a", "R:2b"]));
    }

    /// ´test:unit:mode-refusals-leave-protected-history-unchanged´
    #[test]
    fn mode_refusals_leave_protected_history_unchanged() {
        let fixture = Fixture::new();
        let store = fixture.store();
        assert_eq!(
            store
                .set_mode(
                    &ModeTarget::Loop,
                    Mode::Enforce,
                    "owner",
                    "below floor",
                    "1",
                    &[]
                )
                .expect_err("floor")
                .kind,
            "door-mode-floor-refusal"
        );
        assert!(
            !fixture
                .home
                .join(".config/loops/alpha/door-modes.json")
                .exists()
        );
        fixture.set_floor("allow");
        let store = fixture.store();
        store
            .set_mode(&ModeTarget::Loop, Mode::Audit, "owner", "first", "1", &[])
            .expect("first");
        let before =
            fs::read(fixture.home.join(".config/loops/alpha/door-modes.json")).expect("history");
        assert_eq!(
            store
                .set_mode(
                    &ModeTarget::Loop,
                    Mode::Enforce,
                    "owner",
                    "uncited",
                    "2",
                    &[]
                )
                .expect_err("uncited")
                .kind,
            "door-mode-evidence-refusal"
        );
        assert_eq!(
            store
                .set_mode(
                    &ModeTarget::Loop,
                    Mode::Enforce,
                    "owner",
                    "missing",
                    "2",
                    &["R:ff".to_owned()]
                )
                .expect_err("missing citation")
                .kind,
            "door-mode-evidence-refusal"
        );
        assert_eq!(
            store
                .correct_mode("fixture", "R:ff", "owner", "2")
                .expect_err("missing correction")
                .kind,
            "door-mode-evidence-refusal"
        );
        assert_eq!(
            fs::read(fixture.home.join(".config/loops/alpha/door-modes.json"))
                .expect("same history"),
            before
        );
        fixture.set_floor("audit");
        assert_eq!(
            fixture.store().modes().expect("historical floor readable")["revision"],
            1
        );
    }

    /// ´test:unit:mode-commands-and-linked-history-refuse-by-name´
    #[test]
    fn mode_commands_and_linked_history_refuse_by_name() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        for args in [
            vec!["set-mode", "alpha", "class", "fixture"],
            vec!["set-mode", "alpha", "loop", "audit", "owner"],
            vec!["correct-mode", "alpha", "fixture", "R:1a"],
        ] {
            assert_eq!(
                fixture
                    .command(&args, b"")
                    .expect_err("malformed mode usage")
                    .kind,
                "requests-usage"
            );
        }
        assert_eq!(
            fixture
                .command(&["modes", "alpha"], b"")
                .expect("empty history")["revision"],
            0
        );
        assert_eq!(
            fixture
                .command(
                    &["set-mode", "alpha", "loop", "allow", "owner", "row floor"],
                    b""
                )
                .expect("loop command")["mode"],
            "allow"
        );
        assert_eq!(
            fixture
                .command(
                    &[
                        "set-mode", "alpha", "class", "fixture", "audit", "owner", "first"
                    ],
                    b""
                )
                .expect("class command")["mode"],
            "audit"
        );
        assert_eq!(
            fixture.command(&["modes", "alpha"], b"").expect("history")["classes"][0]["class"],
            "fixture"
        );
        assert_eq!(
            fixture
                .command(
                    &[
                        "set-mode", "alpha", "class", "../other", "audit", "owner", "bad"
                    ],
                    b""
                )
                .expect_err("bad class")
                .kind,
            "door-mode-setting-refusal"
        );
        assert_eq!(
            fixture
                .command(
                    &["set-mode", "alpha", "loop", "unknown", "owner", "bad"],
                    b""
                )
                .expect_err("bad mode")
                .kind,
            "door-mode-setting-refusal"
        );
        assert_eq!(
            fixture
                .command(&["correct-mode", "alpha", "fixture", "R:ff", "owner"], b"")
                .expect_err("missing correction")
                .kind,
            "door-mode-evidence-refusal"
        );
        let path = fixture.home.join(".config/loops/alpha/door-modes.json");
        fs::remove_file(&path).expect("remove mode history");
        std::os::unix::fs::symlink("door-shapes.json", &path).expect("linked mode history");
        assert_eq!(
            fixture
                .command(&["modes", "alpha"], b"")
                .expect_err("linked history")
                .kind,
            "requests-record-refusal"
        );
    }

    /// ´test:unit:shape-record-counts-undecided-labels-and-actual-effects´
    #[test]
    fn shape_record_counts_undecided_labels_and_actual_effects() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let mut completed = fixture_request("R", "1a", 3000, Mode::Audit, "undecided").into_value();
        completed["effect"]["state"] = json!("completed");
        completed["effect"]["ref_check"] = json!("not-applicable");
        completed["effect"]["exit_status"] = json!(0);
        store
            .file(RequestRecord::decode(completed).expect("completed request"))
            .expect("file completed");
        let mut refused = fixture_request("R", "2b", 3001, Mode::Audit, "refuse").into_value();
        refused["effect"]["state"] = json!("refused");
        refused["effect"]["ref_check"] = json!("not-applicable");
        refused["effect"]["exit_status"] = json!(125);
        store
            .file(RequestRecord::decode(refused).expect("refused request"))
            .expect("file refused");
        store.triage("R", &[json!({"id":"R:1a","action":"adjudicate","treatment":"allow","reason":"owner answer"})], "owner", "2").expect("undecided label");
        let (_, shapes) = store.list().expect("shapes");
        let group = &shapes["groups"][0];
        assert_eq!(group["requests"], 2);
        assert_eq!(group["would_undecided"], 1);
        assert_eq!(group["would_refuse"], 1);
        assert_eq!(group["labels_after_undecided"], 1);
        assert_eq!(group["corrections"], 0);
        assert_eq!(group["effect_completed"], 1);
        assert_eq!(group["effect_refused"], 1);
    }

    /// ´test:unit:shape-contribution-deltas-match-independent-recount´
    #[test]
    #[allow(clippy::too_many_lines)] // All four transitions share the same independent recount.
    fn shape_contribution_deltas_match_independent_recount() {
        use execute_command::learning::{
            CheckedContributionRows, CheckedLabelRecording, CheckedLearnedRows,
            DoorLearnedHistoryRow, ShapeCounts,
        };
        use serde_json::Value;

        const COUNT_NAMES: [&str; 18] = [
            "requests",
            "would_allow",
            "would_refuse",
            "would_undecided",
            "would_refer",
            "labels_allow",
            "labels_refuse",
            "agreements",
            "corrections",
            "labels_after_undecided",
            "labels_after_refer",
            "effect_completed",
            "effect_refused",
            "effect_interrupted",
            "effect_not_started",
            "effect_incomplete",
            "effect_unknown",
            "effect_pending",
        ];

        fn shared_count(counts: &ShapeCounts, name: &str) -> i64 {
            let count = match name {
                "requests" => counts.requests,
                "would_allow" => counts.would_allow,
                "would_refuse" => counts.would_refuse,
                "would_undecided" => counts.would_undecided,
                "would_refer" => counts.would_refer,
                "labels_allow" => counts.labels_allow,
                "labels_refuse" => counts.labels_refuse,
                "agreements" => counts.agreements,
                "corrections" => counts.corrections,
                "labels_after_undecided" => counts.labels_after_undecided,
                "labels_after_refer" => counts.labels_after_refer,
                "effect_completed" => counts.effect_completed,
                "effect_refused" => counts.effect_refused,
                "effect_interrupted" => counts.effect_interrupted,
                "effect_not_started" => counts.effect_not_started,
                "effect_incomplete" => counts.effect_incomplete,
                "effect_unknown" => counts.effect_unknown,
                "effect_pending" => counts.effect_pending,
                _ => panic!("unknown fixture counter: {name}"),
            };
            i64::try_from(count).expect("bounded fixture count")
        }

        fn history(row: &RequestRecord, source_ordinal: u64) -> DoorLearnedHistoryRow<'_> {
            let value = row.value();
            DoorLearnedHistoryRow {
                filed_at: value["filed_at"].as_str().expect("validated filing time"),
                would_do: &value["would_do"],
                label: &value["label"],
                source_ordinal,
            }
        }

        fn workspace_effect_row(ending: &str) -> RequestRecord {
            use execute_command::workspace::{Envelope, Grant, canonical_digest, learned_key};

            let grant = Grant::decode(json!({
                "schema":1,"loop":"alpha","run":"R","node":"fixture-node",
                "workspace":"/work/R","baseline_env":[["PATH","/usr/bin"]],
                "resources":{},"shells":["/bin/sh"],
                "quick_policy_digest":"a".repeat(64),
                "blacklist_digest":"b".repeat(64),"executor_protocol":1
            }))
            .expect("fixture grant");
            let envelope = Envelope::decode(json!({
                "schema":3,"grant_digest":grant.digest().expect("grant digest"),
                "cwd":["checkout"],"execution":{"kind":"Argv","words":[b"custom".to_vec(),vec![255]]},
                "env_additions":[],"deadline_ms":1000
            }))
            .expect("fixture envelope");
            let digest = grant.quick_policy_digest.clone();
            let shape = learned_key("compute", &envelope, &grant, &digest)
                .expect("workspace shape")[2]
                .clone();
            let (reason, node_reason, outcome, output_bytes) = match ending {
                "refused" => (
                    "door-output-limit-refusal",
                    "node-output-limit",
                    json!({"kind":"Signalled","signal":15}),
                    1,
                ),
                "interrupted" => (
                    "door-disconnect-refusal",
                    "node-input-closed",
                    json!({"kind":"Signalled","signal":15}),
                    1,
                ),
                "not-started" => (
                    "door-workspace-not-started",
                    "node-input-closed",
                    json!({"kind":"TimedOut"}),
                    0,
                ),
                "incomplete" => (
                    "door-workspace-incomplete",
                    "node-output-incomplete",
                    json!({"kind":"Exited","code":0}),
                    1,
                ),
                "unknown" => (
                    "door-workspace-unknown",
                    "unobserved",
                    json!({"kind":"Unknown"}),
                    1,
                ),
                _ => panic!("unknown fixture effect: {ending}"),
            };
            let mut row = waiting("R", "1a", 3000, Mode::Audit).into_value();
            row["schema"] = json!(7);
            row["class"] = json!("compute");
            row["operation"] = json!("compute-workspace");
            row["shape_key"] = json!(shape);
            row["state"] = json!("observed");
            row["effect"]
                .as_object_mut()
                .expect("effect")
                .remove("bound");
            row["effect"]
                .as_object_mut()
                .expect("effect")
                .remove("output_bytes");
            row["effect"]["workspace"] = json!({
                "execution_digest":canonical_digest(&envelope.execution).expect("execution digest"),
                "context_digest":shape,"envelope":envelope,"grant":grant,
                "policy_revision":digest,"blacklist_revision":"black-1",
                "result":{"outcome":outcome,"wall_seconds":if ending == "unknown" { Value::Null } else { json!(0.0) },
                    "user_cpu_seconds":null,"system_cpu_seconds":null},
                "admission_wall_seconds":null,"steps":[]
            });
            row["effect"]["state"] = json!(ending);
            row["effect"]["reason"] = json!(reason);
            row["effect"]["ref_check"] = json!("not-applicable");
            row["effect"]["exit_status"] =
                row["effect"]["workspace"]["result"]["outcome"]["code"].clone();
            row["effect"]["workspace_node"] = json!({
                "node_reason":node_reason,"entry_version":"0.11.0","entry_version_differs":false,
                "output_incomplete":matches!(ending,"incomplete" | "unknown"),
                "child_started":if ending == "unknown" { Value::Null } else { json!(ending != "not-started") },
                "start_failure":null,"output_bytes":output_bytes,
                "result":row["effect"]["workspace"]["result"],
                "steps":row["effect"]["workspace"]["steps"],
                "ending":ending,
                "cause":match ending {
                    "not-started" | "interrupted" => Some("input-closed"),
                    "refused" => Some("output-limit"),
                    "incomplete" => Some("held-output"),
                    "unknown" => Some("route-incomplete"),
                    _ => None,
                },
                "door_cause":null
            });
            RequestRecord::decode(row).expect("validated workspace effect")
        }

        fn expected_count(request: Option<&RequestRecord>, name: &str) -> i64 {
            let Some(request) = request else {
                return 0;
            };
            let value = request.value();
            let prediction = value["would_do"]["decision"].as_str();
            let treatment = value["label"]["treatment"].as_str();
            let counted = match name {
                "requests" => true,
                "would_allow" => prediction == Some("allow"),
                "would_refuse" => prediction == Some("refuse"),
                "would_undecided" => prediction == Some("undecided"),
                "would_refer" => prediction == Some("refer"),
                "labels_allow" => treatment == Some("allow"),
                "labels_refuse" => treatment == Some("refuse"),
                "agreements" => matches!(
                    (prediction, treatment),
                    (Some("allow"), Some("allow")) | (Some("refuse"), Some("refuse"))
                ),
                "corrections" => matches!(
                    (prediction, treatment),
                    (Some("allow"), Some("refuse")) | (Some("refuse"), Some("allow"))
                ),
                "labels_after_undecided" => prediction == Some("undecided") && treatment.is_some(),
                "labels_after_refer" => prediction == Some("refer") && treatment.is_some(),
                "effect_pending" => value["effect"]["state"] == "pending",
                "effect_completed" => value["effect"]["state"] == "completed",
                "effect_refused" => value["effect"]["state"] == "refused",
                "effect_interrupted" => value["effect"]["state"] == "interrupted",
                "effect_not_started" => value["effect"]["state"] == "not-started",
                "effect_incomplete" => value["effect"]["state"] == "incomplete",
                "effect_unknown" => value["effect"]["state"] == "unknown",
                _ => panic!("unknown fixture counter: {name}"),
            };
            i64::from(counted)
        }

        fn recount(request: Option<&RequestRecord>) -> serde_json::Value {
            let rows = request.cloned().into_iter().collect();
            Store::shapes(&[("R".into(), 1, rows)]).expect("fixture recount")["groups"]
                .as_array()
                .and_then(|groups| groups.first().cloned())
                .unwrap_or(serde_json::Value::Null)
        }

        fn check_delta(
            before: Option<&RequestRecord>,
            after: Option<&RequestRecord>,
            before_source: u64,
            after_source: u64,
            records_label: bool,
            expected: &[(&str, i64)],
        ) {
            let after = after.expect("fixture has a proposed row");
            let prior = before.map(super::ShapeContribution::from_request);
            let next = super::ShapeContribution::from_request(after);
            let prior_recount = recount(before);
            let next_recount = recount(Some(after));
            let shared = super::checked_door_contribution(
                before,
                after,
                CheckedContributionRows {
                    before_mode_setting: None,
                    after_mode_setting: None,
                },
                CheckedLearnedRows {
                    before: before.map(|row| history(row, before_source)),
                    after: history(after, after_source),
                    label_recording: if records_label {
                        CheckedLabelRecording::NewlyRecordedLabel {
                            request_id: after.id(),
                            history_ordinal: after_source,
                        }
                    } else {
                        CheckedLabelRecording::NoNewLabel
                    },
                    prior_group: None,
                    available: false,
                    group_count: None,
                    index_bytes: None,
                    retirement: false,
                },
            )
            .expect("shared contribution from validated rows");
            let target = &shared.record.new_shape.shape;
            assert_eq!(
                target.class,
                after.value()["class"].as_str().expect("class")
            );
            assert_eq!(
                target.operation,
                after.value()["operation"].as_str().expect("operation")
            );
            assert_eq!(
                target.shape_key,
                after.value()["shape_key"].as_str().expect("shape key")
            );
            assert_eq!(shared.record.new_shape.member.request_id, after.id());
            assert_eq!(shared.record.new_summary.targets.run, after.run());
            if let Some(before) = before {
                let old = shared.record.old_shape.as_ref().expect("old shape target");
                assert_eq!(
                    old.shape.class,
                    before.value()["class"].as_str().expect("old class")
                );
                assert_eq!(
                    old.shape.operation,
                    before.value()["operation"].as_str().expect("old operation")
                );
                assert_eq!(
                    old.shape.shape_key,
                    before.value()["shape_key"].as_str().expect("old shape key")
                );
            }
            if after.value()["label"].is_null() {
                assert!(shared.learned.new_evidence.is_none());
            } else {
                assert_eq!(
                    shared
                        .learned
                        .new_evidence
                        .as_ref()
                        .expect("labelled evidence")
                        .source_ordinal,
                    after_source,
                    "newly recorded labels move the source; other transitions retain it"
                );
            }
            for name in COUNT_NAMES {
                let difference = expected
                    .iter()
                    .find_map(|&(field, difference)| (field == name).then_some(difference))
                    .unwrap_or(0);
                let part = i64::from(next.counts.contains(&name))
                    - i64::from(prior.as_ref().is_some_and(|c| c.counts.contains(&name)));
                let counted = next_recount[name].as_i64().unwrap_or(0)
                    - prior_recount[name].as_i64().unwrap_or(0);
                let independent = expected_count(Some(after), name) - expected_count(before, name);
                let shared_delta = shared_count(&shared.record.new_shape.counts, name)
                    - shared
                        .record
                        .old_shape
                        .as_ref()
                        .map_or(0, |shape| shared_count(&shape.counts, name));
                assert_eq!(part, difference, "contribution delta for {name}");
                assert_eq!(shared_delta, difference, "shared contribution for {name}");
                assert_eq!(
                    independent, difference,
                    "independent fixture recount for {name}"
                );
                assert_eq!(counted, independent, "legacy shape record for {name}");
            }
        }

        let filed = fixture_request("R", "1a", 3000, Mode::Audit, "undecided");
        check_delta(
            None,
            Some(&filed),
            0,
            0,
            false,
            &[
                ("requests", 1),
                ("would_undecided", 1),
                ("effect_pending", 1),
            ],
        );

        let decided = fixture_request("R", "1a", 3000, Mode::Audit, "allow");
        check_delta(
            Some(&filed),
            Some(&decided),
            0,
            0,
            false,
            &[("would_undecided", -1), ("would_allow", 1)],
        );

        let fixture = Fixture::new();
        let store = fixture.store();
        store.file(decided.clone()).expect("file before correction");
        store
            .triage(
                "R",
                &[json!({"id":"R:1a","action":"adjudicate","treatment":"refuse","reason":"fixture correction"})],
                "owner",
                "2",
            )
            .expect("correction");
        let corrected = store.request("R:1a").expect("corrected row");
        check_delta(
            Some(&decided),
            Some(&corrected),
            0,
            1,
            true,
            &[("labels_refuse", 1), ("corrections", 1)],
        );

        let mut completed = fixture_request("R", "1a", 3000, Mode::Audit, "allow").into_value();
        completed["effect"]["state"] = json!("completed");
        completed["effect"]["ref_check"] = json!("not-applicable");
        completed["effect"]["exit_status"] = json!(0);
        let completed = RequestRecord::decode(completed).expect("completed effect fixture");
        let mut effected = corrected.value().clone();
        effected["effect"] = completed.value()["effect"].clone();
        let effected = RequestRecord::decode(effected).expect("effected correction");
        check_delta(
            Some(&corrected),
            Some(&effected),
            1,
            1,
            false,
            &[("effect_pending", -1), ("effect_completed", 1)],
        );

        let mut changed_key = decided.value().clone();
        changed_key["shape_key"] = json!("fixture:write");
        let changed_key = RequestRecord::decode(changed_key).expect("new shape key");
        check_delta(Some(&decided), Some(&changed_key), 0, 0, false, &[]);

        for (ending, counter) in [
            ("refused", "effect_refused"),
            ("interrupted", "effect_interrupted"),
            ("not-started", "effect_not_started"),
            ("incomplete", "effect_incomplete"),
            ("unknown", "effect_unknown"),
        ] {
            let row = workspace_effect_row(ending);
            check_delta(
                None,
                Some(&row),
                0,
                0,
                false,
                &[("requests", 1), ("would_allow", 1), (counter, 1)],
            );
        }

        let error = super::checked_door_contribution(
            Some(&corrected),
            &effected,
            CheckedContributionRows {
                before_mode_setting: None,
                after_mode_setting: None,
            },
            CheckedLearnedRows {
                before: Some(history(&corrected, 1)),
                after: history(&effected, 2),
                label_recording: CheckedLabelRecording::NoNewLabel,
                prior_group: None,
                available: false,
                group_count: None,
                index_bytes: None,
                retirement: false,
            },
        )
        .expect_err("unchanged label cannot move its source");
        assert_eq!(
            error,
            execute_command::learning::DoorContributionError::ProposedValueConflict
        );
    }

    /// ´test:unit:door-contribution-projection-classes-malformed-sides´
    #[test]
    fn door_contribution_projection_classes_malformed_sides() {
        use execute_command::learning::{ContributionSide, DoorContributionError};

        let mut malformed = fixture_request("R", "1a", 3000, Mode::Audit, "allow").into_value();
        malformed["effect"]["state"] = json!("unrecognized");
        assert!(RequestRecord::decode(malformed.clone()).is_err());
        assert_eq!(
            super::door_request_view(&malformed, ContributionSide::Committed).unwrap_err(),
            DoorContributionError::InvalidCommittedState
        );
        assert_eq!(
            super::door_request_view(&malformed, ContributionSide::Proposed).unwrap_err(),
            DoorContributionError::ProposedValueConflict
        );
    }

    fn assert_published_correction(store: &Store, pending: bool) {
        if std::env::var_os("SUPERLOOP_TEST_POLICY_DRIFT").is_some() {
            assert!(!store.loop_root.join("policy/snapshot.json").exists());
            return;
        }
        if std::env::var_os("SUPERLOOP_TEST_DIRECT_HOME").is_some() {
            let snapshot: serde_json::Value = serde_json::from_slice(
                &fs::read(store.loop_root.join("policy/snapshot.json"))
                    .expect("correction snapshot"),
            )
            .expect("snapshot shape");
            let effective = &snapshot["modes"]["value"]["effective"]["fixture"];
            assert_eq!(effective["mode"], "audit");
            assert_eq!(effective["correction_pending"] == true, pending);
        }
    }

    /// ´test:unit:failed-mode-publication-keeps-corrected-class-in-audit´
    #[test]
    fn failed_mode_publication_keeps_corrected_class_in_audit() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = if std::env::var_os("SUPERLOOP_TEST_DIRECT_HOME").is_some() {
            fixture.snapshot_store()
        } else {
            fixture.store()
        };
        let class = ModeTarget::class("fixture").expect("class");
        store
            .set_mode(
                &ModeTarget::Loop,
                Mode::Allow,
                "owner",
                "fixture floor",
                "1",
                &[],
            )
            .expect("loop first");
        store
            .set_mode(&class, Mode::Enforce, "owner", "fixture only", "2", &[])
            .expect("class first");
        store
            .file(fixture_request_with_mode(
                &store,
                "R",
                "1a",
                3000,
                Mode::Allow,
                "refuse",
            ))
            .expect("request");
        store
            .file(fixture_request_with_mode(
                &store,
                "R",
                "2b",
                3001,
                Mode::Allow,
                "allow",
            ))
            .expect("second worker");
        FAIL_MODE_WRITE.with(|fail| fail.set(true));
        let (_, reports) = store.triage_with_reports("R", &[json!({"id":"R:1a","action":"adjudicate","treatment":"allow","reason":"rubric wrong"})], "owner", "3").expect("label saved");
        assert_eq!(reports[0]["record"], "pending");
        let effective = store.effective_mode("fixture").expect("conservative mode");
        assert_eq!(effective["mode"], "audit");
        assert_eq!(effective["correction_pending"], true);
        assert_published_correction(&store, true);
        let held = File::open(&fixture.runs).expect("held runs");
        let retirement = store
            .retirement_guard("R", &held, true)
            .expect_err("pending correction blocks retirement");
        assert_eq!(retirement.kind, "retire-requests-pending");
        assert!(retirement.detail.contains("pending correction ids: R:1a"));
        assert!(retirement.detail.contains("requests correct-mode"));
        store
            .file(fixture_request_with_mode(
                &store,
                "R",
                "3c",
                3001,
                Mode::Allow,
                "allow",
            ))
            .expect("pending correction snapshot files at audit");
        assert_eq!(
            store.modes().expect("unchanged mode history")["classes"][0]["settings"][0]["mode"],
            "enforce"
        );
        let report = store
            .correct_mode("fixture", "R:1a", "owner", "4")
            .expect("reconcile correction");
        assert_eq!(report["changed"], true);
        if std::env::var_os("SUPERLOOP_TEST_POLICY_DRIFT").is_some() {
            assert_eq!(
                report["direct_policy"]["rule"],
                "execute-command-snapshot-custody"
            );
        }
        assert_published_correction(&store, false);
        assert_eq!(
            store.effective_mode("fixture").expect("recorded audit")["mode"],
            "audit"
        );
        store.triage("R", &[
            json!({"id":"R:2b","action":"adjudicate","treatment":"allow","reason":"answer"}),
            json!({"id":"R:3c","action":"adjudicate","treatment":"allow","reason":"answer"}),
        ], "owner", "5").expect("resolve remaining requests");
        let held = File::open(&fixture.runs).expect("held runs");
        store
            .retirement_guard("R", &held, true)
            .expect("reconciled correction admits retirement");
    }

    /// ´test:unit:marked-adjudication-corrects-fixture-class-before-answer´
    #[test]
    fn marked_adjudication_corrects_fixture_class_before_answer() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        let class = ModeTarget::class("fixture").expect("class");
        store
            .set_mode(
                &ModeTarget::Loop,
                Mode::Allow,
                "owner",
                "fixture floor",
                "1",
                &[],
            )
            .expect("loop first");
        store
            .set_mode(&class, Mode::Enforce, "owner", "fixture only", "2", &[])
            .expect("class first");
        store
            .file(fixture_request_with_mode(
                &store,
                "R",
                "1a",
                3000,
                Mode::Allow,
                "refuse",
            ))
            .expect("first worker");
        store
            .file(fixture_request_with_mode(
                &store,
                "R",
                "2b",
                3001,
                Mode::Allow,
                "allow",
            ))
            .expect("second worker");
        store
            .triage(
                "R",
                &[json!({"id":"R:1a","action":"mark","reason":"owner review"})],
                "owner",
                "3",
            )
            .expect("mark");
        let held = File::open(&fixture.runs).expect("held runs");
        let retirement = store
            .retirement_guard("R", &held, true)
            .expect_err("marked request still awaits adjudication");
        assert_eq!(retirement.kind, "retire-requests-pending");
        assert!(retirement.detail.contains("R:1a"));
        let review = store.review("R:1a", "4").expect("review");
        let review_id = review.value()["review"]["id"].as_str().expect("review id");
        let (answer, reports) = store
            .adjudicate_with_reports("R:1a", review_id, "allow", "rubric wrong", "owner", "5")
            .expect("adjudicate");
        assert_eq!(answer.value()["state"], "adjudicated");
        assert_eq!(reports[0]["mode"], "audit");
        assert_eq!(reports[0]["correction_request"], "R:1a");
        assert_eq!(
            store.effective_mode("fixture").expect("immediate audit")["mode"],
            "audit"
        );
    }

    /// ´test:unit:request-filing-refuses-a-different-mode-snapshot´
    #[test]
    fn request_filing_refuses_a_different_mode_snapshot() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        let class = ModeTarget::class("fixture").expect("class");
        store
            .set_mode(
                &ModeTarget::Loop,
                Mode::Allow,
                "owner",
                "fixture floor",
                "1",
                &[],
            )
            .expect("loop first");
        store
            .set_mode(&class, Mode::Enforce, "owner", "fixture only", "2", &[])
            .expect("class first");
        for (nonce, worker) in [("1a", 3000), ("2b", 3001)] {
            assert_eq!(
                store
                    .file(fixture_request("R", nonce, worker, Mode::Allow, "allow"))
                    .expect_err("stale snapshot")
                    .kind,
                "requests-record-refusal"
            );
        }
        assert!(!fixture.run_file("R").exists());
        store
            .file(fixture_request_with_mode(
                &store,
                "R",
                "1a",
                3000,
                Mode::Allow,
                "allow",
            ))
            .expect("current snapshot");
    }

    /// ´test:unit:whole-batch-refusal-writes-nothing´
    #[test]
    fn whole_batch_refusal_writes_nothing() {
        let fixture = Fixture::new();
        let store = fixture.store();
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("file first");
        store
            .file(waiting("R", "2b", 3001, Mode::Audit))
            .expect("file second");
        let before_run = fs::read(fixture.run_file("R")).expect("run bytes");
        let before_shapes = fs::read(fixture.shape_file()).expect("shape bytes");
        let failure = store.triage("R", &[
            json!({"id":"R:1a","action":"adjudicate","treatment":"allow","reason":"evidence"}),
            json!({"id":"R:missing","action":"mark","reason":"review"}),
        ], "owner", "2").expect_err("whole batch");
        assert_eq!(failure.kind, "requests-batch-refusal");
        assert_eq!(
            fs::read(fixture.run_file("R")).expect("run after"),
            before_run
        );
        assert_eq!(
            fs::read(fixture.shape_file()).expect("shapes after"),
            before_shapes
        );
        assert_eq!(
            store.request("R:1a").expect("first").value()["state"],
            "waiting"
        );
    }

    /// ´test:unit:second-review-invalidates-old-id-and-one-request-adjudicates´
    #[test]
    fn second_review_invalidates_old_id_and_one_request_adjudicates() {
        let fixture = Fixture::new();
        let store = fixture.store();
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("file first");
        store
            .file(waiting("S", "2b", 3001, Mode::Audit))
            .expect("file second");
        store
            .triage(
                "R",
                &[json!({"id":"R:1a","action":"mark","reason":"owner review"})],
                "owner",
                "2",
            )
            .expect("mark");
        let first = store.review("R:1a", "3").expect("first review");
        let old = first.value()["review"]["id"]
            .as_str()
            .expect("old id")
            .to_owned();
        let second = store.review("R:1a", "4").expect("second review");
        let current = second.value()["review"]["id"].as_str().expect("current id");
        assert_ne!(old, current);
        assert_eq!(
            store
                .adjudicate("R:1a", &old, "allow", "evidence", "owner", "5")
                .expect_err("stale review")
                .kind,
            "requests-review-id-refusal"
        );
        let done = store
            .adjudicate("R:1a", current, "allow", "evidence", "owner", "5")
            .expect("adjudicate one");
        assert_eq!(done.value()["state"], "adjudicated");
        assert_eq!(
            store.request("S:2b").expect("other request").value()["state"],
            "waiting"
        );
        let (_, shapes) = store.list().expect("shape reader");
        assert_eq!(shapes["groups"][0]["labels_allow"], 1);
        assert_eq!(
            shapes["groups"][0]["settings"][0]["class"]["evidence"],
            "first setting from row"
        );
    }

    /// ´test:unit:stale-shape-read-is-pure-and-changing-command-repairs´
    #[test]
    fn stale_shape_read_is_pure_and_changing_command_repairs() {
        let fixture = Fixture::new();
        let store = fixture.store();
        assert_eq!(
            store.request("bad").expect_err("bad id").kind,
            "requests-request-refusal"
        );
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("file");
        assert_eq!(
            store.request("R:ff").expect_err("missing").kind,
            "requests-request-refusal"
        );
        fs::write(fixture.shape_file(), b"{}").expect("change shape");
        let failed = json!({"phase":"withdrawal-failed","run":"S","reason":"fixture","rollback":"failed","at_unix_ns":1});
        let journal = json!({"schema":2,"latest":{"withdrawal-failed":failed}});
        let attempt_path = fixture
            .home
            .join(".config/loops/alpha/door-requests-attempt.json");
        fs::write(
            &attempt_path,
            serde_json::to_vec(&journal).expect("journal"),
        )
        .expect("old attempt");
        fs::set_permissions(&attempt_path, fs::Permissions::from_mode(0o600))
            .expect("attempt mode");
        let (_, shapes, stale) = store.list_with_status().expect("derived shape in memory");
        assert!(stale);
        assert_eq!(shapes["groups"][0]["requests"], 1);
        assert_eq!(
            fixture.command(&["status", "alpha"], b"").expect("status")["shape_record"],
            "stale"
        );
        assert_eq!(
            fixture.command(&["list", "alpha"], b"").expect("list")["shape_record"],
            "stale"
        );
        assert_eq!(fs::read(fixture.shape_file()).expect("stale bytes"), b"{}");
        assert_eq!(store.request("R:1a").expect("read request").id(), "R:1a");
        assert_eq!(fs::read(fixture.shape_file()).expect("still stale"), b"{}");
        store
            .triage(
                "R",
                &[json!({"id":"R:1a","action":"mark","reason":"review"})],
                "owner",
                "2",
            )
            .expect("changing repair");
        let saved: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.shape_file()).expect("repaired bytes"))
                .expect("shape JSON");
        assert_eq!(saved["groups"][0]["requests"], 1);
        let attempt: serde_json::Value = serde_json::from_slice(
            &fs::read(
                fixture
                    .home
                    .join(".config/loops/alpha/door-requests-attempt.json"),
            )
            .expect("repair attempt"),
        )
        .expect("attempt JSON");
        assert_eq!(attempt["latest"]["repaired"]["phase"], "repaired");
        assert_eq!(attempt["latest"]["withdrawal-failed"], failed);
    }

    fn judgement_listing_fixture() -> Fixture {
        let fixture = Fixture::new();
        fixture.set_floor("enforce");
        let setting = crate::requests::ModeSetting::first(
            Mode::Enforce,
            Mode::Enforce,
            "owner",
            "fixture",
            "1",
        )
        .expect("mode");
        let store = fixture.store();
        for nonce in ["1a", "2b", "3c"] {
            let mut value = waiting("R", nonce, 3000, Mode::Enforce).into_value();
            value["mode"] = json!("enforce");
            value["class_setting"] = setting.value().clone();
            value["loop_setting"] = setting.value().clone();
            value["state"] = json!("observed");
            value["effect"]["state"] = json!("completed");
            value["effect"]["reason"] = json!("door-complete");
            value["effect"]["exit_status"] = json!(0);
            value["effect"]["ref_check"] = json!("admitted");
            value["effect"]["queue_wall_seconds"] = json!(0.25);
            value["effect"]["mediation_wall_seconds"] = json!(0.5);
            value["effect"]["compute_wall_seconds"] = json!(1.5);
            store
                .file(RequestRecord::decode(value).expect("admitted record"))
                .expect("file");
        }
        let mut outcome = crate::door::agent::RunnerOutcome::referral(
            "timeout",
            "fixture",
            std::time::Instant::now(),
        );
        outcome.status = "verdict".to_owned();
        outcome.verdict = "allow".to_owned();
        outcome.wall_ms = 125;
        outcome.observations = json!({"agent_calls":1,"children_reaped":true});
        store
            .record_agent(
                "R:2b",
                &outcome,
                Some(&"a".repeat(64)),
                Some("fixture"),
                None,
            )
            .expect("measured judgement");
        outcome.observations = serde_json::Value::Null;
        store
            .record_agent("R:3c", &outcome, None, Some("fixture"), None)
            .expect("unmeasured judgement");
        fixture
    }

    /// ´test:unit:owner-read-holds-one-store-snapshot-and-pending-narrows-rows´
    #[test]
    fn owner_read_holds_one_store_snapshot_and_pending_narrows_rows() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let waiting_row = waiting("R", "1a", 3000, Mode::Audit);
        let finished_row = waiting("R", "2b", 3000, Mode::Audit);
        let mut effect = finished_row.value()["effect"].clone();
        effect["state"] = json!("completed");
        effect["reason"] = json!("door-complete");
        effect["exit_status"] = json!(0);
        effect["ref_check"] = json!("not-applicable");
        store.file(waiting_row).expect("pending row");
        store.file(finished_row).expect("finished row");
        store
            .triage(
                "R",
                &[json!({"id":"R:2b","action":"adjudicate",
            "treatment":"allow","reason":"known"})],
                "superloop",
                "2",
            )
            .expect("label");
        store.record_effect("R:2b", effect).expect("effect");
        for args in [
            &["status", "alpha"][..],
            &["list", "alpha"][..],
            &["list", "alpha", "--pending"][..],
            &["list", "alpha", "--state", "waiting"][..],
        ] {
            READ_ACQUISITIONS.with(|count| count.set(0));
            let result = fixture.command(args, b"").expect("owner read");
            assert_eq!(READ_ACQUISITIONS.with(std::cell::Cell::get), 1, "{args:?}");
            if args.ends_with(&["--pending"]) {
                assert_eq!(result["requests"].as_array().expect("rows").len(), 1);
                assert_eq!(result["door_judgements"][0]["source_id"], "R:1a");
                assert_eq!(result["decisions"].as_array().expect("decisions").len(), 1);
            }
        }
    }

    /// ´test:unit:request-listings-expose-admitted-judgements-without-mutation´
    #[test]
    fn request_listings_expose_admitted_judgements_without_mutation() {
        fn files(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
            let mut result = std::collections::BTreeMap::new();
            for entry in fs::read_dir(root).expect("directory") {
                let entry = entry.expect("entry");
                if entry.file_type().expect("type").is_dir() {
                    result.extend(files(&entry.path()));
                } else if entry.file_type().expect("type").is_file() {
                    // A read may take a scheduler ticket; it must not change custody.
                    if entry.file_name().to_str().is_some_and(|name| {
                        name == super::queue::TURN_LOCK || name == super::queue::TURN_STATE
                    }) {
                        continue;
                    }
                    result.insert(entry.path(), fs::read(entry.path()).expect("bytes"));
                }
            }
            result
        }
        let fixture = judgement_listing_fixture();
        let store = fixture.store();
        let root = fixture.permission_registry.parent().expect("whole fixture");
        let before = files(root);
        for args in [
            vec!["list", "alpha"],
            vec!["list", "alpha", "--pending"],
            vec!["status", "alpha"],
            vec!["list", "alpha", "--state", "observed"],
            vec!["wait", "alpha", "--state", "observed", "--timeout", "30"],
        ] {
            let result = fixture.command(&args, b"").expect("read-only listing");
            let rows = result["door_judgements"].as_array().expect("judgements");
            assert_eq!(rows.len(), 3);
            for (index, id) in ["R:1a", "R:2b", "R:3c"].into_iter().enumerate() {
                let row = rows
                    .iter()
                    .find(|row| row["source_id"] == id)
                    .expect("source");
                // Fixed SHA-256 vectors for b"door\0alpha\0R:...", independent
                // of the collection_id implementation that produced the row.
                assert_eq!(
                    row["id"],
                    [
                        "ac5a2e5c5cacd8d42768dca36c5895a3acdfe3c2662c60627efef415ee51ce2a",
                        "cfb45d028aafa9d72c8aa619477a34d37545555699f38b8e0808ec66e7600a61",
                        "eb6d4f27a8835599e56de2a5dce3de168f7fec237bf80766ed4163b1b770c884",
                    ][index]
                );
                let native = store.request(id).expect("retained record");
                for key in crate::requests::judgement::KEYS {
                    assert_eq!(row[key], native.value()[key], "{id}: {key}");
                }
                assert_eq!(row["effect"], native.value()["effect"]);
                assert_eq!(row["agent_calls"], [json!(0), json!(1), json!(null)][index]);
                assert_eq!(
                    row["agent_calls_source"],
                    ["fast-lane-provenance", "runner-observation", "unmeasured"][index]
                );
            }
            if args == ["list", "alpha"] {
                let common = result["requests"].as_array().expect("common summaries");
                assert_eq!(common.len(), 3);
                assert!(
                    common
                        .iter()
                        .all(|row| row["kind"] == "door-after-effect" && row["state"] == "filed")
                );
            }
            assert_eq!(
                files(root),
                before,
                "{} mutates custody or helper state",
                args.join(" ")
            );
        }
    }

    /// ´test:unit:commands-cover-forms-batches-and-state-filter´
    #[test]
    fn commands_cover_forms_batches_and_state_filter() {
        let fixture = Fixture::new();
        let store = fixture.store();
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("first");
        store
            .file(waiting("R", "2b", 3001, Mode::Audit))
            .expect("second");
        assert_eq!(
            fixture.command(&["status", "alpha"], b"").expect("status")["shapes"]["groups"][0]["requests"],
            2
        );
        assert_eq!(
            fixture
                .command(&["list", "alpha", "--state", "waiting"], b"")
                .expect("filtered list")["requests"]
                .as_array()
                .expect("rows")
                .len(),
            2
        );
        assert_eq!(
            fixture
                .command(&["list", "alpha", "--state", "marked"], b"")
                .expect("empty filter")["requests"]
                .as_array()
                .expect("rows")
                .len(),
            0
        );
        assert_eq!(
            fixture.command(&["list", "alpha"], b"").expect("list")["requests"]
                .as_array()
                .expect("rows")
                .len(),
            2
        );
        let marked = json!([{"id":"R:1a","action":"mark","reason":"review"}]);
        assert_eq!(
            fixture
                .command(
                    &["triage", "alpha", "R"],
                    &serde_json::to_vec(&marked).expect("batch")
                )
                .expect("triage")["changed"],
            1
        );
        assert_eq!(
            fixture
                .command(&["list", "alpha", "--state", "marked"], b"")
                .expect("marked list")["requests"]
                .as_array()
                .expect("rows")
                .len(),
            1
        );
        let reviewed = fixture
            .command(&["review", "alpha", "R:1a"], b"")
            .expect("review");
        let review_id = reviewed["review"]["id"].as_str().expect("review id");
        assert_eq!(
            fixture
                .command(
                    &[
                        "adjudicate",
                        "alpha",
                        "R:1a",
                        review_id,
                        "allow",
                        "evidence"
                    ],
                    b""
                )
                .expect("adjudicate")["state"],
            "adjudicated"
        );
        assert_eq!(
            fixture
                .command(&["list", "alpha", "--state", "adjudicated"], b"")
                .expect("adjudicated list")["requests"]
                .as_array()
                .expect("rows")
                .len(),
            1
        );
    }

    /// ´test:unit:requests-wait-immediate-run-and-usage´
    #[test]
    fn requests_wait_immediate_run_and_usage() {
        use std::io::Write as _;
        use std::time::{Duration, Instant};

        let fixture = Fixture::new();
        let store = fixture.store();
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("waiting request");
        store
            .file(waiting("S", "2b", 3001, Mode::Audit))
            .expect("other run");

        let read_started = Instant::now();
        let rows = store.list_run("R").expect("one read iteration");
        let read_wall = read_started.elapsed();
        writeln!(
            std::io::stderr(),
            "requests_wait_read_iteration_seconds={:.6}",
            read_wall.as_secs_f64()
        )
        .expect("read wall report");
        assert_eq!(rows.len(), 1);

        let (waited, clock) = super::with_fixture_lock_clock(|| {
            fixture
                .command(&["wait", "alpha", "--run", "R"], b"")
                .expect("immediate wait")
        });
        assert_eq!(
            clock.waited.get(),
            Duration::ZERO,
            "immediate request wait credits no pause"
        );
        assert_eq!(waited["requests"].as_array().expect("rows").len(), 1);
        assert_eq!(waited["requests"][0]["run"], "R");
        assert_eq!(waited["shape_record"], "current");
        assert_eq!(
            fixture.command(&["wait", "alpha"], b"").expect("all runs"),
            fixture
                .command(&["list", "alpha", "--state", "waiting"], b"")
                .expect("matching list")
        );
        for args in [
            vec!["wait", "alpha", "--state", "unknown"],
            vec!["wait", "alpha", "--timeout", "601"],
            vec!["wait", "alpha", "--timeout", "-1"],
            vec!["wait", "alpha", "--run", "bad/name"],
            vec!["wait", "alpha", "--state", "waiting", "--state", "waiting"],
        ] {
            assert_eq!(
                fixture.command(&args, b"").expect_err("usage").kind,
                "requests-usage"
            );
        }
    }

    /// ´test:unit:requests-wait-timeout-has-no-rows-and-a-refusal´
    #[test]
    fn requests_wait_timeout_has_no_rows_and_a_refusal() {
        use std::io::Write as _;
        use std::time::{Duration, Instant};

        let fixture = Fixture::new();
        let args = ["wait", "alpha", "--run", "R", "--timeout", "1"].map(str::to_owned);
        let mut input = &b""[..];
        let mut output = Vec::new();
        let started = Instant::now();
        let (error, clock) = super::with_fixture_lock_clock(|| {
            crate::requests::commands::run(&fixture.home, &args, &mut input, &mut output)
                .expect_err("timeout refusal")
        });
        let wall = started.elapsed();
        writeln!(
            std::io::stderr(),
            "requests_wait_timeout_seconds={:.6}",
            wall.as_secs_f64()
        )
        .expect("timeout wall report");
        assert_eq!(error.kind, "requests-wait-timeout");
        assert_eq!(error.status, 1);
        assert_eq!(error.detail, "no waiting requests before timeout");
        assert_eq!(output, Vec::<u8>::new());
        assert_eq!(
            clock.waited.get(),
            Duration::from_secs(1),
            "request wait consumes exactly its timeout credit"
        );
    }

    /// The historical test name identifies an ordering case: the writer keeps
    /// its lock until reader contention, then the reader sees the commit.
    /// This does not prove a minimum writer duration or reader promptness.
    ///
    /// # Panics
    /// Panics only if fixture setup or synchronized writer/reader assertions fail.
    /// ´test:unit:request-reader-outlasts-slow-writer-sync´
    #[test]
    fn request_reader_outlasts_slow_writer_sync() {
        use std::time::Duration;
        let fixture = Fixture::new();
        let writer = fixture.store();
        writer
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("initial request");
        let reader = fixture.store();
        let snapshot = crate::home::snapshot_private_home().expect("fixture anchors");
        let (sync_tx, sync_rx) = std::sync::mpsc::channel();
        let (read_tx, read_rx) = std::sync::mpsc::channel();
        std::thread::scope(|scope| {
            let writer = scope.spawn(move || {
                let _guard =
                    crate::home::activate_private_snapshot(snapshot).expect("writer anchors");
                super::BEFORE_LEAF_SYNC.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move || {
                        sync_tx.send(()).expect("sync reached under exclusive lock");
                        read_rx
                            .recv_timeout(Duration::from_secs(120))
                            .expect("reader contended");
                    }));
                });
                writer
                    .file(waiting("R", "2b", 3000, Mode::Audit))
                    .expect("writer committed");
            });
            sync_rx
                .recv_timeout(Duration::from_secs(120))
                .expect("writer reached sync");
            super::BEFORE_READER_LOCK_SLEEP.with(|hook| {
                *hook.borrow_mut() =
                    Some(Box::new(move || read_tx.send(()).expect("reader signal")));
            });
            let rows = reader
                .list_run("R")
                .expect("reader waits for the writer commit");
            assert_eq!(
                rows.len(),
                2,
                "reader observes the writer commit after contention"
            );
            writer.join().expect("writer joined");
        });
    }

    /// # Panics
    /// Panics only if fixture setup or the bounded contention assertions fail.
    /// ´test:unit:request-reader-refuses-after-lock-bound´
    #[test]
    fn request_reader_refuses_after_lock_bound() {
        use std::time::Duration;
        assert_eq!(super::READER_LOCK_WAIT, Duration::from_secs(15));
        let reader_bound = Duration::from_millis(300);
        super::READER_LOCK_WAIT_OVERRIDE.set(Some(reader_bound));
        let fixture = Fixture::new();
        let store = fixture.store();
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("request");
        let _lock = store.fixture_exclusive_lock().expect("writer lock");
        let (result, clock) = super::with_fixture_lock_clock(|| store.list_run("R"));
        let error = result.expect_err("reader bound");
        assert!(super::is_lock_contention(&error), "{}", error.line());
        assert_eq!(
            clock.waited.get(),
            reader_bound,
            "configured reader wait credit"
        );
        let (result, clock) = super::with_fixture_lock_clock(|| {
            store.list_run_until("R", super::lock_retry_now() + Duration::from_millis(100))
        });
        let error = result.expect_err("caller bound");
        assert!(super::is_lock_contention(&error));
        assert_eq!(
            clock.waited.get(),
            Duration::from_millis(100),
            "caller wait credit"
        );
        super::READER_LOCK_WAIT_OVERRIDE.set(None);
    }

    /// # Panics
    /// Panics only if listing loses its bound, retry evidence or read-only behavior.
    /// ´test:unit:requests-list-bounded-contention-is-read-only´
    #[test]
    fn requests_list_bounded_contention_is_read_only() {
        use std::time::{Duration, Instant};
        fn files(root: &Path) -> std::collections::BTreeMap<PathBuf, Vec<u8>> {
            let mut result = std::collections::BTreeMap::new();
            for entry in fs::read_dir(root).expect("fixture directory") {
                let entry = entry.expect("fixture entry");
                let kind = entry.file_type().expect("fixture type");
                if kind.is_dir() {
                    result.extend(files(&entry.path()));
                } else if kind.is_file() {
                    // A read may take a scheduler ticket; it must not change custody.
                    if entry.file_name().to_str().is_some_and(|name| {
                        name == super::queue::TURN_LOCK || name == super::queue::TURN_STATE
                    }) {
                        continue;
                    }
                    result.insert(entry.path(), fs::read(entry.path()).expect("fixture bytes"));
                }
            }
            result
        }
        assert_eq!(super::READER_LOCK_WAIT, Duration::from_secs(15));
        for suffix in [vec![], vec!["--pending"], vec!["--state", "waiting"]] {
            for release in [true, false] {
                let fixture = Fixture::new();
                let store = fixture.store();
                store
                    .file(waiting("R", "1a", 3000, Mode::Audit))
                    .expect("request");
                let snapshot_root = fixture.permission_registry.parent().expect("fixture root");
                let before = files(snapshot_root);
                let lock = store.fixture_exclusive_lock().expect("writer lock");
                let mut held = Some(lock);
                if release {
                    let lock = held.take().expect("release guard");
                    AFTER_READER_LOCK_CONTENTION.with(|hook| {
                        *hook.borrow_mut() = Some(Box::new(move || drop(lock)));
                    });
                }
                // Release is signalled by observed contention, not elapsed wall.
                // Keep the production allowance for setup under a loaded node;
                // only the expiry case needs a shortened wait.
                let bound = if release {
                    super::READER_LOCK_WAIT
                } else {
                    Duration::from_millis(300)
                };
                super::READER_LOCK_WAIT_OVERRIDE.set(Some(bound));
                let args: Vec<_> = ["list", "alpha"]
                    .into_iter()
                    .chain(suffix.iter().copied())
                    .map(str::to_owned)
                    .collect();
                let mut output = Vec::new();
                let started = Instant::now();
                let result = super::channel::with_test_client(
                    super::test_helper::binary(),
                    &fixture.permission_registry,
                    || {
                        crate::requests::commands::run(
                            &fixture.home,
                            &args,
                            &mut &b""[..],
                            &mut output,
                        )
                    },
                );
                let wall = started.elapsed();
                super::READER_LOCK_WAIT_OVERRIDE.set(None);
                if release {
                    result.expect("listing succeeds after release");
                    let value: serde_json::Value =
                        serde_json::from_slice(&output).expect("listing JSON");
                    assert_eq!(value["decisions"][0]["id"], "R:1a");
                    AFTER_READER_LOCK_CONTENTION.with(|hook| assert!(hook.borrow().is_none()));
                } else {
                    let error = result.expect_err("listing expires");
                    assert_eq!(error.kind, "requests-record-refusal");
                    assert!(super::is_lock_contention(&error));
                    assert!(error.detail.contains("wait_seconds="));
                    assert!(error.detail.contains("listing_elapsed_seconds="));
                    assert!(error.detail.contains("holder_request_id=unknown"));
                    assert!(error.detail.contains(
                        "retry requests list after the active request releases the lock"
                    ));
                    assert_eq!(output, Vec::<u8>::new());
                    assert!(wall >= bound);
                }
                drop(held);
                assert_eq!(files(snapshot_root), before);
            }
        }
    }

    /// # Panics
    /// Panics only if fixture setup or the renewed-budget read fails.
    /// ´test:unit:request-reader-renews-budget-per-read´
    #[test]
    fn request_reader_renews_budget_per_read() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        use std::time::{Duration, Instant};
        let fixture = Fixture::new();
        let store = fixture.store().with_reader_budget(Duration::from_secs(1));
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("request");
        std::thread::sleep(Duration::from_millis(1200));
        let lock = store.fixture_exclusive_lock().expect("writer lock");
        let started = Instant::now();
        let error = store
            .list_run_until("R", started)
            .expect_err("expired explicit deadline");
        assert!(super::is_lock_contention(&error));
        let (contended_tx, contended_rx) = std::sync::mpsc::channel();
        let fired = Arc::new(AtomicBool::new(false));
        let observed = Arc::clone(&fired);
        AFTER_READER_LOCK_CONTENTION.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                observed.store(true, Ordering::Relaxed);
                contended_tx.send(()).expect("reader contention");
            }));
        });
        std::thread::scope(|scope| {
            let holder = scope.spawn(move || {
                contended_rx
                    .recv_timeout(Duration::from_secs(5))
                    .expect("reader started");
                drop(lock);
            });
            assert_eq!(
                store.list_run("R").expect("read with renewed budget").len(),
                1
            );
            assert!(
                fired.load(Ordering::Relaxed),
                "reader contention hook fired"
            );
            holder.join().expect("writer released");
        });
    }

    /// ´test:unit:requests-wait-retries-reader-lock-contention´
    #[test]
    fn requests_wait_retries_reader_lock_contention() {
        use std::sync::mpsc;
        use std::time::Duration;

        let fixture = Fixture::new();
        fixture
            .store()
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("waiting request");
        let lock = fixture
            .store()
            .fixture_exclusive_lock()
            .expect("exclusive request lock");
        let (missed_tx, missed_rx) = mpsc::channel();
        let (timed_out_tx, timed_out_rx) = mpsc::channel();
        let snapshot = crate::home::snapshot_private_home().expect("private fixture anchors");
        std::thread::scope(|scope| {
            let home = &fixture.home;
            let waiter = scope.spawn(move || {
                super::READER_LOCK_WAIT_OVERRIDE.set(Some(Duration::from_millis(300)));
                let _guard = crate::home::activate_private_snapshot(snapshot)
                    .expect("activate fixture anchors on waiter");
                AFTER_READER_LOCK_CONTENTION.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move || {
                        missed_tx.send(()).expect("first contention signal");
                    }));
                });
                AFTER_READER_LOCK_TIMEOUT.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move || {
                        timed_out_tx.send(()).expect("reader timeout signal");
                    }));
                });
                let args = ["wait", "alpha", "--run", "R", "--timeout", "6"].map(str::to_owned);
                let mut input = &b""[..];
                let mut output = Vec::new();
                crate::requests::commands::run(home, &args, &mut input, &mut output)
                    .expect("wait succeeds after lock release");
                serde_json::from_slice::<serde_json::Value>(&output).expect("wait JSON")
            });
            missed_rx.recv().expect("waiter met exclusive lock");
            timed_out_rx
                .recv_timeout(Duration::from_secs(5))
                .expect("contended reader refusal occurred");
            drop(lock);
            let result = waiter.join().expect("waiter joined");
            assert_eq!(result["requests"].as_array().expect("rows").len(), 1);
            assert_eq!(result["requests"][0]["run"], "R");
        });
    }

    /// ´test:unit:requests-wait-unread-timeout-names-lock-contention´
    #[test]
    fn requests_wait_unread_timeout_names_lock_contention() {
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        let fixture = Fixture::new();
        fixture
            .store()
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("waiting request");
        let lock = fixture
            .store()
            .fixture_exclusive_lock()
            .expect("exclusive request lock");
        let (missed_tx, missed_rx) = mpsc::channel();
        let snapshot = crate::home::snapshot_private_home().expect("private fixture anchors");
        std::thread::scope(|scope| {
            let home = &fixture.home;
            let waiter = scope.spawn(move || {
                let _guard = crate::home::activate_private_snapshot(snapshot)
                    .expect("activate fixture anchors on waiter");
                AFTER_READER_LOCK_CONTENTION.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move || {
                        missed_tx.send(()).expect("contention signal");
                    }));
                });
                let args = ["wait", "alpha", "--run", "R", "--timeout", "1"].map(str::to_owned);
                let mut input = &b""[..];
                let mut output = Vec::new();
                let started = Instant::now();
                let error = crate::requests::commands::run(home, &args, &mut input, &mut output)
                    .expect_err("unread timeout");
                (error, output, started.elapsed())
            });
            missed_rx.recv().expect("waiter met exclusive lock");
            let (error, output, wall) = waiter.join().expect("waiter joined");
            assert_eq!(error.kind, "requests-wait-timeout");
            assert_eq!(error.status, 1);
            assert!(
                error
                    .detail
                    .starts_with("no read completed before timeout: request lock:")
            );
            assert_eq!(output, Vec::<u8>::new());
            assert!(wall <= Duration::from_secs(1 + 2 + 1));
            drop(lock);
        });
    }

    /// ´test:unit:requests-wait-keeps-non-contention-record-refusal´
    #[test]
    fn requests_wait_keeps_non_contention_record_refusal() {
        let fixture = Fixture::new();
        fixture
            .store()
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("waiting request");
        fs::set_permissions(
            fixture.home.join(".config/loops/alpha/door-requests.lock"),
            fs::Permissions::from_mode(0o644),
        )
        .expect("corrupt lock mode");
        let args = ["wait", "alpha", "--run", "R", "--timeout", "1"].map(str::to_owned);
        let mut input = &b""[..];
        let mut output = Vec::new();
        let error = crate::requests::commands::run(&fixture.home, &args, &mut input, &mut output)
            .expect_err("record refusal");
        assert_eq!(error.kind, "requests-record-refusal");
        assert_eq!(error.status, 2);
        assert!(
            error
                .detail
                .contains("door-requests.lock owner, mode or size differs")
        );
        assert_eq!(output, Vec::<u8>::new());
    }

    fn dense_wait_fixture() -> (Fixture, usize, usize) {
        use super::MAX_RUN_BYTES;

        let fixture = Fixture::new();
        fixture
            .store()
            .file(waiting("R", "1", 3000, Mode::Audit))
            .expect("create request lock");
        let store = fixture.store();
        let padding = "x".repeat(1000);
        let mut total_requests = 0;
        let mut total_bytes = 0;
        for index in 0..64 {
            let run = match index {
                0 => "R".to_owned(),
                1 => "S".to_owned(),
                _ => format!("N{index:02}"),
            };
            if index > 1 {
                let path = fixture.runs.join(format!(".launch-{run}"));
                fs::create_dir(&path).expect("run custody");
                fs::set_permissions(&path, fs::Permissions::from_mode(0o700))
                    .expect("run custody mode");
            }
            let count = if index == 0 { 2048 } else { 227 };
            total_requests += count;
            let requests = (0..count)
                .map(|row| {
                    let mut value =
                        waiting(&run, &format!("{:x}", row + 1), 3000, Mode::Audit).into_value();
                    value["would_do"]["reason"] = json!(padding);
                    value["class_setting"]["evidence"] = json!(padding);
                    value["loop_setting"]["evidence"] = json!(padding);
                    value
                })
                .collect::<Vec<_>>();
            let bytes = serde_json::to_vec(&json!({"schema":1,"run":run,
                "revision":1,"requests":requests}))
            .expect("run bytes");
            assert!(
                bytes.len() <= MAX_RUN_BYTES,
                "run {run} is too large: {}",
                bytes.len()
            );
            total_bytes += bytes.len();
            store
                .fixture_replace_run_bytes(&run, &bytes)
                .expect("dense run record");
        }
        (fixture, total_requests, total_bytes)
    }

    /// ´test:unit:requests-wait-measures-loop-wide-read-at-representative-size´
    #[test]
    #[ignore = "explicit 64-run read measurement"]
    fn requests_wait_measures_loop_wide_read_at_representative_size() {
        use std::io::Write as _;
        use std::time::Instant;

        let (fixture, count, bytes) = dense_wait_fixture();
        assert_eq!(count, 16_349);
        let store = fixture.store();
        for iteration in 0..3 {
            let started = Instant::now();
            let (rows, _, _) = store.list_with_status().expect("loop-wide read");
            writeln!(
                std::io::stderr(),
                "requests_wait_loop_read_iteration={iteration} seconds={:.6} runs=64 requests={count} bytes={bytes}",
                started.elapsed().as_secs_f64(),
            )
            .expect("read wall report");
            assert_eq!(rows.len(), count);
        }
    }

    fn staggered_reader_hooks(
        index: usize,
        acquired: std::sync::mpsc::Sender<usize>,
        release: std::sync::mpsc::Receiver<()>,
        paused: std::sync::mpsc::Sender<usize>,
        resume: std::sync::mpsc::Receiver<()>,
    ) {
        use crate::requests::commands::{WAIT_TEST_HOLD, WAIT_TEST_PAUSE};
        use std::time::Duration;
        AFTER_READER_LOCK_ACQUIRED.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move || {
                acquired.send(index).expect("shared hold acquired");
                release
                    .recv_timeout(Duration::from_secs(120))
                    .expect("release shared hold");
            }));
        });
        WAIT_TEST_HOLD.with(|hold| hold.set(Some(Duration::from_millis(500))));
        WAIT_TEST_PAUSE.with(|hook| {
            *hook.borrow_mut() = Some(Box::new(move |pause| {
                assert_eq!(
                    pause,
                    Duration::from_secs(1),
                    "slow reads must back off twice their hold, not a fixed 200 ms"
                );
                paused
                    .send(index)
                    .expect("reader released lock for backoff");
                resume
                    .recv_timeout(Duration::from_secs(120))
                    .expect("writer used the shared gap");
            }));
        });
    }

    /// ´test:unit:requests-wait-two-staggered-readers-leave-writer-gap´
    #[test]
    fn requests_wait_two_staggered_readers_leave_writer_gap() {
        use std::sync::mpsc;
        use std::time::Duration;

        let fixture = Fixture::new();
        drop(
            fixture
                .store()
                .fixture_exclusive_lock()
                .expect("create request lock"),
        );
        let (acquired_tx, acquired_rx) = mpsc::channel();
        let (paused_tx, paused_rx) = mpsc::channel();
        // The command deadline and channel bounds detect a stuck fixture; the
        // claim uses event order and a synthetic hold, never scheduler latency.
        let wait_args = ["wait", "alpha", "--state", "waiting", "--timeout", "600"];
        std::thread::scope(|scope| {
            let mut waiters = Vec::new();
            let mut releases = Vec::new();
            let mut resumes = Vec::new();
            for index in 0..2 {
                let snapshot = crate::home::snapshot_private_home().expect("waiter anchors");
                let home = &fixture.home;
                let acquired = acquired_tx.clone();
                let paused = paused_tx.clone();
                let (release_tx, release_rx) = mpsc::channel();
                let (resume_tx, resume_rx) = mpsc::channel();
                releases.push(release_tx);
                resumes.push(resume_tx);
                waiters.push(scope.spawn(move || {
                    let _guard =
                        crate::home::activate_private_snapshot(snapshot).expect("waiter anchors");
                    staggered_reader_hooks(index, acquired, release_rx, paused, resume_rx);
                    let args = wait_args.map(str::to_owned);
                    let mut output = Vec::new();
                    crate::requests::commands::run(home, &args, &mut &b""[..], &mut output)
                        .expect("writer request wakes waiter");
                    let waited: serde_json::Value =
                        serde_json::from_slice(&output).expect("wait response");
                    assert_eq!(waited["requests"][0]["run"], "S");
                }));
                // Reader two starts only after reader one holds the shared lock;
                // reader one cannot release until both have signalled acquisition.
                assert_eq!(
                    acquired_rx
                        .recv_timeout(Duration::from_secs(120))
                        .expect("reader holds lock"),
                    index
                );
            }
            let (contended_tx, contended_rx) = mpsc::channel();
            let store = fixture.store();
            let snapshot = crate::home::snapshot_private_home().expect("writer anchors");
            let writer = scope.spawn(move || {
                let _guard =
                    crate::home::activate_private_snapshot(snapshot).expect("writer anchors");
                super::AFTER_WRITER_LOCK_CONTENTION.with(|hook| {
                    *hook.borrow_mut() = Some(Box::new(move || {
                        contended_tx.send(()).expect("writer contended");
                    }));
                });
                store
                    .file(waiting("S", "ffff", 3000, Mode::Audit))
                    .expect("writer completed in reader gap");
            });
            contended_rx
                .recv_timeout(Duration::from_secs(120))
                .expect("writer attempted while both readers held locks");
            for (index, release) in releases.into_iter().enumerate() {
                release.send(()).expect("release reader in order");
                assert_eq!(
                    paused_rx
                        .recv_timeout(Duration::from_secs(120))
                        .expect("reader entered backoff"),
                    index
                );
            }
            writer
                .join()
                .expect("writer used the gap before readers resumed");
            for resume in resumes {
                resume.send(()).expect("resume reader");
            }
            for waiter in waiters {
                waiter.join().expect("waiter joined");
            }
        });
    }

    /// ´test:unit:requests-wait-two-loop-readers-leave-writer-gap´
    #[test]
    #[ignore = "explicit 64-run two-waiter measurement"]
    fn requests_wait_two_loop_readers_leave_writer_gap() {
        use std::io::Write as _;
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        let (fixture, count, bytes) = dense_wait_fixture();
        assert_eq!(count, 16_349);
        let (reading_tx, reading_rx) = mpsc::channel();
        let snapshots = [
            crate::home::snapshot_private_home().expect("first waiter anchors"),
            crate::home::snapshot_private_home().expect("second waiter anchors"),
        ];
        std::thread::scope(|scope| {
            let mut waiters = Vec::new();
            for snapshot in snapshots {
                let reading_tx = reading_tx.clone();
                let home = &fixture.home;
                waiters.push(scope.spawn(move || {
                    let _guard = crate::home::activate_private_snapshot(snapshot)
                        .expect("activate fixture anchors on waiter");
                    AFTER_READER_LOCK_ACQUIRED.with(|hook| {
                        *hook.borrow_mut() = Some(Box::new(move || {
                            reading_tx.send(()).expect("reader lock signal");
                        }));
                    });
                    let args = ["wait", "alpha", "--state", "marked", "--timeout", "12"]
                        .map(str::to_owned);
                    let mut input = &b""[..];
                    let mut output = Vec::new();
                    let error =
                        crate::requests::commands::run(home, &args, &mut input, &mut output)
                            .expect_err("marked request absent");
                    assert_eq!(error.kind, "requests-wait-timeout");
                    assert_eq!(output, Vec::<u8>::new());
                }));
            }
            reading_rx
                .recv_timeout(Duration::from_secs(20))
                .expect("first reader acquired lock");
            reading_rx
                .recv_timeout(Duration::from_secs(20))
                .expect("second reader acquired lock");
            let started = Instant::now();
            fixture
                .store()
                .file(waiting("S", "ffff", 3000, Mode::Audit))
                .expect("writer completed beside two waiters");
            let wall = started.elapsed();
            writeln!(
                std::io::stderr(),
                "requests_wait_two_readers_writer_seconds={:.6} runs=64 requests={count} bytes={bytes}",
                wall.as_secs_f64()
            )
            .expect("writer wall report");
            assert!(wall < Duration::from_secs(15));
            for waiter in waiters {
                waiter.join().expect("waiter joined");
            }
        });
    }

    /// ´test:unit:requests-wait-publish-does-not-hold-the-writer-lock´
    #[test]
    fn requests_wait_publish_does_not_hold_the_writer_lock() {
        use std::io::Write as _;
        use std::sync::mpsc;
        use std::time::{Duration, Instant};

        let fixture = Fixture::new();
        let (started_tx, started_rx) = mpsc::channel();
        let snapshot = crate::home::snapshot_private_home().expect("private fixture anchors");
        std::thread::scope(|scope| {
            let home = &fixture.home;
            let waiter = scope.spawn(move || {
                let _guard = crate::home::activate_private_snapshot(snapshot)
                    .expect("activate fixture anchors on waiter");
                let args = ["wait", "alpha", "--run", "R", "--timeout", "5"].map(str::to_owned);
                let mut input = &b""[..];
                let mut output = Vec::new();
                started_tx.send(()).expect("start signal");
                crate::requests::commands::run(home, &args, &mut input, &mut output)
                    .expect("published request");
                serde_json::from_slice::<serde_json::Value>(&output).expect("wait JSON")
            });
            started_rx.recv().expect("waiter started");
            std::thread::sleep(Duration::from_millis(350));
            let publish_started = Instant::now();
            fixture
                .store()
                .file(waiting("R", "1a", 3000, Mode::Audit))
                .expect("writer completed while waiter ran");
            let publish_wall = publish_started.elapsed();
            let result = waiter.join().expect("waiter joined");
            let response_wall = publish_started.elapsed();
            writeln!(
                std::io::stderr(),
                "requests_wait_writer_seconds={:.6} requests_wait_publish_to_response_seconds={:.6}",
                publish_wall.as_secs_f64(),
                response_wall.as_secs_f64()
            )
            .expect("publication wall report");
            assert_eq!(result["requests"].as_array().expect("rows").len(), 1);
            // A loaded node may schedule the reader late; the 200 ms cadence
            // leaves 2.8 s for its read, the writer and scheduling.
            assert!(response_wall < Duration::from_secs(3));
            assert!(publish_wall < Duration::from_secs(3));
        });
    }

    /// ´test:unit:commands-refuse-usage-input-and-whole-batches´
    #[test]
    fn commands_refuse_usage_input_and_whole_batches() {
        let fixture = Fixture::new();
        let store = fixture.store();
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("first");
        store
            .file(waiting("R", "2b", 3001, Mode::Audit))
            .expect("second");
        for args in [
            vec!["unknown", "alpha"],
            vec!["list", "alpha", "--state", "bad"],
            vec!["triage", "alpha", "R", "extra"],
        ] {
            assert_eq!(
                fixture.command(&args, b"").expect_err("usage").kind,
                "requests-usage"
            );
        }
        for size in [65_537, 100_000] {
            let error = fixture
                .command(&["triage", "alpha", "R"], &vec![b' '; size])
                .expect_err("oversized batch");
            assert_eq!(error.kind, "requests-batch-refusal");
            assert_eq!(
                error.detail,
                "input exceeds cap of 65,536 bytes; at least 65,537 bytes received"
            );
        }
        for input in [b"not-json".to_vec(), b"{}".to_vec()] {
            assert_eq!(
                fixture
                    .command(&["triage", "alpha", "R"], &input)
                    .expect_err("batch input")
                    .kind,
                "requests-batch-refusal"
            );
        }
        let before = fs::read(fixture.run_file("R")).expect("before");
        for batch in [
            json!([]),
            json!([{"id":"R:1a","action":"mark","reason":"why"},{"id":"R:1a","action":"mark","reason":"why"}]),
            json!([{"id":"S:2b","action":"mark","reason":"why"}]),
        ] {
            assert_eq!(
                fixture
                    .command(
                        &["triage", "alpha", "R"],
                        &serde_json::to_vec(&batch).expect("batch")
                    )
                    .expect_err("whole batch")
                    .kind,
                "requests-batch-refusal"
            );
            assert_eq!(fs::read(fixture.run_file("R")).expect("unchanged"), before);
        }
    }

    /// ´test:unit:failed-shape-publication-withdraws-run-and-records-attempt´
    #[test]
    fn failed_shape_publication_withdraws_run_and_records_attempt() {
        let fixture = Fixture::new();
        let store = fixture.store();
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("first");
        let before = fs::read(fixture.run_file("R")).expect("before");
        FAIL_SHAPE_WRITE.with(|fail| fail.set(true));
        assert_eq!(
            store
                .file(waiting("R", "2b", 3001, Mode::Audit))
                .expect_err("forced shape failure")
                .kind,
            "requests-record-refusal"
        );
        assert_eq!(fs::read(fixture.run_file("R")).expect("restored"), before);
        assert_eq!(store.learned_status()["state"], "unavailable");
        let attempt: serde_json::Value = serde_json::from_slice(
            &fs::read(
                fixture
                    .home
                    .join(".config/loops/alpha/door-requests-attempt.json"),
            )
            .expect("attempt"),
        )
        .expect("JSON");
        assert_eq!(attempt["latest"]["withdrawn"]["phase"], "withdrawn");
        store
            .file(waiting("R", "2b", 3001, Mode::Audit))
            .expect("next filing repairs the interrupted index");
        assert_eq!(store.learned_status()["state"], "current");
    }

    /// ´test:unit:stored-floor-is-history-and-owner-worker-grants-refuse´
    #[test]
    fn stored_floor_is_history_and_owner_worker_grants_refuse() {
        let fixture = Fixture::new();
        let store = fixture.store();
        store
            .file(waiting("R", "1a", 3000, Mode::Audit))
            .expect("first");
        fixture.set_floor("allow");
        let newer = fixture.store();
        assert_eq!(newer.list().expect("old floor readable").0.len(), 1);
        newer
            .triage(
                "R",
                &[json!({"id":"R:1a","action":"mark","reason":"review"})],
                "owner",
                "2",
            )
            .expect("old floor triage");
        let reviewed = newer.review("R:1a", "3").expect("review");
        newer
            .adjudicate(
                "R:1a",
                reviewed.value()["review"]["id"].as_str().expect("id"),
                "allow",
                "evidence",
                "owner",
                "4",
            )
            .expect("old floor adjudication");
        for worker in [41001, nix::unistd::Uid::effective().as_raw()] {
            assert_eq!(
                newer
                    .file(waiting("S", "2b", worker, Mode::Allow))
                    .expect_err("worker grant")
                    .kind,
                "requests-record-refusal"
            );
        }
        let mut record: serde_json::Value =
            serde_json::from_slice(&fs::read(fixture.run_file("R")).expect("bytes")).expect("JSON");
        record["requests"][0]["worker_uid"] = json!(41001);
        fs::write(
            fixture.run_file("R"),
            serde_json::to_vec(&record).expect("bytes"),
        )
        .expect("changed record");
        assert_eq!(
            newer.list().expect_err("stored loop uid").kind,
            "requests-record-refusal"
        );
        record["requests"][0]["worker_uid"] = json!(nix::unistd::Uid::effective().as_raw());
        fs::write(
            fixture.run_file("R"),
            serde_json::to_vec(&record).expect("bytes"),
        )
        .expect("changed record");
        assert_eq!(
            newer.list().expect_err("stored owner uid").kind,
            "requests-record-refusal"
        );
    }

    /// ´test:unit:descriptor-reader-refuses-linked-custody´
    #[test]
    fn descriptor_reader_refuses_linked_custody() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let custody = fixture.runs.join(".launch-R");
        fs::remove_dir(&custody).expect("remove empty fixture custody");
        std::os::unix::fs::symlink(Path::new(".launch-S"), &custody).expect("linked custody");
        assert_eq!(
            store
                .file(waiting("R", "1a", 3000, Mode::Audit))
                .expect_err("linked custody")
                .kind,
            "requests-record-refusal"
        );
    }

    /// ´test:unit:mode-citations-refuse-every-non-agreeing-source´
    #[test]
    fn mode_citations_refuse_every_non_agreeing_source() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        store
            .file(fixture_request("R", "1a", 3000, Mode::Allow, "allow"))
            .expect("waiting");
        store
            .file(fixture_request("R", "2b", 3001, Mode::Allow, "refuse"))
            .expect("corrected");
        store
            .file(fixture_request("R", "3c", 3000, Mode::Allow, "undecided"))
            .expect("undecided");
        store
            .file(fixture_request("R", "5e", 3001, Mode::Allow, "allow"))
            .expect("agreement");
        let mut foreign = fixture_request("S", "4d", 3001, Mode::Allow, "allow").into_value();
        foreign["class"] = json!("other");
        store
            .file(RequestRecord::decode(foreign).expect("other class"))
            .expect("foreign");
        store.triage("R", &[
            json!({"id":"R:2b","action":"adjudicate","treatment":"allow","reason":"correction"}),
            json!({"id":"R:3c","action":"adjudicate","treatment":"allow","reason":"undecided"}),
            json!({"id":"R:5e","action":"adjudicate","treatment":"allow","reason":"agreement"}),
        ], "owner", "2").expect("R labels");
        store.triage("S", &[json!({"id":"S:4d","action":"adjudicate","treatment":"allow","reason":"other class"})], "owner", "2").expect("S label");
        store
            .set_mode(&ModeTarget::Loop, Mode::Allow, "owner", "floor", "3", &[])
            .expect("loop first");
        let class = ModeTarget::class("fixture").expect("class");
        store
            .set_mode(&class, Mode::Audit, "owner", "first", "3", &[])
            .expect("class first");
        let path = fixture.home.join(".config/loops/alpha/door-modes.json");
        let before = fs::read(&path).expect("history");
        for id in ["R:1a", "R:2b", "R:3c", "S:4d"] {
            let refusal = store
                .set_mode(
                    &class,
                    Mode::Enforce,
                    "owner",
                    "invalid label",
                    "4",
                    &[id.to_owned()],
                )
                .expect_err("non-agreeing citation");
            assert_eq!(refusal.kind, "door-mode-evidence-refusal", "{id}");
            assert_eq!(fs::read(&path).expect("unchanged history"), before);
        }
        let citations = vec!["R:5e".to_owned(); 33];
        assert_eq!(
            store
                .set_mode(&class, Mode::Enforce, "owner", "too many", "4", &citations)
                .expect_err("citation cap")
                .kind,
            "door-mode-evidence-refusal"
        );
        assert_eq!(
            store
                .correct_mode("fixture", "R:5e", "owner", "4")
                .expect_err("agreement is no correction")
                .kind,
            "door-mode-evidence-refusal"
        );
        let other = ModeTarget::class("other").expect("other target");
        assert_eq!(
            store
                .set_mode(
                    &other,
                    Mode::Audit,
                    "owner",
                    "first with citation",
                    "4",
                    &["S:4d".to_owned()]
                )
                .expect_err("first needs no label basis")
                .kind,
            "door-mode-evidence-refusal"
        );
        assert_eq!(fs::read(&path).expect("still unchanged"), before);
    }

    /// ´test:unit:mode-history-lock-and-first-settings-refuse-by-name´
    #[test]
    fn mode_history_lock_and_first_settings_refuse_by_name() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        let mut request = fixture_request("R", "1a", 3000, Mode::Allow, "refuse").into_value();
        request["mode"] = json!("enforce");
        request["class_setting"]["mode"] = json!("enforce");
        request["loop_setting"]["mode"] = json!("allow");
        store
            .file(RequestRecord::decode(request).expect("request"))
            .expect("file before settings");
        assert_eq!(
            store
                .effective_mode("fixture")
                .expect_err("no first settings")
                .kind,
            "door-mode-setting-refusal"
        );
        store.triage("R", &[json!({"id":"R:1a","action":"adjudicate","treatment":"allow","reason":"wrong rubric"})], "owner", "2").expect("label");
        store
            .set_mode(&ModeTarget::Loop, Mode::Allow, "owner", "first", "3", &[])
            .expect("loop first");
        assert_eq!(
            store
                .effective_mode("fixture")
                .expect_err("class first absent")
                .kind,
            "door-mode-setting-refusal"
        );
        assert_eq!(
            store
                .correct_mode("fixture", "R:1a", "owner", "4")
                .expect_err("correction without class first")
                .kind,
            "door-mode-setting-refusal"
        );
        assert_eq!(
            store
                .file(fixture_request("S", "2b", 3001, Mode::Allow, "allow"))
                .expect_err("file without class first")
                .kind,
            "door-mode-setting-refusal"
        );
        let state = fixture.home.join(".config/loops/alpha");
        fs::remove_file(state.join(LOCK_FILE)).expect("remove lock");
        assert_eq!(
            store.modes().expect_err("history without lock").kind,
            "door-mode-record-refusal"
        );
        assert_eq!(
            store
                .list_with_status()
                .expect_err("list without lock")
                .kind,
            "requests-record-refusal"
        );
        assert_eq!(
            store
                .request("R:1a")
                .expect_err("request without lock")
                .kind,
            "requests-record-refusal"
        );
    }

    /// ´test:unit:allow-correction-reports-rubric-row-and-row-floor-bounds-mode´
    #[test]
    fn allow_correction_reports_rubric_row_and_row_floor_bounds_mode() {
        let fixture = Fixture::new();
        fixture.set_floor("allow");
        let store = fixture.store();
        let class = ModeTarget::class("fixture").expect("class");
        store
            .set_mode(&ModeTarget::Loop, Mode::Allow, "owner", "first", "1", &[])
            .expect("loop");
        store
            .set_mode(&class, Mode::Allow, "owner", "first", "1", &[])
            .expect("class");
        store
            .file(fixture_request_with_mode(
                &store,
                "R",
                "1a",
                3000,
                Mode::Allow,
                "refuse",
            ))
            .expect("allow request");
        let (_, reports) = store.triage_with_reports("R", &[json!({"id":"R:1a","action":"adjudicate","treatment":"allow","reason":"rubric needs row"})], "owner", "2").expect("allow label");
        assert_eq!(reports[0]["action"], "rubric-row-needed");
        assert_eq!(reports[0]["changed"], false);
        assert_eq!(
            store.effective_mode("fixture").expect("still allow")["mode"],
            "allow"
        );
        assert_eq!(
            store
                .correct_mode("fixture", "R:1a", "owner", "3")
                .expect("report only")["action"],
            "rubric-row-needed"
        );
        fixture.set_floor("audit");
        let bounded = fixture.store();
        let effective = bounded
            .effective_mode("fixture")
            .expect("row bounds settings");
        assert_eq!(effective["mode"], "audit");
        assert_eq!(effective["floor"], "audit");
        assert_eq!(effective["floor_bounded"], true);
        bounded
            .file(fixture_request_with_mode(
                &bounded,
                "S",
                "2b",
                3001,
                Mode::Audit,
                "allow",
            ))
            .expect("bounded snapshot files");
    }

    /// ´test:unit:attempt-journal-refuses-each-invalid-shape-without-write´
    #[test]
    fn attempt_journal_refuses_each_invalid_shape_without_write() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let path = fixture.home.join(".config/loops/alpha").join(ATTEMPT_FILE);
        let event = json!({"phase":"repaired","run":null,"reason":"fixture","rollback":null,"at_unix_ns":1});
        for bytes in [
            b"not JSON".to_vec(),
            serde_json::to_vec(&json!({"schema":1,"latest":{}})).expect("schema one"),
            serde_json::to_vec(&json!({"schema":2,"latest":[]})).expect("latest list"),
            serde_json::to_vec(&json!({"schema":2,"latest":{"unknown":event}}))
                .expect("unknown phase"),
            serde_json::to_vec(&json!({"schema":2,"latest":{"repaired":{"phase":"repaired"}}}))
                .expect("invalid event"),
        ] {
            fs::write(&path, &bytes).expect("journal fixture");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("journal mode");
            assert_eq!(
                store
                    .record_attempt(event.clone())
                    .expect_err("invalid journal")
                    .kind,
                "requests-record-refusal"
            );
            assert_eq!(fs::read(&path).expect("unchanged journal"), bytes);
        }
    }

    /// ´test:unit:incomplete-attempt-refuses-cross-run-identifier´
    #[test]
    fn incomplete_attempt_refuses_cross_run_identifier() {
        let fixture = Fixture::new();
        let store = fixture.store();
        assert_eq!(
            store
                .record_incomplete("R", "S:1a", "fixture failure")
                .expect_err("cross-run incomplete")
                .kind,
            "requests-record-refusal"
        );
        assert!(
            !fixture
                .home
                .join(".config/loops/alpha")
                .join(ATTEMPT_FILE)
                .exists()
        );
    }
}

#[cfg(test)]
#[path = "workspace_tests.rs"]
mod workspace_tests;
