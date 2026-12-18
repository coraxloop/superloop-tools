//! Read driver locks and recorded roots beneath held run-directory descriptors.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::os::fd::AsRawFd as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use nix::errno::Errno;
use nix::fcntl::{OFlag, OpenHow, ResolveFlag, openat2};
use nix::sys::signal::kill;
use nix::unistd::Pid;
use serde_json::{Value, json};

/// Driver monitor locks recognized by run evidence and read-only monitors.
pub const DRIVER_LOCK_FILES: [&str; 3] = [CODEX_LOCK_FILE, CLAUDE_LOCK_FILE, AGY_LOCK_FILE];
pub const CODEX_LOCK_FILE: &str = ".codex-lane.lock";
pub const CLAUDE_LOCK_FILE: &str = ".claude-lane.lock";
pub const AGY_LOCK_FILE: &str = ".agy-lane.lock";

// Two decimal PIDs and their separators fit in far less than 4 KiB. This bound
// limits memory and read time if a loop replaces a driver lock.
const LOCK_MAX_BYTES: u64 = 4 * 1024;
// A 1 MiB record accommodates many absolute roots while bounding JSON parsing
// and memory use for every run in the directory inventory.
const RECORD_MAX_BYTES: u64 = 1024 * 1024;

/// Counts measured by the same scan that supplies the clearance verdict.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Counts {
    pub runs_scanned: usize,
    pub loop_owned_runs_scanned: usize,
    pub lane_drivers: usize,
}

/// The complete bound-roots result, retaining the command's original JSON and status.
pub struct Scan {
    pub report: Value,
    pub status: u8,
    pub counts: Counts,
}

/// Parse the two-PID driver lock format used by lifecycle and clearance readers.
pub fn parse_lock(bytes: &[u8]) -> Option<(u32, Option<u32>)> {
    let mut lines = std::str::from_utf8(bytes).ok()?.lines();
    let driver = lines.next()?.parse().ok()?;
    let child = lines.next().map(str::parse).transpose().ok()?;
    lines.next().is_none().then_some((driver, child))
}

/// What one procfs process-state read establishes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProcessObservation {
    Alive { start_ticks: u64 },
    Dead,
    Unknown(String),
}

/// Read a procfs stat record as bytes; process names need not be UTF-8.
///
/// # Errors
/// Returns the kernel's read error, including when the process disappears.
pub fn read_proc_stat(pid: u32) -> io::Result<Vec<u8>> {
    fs::read(format!("/proc/{pid}/stat"))
}

fn probe_pid(pid: u32) -> Result<(), Errno> {
    let pid = i32::try_from(pid)
        .ok()
        .filter(|pid| *pid > 0)
        .ok_or(Errno::ESRCH)?;
    kill(Pid::from_raw(pid), None)
}

/// Read process state and start time from procfs without turning unreadable evidence into death.
#[must_use]
pub fn pid_live_from_proc(pid: u32) -> ProcessObservation {
    pid_live_with(pid, &read_proc_stat)
}

/// Interpret one process read; callers may supply a reader to exercise failures without privileges.
#[must_use]
pub fn pid_live_with(pid: u32, reader: &impl Fn(u32) -> io::Result<Vec<u8>>) -> ProcessObservation {
    pid_live_with_probe(pid, reader, &probe_pid)
}

/// Interpret a read from a chosen process root. Only the live `/proc` needs a
/// second kernel probe to distinguish hidden processes from absent ones.
#[must_use]
pub fn pid_live_in_root(
    pid: u32,
    root: &Path,
    reader: &impl Fn(u32) -> io::Result<Vec<u8>>,
) -> ProcessObservation {
    if root == Path::new("/proc") {
        pid_live_with(pid, reader)
    } else {
        pid_live_with_probe(pid, reader, &|_| Err(Errno::ESRCH))
    }
}

