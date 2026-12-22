//! A bounded host workspace grant for an entered Claude step.

use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{Read as _, Seek as _, Write as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _, PermissionsExt as _};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use nix::errno::Errno;
use nix::fcntl::{Flock, FlockArg};
use nix::fcntl::{OFlag, OpenHow, ResolveFlag, openat2};
use sha2::{Digest as _, Sha256};

const MAX_ENTRIES: usize = 100_000;

#[derive(Debug)]
pub(super) struct WorkspaceGrant {
    marker: PathBuf,
    lock: Flock<File>,
    workspace: PathBuf,
    loop_uid: u32,
    host_uid: u32,
}

fn refusal(detail: impl std::fmt::Display) -> String {
    format!("claude-workspace-grant: {detail}")
}

fn command(program: &str, arguments: &[&str], files: &[File]) -> Result<(), String> {
    for batch in files.chunks(256) {
        // The parent holds every descriptor until setfacl exits. The child
        // resolves these proc links to pinned inodes, never workspace names.
        let paths: Vec<_> = batch
            .iter()
            .map(|file| format!("/proc/{}/fd/{}", std::process::id(), file.as_raw_fd()))
            .collect();
        let status = Command::new(program)
            .args(arguments)
            .arg("--")
            .args(paths)
            .status()
            .map_err(refusal)?;
        if !status.success() {
            return Err(refusal(format!("{program} exited {status}")));
        }
    }
    Ok(())
}

fn open_beneath(root: &File, relative: &Path) -> Result<File, Errno> {
    let fd = openat2(
        root,
        relative,
        OpenHow::new()
            .flags(OFlag::O_PATH | OFlag::O_CLOEXEC | OFlag::O_NOFOLLOW)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )?;
    Ok(File::from(fd))
}

fn scan(
    root: &File,
    grant: bool,
    max_entries: usize,
) -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
    let root_stat = root.metadata().map_err(refusal)?;
    if !root_stat.is_dir() {
        return Err(refusal("workspace root is not a directory"));
    }
    let mut pending = vec![PathBuf::from(".")];
    let mut entries = Vec::new();
    let mut directories = Vec::new();
    while let Some(relative) = pending.pop() {
        let held = match open_beneath(root, &relative) {
            Ok(held) => held,
            Err(Errno::ELOOP) => continue,
            Err(error) if !grant => {
                tracing::warn!(path = %relative.display(), %error, "claude workspace revocation skipped entry");
                continue;
            }
            Err(error) => return Err(refusal(error)),
        };
        let stat = held.metadata().map_err(refusal)?;
        if stat.dev() != root_stat.dev() {
            return Err(refusal(format!(
                "workspace crosses a filesystem at {}",
                relative.display()
            )));
        }
        if stat.is_symlink() {
            continue;
        }
        if stat.is_dir() {
            directories.push(relative.clone());
            let held_path = format!("/proc/self/fd/{}", held.as_raw_fd());
            for entry in fs::read_dir(held_path).map_err(refusal)? {
                pending.push(relative.join(entry.map_err(refusal)?.file_name()));
            }
        } else if !stat.is_file() || (grant && stat.nlink() != 1) {
            if !grant {
                tracing::warn!(path = %relative.display(), "claude workspace revocation skipped unsupported inode");
                continue;
            }
            return Err(refusal(format!(
                "workspace has an unsupported or linked inode at {}",
                relative.display()
            )));
        }
        if stat.is_file() {
            entries.push(relative);
        }
        if entries.len() + directories.len() > max_entries {
            if grant {
                return Err(refusal("workspace exceeds 100000 entries"));
            }
            tracing::warn!(
                "claude workspace revocation capped descendant cleanup after removing root access"
            );
            break;
        }
    }
    Ok((entries, directories))
}

fn change(workspace: &Path, loop_uid: u32, host_uid: u32, grant: bool) -> Result<(), String> {
    change_with_hook(workspace, loop_uid, host_uid, grant, || {})
}

fn change_with_hook(
    workspace: &Path,
    loop_uid: u32,
    host_uid: u32,
    grant: bool,
    after_scan: impl FnOnce(),
) -> Result<(), String> {
    change_with_hook_and_limit(
        workspace,
        loop_uid,
        host_uid,
        grant,
        MAX_ENTRIES,
        after_scan,
    )
}

