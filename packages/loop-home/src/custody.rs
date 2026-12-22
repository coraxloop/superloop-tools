//! Descriptor-pinned custody binds in the entry's nested mount namespace.

use std::ffi::OsString;
use std::fmt;
use std::io;
use std::os::fd::{AsRawFd as _, OwnedFd};
use std::path::{Path, PathBuf};

use nix::fcntl::{OFlag, OpenHow, ResolveFlag, open, openat2};
use nix::mount::{MsFlags, mount};
use nix::sys::stat::{Mode, SFlag, fstat};

use crate::ensure::{StandardRoot, require_root, standard_roots};
use crate::registry::validate_name;

const USAGE: &str = "usage: superloop bind-custody UID LOOP_HOME ENTERED TIER OWNER_HOME";

/// A refused custody path and its reason.
#[derive(Debug, PartialEq, Eq)]
pub struct CustodyFailure {
    /// Path whose open, check or bind was refused.
    pub path: PathBuf,
    /// The reason for the refusal.
    pub reason: String,
}

impl fmt::Display for CustodyFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "custody bind refused: {}: {}",
            self.path.display(),
            self.reason
        )
    }
}

impl std::error::Error for CustodyFailure {}

fn refused(path: &Path, reason: impl Into<String>) -> CustodyFailure {
    CustodyFailure {
        path: path.to_path_buf(),
        reason: reason.into(),
    }
}

fn flags() -> OFlag {
    OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC
}

/// Held owner-controlled lane scratch root for a host writer.
#[derive(Debug)]
pub struct PinnedLaneScratch {
    /// Checked leaf descriptor; subsequent operations use this instead of its pathname.
    pub leaf: OwnedFd,
    /// Named path for diagnostics and an operator's inventory.
    pub path: PathBuf,
}

fn scratch_component(parent: &OwnedFd, row: &StandardRoot) -> Result<OwnedFd, CustodyFailure> {
    let name = row
        .path
        .file_name()
        .ok_or_else(|| refused(&row.path, "missing component"))?;
    let how = OpenHow::new()
        .flags(OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
        .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_BENEATH);
    openat2(parent, Path::new(name), how).map_err(|error| refused(&row.path, error.to_string()))
}

/// Pin the owner-owned scratch leaf beneath the declared cache junctions.
///
/// # Errors
/// Refuses a substituted, linked, misowned, wrongly moded or ACL-bearing root,
/// or either junction containing an undeclared child.
pub fn pin_lane_scratch(
    caller_home: &Path,
    name: &str,
    loop_uid: u32,
) -> Result<PinnedLaneScratch, CustodyFailure> {
    validate_name(name).map_err(|error| refused(caller_home, error.to_string()))?;
    let rows = standard_roots(caller_home, name);
    let cache = caller_home.join(".cache");
    let partition = cache.join("loops");
    let junction = partition.join(name);
    let temporary = junction.join("tmp");
    let leaf = temporary.join("lanes");
    let owner = (
        nix::unistd::Uid::effective().as_raw(),
        nix::unistd::Gid::effective().as_raw(),
    );
    let loop_identity = (loop_uid, loop_uid);
    let root = open(Path::new("/"), flags(), Mode::empty())
        .map_err(|error| refused(Path::new("/"), error.to_string()))?;
    let relative = cache
        .strip_prefix("/")
        .map_err(|error| refused(&cache, error.to_string()))?;
    let how = OpenHow::new()
        .flags(flags())
        .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_BENEATH);
    let mut held =
        openat2(&root, relative, how).map_err(|error| refused(&cache, error.to_string()))?;
    for path in [&cache, &partition, &junction, &temporary, &leaf] {
        if path != &cache {
            held = scratch_component(
                &held,
                rows.iter()
                    .find(|row| row.path == *path)
                    .ok_or_else(|| refused(path, "undeclared scratch root"))?,
            )?;
        }
        let row = rows
            .iter()
            .find(|row| row.path == *path)
            .ok_or_else(|| refused(path, "undeclared scratch root"))?;
        require_root(&held, row, owner, loop_identity)
            .map_err(|failure| refused(&failure.path, failure.reason))?;
    }
    Ok(PinnedLaneScratch {
        leaf: held,
        path: leaf,
    })
}

