//! Arrival order beside the request lock; flock remains the custody authority.
//!
//! The owner-private state directory holds `door-requests-turn.lock` and
//! `door-requests-turn.json`, both writable only by the loop account. A short
//! metadata lock assigns tickets across processes. A reader waits behind older
//! writers; a writer waits behind older readers but never another writer's
//! intent. This gives both kinds a turn without trusting a crashed process to remove its intent: dead entries
//! are pruned on the next visit. Every ticket expires after ten seconds even
//! if removal fails; a waiting caller renews before half that lease elapses.
//! A valid read may outlive its ticket: the request flock still orders access
//! and the ticket never replaced it. A waiter not scheduled before its lease
//! expires loses its place in turn order, never its access to the request lock.
//! The installed service and direct request command do not enter another PID
//! namespace before opening this store; an externally launched caller may.
//! If a turn record, process observation, metadata lock or metadata write
//! fails, the caller reports that reason once and proceeds under flock alone.
//! A broken turn record never changes the custody checks on the request lock.

use std::collections::{BTreeMap, VecDeque};
use std::fs::{self, File};
use std::io::Write as _;
use std::os::fd::{AsRawFd as _, OwnedFd};
use std::path::Path;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use nix::errno::Errno;
use nix::fcntl::{OFlag, OpenHow, ResolveFlag, openat2};
use nix::sys::stat::{Mode as FileMode, SFlag, fchmod, fstat};
use serde::{Deserialize, Serialize};

use crate::error::LaneError;

use super::{problem, read_leaf, replace_leaf_without_sync};

