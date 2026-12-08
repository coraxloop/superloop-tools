use std::ffi::OsString;
use std::fs::{self, File, Metadata};
use std::io::{Read as _, Seek as _, Write as _};
use std::os::fd::AsRawFd as _;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use nix::errno::Errno;
use nix::fcntl::{AtFlags, Flock, FlockArg, OFlag, RenameFlags, openat, renameat2};
use nix::sys::stat::{Mode, fstatat, mkdirat};
use nix::unistd::{Uid, UnlinkatFlags, close, dup, unlinkat};
use serde::Serialize;
use sha2::{Digest as _, Sha256};

use super::{
    Entry, InstallationLockRole, InstallationReleaseFailure, Result, SelectionDirectoryError,
    SelectionDirectoryReport,
};

const INSTALLATION_LOCK_NAME: &str = ".installation-maintenance.lock";

/// A held installation lock tied to its retained root and stable lock name.
pub(super) struct RetainedMaintenanceGuard {
    root: File,
    lock: Flock<File>,
    root_path: PathBuf,
    root_identity: (u64, u64),
    lock_identity: (u64, u64),
    #[cfg(test)]
    fail_unlock_for_test: bool,
}

impl RetainedMaintenanceGuard {
    pub(super) fn acquire(root_path: &Path, timeout: Duration) -> Result<Self> {
        let root = directory(root_path)?;
        let lock = maintenance_guard(&root, root_path, timeout)?;
        let root_info = owned_directory(&root)?;
        let lock_info = owned_file(&lock)?;
        let guard = Self {
            root,
            lock,
            root_path: root_path.to_path_buf(),
            root_identity: (root_info.dev(), root_info.ino()),
            lock_identity: (lock_info.dev(), lock_info.ino()),
            #[cfg(test)]
            fail_unlock_for_test: false,
        };
        if let Err(primary) = guard.check_held() {
            return Err(match guard.release() {
                Ok(()) => primary,
                Err(release) => format!("{primary}; {release}"),
            });
        }
        Ok(guard)
    }

    pub(super) const fn root(&self) -> &File {
        &self.root
    }

    pub(super) fn root_path(&self) -> &Path {
        &self.root_path
    }

    pub(super) fn check_held(&self) -> Result<()> {
        let held_root = owned_directory(&self.root)?;
        let named_root = directory(&self.root_path)?;
        let named_info = owned_directory(&named_root)?;
        if (held_root.dev(), held_root.ino()) != self.root_identity
            || (named_info.dev(), named_info.ino()) != self.root_identity
        {
            return Err(format!(
                "retained root {} no longer names the held installation root",
                self.root_path.display()
            ));
        }
        let held_lock = owned_file(&self.lock)?;
        let named_lock = fstatat(
            &self.root,
            INSTALLATION_LOCK_NAME,
            AtFlags::AT_SYMLINK_NOFOLLOW,
        )
        .map_err(|cause| error("inspect installation maintenance lock name", cause))?;
        if (held_lock.dev(), held_lock.ino()) != self.lock_identity
            || (named_lock.st_dev, named_lock.st_ino) != self.lock_identity
            || held_lock.mode() & 0o777 != 0o644
        {
            return Err(format!(
                "installation maintenance lock {} no longer names the held mode-0644 lock",
                self.root_path.join(INSTALLATION_LOCK_NAME).display()
            ));
        }
        Ok(())
    }

    pub(super) fn release(self) -> std::result::Result<(), InstallationReleaseFailure> {
        #[cfg(test)]
        if self.fail_unlock_for_test {
            return self.release_with(|lock| Err((lock, Errno::EIO)));
        }
        self.release_with(Flock::unlock)
    }

    fn release_with(
        self,
        unlock: impl FnOnce(Flock<File>) -> std::result::Result<File, (Flock<File>, Errno)>,
    ) -> std::result::Result<(), InstallationReleaseFailure> {
        match unlock(self.lock) {
            Ok(file) => {
                drop(file);
                Ok(())
            }
            Err((lock, cause)) => {
                let descriptor = lock.as_raw_fd();
                Err(close_failed_lock(lock, descriptor, cause))
            }
        }
    }

    #[cfg(test)]
    pub(super) const fn fail_unlock_for_test(&mut self) {
        self.fail_unlock_for_test = true;
    }
}

fn close_failed_lock<T>(
    lock: T,
    descriptor: std::os::fd::RawFd,
    cause: Errno,
) -> InstallationReleaseFailure {
    close_failed_lock_with(lock, descriptor, cause, close)
}

fn close_failed_lock_with<T>(
    lock: T,
    descriptor: std::os::fd::RawFd,
    cause: Errno,
    close_descriptor: impl FnOnce(std::os::fd::RawFd) -> std::result::Result<(), Errno>,
) -> InstallationReleaseFailure {
    // Flock's Drop retries unlock and panics on failure. Close its descriptor
    // ourselves after preventing that destructor from running.
    std::mem::forget(lock);
    let cleanup = close_descriptor(descriptor).err().map(std::io::Error::from);
    InstallationReleaseFailure {
        role: InstallationLockRole::Maintenance,
        unlock: std::io::Error::from(cause),
        close: cleanup,
    }
}

