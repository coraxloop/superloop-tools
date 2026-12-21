//! Resolve an owner-side launch from the registered effective runs root.

use nix::fcntl::{AtFlags, OFlag, OpenHow, RenameFlags, ResolveFlag, openat2, renameat2};
use nix::sys::stat::{Mode, SFlag, fstat, fstatat, mkdirat};
use nix::unistd::symlinkat;
use std::ffi::OsString;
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
    let charter = owner.join(".local/share/orchestration-instance/docs/tools/worker-charter.md");
    crate::signin_home::validate_charter(&charter)
        .map_err(|error| format!("agy-charter-source: {error}"))?;
    let directory = nix::fcntl::open(
        home,
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::empty(),
    )
    .map_err(|error| format!("agy-home-unsafe: {error}"))?;
    let stat = fstat(&directory).map_err(|error| format!("agy-home-unsafe: {error}"))?;
    if stat.st_uid != nix::unistd::Uid::effective().as_raw() {
        return Err("agy-home-unsafe: wrong owner".into());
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
        return Err("agy-gemini-unsafe: owner or mode".into());
    }
    match fstatat(&gemini, "AGENTS.md", AtFlags::AT_SYMLINK_NOFOLLOW) {
        Ok(stat) if SFlag::from_bits_truncate(stat.st_mode) != SFlag::S_IFLNK => {
            return Err("agy-charter-link: unexpected object".into());
        }
        Ok(_) | Err(nix::errno::Errno::ENOENT) => {}
        Err(error) => return Err(format!("agy-charter-link: {error}")),
    }
    let current = std::fs::read_link(format!(
        "/proc/self/fd/{}/AGENTS.md",
        std::os::fd::AsRawFd::as_raw_fd(&gemini)
    ));
    if current.as_ref().is_ok_and(|target| target == &charter) {
        return Ok(());
    }
    let staged = format!(".AGENTS.md.{}", std::process::id());
    symlinkat(&charter, &gemini, staged.as_str())
        .map_err(|error| format!("agy-charter-link: {error}"))?;
    let result = renameat2(
        &gemini,
        staged.as_str(),
        &gemini,
        "AGENTS.md",
        RenameFlags::empty(),
    );
    if result.is_err() {
        let _ = nix::unistd::unlinkat(
            &gemini,
            staged.as_str(),
            nix::unistd::UnlinkatFlags::NoRemoveDir,
        );
    }
    result.map_err(|error| format!("agy-charter-link: {error}"))
}
