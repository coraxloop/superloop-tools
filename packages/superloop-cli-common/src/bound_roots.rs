//! Read driver locks and recorded roots beneath held run-directory descriptors.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::Read as _;
use std::os::fd::AsRawFd as _;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use nix::errno::Errno;
use nix::fcntl::{OFlag, OpenHow, ResolveFlag, openat2};
use serde_json::{Value, json};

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

/// Read process state from procfs, excluding zombie and dead tasks.
#[must_use]
pub fn pid_live_from_proc(pid: u32) -> bool {
    fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|record| {
            record
                .rsplit_once(") ")
                .map(|(_, fields)| fields.to_owned())
        })
        .and_then(|fields| fields.as_bytes().first().copied())
        .is_some_and(|state| !matches!(state, b'Z' | b'X'))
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

fn run_evidence(run: &str, directory: &File) -> (Value, bool) {
    let mut invalid = false;
    let mut locks = Vec::new();
    for name in [".codex-lane.lock", ".claude-lane.lock"] {
        match read_child(directory, name, LOCK_MAX_BYTES) {
            Ok(None) => {}
            Err(()) => {
                invalid = true;
            }
            Ok(Some((bytes, modified))) => {
                if let Some((pid, child)) = parse_lock(&bytes) {
                    let live = pid_live_from_proc(pid) || child.is_some_and(pid_live_from_proc);
                    locks.push(((live, modified, name), (name, pid, child, live)));
                } else {
                    invalid = true;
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
        invalid,
    )
}

/// Scan all direct run directories beneath a held root, with no pathname reopen.
///
/// # Errors
/// Returns a named bound-roots refusal when directory enumeration or evidence reading fails.
pub fn scan(root: &File, paths: &[PathBuf], loop_uid: Option<u32>) -> Result<Scan, &'static str> {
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
        let (evidence, invalid_lock) = run_evidence(&name, &directory);
        if invalid_lock {
            failures.push(json!({"kind": "bound-roots-lock", "run": name}));
        }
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
