//! Durable driver commands kept separate from the box command grammar.

#[path = "../../../lane-lifecycle/src/monitor_lock.rs"]
pub(crate) mod monitor_lock;

pub mod agy;
pub mod claude;
pub mod codex;
pub mod follow;
pub mod status;

use std::ffi::OsString;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn invocation_runs_root(arguments: &[OsString]) -> Option<PathBuf> {
    let runs = std::env::var_os("LANE_RUNS_ROOT").map(PathBuf::from);
    superloop_cli_common::driver_arguments::selected_runs_root(runs.as_deref(), arguments)
}

fn registered_priority_loop(home: &Path, runs_root: &Path) -> Result<String, &'static str> {
    let path = loop_home::registry_path(std::env::var_os("ENTER_LOOP_REGISTRY").as_deref(), home);
    let registry = loop_home::load_registry(&path).map_err(|_| "registry unreadable")?;
    registry
        .matching_runs_root(home, runs_root)
        .map_err(|error| match error {
            loop_home::registry::RunsRootMatchError::Missing => "no matching registry row",
            loop_home::registry::RunsRootMatchError::Ambiguous => "multiple matching registry rows",
        })
}

fn priority_loop(runs_root: Option<&Path>) -> Result<String, &'static str> {
    let runs_root = runs_root.ok_or("runs root absent")?;
    let home = crate::caller_home().map_err(|_| "caller home unavailable")?;
    registered_priority_loop(&home, runs_root)
}

const fn priority_role(
    boxed: bool,
    resolved: bool,
    inherited: bool,
) -> superloop_cli_common::host_priority::ChainRole {
    use superloop_cli_common::host_priority::ChainRole;
    if boxed || (!resolved && inherited) {
        ChainRole::Descendant
    } else {
        ChainRole::Entry
    }
}

fn establish_priority(runs_root: Option<&Path>) {
    let boxed = std::env::var_os("LANE_RUN_DIR").is_some();
    let loop_name = (!boxed).then(|| priority_loop(runs_root)).transpose();
    let inherited = superloop_cli_common::host_priority::inherited_marker().is_some();
    let role = priority_role(
        boxed,
        loop_name.as_ref().is_ok_and(Option::is_some),
        inherited,
    );
    if let Err(reason) = &loop_name
        && !inherited
    {
        drop(writeln!(
            io::stderr().lock(),
            "host priority: {reason}; using unnamed addition"
        ));
    }
    // SAFETY: both backend entries call this before executing a child or starting threads.
    #[allow(unsafe_code)]
    unsafe {
        superloop_cli_common::host_priority::apply(
            loop_name.as_ref().ok().and_then(Option::as_deref),
            role,
            &mut io::stderr().lock(),
        );
    }
}

/// Dispatch one public driver command without changing the box command grammar.
pub fn command(arguments: &[OsString]) -> ExitCode {
    let Some((action, rest)) = arguments.split_first() else {
        return usage();
    };
    if action == "status" {
        return status::command(rest.to_vec());
    }
    if action == "follow" {
        return follow::command(rest.to_vec());
    }
    if action != "start" && action != "resume" {
        return usage();
    }
    let [flag, backend, arguments @ ..] = rest else {
        return usage();
    };
    if flag != "--backend" {
        return usage();
    }
    if action == "resume"
        && !arguments.iter().any(|word| {
            use std::os::unix::ffi::OsStrExt as _;
            word.as_bytes().starts_with(b"-r")
        })
    {
        return usage();
    }
    match backend.to_str() {
        Some("claude") => claude::command(arguments.to_vec()),
        Some("codex") => codex::command(arguments.to_vec()),
        Some("agy") => agy::command(arguments.to_vec()),
        _ => usage(),
    }
}

fn usage() -> ExitCode {
    let record = superloop_machine_output::ControlPlaneRecord::usage_error(
        "superloop-lane",
        "driver {start|resume} --backend {claude|codex|agy} ARGS; driver status RUN; driver follow RUN [--save-offset]",
    );
    if superloop_machine_output::emit_control_plane_record(&record).is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::from(2)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{priority_role, registered_priority_loop};
    use superloop_cli_common::driver_arguments::selected_runs_root;

    /// # Panics
    /// Panics if the fixture registry cannot be written or the driver's
    /// selected loop differs from the row that owns the runs root.
    /// ´test:unit:driver-priority-resolves-registered-runs-root´
    #[test]
    fn driver_priority_resolves_registered_runs_root() {
        let fixture = tempfile::tempdir().expect("fixture home");
        let home = fixture.path();
        let config = home.join(".config/loops");
        fs::create_dir_all(&config).expect("configuration directory");
        let runs = home.join("registered-runs");
        let special_runs = home.join("special-runs");
        let registry = config.join("registry.toml");
        fs::write(
            &registry,
            format!(
                "namespace = \"org.superloop-tools.loophome.registry\"\nversion = [1, 0, 0]\nloops = [{{ name = \"alpha\", uid = 41001, launch = \"src\", runs_root = \"{}\" }}, {{ name = \"orchestration\", uid = 41002, launch = \"src\", runs_root = \"{}\" }}, {{ name = \"beta\", uid = 41003, launch = \"src\" }}]\n",
                runs.display(), special_runs.display()
            ),
        )
        .expect("registered row");
        assert_eq!(
            registered_priority_loop(home, &runs).as_deref(),
            Ok("alpha")
        );
        assert_eq!(
            registered_priority_loop(home, &home.join(".var/loops/beta/runs")).as_deref(),
            Ok("beta")
        );
        let resume = home.join(".var/loops/beta/runs/round");
        assert_eq!(
            selected_runs_root(
                Some(runs.as_path()),
                &["-d".into(), resume.into_os_string()]
            ),
            Some(home.join(".var/loops/beta/runs"))
        );
        let special = registered_priority_loop(home, &special_runs).expect("special row");
        assert_eq!(
            superloop_cli_common::host_priority::increment(Some(&special)),
            5
        );
        assert_eq!(
            registered_priority_loop(home, &home.join("other-runs")),
            Err("no matching registry row")
        );
        fs::write(registry, "invalid registry").expect("unreadable registry fixture");
        assert_eq!(
            registered_priority_loop(home, &runs),
            Err("registry unreadable")
        );
    }

    /// ´test:unit:driver-priority-follows-checked-descendant-chain´
    #[test]
    fn driver_priority_follows_checked_descendant_chain() {
        use superloop_cli_common::host_priority::ChainRole;

        assert_eq!(priority_role(true, false, true), ChainRole::Descendant);
        assert_eq!(priority_role(true, false, false), ChainRole::Descendant);
        assert_eq!(priority_role(false, false, true), ChainRole::Descendant);
        assert_eq!(priority_role(false, false, false), ChainRole::Entry);
        assert_eq!(priority_role(false, true, true), ChainRole::Entry);
    }
}
