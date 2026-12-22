//! Descriptor-relative access to the non-credential files managed in a Claude home.

use super::Result;
use nix::fcntl::{
    AtFlags, Flock, FlockArg, OFlag, OpenHow, RenameFlags, ResolveFlag, open, openat2, readlinkat,
    renameat, renameat2,
};
use nix::sys::stat::{FileStat, Mode, fstat, fstatat, mkdirat};
use nix::unistd::{UnlinkatFlags, symlinkat, unlinkat};
use std::fs::File;
use std::io::{Read as _, Write as _};
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

pub(super) struct Directory {
    pub file: Flock<File>,
    path: PathBuf,
}

fn lock(file: File, path: &Path) -> Result<Flock<File>> {
    lock_with(file, path, Instant::now, std::thread::sleep)
}

fn lock_with(
    mut file: File,
    path: &Path,
    mut now: impl FnMut() -> Instant,
    mut sleep: impl FnMut(Duration),
) -> Result<Flock<File>> {
    let limit = Duration::from_secs(5);
    let started = now();
    loop {
        match Flock::lock(file, FlockArg::LockExclusiveNonblock) {
            Ok(locked) => return Ok(locked),
            Err((returned, nix::errno::Errno::EWOULDBLOCK)) => file = returned,
            Err((_, error)) => return Err(error.to_string()),
        }
        let remaining = limit.saturating_sub(now().saturating_duration_since(started));
        if remaining.is_zero() {
            return Err(format!("claude-home-locked: {}", path.display()));
        }
        sleep(remaining.min(Duration::from_millis(25)));
    }
}