pub(super) fn absolute(path: &Path) -> Result<()> {
    if !path.is_absolute()
        || path == Path::new("/")
        || path
            .components()
            .any(|part| !matches!(part, Component::RootDir | Component::Normal(_)))
    {
        return Err(format!(
            "path must be absolute and normalized: {}",
            path.display()
        ));
    }
    Ok(())
}

fn ancestor_replaceable(parent: &Metadata, child_owner: u32, owner: u32) -> bool {
    let mode = parent.mode() & 0o7777;
    ![0, 65534, owner].contains(&parent.uid())
        || (mode & 0o022 != 0 && (mode & 0o1000 == 0 || ![0, 65534, owner].contains(&child_owner)))
}

/// Establish only the owner's derived selection directory and missing private ancestors.
#[allow(clippy::too_many_lines)] // Keep each custody check beside the component it opens.
pub(super) fn establish_selection_directory(
    owner_home: &Path,
) -> std::result::Result<SelectionDirectoryReport, SelectionDirectoryError> {
    absolute(owner_home).map_err(SelectionDirectoryError::invalid_home)?;
    let target = loop_home::program_selection::selection_root_path(owner_home);
    let owner = Uid::effective().as_raw();
    let mut created_leaf = false;
    let mut current =
        File::open("/").map_err(|cause| error("open selection root anchor", cause))?;
    let mut current_path = PathBuf::from("/");
    let mut previous = current
        .metadata()
        .map_err(|cause| error("inspect selection root anchor", cause))?;
    for component in target.components().skip(1) {
        let Component::Normal(name) = component else {
            return Err("selection directory has a dotted component"
                .to_string()
                .into());
        };
        let next_path = current_path.join(name);
        let leaf = next_path == target;
        let next = match directory_child(&current, Path::new(name)) {
            Ok(next) => next,
            Err(Errno::ENOENT) => {
                if !next_path.starts_with(owner_home) || next_path == owner_home {
                    return Err(SelectionDirectoryError::invalid_home(format!(
                        "owner home ancestor is absent: {}",
                        next_path.display()
                    )));
                }
                if ancestor_replaceable(&previous, owner, owner) {
                    return Err(format!(
                        "selection directory has a replaceable ancestor: {}",
                        current_path.display()
                    )
                    .into());
                }
                let created = match mkdirat(&current, Path::new(name), Mode::S_IRWXU) {
                    Ok(()) => true,
                    Err(Errno::EEXIST) => false,
                    Err(cause) => {
                        return Err(error("create selection directory component", cause).into());
                    }
                };
                let next = directory_child(&current, Path::new(name))
                    .map_err(|cause| error("open created selection directory", cause))?;
                if created && leaf {
                    next.set_permissions(fs::Permissions::from_mode(0o755))
                        .map_err(|cause| error("set selection directory mode", cause))?;
                    created_leaf = true;
                }
                if created {
                    next.sync_all()
                        .map_err(|cause| error("sync selection directory", cause))?;
                    current
                        .sync_all()
                        .map_err(|cause| error("sync selection directory parent", cause))?;
                }
                next
            }
            Err(cause) => {
                let detail = error(
                    &format!("open selection directory component {}", next_path.display()),
                    cause,
                );
                return Err(
                    if next_path.starts_with(owner_home) && next_path != owner_home {
                        detail.into()
                    } else {
                        SelectionDirectoryError::invalid_home(detail)
                    },
                );
            }
        };
        let observed = next
            .metadata()
            .map_err(|cause| error("inspect selection directory component", cause))?;
        if ancestor_replaceable(&previous, observed.uid(), owner) {
            let detail = format!(
                "selection directory has a replaceable ancestor: {}",
                current_path.display()
            );
            return Err(
                if next_path.starts_with(owner_home) && next_path != owner_home {
                    detail.into()
                } else {
                    SelectionDirectoryError::invalid_home(detail)
                },
            );
        }
        if next_path == owner_home {
            owned_directory(&next).map_err(SelectionDirectoryError::invalid_home)?;
        }
        if leaf && (observed.uid() != owner || observed.mode() & 0o7777 != 0o755) {
            return Err(format!(
                "selection directory {} must be owner-owned at mode 0755",
                target.display()
            )
            .into());
        }
        previous = observed;
        current_path = next_path;
        current = next;
    }
    loop_home::program_selection::SelectionRoot::open_bound(&target, owner)
        .map_err(|cause| format!("check established selection directory: {cause}"))?;
    let observed = current
        .metadata()
        .map_err(|cause| error("inspect established selection directory", cause))?;
    Ok(SelectionDirectoryReport {
        path: target,
        owner: observed.uid(),
        mode: observed.mode() & 0o7777,
        created: created_leaf,
    })
}

pub(super) fn relative(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty()
        || path
            .components()
            .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(format!(
            "destination must be a normalized relative path: {}",
            path.display()
        ));
    }
    Ok(())
}

fn error(context: &str, error: impl std::fmt::Display) -> String {
    format!("{context}: {error}")
}

fn directory_child(parent: &File, name: &Path) -> std::result::Result<File, Errno> {
    openat(
        parent,
        name,
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::empty(),
    )
    .map(File::from)
}