/// Pin a host view of the lane scratch leaf.
///
/// Translate its one named search grantee through the kernel's ACL view of
/// the current UID namespace.
/// The caller must first use entry admission, which proves this grant names
/// the registry loop UID inside the entry namespace.
///
/// # Errors
/// Refuses an absent or widened grant, or any unsafe declared root.
pub fn pin_mapped_lane_scratch(
    caller_home: &Path,
    name: &str,
) -> Result<(PinnedLaneScratch, u32), CustodyFailure> {
    validate_name(name).map_err(|error| refused(caller_home, error.to_string()))?;
    let leaf = caller_home
        .join(".cache/loops")
        .join(name)
        .join("tmp/lanes");
    let file = std::fs::File::open(&leaf).map_err(|error| refused(&leaf, error.to_string()))?;
    let mapped_uid = crate::mail::acl::ancestor_search_grantee(&file)
        .map_err(|error| refused(&leaf, error.to_string()))?;
    let pinned = pin_lane_scratch(caller_home, name, mapped_uid)?;
    Ok((pinned, mapped_uid))
}

/// Walk normal directory components beneath a held descriptor.
///
/// The caller supplies its already checked anchor and its custody policy. No
/// identity is inferred from ambient paths or translated between namespaces.
///
/// # Errors
///
/// Returns the caller's error for a non-normal component, failed descriptor
/// open or metadata read, or rejected parent-to-child custody check.
pub fn walk_directories<E>(
    mut parent: OwnedFd,
    mut stat: nix::sys::stat::FileStat,
    prefix: &Path,
    relative: &Path,
    flags: OFlag,
    mut verify: impl FnMut(&nix::sys::stat::FileStat, &nix::sys::stat::FileStat, &Path) -> Result<(), E>,
    error: impl Fn(&Path, String) -> E,
) -> Result<(OwnedFd, nix::sys::stat::FileStat), E> {
    let mut path = prefix.to_path_buf();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else {
            return Err(error(&path, "dotted component".into()));
        };
        let parent_path = path.clone();
        path.push(name);
        let how = OpenHow::new()
            .flags(flags | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_BENEATH);
        let next = openat2(&parent, Path::new(name), how)
            .map_err(|failure| error(&path, failure.to_string()))?;
        let next_stat = fstat(&next).map_err(|failure| error(&path, failure.to_string()))?;
        verify(&stat, &next_stat, &parent_path)?;
        parent = next;
        stat = next_stat;
    }
    Ok((parent, stat))
}

fn beneath(parent: &OwnedFd, component: &str, path: &Path) -> Result<OwnedFd, CustodyFailure> {
    let how = OpenHow::new()
        .flags(flags())
        .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_BENEATH);
    openat2(parent, component, how).map_err(|error| refused(path, format!("{error:?}")))
}

/// The four checked endpoints kept open until both binds complete.
#[derive(Debug)]
pub struct PinnedCustody {
    /// Custody tier source.
    pub tier: OwnedFd,
    /// Entered home's custody target.
    pub custody_target: OwnedFd,
    /// Custody SSH source.
    pub ssh_source: OwnedFd,
    /// Entered home's SSH target.
    pub ssh_target: OwnedFd,
    custody_path: PathBuf,
    ssh_target_path: PathBuf,
}

