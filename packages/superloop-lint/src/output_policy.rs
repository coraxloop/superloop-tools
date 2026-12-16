//! Tool-owned build identity and Python reader evidence for machine output.

use std::io;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use superloop_machine_output as output;

/// Immutable source claim and measurement of the executable that ran.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BuildIdentity {
    /// Identity protocol version.
    pub schema: u32,
    /// Public source repository name.
    pub repository: String,
    /// Package version compiled into the executable.
    pub version: String,
    /// Verified public source commit, when known.
    /// The full Git object digest is compared with an independently reviewed
    /// public revision. A source supplier cannot replace that reference; the
    /// build checks the candidate's closed overlay against it. This source
    /// claim does not authenticate a dishonest compiler or executable.
    pub source_commit: Option<String>,
    /// Full Git tree digest of the checked public commit for source comparison.
    /// An independently retained reviewed public tree is the trusted reference:
    /// a supplier controls candidate source but cannot replace that reference.
    /// This names the committed public base, not dirty changes or private inputs;
    /// it does not authenticate the builder. Compare it only within a repository.
    pub source_tree: Option<String>,
    /// Release, candidate, dirty, or unknown source state.
    pub source_state: String,
    /// Explicitly verified release tag, only for a release.
    pub release_tag: Option<String>,
    /// Full running-image digest for comparison with an independently held release
    /// artifact or approved pin. A supplier controlling candidate installation
    /// bytes cannot replace that trusted reference; comparison detects substitution.
    /// This observation cannot authenticate a deliberately dishonest executable
    /// (see ``spec:output:linter-build-identity`` in ``docs/spec/output.md``).
    pub artifact_sha256: Option<String>,
    /// Stable reason when the running image could not be measured.
    pub digest_absence: Option<String>,
}

static BUILD_IDENTITY: OnceLock<BuildIdentity> = OnceLock::new();

/// Interpreter reported by the process that actually read Python source.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PythonRuntime {
    /// Interpreter implementation name, without a filesystem path.
    pub implementation: String,
    /// Implementation version, including its release level and serial.
    pub version: String,
}

/// Observed runtime evidence, separate from immutable executable identity.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RuntimeEvidence {
    /// The Python reader used during this invocation.
    pub python: PythonRuntime,
}

#[derive(Default)]
struct RuntimeObservations {
    first: Option<PythonRuntime>,
    mixed: Option<String>,
}

static RUNTIME_OBSERVATIONS: Mutex<RuntimeObservations> = Mutex::new(RuntimeObservations {
    first: None,
    mixed: None,
});

/// Record the runtime reported by a reader in an identified invocation.
/// Library callers without registered process identity do not share observations.
///
/// # Errors
/// Refuses a second, different interpreter observation in the same invocation.
pub fn observe_python_runtime(runtime: PythonRuntime) -> Result<(), String> {
    if BUILD_IDENTITY.get().is_none() {
        return Ok(());
    }
    let mut observations = RUNTIME_OBSERVATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(first) = &observations.first {
        if first != &runtime {
            let reason = format!(
                "mixed Python reader runtimes: {} {} and {} {}",
                first.implementation, first.version, runtime.implementation, runtime.version
            );
            observations.mixed = Some(reason.clone());
            return Err(reason);
        }
    } else {
        observations.first = Some(runtime);
    }
    drop(observations);
    Ok(())
}

fn runtime_evidence() -> Option<RuntimeEvidence> {
    RUNTIME_OBSERVATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .first
        .clone()
        .map(|python| RuntimeEvidence { python })
}

/// Refuse successful publication after mixed Python reader observations.
///
/// # Errors
/// Returns an error naming the inconsistent reader versions.
pub fn require_consistent_runtime() -> io::Result<()> {
    if let Some(reason) = &RUNTIME_OBSERVATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .mixed
    {
        return Err(io::Error::other(format!(
            "{reason}; refusing to publish a verdict"
        )));
    }
    Ok(())
}

/// Register process-wide publication identity before parsing arguments.
/// Returns false if an identity was already registered; it cannot be replaced.
#[must_use]
pub fn register_build_identity(identity: BuildIdentity) -> bool {
    BUILD_IDENTITY.set(identity).is_ok()
}

struct Identified<'a, T> {
    identity: Option<&'static BuildIdentity>,
    report: &'a T,
}

impl<T: Serialize> Serialize for Identified<'_, T> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Envelope<'a, T> {
            identity: &'a BuildIdentity,
            #[serde(skip_serializing_if = "Option::is_none")]
            runtime: Option<RuntimeEvidence>,
            #[serde(flatten)]
            report: &'a T,
        }
        match self.identity {
            Some(identity) => Envelope {
                identity,
                runtime: runtime_evidence(),
                report: self.report,
            }
            .serialize(serializer),
            None => self.report.serialize(serializer),
        }
    }
}

fn identified<T>(report: &T) -> Identified<'_, T> {
    Identified {
        identity: BUILD_IDENTITY.get(),
        report,
    }
}

/// Encode a result with the registered build identity, preserving field order.
/// Use this for a response published both as a file and as identical stdout.
///
/// # Errors
/// Returns a serialization error if the report cannot be encoded as JSON.
pub fn publication_json<T: Serialize>(report: &T) -> serde_json::Result<Vec<u8>> {
    require_consistent_runtime().map_err(serde_json::Error::io)?;
    serde_json::to_vec(&identified(report))
}