pub(super) fn optional_directory(parent: &File, name: &Path) -> Result<Option<File>> {
    match directory_child(parent, name) {
        Ok(file) => {
            owned_directory(&file)?;
            Ok(Some(file))
        }
        Err(Errno::ENOENT) => Ok(None),
        Err(cause) => Err(error("open retained directory", cause)),
    }
}

pub(super) fn maintenance_guard(
    root: &File,
    root_path: &Path,
    timeout: Duration,
) -> Result<Flock<File>> {
    owned_directory(root)?;
    let name = INSTALLATION_LOCK_NAME;
    let (descriptor, created) = match openat(
        root,
        name,
        OFlag::O_RDWR | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::from_bits_truncate(0o644),
    ) {
        Ok(descriptor) => (descriptor, true),
        Err(Errno::EEXIST) => (
            openat(
                root,
                name,
                OFlag::O_RDWR | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
                Mode::empty(),
            )
            .map_err(|cause| error("open installation maintenance lock", cause))?,
            false,
        ),
        Err(cause) => return Err(error("create installation maintenance lock", cause)),
    };
    let mut file = File::from(descriptor);
    let start = Instant::now();
    loop {
        match Flock::lock(file, FlockArg::LockExclusiveNonblock) {
            Ok(guard) => {
                if created {
                    guard
                        .set_permissions(fs::Permissions::from_mode(0o644))
                        .map_err(|cause| error("set installation maintenance lock mode", cause))?;
                    guard
                        .sync_all()
                        .map_err(|cause| error("sync installation maintenance lock", cause))?;
                    root.sync_all().map_err(|cause| {
                        error("sync installation maintenance lock parent", cause)
                    })?;
                }
                if owned_file(&guard)?.mode() & 0o777 != 0o644 {
                    return Err(format!(
                        "installation maintenance lock {} must have mode 0644; retry after another staging attempt finishes, or ask the deployment owner to repair its mode under maintenance",
                        root_path.join(name).display()
                    ));
                }
                return Ok(guard);
            }
            Err((returned, Errno::EWOULDBLOCK)) => {
                if start.elapsed() >= timeout {
                    return Err("installation maintenance lock timed out".into());
                }
                file = returned;
                std::thread::sleep(
                    Duration::from_millis(20).min(timeout.saturating_sub(start.elapsed())),
                );
            }
            Err((_, cause)) => return Err(error("acquire installation maintenance lock", cause)),
        }
    }
}

fn ensure_parent(root: &File, path: &Path) -> Result<File> {
    relative(path)?;
    let mut current = root
        .try_clone()
        .map_err(|cause| error("clone retained root", cause))?;
    for part in path
        .parent()
        .ok_or("retained file parent missing")?
        .components()
    {
        if let Component::Normal(name) = part {
            let name = Path::new(name);
            let created = match mkdirat(&current, name, Mode::S_IRWXU) {
                Ok(()) => true,
                Err(Errno::EEXIST) => false,
                Err(cause) => return Err(error("create retained parent", cause)),
            };
            current
                .sync_all()
                .map_err(|cause| error("sync retained directory entry", cause))?;
            current = directory_child(&current, name)
                .map_err(|cause| error("open retained parent", cause))?;
            if created {
                current
                    .set_permissions(fs::Permissions::from_mode(0o755))
                    .map_err(|cause| error("set retained parent mode", cause))?;
                current
                    .sync_all()
                    .map_err(|cause| error("sync retained parent mode", cause))?;
            }
            if owned_directory(&current)?.mode() & 0o777 != 0o755 {
                return Err("retained payload directory must have mode 0755".into());
            }
        }
    }
    Ok(current)
}

fn copy_entry(source_root: &File, destination_root: &File, entry: &Entry) -> Result<()> {
    let source_parent = optional_parent(source_root, &entry.destination)?
        .ok_or("reviewed source parent disappeared")?;
    let leaf = Path::new(
        entry
            .destination
            .file_name()
            .ok_or("reviewed source name missing")?,
    );
    let source = optional_file(&source_parent, leaf)?.ok_or("reviewed source disappeared")?;
    verify(&source, entry)?;
    let target_parent = ensure_parent(destination_root, &entry.destination)?;
    let descriptor = openat(
        &target_parent,
        leaf,
        OFlag::O_RDWR | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::S_IRUSR | Mode::S_IWUSR,
    )
    .map_err(|cause| error("create retained file", cause))?;
    let mut target = File::from(descriptor);
    let mut reader = source
        .try_clone()
        .map_err(|cause| error("clone reviewed source", cause))?;
    reader
        .rewind()
        .map_err(|cause| error("rewind reviewed source", cause))?;
    std::io::copy(&mut reader, &mut target).map_err(|cause| error("copy retained bytes", cause))?;
    target
        .set_permissions(fs::Permissions::from_mode(entry.mode))
        .map_err(|cause| error("set retained mode", cause))?;
    target
        .sync_all()
        .map_err(|cause| error("sync retained bytes", cause))?;
    verify(&source, entry)?;
    verify(&target, entry)?;
    target_parent
        .sync_all()
        .map_err(|cause| error("sync retained parent", cause))?;
    Ok(())
}

