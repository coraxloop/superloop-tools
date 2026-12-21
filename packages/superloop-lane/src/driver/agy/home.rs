//! Resolve an owner-side launch from the registered effective runs root.

use nix::fcntl::{AtFlags, OFlag, OpenHow, RenameFlags, ResolveFlag, openat2, renameat2};
use nix::sys::stat::{Mode, SFlag, fstat, fstatat, mkdirat};
use nix::unistd::symlinkat;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::Read;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

fn previous(selected: &Path) -> bool {
    selected
        .file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(b".agy-"))
}

pub(super) fn resolve(arguments: &[OsString]) -> Result<PathBuf, String> {
    let explicit = std::env::var_os("AGY_HOME").map(PathBuf::from);
    if std::env::var_os("LANE_RUN_DIR").is_some()
        || std::env::var_os("LANE_BOXED_RUNTIME").is_some()
    {
        return Err("backend-unavailable: agy boxed driver is not available".into());
    }
    if explicit.as_ref().is_some_and(|path| previous(path)) {
        return Err("agy-home-previous-layout".into());
    }
    let runs = std::env::var_os("LANE_RUNS_ROOT").map(PathBuf::from);
    if superloop_cli_common::driver_arguments::option_value(arguments, b'r').is_none()
        && runs.as_ref().is_none_or(|path| !path.is_absolute())
    {
        return Err("runs_root_required: LANE_RUNS_ROOT must be an absolute path".into());
    }
    let home = registered_home(runs.as_deref(), arguments)?;
    if explicit.is_some_and(|path| path != home) {
        return Err("agy-home-mismatch".into());
    }
    if !std::fs::symlink_metadata(&home).is_ok_and(|metadata| metadata.is_dir()) {
        return Err("agy-home-absent".into());
    }
    Ok(home)
}

fn registered_home(runs: Option<&Path>, arguments: &[OsString]) -> Result<PathBuf, String> {
    let owner = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or("agy-home-unregistered-loop")?;
    let resume_root = superloop_cli_common::driver_arguments::resume_runs_root(arguments);
    let selected = superloop_cli_common::driver_arguments::selected_runs_root(runs, arguments)
        .ok_or("agy-home-unregistered-loop")?;
    let path = loop_home::registry_path(std::env::var_os("ENTER_LOOP_REGISTRY").as_deref(), &owner);
    let registry = loop_home::load_registry(&path)
        .map_err(|error| format!("agy-home-unregistered-loop: {}", error.message()))?;
    let name = registry
        .matching_runs_root(&owner, &selected)
        .map_err(|error| match error {
            loop_home::registry::RunsRootMatchError::Missing => "agy-home-unregistered-loop",
            loop_home::registry::RunsRootMatchError::Ambiguous => "agy-home-ambiguous-loop",
        })?;
    if let Some(root) = runs.filter(|root| resume_root.is_some() && *root != selected) {
        return Err(format!(
            "agy-home-runs-root-mismatch: LANE_RUNS_ROOT={} run_root={}",
            root.display(),
            selected.display()
        ));
    }
    Ok(crate::signin_home::agy_home(&owner, &name))
}

/// Prepare the ordinary vendor home after registry selection, before spawn.
pub(super) fn prepare(home: &Path) -> Result<(), String> {
    let owner = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or("agy-home-unregistered-loop")?;
    let charter = crate::signin_home::charter(&owner, None)
        .map_err(|error| format!("agy-charter-source: {error}"))?;
    prepare_with_source(home, &charter)
}

fn prepare_with_source(home: &Path, charter: &Path) -> Result<(), String> {
    crate::signin_home::validate_charter(charter).map_err(|_| {
        format!(
            "agy-charter-source: published worker charter at {} is missing or unreadable; restore the instance publication before retrying",
            charter.display()
        )
    })?;
    let gemini = checked_gemini(home)?;
    let mut nonce = [0_u8; 16];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut source| source.read_exact(&mut nonce))
        .map_err(|error| format!("agy-charter-link: temporary name: {error}"))?;
    let mut nonce_hex = String::with_capacity(32);
    for byte in nonce {
        write!(&mut nonce_hex, "{byte:02x}")
            .map_err(|error| format!("agy-charter-link: temporary name: {error}"))?;
    }
    let staged = format!(".AGENTS.md.{nonce_hex}");
    symlinkat(charter, &gemini, staged.as_str())
        .map_err(|error| format!("agy-charter-link: {error}"))?;
    let result = publish_link(&gemini, charter, &staged);
    if fstatat(&gemini, staged.as_str(), AtFlags::AT_SYMLINK_NOFOLLOW)
        .is_ok_and(|stat| SFlag::from_bits_truncate(stat.st_mode) == SFlag::S_IFLNK)
    {
        let _ = nix::unistd::unlinkat(
            &gemini,
            staged.as_str(),
            nix::unistd::UnlinkatFlags::NoRemoveDir,
        );
    }
    result
}

