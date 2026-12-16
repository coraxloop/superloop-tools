// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Torrust project contributors

//! # Test index
//!
//! | Test | Area | Claim |
//! |------|------|-------|
//! | [`selected_exit_codes_match_the_command_contract`] | observation | CLI exit mapping is limited to the four established statuses. |
//! | [`terminal_help_and_version_keep_their_contracts`] | observation | Help and version parse to successful control records; terminal refusal has its declared kind. |
//! | [`failed_observation_delivery_keeps_the_selected_exit`] | observation | Secondary stderr delivery does not change the selected semantic exit. |
//! | [`panic_and_terminal_records_keep_identity`] | identity | Panic and terminal refusal records retain the process identity without exposing a panic payload. |
//! | [`unavailable_running_image_is_named_without_refusing`] | identity | A missing running-image handle is a named absence, never an execution prerequisite. |

//! Command-line entrypoint for the label-calculus linter.
//!
//! # Output contract
//!
//! This command follows the global JSON-only output contract of (´[TOOLS-spec:output:machine-json-streams]´).
//! Stdout carries exactly one JSON result object followed by one newline, stderr
//! carries JSON control-plane and diagnostic records, and stdout is refused when
//! it is attached to a terminal.
//!
//! # Documented exit-code exception
//!
//! (´[TOOLS-spec:output:machine-json-streams]´) leaves the exit-code taxonomy beyond the shared `success`,
//! `failure`, and `usage` classes to the owning command's contract. A check that
//! runs to completion and reports findings has not failed as a command: it has
//! produced its result. Emitting that result on stdout while still signalling
//! the outcome in the exit status needs one command-specific class, so this
//! command adds exit code 3 for "the check completed and found failures". The
//! shared classes keep their meanings, and stdout stays empty for both of them.
//!
//! | Code | Meaning |
//! |------|---------|
//! | 0    | The command completed and the corpus is in good standing. |
//! | 1    | The command itself failed; stdout is empty. |
//! | 2    | Usage failure, including stdout TTY refusal; stdout is empty. |
//! | 3    | The command completed and found failures; stdout carries the report. |
//!
//! The fix command takes the same taxonomy: by default it reports what the
//! sweep would do and writes nothing, while `--write` applies the reported
//! changes. It exits 0 when the sweep handled every label it was asked for, and
//! 3 when it completed but left findings — an asset whose standard place it
//! refused to write, say. Refusing to write against a working tree with changes
//! is a precondition failure of the command itself, so that exits 1 with an
//! empty stdout.
//!
//! The fmt command reaches 3 in `--check` mode when it completed and found files
//! whose formatted bytes differ. It also reaches 3 in either mode when a file
//! was recorded as a rejection: a source that cannot be read, one whose bytes
//! the parser cannot take as UTF-8, or one the integrity guard refuses. Write
//! mode exits 0 when it applied its guarded changes with nothing rejected.
//! Traversal and write failures are command failures, so they exit 1 with empty
//! stdout.
//!
//! The assemble command takes the same taxonomy as the check, because it is one:
//! its default mode is the exact-byte freshness comparison of (´[TOOLS-rule:lintcontracts:projections]´) and
//! nothing else, so a publication that is not what its parts say it is exits 3
//! with the report on stdout. With `--write` the publications are regenerated
//! first, and the staleness it repaired is no longer reported — what remains at
//! exit 3 is what writing could not fix, such as a manifest listing a part that
//! is not there.
//!
//! The project command takes the same taxonomy as the check, because in its
//! default mode it is one: it regenerates both projections of ADR-T-017 and
//! compares them to the committed bytes, writing nothing, so a projection that is
//! not what its labels say it is exits 3 with the report on stdout. With `--write`
//! the projections are rewritten first, and what remains at exit 3 is what writing
//! could not fix.
//!
//! There is no fix mode for the claim profile, and the absence is a consequence of
//! ADR-T-017's own kind assignment rather than an omission. A claim stands on an
//! authorship warrant: the author of a test chooses what the test establishes and
//! what to call that statement, and no rule computes it. A sweep that wrote claims
//! would be inventing the one thing the policy asks a person for. The check runs
//! the claim pass automatically, staged, like every other pass it runs.
//!
//! The report, coverage, and shape commands are informational and therefore never
//! produce code 3. The report describes the reference graph and decides nothing about
//! it: uncited mints are ordinary, and the citations that do fail are the
//! check's verdict, restated here for a reviewer's convenience rather than
//! judged a second time. The shape command measures sizes and decides nothing
//! about them either: a long environment may be exactly right, a short one may
//! be the sharpest paragraph in the corpus, and a gate over size would be wrong
//! about both. The coverage command measures what the claims come to and decides
//! nothing about that: a statement nobody cites is the ordinary case, and an
//! intent nobody has kept is a promise written down rather than a rule broken —
//! which is the whole reason ADR-T-017 makes uncoveredness a report line instead
//! of a tracker column. Either command exits 0 however long its listings are; 1 and 2
//! keep their shared meanings, so a caller can still tell "the report is in your
//! hands" from "the command did not run".

#[path = "superloop-lint/checker_output.rs"]
mod checker_output;

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand};
use serde::Serialize;
use superloop_lint::observation::{self, Attribution, StageId, within_stage};
use superloop_lint::observation::{
    Entry, FailureClass, Operation as ObservedOperation, Output, Publication, WorkCounter,
};
use superloop_lint::output_policy as policy;
use superloop_lint::{
    AssemblyWritePlan, BurnWritePlan, Configuration, Control, ControlWritePlan, DEFAULT_HUBS,
    DEFAULT_UNCITED, ExecutionPlan, ExportReport, FixWritePlan, Label, Operation, PlanError,
    ProjectionWritePlan, SnapshotMode, WriteGuardPlan, assemble_with_write_plan,
    audit_meson_census, burn_with_write_plan, check_reader_readiness, check_with_plan,
    configuration_with_mode, coverage_with_plan, export_with_plan, fix_todo_with_write_plan,
    fix_with_write_plan, format_paths, is_tree_dirty, lower_lists_with_plan, maintain_with_plan,
    project_with_write_plan, report_with_plan, shape_with_plan, verify_write_guard, write_export,
};
use superloop_machine_output as output;

/// The command name used in control-plane records.
///
/// The name is the crate's, and the crate is registered under it by the owner
/// convention, which tables this workspace's crates against the prefixes derived
/// from their names (´[ORCHESTRATION-conv:profiles:owner-prefixes]´). That is what keeps
/// the string from being a second name for one program: a control-plane record
/// naming this command names the package a reader can find, and renaming the
/// crate is what would move it.
///
/// ´const:indexlinter:control-plane-command-name´ (´[ORCHESTRATION-alg:const:text]´)
/// ´const:indexlinter:control-plane-command-name-text-x225299a4´
const COMMAND: &str = "superloop-lint";