pub(super) fn publish_retained_copy(
    root: &File,
    source: &File,
    entries: &[Entry],
    identity: &str,
    inventory_bytes: &[u8],
    descriptor_bytes: &[u8],
    report_bytes: &[u8],
) -> Result<()> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|cause| error("retained timestamp", cause))?
        .as_nanos();
    let temporary = format!(".retained-{}-{stamp}", std::process::id());
    mkdirat(root, temporary.as_str(), Mode::S_IRWXU)
        .map_err(|cause| error("create retained staging directory", cause))?;
    let mut published = false;
    let result = (|| {
        let staged = directory_child(root, Path::new(&temporary))
            .map_err(|cause| error("open retained staging directory", cause))?;
        mkdirat(&staged, "payload", Mode::S_IRWXU)
            .map_err(|cause| error("create retained payload directory", cause))?;
        let payload = directory_child(&staged, Path::new("payload"))
            .map_err(|cause| error("open retained payload directory", cause))?;
        payload
            .set_permissions(fs::Permissions::from_mode(0o755))
            .map_err(|cause| error("set retained payload mode", cause))?;
        for entry in entries {
            copy_entry(source, &payload, entry)?;
        }
        if retained_inventory(&payload)? != entries {
            return Err("copied retained inventory differs from reviewed source".into());
        }
        write_metadata(&staged, "inventory.json", inventory_bytes)?;
        write_metadata(&staged, "set.json", descriptor_bytes)?;
        write_metadata(&staged, "staging-report.json", report_bytes)?;
        payload
            .sync_all()
            .map_err(|cause| error("sync retained payload", cause))?;
        staged
            .set_permissions(fs::Permissions::from_mode(0o755))
            .map_err(|cause| error("set retained wrapper mode", cause))?;
        verify_retained_wrapper(
            &staged,
            entries,
            inventory_bytes,
            descriptor_bytes,
            report_bytes,
        )?;
        staged
            .sync_all()
            .map_err(|cause| error("sync retained staging", cause))?;
        renameat2(
            root,
            temporary.as_str(),
            root,
            identity,
            RenameFlags::RENAME_NOREPLACE,
        )
        .map_err(|cause| error("publish retained directory", cause))?;
        published = true;
        root.sync_all()
            .map_err(|cause| error("sync retained root", cause))?;
        Ok(())
    })();
    if let Err(cause) = result {
        if published {
            return Err(cause);
        }
        let held_path = format!("/proc/self/fd/{}/{}", root.as_raw_fd(), temporary);
        fs::remove_dir_all(&held_path).map_err(|cleanup| {
            format!("{cause}; remove incomplete retained sibling {temporary}: {cleanup}")
        })?;
        root.sync_all()
            .map_err(|cleanup| error("sync removed retained sibling", cleanup))?;
        return Err(cause);
    }
    Ok(())
}

fn write_metadata(parent: &File, name: &str, bytes: &[u8]) -> Result<()> {
    let descriptor = openat(
        parent,
        name,
        OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::S_IRUSR | Mode::S_IWUSR,
    )
    .map_err(|cause| error("create retained metadata", cause))?;
    let mut file = File::from(descriptor);
    file.write_all(bytes)
        .map_err(|cause| error("write retained metadata", cause))?;
    file.set_permissions(fs::Permissions::from_mode(0o644))
        .map_err(|cause| error("set retained metadata mode", cause))?;
    file.sync_all()
        .map_err(|cause| error("sync retained metadata", cause))?;
    Ok(())
}

fn owned_directory(file: &File) -> Result<Metadata> {
    let info = file
        .metadata()
        .map_err(|cause| error("inspect directory", cause))?;
    if !info.is_dir() || info.uid() != Uid::effective().as_raw() || info.mode() & 0o022 != 0 {
        return Err("directory must be caller-owned and not writable by another account".into());
    }
    Ok(info)
}

pub(super) fn directory(path: &Path) -> Result<File> {
    absolute(path)?;
    let mut current = File::open("/").map_err(|cause| error("open filesystem root", cause))?;
    for part in path.components() {
        if let Component::Normal(name) = part {
            current = directory_child(&current, Path::new(name))
                .map_err(|cause| error(&format!("open directory {}", path.display()), cause))?;
        }
    }
    owned_directory(&current)?;
    Ok(current)
}

pub(super) fn optional_parent(root: &File, path: &Path) -> Result<Option<File>> {
    relative(path)?;
    let parent = path.parent().ok_or("destination parent missing")?;
    let mut current = root
        .try_clone()
        .map_err(|cause| error("clone prefix descriptor", cause))?;
    for part in parent.components() {
        if let Component::Normal(name) = part {
            current = match directory_child(&current, Path::new(name)) {
                Ok(file) => file,
                Err(Errno::ENOENT) => return Ok(None),
                Err(cause) => return Err(error("open destination parent", cause)),
            };
            owned_directory(&current)?;
        }
    }
    Ok(Some(current))
}

pub(super) fn optional_file(parent: &File, name: &Path) -> Result<Option<File>> {
    match openat(
        parent,
        name,
        OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC,
        Mode::empty(),
    ) {
        Ok(file) => Ok(Some(File::from(file))),
        Err(Errno::ENOENT) => Ok(None),
        Err(cause) => Err(error(&format!("open file {}", name.display()), cause)),
    }
}