fn pid_live_with_probe(
    pid: u32,
    reader: &impl Fn(u32) -> io::Result<Vec<u8>>,
    probe: &impl Fn(u32) -> Result<(), Errno>,
) -> ProcessObservation {
    let record = match reader(pid) {
        Ok(record) => record,
        Err(error)
            if error.kind() == io::ErrorKind::NotFound
                || error.raw_os_error() == Some(Errno::ESRCH as i32) =>
        {
            return match probe(pid) {
                Err(Errno::ESRCH) => ProcessObservation::Dead,
                Ok(()) => {
                    ProcessObservation::Unknown(format!("stat read: {error}; process still exists"))
                }
                Err(cause) => ProcessObservation::Unknown(format!(
                    "stat read: {error}; process probe: {cause}"
                )),
            };
        }
        Err(error) => return ProcessObservation::Unknown(format!("stat read: {error}")),
    };
    let Some(separator) = record.windows(2).rposition(|window| window == b") ") else {
        return ProcessObservation::Unknown(String::from(
            "malformed stat: missing state separator",
        ));
    };
    let fields = record[separator + 2..]
        .split(u8::is_ascii_whitespace)
        .filter(|field| !field.is_empty())
        .collect::<Vec<_>>();
    let Some(state) = fields.first().filter(|state| state.len() == 1) else {
        return ProcessObservation::Unknown(String::from("malformed stat: missing state"));
    };
    let Some(start_ticks) = fields
        .get(19)
        .and_then(|field| std::str::from_utf8(field).ok())
        .and_then(|field| field.parse().ok())
    else {
        return ProcessObservation::Unknown(String::from("malformed stat: missing start ticks"));
    };
    match state[0] {
        b'Z' | b'X' => ProcessObservation::Dead,
        b'R' | b'S' | b'D' | b'T' | b't' | b'K' | b'W' | b'P' | b'I' => {
            ProcessObservation::Alive { start_ticks }
        }
        _ => ProcessObservation::Unknown(String::from("malformed stat: unknown state")),
    }
}

fn open_child(parent: &File, name: &Path, directory: bool) -> Result<Option<File>, Errno> {
    let flags = OFlag::O_RDONLY
        | OFlag::O_CLOEXEC
        | if directory {
            OFlag::O_DIRECTORY
        } else {
            OFlag::O_NONBLOCK
        };
    let how = OpenHow::new()
        .flags(flags)
        .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS);
    match openat2(parent, name, how) {
        Ok(fd) => Ok(Some(File::from(fd))),
        Err(Errno::ENOENT) => Ok(None),
        Err(error) => Err(error),
    }
}

fn read_child(
    parent: &File,
    name: &str,
    max_bytes: u64,
) -> Result<Option<(Vec<u8>, SystemTime)>, ()> {
    let Some(mut file) = open_child(parent, Path::new(name), false).map_err(|_| ())? else {
        return Ok(None);
    };
    let metadata = file.metadata().map_err(|_| ())?;
    if !metadata.is_file() || metadata.len() > max_bytes {
        return Err(());
    }
    let modified = metadata.modified().map_err(|_| ())?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(max_bytes + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| ())?;
    if u64::try_from(bytes.len()).map_err(|_| ())? > max_bytes {
        return Err(());
    }
    Ok(Some((bytes, modified)))
}

/// Decode a version-one bound-roots record without trusting its path claims.
///
/// # Errors
/// Returns `bound-roots-shape` when the record is not a version-one object of absolute roots.
pub fn record_roots(bytes: &[u8]) -> Result<Vec<PathBuf>, &'static str> {
    let value: Value = serde_json::from_slice(bytes).map_err(|_| "bound-roots-shape")?;
    let object = value.as_object().ok_or("bound-roots-shape")?;
    if object.len() != 2 || value["schema"].as_u64() != Some(1) {
        return Err("bound-roots-shape");
    }
    value["roots"]
        .as_array()
        .ok_or("bound-roots-shape")?
        .iter()
        .map(|root| {
            let root = PathBuf::from(root.as_str().ok_or("bound-roots-shape")?);
            if root.is_absolute() {
                Ok(root)
            } else {
                Err("bound-roots-shape")
            }
        })
        .collect()
}