fn version_message(identity: &BuildIdentity, version: &str) -> String {
    let source = identity.source_commit.as_deref().unwrap_or("unknown");
    let tree = identity.source_tree.as_deref().unwrap_or("unknown");
    let artifact = identity.artifact_sha256.as_deref().map_or_else(
        || {
            format!(
                "artifact digest unavailable ({})",
                identity.digest_absence.as_deref().unwrap_or("unreadable")
            )
        },
        |digest| format!("sha256:{digest}"),
    );
    format!(
        "{version} {} tree:{tree} commit:{source} {} {artifact}",
        identity.repository, identity.source_state
    )
}

fn prepared_record(record: &output::ControlPlaneRecord) -> output::ControlPlaneRecord {
    let mut record = record.clone();
    if record.kind == output::ControlPlaneRecordKind::Version
        && let Some(identity) = BUILD_IDENTITY.get()
        && let Some(output::ControlPlaneFields::Version {
            version,
            source_commit,
            ..
        }) = &mut record.fields
    {
        record.message = version_message(identity, version);
        source_commit.clone_from(&identity.source_commit);
    }
    record
}

/// Publish a control record with tool-owned identity and runtime evidence.
///
/// # Errors
/// Returns a serialization or stderr write error.
pub fn emit_control_plane_record(record: &output::ControlPlaneRecord) -> io::Result<()> {
    let record = prepared_record(record);
    if let Some(output::ControlPlaneFields::Observation { observation, .. }) = &record.fields {
        let payload: crate::observation::OperationObservation =
            serde_json::from_value(observation.clone())?;
        payload.validate()?;
        return output::observation::emit_observation_line(&identified(&record));
    }
    if record.kind == output::ControlPlaneRecordKind::Version
        && let Some(identity) = BUILD_IDENTITY.get()
    {
        #[derive(Serialize)]
        struct VersionLine<'a> {
            message: &'a str,
            identity: &'a BuildIdentity,
            #[serde(skip_serializing_if = "Option::is_none")]
            runtime: Option<RuntimeEvidence>,
            schema: u32,
            command: &'a str,
            kind: output::ControlPlaneRecordKind,
            fields: &'a Option<output::ControlPlaneFields>,
        }
        return output::emit_stderr_json(&VersionLine {
            message: &record.message,
            identity,
            runtime: runtime_evidence(),
            schema: record.schema,
            command: &record.command,
            kind: record.kind,
            fields: &record.fields,
        });
    }
    output::emit_stderr_json(&identified(&record))
}

fn try_emit_control_plane_record(record: &output::ControlPlaneRecord) {
    let record = prepared_record(record);
    let _ignored = output::try_emit_stderr_json_with_retry(&identified(&record));
}

/// Install the machine JSON panic hook with tool-owned envelope fields.
pub fn install_json_panic_hook(command: &str) {
    output::install_json_panic_hook_with(command, try_emit_control_plane_record);
}

/// Answer a sole process version request with the tool's version presentation.
pub fn version_or_exit(command: &str, version: &str, commit: Option<&str>) {
    if let Some(exit) =
        output::version_exit_from(std::env::args_os().skip(1), command, version, commit)
    {
        let status = if emit_control_plane_record(&exit.record).is_ok() {
            exit.exit
        } else {
            output::ExitClass::Failure
        };
        exit_with(status);
    }
}

/// Parse process arguments and publish control records with tool evidence.
#[must_use]
pub fn parse_args_or_exit<T: clap::Parser>() -> T {
    match output::parse_args_from::<T, _, _>(std::env::args_os()) {
        Ok(args) => args,
        Err(exit) => {
            let _ignored = emit_control_plane_record(&exit.record);
            exit_with(exit.exit);
        }
    }
}

#[allow(clippy::exit)]
fn exit_with(exit: output::ExitClass) -> ! {
    std::process::exit(i32::from(exit.code()));
}

/// Publish a successful JSON result after checking Python reader consistency.
///
/// # Errors
/// Returns a runtime, serialization, or stdout write error.
pub fn emit<T: Serialize>(value: &T) -> io::Result<()> {
    require_consistent_runtime()?;
    output::emit_result(&identified(value))
}

/// Configure JSON tracing with the tool's identity envelope.
pub fn init_json_tracing_with_debug(debug: bool, default_level: tracing::Level) {
    let _installed =
        output::init_json_tracing_with(debug, default_level, publish_identified_diagnostic);
}

fn diagnostic_value(bytes: &[u8]) -> serde_json::Value {
    match serde_json::from_slice::<serde_json::Value>(bytes) {
        Ok(value) if value.is_object() => value,
        _ => serde_json::json!({
            "level": "ERROR",
            "fields": {
                "code": "diagnostic_serialization_failure",
                "message": "diagnostic could not be encoded as a JSON object; unclassified text was omitted",
            },
        }),
    }
}

fn publish_identified_diagnostic(bytes: &[u8]) {
    let value = diagnostic_value(bytes);
    let _ignored = output::emit_stderr_json(&identified(&value));
}