fn owned_file(file: &File) -> Result<Metadata> {
    let info = file
        .metadata()
        .map_err(|cause| error("inspect file", cause))?;
    if !info.is_file()
        || info.uid() != Uid::effective().as_raw()
        || info.nlink() != 1
        || info.mode() & 0o7022 != 0
    {
        return Err("file must be regular, caller-owned, exclusively linked and not writable by another account".into());
    }
    Ok(info)
}

fn stable(left: &Metadata, right: &Metadata) -> bool {
    left.dev() == right.dev()
        && left.ino() == right.ino()
        && left.len() == right.len()
        && left.mode() == right.mode()
        && left.uid() == right.uid()
        && left.gid() == right.gid()
        && left.nlink() == right.nlink()
        && left.mtime() == right.mtime()
        && left.mtime_nsec() == right.mtime_nsec()
        && left.ctime() == right.ctime()
        && left.ctime_nsec() == right.ctime_nsec()
}

pub(super) fn digest(bytes: &[u8]) -> String {
    crate::hex_digest(bytes)
}

fn encode_digest(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    encoded
}

fn file_digest(file: &File) -> Result<String> {
    let before = owned_file(file)?;
    let mut reader = file
        .try_clone()
        .map_err(|cause| error("clone file descriptor", cause))?;
    reader
        .rewind()
        .map_err(|cause| error("rewind file", cause))?;
    let mut hash = Sha256::new();
    let mut buffer = vec![0_u8; 65_536].into_boxed_slice();
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|cause| error("read file", cause))?;
        if read == 0 {
            break;
        }
        hash.update(&buffer[..read]);
    }
    if !stable(&before, &owned_file(file)?) {
        return Err("file changed while its reviewed digest was checked".into());
    }
    Ok(encode_digest(&hash.finalize()))
}

pub(super) fn read_file(path: &Path) -> Result<File> {
    absolute(path)?;
    let parent = directory(path.parent().ok_or("inventory parent missing")?)?;
    let file = optional_file(
        &parent,
        Path::new(path.file_name().ok_or("inventory filename missing")?),
    )?
    .ok_or_else(|| format!("inventory absent: {}", path.display()))?;
    owned_file(&file)?;
    Ok(file)
}

fn read_owned_bytes(file: &File) -> Result<Vec<u8>> {
    let before = owned_file(file)?;
    let mut reader = file
        .try_clone()
        .map_err(|cause| error("clone reviewed file", cause))?;
    reader
        .rewind()
        .map_err(|cause| error("rewind reviewed file", cause))?;
    let mut bytes = Vec::new();
    reader
        .read_to_end(&mut bytes)
        .map_err(|cause| error("read reviewed file", cause))?;
    if !stable(&before, &owned_file(file)?) {
        return Err("reviewed file changed while its bytes were read".into());
    }
    Ok(bytes)
}

pub(super) fn read_file_bytes(path: &Path) -> Result<Vec<u8>> {
    read_owned_bytes(&read_file(path)?)
}

pub(super) fn directory_entries(root: &File) -> Result<Vec<OsString>> {
    let descriptor = dup(root).map_err(|cause| error("duplicate directory", cause))?;
    let mut directory =
        nix::dir::Dir::from_fd(descriptor).map_err(|cause| error("enumerate directory", cause))?;
    let mut entries = directory
        .iter()
        .map(|entry| {
            entry.map(|entry| {
                std::ffi::OsStr::from_bytes(entry.file_name().to_bytes()).to_os_string()
            })
        })
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(|cause| error("read directory entry", cause))?;
    entries.retain(|name| name != "." && name != "..");
    entries.sort();
    Ok(entries)
}

pub(super) fn inventory(root: &File, relative_root: &Path) -> Result<Vec<Entry>> {
    inventory_checked(root, relative_root, None)
}

pub(super) fn retained_inventory(root: &File) -> Result<Vec<Entry>> {
    inventory_checked(root, Path::new(""), Some(0o755))
}

fn inventory_checked(
    root: &File,
    relative_root: &Path,
    directory_mode: Option<u32>,
) -> Result<Vec<Entry>> {
    let before = owned_directory(root)?;
    if directory_mode.is_some_and(|mode| before.mode() & 0o777 != mode) {
        return Err("retained payload directory must have mode 0755".into());
    }
    let entries = directory_entries(root)?;
    let mut result = Vec::new();
    for name in entries {
        let info = fstatat(root, Path::new(&name), AtFlags::AT_SYMLINK_NOFOLLOW)
            .map_err(|cause| error("inspect staged entry", cause))?;
        let kind = nix::sys::stat::SFlag::from_bits_truncate(info.st_mode);
        let destination = relative_root.join(&name);
        if kind == nix::sys::stat::SFlag::S_IFDIR {
            let child = directory_child(root, Path::new(&name))
                .map_err(|cause| error("open staged subdirectory", cause))?;
            result.extend(inventory_checked(&child, &destination, directory_mode)?);
        } else if kind == nix::sys::stat::SFlag::S_IFREG {
            let file = optional_file(root, Path::new(&name))?.ok_or("staged file disappeared")?;
            let sha256 = file_digest(&file)?;
            result.push(Entry {
                destination,
                sha256,
                mode: owned_file(&file)?.mode() & 0o777,
            });
        } else {
            return Err(format!(
                "staged inventory refuses links or special files: {}",
                destination.display()
            ));
        }
    }
    if !stable(&before, &owned_directory(root)?) {
        return Err("staged directory changed during inventory".into());
    }
    Ok(result)
}