fn run_evidence(
    run: &str,
    directory: &File,
    reader: &impl Fn(u32) -> io::Result<Vec<u8>>,
) -> (Value, Vec<Value>) {
    let mut failures = Vec::new();
    let mut locks = Vec::new();
    for name in DRIVER_LOCK_FILES {
        match read_child(directory, name, LOCK_MAX_BYTES) {
            Ok(None) => {}
            Err(()) => failures.push(json!({"kind": "bound-roots-lock", "run": run})),
            Ok(Some((bytes, modified))) => {
                if let Some((pid, child)) = parse_lock(&bytes) {
                    let driver = pid_live_with(pid, reader);
                    let child_state = child.map(|child| pid_live_with(child, reader));
                    for (pid, state) in [
                        (pid, Some(&driver)),
                        (child.unwrap_or(0), child_state.as_ref()),
                    ] {
                        if let Some(ProcessObservation::Unknown(cause)) = state {
                            failures.push(json!({"kind": "bound-roots-process", "run": run, "pid": pid, "cause": cause}));
                        }
                    }
                    let live = !matches!(driver, ProcessObservation::Dead)
                        || child_state
                            .is_some_and(|state| !matches!(state, ProcessObservation::Dead));
                    locks.push(((live, modified, name), (name, pid, child, live)));
                } else {
                    failures.push(json!({"kind": "bound-roots-lock", "run": run}));
                }
            }
        }
    }
    let lock = locks
        .into_iter()
        .max_by_key(|(key, _)| *key)
        .map(|(_, lock)| lock);
    (
        json!({
            "run": run,
            "lock": lock.map(|(name, _, _, _)| name),
            "driver_pid": lock.map(|(_, pid, _, _)| pid),
            "child_pid": lock.and_then(|(_, _, child, _)| child),
            "live": lock.is_some_and(|(_, _, _, live)| live),
        }),
        failures,
    )
}

/// Scan all direct run directories beneath a held root, with no pathname reopen.
///
/// # Errors
/// Returns a named bound-roots refusal when directory enumeration or evidence reading fails.
pub fn scan(root: &File, paths: &[PathBuf], loop_uid: Option<u32>) -> Result<Scan, &'static str> {
    scan_with_reader(root, paths, loop_uid, &read_proc_stat)
}

/// Scan with a supplied process reader, retaining the production scan's verdict and report form.
///
/// # Errors
/// Returns a named bound-roots refusal when directory enumeration or evidence reading fails.
pub fn scan_with_reader(
    root: &File,
    paths: &[PathBuf],
    loop_uid: Option<u32>,
    reader: &impl Fn(u32) -> io::Result<Vec<u8>>,
) -> Result<Scan, &'static str> {
    let entries = fs::read_dir(format!("/proc/self/fd/{}", root.as_raw_fd()))
        .map_err(|_| "bound-roots-read")?;
    let mut directories = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|_| "bound-roots-read")?;
        if entry.file_type().map_err(|_| "bound-roots-read")?.is_dir() {
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| "bound-roots-name")?;
            directories.push(name);
        }
    }
    directories.sort();
    let mut matches = vec![Vec::new(); paths.len()];
    let mut unrecorded = Vec::new();
    let mut live_runs = BTreeSet::new();
    let mut failures = Vec::new();
    let mut counts = Counts::default();
    for name in directories {
        let directory = match open_child(root, Path::new(&name), true) {
            Ok(Some(directory)) => directory,
            Ok(None) => continue,
            Err(_) => {
                counts.runs_scanned += 1;
                failures.push(json!({"kind": "bound-roots-lock", "run": name}));
                failures.push(json!({"kind": "bound-roots-read", "run": name}));
                continue;
            }
        };
        counts.runs_scanned += 1;
        if loop_uid.is_some_and(|uid| {
            directory.metadata().is_ok_and(|meta| {
                use std::os::unix::fs::MetadataExt as _;
                meta.uid() == uid
            })
        }) {
            counts.loop_owned_runs_scanned += 1;
        }
        let (evidence, lock_failures) = run_evidence(&name, &directory, reader);
        failures.extend(lock_failures);
        let roots = match read_child(&directory, "bound-roots.json", RECORD_MAX_BYTES) {
            Ok(Some((bytes, _modified))) => record_roots(&bytes),
            Ok(None) => {
                if evidence["live"] == true {
                    unrecorded.push(evidence);
                }
                continue;
            }
            Err(()) => Err("bound-roots-read"),
        };
        match roots {
            Ok(roots) => {
                for (path, runs) in paths.iter().zip(&mut matches) {
                    if roots.iter().any(|root| root.starts_with(path)) {
                        runs.push(evidence.clone());
                        if evidence["live"] == true {
                            live_runs.insert(name.clone());
                        }
                    }
                }
            }
            Err(kind) => failures.push(json!({"kind": kind, "run": name})),
        }
    }
    counts.lane_drivers = live_runs.len() + unrecorded.len();
    let (refusal, status) = if !failures.is_empty() {
        (
            json!({"kind": failures[0]["kind"], "runs": failures.iter().map(|failure| failure["run"].clone()).collect::<Vec<_>>()}),
            1,
        )
    } else if !unrecorded.is_empty() {
        (
            json!({"kind": "bound-roots-unrecorded", "runs": unrecorded.iter().map(|run| run["run"].clone()).collect::<Vec<_>>()}),
            3,
        )
    } else if !live_runs.is_empty() {
        (json!({"kind": "bound-roots-live", "runs": live_runs}), 3)
    } else {
        (Value::Null, 0)
    };
    let report = json!({
        "schema": 1,
        "paths": paths.iter().zip(matches).map(|(path, runs)| json!({"path": path, "runs": runs})).collect::<Vec<_>>(),
        "unrecorded_live_runs": unrecorded,
        "verdict": if status == 0 { "clear" } else { "refused" },
        "refusal": refusal,
    });
    let report = if status == 1 {
        json!({"schema": 1, "command": "superloop-lane bound-roots", "class": "runtime", "kind": report["refusal"]["kind"], "failures": failures, "evidence": report})
    } else {
        report
    };
    Ok(Scan {
        report,
        status,
        counts,
    })
}