/// Exit code for a completed check that found failures.
///
/// The output contract reserves nothing at this number: zero, one and two carry
/// their shared meanings, and a command-specific non-usage code is left to be
/// documented by the owning command contract. This command's contract now
/// documents one, and fixes the figure rather than deferring to a document that
/// defers back (´[TOOLS-rule:lintcontracts:verdicts]´): three is this binary's
/// only command-specific code, and it means the run finished, wrote its report,
/// and that report carries a finding of failing severity.
///
/// The class exists because the shared three cannot say that. One would be a lie
/// about the run and would oblige an empty stdout, throwing away the report the
/// caller asked for; zero would be a lie about the corpus and would make every
/// gate running this command useless. The outcome travels in the status and the
/// report travels on stdout, and this is the number that pairs them.
///
/// The configuration probe's own exit 3 belongs to a different program and is no
/// relation (´[TOOLS-rule:lintcontracts:verdicts]´).
///
/// ´const:indexlinter:unclean-check-exit´ (´[ORCHESTRATION-alg:const:count]´)
/// ´const:indexlinter:unclean-check-exit-count-3´
const FINDINGS: u8 = 3;

#[derive(Serialize)]
struct TimedReport<'a, T>
where
    T: Serialize + ?Sized,
{
    #[serde(flatten)]
    report: &'a T,
    elapsed_micros: u128,
}

#[derive(Parser)]
#[command(name = COMMAND, version, about = "Check the corpus against the label calculus of ADR-T-014")]
struct Args {
    #[command(subcommand)]
    command: Command,

    /// Read the tree as an extracted public pack whose local partition has zero reach.
    #[arg(long, global = true)]
    public_pack: bool,

    /// Read-only outside-tree burn-value document used when the declared one is absent.
    #[arg(long, value_name = "PATH", global = true, requires = "public_pack")]
    burn_input: Option<PathBuf>,

    #[command(flatten)]
    base: output::DebugArgs,
}

#[derive(Subcommand)]
enum Command {
    /// Emit the check recognizer's resolved citation sites as versioned JSON.
    CitationSites {
        #[arg(long, default_value = ".")]
        root: PathBuf,
        #[command(flatten)]
        output: checker_output::CheckOutputArgs,
    },
    /// Publish one local owner's labels and the corpus's kind relation as TOML.
    Export {
        /// Repository root whose labels are exported.
        #[arg(long, default_value = ".")]
        root: PathBuf,

        /// The locally minted owner prefix.
        #[arg(long)]
        owner: String,

        /// Destination of the registry TOML document.
        #[arg(long)]
        out: PathBuf,

        #[command(flatten)]
        output: checker_output::CheckOutputArgs,
    },
    /// Check every carrier source and report every finding.
    #[command(
        long_about = "Check every carrier source and report every finding. Selected Python test docstrings are read with python3 on PATH. The reader needs isolated mode and its AST protocol; see sec:indexlinter:python-test-reading in packages/superloop-lint/README.md."
    )]
    Check {
        /// Repository root whose carrier is checked.
        #[arg(long, default_value = ".")]
        root: PathBuf,

        #[command(flatten)]
        output: checker_output::CheckOutputArgs,
    },
    /// Audit Meson's declared and excluded paths against the tracked checkout.
    Census {
        #[arg(long, default_value = ".")]
        root: PathBuf,

        #[arg(long, value_name = "FILE")]
        declared: PathBuf,

        #[arg(long, value_name = "FILE")]
        excluded: PathBuf,

        #[arg(long, value_name = "REGEX")]
        pattern: String,

        #[arg(long, value_name = "FILE")]
        required: Option<PathBuf>,

        #[command(flatten)]
        output: checker_output::CheckOutputArgs,
    },
    /// Report the reference graph: orphans, hubs, coverage, and reverse lookups.
    Report {
        /// Repository root whose carrier is read.
        #[arg(long, default_value = ".")]
        root: PathBuf,

        /// Report every citation reaching this label.
        #[arg(long, value_name = "LABEL")]
        cites: Option<String>,

        /// How many of the most-cited mints to list.
        #[arg(long, default_value_t = DEFAULT_HUBS)]
        hubs: usize,
    },
    /// Report what the claims come to: statements written, and intents nobody has kept.
    Coverage {
        /// Repository root whose claims are counted.
        #[arg(long, default_value = ".")]
        root: PathBuf,

        /// How many of the minted statements nothing cites to list.
        #[arg(long, default_value_t = DEFAULT_UNCITED)]
        uncited: usize,
    },
    /// Report the size of every document and environment the corpus carries.
    Shape {
        /// Repository root whose carrier is measured.
        #[arg(long, default_value = ".")]
        root: PathBuf,
    },
    /// Verify, or regenerate, every publication assembled from parts.
    Assemble {
        /// Repository root whose assemblies are verified.
        #[arg(long, default_value = ".")]
        root: PathBuf,

        /// Rewrite every stale publication instead of only reporting it.
        #[arg(long, conflicts_with_all = ["report", "stamp"])]
        write: bool,

        #[command(flatten)]
        output: checker_output::CheckOutputArgs,
    },
    /// Census every burn list and judge it against its declared ceilings.
    ///
    /// The three maintenance modes are mutually exclusive, and each is a reading
    /// of the one relation between what the tree holds and what the lists
    /// declare. Audit and append read request JSON from standard input. Bare
    /// verification is the fourth reading and the default.
    Burn {
        /// Repository root whose burn lists are censused.
        #[arg(long, default_value = ".")]
        root: PathBuf,

        /// Lower every declared ceiling to what the census holds, recording no growth; growth the tree already holds is recorded by the append mode.
        #[arg(long, conflicts_with_all = ["audit", "append"])]
        write: bool,

        /// Compare the declared lists against the tree, writing no declaration.
        #[arg(long, requires = "output", conflicts_with = "append")]
        audit: bool,

        /// Record growth the tree already holds, under an authority the request carries.
        #[arg(long, requires = "output")]
        append: bool,

        /// The response file a maintenance mode writes, which is also its stdout object.
        #[arg(long, value_name = "RESPONSE")]
        output: Option<PathBuf>,
    },
    /// Verify, or regenerate, three generated surfaces: both projections of ADR-T-017 and
    /// the constant pins of ADR-T-018.
    Project {
        /// Repository root whose projections are verified.
        #[arg(long, default_value = ".")]
        root: PathBuf,

        /// Rewrite every projection to what the labels say instead of only reporting it.
        #[arg(long, conflicts_with_all = ["report", "stamp"])]
        write: bool,

        #[command(flatten)]
        output: checker_output::CheckOutputArgs,
    },
    /// Sweep an inventory profile's labels at every standard place.
    #[command(
        long_about = "Sweep an inventory profile's labels at every standard place. The Python test sweep requires python3 on PATH and repairs only safe Python docstring shapes. Preview by default; --write still guards a dirty tree. See sec:indexlinter:python-test-reading in packages/superloop-lint/README.md."
    )]
    Fix {
        /// Repository root whose assets are swept.
        #[arg(long, default_value = ".")]
        root: PathBuf,

        /// The profile whose labels are swept.
        #[arg(long, value_enum)]
        profile: Profile,

        /// Apply the sweep's changes instead of only reporting them.
        #[arg(long)]
        write: bool,

        /// Sweep even though the working tree has uncommitted changes.
        #[arg(long)]
        allow_dirty: bool,
    },
    /// Format Markdown files into one running line per paragraph and list item.
    Fmt {
        /// Report files that would change without writing them.
        #[arg(long)]
        check: bool,

        /// Markdown files or directories to format recursively.
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<PathBuf>,

        #[command(flatten)]
        output: checker_output::CheckOutputArgs,
    },
}