/// Open every component before checking any, then require loop-owned directories.
///
/// # Errors
///
/// Returns the first path that fails its open or ownership check.
pub fn pin_custody(
    uid: u32,
    home: &Path,
    entered: &Path,
    tier: &Path,
) -> Result<PinnedCustody, CustodyFailure> {
    let mut private_text = home.as_os_str().to_os_string();
    private_text.push("/private");
    let private = PathBuf::from(private_text);
    let entered_is_home = entered.as_os_str() == home.as_os_str();
    if !entered_is_home && entered.as_os_str() != private.as_os_str() {
        return Err(refused(
            entered,
            "not the registry home or its private tier",
        ));
    }
    let custody_path = entered.join(".config/custody");
    let ssh_target_path = entered.join(".ssh");
    let ssh_source_path = tier.join("ssh");

    let home_fd =
        open(home, flags(), Mode::empty()).map_err(|error| refused(home, format!("{error:?}")))?;
    let entered_fd = beneath(
        &home_fd,
        if entered_is_home { "." } else { "private" },
        entered,
    )?;
    let custody_target = beneath(&entered_fd, ".config/custody", &custody_path)?;
    let ssh_target = beneath(&entered_fd, ".ssh", &ssh_target_path)?;
    let tier_fd =
        open(tier, flags(), Mode::empty()).map_err(|error| refused(tier, format!("{error:?}")))?;
    let ssh_source = beneath(&tier_fd, "ssh", &ssh_source_path)?;

    for (fd, path, expected) in [
        (&home_fd, home, nix::unistd::Uid::effective().as_raw()),
        (&entered_fd, entered, uid),
        (&custody_target, custody_path.as_path(), uid),
        (&ssh_target, ssh_target_path.as_path(), uid),
        (&tier_fd, tier, uid),
        (&ssh_source, ssh_source_path.as_path(), uid),
    ] {
        let stat = fstat(fd).map_err(|error| refused(path, format!("{error:?}")))?;
        if SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT != SFlag::S_IFDIR
            || stat.st_uid != expected
        {
            return Err(refused(
                path,
                format!("not a directory owned by uid {expected}"),
            ));
        }
    }
    Ok(PinnedCustody {
        tier: tier_fd,
        custody_target,
        ssh_source,
        ssh_target,
        custody_path,
        ssh_target_path,
    })
}

fn fd_path(fd: &OwnedFd) -> String {
    format!("/proc/self/fd/{}", fd.as_raw_fd())
}

fn bind(source: &OwnedFd, target: &OwnedFd, path: &Path) -> Result<(), CustodyFailure> {
    mount(
        Some(fd_path(source).as_str()),
        fd_path(target).as_str(),
        None::<&str>,
        MsFlags::MS_BIND,
        None::<&str>,
    )
    .map_err(|error| refused(path, format!("{error:?}")))
}

/// Bind both checked sources onto the checked targets.
///
/// # Errors
///
/// Returns the target path and kernel errno when a bind fails.
pub fn mount_pinned(pinned: &PinnedCustody) -> Result<(), CustodyFailure> {
    bind(&pinned.tier, &pinned.custody_target, &pinned.custody_path)?;
    bind(
        &pinned.ssh_source,
        &pinned.ssh_target,
        &pinned.ssh_target_path,
    )
}