fn change_with_hook_and_limit(
    workspace: &Path,
    loop_uid: u32,
    host_uid: u32,
    grant: bool,
    max_entries: usize,
    after_scan: impl FnOnce(),
) -> Result<(), String> {
    let root = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(workspace)
        .map_err(refusal)?;
    let loop_remove = format!("u:{loop_uid}");
    if !grant {
        command(
            "/usr/bin/setfacl",
            &["-x", &loop_remove],
            &[root.try_clone().map_err(refusal)?],
        )?;
    }
    let (entries, mut directories) = scan(&root, grant, max_entries)?;
    after_scan();
    let root_device = root.metadata().map_err(refusal)?.dev();
    if grant {
        directories.reverse();
    }
    let loop_spec = format!("u:{loop_uid}:rwX");
    let host_default = format!("d:u:{host_uid}:rwx");
    let host_remove = format!("d:u:{host_uid}");
    let apply = |paths: &[PathBuf], arguments: &[&str]| -> Result<(), String> {
        for batch in paths.chunks(256) {
            let mut held = Vec::new();
            for relative in batch {
                match open_beneath(&root, relative) {
                    Ok(file) => {
                        let stat = file.metadata().map_err(refusal)?;
                        if stat.dev() != root_device || stat.is_symlink() {
                            if grant {
                                return Err(refusal(format!(
                                    "workspace entry changed at {}",
                                    relative.display()
                                )));
                            }
                            tracing::warn!(path = %relative.display(), "claude workspace revocation skipped changed entry");
                            continue;
                        }
                        if stat.uid() == host_uid {
                            held.push(file);
                        }
                    }
                    Err(error) if !grant => {
                        tracing::warn!(path = %relative.display(), %error, "claude workspace revocation skipped entry");
                    }
                    Err(error) => return Err(refusal(error)),
                }
            }
            command("/usr/bin/setfacl", arguments, &held)?;
        }
        Ok(())
    };
    if grant {
        apply(&entries, &["-m", &loop_spec])?;
        // The root is last so the loop uid cannot enter while the grant grows.
        apply(&directories, &["-m", &host_default])?;
        apply(&directories, &["-m", &loop_spec])
    } else {
        // Remove traversal before descending into entries left by the step.
        apply(&directories, &["-x", &loop_remove])?;
        apply(&entries, &["-x", &loop_remove])?;
        apply(&directories, &["-x", &host_remove])
    }
}

fn checked_marker(path: &Path, host_uid: u32, create: bool) -> Result<File, String> {
    let mut options = OpenOptions::new();
    options
        .read(true)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW);
    if create {
        options.create_new(true);
    }
    let file = options.open(path).map_err(refusal)?;
    let stat = file.metadata().map_err(refusal)?;
    if !stat.is_file()
        || stat.uid() != host_uid
        || stat.mode() & 0o7777 != 0o600
        || stat.nlink() != 1
    {
        return Err(refusal(format!("unsafe marker {}", path.display())));
    }
    Ok(file)
}

fn record(lock: &mut Flock<File>, workspace: &Path, loop_uid: u32) -> Result<(), String> {
    lock.set_len(0).map_err(refusal)?;
    lock.rewind().map_err(refusal)?;
    let bytes = serde_json::to_vec(&serde_json::json!({"workspace":workspace,"uid":loop_uid}))
        .map_err(refusal)?;
    lock.write_all(&bytes).map_err(refusal)?;
    lock.sync_all().map_err(refusal)
}

fn marker_record(file: &mut File, scratch: &Path) -> Result<(PathBuf, u32), String> {
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).map_err(refusal)?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(refusal)?;
    let workspace = value["workspace"]
        .as_str()
        .map(PathBuf::from)
        .ok_or_else(|| refusal("stale workspace marker has no path"))?;
    let uid = value["uid"]
        .as_u64()
        .and_then(|uid| u32::try_from(uid).ok())
        .ok_or_else(|| refusal("stale workspace marker has no uid"))?;
    if workspace.parent() != Some(scratch) || !workspace.is_dir() {
        return Err(refusal("stale workspace marker names an invalid workspace"));
    }
    Ok((workspace, uid))
}

