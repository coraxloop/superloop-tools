//! One additive host scheduling adjustment per inherited chain.

use std::ffi::CString;
use std::io;

/// Environment name carrying the validated addition through a host chain.
pub const MARKER_ENV: &str = "HOST_NICENESS_CHAIN";
const MARKER_KEY: &[u8] = b"HOST_NICENESS_CHAIN\0";

/// Apply the host-selected absolute niceness inside an existing container.
///
/// The engine client cannot transfer its scheduling priority to an exec there.
/// The release suite's wrapper fixture repeats this text byte for byte; change its copy with it.
pub const CONTAINER_PRIORITY_SHELL: &str = "if [ -n \"${SUPERLOOP_NICE_TARGET:-}\" ]; then\n  if ! renice --priority \"$SUPERLOOP_NICE_TARGET\" -p \"$$\" >/dev/null; then\n    printf 'host priority: could not set container niceness %s; continuing\\n' \"$SUPERLOOP_NICE_TARGET\" >&2\n  fi\nfi\n";

/// Whether this program begins an entry or continues an existing entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChainRole {
    Entry,
    Descendant,
}

/// Select the addition for a registered loop, or shared host work.
#[must_use]
pub fn increment(loop_name: Option<&str>) -> i32 {
    if loop_name == Some("orchestration") {
        5
    } else {
        10
    }
}

fn identity(loop_name: Option<&str>) -> &str {
    loop_name.unwrap_or("*")
}

fn valid_identity(value: &str) -> bool {
    value == "*"
        || (!value.is_empty()
            && value
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'))
}

fn marker(raw: Option<&str>, current: i32) -> Option<(&str, i32)> {
    let mut fields = raw?.split(':');
    let (Some("1"), Some(name), Some(recorded), None) =
        (fields.next(), fields.next(), fields.next(), fields.next())
    else {
        return None;
    };
    let recorded = recorded.parse::<i32>().ok()?;
    // A marker is stale when its version or identity is invalid, or this
    // process stands below the niceness recorded by the earlier adjustment.
    (valid_identity(name) && (-20..=19).contains(&recorded) && current >= recorded)
        .then_some((name, recorded))
}

fn canonical_marker(raw: Option<&str>, current: i32) -> Option<String> {
    marker(raw, current).map(|(name, recorded)| format!("1:{name}:{recorded}"))
}

/// Read a valid inherited marker as the canonical value for a child environment.
/// Invalid or stale input is omitted so the next covered entry starts a new chain.
#[must_use]
pub fn inherited_marker() -> Option<String> {
    inherited_target().map(|(marker, _)| marker)
}

/// Return a checked marker and the current host niceness for a container entry.
/// The target follows the actual process even when it stands above the marker.
#[must_use]
pub fn inherited_target() -> Option<(String, i32)> {
    let raw = std::env::var(MARKER_ENV).ok()?;
    let current = current_priority().ok()?;
    let marker = canonical_marker(Some(&raw), current)?;
    Some((marker, current))
}

/// Read the process's actual niceness even if recording its chain marker failed.
/// A container entry can still request that value without claiming a marker.
///
/// # Errors
/// Returns the kernel's error when the current scheduling priority cannot be read.
pub fn current_niceness() -> io::Result<i32> {
    current_priority()
}

/// Raise this process's niceness to at least a driver's absolute target.
///
/// # Errors
/// Returns the kernel's error if priority cannot be read or set, or invalid
/// input when the target is outside the kernel range.
pub fn adopt_niceness(target: i32) -> io::Result<()> {
    adopt_with(target, current_priority()?, set_priority)
}

fn adopt_with(
    target: i32,
    current: i32,
    set: impl FnOnce(i32) -> io::Result<()>,
) -> io::Result<()> {
    if !(-20..=19).contains(&target) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "niceness target outside -20..=19",
        ));
    }
    if target <= current {
        Ok(())
    } else {
        set(target)
    }
}

fn report_failure(delta: i32, error: &io::Error, report: &mut dyn io::Write) {
    drop(writeln!(
        report,
        "host priority: could not add niceness {delta}: {error}; continuing"
    ));
}

fn apply_with(
    loop_name: Option<&str>,
    role: ChainRole,
    raw_marker: Option<&str>,
    current: io::Result<i32>,
    set: impl FnOnce(i32) -> io::Result<()>,
    remember: impl FnOnce(&str) -> io::Result<()>,
    report: &mut dyn io::Write,
) -> Option<String> {
    let delta = increment(loop_name);
    let current = match current {
        Ok(current) => current,
        Err(error) => {
            report_failure(delta, &error, report);
            return None;
        }
    };
    if let Some((name, recorded)) = marker(raw_marker, current)
        && (role == ChainRole::Descendant || name == identity(loop_name))
    {
        return Some(format!("1:{name}:{recorded}"));
    }
    let selected = current.saturating_add(delta).min(19);
    if selected > current
        && let Err(error) = set(selected)
    {
        report_failure(delta, &error, report);
        return None;
    }
    let value = format!("1:{}:{selected}", identity(loop_name));
    if let Err(error) = remember(&value) {
        drop(writeln!(
            report,
            "host priority: could not record niceness {selected}: {error}; continuing"
        ));
        return None;
    }
    Some(value)
}