pub(super) const TURN_LOCK: &str = "door-requests-turn.lock";
pub(super) const TURN_STATE: &str = "door-requests-turn.json";
const TURN_LIMIT: usize = 262_144;
const MAX_TICKETS: usize = 1024;
const TURN_LEASE_MS: u64 = 10_000;
const TURN_RENEW_MS: u64 = TURN_LEASE_MS / 2;
#[cfg(test)]
thread_local! {
    static FAIL_NEXT_REMOVAL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

type Key = (u64, u64);
type Waiters = BTreeMap<Key, VecDeque<Arc<()>>>;

pub(super) struct Queue {
    waiters: Mutex<Waiters>,
    changed: Condvar,
}

impl Queue {
    pub const fn new() -> Self {
        Self {
            waiters: Mutex::new(BTreeMap::new()),
            changed: Condvar::new(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Waiters> {
        // Retirement must work even after an unwinding owner poisoned the mutex.
        self.waiters.lock().unwrap_or_else(|error| {
            self.waiters.clear_poison();
            error.into_inner()
        })
    }

    pub fn join(&self, key: Key) -> Ticket<'_> {
        let token = Arc::new(());
        self.lock()
            .entry(key)
            .or_default()
            .push_back(Arc::clone(&token));
        Ticket {
            queue: self,
            key,
            token,
        }
    }
}

pub(super) struct Ticket<'a> {
    queue: &'a Queue,
    key: Key,
    token: Arc<()>,
}

impl Ticket<'_> {
    pub const fn key(&self) -> Key {
        self.key
    }

    fn first(&self, waiters: &Waiters) -> bool {
        waiters
            .get(&self.key)
            .and_then(VecDeque::front)
            .is_some_and(|token| Arc::ptr_eq(token, &self.token))
    }

    pub fn is_head(&self) -> bool {
        self.first(&self.queue.lock())
    }

    pub fn wait_turn(&self, bound: Duration) {
        // Checking while holding the mutex closes the notify-before-wait race.
        let waiters = self.queue.lock();
        let _waited = self
            .queue
            .changed
            .wait_timeout_while(waiters, bound, |rows| !self.first(rows))
            .unwrap_or_else(|error| {
                self.queue.waiters.clear_poison();
                error.into_inner()
            });
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        {
            let mut waiters = self.queue.lock();
            if let Some(rows) = waiters.get_mut(&self.key) {
                rows.retain(|token| !Arc::ptr_eq(token, &self.token));
                if rows.is_empty() {
                    waiters.remove(&self.key);
                }
            }
        }
        self.queue.changed.notify_all();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Access {
    Read,
    Write,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    number: u64,
    access: Access,
    pid: u32,
    start: u64,
    pid_namespace: String,
    boot: String,
    expires_ms: u64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SharedState {
    schema: u8,
    next: u64,
    entries: Vec<Entry>,
}

impl Default for SharedState {
    fn default() -> Self {
        Self {
            schema: 1,
            next: 1,
            entries: Vec::new(),
        }
    }
}

fn turn_error(detail: impl Into<String>) -> LaneError {
    problem(
        "requests-record-refusal",
        format!("request turn: {}", detail.into()),
    )
}

fn uptime_ms() -> Result<u64, LaneError> {
    let time = nix::time::clock_gettime(nix::time::ClockId::CLOCK_BOOTTIME)
        .map_err(|error| turn_error(error.to_string()))?;
    let seconds = u64::try_from(time.tv_sec()).map_err(|error| turn_error(error.to_string()))?;
    let nanos = u64::try_from(time.tv_nsec()).map_err(|error| turn_error(error.to_string()))?;
    seconds
        .checked_mul(1000)
        .and_then(|value| value.checked_add(nanos / 1_000_000))
        .ok_or_else(|| turn_error("monotonic clock overflow"))
}

fn boot_id() -> Result<String, LaneError> {
    fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|value| value.trim().to_owned())
        .map_err(|error| turn_error(format!("boot identity: {error}")))
}

fn pid_namespace() -> Result<String, LaneError> {
    fs::read_link("/proc/self/ns/pid")
        .map(|value| value.to_string_lossy().into_owned())
        .map_err(|error| turn_error(format!("pid namespace: {error}")))
}

fn process_start(pid: u32) -> Option<u64> {
    match superloop_cli_common::bound_roots::pid_live_from_proc(pid) {
        superloop_cli_common::bound_roots::ProcessObservation::Alive { start_ticks } => {
            Some(start_ticks)
        }
        _ => None,
    }
}

fn live(entry: &Entry, now: u64, boot: &str, namespace: &str) -> bool {
    live_with(entry, now, boot, namespace, &|pid| {
        superloop_cli_common::bound_roots::pid_live_from_proc(pid)
    })
}

fn live_with(
    entry: &Entry,
    now: u64,
    boot: &str,
    namespace: &str,
    observe: &impl Fn(u32) -> superloop_cli_common::bound_roots::ProcessObservation,
) -> bool {
    use superloop_cli_common::bound_roots::ProcessObservation;
    if entry.expires_ms <= now || entry.boot != boot || entry.pid_namespace != namespace {
        return entry.expires_ms > now && entry.boot == boot;
    }
    match observe(entry.pid) {
        ProcessObservation::Alive { start_ticks } => start_ticks == entry.start,
        ProcessObservation::Dead => false,
        // Keep the ticket's place until its bounded expiry when identity is uncertain.
        ProcessObservation::Unknown(_) => true,
    }
}

fn open_turn_lock(directory: &OwnedFd, owner: u32) -> Result<File, LaneError> {
    let open = |flags: OFlag| {
        let how = OpenHow::new()
            .flags(flags | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS);
        let how = if flags.contains(OFlag::O_CREAT) {
            how.mode(FileMode::from_bits_truncate(0o600))
        } else {
            how
        };
        openat2(directory, Path::new(TURN_LOCK), how)
    };
    let descriptor = match open(OFlag::O_RDWR) {
        Ok(file) => file,
        Err(Errno::ENOENT) => match open(OFlag::O_RDWR | OFlag::O_CREAT | OFlag::O_EXCL) {
            Ok(file) => {
                fchmod(&file, FileMode::from_bits_truncate(0o600))
                    .map_err(|error| turn_error(error.to_string()))?;
                file
            }
            Err(Errno::EEXIST) => {
                open(OFlag::O_RDWR).map_err(|error| turn_error(format!("{TURN_LOCK}: {error}")))?
            }
            Err(error) => return Err(turn_error(format!("{TURN_LOCK}: {error}"))),
        },
        Err(error) => return Err(turn_error(format!("{TURN_LOCK}: {error}"))),
    };
    let stat = fstat(&descriptor).map_err(|error| turn_error(error.to_string()))?;
    if SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT != SFlag::S_IFREG
        || stat.st_uid != owner
        || stat.st_mode & 0o7777 != 0o600
        || stat.st_nlink != 1
    {
        return Err(turn_error(
            "metadata lock owner, mode or link count differs",
        ));
    }
    Ok(File::from(descriptor))
}

#[allow(unsafe_code)]
fn metadata_lock(directory: &OwnedFd, owner: u32, deadline: Instant) -> Result<File, LaneError> {
    let file = open_turn_lock(directory, owner)?;
    loop {
        // SAFETY: the live descriptor and constant operation are valid flock inputs.
        if unsafe { nix::libc::flock(file.as_raw_fd(), nix::libc::LOCK_EX | nix::libc::LOCK_NB) }
            == 0
        {
            return Ok(file);
        }
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::WouldBlock {
            return Err(turn_error(error.to_string()));
        }
        if Instant::now() >= deadline {
            return Err(turn_error("metadata lock wait reached its bound"));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn with_state<R>(
    directory: &OwnedFd,
    owner: u32,
    deadline: Instant,
    action: impl FnOnce(&mut SharedState, u64) -> Result<(R, bool), LaneError>,
) -> Result<R, LaneError> {
    let _lock = metadata_lock(directory, owner, deadline)?;
    let mut state = read_leaf(directory, TURN_STATE, owner, TURN_LIMIT)?.map_or_else(
        || Ok(SharedState::default()),
        |bytes| {
            serde_json::from_slice::<SharedState>(&bytes)
                .map_err(|error| turn_error(format!("metadata record: {error}")))
        },
    )?;
    if state.schema != 1
        || state.entries.len() > MAX_TICKETS
        || state.entries.iter().any(|entry| entry.number >= state.next)
    {
        return Err(turn_error("metadata record fields differ"));
    }
    let now = uptime_ms()?;
    let boot = boot_id()?;
    let namespace = pid_namespace()?;
    let count = state.entries.len();
    let mut retained = Vec::with_capacity(state.entries.len());
    for entry in state.entries.drain(..) {
        if live(&entry, now, &boot, &namespace) {
            retained.push(entry);
        }
    }
    state.entries = retained;
    let (result, changed) = action(&mut state, now)?;
    if changed || state.entries.len() != count {
        let bytes = serde_json::to_vec(&state)
            .map_err(|error| turn_error(format!("metadata encode: {error}")))?;
        replace_leaf_without_sync(directory, TURN_STATE, &bytes, owner, TURN_LIMIT)?;
    }
    Ok(result)
}

#[derive(Debug)]
pub(super) struct SharedTicket {
    directory: OwnedFd,
    owner: u32,
    number: u64,
    access: Access,
}

impl SharedTicket {
    pub fn join(
        directory: &OwnedFd,
        owner: u32,
        access: Access,
        deadline: Instant,
    ) -> Result<Self, LaneError> {
        let directory =
            nix::unistd::dup(directory).map_err(|error| turn_error(error.to_string()))?;
        let number = with_state(&directory, owner, deadline, |state, now| {
            if state.entries.len() >= MAX_TICKETS {
                return Err(turn_error("too many active tickets"));
            }
            let number = state.next;
            state.next = state
                .next
                .checked_add(1)
                .ok_or_else(|| turn_error("ticket counter overflow"))?;
            state.entries.push(Entry {
                number,
                access,
                pid: std::process::id(),
                start: process_start(std::process::id())
                    .ok_or_else(|| turn_error("own process identity absent"))?,
                pid_namespace: pid_namespace()?,
                boot: boot_id()?,
                expires_ms: now.saturating_add(TURN_LEASE_MS),
            });
            Ok((number, true))
        })?;
        Ok(Self {
            directory,
            owner,
            number,
            access,
        })
    }

    pub fn ready(&self, deadline: Instant) -> Result<bool, LaneError> {
        with_state(&self.directory, self.owner, deadline, |state, now| {
            let index = state
                .entries
                .iter()
                .position(|entry| entry.number == self.number)
                .ok_or_else(|| turn_error("own waiting ticket expired"))?;
            let renew = state.entries[index].expires_ms.saturating_sub(now) <= TURN_RENEW_MS;
            if renew {
                state.entries[index].expires_ms = now.saturating_add(TURN_LEASE_MS);
            }
            let own_number = state.entries[index].number;
            let older = state.entries.iter().any(|entry| {
                entry.number < own_number
                    && match self.access {
                        Access::Read => entry.access == Access::Write,
                        Access::Write => entry.access == Access::Read,
                    }
            });
            Ok((!older, renew))
        })
    }

    pub fn renew_wait(&self, deadline: Instant) -> Result<(), LaneError> {
        with_state(&self.directory, self.owner, deadline, |state, now| {
            let own = state
                .entries
                .iter_mut()
                .find(|entry| entry.number == self.number)
                .ok_or_else(|| turn_error("own waiting ticket expired"))?;
            let renew = own.expires_ms.saturating_sub(now) <= TURN_RENEW_MS;
            if renew {
                own.expires_ms = now.saturating_add(TURN_LEASE_MS);
            }
            Ok(((), renew))
        })
    }
}

impl Drop for SharedTicket {
    fn drop(&mut self) {
        for attempt in 0..3 {
            let deadline = Instant::now() + Duration::from_secs(1);
            #[cfg(test)]
            let refused = FAIL_NEXT_REMOVAL.with(|fault| fault.replace(false));
            #[cfg(not(test))]
            let refused = false;
            let removed = if refused {
                Err(turn_error("fixture ticket removal refused"))
            } else {
                with_state(&self.directory, self.owner, deadline, |state, _| {
                    let before = state.entries.len();
                    state.entries.retain(|entry| entry.number != self.number);
                    Ok(((), state.entries.len() != before))
                })
            };
            match removed {
                Ok(()) => return,
                Err(error) if attempt == 2 => {
                    let report = serde_json::json!({"reason":error.detail,
                        "action":"ticket expires after ten seconds"});
                    let _written = writeln!(
                        std::io::stderr().lock(),
                        "door-request-turn-unavailable {report}"
                    );
                }
                Err(_) => std::thread::sleep(Duration::from_millis(20)),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Store, tests::Fixture};
    use super::*;
    use std::io::{BufRead, Read as _};
    use std::os::unix::fs::PermissionsExt as _;
    use std::process::{Child, Stdio};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::time::Instant;

    const HANG: Duration = Duration::from_secs(120);

    /// ´test:unit:request-writer-queue-retains-unknown-holder´
    #[test]
    fn request_writer_queue_retains_unknown_holder() {
        use superloop_cli_common::bound_roots::ProcessObservation;
        let entry = Entry {
            number: 1,
            access: Access::Write,
            pid: 42,
            start: 17,
            pid_namespace: String::from("pid:[1]"),
            boot: String::from("boot"),
            expires_ms: 100,
        };
        let check = |observation: ProcessObservation| {
            live_with(&entry, 50, "boot", "pid:[1]", &|_| observation.clone())
        };
        assert!(check(ProcessObservation::Alive { start_ticks: 17 }));
        assert!(!check(ProcessObservation::Dead));
        assert!(check(ProcessObservation::Unknown(String::from(
            "permission denied"
        ))));
        assert!(!live_with(&entry, 100, "boot", "pid:[1]", &|_| {
            ProcessObservation::Unknown(String::from("permission denied"))
        }));
    }

    fn receive<T>(rx: &Receiver<T>) -> T {
        rx.recv_timeout(HANG)
            .expect("fixture event before hang bound")
    }

    fn contender(
        store: &Store,
        number: usize,
        arrived: Sender<()>,
        acquired: Sender<usize>,
        resume: Option<Receiver<()>>,
    ) -> std::thread::JoinHandle<()> {
        let store = store.for_request(Instant::now() + HANG).unwrap();
        std::thread::spawn(move || {
            super::super::AFTER_WRITER_LOCK_CONTENTION.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(move || {
                    arrived.send(()).unwrap();
                    if let Some(resume) = resume {
                        receive(&resume);
                    }
                }));
            });
            let _guard = store.fixture_exclusive_lock().expect("ordered acquisition");
            acquired.send(number).unwrap();
        })
    }

    /// ´test:unit:request-writer-queue-orders-siblings-and-reacquisition´
    #[test]
    fn request_writer_queue_orders_siblings_and_reacquisition() {
        let fixture = Fixture::new();
        let store = fixture
            .store()
            .for_request(Instant::now() + HANG)
            .unwrap()
            .with_request_id("R:same");
        let held = store.fixture_exclusive_lock().unwrap();
        let (arrived, arrival) = mpsc::channel();
        let (acquired, order) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let first = contender(
            &fixture.store().with_request_id("R:same"),
            1,
            arrived.clone(),
            acquired.clone(),
            Some(paused),
        );
        receive(&arrival);
        // An unnamed writer and a sibling of the same request each get a ticket.
        let second = contender(&fixture.store(), 2, arrived.clone(), acquired.clone(), None);
        receive(&arrival);
        let third = contender(
            &fixture.store().with_request_id("R:same"),
            3,
            arrived,
            acquired.clone(),
            None,
        );
        receive(&arrival);
        drop(held);
        super::super::AFTER_WRITER_POLL.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |success| {
                assert!(!success, "releasing thread must not barge past paused head");
                resume.send(()).unwrap();
            }));
        });
        let again = store.fixture_exclusive_lock().unwrap();
        acquired.send(4).unwrap();
        drop(again);
        assert_eq!(
            (0..4).map(|_| receive(&order)).collect::<Vec<_>>(),
            [1, 2, 3, 4]
        );
        for thread in [first, second, third] {
            thread.join().unwrap();
        }
    }

    /// ´test:unit:request-writer-queue-drop-and-poison-retire-head´
    #[test]
    fn request_writer_queue_drop_and_poison_retire_head() {
        let queue = Queue::new();
        let first = queue.join((1, 1));
        let next = queue.join((1, 1));
        let independent = queue.join((1, 2));
        assert!(!next.is_head());
        assert!(independent.is_head(), "different inode has its own queue");
        std::thread::scope(|scope| {
            assert!(
                scope
                    .spawn(move || {
                        let _head = first;
                        panic!("owner unwinds with ticket");
                    })
                    .join()
                    .is_err()
            );
        });
        assert!(next.is_head(), "unwound head must retire");
        let last = queue.join((1, 1));
        assert!(
            std::panic::catch_unwind(|| {
                let _mutex = queue.lock();
                panic!("poison bookkeeping");
            })
            .is_err()
        );
        drop(next);
        assert!(last.is_head(), "poison must not prevent retirement");
        drop(last);
        drop(independent);
        assert!(queue.lock().is_empty(), "empty inode queues are removed");
    }

    /// ´test:unit:request-writer-queue-expiry-and-nesting-release-tickets´
    #[test]
    fn request_writer_queue_expiry_and_nesting_release_tickets() {
        let fixture = Fixture::new();
        let store = fixture.store();
        let held = store.fixture_exclusive_lock().unwrap();
        let (arrived, arrival) = mpsc::channel();
        let (acquired, order) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let first = contender(&fixture.store(), 1, arrived, acquired, Some(paused));
        receive(&arrival);
        // A non-head, nested caller expires independently of the paused head.
        super::super::WRITER_LOCK_WAIT_OVERRIDE.with(|v| v.set(Some(Duration::ZERO)));
        let error = store.fixture_exclusive_lock().unwrap_err();
        super::super::WRITER_LOCK_WAIT_OVERRIDE.with(|v| v.set(None));
        assert!(super::super::is_lock_contention(&error));
        drop(held);
        resume.send(()).unwrap();
        assert_eq!(receive(&order), 1);
        first.join().unwrap();
        drop(
            store
                .fixture_exclusive_lock()
                .expect("expired tail cannot wedge successor"),
        );
        // A head also expires while a separately opened lock is held.
        let held = store.fixture_exclusive_lock().unwrap();
        super::super::WRITER_LOCK_WAIT_OVERRIDE.with(|v| v.set(Some(Duration::ZERO)));
        let error = store.fixture_exclusive_lock().unwrap_err();
        super::super::WRITER_LOCK_WAIT_OVERRIDE.with(|v| v.set(None));
        assert!(super::super::is_lock_contention(&error));
        drop(held);
        drop(
            store
                .fixture_exclusive_lock()
                .expect("expired head cannot wedge successor"),
        );
    }

    /// ´test:unit:request-reader-defers-to-registered-writer-then-gets-a-turn´
    #[test]
    fn request_reader_defers_to_registered_writer_then_gets_a_turn() {
        let fixture = Fixture::new();
        let store = fixture.store();
        drop(store.fixture_exclusive_lock().expect("create request lock"));
        let held = store.lock(false).expect("first reader");
        let (pending, pending_rx) = mpsc::channel();
        let (release, release_rx) = mpsc::channel();
        let (order, order_rx) = mpsc::channel();
        let writer_store = fixture.store().for_request(Instant::now() + HANG).unwrap();
        let writer_order = order.clone();
        let writer = std::thread::spawn(move || {
            super::super::AFTER_WRITER_LOCK_CONTENTION.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(move || {
                    pending.send(()).expect("pending notification");
                }));
            });
            let guard = writer_store.fixture_exclusive_lock().expect("writer turn");
            writer_order.send("writer").expect("writer order");
            receive(&release_rx);
            drop(guard);
        });
        receive(&pending_rx);
        let (reader_state, state_rx) = mpsc::channel();
        let reader_store = fixture.store().for_request(Instant::now() + HANG).unwrap();
        let reader = std::thread::spawn(move || {
            let defers = reader_state.clone();
            super::super::BEFORE_READER_LOCK_SLEEP.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(move || {
                    defers.send("deferred").expect("reader state");
                }));
            });
            super::super::AFTER_READER_LOCK_ACQUIRED.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(move || {
                    reader_state.send("acquired").expect("reader state");
                }));
            });
            let guard = reader_store.lock(false).expect("reader turn");
            order.send("reader").expect("reader order");
            drop(guard);
        });
        assert_eq!(receive(&state_rx), "deferred");
        drop(held);
        assert_eq!(receive(&order_rx), "writer");
        release.send(()).expect("release writer");
        assert_eq!(receive(&order_rx), "reader");
        writer.join().expect("writer thread");
        reader.join().expect("reader thread");
    }

    /// ´test:unit:shared-writer-process-fixture´
    #[test]
    fn shared_writer_process_fixture() {
        let Some(home) = std::env::var_os("SUPERLOOP_TEST_TURN_HOME") else {
            return;
        };
        let store = Store::open(Path::new(&home), "alpha", true)
            .expect("child store")
            .for_request(Instant::now() + HANG)
            .expect("child deadline");
        super::super::AFTER_WRITER_LOCK_CONTENTION.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(|| {
                writeln!(std::io::stdout().lock(), "writer-pending").expect("pending output");
            }));
        });
        let guard = store.fixture_exclusive_lock().expect("child writer turn");
        writeln!(std::io::stdout().lock(), "writer-acquired").expect("acquired output");
        let mut release = [0];
        std::io::stdin()
            .read_exact(&mut release)
            .expect("parent releases writer");
        drop(guard);
    }

    fn read_until(reader: &mut impl BufRead, marker: &str) {
        let mut line = String::new();
        loop {
            line.clear();
            assert_ne!(
                reader.read_line(&mut line).expect("child output"),
                0,
                "{marker} absent"
            );
            if line.contains(marker) {
                return;
            }
        }
    }

    fn child_writer(home: &Path) -> (Child, std::io::BufReader<std::process::ChildStdout>) {
        let mut command = crate::fixture_exec::test_image_command(
            "requests::store::queue::tests::shared_writer_process_fixture",
        );
        let mut child = command
            .arg("--nocapture")
            .env("SUPERLOOP_TEST_TURN_HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("writer process");
        let mut output = std::io::BufReader::new(child.stdout.take().expect("writer output"));
        read_until(&mut output, "writer-pending");
        (child, output)
    }

    /// ´test:unit:request-turn-orders-reader-after-writer-across-processes´
    #[test]
    fn request_turn_orders_reader_after_writer_across_processes() {
        let fixture = Fixture::new();
        let store = fixture.store();
        drop(store.fixture_exclusive_lock().expect("create request lock"));
        let held = store.lock(false).expect("first reader");
        let (mut child, mut output) = child_writer(&fixture.home);
        let (reader_state, state_rx) = mpsc::channel();
        let reader_store = fixture.store().for_request(Instant::now() + HANG).unwrap();
        let reader = std::thread::spawn(move || {
            let deferred = reader_state.clone();
            super::super::BEFORE_READER_LOCK_SLEEP.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(move || {
                    deferred.send("deferred").expect("reader state");
                }));
            });
            super::super::AFTER_READER_LOCK_ACQUIRED.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(move || {
                    reader_state.send("acquired").expect("reader state");
                }));
            });
            let _guard = reader_store.lock(false).expect("reader after child writer");
        });
        assert_eq!(receive(&state_rx), "deferred");
        drop(held);
        read_until(&mut output, "writer-acquired");
        child
            .stdin
            .take()
            .expect("writer input")
            .write_all(&[1])
            .expect("release writer");
        assert!(child.wait().expect("writer exit").success());
        assert_eq!(receive(&state_rx), "acquired");
        reader.join().expect("reader thread");
    }

    /// ´test:unit:request-turn-discards-a-dead-writer-intent´
    #[test]
    fn request_turn_discards_a_dead_writer_intent() {
        let fixture = Fixture::new();
        let store = fixture.store();
        drop(store.fixture_exclusive_lock().expect("create request lock"));
        let _held = store.lock(false).expect("first reader");
        let (mut child, _output) = child_writer(&fixture.home);
        child.kill().expect("stop waiting writer");
        child.wait().expect("reap waiting writer");
        let _next = store.lock(false).expect("dead intent cannot bar a reader");
    }

    /// ´test:unit:request-turn-removal-retries-before-a-later-writer´
    #[test]
    fn request_turn_removal_retries_before_a_later_writer() {
        let fixture = Fixture::new();
        let store = fixture.store();
        drop(store.fixture_exclusive_lock().expect("create request lock"));
        let held = store.lock(false).expect("reader ticket");
        FAIL_NEXT_REMOVAL.with(|fault| fault.set(true));
        drop(held);
        let remaining = with_state(
            &store.state,
            store.owner,
            Instant::now() + HANG,
            |state, _| Ok((state.entries.len(), false)),
        )
        .expect("turn state after retry");
        assert_eq!(remaining, 0, "failed first removal was retried");
        drop(store.fixture_exclusive_lock().expect("later writer"));
    }

    /// ´test:unit:request-turn-never-makes-one-writer-wait-for-another-intent´
    #[test]
    fn request_turn_never_makes_one_writer_wait_for_another_intent() {
        let temp = tempfile::tempdir().expect("fixture directory");
        std::fs::set_permissions(temp.path(), std::fs::Permissions::from_mode(0o700))
            .expect("private fixture");
        let directory: OwnedFd = File::open(temp.path()).expect("state directory").into();
        let owner = nix::unistd::Uid::effective().as_raw();
        let deadline = Instant::now() + HANG;
        let first = SharedTicket::join(&directory, owner, Access::Write, deadline).unwrap();
        let next = SharedTicket::join(&directory, owner, Access::Write, deadline).unwrap();
        assert!(first.ready(deadline).unwrap());
        assert!(
            next.ready(deadline).unwrap(),
            "writer intent bars no writer"
        );
        let reader = SharedTicket::join(&directory, owner, Access::Read, deadline).unwrap();
        assert!(!reader.ready(deadline).unwrap());
        drop(first);
        drop(next);
        assert!(reader.ready(deadline).unwrap());
        let later_writer = SharedTicket::join(&directory, owner, Access::Write, deadline).unwrap();
        assert!(
            !later_writer.ready(deadline).unwrap(),
            "reader gets its turn"
        );
        drop(reader);
        assert!(later_writer.ready(deadline).unwrap());
    }

    /// ´test:unit:request-writer-queue-retains-ticket-across-attempts´
    #[test]
    fn request_writer_queue_retains_ticket_across_attempts() {
        let fixture = Fixture::new();
        let store = fixture.store().for_request(Instant::now() + HANG).unwrap();
        let held = store.fixture_exclusive_lock().unwrap();
        let first = fixture.store().for_request(Instant::now() + HANG).unwrap();
        let (expired, expiry) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let (acquired, order) = mpsc::channel();
        let sender = acquired.clone();
        let thread = std::thread::spawn(move || {
            super::super::WRITER_LOCK_WAIT_OVERRIDE.with(|v| v.set(Some(Duration::ZERO)));
            super::super::AFTER_WRITER_LOCK_TIMEOUT.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(move || {
                    expired.send(()).unwrap();
                    receive(&paused);
                }));
            });
            let _held = first.fixture_exclusive_lock().unwrap();
            sender.send(1).unwrap();
        });
        receive(&expiry);
        drop(held);
        super::super::AFTER_WRITER_POLL.with(|slot| {
            *slot.borrow_mut() = Some(Box::new(move |success| {
                assert!(!success, "retrying head must retain its arrival order");
                resume.send(()).unwrap();
            }));
        });
        let held = store.fixture_exclusive_lock().unwrap();
        acquired.send(2).unwrap();
        drop(held);
        assert_eq!([receive(&order), receive(&order)], [1, 2]);
        thread.join().unwrap();
    }
    /// ´test:unit:request-writer-queue-reopen-errors-and-panics-retire-ticket´
    #[test]
    fn request_writer_queue_reopen_errors_and_panics_retire_ticket() {
        use std::os::fd::AsRawFd as _;
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};
        for fault in ["mode", "open", "identity", "panic"] {
            let fixture = Fixture::new();
            let store = fixture.store();
            let held = store.fixture_exclusive_lock().unwrap();
            let lock = std::path::PathBuf::from(format!(
                "/proc/self/fd/{}",
                store.state_dir().as_raw_fd()
            ))
            .join(super::super::LOCK_FILE);
            let stat = std::fs::metadata(&lock).unwrap();
            let key = (stat.dev(), stat.ino());
            let change = lock.clone();
            super::super::WRITER_LOCK_WAIT_OVERRIDE.with(|v| v.set(Some(Duration::ZERO)));
            super::super::AFTER_WRITER_LOCK_TIMEOUT.with(|slot| {
                *slot.borrow_mut() = Some(Box::new(move || match fault {
                    "mode" => {
                        std::fs::set_permissions(change, std::fs::Permissions::from_mode(0o644))
                            .unwrap();
                    }
                    "open" => {
                        std::fs::remove_file(&change).unwrap();
                        symlink("absent", change).unwrap();
                    }
                    "identity" => {
                        std::fs::remove_file(&change).unwrap();
                        std::fs::write(&change, b"").unwrap();
                        std::fs::set_permissions(change, std::fs::Permissions::from_mode(0o600))
                            .unwrap();
                    }
                    _ => panic!("unwind retry chain"),
                }));
            });
            let waiter = store.for_request(Instant::now() + HANG).unwrap();
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                waiter.fixture_exclusive_lock()
            }));
            super::super::WRITER_LOCK_WAIT_OVERRIDE.with(|v| v.set(None));
            if fault == "panic" {
                assert!(result.is_err());
            } else {
                let error = result.unwrap().unwrap_err();
                assert!(
                    !super::super::is_lock_contention(&error),
                    "{fault}: {error:?}"
                );
                if fault == "identity" {
                    assert_eq!(error.detail, "request lock identity changed during retry");
                }
            }
            assert!(
                !super::super::WRITER_QUEUE.lock().contains_key(&key),
                "{fault} stranded ticket"
            );
            drop(held);
            std::fs::remove_file(&lock).unwrap();
            drop(
                store
                    .fixture_exclusive_lock()
                    .expect("successor after refused reopen"),
            );
        }
    }
}