pub(super) fn verify_retained_wrapper(
    wrapper: &File,
    entries: &[Entry],
    inventory_bytes: &[u8],
    descriptor_bytes: &[u8],
    report_bytes: &[u8],
) -> Result<()> {
    let actual = retained_metadata(wrapper)?;
    if actual.inventory_bytes != inventory_bytes
        || actual.descriptor_bytes != descriptor_bytes
        || actual.report_bytes != report_bytes
    {
        return Err("retained metadata differs from reviewed bytes".into());
    }
    let payload = directory_child(wrapper, Path::new("payload"))
        .map_err(|cause| error("open retained payload", cause))?;
    if retained_inventory(&payload)? != entries {
        return Err("retained payload differs from reviewed inventory".into());
    }
    Ok(())
}

pub(super) struct RetainedMetadata {
    pub inventory_file: File,
    pub inventory_bytes: Vec<u8>,
    pub descriptor_bytes: Vec<u8>,
    pub report_bytes: Vec<u8>,
}

pub(super) fn retained_metadata(wrapper: &File) -> Result<RetainedMetadata> {
    let before = owned_directory(wrapper)?;
    if before.mode() & 0o777 != 0o755 {
        return Err("retained wrapper must have mode 0755".into());
    }
    let names = directory_entries(wrapper)?;
    let expected = [
        "inventory.json",
        "payload",
        "set.json",
        "staging-report.json",
    ];
    if names.len() != expected.len()
        || names
            .iter()
            .zip(expected)
            .any(|(name, expected)| name != expected)
    {
        return Err("retained wrapper must contain exactly four members".into());
    }
    let read = |name| -> Result<(File, Vec<u8>)> {
        let file = optional_file(wrapper, Path::new(name))?
            .ok_or_else(|| format!("retained metadata missing: {name}"))?;
        if owned_file(&file)?.mode() & 0o777 != 0o644 {
            return Err(format!("retained metadata {name} must have mode 0644"));
        }
        let bytes = read_owned_bytes(&file)?;
        Ok((file, bytes))
    };
    let (inventory_file, inventory_bytes) = read("inventory.json")?;
    let (_, descriptor_bytes) = read("set.json")?;
    let (_, report_bytes) = read("staging-report.json")?;
    let payload = directory_child(wrapper, Path::new("payload"))
        .map_err(|cause| error("open retained payload", cause))?;
    let payload_info = owned_directory(&payload)?;
    if payload_info.mode() & 0o777 != 0o755 {
        return Err("retained payload directory must have mode 0755".into());
    }
    if !stable(&before, &owned_directory(wrapper)?) {
        return Err("retained wrapper changed during metadata reading".into());
    }
    Ok(RetainedMetadata {
        inventory_file,
        inventory_bytes,
        descriptor_bytes,
        report_bytes,
    })
}

pub(super) fn retained_payload(wrapper: &File) -> Result<Vec<Entry>> {
    let payload = directory_child(wrapper, Path::new("payload"))
        .map_err(|cause| error("open retained payload", cause))?;
    retained_inventory(&payload)
}

pub(super) fn retained_payload_root(wrapper: &File) -> Result<File> {
    let payload = directory_child(wrapper, Path::new("payload"))
        .map_err(|cause| error("open retained payload", cause))?;
    if owned_directory(&payload)?.mode() & 0o777 != 0o755 {
        return Err("retained payload directory must have mode 0755".into());
    }
    Ok(payload)
}

pub(super) fn pin_retained_file_with(
    payload: &File,
    entry: &Entry,
    after_open: impl FnOnce(),
) -> Result<File> {
    relative(&entry.destination)?;
    let parent = entry
        .destination
        .parent()
        .ok_or("retained file parent missing")?;
    let mut current = payload
        .try_clone()
        .map_err(|cause| error("clone retained payload descriptor", cause))?;
    for component in parent.components() {
        if let Component::Normal(name) = component {
            current = directory_child(&current, Path::new(name))
                .map_err(|cause| error("open retained file parent", cause))?;
            if owned_directory(&current)?.mode() & 0o777 != 0o755 {
                return Err(format!(
                    "retained file parent must have mode 0755: {}",
                    entry.destination.display()
                ));
            }
        }
    }
    let leaf = Path::new(
        entry
            .destination
            .file_name()
            .ok_or("retained file name missing")?,
    );
    let before = fstatat(&current, leaf, AtFlags::AT_SYMLINK_NOFOLLOW)
        .map_err(|cause| error("inspect retained file name", cause))?;
    let file = optional_file(&current, leaf)?.ok_or("retained file is absent")?;
    after_open();
    let opened = owned_file(&file)?;
    let named = fstatat(&current, leaf, AtFlags::AT_SYMLINK_NOFOLLOW)
        .map_err(|cause| error("reinspect retained file name", cause))?;
    if opened.mode() & 0o777 != entry.mode
        || before.st_dev != opened.dev()
        || before.st_ino != opened.ino()
        || named.st_dev != opened.dev()
        || named.st_ino != opened.ino()
        || named.st_mode != before.st_mode
    {
        return Err(format!(
            "retained file identity or mode changed: {}",
            entry.destination.display()
        ));
    }
    Ok(file)
}