#[allow(unsafe_code)]
fn current_priority() -> io::Result<i32> {
    // SAFETY: Linux keeps errno in the calling thread. Clearing it distinguishes
    // a valid niceness of -1 from a failed getpriority call.
    unsafe {
        *libc::__errno_location() = 0;
        let current = libc::getpriority(libc::PRIO_PROCESS, 0);
        if current == -1 && *libc::__errno_location() != 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(current)
        }
    }
}

#[allow(unsafe_code)]
fn set_priority(selected: i32) -> io::Result<()> {
    // SAFETY: the target is this process, and the request only increases
    // its niceness up to the kernel ceiling.
    if unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, selected) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[allow(unsafe_code)]
fn remember_marker(value: &str) -> io::Result<()> {
    let value =
        CString::new(value).map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
    // SAFETY: callers of apply establish that no other thread can read or
    // modify the process environment while this startup call writes it.
    if unsafe { libc::setenv(MARKER_KEY.as_ptr().cast(), value.as_ptr(), 1) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Add the host value once before starting descendants and report a refusal.
/// A lost or forged marker can change scheduling but grants no authority.
///
/// # Safety
/// Call only at single-threaded startup, before any thread can read or modify
/// the process environment. In-process tests must inject a marker store instead.
#[allow(unsafe_code)]
pub unsafe fn apply(loop_name: Option<&str>, role: ChainRole, report: &mut dyn io::Write) {
    drop(apply_inner(loop_name, role, report));
}

/// Add the host value for an entry and return only its checked canonical marker.
/// An unrecorded or refused request cannot cross the entry's clean environment.
///
/// # Safety
/// Call only at single-threaded startup, before any thread can read or modify
/// the process environment. In-process tests must inject a marker store instead.
#[allow(unsafe_code)]
pub unsafe fn entry_marker(loop_name: &str, report: &mut dyn io::Write) -> Option<String> {
    apply_inner(Some(loop_name), ChainRole::Entry, report)
}

fn apply_inner(
    loop_name: Option<&str>,
    role: ChainRole,
    report: &mut dyn io::Write,
) -> Option<String> {
    let raw = std::env::var(MARKER_ENV).ok();
    apply_with(
        loop_name,
        role,
        raw.as_deref(),
        current_priority(),
        set_priority,
        remember_marker,
        report,
    )
}

#[cfg(test)]
mod tests {
    use super::{
        ChainRole, adopt_with, apply_with, canonical_marker, current_priority, increment, marker,
        set_priority,
    };
    use std::cell::{Cell, RefCell};
    use std::io;
    use std::io::Write as _;
    use std::process::Command;

    /// The entered agent takes the driver's absolute value whether its engine
    /// inherited that value or a helper reset the engine client to zero.
    /// ´test:unit:agent-adopts-driver-niceness-across-helper-hop´
    #[test]
    fn agent_adopts_driver_niceness_across_helper_hop() {
        for entered_at in [10, 0] {
            let agent = Cell::new(entered_at);
            adopt_with(10, agent.get(), |target| {
                agent.set(target);
                Ok(())
            })
            .expect("adopt driver priority");
            assert_eq!(agent.get(), 10);
        }
        let prefixed = Cell::new(13);
        adopt_with(10, prefixed.get(), |_| {
            panic!("a carried target must not lower a prior niceness")
        })
        .expect("keep prior niceness");
        assert_eq!(prefixed.get(), 13);
    }

    /// Add once per chain, add again for another loop, and stop at the ceiling.
    /// ´claim:clicommon:host-niceness-adds-once´
    /// ´test:unit:host-niceness-adds-once´
    #[test]
    fn host_niceness_adds_once() {
        assert_eq!(increment(Some("orchestration")), 5);
        assert_eq!(increment(Some("alpha")), 10);
        assert_eq!(increment(None), 10);
        let selected = Cell::new(None);
        let remembered = RefCell::new(String::new());
        let mut report = Vec::new();
        let made = apply_with(
            Some("alpha"),
            ChainRole::Entry,
            None,
            Ok(3),
            |value| {
                selected.set(Some(value));
                Ok(())
            },
            |value| {
                remembered.replace(value.to_owned());
                Ok(())
            },
            &mut report,
        );
        assert_eq!(made.as_deref(), Some("1:alpha:13"));
        assert_eq!(selected.get(), Some(13));
        assert_eq!(remembered.borrow().as_str(), "1:alpha:13");
        selected.set(None);
        let reused = apply_with(
            Some("alpha"),
            ChainRole::Entry,
            Some("1:alpha:+13"),
            Ok(13),
            |value| {
                selected.set(Some(value));
                Ok(())
            },
            |_| panic!("a handled chain must not write another marker"),
            &mut report,
        );
        assert_eq!(reused.as_deref(), Some("1:alpha:13"));
        assert_eq!(selected.get(), None);
        let other = apply_with(
            Some("orchestration"),
            ChainRole::Entry,
            Some("1:alpha:13"),
            Ok(13),
            |value| {
                selected.set(Some(value));
                Ok(())
            },
            |value| {
                remembered.replace(value.to_owned());
                Ok(())
            },
            &mut report,
        );
        assert_eq!(other.as_deref(), Some("1:orchestration:18"));
        assert_eq!(selected.get(), Some(18));
        assert_eq!(remembered.borrow().as_str(), "1:orchestration:18");
        selected.set(None);
        drop(apply_with(
            Some("alpha"),
            ChainRole::Descendant,
            Some("1:orchestration:18"),
            Ok(18),
            |value| {
                selected.set(Some(value));
                Ok(())
            },
            |_| panic!("an internal helper must keep its chain"),
            &mut report,
        ));
        assert_eq!(selected.get(), None);
        drop(apply_with(
            Some("alpha"),
            ChainRole::Entry,
            None,
            Ok(15),
            |value| {
                selected.set(Some(value));
                Ok(())
            },
            |value| {
                remembered.replace(value.to_owned());
                Ok(())
            },
            &mut report,
        ));
        assert_eq!(selected.get(), Some(19));
        assert_eq!(remembered.borrow().as_str(), "1:alpha:19");
        assert_eq!(report, [] as [u8; 0]);
    }

    /// Unknown, malformed and stale markers cannot suppress a new addition.
    /// ´claim:clicommon:host-niceness-marker-freshness´
    /// ´test:unit:host-niceness-marker-freshness´
    #[test]
    fn host_niceness_marker_freshness() {
        for bad in [
            "2:alpha:10",
            "1:alpha:11",
            "1:Alpha:10",
            "1:alpha:bad",
            "1:alpha:10:extra",
            "1:alpha:-21",
            "1:alpha:20",
        ] {
            assert!(marker(Some(bad), 10).is_none());
            assert!(canonical_marker(Some(bad), 10).is_none());
            let selected = Cell::new(None);
            drop(apply_with(
                Some("alpha"),
                ChainRole::Entry,
                Some(bad),
                Ok(10),
                |value| {
                    selected.set(Some(value));
                    Ok(())
                },
                |_| Ok(()),
                &mut Vec::new(),
            ));
            assert_eq!(selected.get(), Some(19));
        }
        assert_eq!(
            canonical_marker(Some("1:*:+10"), 10).as_deref(),
            Some("1:*:10")
        );
        let selected = Cell::new(None);
        let mut report = Vec::new();
        let denied = apply_with(
            Some("alpha"),
            ChainRole::Entry,
            None,
            Ok(0),
            |value| {
                selected.set(Some(value));
                Err(io::ErrorKind::PermissionDenied.into())
            },
            |_| panic!("a failed request must not mark the chain"),
            &mut report,
        );
        assert_eq!(denied, None);
        assert_eq!(selected.get(), Some(10));
        assert!(
            String::from_utf8(report)
                .expect("diagnostic")
                .contains("could not add niceness 10: permission denied; continuing")
        );
        let mut read_report = Vec::new();
        let unreadable = apply_with(
            Some("alpha"),
            ChainRole::Entry,
            None,
            Err(io::ErrorKind::PermissionDenied.into()),
            |_| panic!("a failed read cannot request priority"),
            |_| panic!("a failed read cannot mark the chain"),
            &mut read_report,
        );
        assert_eq!(unreadable, None);
        assert!(String::from_utf8_lossy(&read_report).contains("could not add niceness"));
        let mut marker_report = Vec::new();
        let unrecorded = apply_with(
            Some("alpha"),
            ChainRole::Entry,
            None,
            Ok(0),
            |_| Ok(()),
            |_| Err(io::ErrorKind::PermissionDenied.into()),
            &mut marker_report,
        );
        assert_eq!(unrecorded, None);
        assert!(String::from_utf8_lossy(&marker_report).contains("could not record niceness"));
    }

    /// A real increase is inherited by a child when the runner is below 19.
    /// ´claim:clicommon:host-niceness-reaches-child´
    /// ´test:unit:host-niceness-reaches-child´
    #[test]
    fn host_niceness_reaches_child() {
        let before = current_priority().expect("current priority");
        if before < 19 {
            set_priority(before + 1).expect("increase scheduling priority");
        } else {
            drop(writeln!(
                io::stderr().lock(),
                "priority already at 19; no real increase can be exercised"
            ));
        }
        let child = Command::new("/bin/sh")
            .arg("-c")
            .arg("read stat < /proc/self/stat; set -- $stat; printf '%s\\n' \"${19}\"")
            .output()
            .expect("start child");
        assert!(child.status.success(), "child status: {}", child.status);
        let observed = String::from_utf8(child.stdout)
            .expect("child priority")
            .trim()
            .parse::<i32>()
            .expect("numeric priority");
        assert_eq!(observed, (before + 1).min(19));
    }
}