fn directory_at(parent: &impl std::os::fd::AsFd, name: &Path) -> Result<OwnedFd> {
    openat2(
        parent,
        name,
        OpenHow::new()
            .flags(OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )
    .map_err(|error| format!("claude-home-path: {}: {error}", name.display()))
}

fn protected(fd: &impl std::os::fd::AsFd, exact: bool) -> Result<()> {
    let stat = fstat(fd).map_err(|error| error.to_string())?;
    if stat.st_uid != super::owner_uid()
        || stat.st_mode & 0o022 != 0
        || (exact && stat.st_mode & 0o7777 != 0o700)
    {
        return Err(format!(
            "claude-home-owner-mode: owner={} mode={:o} expected_owner={} exact_home={exact}",
            stat.st_uid,
            stat.st_mode & 0o7777,
            super::owner_uid()
        ));
    }
    Ok(())
}

impl Directory {
    fn read_charter_leaf(&self, name: &str) -> Result<Vec<u8>> {
        let fd = openat2(
            &*self.file,
            name,
            OpenHow::new()
                .flags(OFlag::O_RDONLY | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC)
                .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
        )
        .map_err(|error| format!("claude-charter-link: {error}"))?;
        let mut bytes = Vec::new();
        File::from(fd)
            .take(4_194_305)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("claude-charter-link: {error}"))?;
        Ok(bytes)
    }

    fn check_matching_charter_copy(&self, charter: &Path, stat: &FileStat) -> Result<()> {
        let fd = openat2(
            &*self.file,
            "CLAUDE.md",
            OpenHow::new()
                .flags(OFlag::O_RDONLY | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC)
                .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
        )
        .map_err(|error| format!("claude-charter-link: {error}"))?;
        let opened = fstat(&fd).map_err(|error| error.to_string())?;
        if opened.st_dev != stat.st_dev
            || opened.st_ino != stat.st_ino
            || opened.st_nlink != 1
            || opened.st_uid != super::owner_uid()
            || opened.st_mode & 0o022 != 0
            || opened.st_size > 4_194_304
        {
            return Err("claude-charter-link: unsafe regular file".into());
        }
        let mut bytes = Vec::new();
        File::from(fd)
            .take(4_194_305)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("claude-charter-link: {error}"))?;
        if bytes
            != std::fs::read(charter).map_err(|error| format!("claude-charter-source: {error}"))?
        {
            return Err("claude-charter-link: regular file differs from publication".into());
        }
        Ok(())
    }

    pub fn charter_copy_matches(&self, charter: &Path) -> Result<Option<bool>> {
        let stat = match fstatat(&*self.file, "CLAUDE.md", AtFlags::AT_SYMLINK_NOFOLLOW) {
            Ok(stat) if stat.st_mode & libc::S_IFMT == libc::S_IFREG => stat,
            Ok(_) | Err(nix::errno::Errno::ENOENT) => return Ok(None),
            Err(error) => return Err(format!("claude-charter-link: {error}")),
        };
        let fd = openat2(
            &*self.file,
            "CLAUDE.md",
            OpenHow::new()
                .flags(OFlag::O_RDONLY | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC)
                .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
        )
        .map_err(|error| format!("claude-charter-link: {error}"))?;
        let opened = fstat(&fd).map_err(|error| error.to_string())?;
        if opened.st_dev != stat.st_dev
            || opened.st_ino != stat.st_ino
            || opened.st_size > 4_194_304
        {
            return Ok(Some(false));
        }
        let mut bytes = Vec::new();
        File::from(fd)
            .take(4_194_305)
            .read_to_end(&mut bytes)
            .map_err(|error| format!("claude-charter-link: {error}"))?;
        Ok(Some(
            bytes
                == std::fs::read(charter)
                    .map_err(|error| format!("claude-charter-source: {error}"))?,
        ))
    }

    pub fn charter_copy_safe(&self, charter: &Path) -> Result<Option<bool>> {
        match fstatat(&*self.file, "CLAUDE.md", AtFlags::AT_SYMLINK_NOFOLLOW) {
            Ok(stat) if stat.st_mode & libc::S_IFMT == libc::S_IFREG => Ok(Some(
                self.check_matching_charter_copy(charter, &stat).is_ok(),
            )),
            Ok(_) | Err(nix::errno::Errno::ENOENT) => Ok(None),
            Err(error) => Err(format!("claude-charter-link: {error}")),
        }
    }

    pub fn charter_link_matches(&self, charter: &Path) -> Result<bool> {
        match fstatat(&*self.file, "CLAUDE.md", AtFlags::AT_SYMLINK_NOFOLLOW) {
            Ok(stat) if stat.st_mode & libc::S_IFMT == libc::S_IFLNK => {
                let target =
                    readlinkat(&*self.file, "CLAUDE.md").map_err(|error| error.to_string())?;
                if target != charter.as_os_str()
                    && std::fs::canonicalize(charter).is_ok_and(|publication| {
                        std::fs::canonicalize(self.path.join("CLAUDE.md"))
                            .is_ok_and(|candidate| candidate == publication)
                    })
                {
                    return Err(
                        "claude-charter-link: publication reached through an unmanaged link".into(),
                    );
                }
                Ok(target == charter.as_os_str())
            }
            Ok(stat) if stat.st_mode & libc::S_IFMT == libc::S_IFREG => {
                let publication = std::fs::metadata(charter)
                    .map_err(|error| format!("claude-charter-source: {error}"))?;
                if stat.st_dev == publication.dev() && stat.st_ino == publication.ino() {
                    return Err(
                        "claude-charter-link: publication reached through a hard link".into(),
                    );
                }
                Ok(false)
            }
            Ok(_) => Err("claude-charter-link: unexpected object".into()),
            Err(nix::errno::Errno::ENOENT) => Ok(false),
            Err(error) => Err(format!("claude-charter-link: {error}")),
        }
    }

    pub fn ensure_charter_link(&self, charter: &Path, allow_copy: bool) -> Result<()> {
        static NEXT_LINK: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        if self.charter_link_matches(charter)? {
            return Ok(());
        }
        let sequence = NEXT_LINK.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let staged = format!(".CLAUDE.md.{}.{}", std::process::id(), sequence);
        symlinkat(charter, &*self.file, staged.as_str())
            .map_err(|error| format!("claude-charter-link: {error}"))?;
        let result = (|| {
            let existing = fstatat(&*self.file, "CLAUDE.md", AtFlags::AT_SYMLINK_NOFOLLOW);
            let original_regular = existing
                .as_ref()
                .ok()
                .filter(|stat| stat.st_mode & libc::S_IFMT == libc::S_IFREG)
                .map(|stat| (stat.st_dev, stat.st_ino));
            let flags = match existing {
                Ok(stat) if stat.st_mode & libc::S_IFMT == libc::S_IFLNK => {
                    RenameFlags::RENAME_EXCHANGE
                }
                Ok(stat) if allow_copy && stat.st_mode & libc::S_IFMT == libc::S_IFREG => {
                    self.check_matching_charter_copy(charter, &stat)?;
                    RenameFlags::RENAME_EXCHANGE
                }
                Ok(_) => return Err("claude-charter-link: unexpected object".into()),
                Err(nix::errno::Errno::ENOENT) if allow_copy => RenameFlags::RENAME_NOREPLACE,
                Err(nix::errno::Errno::ENOENT) => {
                    return Err("claude-charter-link: missing CLAUDE.md; run prepare-signin-home --backend claude LOOP --dry-run, then apply its digest".into());
                }
                Err(error) => return Err(format!("claude-charter-link: {error}")),
            };
            renameat2(
                &*self.file,
                staged.as_str(),
                &*self.file,
                "CLAUDE.md",
                flags,
            )
            .map_err(|error| format!("claude-charter-link: {error}"))?;
            if flags == RenameFlags::RENAME_EXCHANGE {
                let displaced = fstatat(&*self.file, staged.as_str(), AtFlags::AT_SYMLINK_NOFOLLOW)
                    .map_err(|error| format!("claude-charter-link: displaced object: {error}"))?;
                if displaced.st_mode & libc::S_IFMT != libc::S_IFLNK
                    && !(allow_copy
                        && displaced.st_mode & libc::S_IFMT == libc::S_IFREG
                        && original_regular == Some((displaced.st_dev, displaced.st_ino))
                        && self.read_charter_leaf(&staged).is_ok_and(|bytes| {
                            std::fs::read(charter).is_ok_and(|published| bytes == published)
                        }))
                {
                    renameat2(
                        &*self.file,
                        staged.as_str(),
                        &*self.file,
                        "CLAUDE.md",
                        RenameFlags::RENAME_EXCHANGE,
                    )
                    .map_err(|error| {
                        format!("claude-charter-link: restore unexpected object: {error}")
                    })?;
                    return Err(
                        "claude-charter-link: unexpected object appeared during replacement".into(),
                    );
                }
                if displaced.st_mode & libc::S_IFMT == libc::S_IFREG {
                    unlinkat(&*self.file, staged.as_str(), UnlinkatFlags::NoRemoveDir).map_err(
                        |error| format!("claude-charter-link: remove matching copy: {error}"),
                    )?;
                }
            }
            Ok(())
        })();
        if fstatat(&*self.file, staged.as_str(), AtFlags::AT_SYMLINK_NOFOLLOW)
            .is_ok_and(|stat| stat.st_mode & libc::S_IFMT == libc::S_IFLNK)
        {
            let _removed = unlinkat(&*self.file, staged.as_str(), UnlinkatFlags::NoRemoveDir);
        }
        result
    }
    pub fn open(owner: &Path, path: &Path, create: bool) -> Result<Self> {
        let relative = path
            .strip_prefix(owner)
            .map_err(|_| "claude-home-path: outside owner home")?;
        let canonical = std::fs::canonicalize(owner).map_err(|error| error.to_string())?;
        let mut fd = open(
            &canonical,
            OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
            Mode::empty(),
        )
        .map_err(|error| error.to_string())?;
        protected(&fd, false)?;
        for part in relative.components() {
            let Component::Normal(name) = part else {
                return Err("claude-home-path: invalid component".into());
            };
            if create {
                match mkdirat(&fd, name, Mode::S_IRWXU) {
                    Ok(()) | Err(nix::errno::Errno::EEXIST) => {}
                    Err(error) => return Err(error.to_string()),
                }
            }
            fd = directory_at(&fd, Path::new(name))?;
            protected(&fd, false)?;
        }
        let file = lock(File::from(fd), path)?;
        Ok(Self {
            file,
            path: path.to_path_buf(),
        })
    }

    pub fn child(&self, name: &str) -> Result<Self> {
        let fd = directory_at(&*self.file, Path::new(name))?;
        protected(&fd, true)?;
        let path = self.path.join(name);
        let file = lock(File::from(fd), &path)?;
        Ok(Self { file, path })
    }

    pub fn check_home(&self) -> Result<()> {
        protected(&*self.file, true)
    }

    pub fn identity(&self) -> Result<serde_json::Value> {
        let stat = fstat(&*self.file).map_err(|error| error.to_string())?;
        Ok(
            serde_json::json!({"device":stat.st_dev,"inode":stat.st_ino,"owner":stat.st_uid,"mode":stat.st_mode & 0o7777}),
        )
    }

    pub fn metadata(&self, name: &str) -> Result<Option<serde_json::Value>> {
        match fstatat(&*self.file, name, AtFlags::AT_SYMLINK_NOFOLLOW) {
            Ok(stat) => Ok(Some(
                serde_json::json!({"owner":stat.st_uid,"mode":stat.st_mode & 0o7777,"kind":stat.st_mode & libc::S_IFMT,"device":stat.st_dev,"inode":stat.st_ino}),
            )),
            Err(nix::errno::Errno::ENOENT) => Ok(None),
            Err(error) => Err(format!("claude-home-metadata: {name}: {error}")),
        }
    }

    pub fn read(&self, name: &str) -> Result<Option<Vec<u8>>> {
        if !matches!(
            name,
            "ssh_config"
                | "node-ssh"
                | "known_hosts.routes"
                | "settings.json"
                | ".claude.json"
                | "move-record.json"
        ) {
            return Err("claude-home-read: unmanaged file".into());
        }
        let fd = match openat2(
            &*self.file,
            name,
            OpenHow::new()
                .flags(OFlag::O_RDONLY | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC)
                .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
        ) {
            Ok(fd) => fd,
            Err(nix::errno::Errno::ENOENT) => return Ok(None),
            Err(error) => return Err(format!("claude-home-read: {name}: {error}")),
        };
        let stat = fstat(&fd).map_err(|error| error.to_string())?;
        if stat.st_mode & libc::S_IFMT != libc::S_IFREG
            || stat.st_nlink != 1
            || stat.st_uid != super::owner_uid()
            || stat.st_mode & 0o022 != 0
            || stat.st_size > 4_194_304
        {
            return Err(format!(
                "claude-home-file: {name}: owner, type, links, mode or size"
            ));
        }
        let mut bytes = Vec::new();
        File::from(fd)
            .take(4_194_305)
            .read_to_end(&mut bytes)
            .map_err(|error| error.to_string())?;
        if bytes.len() > 4_194_304 {
            return Err(format!("claude-home-file: {name}: size"));
        }
        Ok(Some(bytes))
    }

    pub fn replace(&self, name: &str, bytes: &[u8]) -> Result<()> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let sequence = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let staged = format!(".{name}.{}.{}", std::process::id(), sequence);
        let fd = openat2(
            &*self.file,
            staged.as_str(),
            OpenHow::new()
                .flags(OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_CLOEXEC)
                .mode(if name == "node-ssh" {
                    Mode::S_IRWXU
                } else {
                    Mode::S_IRUSR | Mode::S_IWUSR
                })
                .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
        )
        .map_err(|error| error.to_string())?;
        let result = (|| {
            let mut file = File::from(fd);
            file.write_all(bytes)
                .and_then(|()| file.sync_all())
                .map_err(|error| error.to_string())?;
            renameat(&*self.file, staged.as_str(), &*self.file, name)
                .map_err(|error| error.to_string())?;
            self.file.sync_all().map_err(|error| error.to_string())
        })();
        let _removed = unlinkat(&*self.file, staged.as_str(), UnlinkatFlags::NoRemoveDir);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// # Panics
    /// Panics only if the protected fixture or charter link contract fails.
    /// ´test:unit:charter-link-replaces-links-and-refuses-regular-files´
    #[test]
    fn charter_link_replaces_links_and_refuses_regular_files() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().expect("fixture");
        let home = root.path().join("claude");
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700))
            .expect("root mode");
        std::fs::create_dir(&home).expect("home");
        std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).expect("home mode");
        let directory = Directory::open(root.path(), &home, false).expect("directory");
        let first = root.path().join("first.md");
        let second = root.path().join("second.md");
        directory
            .ensure_charter_link(&first, true)
            .expect("first link");
        directory
            .ensure_charter_link(&second, true)
            .expect("replacement link");
        assert_eq!(
            std::fs::read_link(home.join("CLAUDE.md")).expect("target"),
            second
        );
        std::fs::remove_file(home.join("CLAUDE.md")).expect("remove link");
        std::fs::write(home.join("CLAUDE.md"), "owner text").expect("regular file");
        assert!(directory.ensure_charter_link(&first, true).is_err());
        assert_eq!(
            std::fs::read(home.join("CLAUDE.md")).expect("retained"),
            b"owner text"
        );
    }

    /// # Panics
    /// Panics only if the matching-copy migration or launch refusal fails.
    /// ´test:unit:claude-charter-copy-migrates-only-at-preparation´
    #[test]
    fn claude_charter_copy_migrates_only_at_preparation() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().expect("fixture");
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700))
            .expect("mode");
        let home = root.path().join("claude");
        std::fs::create_dir(&home).expect("home");
        let charter = root.path().join("publication.md");
        std::fs::write(&charter, "instance charter").expect("publication");
        std::fs::write(home.join("CLAUDE.md"), "instance charter").expect("copy");
        let directory = Directory::open(root.path(), &home, false).expect("directory");
        assert_eq!(
            directory.charter_copy_matches(&charter).expect("preview"),
            Some(true)
        );
        assert!(directory.ensure_charter_link(&charter, false).is_err());
        assert!(directory.ensure_charter_link(&charter, true).is_ok());
        assert_eq!(
            std::fs::read_link(home.join("CLAUDE.md")).expect("link"),
            charter
        );
    }

    /// # Panics
    /// Panics only if fixture setup or the bounded directory lock contract fails.
    /// ´test:unit:claude-directory-lock-refuses-with-path-within-bound´
    #[test]
    fn claude_directory_lock_refuses_with_path_within_bound() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = tempfile::tempdir().expect("fixture");
        std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700))
            .expect("protected fixture");
        let held = Directory::open(root.path(), root.path(), false).expect("first handle");
        let started = Instant::now();
        let now = std::cell::Cell::new(started);
        let mut pauses = Vec::new();
        let error = lock_with(
            File::open(root.path()).expect("contending handle"),
            root.path(),
            || now.get(),
            |pause| {
                pauses.push(pause);
                now.set(now.get() + pause);
            },
        )
        .expect_err("contending handle refuses");
        assert_eq!(
            error,
            format!("claude-home-locked: {}", root.path().display())
        );
        assert_eq!(
            now.get() - started,
            Duration::from_secs(5),
            "lock budget credit"
        );
        assert_eq!(
            pauses,
            vec![Duration::from_millis(25); 200],
            "lock retry steps"
        );
        drop(held);
        assert!(Directory::open(root.path(), root.path(), false).is_ok());
    }
}
