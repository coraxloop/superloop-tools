//! Resolve an owner-side launch from the registered effective runs root.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

fn previous(selected: &Path) -> bool {
    selected
        .file_name()
        .is_some_and(|name| name.as_encoded_bytes().starts_with(b".claude-"))
}

pub(super) fn resolve(
    arguments: &[OsString],
) -> Result<(PathBuf, Option<String>, Option<PathBuf>), String> {
    let private =
        std::env::var_os("LANE_CLAUDE_CUSTODY").as_deref() == Some(std::ffi::OsStr::new("private"));
    let explicit = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    if explicit.as_ref().is_some_and(|path| previous(path)) {
        return Err("claude-home-previous-layout".into());
    }
    if std::env::var_os("LANE_RUN_DIR").is_some() {
        return explicit
            .filter(|path| path.is_absolute())
            .map(|path| (path, None, None))
            .ok_or_else(|| {
                "claude-home-mismatch: boxed form requires explicit configuration".into()
            });
    }
    let runs = std::env::var_os("LANE_RUNS_ROOT").map(PathBuf::from);
    if superloop_cli_common::driver_arguments::option_value(arguments, b'r').is_none()
        && runs.as_ref().is_none_or(|path| !path.is_absolute())
    {
        return Err("runs_root_required: LANE_RUNS_ROOT must be an absolute path".into());
    }
    let (home, name, private_home) = registered_home(runs.as_deref(), arguments)?;
    if private && std::env::var("LANE_CLAUDE_LOOP").ok().as_deref() != Some(name.as_str()) {
        return Err("claude-custody-loop-mismatch".into());
    }
    if explicit.is_some_and(|path| path != home) {
        return Err("claude-home-mismatch".into());
    }
    if !private && !std::fs::symlink_metadata(&home).is_ok_and(|metadata| metadata.is_dir()) {
        return Err("claude-home-absent".into());
    }
    Ok((home, Some(name), Some(private_home)))
}

fn registered_home(
    runs: Option<&Path>,
    arguments: &[OsString],
) -> Result<(PathBuf, String, PathBuf), String> {
    let owner = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or("claude-home-unregistered-loop")?;
    let resume_root = superloop_cli_common::driver_arguments::resume_runs_root(arguments);
    let selected = superloop_cli_common::driver_arguments::selected_runs_root(runs, arguments)
        .ok_or("claude-home-unregistered-loop")?;
    let path = loop_home::registry_path(std::env::var_os("ENTER_LOOP_REGISTRY").as_deref(), &owner);
    let registry = loop_home::load_registry(&path)
        .map_err(|error| format!("claude-home-unregistered-loop: {}", error.message()))?;
    let name = registry
        .matching_runs_root(&owner, &selected)
        .map_err(|error| match error {
            loop_home::registry::RunsRootMatchError::Missing => "claude-home-unregistered-loop",
            loop_home::registry::RunsRootMatchError::Ambiguous => "claude-home-ambiguous-loop",
        })?;
    if let Some(root) = runs.filter(|root| resume_root.is_some() && *root != selected) {
        return Err(format!(
            "claude-home-runs-root-mismatch: LANE_RUNS_ROOT={} run_root={}",
            root.display(),
            selected.display()
        ));
    }
    let private_home = registry
        .row(&name, &owner)
        .map_err(|_| "claude-home-unregistered-loop")?
        .home
        .join("private");
    Ok((
        crate::signin_home::claude_home(&owner, &name),
        name,
        private_home,
    ))
}