impl Command {
    /// The repository root this invocation names.
    ///
    /// Every corpus subcommand takes one, and the configuration is read from it
    /// before that subcommand runs. The path-oriented formatter has no root and
    /// is dispatched before this accessor is used.
    const fn root(&self) -> Option<&PathBuf> {
        match self {
            Self::CitationSites { root, .. }
            | Self::Export { root, .. }
            | Self::Check { root, .. }
            | Self::Census { root, .. }
            | Self::Report { root, .. }
            | Self::Coverage { root, .. }
            | Self::Shape { root, .. }
            | Self::Assemble { root, .. }
            | Self::Burn { root, .. }
            | Self::Project { root, .. }
            | Self::Fix { root, .. } => Some(root),
            Self::Fmt { .. } => None,
        }
    }
}

/// The inventory profiles the fix mode can sweep.
#[derive(Clone, Copy, clap::ValueEnum)]
enum Profile {
    /// The test profile of ADR-T-015.
    Test,
    /// The to-do profile of ADR-T-016.
    Todo,
}

fn main() -> ExitCode {
    enum Admitted {
        Final(ExitCode, bool),
        Other(Box<Args>, Instant),
    }
    let started = Instant::now();
    let recorded = observation::record_operation_at(Entry::Cli, started, |scope| {
        within_stage(StageId::StartupIdentity, Attribution::clear(), |_| {
            let _registered = policy::register_build_identity(build_identity());
        });
        policy::install_json_panic_hook(COMMAND);
        policy::version_or_exit("superloop-lint", env!("CARGO_PKG_VERSION"), None);
        let command_started = Instant::now();
        let args = match within_stage(StageId::AdmissionArguments, Attribution::clear(), |stage| {
            let parsed =
                output::parse_args_from::<Args, _, _>(std::env::args_os()).map_err(Box::new);
            if parsed
                .as_ref()
                .is_err_and(|exit| exit.exit == output::ExitClass::Usage)
            {
                stage.refuse(FailureClass::Usage);
            }
            parsed
        }) {
            Ok(args) => args,
            Err(exit) => {
                let _ignored = policy::emit_control_plane_record(&exit.record);
                let usage = exit.exit == output::ExitClass::Usage;
                if usage {
                    scope.refuse(FailureClass::Usage);
                    scope.finish_cli(2, Publication::NotAttempted);
                }
                return Admitted::Final(exit.exit.exit_code(), usage);
            }
        };

        within_stage(StageId::AdmissionSetup, Attribution::clear(), |_| {
            policy::install_json_panic_hook(COMMAND);
            policy::init_json_tracing_with_debug(args.base.debug, tracing::Level::INFO);
        });
        let check_output = if let Command::Check { output, .. } = &args.command {
            scope.admitted(
                ObservedOperation::Check,
                if output.report.is_some() {
                    Output::Build
                } else {
                    Output::Direct
                },
            );
            scope.enable_progress();
            true
        } else {
            false
        };
        let refused = within_stage(StageId::AdmissionOutput, Attribution::clear(), |stage| {
            let output = output_pair(&args.command);
            let build_mode = output.is_some_and(|pair| pair.report.is_some());
            if !build_mode && let Some(record) = output::stdout_tty_refusal_record(COMMAND) {
                let _ignored = policy::emit_control_plane_record(&record);
                stage.refuse(FailureClass::Terminal);
                return true;
            }
            false
        });
        if refused {
            if check_output {
                scope.refuse(FailureClass::Terminal);
                scope.finish_cli(2, Publication::NotAttempted);
            }
            return Admitted::Final(output::ExitClass::Usage.exit_code(), check_output);
        }
        if !check_output {
            return Admitted::Other(Box::new(args), command_started);
        }
        let code = dispatch_admitted(args, command_started);
        scope.finish_check(selected_exit_code(code));
        Admitted::Final(code, true)
    });
    match recorded.value {
        Admitted::Final(code, publish) => {
            if publish {
                return finish_observation(
                    code,
                    recorded.observation,
                    policy::emit_control_plane_record,
                );
            }
            code
        }
        Admitted::Other(args, command_started) => dispatch_admitted(*args, command_started),
    }
}

fn finish_observation(
    code: ExitCode,
    observation: observation::OperationObservation,
    emit: impl FnOnce(&output::ControlPlaneRecord) -> std::io::Result<()>,
) -> ExitCode {
    let Ok(payload) = serde_json::to_value(observation) else {
        return code;
    };
    let record = output::ControlPlaneRecord::observation(COMMAND, payload);
    let _ignored = emit(&record);
    code
}

const fn output_pair(command: &Command) -> Option<&checker_output::CheckOutputArgs> {
    match command {
        Command::CitationSites { output, .. }
        | Command::Export { output, .. }
        | Command::Check { output, .. }
        | Command::Census { output, .. }
        | Command::Assemble { output, .. }
        | Command::Project { output, .. }
        | Command::Fmt { output, .. } => Some(output),
        _ => None,
    }
}

fn dispatch_admitted(args: Args, command_started: Instant) -> ExitCode {
    if let Command::Fmt {
        check,
        paths,
        output,
    } = &args.command
    {
        if !check && output.report.is_some() {
            return refuse_write_pair();
        }
        return run_fmt(paths, *check, output, args.base.debug);
    }

    run_corpus_command(args, command_started)
}