fn bind_claude_pins(uid: u32, owner_home: &Path, entered: &Path) -> Result<(), CustodyFailure> {
    let rows = [
        ("claude-pinned/2.1.355", "claude"),
        ("sandbox-pinned/socat-1.8.1.1", "socat"),
    ];
    let targets = rows.map(|(directory, _)| entered.join(".local/lib").join(directory));
    let sources = rows.map(|(directory, _)| owner_home.join(".local/lib").join(directory));
    if targets.iter().all(|path| !path.exists()) || sources.iter().all(|path| !path.exists()) {
        return Ok(());
    }
    for ((directory, program), target) in rows.into_iter().zip(targets) {
        let source = owner_home.join(".local/lib").join(directory);
        let source_fd = open(&source, flags() | OFlag::O_NOFOLLOW, Mode::empty())
            .map_err(|error| refused(&source, format!("{error:?}")))?;
        let target_fd = open(&target, flags() | OFlag::O_NOFOLLOW, Mode::empty())
            .map_err(|error| refused(&target, format!("{error:?}")))?;
        for (fd, path, expected) in [(&source_fd, &source, 0), (&target_fd, &target, uid)] {
            let stat = fstat(fd).map_err(|error| refused(path, format!("{error:?}")))?;
            if SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT != SFlag::S_IFDIR
                || stat.st_uid != expected
            {
                return Err(refused(
                    path,
                    format!("pin directory is not owned by uid {expected}"),
                ));
            }
        }
        let binary = source.join(program);
        let stat = std::fs::symlink_metadata(&binary)
            .map_err(|error| refused(&binary, error.to_string()))?;
        if !stat.is_file() || stat.file_type().is_symlink() {
            return Err(refused(&binary, "pin executable is not a regular file"));
        }
        mount(
            Some(fd_path(&source_fd).as_str()),
            fd_path(&target_fd).as_str(),
            None::<&str>,
            MsFlags::MS_BIND,
            None::<&str>,
        )
        .map_err(|error| refused(&target, format!("pin bind: {error:?}")))?;
        let mounted_fd = open(&target, flags() | OFlag::O_NOFOLLOW, Mode::empty())
            .map_err(|error| refused(&target, format!("pin mounted target: {error:?}")))?;
        let source_stat =
            fstat(&source_fd).map_err(|error| refused(&source, format!("{error:?}")))?;
        let mounted_stat =
            fstat(&mounted_fd).map_err(|error| refused(&target, format!("{error:?}")))?;
        if source_stat.st_dev != mounted_stat.st_dev || source_stat.st_ino != mounted_stat.st_ino {
            return Err(refused(&target, "pin bind target changed before remount"));
        }
        mount(
            None::<&str>,
            fd_path(&mounted_fd).as_str(),
            None::<&str>,
            MsFlags::MS_BIND
                | MsFlags::MS_REMOUNT
                | MsFlags::MS_RDONLY
                | MsFlags::MS_NOSUID
                | MsFlags::MS_NODEV,
            None::<&str>,
        )
        .map_err(|error| refused(&target, format!("pin remount: {error:?}")))?;
    }
    Ok(())
}

fn bind_claude_file(uid: u32, source: &Path, target: &Path) -> Result<(), CustodyFailure> {
    let file_flags = OFlag::O_PATH | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW;
    let source_fd = open(source, file_flags, Mode::empty())
        .map_err(|error| refused(source, format!("charter source: {error:?}")))?;
    let target_fd = open(target, file_flags, Mode::empty())
        .map_err(|error| refused(target, format!("charter target: {error:?}")))?;
    for (fd, path, expected) in [(&source_fd, source, 0), (&target_fd, target, uid)] {
        let stat = fstat(fd).map_err(|error| refused(path, format!("{error:?}")))?;
        if SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT != SFlag::S_IFREG
            || stat.st_uid != expected
        {
            return Err(refused(
                path,
                "charter bind requires a regular file with expected owner",
            ));
        }
    }
    mount(
        Some(fd_path(&source_fd).as_str()),
        fd_path(&target_fd).as_str(),
        None::<&str>,
        MsFlags::MS_BIND,
        None::<&str>,
    )
    .map_err(|error| refused(target, format!("charter bind: {error:?}")))?;
    let mounted_fd = open(target, file_flags, Mode::empty())
        .map_err(|error| refused(target, format!("charter mounted target: {error:?}")))?;
    let source_stat = fstat(&source_fd).map_err(|error| refused(source, format!("{error:?}")))?;
    let mounted_stat = fstat(&mounted_fd).map_err(|error| refused(target, format!("{error:?}")))?;
    if source_stat.st_dev != mounted_stat.st_dev || source_stat.st_ino != mounted_stat.st_ino {
        return Err(refused(
            target,
            "charter bind target changed before remount",
        ));
    }
    mount(
        None::<&str>,
        fd_path(&mounted_fd).as_str(),
        None::<&str>,
        MsFlags::MS_BIND
            | MsFlags::MS_REMOUNT
            | MsFlags::MS_RDONLY
            | MsFlags::MS_NOSUID
            | MsFlags::MS_NODEV,
        None::<&str>,
    )
    .map_err(|error| refused(target, format!("charter remount: {error:?}")))
}

