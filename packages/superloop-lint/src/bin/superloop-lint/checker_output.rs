//! Linter-owned checker output, report and stamp composition.
use super::output::{ExitClass, redact_text, stdout_tty_refusal_record};
use super::policy;
use super::policy::{
    emit, emit_control_plane_record, init_json_tracing_with_debug, install_json_panic_hook,
};
use publication::PublicationChange;
use std::io;
use std::process::ExitCode;
use superloop_file_publication as publication;

/// A completed checker verdict and its report.
pub struct CheckOutcome<Report> {
    pub report: Report,
    pub clean: bool,
}

/// Run an ADR-014 checker that produces a JSON report and a verdict.
///
/// Installs the JSON panic hook and stderr tracing, runs the check, and
/// publishes the result through [`finish_check_command`] under the
/// active output mode: direct-mode stdout (refused on a terminal, exit
/// class 2) or a build-mode report asset plus success stamp. The `run`
/// closure returns a completed verdict even when it found defects. A dirty
/// verdict publishes its report but leaves the stamp untouched and exits 3.
/// `Err` is reserved for an incomplete command and exits 1.
pub fn run_check_command<Report, CommandError, Run>(
    command_name: &str,
    debug: bool,
    default_level: tracing::Level,
    output: &CheckOutputArgs,
    run: Run,
) -> ExitCode
where
    Report: serde::Serialize,
    CommandError: std::fmt::Display,
    Run: FnOnce() -> Result<CheckOutcome<Report>, CommandError>,
{
    install_json_panic_hook(command_name);
    init_json_tracing_with_debug(debug, default_level);

    // Direct mode (no --write-report/--write-stamp) refuses terminal stdout *before*
    // any semantic work: the JSON result would have nowhere safe to go,
    // so running the check first would be wasted work and could touch
    // the filesystem on the way. Build mode has an explicit report/stamp
    // destination and is exempt. `finish_check_command` still performs
    // its own refusal for direct callers.
    if output.report.is_none()
        && output.stamp.is_none()
        && let Some(record) = stdout_tty_refusal_record(command_name)
    {
        let _ignored = emit_control_plane_record(&record);
        return ExitClass::Usage.exit_code();
    }

    let outcome = match run() {
        Ok(outcome) => outcome,
        Err(error) => {
            // ADR-010: arbitrary errors may embed credential URLs.
            tracing::error!(error = %redact_text(&error.to_string()), "command failed");
            return ExitClass::Failure.exit_code();
        }
    };

    if let Err(error) = policy::require_consistent_runtime() {
        tracing::error!(error = %error, "Python reader runtime refused");
        return ExitClass::Failure.exit_code();
    }

    let published = if outcome.clean {
        finish_check_command(command_name, output, &outcome.report)
    } else {
        match (&output.report, &output.stamp) {
            (None, None) => finish_check_command(command_name, output, &outcome.report),
            (Some(report_path), Some(stamp_path)) => validate_outputs(report_path, stamp_path)
                .and_then(|()| {
                    write_json_report_if_changed(report_path, &outcome.report)
                        .map(|_change| ())
                        .map_err(CheckResultError::from)
                }),
            _ => Err(CheckResultError::InvalidMode),
        }
    };

    match published {
        Ok(()) if outcome.clean => ExitClass::Success.exit_code(),
        Ok(()) => ExitCode::from(3),
        Err(CheckResultError::TtyRefusal) => ExitClass::Usage.exit_code(),
        Err(error) => {
            tracing::error!(error = %error, "failed to publish the check result");
            ExitClass::Failure.exit_code()
        }
    }
}

/// Touch an ADR-014 stamp file: create it empty when absent, update
/// the modification time of an existing empty stamp, and refuse a
/// nonempty one.
///
/// A stamp is empty by contract — the JSON report is a separate asset
/// — so bytes in an existing stamp mean something other than this
/// command wrote it. Refusing (rather than truncating) is
/// non-destructive: the foreign bytes survive for inspection, no
/// fresh success stamp appears, and the build graph keeps the target
/// dirty. A failing command must not call this at all.
///
/// This strict rule governs only checker `--write-stamp` outputs, whose
/// mtime is a freshness oracle. `build_always_stale` build-dir markers
/// (the generator and cargo-lane wrappers, publication mirrors) are a
/// distinct class: they are never consulted for freshness, so they use
/// plain shell `touch` by design and deliberately do not route here
/// (reviewed as F4-003 — not a policy bypass).
///
/// # Errors
///
/// Returns the underlying I/O error, or an `InvalidData` error for an
/// existing nonempty stamp.
pub fn touch_stamp(path: &std::path::Path) -> io::Result<()> {
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
    {
        Ok(_created) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
            let file = std::fs::File::options().write(true).open(path)?;
            let length = file.metadata()?.len();
            if length > 0 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "stamp {} holds {length} byte(s); a stamp is empty by contract, \
                         refusing to re-date foreign bytes",
                        path.display(),
                    ),
                ));
            }
            let now = std::time::SystemTime::now();
            file.set_times(
                std::fs::FileTimes::new()
                    .set_accessed(now)
                    .set_modified(now),
            )
        }
        Err(error) => Err(error),
    }
}