pub(super) fn named_directory_still_matches(root: &File, name: &Path, held: &File) -> Result<()> {
    let opened = owned_directory(held)?;
    let named = fstatat(root, name, AtFlags::AT_SYMLINK_NOFOLLOW)
        .map_err(|cause| error("inspect retained wrapper name", cause))?;
    if named.st_dev != opened.dev() || named.st_ino != opened.ino() {
        return Err("retained wrapper name changed during inspection".into());
    }
    Ok(())
}

pub(super) fn directory_still_matches_path(held: &File, path: &Path) -> Result<()> {
    let opened = owned_directory(held)?;
    let named = directory(path)?;
    let current = owned_directory(&named)?;
    if opened.dev() != current.dev() || opened.ino() != current.ino() {
        return Err(format!(
            "retained root {} changed during pinning",
            path.display()
        ));
    }
    Ok(())
}

pub(super) fn recovery(path: &Path) -> Result<File> {
    absolute(path)?;
    let parent = directory(path.parent().ok_or("recovery parent missing")?)?;
    let leaf = Path::new(path.file_name().ok_or("recovery filename missing")?);
    match mkdirat(&parent, leaf, Mode::S_IRWXU) {
        Ok(()) | Err(Errno::EEXIST) => {}
        Err(cause) => return Err(error("create recovery directory", cause)),
    }
    let recovery =
        directory_child(&parent, leaf).map_err(|cause| error("open recovery directory", cause))?;
    if owned_directory(&recovery)?.mode() & 0o7777 != 0o700 {
        return Err("recovery directory must have caller-only mode 0700".into());
    }
    parent
        .sync_all()
        .map_err(|cause| error("sync recovery parent", cause))?;
    Ok(recovery)
}

pub(super) fn verify(file: &File, entry: &Entry) -> Result<()> {
    if owned_file(file)?.mode() & 0o777 != entry.mode || file_digest(file)? != entry.sha256 {
        return Err(format!(
            "reviewed digest or mode differs: {}",
            entry.destination.display()
        ));
    }
    Ok(())
}

pub(super) fn move_verified(
    parent: &File,
    leaf: &Path,
    source: &File,
    recovery: &File,
    destination: &Path,
    entry: &Entry,
) -> Result<()> {
    verify(source, entry)?;
    let opened = owned_file(source)?;
    let named = fstatat(parent, leaf, AtFlags::AT_SYMLINK_NOFOLLOW)
        .map_err(|cause| error("inspect retirement source name", cause))?;
    if named.st_dev != opened.dev() || named.st_ino != opened.ino() {
        return Err(format!(
            "source identity changed before retirement: {}",
            entry.destination.display()
        ));
    }
    renameat2(
        parent,
        leaf,
        recovery,
        destination,
        RenameFlags::RENAME_NOREPLACE,
    )
    .map_err(|cause| error("exclusive retirement move", cause))?;
    let moved =
        optional_file(recovery, destination)?.ok_or("retired file disappeared from recovery")?;
    let observed = owned_file(&moved)?;
    if observed.dev() != opened.dev() || observed.ino() != opened.ino() {
        return Err("moved recovery entry differs from the verified source identity".into());
    }
    verify(&moved, entry)?;
    moved
        .sync_all()
        .map_err(|cause| error("sync retired bytes", cause))?;
    recovery
        .sync_all()
        .map_err(|cause| error("sync recovery directory", cause))?;
    parent
        .sync_all()
        .map_err(|cause| error("sync retired source parent", cause))?;
    Ok(())
}

pub(super) fn publish(path: &Path, value: &impl Serialize) -> Result<()> {
    absolute(path)?;
    let parent = directory(path.parent().ok_or("report parent missing")?)?;
    let leaf = Path::new(path.file_name().ok_or("report filename missing")?);
    publish_at(&parent, leaf, value)
}