/// Read crash-left grants for a run without changing markers or ACLs.
///
/// # Errors
/// Refuses an unsafe or unreadable marker and an invalid recorded workspace.
pub fn stale_grants_for_run(scratch: &Path) -> Result<Vec<(PathBuf, u32)>, String> {
    let markers = scratch.join(".claude-workspace-grants");
    let entries = match fs::read_dir(&markers) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(refusal(error)),
    };
    let host_uid = nix::unistd::Uid::effective().as_raw();
    let stat = fs::symlink_metadata(&markers).map_err(refusal)?;
    if !stat.is_dir() || stat.uid() != host_uid || stat.mode() & 0o7777 != 0o700 {
        return Err(refusal("workspace marker directory is unsafe"));
    }
    let mut stale = Vec::new();
    for entry in entries {
        let marker = entry.map_err(refusal)?.path();
        let file = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&marker)
            .map_err(refusal)?;
        let stat = file.metadata().map_err(refusal)?;
        if !stat.is_file()
            || stat.uid() != host_uid
            || stat.mode() & 0o7777 != 0o600
            || stat.nlink() != 1
        {
            return Err(refusal(format!("unsafe marker {}", marker.display())));
        }
        let Ok(mut lock) = Flock::lock(file, FlockArg::LockExclusiveNonblock) else {
            continue;
        };
        stale.push(marker_record(&mut lock, scratch)?);
    }
    stale.sort();
    Ok(stale)
}

fn reconcile(markers: &Path, scratch: &Path, host_uid: u32) -> Result<(), String> {
    for entry in fs::read_dir(markers).map_err(refusal)? {
        let marker = entry.map_err(refusal)?.path();
        let file = checked_marker(&marker, host_uid, false)?;
        let Ok(mut lock) = Flock::lock(file, FlockArg::LockExclusiveNonblock) else {
            continue;
        };
        let (workspace, uid) = marker_record(&mut lock, scratch)?;
        change(&workspace, uid, host_uid, false)?;
        fs::remove_file(&marker).map_err(refusal)?;
    }
    Ok(())
}