fn selected_exit_code(code: ExitCode) -> u8 {
    for selected in [0, 1, 2, 3] {
        if code == ExitCode::from(selected) {
            return selected;
        }
    }
    1
}

fn build_identity() -> policy::BuildIdentity {
    let handle = if cfg!(target_os = "linux") {
        Some(std::path::Path::new("/proc/self/exe"))
    } else {
        None
    };
    let (artifact_sha256, digest_absence) = running_image_digest(handle);
    policy::BuildIdentity {
        schema: 1,
        repository: "superloop-tools".to_owned(),
        version: env!("CARGO_PKG_VERSION").to_owned(),
        source_commit: match env!("SUPERLOOP_LINT_SOURCE_COMMIT") {
            "" => None,
            value => Some(value.to_owned()),
        },
        source_tree: match env!("SUPERLOOP_LINT_SOURCE_TREE") {
            "" => None,
            value => Some(value.to_owned()),
        },
        source_state: env!("SUPERLOOP_LINT_SOURCE_STATE").to_owned(),
        release_tag: match env!("SUPERLOOP_LINT_RELEASE_TAG") {
            "" => None,
            value => Some(value.to_owned()),
        },
        artifact_sha256,
        digest_absence,
    }
}

fn running_image_digest(handle: Option<&std::path::Path>) -> (Option<String>, Option<String>) {
    use sha2::{Digest, Sha256};
    use std::io::Read as _;

    let Some(handle) = handle else {
        return (None, Some("no-running-image-handle".to_owned()));
    };
    let measured = (|| {
        observation::add_work(WorkCounter::ArtifactReadAttempts, 1);
        let mut image = std::fs::File::open(handle)?;
        let mut hash = Sha256::new();
        let mut buffer = [0_u8; 8192];
        loop {
            let count = image.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            observation::add_work(
                WorkCounter::ArtifactBytesRead,
                u64::try_from(count).unwrap_or(u64::MAX),
            );
            hash.update(&buffer[..count]);
        }
        // Full measurement permits comparison against an independently retained
        // release artifact. It does not authenticate this executable's claims.
        Ok::<_, std::io::Error>(
            hash.finalize()
                .iter()
                .flat_map(|byte| {
                    const HEX: &[u8; 16] = b"0123456789abcdef";
                    [
                        char::from(HEX[usize::from(byte >> 4)]),
                        char::from(HEX[usize::from(byte & 15)]),
                    ]
                })
                .collect::<String>(),
        )
    })();
    match measured {
        Ok(digest) => (Some(digest), None),
        Err(error) => (
            None,
            Some(
                if error.kind() == std::io::ErrorKind::NotFound {
                    "no-running-image-handle"
                } else {
                    "unreadable"
                }
                .to_owned(),
            ),
        ),
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "the dispatch retains each existing command path"
)]
fn run_corpus_command(args: Args, command_started: Instant) -> ExitCode {
    let Some(root) = args.command.root().cloned() else {
        return output::ExitClass::Failure.exit_code();
    };

    // Every corpus subcommand reads one declared configuration snapshot before
    // it does anything else, and a snapshot that is not one refuses the command
    // entire (´[TOOLS-rule:lintcontracts:snapshot]´).
    let mode = snapshot_mode(&args);
    let declared = match read_configuration(&root, mode) {
        Ok(declared) => declared,
        Err(code) => return code,
    };
    let plan = match read_execution_plan(&root, declared) {
        Ok(plan) => plan,
        Err(code) => return code,
    };

    if let Err(code) = observation::within_result(
        StageId::ReaderPrepare,
        Attribution::clear(),
        FailureClass::Reader,
        || reader_preflight(&plan, &args.command),
    ) {
        return code;
    }

    match args.command {
        Command::CitationSites { output, .. } => run_citation_sites(&plan, &output),
        Command::Export {
            owner, out, output, ..
        } => run_export(&plan, &owner, &out, &output),
        Command::Check { output, .. } => {
            run_check(&plan, &output, args.base.debug, command_started)
        }
        Command::Census {
            declared,
            excluded,
            pattern,
            required,
            output,
            ..
        } => {
            let required = required.as_deref();
            let report = match audit_meson_census(&plan, &declared, &excluded, &pattern, required) {
                Ok(report) => report,
                Err(error) => {
                    tracing::error!(error = %error, "census could not run");
                    return output::ExitClass::Failure.exit_code();
                }
            };
            for refusal in &report.refusals {
                tracing::error!(refusal = %refusal, "census refusal");
            }
            let clean = report.clean;
            finish_judgment(&report, clean, &output, args.base.debug)
        }
        Command::Report { cites, hubs, .. } => run_report(&plan, cites.as_deref(), hubs),
        Command::Coverage { uncited, .. } => run_coverage(&plan, uncited),
        Command::Shape { .. } => run_shape(&plan),
        Command::Assemble { write, output, .. } => {
            let writer = plan.assembly_write();

            match refuse_incoherent_write(writer.guard(), write) {
                Err(code) => code,
                Ok(()) => run_assemble(writer, write, &output, args.base.debug, command_started),
            }
        }
        Command::Burn {
            write,
            audit,
            append,
            output,
            ..
        } => {
            let maintenance = if audit {
                Some((Operation::Audit, output))
            } else if append {
                Some((Operation::Append, output))
            } else {
                None
            };

            run_burn_command(&plan, write, maintenance, command_started)
        }
        Command::Project { write, output, .. } => {
            let writer = plan.projection_write();

            match refuse_incoherent_write(writer.guard(), write) {
                Err(code) => code,
                Ok(()) => run_project(&writer, write, &output, args.base.debug, command_started),
            }
        }
        Command::Fix {
            profile,
            write,
            allow_dirty,
            ..
        } => {
            let writer = plan.fix_write();

            match refuse_incoherent_write(writer.guard(), write) {
                Err(code) => code,
                Ok(()) => run_fix(writer, profile, write, allow_dirty),
            }
        }
        Command::Fmt {
            check,
            paths,
            output,
        } => run_fmt(&paths, check, &output, args.base.debug),
    }
}