fn publish_at(parent: &File, leaf: &Path, value: &impl Serialize) -> Result<()> {
    if let Some(existing) = optional_file(parent, leaf)? {
        owned_file(&existing)?;
    }
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|cause| error("report timestamp", cause))?
        .as_nanos();
    let temporary = format!(".retirement-report-{}-{stamp}", std::process::id());
    let descriptor = openat(
        parent,
        temporary.as_str(),
        OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::S_IRUSR | Mode::S_IWUSR,
    )
    .map_err(|cause| error("stage report", cause))?;
    let mut staged = File::from(descriptor);
    let result = (|| {
        serde_json::to_writer_pretty(&mut staged, value)
            .map_err(|cause| error("serialize report", cause))?;
        staged
            .write_all(b"\n")
            .map_err(|cause| error("finish report", cause))?;
        staged
            .sync_all()
            .map_err(|cause| error("sync report", cause))?;
        renameat2(
            parent,
            temporary.as_str(),
            parent,
            leaf,
            RenameFlags::empty(),
        )
        .map_err(|cause| error("publish report", cause))
    })();
    if result.is_err() {
        let _cleanup = unlinkat(parent, temporary.as_str(), UnlinkatFlags::NoRemoveDir);
    }
    result?;
    parent
        .sync_all()
        .map_err(|cause| error("sync report parent", cause))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// # Panics
    /// Panics only if the failed-lock cleanup runs a destructor or leaves its descriptor open.
    /// ´test:unit:failed-lock-cleanup-forgets-panicking-owner-and-closes-descriptor´
    #[test]
    fn failed_lock_cleanup_forgets_panicking_owner_and_closes_descriptor() {
        struct PanickingOwner(Flock<File>);

        impl std::os::fd::AsRawFd for PanickingOwner {
            fn as_raw_fd(&self) -> std::os::fd::RawFd {
                self.0.as_raw_fd()
            }
        }

        impl Drop for PanickingOwner {
            fn drop(&mut self) {
                panic!("a failed lock must not run its destructor");
            }
        }

        let fixture = tempfile::tempdir().expect("fixture");
        let path = fixture.path().join("lock");
        let file = File::create(&path).expect("lock fixture");
        let lock =
            Flock::lock(file, FlockArg::LockExclusiveNonblock).expect("exclusive fixture lock");
        let descriptor = lock.as_raw_fd();
        let failure = std::panic::catch_unwind(|| {
            close_failed_lock(PanickingOwner(lock), descriptor, Errno::EIO)
        })
        .expect("cleanup avoids a panicking destructor");
        assert_eq!(failure.unlock.raw_os_error(), Some(Errno::EIO as i32));
        assert!(failure.close.is_none());
        let reopened = File::open(&path).expect("fresh lock descriptor");
        let _available = Flock::lock(reopened, FlockArg::LockExclusiveNonblock)
            .expect("failed-lock cleanup released the fixture lock");
    }

    /// # Panics
    /// Panics only if the injected closer fails to run or its error is lost.
    /// ´test:unit:failed-lock-cleanup-preserves-close-error-after-closing´
    #[test]
    fn failed_lock_cleanup_preserves_close_error_after_closing() {
        let fixture = tempfile::tempdir().expect("fixture");
        let path = fixture.path().join("lock");
        let file = File::create(&path).expect("lock fixture");
        let lock =
            Flock::lock(file, FlockArg::LockExclusiveNonblock).expect("exclusive fixture lock");
        let descriptor = lock.as_raw_fd();
        let failure = close_failed_lock_with(lock, descriptor, Errno::EIO, |descriptor| {
            close(descriptor).expect("close held descriptor");
            Err(Errno::EBADF)
        });
        assert_eq!(failure.role, InstallationLockRole::Maintenance);
        assert_eq!(failure.unlock.raw_os_error(), Some(Errno::EIO as i32));
        assert_eq!(
            failure
                .close
                .as_ref()
                .and_then(std::io::Error::raw_os_error),
            Some(Errno::EBADF as i32)
        );
        let reopened = File::open(&path).expect("fresh lock descriptor");
        let _available = Flock::lock(reopened, FlockArg::LockExclusiveNonblock)
            .expect("injected closer released the fixture lock");
    }

    /// # Panics
    /// Panics only if fixture setup fails or enumeration follows a replacement path.
    /// ´test:unit:inventory-enumerates-the-held-directory-after-rename´
    #[test]
    fn inventory_enumerates_the_held_directory_after_rename() {
        let temp = tempfile::tempdir().expect("fixture");
        let original = temp.path().join("original");
        let moved = temp.path().join("moved");
        std::fs::create_dir(&original).expect("directory");
        std::fs::set_permissions(&original, std::fs::Permissions::from_mode(0o700))
            .expect("private directory");
        std::fs::write(original.join("owned"), b"held bytes").expect("file");
        std::fs::set_permissions(
            original.join("owned"),
            std::fs::Permissions::from_mode(0o600),
        )
        .expect("private file");
        let held = directory(&original).expect("held directory");
        std::fs::rename(&original, &moved).expect("rename");
        std::fs::create_dir(&original).expect("replacement");
        std::fs::write(original.join("replacement"), b"other bytes").expect("replacement file");
        let rows = inventory(&held, Path::new("")).expect("inventory");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].destination, Path::new("owned"));
        assert_eq!(rows[0].sha256, digest(b"held bytes"));
    }

    /// # Panics
    /// Panics only if fixture setup fails or report publication follows a replacement path.
    /// ´test:unit:retirement-report-publishes-beneath-the-held-parent´
    #[test]
    fn retirement_report_publishes_beneath_the_held_parent() {
        let temp = tempfile::tempdir().expect("fixture");
        let original = temp.path().join("original");
        let moved = temp.path().join("moved");
        std::fs::create_dir(&original).expect("directory");
        std::fs::set_permissions(&original, std::fs::Permissions::from_mode(0o700))
            .expect("private directory");
        let held = directory(&original).expect("held directory");
        std::fs::rename(&original, &moved).expect("rename");
        std::fs::create_dir(&original).expect("replacement");
        std::fs::write(original.join("report.json"), b"replacement").expect("replacement report");
        publish_at(
            &held,
            Path::new("report.json"),
            &serde_json::json!({"changes":[]}),
        )
        .expect("publish");
        assert_eq!(
            std::fs::read(original.join("report.json")).expect("replacement"),
            b"replacement"
        );
        let report: serde_json::Value =
            serde_json::from_slice(&std::fs::read(moved.join("report.json")).expect("held report"))
                .expect("JSON");
        assert_eq!(report["changes"], serde_json::json!([]));
    }
}