/// Output arguments shared by ADR-014 checker binaries.
///
/// A checker runs in one of two modes:
///
/// - **direct** — no `--write-report`/`--write-stamp`: the JSON result goes to
///   stdout (refused on a terminal) and no stamp is touched;
/// - **build** — both `--write-report` and `--write-stamp`: the result is published
///   as an explicit report asset (compare-if-changed), the stamp is
///   touched only after a successful report write, and stdout stays
///   empty.
///
/// `clap` enforces the reciprocal requirement, so a lone `--write-report` or
/// `--write-stamp` is a usage error before the command runs.
#[derive(clap::Args, Debug)]
pub struct CheckOutputArgs {
    /// Build mode: write the JSON result to this explicit report file.
    #[arg(long = "write-report", value_name = "FILE", requires = "stamp")]
    pub report: Option<std::path::PathBuf>,

    /// Build mode: touch this success stamp after publishing the report.
    #[arg(long = "write-stamp", value_name = "FILE", requires = "report")]
    pub stamp: Option<std::path::PathBuf>,
}

/// Failure publishing a check result through [`finish_check_command`].
#[derive(Debug, thiserror::Error)]
pub enum CheckResultError {
    /// Identified readers observed incompatible interpreter versions.
    #[error("{0}")]
    InconsistentRuntime(String),

    /// Direct mode refused because stdout is a terminal (exit class 2).
    #[error("stdout is a terminal; refusing to write result data")]
    TtyRefusal,

    /// Exactly one of `--write-report`/`--write-stamp` was supplied. `clap` normally
    /// prevents this; the variant keeps the finalizer total.
    #[error("invalid checker output mode: --write-report and --write-stamp are all-or-nothing")]
    InvalidMode,

    /// The report could not be published or the stamp could not be
    /// touched.
    #[error("failed to publish the check result")]
    Io(#[from] io::Error),

    /// Build mode named one destination for both the report and the
    /// stamp; a stamp holding JSON bytes would contradict its
    /// empty-stamp role.
    #[error("aliased checker outputs: {0}")]
    AliasedOutputs(#[from] publication::AliasedOutputs),
}

fn validate_outputs(
    report: &std::path::Path,
    stamp: &std::path::Path,
) -> Result<(), CheckResultError> {
    publication::ensure_distinct_outputs(&[("--report", report), ("--stamp", stamp)]).map_err(
        |error| match error {
            publication::OutputValidationError::AliasedOutputs(alias) => alias.into(),
            publication::OutputValidationError::WorkingDirectory(source) => source.into(),
            other => CheckResultError::Io(io::Error::other(other)),
        },
    )
}

/// Publish a successful check result under the active output mode.
///
/// In direct mode the report is written to stdout (refused on a
/// terminal). In build mode the report is written compare-if-changed to
/// its explicit path and only then is the success stamp touched, so a
/// failed report publication never leaves a fresh stamp behind. Callers
/// must invoke this only when the semantic check succeeded; a failed
/// check leaves stdout empty and emits diagnostics on stderr.
///
/// # Errors
///
/// Returns [`CheckResultError::TtyRefusal`] in direct mode when stdout is
/// a terminal, [`CheckResultError::InvalidMode`] if only one build-mode
/// path is set, [`CheckResultError::InconsistentRuntime`] for mixed readers,
/// or [`CheckResultError::Io`] on a write failure.
pub fn finish_check_command<T: serde::Serialize>(
    command_name: &str,
    output: &CheckOutputArgs,
    report: &T,
) -> Result<(), CheckResultError> {
    policy::require_consistent_runtime()
        .map_err(|error| CheckResultError::InconsistentRuntime(error.to_string()))?;
    match (&output.report, &output.stamp) {
        (None, None) => {
            if let Some(record) = stdout_tty_refusal_record(command_name) {
                let _ignored = emit_control_plane_record(&record);
                return Err(CheckResultError::TtyRefusal);
            }
            emit(report)?;
            Ok(())
        }

        (Some(report_path), Some(stamp_path)) => {
            validate_outputs(report_path, stamp_path)?;
            // The checker CLI contract reports the check result, not
            // the publication's freshness components; a mode-repaired
            // report is still a current report.
            let _change = write_json_report_if_changed(report_path, report)?;
            touch_stamp(stamp_path)?;
            Ok(())
        }

        _ => Err(CheckResultError::InvalidMode),
    }
}

/// Write `value` as one JSON object plus trailing newline to `path`,
/// skipping the write when the current contents already match.
///
/// The report is staged in a sibling temp file and atomically renamed,
/// so a partial write never leaves a truncated report. The staged file
/// carries the public publication mode before the rename, so a report
/// does not inherit the owner-only mode of the temporary. The
/// compare-if-changed skip keeps ninja `restat` from cascading rebuilds
/// on unchanged results.
///
/// Freshness is bytes **and** mode (R2-N04): a report whose bytes are
/// current but whose mode is not `0o644` is repaired in place, leaving
/// its bytes and their modification time alone. The typed
/// [`PublicationChange`] says which of the two happened.
fn write_json_report_if_changed<T: serde::Serialize>(
    path: &std::path::Path,
    value: &T,
) -> io::Result<PublicationChange> {
    let mut bytes = policy::publication_json(value)?;
    bytes.push(b'\n');

    publication::publish_file(path, &bytes, publication::PublicationMode::Public)
}

#[cfg(test)]
#[path = "checker_output/tests.rs"]
mod tests;