fn reader_preflight(plan: &ExecutionPlan, command: &Command) -> Result<(), ExitCode> {
    let reads_python = matches!(
        command,
        Command::Check { .. }
            | Command::Export { .. }
            | Command::CitationSites { .. }
            | Command::Report { .. }
            | Command::Coverage { .. }
            | Command::Project { .. }
            | Command::Fix {
                profile: Profile::Test,
                ..
            }
    );
    let sources = if matches!(
        command,
        Command::Fix {
            profile: Profile::Test,
            ..
        }
    ) {
        plan.profiles().sources_for(
            "profile.tests-conform",
            plan.activations(),
            plan.labels().adoption(),
        )
    } else {
        plan.profiles().sources().to_vec()
    };
    if reads_python && let Err(error) = check_reader_readiness(plan, &sources) {
        tracing::error!(error = %error, "Python reader refused the command");
        return Err(output::ExitClass::Failure.exit_code());
    }
    Ok(())
}

fn snapshot_mode(args: &Args) -> SnapshotMode {
    if args.public_pack {
        SnapshotMode::public_pack(args.burn_input.clone())
    } else {
        SnapshotMode::Normal
    }
}

/// Compile the single execution plan every subcommand receives.
fn read_execution_plan(
    root: &std::path::Path,
    declared: Configuration,
) -> Result<ExecutionPlan, ExitCode> {
    match ExecutionPlan::compile(root, declared) {
        Ok(plan) => Ok(plan),
        Err(PlanError::Configuration(refusals)) => {
            emit_configuration_refusals(&refusals);

            Err(output::ExitClass::Failure.exit_code())
        }
    }
}

/// Read the declared configuration, refusing the command when it is not a snapshot.
///
/// A snapshot that does not parse, names something this binary does not know,
/// duplicates a row, or fails to pair an activated policy with exactly one list
/// in its policy's codec is a refused precondition: the command exits with the
/// shared failure class and an empty stdout, because a command that cannot read
/// its own configuration has no standing to say anything about the corpus
/// (´[TOOLS-rule:lintcontracts:verdicts]´).
fn read_configuration(
    root: &std::path::Path,
    mode: SnapshotMode,
) -> Result<Configuration, ExitCode> {
    let declared = configuration_with_mode(root, mode);
    let refusals = declared.refusals();

    if refusals.is_empty() {
        return Ok(declared);
    }

    emit_configuration_refusals(refusals);

    Err(output::ExitClass::Failure.exit_code())
}

/// Preserve the named refusal in the message readers see without field expansion.
fn emit_configuration_refusals(refusals: &[superloop_lint::Refusal]) {
    for refusal in refusals {
        tracing::error!(
            kind = "the declared configuration is not a snapshot",
            refusal = %refusal,
            "{refusal}"
        );
    }
}

fn refuse_write_pair() -> ExitCode {
    let record = output::ControlPlaneRecord::usage_error(COMMAND, "argument_conflict");
    let _ignored = policy::emit_control_plane_record(&record);
    output::ExitClass::Usage.exit_code()
}

/// Publish a completed verdict. Build reports omit measured wall time so an
/// unchanged input yields unchanged report bytes on the next invocation.
fn finish_judgment<T: Serialize>(
    report: &T,
    clean: bool,
    output: &checker_output::CheckOutputArgs,
    debug: bool,
) -> ExitCode {
    if output.report.is_none() {
        return checker_output::run_check_command(
            COMMAND,
            debug,
            tracing::Level::INFO,
            output,
            || Ok::<_, std::convert::Infallible>(checker_output::CheckOutcome { report, clean }),
        );
    }
    let mut value = match serde_json::to_value(report) {
        Ok(value) => value,
        Err(error) => {
            tracing::error!(error = %error, "failed to serialize check report");
            return output::ExitClass::Failure.exit_code();
        }
    };
    if output.report.is_some()
        && let Some(object) = value.as_object_mut()
    {
        object.remove("elapsed_micros");
    }
    checker_output::run_check_command(COMMAND, debug, tracing::Level::INFO, output, || {
        Ok::<_, std::convert::Infallible>(checker_output::CheckOutcome {
            report: value,
            clean,
        })
    })
}

/// Refuse a writing mode whose declared configuration disagrees with the tree.
///
/// This is stricter than the exit codes alone require, and deliberately so: a
/// partition with an unaccounted file, or a pair whose prerequisite is missing,
/// means the command does not know whose the file is or what the verdict rests
/// on, and a writer that proceeded would record a conclusion drawn from a
/// question the corpus had not answered.
///
fn refuse_incoherent_write(plan: WriteGuardPlan<'_>, write: bool) -> Result<(), ExitCode> {
    if !write {
        return Ok(());
    }

    let (_counts, findings) = verify_write_guard(plan);

    if findings.is_empty() {
        return Ok(());
    }

    for finding in &findings {
        tracing::error!(finding = %finding, "the declared configuration disagrees with the tree");
    }

    Err(output::ExitClass::Failure.exit_code())
}

/// Publish the check recognizer's resolved-site protocol without document prose.
fn run_citation_sites(plan: &ExecutionPlan, output: &checker_output::CheckOutputArgs) -> ExitCode {
    let report = superloop_lint::citation_sites_with_plan(plan);
    if let Err(error) = checker_output::finish_check_command(COMMAND, output, &report) {
        tracing::error!(error = %error, "failed to publish citation sites");
        return finalizer_error_exit(&error);
    }
    output::ExitClass::Success.exit_code()
}

/// Write one local owner's portable registry and report its size.
fn run_export(
    plan: &ExecutionPlan,
    owner: &str,
    out: &std::path::Path,
    output: &checker_output::CheckOutputArgs,
) -> ExitCode {
    let document = match export_with_plan(plan, owner) {
        Ok(document) => document,
        Err(refusal) => {
            tracing::error!(refusal, "label export refused");
            return output::ExitClass::Failure.exit_code();
        }
    };
    if let Err(refusal) = policy::require_consistent_runtime() {
        tracing::error!(%refusal, "label export refused");
        return output::ExitClass::Failure.exit_code();
    }
    if let Err(refusal) = write_export(&document, out) {
        tracing::error!(refusal, "label export refused");
        return output::ExitClass::Failure.exit_code();
    }
    let report = ExportReport {
        owner: owner.to_owned(),
        out: out.to_string_lossy().into_owned(),
        labels: document.labels.len(),
    };
    if let Err(error) = checker_output::finish_check_command(COMMAND, output, &report) {
        tracing::error!(error = %error, "failed to publish export report");
        return finalizer_error_exit(&error);
    }
    output::ExitClass::Success.exit_code()
}

fn finalizer_error_exit(error: &checker_output::CheckResultError) -> ExitCode {
    match error {
        checker_output::CheckResultError::TtyRefusal => output::ExitClass::Usage.exit_code(),
        _ => output::ExitClass::Failure.exit_code(),
    }
}

