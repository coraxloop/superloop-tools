use std::io::{self, Write as _};
use std::path::Path;
use std::process::ExitCode;
use std::time::{Instant, SystemTime};

use super::{
    INTERNAL_DIAGNOSTIC, PUBLICATION_DIAGNOSTIC, USAGE_DIAGNOSTIC, observe, parse_args,
    publish_failure, publish_observation,
};

pub fn main(arguments: Vec<std::ffi::OsString>) -> ExitCode {
    install_panic_hook();
    let started = Instant::now();
    match std::panic::catch_unwind(|| run_main(started, arguments)) {
        Ok(exit) => exit,
        Err(_panic) => {
            let stdout = io::stdout();
            let mut output = stdout.lock();
            if publish_failure(INTERNAL_DIAGNOSTIC, started.elapsed(), &mut output).is_err() {
                emit_stderr(PUBLICATION_DIAGNOSTIC);
            }
            ExitCode::from(1)
        }
    }
}

fn run_main(started: Instant, arguments: Vec<std::ffi::OsString>) -> ExitCode {
    let Some(config) = parse_args(arguments) else {
        emit_stderr(USAGE_DIAGNOSTIC);
        return ExitCode::from(2);
    };

    let observation = match observe(&config, SystemTime::now()) {
        Ok(observation) => observation,
        Err(error) => {
            let stdout = io::stdout();
            let mut output = stdout.lock();
            if publish_failure(error.diagnostic(), started.elapsed(), &mut output).is_err() {
                emit_stderr(PUBLICATION_DIAGNOSTIC);
            }
            return ExitCode::from(1);
        }
    };
    match crate::driver::claude::workspace::stale_grants_for_run(&config.run_dir) {
        Ok(grants) => {
            for (path, uid) in grants {
                emit_stderr(
                    format!(
                        "claude-workspace-grant: stale {}\n",
                        serde_json::json!({"path":path,"loop_uid":uid})
                    )
                    .as_bytes(),
                );
            }
        }
        Err(error) => emit_stderr(format!("{error}\n").as_bytes()),
    }
    match private_claude_lease(&config.run_dir) {
        Ok(Some(lease)) => emit_stderr(format!("claude-provider-lease: {lease}\n").as_bytes()),
        Ok(None) => {}
        Err(error) => emit_stderr(format!("claude-provider-lease: {error}\n").as_bytes()),
    }
    let status = observation.verdict().status();
    let stdout = io::stdout();
    let mut output = stdout.lock();
    if publish_observation(&observation, started.elapsed(), &mut output).is_err() {
        emit_stderr(PUBLICATION_DIAGNOSTIC);
        return ExitCode::from(1);
    }
    ExitCode::from(status)
}

fn private_claude_lease(run_dir: &Path) -> Result<Option<serde_json::Value>, String> {
    let owner_home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .ok_or("HOME is absent")?;
    let cache = owner_home.join(".cache/loops");
    let Ok(relative) = run_dir.strip_prefix(cache) else {
        return Ok(None);
    };
    let words = relative.iter().collect::<Vec<_>>();
    if words.len() != 4 || words[1] != "tmp" || words[2] != "lanes" {
        return Ok(None);
    }
    let loop_name = words[0].to_str().ok_or("loop name is not UTF-8")?;
    let settings = crate::settings::Settings::read(
        &owner_home
            .join(".config/loops")
            .join(loop_name)
            .join("workers.toml"),
    )
    .map_err(|error| error.to_string())?;
    let entry = settings.entry_bin.as_deref().ok_or("entry_bin is absent")?;
    let driver = settings
        .driver_argv
        .first()
        .ok_or("driver_argv is absent")?;
    let deadline = Instant::now() + std::time::Duration::from_secs(30);
    crate::credential::boxed_claude_entry_call(
        entry,
        loop_name,
        Path::new(driver),
        "lease-state",
        &[],
        deadline,
    )
    .map(Some)
    .map_err(|error| error.to_string())
}

fn install_panic_hook() {
    std::panic::set_hook(Box::new(|_panic| {}));
}

fn emit_stderr(diagnostic: &[u8]) {
    let stderr = io::stderr();
    let mut output = stderr.lock();
    let _ignored = output.write_all(diagnostic).and_then(|()| output.flush());
}
