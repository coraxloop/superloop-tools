//! Select the current driver lock for both read-only monitors.

use std::fs;
use std::path::Path;

pub type DriverLock = (&'static str, u32, Option<u32>, bool);

use superloop_cli_common::bound_roots::ProcessObservation;
// Direct-source inclusion by the lane driver precedes its Agy module in the commit series.
#[allow(unused_imports)]
pub use superloop_cli_common::bound_roots::AGY_LOCK_FILE;
pub use superloop_cli_common::bound_roots::{
    CLAUDE_LOCK_FILE, CODEX_LOCK_FILE, DRIVER_LOCK_FILES, parse_lock,
};

/// A read-only monitor treats uncertain process evidence as present.
#[must_use]
pub fn pid_live_from_proc(pid: u32) -> bool {
    !matches!(
        superloop_cli_common::bound_roots::pid_live_from_proc(pid),
        ProcessObservation::Dead
    )
}

/// Prefer a live driver's lock; break ties by modification time and then name.
pub fn select_driver_lock(run_dir: &Path, is_live: impl Fn(u32) -> bool) -> Option<DriverLock> {
    DRIVER_LOCK_FILES
        .into_iter()
        .filter_map(|name| {
            let path = run_dir.join(name);
            let metadata = fs::metadata(&path).ok()?;
            if !metadata.is_file() {
                return None;
            }
            let modified = metadata.modified().ok()?;
            let (pid, child) = parse_lock(&fs::read(path).ok()?)?;
            let live = is_live(pid);
            Some(((live, modified, name), (name, pid, child, live)))
        })
        .max_by_key(|(key, _)| *key)
        .map(|(_, selected)| selected)
}