/// Check every carrier source and emit the report.
fn run_check(
    plan: &ExecutionPlan,
    output: &checker_output::CheckOutputArgs,
    debug: bool,
    command_started: Instant,
) -> ExitCode {
    let report = check_with_plan(plan);
    let elapsed_micros = command_started.elapsed().as_micros();
    let clean = report.clean;

    if report.deferred != 0 {
        tracing::info!(
            "deferred to the repository's own programme: {} rows",
            report.deferred
        );
    }
    tracing::info!(
        sources_scanned = report.sources_scanned,
        mints = report.mints,
        citations_resolved = report.citations_resolved,
        covered = report.profile.covered,
        missing = report.profile.missing,
        collision_groups = report.profile.collision_groups,
        failures = report.failures,
        warnings = report.warnings,
        tolerated = report.tolerated,
        deferred = report.deferred,
        elapsed_micros,
        "label check complete"
    );

    let timed_report = TimedReport {
        report: &report,
        elapsed_micros,
    };

    // Keep the observation outside the build value and stamp decision
    // (´[TOOLS-inv:output:observation-stays-out-of-build-artifacts]´).
    within_stage(StageId::ResultPublish, Attribution::clear(), |scope| {
        let code = finish_judgment(&timed_report, clean, output, debug);
        if code == ExitCode::from(1) {
            scope.refuse(FailureClass::Publication);
        } else if code == ExitCode::from(2) {
            scope.refuse(FailureClass::Terminal);
        }
        code
    })
}

/// Report the reference graph and emit the result.
///
/// A label that is not well-formed is a usage failure rather than an empty
/// lookup: asking for the citations of a token that no occurrence could ever
/// carry is a mistake in the question, and answering "none" would hide it.
fn run_report(plan: &ExecutionPlan, cites: Option<&str>, hubs: usize) -> ExitCode {
    let label = match cites.map(Label::parse) {
        None => None,
        Some(Some(label)) => Some(label),
        Some(None) => {
            tracing::error!(
                cites = cites.unwrap_or_default(),
                "the label to look up is not well-formed"
            );
            return output::ExitClass::Usage.exit_code();
        }
    };

    let report = report_with_plan(plan, label.as_ref(), hubs);

    tracing::info!(
        sources_scanned = report.sources_scanned,
        mints = report.summary.mints,
        citations = report.summary.citations,
        orphans = report.summary.orphans.len(),
        dangling = report.dangling.len(),
        "graph report complete"
    );

    if let Err(error) = policy::emit(&report) {
        tracing::error!(error = %error, "failed to write JSON to stdout");
        return output::ExitClass::Failure.exit_code();
    }

    output::ExitClass::Success.exit_code()
}

/// Count the corpus's claims and emit the coverage report.
fn run_coverage(plan: &ExecutionPlan, uncited: usize) -> ExitCode {
    let report = coverage_with_plan(plan, uncited);

    tracing::info!(
        sources_scanned = report.sources_scanned,
        covered = report.summary.covered,
        claimed = report.summary.claimed,
        unclaimed = report.summary.unclaimed,
        mints = report.summary.mints,
        citations = report.summary.citations,
        uncited = report.summary.uncited,
        intents = report.summary.intents,
        unwitnessed = report.summary.unwitnessed,
        "coverage report complete"
    );

    if let Err(error) = policy::emit(&report) {
        tracing::error!(error = %error, "failed to write JSON to stdout");
        return output::ExitClass::Failure.exit_code();
    }

    output::ExitClass::Success.exit_code()
}

/// Measure the corpus's shape and emit the report.
fn run_shape(plan: &ExecutionPlan) -> ExitCode {
    let report = shape_with_plan(plan);

    tracing::info!(
        sources_scanned = report.sources_scanned,
        documents_measured = report.summary.documents_measured,
        environments = report.summary.environments,
        named = report.summary.named,
        words_p50 = report.summary.words.p50,
        words_p90 = report.summary.words.p90,
        division_words_p50 = report.summary.division_words.p50,
        "shape report complete"
    );

    if let Err(error) = policy::emit(&report) {
        tracing::error!(error = %error, "failed to write JSON to stdout");
        return output::ExitClass::Failure.exit_code();
    }

    output::ExitClass::Success.exit_code()
}

/// Verify or regenerate every assembled publication and emit the report.
fn run_assemble(
    plan: AssemblyWritePlan<'_>,
    write: bool,
    output: &checker_output::CheckOutputArgs,
    debug: bool,
    command_started: Instant,
) -> ExitCode {
    let report = assemble_with_write_plan(plan, write);
    let elapsed_micros = command_started.elapsed().as_micros();

    tracing::info!(
        declared = report.assemblies.len(),
        dormant = report
            .assemblies
            .iter()
            .filter(|assembly| assembly.dormant)
            .count(),
        written = report
            .assemblies
            .iter()
            .filter(|assembly| assembly.written)
            .count(),
        failures = report.failures,
        elapsed_micros,
        write,
        "assembly complete"
    );

    let timed_report = TimedReport {
        report: &report,
        elapsed_micros,
    };

    if !write {
        return finish_judgment(&timed_report, report.failures == 0, output, debug);
    }
    if let Err(error) = policy::emit(&timed_report) {
        tracing::error!(error = %error, "failed to write JSON to stdout");
        return output::ExitClass::Failure.exit_code();
    }

    if report.failures == 0 {
        output::ExitClass::Success.exit_code()
    } else {
        ExitCode::from(FINDINGS)
    }
}

/// Format Markdown paths and emit the result.
fn run_fmt(
    paths: &[PathBuf],
    check: bool,
    output: &checker_output::CheckOutputArgs,
    debug: bool,
) -> ExitCode {
    let report = match format_paths(paths, check) {
        Ok(report) => report,
        Err(error) => {
            tracing::error!(error = %error, check, "markdown formatting failed");
            return output::ExitClass::Failure.exit_code();
        }
    };

    for change in &report.changed {
        if check {
            tracing::info!(
                path = change.path,
                elapsed_micros = change.elapsed_micros,
                "markdown would change"
            );
        } else {
            tracing::info!(
                path = change.path,
                elapsed_micros = change.elapsed_micros,
                "markdown formatted"
            );
        }
    }

    for rejection in &report.rejected {
        if let (Some(event_index), Some(difference), Some(input_range)) = (
            rejection.event_index,
            rejection.difference.as_deref(),
            rejection.input_range.as_ref(),
        ) {
            tracing::error!(
                path = rejection.path,
                kind = rejection.kind,
                cause = rejection.cause,
                event_index,
                difference,
                input_start = input_range.start,
                input_end = input_range.end,
                elapsed_micros = rejection.elapsed_micros,
                "markdown rejected"
            );
        } else {
            tracing::error!(
                path = rejection.path,
                kind = rejection.kind,
                cause = rejection.cause,
                elapsed_micros = rejection.elapsed_micros,
                "markdown rejected"
            );
        }
    }

    tracing::info!(
        files_scanned = report.files_scanned,
        files_changed = report.files_changed,
        files_rejected = report.files_rejected,
        elapsed_micros = report.elapsed_micros,
        check,
        "markdown formatting complete"
    );

    if check {
        return finish_judgment(
            &report,
            report.files_rejected == 0 && !report.has_changes(),
            output,
            debug,
        );
    }
    if let Err(error) = policy::emit(&report) {
        tracing::error!(error = %error, "failed to write JSON to stdout");
        return output::ExitClass::Failure.exit_code();
    }

    if report.files_rejected != 0 || (check && report.has_changes()) {
        ExitCode::from(FINDINGS)
    } else {
        output::ExitClass::Success.exit_code()
    }
}