fn bind_claude_charter(
    uid: u32,
    owner_home: &Path,
    entered: &Path,
    tier: &Path,
) -> Result<(), CustodyFailure> {
    let target_directory = entered.join(".local/share/orchestration-instance/docs/tools");
    if !target_directory.join("worker-charter.md").exists() {
        return Ok(());
    }
    let loop_name = tier
        .parent()
        .and_then(Path::file_name)
        .ok_or_else(|| refused(tier, "cannot select lane route loop"))?;
    let lane = owner_home
        .join(".config/loops")
        .join(loop_name)
        .join("claude");
    for (name, source) in [
        (
            "worker-charter.md",
            owner_home.join(".local/share/orchestration-instance/docs/tools/worker-charter.md"),
        ),
        ("node-ssh", lane.join("node-ssh")),
        ("ssh_config", lane.join("ssh_config")),
        (
            "install-generation.json",
            owner_home
                .join(".config/loops")
                .join(loop_name)
                .join("install-generation.json"),
        ),
    ] {
        if !source.exists() {
            continue;
        }
        bind_claude_file(uid, &source, &target_directory.join(name))?;
    }
    Ok(())
}

/// Run the entry's private custody step from exactly five arguments.
///
/// # Errors
///
/// Writes a refusal line when arguments or a pinned bind fail.
pub fn bind_custody_entry<I, A, E>(arguments: I, error: &mut E) -> u8
where
    I: IntoIterator<Item = A>,
    A: Into<OsString>,
    E: io::Write,
{
    let arguments: Vec<String> = if let Ok(arguments) = arguments
        .into_iter()
        .map(|value| value.into().into_string())
        .collect()
    {
        arguments
    } else {
        let _written = writeln!(error, "{USAGE}");
        return 2;
    };
    let [uid, home, entered, tier, owner_home] = arguments.as_slice() else {
        let _written = writeln!(error, "{USAGE}");
        return 2;
    };
    let uid = uid
        .parse::<u32>()
        .ok()
        .filter(|value| (1000..=65_535).contains(value));
    let paths = [home, entered, tier, owner_home].map(Path::new);
    if uid.is_none()
        || !arguments[0].bytes().all(|byte| byte.is_ascii_digit())
        || paths.iter().any(|path| !path.is_absolute())
    {
        let _written = writeln!(error, "{USAGE}");
        return 2;
    }
    let result = pin_custody(uid.unwrap_or_default(), paths[0], paths[1], paths[2])
        .and_then(|pinned| mount_pinned(&pinned))
        .and_then(|()| bind_claude_pins(uid.unwrap_or_default(), paths[3], paths[1]))
        .and_then(|()| bind_claude_charter(uid.unwrap_or_default(), paths[3], paths[1], paths[2]));
    match result {
        Ok(()) => 0,
        Err(failure) => {
            let _written = writeln!(error, "{failure}");
            1
        }
    }
}

#[cfg(test)]
mod mapped_lane_tests {
    use super::*;