#[cfg(test)]
mod process_tests {
    use super::*;

    /// # Panics
    /// Panics if the synthetic lock cannot be prepared or Agy evidence is skipped.
    /// ´test:unit:bound-roots-observes-agy-driver-lock´
    #[test]
    fn bound_roots_observes_agy_driver_lock() {
        let fixture = tempfile::tempdir().expect("fixture");
        fs::write(fixture.path().join(".agy-lane.lock"), b"99999999\n").expect("synthetic lock");
        let directory = File::open(fixture.path()).expect("directory");
        let (evidence, failures) = run_evidence("synthetic", &directory, &|_| {
            Err(io::Error::from(io::ErrorKind::NotFound))
        });
        assert_eq!(evidence["lock"], ".agy-lane.lock");
        assert_eq!(failures, Vec::<Value>::new());
    }

    /// ´test:unit:process-stat-absence-needs-kernel-confirmation´
    #[test]
    fn process_stat_absence_needs_kernel_confirmation() {
        let absent = |_| Err(io::Error::from_raw_os_error(Errno::ENOENT as i32));
        assert_eq!(
            pid_live_with_probe(42, &absent, &|_| Err(Errno::ESRCH)),
            ProcessObservation::Dead
        );
        assert!(matches!(
            pid_live_with_probe(42, &absent, &|_| Ok(())),
            ProcessObservation::Unknown(cause) if cause.contains("still exists")
        ));
        assert!(matches!(
            pid_live_with_probe(42, &absent, &|_| Err(Errno::EPERM)),
            ProcessObservation::Unknown(cause) if cause.contains("EPERM") || cause.contains("Operation not permitted")
        ));
    }

    /// ´test:unit:alternate-process-root-does-not-probe-live-proc´
    #[test]
    fn alternate_process_root_does_not_probe_live_proc() {
        let pid = std::process::id();
        let absent = |_| Err(io::Error::from(io::ErrorKind::NotFound));
        assert_eq!(
            pid_live_in_root(pid, Path::new("/fixture/proc"), &absent),
            ProcessObservation::Dead
        );
        assert!(matches!(
            pid_live_in_root(pid, Path::new("/proc"), &absent),
            ProcessObservation::Unknown(_)
        ));
    }

    /// ´test:unit:process-stat-name-does-not-need-utf8´
    #[test]
    fn process_stat_name_does_not_need_utf8() {
        let mut record = b"42 (".to_vec();
        record.push(0xff);
        record.extend_from_slice(b") R ");
        let mut fields = vec!["0"; 18];
        fields.push("73");
        record.extend_from_slice(fields.join(" ").as_bytes());
        assert_eq!(
            pid_live_with(42, &|_| Ok(record.clone())),
            ProcessObservation::Alive { start_ticks: 73 }
        );
    }
}