/// Dispatch the burn command to whichever of its four readings was asked for.
///
/// The three maintenance modes are mutually exclusive. Audit and append read one
/// request from standard input and require a response path, so a mode named
/// without its durable receipt is a usage failure rather than a run with a
/// default. Bare verification and the lowering write are the fourth reading, and
/// the write lowers the declared lists beside the Markdown registers it has
/// always rewritten.
fn run_burn_command(
    plan: &ExecutionPlan,
    write: bool,
    maintenance: Option<(Operation, Option<PathBuf>)>,
    command_started: Instant,
) -> ExitCode {
    if let Some((operation, output)) = maintenance {
        let Some(output) = output else {
            return output::ExitClass::Usage.exit_code();
        };

        return run_maintenance(plan.control_write(), operation, &output);
    }

    let writer = plan.burn_write();

    if let Err(code) = refuse_incoherent_write(writer.guard(), write) {
        return code;
    }

    let lowered = match lower_declared_lists(writer, write) {
        Ok(lowered) => lowered,
        Err(error) => {
            tracing::error!(error = %error, "could not lower the declared lists");

            return output::ExitClass::Failure.exit_code();
        }
    };

    run_burn(writer, write, lowered, command_started)
}

/// Lower the declared lists to the census, where a lowering write asked for it.
///
/// The Markdown registers keep their own writer; what this adds is that a wave
/// which has earned a lower ceiling records it in the declaration as well. A run
/// that is not writing, and a tree with no declaration, both have nothing to
/// lower.
fn lower_declared_lists(plan: BurnWritePlan<'_>, write: bool) -> std::io::Result<bool> {
    if write {
        lower_lists_with_plan(plan.control())
    } else {
        Ok(false)
    }
}

/// Run one controlled maintenance mode and emit its response.
///
/// The response file and the stdout object are the same bytes: the file is made
/// durable first and copied to stdout afterwards, so the receipt travelling with
/// a change and the object a caller reads cannot tell different stories
/// (´[TOOLS-rule:lintcontracts:maintenance]´). A refused precondition leaves
/// the configuration and the response path unchanged and writes no stdout. The
/// request arrives through standard input and is handed to the control plan as
/// bytes rather than as a path (´[TOOLS-rule:lintcontracts:maintenance]´).
fn run_maintenance(
    plan: ControlWritePlan<'_>,
    operation: Operation,
    output: &std::path::Path,
) -> ExitCode {
    use std::io::Read as _;

    let mut request = Vec::new();
    let read = std::io::stdin().lock().read_to_end(&mut request);

    if let Err(error) = read {
        tracing::error!(error = %error, "failed to read the maintenance request from stdin");

        return output::ExitClass::Failure.exit_code();
    }

    match maintain_with_plan(plan, operation, &request, output) {
        Control::Refused { message } => {
            tracing::error!(operation = operation.as_str(), message = %message, "the maintenance mode refused to run");

            output::ExitClass::Failure.exit_code()
        }
        Control::Completed { bytes, failures } => {
            use std::io::Write as _;

            tracing::info!(
                operation = operation.as_str(),
                failures,
                "maintenance complete"
            );

            if let Err(error) = std::io::stdout().write_all(&bytes) {
                tracing::error!(error = %error, "failed to write JSON to stdout");

                return output::ExitClass::Failure.exit_code();
            }

            if failures == 0 {
                output::ExitClass::Success.exit_code()
            } else {
                ExitCode::from(FINDINGS)
            }
        }
    }
}

/// Census every burn list and emit the report.
fn run_burn(
    plan: BurnWritePlan<'_>,
    write: bool,
    lowered: bool,
    command_started: Instant,
) -> ExitCode {
    let mut report = burn_with_write_plan(plan, write);
    report.lowered = lowered;
    let elapsed_micros = command_started.elapsed().as_micros();

    for family in &report.families {
        tracing::info!(
            family = family.family,
            files_scanned = family.files_scanned,
            occurrences = family.occurrences,
            files_holding = family.files_holding,
            registered = family.registered,
            owed = family.owed,
            excluded = family.excluded.join(", "),
            "burn list censused"
        );
    }

    tracing::info!(
        declared = report.families.len(),
        occurrences = report
            .families
            .iter()
            .map(|family| family.occurrences)
            .sum::<usize>(),
        failures = report.failures,
        elapsed_micros,
        write,
        lowered,
        "burn census complete"
    );

    let timed_report = TimedReport {
        report: &report,
        elapsed_micros,
    };

    if let Err(error) = policy::emit(&timed_report) {
        tracing::error!(error = %error, "failed to write JSON to stdout");
        return output::ExitClass::Failure.exit_code();
    }

    if report.failures == 0 {
        output::ExitClass::Success.exit_code()
    } else {
        ExitCode::from(FINDINGS)
    }
}

/// Verify or regenerate three generated surfaces — both projections of ADR-T-017 and
/// the constant pins of ADR-T-018 — and emit the report.
fn run_project(
    plan: &ProjectionWritePlan<'_>,
    write: bool,
    output: &checker_output::CheckOutputArgs,
    debug: bool,
    command_started: Instant,
) -> ExitCode {
    let report = project_with_write_plan(plan, write);
    let elapsed_micros = command_started.elapsed().as_micros();

    tracing::info!(
        index_considered = report.index.considered,
        index_unchanged = report.index.unchanged,
        index_rewritten = report.index.rewritten,
        index_bootstrapped = report.index.bootstrapped,
        matrix_considered = report.matrix.considered,
        matrix_unchanged = report.matrix.unchanged,
        matrix_rewritten = report.matrix.rewritten,
        matrix_bootstrapped = report.matrix.bootstrapped,
        failures = report.failures,
        elapsed_micros,
        write,
        "projection complete"
    );

    let timed_report = TimedReport {
        report: &report,
        elapsed_micros,
    };

    if !write {
        return finish_judgment(&timed_report, report.failures == 0, output, debug);
    }
    if let Err(error) = policy::emit(&timed_report) {
        tracing::error!(error = %error, "failed to write JSON to stdout");
        return output::ExitClass::Failure.exit_code();
    }

    if report.failures == 0 {
        output::ExitClass::Success.exit_code()
    } else {
        ExitCode::from(FINDINGS)
    }
}