    /// Panics if descriptor-target pin binds cannot be read by the mapped UID.
    /// ´claim:loophome:private-pin-bind-through-held-targets´
    /// ´test:unit:private-pin-bind-through-held-targets´
    #[test]
    #[ignore = "run under podman unshare with CUSTODY_TEST_ROOT"]
    fn private_pin_bind_through_held_targets() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt as _;
        let base = PathBuf::from(std::env::var_os("CUSTODY_TEST_ROOT").expect("fixture root"));
        let root = base.join(format!("pin-bind-{}", std::process::id()));
        let owner = root.join("owner");
        let entered = root.join("entered");
        for (directory, program) in [
            ("claude-pinned/2.1.355", "claude"),
            ("sandbox-pinned/socat-1.8.1.1", "socat"),
        ] {
            let source = owner.join(".local/lib").join(directory);
            let target = entered.join(".local/lib").join(directory);
            fs::create_dir_all(&source).expect("source directory");
            fs::create_dir_all(&target).expect("target directory");
            fs::write(source.join(program), b"program\n").expect("source program");
            assert!(
                std::process::Command::new("/usr/bin/chown")
                    .args(["41001:41001"])
                    .arg(&target)
                    .status()
                    .expect("chown target")
                    .success()
            );
        }
        for path in [&owner, &entered] {
            fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("root mode");
        }
        bind_claude_pins(41001, &owner, &entered).expect("bind pin directories");
    }

    /// Panics if a mapped loop uid cannot read the bound instance charter or
    /// if the bind fails to keep the host source read-only in the loop view.
    /// ´claim:loophome:private-charter-bind-publishes-to-mapped-loop-uid´
    /// ´test:unit:private-charter-bind-publishes-to-mapped-loop-uid´
    #[test]
    #[ignore = "run under podman unshare with CUSTODY_TEST_ROOT"]
    fn private_charter_bind_publishes_to_mapped_loop_uid() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt as _;
        let base = PathBuf::from(std::env::var_os("CUSTODY_TEST_ROOT").expect("fixture root"));
        let directory = base.join(format!("charter-bind-{}", std::process::id()));
        fs::create_dir(&directory).expect("directory");
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o755)).expect("mode");
        let source = directory.join("source");
        let target = directory.join("target");
        fs::write(&source, b"instance charter\n").expect("source");
        fs::write(&target, b"").expect("target");
        let owned = std::process::Command::new("/usr/bin/chown")
            .args(["41001:41001"])
            .arg(&target)
            .status()
            .expect("chown target");
        assert!(owned.success());
        bind_claude_file(41001, &source, &target).expect("bind charter");
        let read = std::process::Command::new("/usr/bin/setpriv")
            .args([
                "--reuid=41001",
                "--regid=41001",
                "--clear-groups",
                "/usr/bin/cat",
            ])
            .arg(&target)
            .output()
            .expect("mapped read");
        assert!(read.status.success());
        assert_eq!(read.stdout, b"instance charter\n");
        assert!(
            std::process::Command::new("/usr/bin/setpriv")
                .args([
                    "--reuid=41001",
                    "--regid=41001",
                    "--clear-groups",
                    "/usr/bin/sh",
                    "-c"
                ])
                .arg("printf x >> \"$1\"")
                .arg("sh")
                .arg(&target)
                .status()
                .expect("mapped write probe")
                .code()
                != Some(0)
        );
    }

    /// Panics if a fixture prepared under a user namespace cannot be pinned
    /// from its host view using the mapped ACL uid.
    /// ´claim:loophome:host-view-pins-mapped-lane-search-grant´
    /// ´test:unit:host-view-pins-mapped-lane-search-grant´
    #[test]
    #[ignore = "requires CUSTODY_HOST_FIXTURE prepared under podman unshare"]
    fn host_view_pins_mapped_lane_search_grant() {
        let home = PathBuf::from(std::env::var_os("CUSTODY_HOST_FIXTURE").expect("fixture home"));
        let (pinned, mapped_uid) = pin_mapped_lane_scratch(&home, "alpha").expect("mapped scratch");
        assert_eq!(pinned.path, home.join(".cache/loops/alpha/tmp/lanes"));
        assert_ne!(mapped_uid, 41001, "host and namespace UID views differ");
    }
}