fn checked_gemini(home: &Path) -> Result<OwnedFd, String> {
    let directory = nix::fcntl::open(
        home,
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::empty(),
    )
    .map_err(|error| format!("agy-home-unsafe: {error}"))?;
    let stat = fstat(&directory).map_err(|error| format!("agy-home-unsafe: {error}"))?;
    if stat.st_uid != nix::unistd::Uid::effective().as_raw() || stat.st_mode & 0o022 != 0 {
        return Err(format!(
            "agy-home-unsafe: {} owner uid expected {}, observed {}; mode must exclude group and other write, observed {:04o}",
            home.display(),
            nix::unistd::Uid::effective().as_raw(),
            stat.st_uid,
            stat.st_mode & 0o7777
        ));
    }
    match mkdirat(&directory, ".gemini", Mode::S_IRWXU) {
        Ok(()) | Err(nix::errno::Errno::EEXIST) => {}
        Err(error) => return Err(format!("agy-gemini-unsafe: {error}")),
    }
    let gemini = openat2(
        &directory,
        ".gemini",
        OpenHow::new()
            .flags(OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )
    .map_err(|error| format!("agy-gemini-unsafe: {error}"))?;
    let stat = fstat(&gemini).map_err(|error| format!("agy-gemini-unsafe: {error}"))?;
    if stat.st_uid != nix::unistd::Uid::effective().as_raw() || stat.st_mode & 0o022 != 0 {
        return Err(format!(
            "agy-gemini-unsafe: {} owner uid expected {}, observed {}; mode must exclude group and other write, observed {:04o}",
            home.join(".gemini").display(),
            nix::unistd::Uid::effective().as_raw(),
            stat.st_uid,
            stat.st_mode & 0o7777
        ));
    }
    Ok(gemini)
}

fn publish_link(gemini: &OwnedFd, charter: &Path, staged: &str) -> Result<(), String> {
    (|| {
        let current = fstatat(&gemini, "AGENTS.md", AtFlags::AT_SYMLINK_NOFOLLOW);
        match current {
            Ok(stat) if SFlag::from_bits_truncate(stat.st_mode) != SFlag::S_IFLNK => {
                Err("agy-charter-link: unexpected object".to_owned())
            }
            Ok(_) => {
                let current = std::fs::read_link(format!(
                    "/proc/self/fd/{}/AGENTS.md",
                    std::os::fd::AsRawFd::as_raw_fd(&gemini)
                ));
                if current.as_ref().is_ok_and(|target| target == charter) {
                    return Ok(());
                }
                renameat2(
                    &gemini,
                    staged.as_str(),
                    &gemini,
                    "AGENTS.md",
                    RenameFlags::RENAME_EXCHANGE,
                )
                .map_err(|error| format!("agy-charter-link: {error}"))?;
                let displaced = fstatat(&gemini, staged.as_str(), AtFlags::AT_SYMLINK_NOFOLLOW)
                    .map_err(|error| format!("agy-charter-link: displaced object: {error}"))?;
                if SFlag::from_bits_truncate(displaced.st_mode) != SFlag::S_IFLNK {
                    renameat2(
                        &gemini,
                        staged.as_str(),
                        &gemini,
                        "AGENTS.md",
                        RenameFlags::RENAME_EXCHANGE,
                    )
                    .map_err(|error| {
                        format!(
                            "agy-charter-link: restore unexpected object from {staged}: {error}"
                        )
                    })?;
                    return Err(
                        "agy-charter-link: unexpected object appeared during replacement".into(),
                    );
                }
                Ok(())
            }
            Err(nix::errno::Errno::ENOENT) => match renameat2(
                &gemini,
                staged.as_str(),
                &gemini,
                "AGENTS.md",
                RenameFlags::RENAME_NOREPLACE,
            ) {
                Ok(()) => Ok(()),
                Err(error) => {
                    if error == nix::errno::Errno::EEXIST {
                        let present = fstatat(&gemini, "AGENTS.md", AtFlags::AT_SYMLINK_NOFOLLOW)
                            .map_err(|error| format!("agy-charter-link: {error}"))?;
                        if SFlag::from_bits_truncate(present.st_mode) == SFlag::S_IFLNK
                            && std::fs::read_link(format!(
                                "/proc/self/fd/{}/AGENTS.md",
                                std::os::fd::AsRawFd::as_raw_fd(&gemini)
                            ))
                            .is_ok_and(|target| target == charter)
                        {
                            return Ok(());
                        }
                    }
                    Err(format!("agy-charter-link: {error}"))
                }
            },
            Err(error) => Err(format!("agy-charter-link: {error}")),
        }
    })()
}

#[cfg(test)]
mod tests {
    use super::prepare_with_source;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    /// # Panics
    /// Panics only if the local fixture or alias refusal fails.
    /// ´test:unit:gemini-alias-refuses-before-writing-through-it´
    #[test]
    fn gemini_alias_refuses_before_writing_through_it() {
        let root = tempfile::tempdir().expect("root");
        let home = root.path().join("agy");
        let outside = root.path().join("outside");
        fs::create_dir(&home).expect("home");
        fs::create_dir(&outside).expect("outside");
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).expect("home mode");
        fs::set_permissions(&outside, fs::Permissions::from_mode(0o700)).expect("outside mode");
        let charter = root.path().join("charter.md");
        fs::write(&charter, b"charter\n").expect("charter");
        std::os::unix::fs::symlink(&outside, home.join(".gemini")).expect("alias");
        let refusal = prepare_with_source(&home, &charter).expect_err("alias refusal");
        assert!(refusal.starts_with("agy-gemini-unsafe:"), "{refusal}");
        assert!(
            fs::read_dir(&outside)
                .expect("alias target")
                .next()
                .is_none()
        );
    }
}