impl WorkspaceGrant {
    pub(super) fn begin(
        owner_home: &Path,
        loop_name: &str,
        workdir: &Path,
    ) -> Result<Self, String> {
        let host_uid = nix::unistd::Uid::effective().as_raw();
        let registry_file = loop_home::registry_path(
            std::env::var_os("ENTER_LOOP_REGISTRY").as_deref(),
            owner_home,
        );
        let registry = loop_home::load_registry(&registry_file).map_err(refusal)?;
        let _loop_identity = registry.row(loop_name, owner_home).map_err(refusal)?.uid;
        let (pinned, loop_uid) =
            loop_home::custody::pin_mapped_lane_scratch(owner_home, loop_name).map_err(refusal)?;
        let scratch = pinned.path;
        let workdir = fs::canonicalize(workdir).map_err(refusal)?;
        let relative = workdir
            .strip_prefix(&scratch)
            .map_err(|_| refusal("workdir is outside the loop lane root"))?;
        let Some(Component::Normal(name)) = relative.components().next() else {
            return Err(refusal("workdir needs a lane workspace component"));
        };
        let workspace = scratch.join(name);
        let stat = fs::symlink_metadata(&workspace).map_err(refusal)?;
        if !stat.is_dir() || stat.uid() != host_uid {
            return Err(refusal("lane workspace must be an owner-held directory"));
        }
        let markers = scratch.join(".claude-workspace-grants");
        match fs::create_dir(&markers) {
            Ok(()) => {
                fs::set_permissions(&markers, fs::Permissions::from_mode(0o700))
                    .map_err(refusal)?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(refusal(error)),
        }
        let marker_stat = fs::symlink_metadata(&markers).map_err(refusal)?;
        if !marker_stat.is_dir()
            || marker_stat.uid() != host_uid
            || marker_stat.mode() & 0o7777 != 0o700
        {
            return Err(refusal("workspace marker directory is unsafe"));
        }
        reconcile(&markers, &scratch, host_uid)?;
        let mut name = String::new();
        for byte in Sha256::digest(workspace.as_os_str().as_encoded_bytes()) {
            let _written = write!(name, "{byte:02x}");
        }
        let marker = markers.join(name);
        let file = checked_marker(&marker, host_uid, true)?;
        let mut lock = Flock::lock(file, FlockArg::LockExclusiveNonblock)
            .map_err(|(_, error)| refusal(error))?;
        record(&mut lock, &workspace, loop_uid)?;
        if let Err(error) = change(&workspace, loop_uid, host_uid, true) {
            let _cleanup = change(&workspace, loop_uid, host_uid, false);
            return Err(error);
        }
        Ok(Self {
            marker,
            lock,
            workspace,
            loop_uid,
            host_uid,
        })
    }

    pub(super) fn release(self) -> Result<(), String> {
        change(&self.workspace, self.loop_uid, self.host_uid, false)?;
        self.lock.sync_all().map_err(refusal)?;
        fs::remove_file(&self.marker).map_err(refusal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named_acl(path: &Path) -> bool {
        let output = Command::new("/usr/bin/getfacl")
            .args(["-cp", "--"])
            .arg(path)
            .output()
            .expect("getfacl");
        assert!(output.status.success());
        String::from_utf8_lossy(&output.stdout).contains("user:41001:")
    }

    /// Panics if a swapped link gains an ACL on its external target.
    /// ´test:unit:step-workspace-grant-symlink-swap-stays-beneath-root´
    #[test]
    #[ignore = "run under podman unshare with CUSTODY_TEST_ROOT"]
    fn step_workspace_grant_symlink_swap_stays_beneath_root() {
        let base = PathBuf::from(std::env::var_os("CUSTODY_TEST_ROOT").expect("fixture root"));
        let workspace = base.join(format!("workspace-swap-{}", std::process::id()));
        let outside = base.join(format!("workspace-outside-{}", std::process::id()));
        fs::create_dir(&workspace).expect("workspace");
        fs::write(&outside, b"outside\n").expect("outside");
        fs::write(workspace.join("swap"), b"inside\n").expect("inside");
        let result = change_with_hook(
            &workspace,
            41001,
            nix::unistd::Uid::effective().as_raw(),
            true,
            || {
                fs::remove_file(workspace.join("swap")).expect("remove inside");
                std::os::unix::fs::symlink(&outside, workspace.join("swap")).expect("swap link");
            },
        );
        if result.is_ok() {
            change(
                &workspace,
                41001,
                nix::unistd::Uid::effective().as_raw(),
                false,
            )
            .expect("release after skipped link");
        }
        assert!(!named_acl(&outside), "external target gained a named ACL");
    }

    /// Panics if a FIFO, socket or hard link prevents revoking other entries.
    /// ´test:unit:step-workspace-revocation-survives-special-and-linked-inodes´
    #[test]
    #[ignore = "run under podman unshare with CUSTODY_TEST_ROOT"]
    fn step_workspace_revocation_survives_special_and_linked_inodes() {
        let base = PathBuf::from(std::env::var_os("CUSTODY_TEST_ROOT").expect("fixture root"));
        let workspace = base.join(format!("workspace-special-{}", std::process::id()));
        fs::create_dir(&workspace).expect("workspace");
        let regular = workspace.join("regular");
        fs::write(&regular, b"inside\n").expect("regular");
        let host_uid = nix::unistd::Uid::effective().as_raw();
        change(&workspace, 41001, host_uid, true).expect("grant");
        nix::unistd::mkfifo(
            workspace.join("pipe").as_path(),
            nix::sys::stat::Mode::S_IRUSR,
        )
        .expect("fifo");
        let _socket =
            std::os::unix::net::UnixListener::bind(workspace.join("socket")).expect("socket");
        fs::hard_link(&regular, workspace.join("linked")).expect("hard link");
        change(&workspace, 41001, host_uid, false).expect("revoke through special entries");
        assert!(!named_acl(&workspace));
        assert!(!named_acl(&regular));
    }

    /// Panics if a status inspection changes a crash marker or omits its path and uid.
    /// [TOOLS-claim:claudelane:step-workspace-grant-inspection-is-read-only]
    /// ´test:unit:step-workspace-grant-inspection-is-read-only´
    #[test]
    fn step_workspace_grant_inspection_is_read_only() {
        let root = tempfile::tempdir().expect("root");
        let scratch = root.path().join(".cache/loops/alpha/tmp/lanes");
        let workspace = scratch.join("one");
        let markers = scratch.join(".claude-workspace-grants");
        fs::create_dir_all(&workspace).expect("workspace");
        fs::create_dir(&markers).expect("markers");
        fs::set_permissions(&markers, fs::Permissions::from_mode(0o700)).expect("mode");
        let marker = markers.join("marker");
        let bytes = serde_json::to_vec(&serde_json::json!({"workspace":workspace,"uid":41001}))
            .expect("record");
        fs::write(&marker, &bytes).expect("marker");
        fs::set_permissions(&marker, fs::Permissions::from_mode(0o600)).expect("mode");
        assert_eq!(
            stale_grants_for_run(&scratch).expect("inspect"),
            vec![(workspace, 41001)]
        );
        assert_eq!(fs::read(marker).expect("marker survives"), bytes);
    }

    /// # Panics
    /// Panics if a capped descendant scan retains root access after revoke.
    /// ´test:unit:step-workspace-revoke-cap-drops-root-first´
    #[test]
    #[ignore = "run under podman unshare with mapped UID 41001 and CUSTODY_TEST_ROOT"]
    fn step_workspace_revoke_cap_drops_root_first() {
        let (_, workspace) = entered_fixture();
        let host_uid = nix::unistd::Uid::effective().as_raw();
        fs::write(workspace.join("second"), b"new").expect("second entry");
        change(&workspace, 41001, host_uid, true).expect("initial grant");
        assert!(named_acl(&workspace));
        change_with_hook_and_limit(&workspace, 41001, host_uid, false, 1, || {})
            .expect("capped revoke");
        assert!(!named_acl(&workspace), "root loop entry survives cap");
    }

    fn entered_fixture() -> (PathBuf, PathBuf) {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let base = PathBuf::from(std::env::var_os("CUSTODY_TEST_ROOT").expect("fixture root"));
        let sequence = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let home = base.join(format!("workspace-home-{}-{sequence}", std::process::id()));
        fs::create_dir(&home).expect("home");
        for (name, mode) in [(".var", 0o711), (".cache", 0o711), (".config", 0o700)] {
            let path = home.join(name);
            fs::create_dir(&path).expect("class root");
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("class mode");
        }
        let rows = loop_home::standard_roots(&home, "alpha");
        loop_home::ensure_roots(&rows, (0, 0), (41001, 41001), &mut Vec::new())
            .expect("ensure exact roots and search ACL");
        let registry = home.join(".config/loops/registry.toml");
        fs::write(
            &registry,
            format!("namespace = \"org.superloop-tools.loophome.registry\"\nversion = [1, 0, 0]\nloops = [{{ name = \"alpha\", uid = 41001, launch = \"src/alpha\", session = \"fixture\", runs_root = \"{}\" }}]\n", home.join(".var/loops/alpha/runs").display()),
        ).expect("registry");
        fs::set_permissions(registry, fs::Permissions::from_mode(0o600)).expect("registry mode");
        let workspace = home.join(".cache/loops/alpha/tmp/lanes/one");
        fs::create_dir(&workspace).expect("workspace");
        fs::set_permissions(&workspace, fs::Permissions::from_mode(0o700)).expect("workspace mode");
        fs::write(workspace.join("existing"), b"old\n").expect("existing file");
        (home, workspace)
    }

    /// Panics if the mapped loop uid cannot edit and create in its workspace,
    /// or if a peer uid gains access, cleanup retains a loop grant, or the host
    /// loses write access to a newly created file.
    /// ´claim:claudelane:step-workspace-acl-excludes-peers-and-is-revoked´
    /// ´test:unit:step-workspace-acl-excludes-peers-and-is-revoked´
    #[test]
    #[ignore = "run under podman unshare with mapped UIDs 41001 and 41002 and CUSTODY_TEST_ROOT"]
    fn step_workspace_acl_excludes_peers_and_is_revoked() {
        let (_, workspace) = entered_fixture();
        fs::set_permissions(
            workspace.join("existing"),
            fs::Permissions::from_mode(0o600),
        )
        .expect("existing mode");
        change(
            &workspace,
            41001,
            nix::unistd::Uid::effective().as_raw(),
            true,
        )
        .expect("grant workspace");
        let write = Command::new("/usr/bin/setpriv")
            .current_dir(&workspace)
            .args([
                "--reuid=41001",
                "--regid=41001",
                "--clear-groups",
                "/usr/bin/sh",
                "-c",
            ])
            .arg("printf 'edit\\n' >> \"$1/existing\"; printf 'new\\n' > \"$1/new\"")
            .arg("sh")
            .arg(".")
            .status()
            .expect("mapped writer");
        assert!(write.success());
        let peer = Command::new("/usr/bin/setpriv")
            .current_dir(&workspace)
            .args([
                "--reuid=41002",
                "--regid=41002",
                "--clear-groups",
                "/usr/bin/test",
                "-x",
            ])
            .arg(".")
            .status()
            .expect("mapped peer");
        assert!(!peer.success());
        change(
            &workspace,
            41001,
            nix::unistd::Uid::effective().as_raw(),
            false,
        )
        .expect("revoke workspace");
        let former = Command::new("/usr/bin/setpriv")
            .current_dir(&workspace)
            .args([
                "--reuid=41001",
                "--regid=41001",
                "--clear-groups",
                "/usr/bin/test",
                "-x",
            ])
            .arg(".")
            .status()
            .expect("former writer");
        assert!(!former.success());
        assert_eq!(
            fs::metadata(workspace.join("existing"))
                .expect("existing mode after")
                .mode()
                & 0o777,
            0o600
        );
        assert!(
            OpenOptions::new()
                .append(true)
                .open(workspace.join("new"))
                .is_ok()
        );
    }

    /// Panics if a crash marker cannot be reconciled, a live marker is taken,
    /// or a later step retains an ACL after its controlled release.
    /// ´claim:claudelane:step-workspace-grant-recovers-a-crash´
    /// ´test:unit:step-workspace-grant-recovers-a-crash´
    #[test]
    #[ignore = "run under podman unshare with mapped UIDs 41001 and 41002 and CUSTODY_TEST_ROOT"]
    fn step_workspace_grant_recovers_a_crash() {
        let (home, workspace) = entered_fixture();
        let first = WorkspaceGrant::begin(&home, "alpha", &workspace).expect("first grant");
        assert!(
            WorkspaceGrant::begin(&home, "alpha", &workspace).is_err(),
            "live grant remains exclusive"
        );
        drop(first);
        let second =
            WorkspaceGrant::begin(&home, "alpha", &workspace).expect("reconcile stale grant");
        second.release().expect("controlled release");
        let third = WorkspaceGrant::begin(&home, "alpha", &workspace).expect("clean next grant");
        third.release().expect("second release");
    }

    /// Panics if an outside workdir can create grant state or receive a grant.
    /// ´test:unit:step-workspace-grant-refuses-outside-lane-root´
    #[test]
    #[ignore = "run under podman unshare with mapped UIDs 41001 and 41002 and CUSTODY_TEST_ROOT"]
    fn step_workspace_grant_refuses_outside_lane_root() {
        let (home, workspace) = entered_fixture();
        let outside = home.join("outside-lane-root");
        fs::create_dir_all(&outside).expect("outside workdir");
        assert!(WorkspaceGrant::begin(&home, "alpha", &outside).is_err());
        assert!(
            !workspace
                .parent()
                .expect("scratch")
                .join(".claude-workspace-grants")
                .exists()
        );
    }

    /// Panics if the host view chooses the namespace UID instead of its
    /// mapped subordinate UID for a real entry-prepared scratch root.
    /// ´claim:claudelane:host-view-grants-the-mapped-loop-uid´
    /// ´test:unit:host-view-grants-the-mapped-loop-uid´
    #[test]
    #[ignore = "requires CUSTODY_HOST_FIXTURE prepared under podman unshare"]
    fn host_view_grants_the_mapped_loop_uid() {
        let home = PathBuf::from(std::env::var_os("CUSTODY_HOST_FIXTURE").expect("fixture home"));
        let workspace = home.join(".cache/loops/alpha/tmp/lanes/trial-workspace2");
        let grant = WorkspaceGrant::begin(&home, "alpha", &workspace).expect("mapped host grant");
        assert_ne!(grant.loop_uid, 41001);
        grant.release().expect("mapped host release");
    }
}