/// Sweep an inventory profile's labels and emit the report.
fn run_fix(plan: FixWritePlan<'_>, profile: Profile, write: bool, allow_dirty: bool) -> ExitCode {
    let dry_run = !write;

    if write && !allow_dirty {
        match is_tree_dirty(plan.root()) {
            Ok(true) => {
                tracing::error!(
                    "the working tree has uncommitted changes; pass --allow-dirty to sweep anyway"
                );
                return output::ExitClass::Failure.exit_code();
            }
            Ok(false) => {}
            Err(error) => {
                tracing::error!(error = %error, "could not establish whether the working tree is clean");
                return output::ExitClass::Failure.exit_code();
            }
        }
    }

    let report = match profile {
        Profile::Test => fix_with_write_plan(plan, dry_run),
        Profile::Todo => fix_todo_with_write_plan(plan, dry_run),
    };

    tracing::info!(
        profile = report.profile,
        covered = report.outcome.covered,
        inserted = report.outcome.inserted,
        repaired = report.outcome.repaired,
        unchanged = report.outcome.unchanged,
        refused = report.outcome.refused,
        files_changed = report.outcome.files_changed,
        dry_run,
        "label sweep complete"
    );

    if let Err(error) = policy::emit(&report) {
        tracing::error!(error = %error, "failed to write JSON to stdout");
        return output::ExitClass::Failure.exit_code();
    }

    if report.failures == 0 {
        output::ExitClass::Success.exit_code()
    } else {
        ExitCode::from(FINDINGS)
    }
}

#[cfg(test)]
mod identity_tests {
    /// CLI exit mapping is limited to the four established statuses.
    /// ´claim:observation:selected-exit-codes-stay-stable´
    /// ´test:unit:selected-exit-codes-match-the-command-contract´
    #[test]
    fn selected_exit_codes_match_the_command_contract() {
        for value in [0, 1, 2, 3] {
            assert_eq!(
                super::selected_exit_code(std::process::ExitCode::from(value)),
                value
            );
        }
    }

    /// Help and version parse to successful control records; terminal refusal has its declared kind.
    ///
    /// # Panics
    /// Panics only if clap changes the declared command contract.
    /// ´claim:observation:terminal-control-paths-stay-stable´
    /// ´test:unit:terminal-help-and-version-keep-their-contracts´
    #[test]
    fn terminal_help_and_version_keep_their_contracts() {
        for (argument, kind) in [
            ("--help", super::output::ControlPlaneRecordKind::Help),
            ("-V", super::output::ControlPlaneRecordKind::Version),
        ] {
            let result =
                super::output::parse_args_from::<super::Args, _, _>(["superloop-lint", argument]);
            let Err(exit) = result else {
                panic!("control argument was admitted");
            };
            assert_eq!(exit.record.kind, kind);
            assert_eq!(exit.exit, super::output::ExitClass::Success);
        }
        let terminal = super::output::ControlPlaneRecord::tty_refusal(super::COMMAND);
        assert_eq!(
            terminal.kind,
            super::output::ControlPlaneRecordKind::TtyRefusal
        );
    }

    /// Secondary stderr delivery does not change the selected semantic exit.
    ///
    /// # Panics
    /// Panics only if the selected exit changes.
    /// Witnesses (´[TOOLS-inv:output:observation-never-judges]´).
    /// ´claim:observation:delivery-error-keeps-selected-exit´
    /// ´test:unit:failed-observation-delivery-keeps-the-selected-exit´
    #[test]
    fn failed_observation_delivery_keeps_the_selected_exit() {
        let observation =
            super::observation::record_operation(super::Entry::LibraryRoot, |_| ()).observation;
        let code = std::process::ExitCode::from(3);
        let retained = super::finish_observation(code, observation, |_| {
            Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe))
        });
        assert_eq!(retained, code);
    }
    /// Panic and terminal refusal records retain the process identity without exposing a panic payload.
    ///
    /// # Panics
    /// Panics only in the isolated child or when the tested publication violates its contract.
    ///
    /// ´claim:identity:panic-and-terminal-records-keep-identity´
    /// ´test:unit:panic-and-terminal-records-keep-identity´
    #[test]
    fn panic_and_terminal_records_keep_identity() {
        const CHILD: &str = "SUPERLOOP_IDENTITY_TEST_CHILD";
        if let Ok(mode) = std::env::var(CHILD) {
            let identity = super::build_identity();
            let _policy_registered = super::policy::register_build_identity(identity);
            if mode == "panic" {
                super::policy::install_json_panic_hook(super::COMMAND);
                panic!("private fixture payload");
            }
            super::policy::emit_control_plane_record(
                &super::output::ControlPlaneRecord::tty_refusal(super::COMMAND),
            )
            .unwrap();
            return;
        }
        for kind in ["panic", "tty_refusal"] {
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "identity_tests::panic_and_terminal_records_keep_identity",
                ])
                .env(CHILD, kind)
                .output()
                .unwrap();
            let record: serde_json::Value = serde_json::from_slice(&output.stderr).unwrap();
            assert_eq!(record["kind"], kind);
            assert_eq!(record["identity"]["repository"], "superloop-tools");
            assert!(record["identity"]["artifact_sha256"].is_string());
            assert!(record["fields"].get("payload").is_none());
            assert!(record["fields"].get("location").is_none());
        }
    }

    /// A missing running-image handle is a named absence, never an execution prerequisite.
    ///
    /// # Panics
    /// Panics only if the fixture cannot be created or absence is misclassified.
    ///
    /// ´claim:identity:unavailable-running-image-is-named-without-refusing´
    /// ´test:unit:unavailable-running-image-is-named-without-refusing´
    #[test]
    fn unavailable_running_image_is_named_without_refusing() {
        assert_eq!(
            super::running_image_digest(None),
            (None, Some("no-running-image-handle".to_owned()))
        );
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(
            super::running_image_digest(Some(&directory.path().join("absent"))),
            (None, Some("no-running-image-handle".to_owned()))
        );
    }
}
