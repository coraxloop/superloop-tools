//! Checked store-program selection documents and their registered-store binding.
//!
//! Publication locks, admission leases and retained program bindings.

#[cfg(test)]
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::fmt::{self, Write as _};
use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::os::fd::{AsFd, AsRawFd as _, BorrowedFd, OwnedFd};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use nix::fcntl::{OFlag, OpenHow, RenameFlags, ResolveFlag, open, openat2, renameat2};
use nix::sys::stat::{Mode, fstat};
use nix::unistd::{UnlinkatFlags, unlinkat};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::registry::Registry;

/// A selection is metadata, including a saved configuration, rather than request history.
/// The byte ceiling bounds one read even if a damaged document grows without limit.
pub const MAX_SELECTION_BYTES: u64 = 1_048_576;
const CHECKSUM_DOMAIN: &[u8] = b"superloop-store-program-selection-v1\0";
/// Maximum one maintenance wait for already-admitted store users to finish.
///
/// The 30-second ceiling prevents an unending advisory-lock wait under continuing
/// arrivals; maintenance keeps exclusion and can resume after inspecting holders.
pub const MAX_EXCLUSIVE_LEASE_WAIT: Duration = Duration::from_secs(30);
static NEXT_PUBLICATION: AtomicU64 = AtomicU64::new(0);

/// Stable classes for a selection read or binding refusal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum SelectionFailureKind {
    Missing,
    Invalid,
    Conflict,
    Busy,
    Excluded,
    SetUnavailable,
    MissingContext,
    LeaseTimeout,
    ReleaseFailed,
}

impl SelectionFailureKind {
    /// Stable detail prefix used by a later dispatch adapter.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "program-selection-missing",
            Self::Invalid => "program-selection-invalid",
            Self::Conflict => "program-selection-conflict",
            Self::Busy => "program-selection-busy",
            Self::Excluded => "program-selection-excluded",
            Self::SetUnavailable => "program-set-unavailable",
            Self::MissingContext => "program-admission-missing",
            Self::LeaseTimeout => "program-selection-lease-timeout",
            Self::ReleaseFailed => "program-selection-release-failed",
        }
    }
}

/// Selection lock whose release failed.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectionLockRole {
    InstallationMaintenance,
    PublicationShared,
    PublicationExclusive,
    LifetimeShared,
    LifetimeExclusive,
}

impl SelectionLockRole {
    const fn as_str(self) -> &'static str {
        match self {
            Self::InstallationMaintenance => "installation maintenance",
            Self::PublicationShared => "publication shared",
            Self::PublicationExclusive => "publication exclusive",
            Self::LifetimeShared => "lifetime shared",
            Self::LifetimeExclusive => "lifetime exclusive",
        }
    }
}

/// Installer-owned unlock failure for its held maintenance lock.
/// The adapter closes its local descriptor after the failed unlock; closure
/// does not claim that the lock was released.
#[derive(Debug)]
pub struct InstallationReleaseFailure {
    cause: io::Error,
    close_cause: Option<io::Error>,
}

impl InstallationReleaseFailure {
    /// Retain the operating-system cause without flattening it into prose.
    #[must_use]
    pub const fn new(cause: io::Error) -> Self {
        Self {
            cause,
            close_cause: None,
        }
    }

    /// Retain a failed local-descriptor close after the failed unlock.
    #[must_use]
    pub fn with_close_cause(mut self, cause: io::Error) -> Self {
        self.close_cause = Some(cause);
        self
    }

    /// The release role is distinct from selection publication and lifetime locks.
    #[must_use]
    pub const fn role(&self) -> SelectionLockRole {
        SelectionLockRole::InstallationMaintenance
    }

    /// Operating-system cause of the unconfirmed unlock.
    #[must_use]
    pub const fn cause(&self) -> &io::Error {
        &self.cause
    }

    /// Local-descriptor cleanup failure, if closing also failed.
    #[must_use]
    pub const fn close_cause(&self) -> Option<&io::Error> {
        self.close_cause.as_ref()
    }
}

impl From<InstallationReleaseFailure> for SelectionReleaseFailure {
    fn from(value: InstallationReleaseFailure) -> Self {
        Self {
            role: SelectionLockRole::InstallationMaintenance,
            cause: value.cause,
            close_cause: value.close_cause,
        }
    }
}

/// Typed result of a failed explicit unlock.
#[derive(Debug)]
pub struct SelectionReleaseFailure {
    role: SelectionLockRole,
    cause: io::Error,
    close_cause: Option<io::Error>,
}

impl SelectionReleaseFailure {
    /// Lock whose release could not be confirmed.
    #[must_use]
    pub const fn role(&self) -> SelectionLockRole {
        self.role
    }

    /// Operating-system failure from the explicit unlock attempt.
    #[must_use]
    pub const fn cause(&self) -> &io::Error {
        &self.cause
    }

    /// Local-descriptor cleanup failure, if closing also failed.
    /// This does not change the release-failure class or establish a held lock.
    #[must_use]
    pub const fn close_cause(&self) -> Option<&io::Error> {
        self.close_cause.as_ref()
    }
}

impl fmt::Display for SelectionReleaseFailure {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{} release failed: {}", self.role.as_str(), self.cause)?;
        if let Some(close) = &self.close_cause {
            write!(out, "; local descriptor close failed: {close}")?;
        }
        Ok(())
    }
}

/// A refusal names the registered store but never includes document contents.
#[derive(Debug)]
pub struct SelectionFailure {
    kind: SelectionFailureKind,
    store: String,
    detail: String,
    maintenance_cause: Option<Box<MaintenanceCause>>,
    primary_failure: Option<Box<Self>>,
    release_failures: Vec<SelectionReleaseFailure>,
    completed_publication: Option<Box<SelectionEnvelope>>,
}

impl SelectionFailure {
    fn new(kind: SelectionFailureKind, store: &str, detail: impl Into<String>) -> Self {
        Self {
            kind,
            store: store.to_owned(),
            detail: detail.into(),
            maintenance_cause: None,
            primary_failure: None,
            release_failures: Vec::new(),
            completed_publication: None,
        }
    }

    fn release_failed(
        store: &str,
        primary: Option<Self>,
        release: SelectionReleaseFailure,
        completed: Option<SelectionEnvelope>,
    ) -> Self {
        let detail = format!(
            "{release}; inspect the actual lock and selection state before another maintenance operation"
        );
        let mut failure = Self::new(SelectionFailureKind::ReleaseFailed, store, detail);
        failure.primary_failure = primary.map(Box::new);
        failure.release_failures.push(release);
        failure.completed_publication = completed.map(Box::new);
        failure
    }

    fn with_additional_release(mut self, release: SelectionReleaseFailure) -> Self {
        debug_assert_eq!(self.kind, SelectionFailureKind::ReleaseFailed);
        let _written = write!(self.detail, "; additionally, {release}");
        self.release_failures.push(release);
        self
    }

    fn with_maintenance_cause(mut self, cause: MaintenanceCause) -> Self {
        self.maintenance_cause = Some(Box::new(cause));
        self
    }

    /// Stable refusal class.
    #[must_use]
    pub const fn kind(&self) -> SelectionFailureKind {
        self.kind
    }

    /// Registered store named by this refusal.
    #[must_use]
    pub fn store(&self) -> &str {
        &self.store
    }

    /// Actionable detail for the registered store.
    #[must_use]
    pub fn detail(&self) -> &str {
        &self.detail
    }

    /// Structured public maintenance cause, when the refusal came from a
    /// maintenance precondition or an installation/conversion owner.
    #[must_use]
    pub fn maintenance_cause(&self) -> Option<&MaintenanceCause> {
        self.maintenance_cause.as_deref()
    }

    /// Earlier refusal preserved when its lock release also failed.
    #[must_use]
    pub fn primary_failure(&self) -> Option<&Self> {
        self.primary_failure.as_deref()
    }

    /// Failed explicit releases, with their lock roles, unlock errors and any
    /// local-descriptor close errors.
    #[must_use]
    pub fn release_failures(&self) -> &[SelectionReleaseFailure] {
        &self.release_failures
    }

    /// Durable publication completed before a later release failed, if known.
    #[must_use]
    pub fn completed_publication(&self) -> Option<&SelectionEnvelope> {
        self.completed_publication.as_deref()
    }
}

impl fmt::Display for SelectionFailure {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "request-store-unavailable: {}: store={}: {}",
            self.kind.as_str(),
            self.store,
            self.detail
        )
    }
}

impl std::error::Error for SelectionFailure {}

fn invalid(store: &str, reason: &str) -> SelectionFailure {
    SelectionFailure::new(
        SelectionFailureKind::Invalid,
        store,
        format!("deployment repair required; {reason}"),
    )
}

fn busy(store: &str) -> SelectionFailure {
    SelectionFailure::new(
        SelectionFailureKind::Busy,
        store,
        "selection locks are busy; retry within this operation's deadline",
    )
}

fn excluded(store: &str) -> SelectionFailure {
    SelectionFailure::new(
        SelectionFailureKind::Excluded,
        store,
        "maintenance in progress; resume the recorded maintenance if interrupted",
    )
}

/// A maintenance prerequisite a caller can inspect without parsing detail text.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum MaintenancePrecondition {
    /// A target revision must advance beyond the observed selection.
    RevisionAdvance,
    /// Initial exclusion must preserve the serving format, root and set.
    InitialExclusionTuple,
    /// A candidate must use the converted format.
    CandidateFormat,
    /// Activation must use the converted format.
    ActivationFormat,
    /// An exclusion already belongs to a maintenance record.
    PublishedExclusion,
    /// The saved serving configuration differs from the observed predecessor.
    SavedPredecessor,
    /// The selection document changed after recovery observed its exact bytes.
    InterveningSelection,
    /// The selection belongs to another maintenance record.
    MaintenanceRecord,
    /// This transition requires a published exclusion.
    ExcludedAdmission,
    /// Activation must match the published excluded candidate.
    PublishedCandidate,
    /// A prerequisite checked by the installation or conversion owner.
    OwnerDefined,
}

/// A public, typed reason supplied by the installation or conversion owner.
///
/// Details must not contain selection documents or request contents. In a
/// conflict, `maintenance_record` names the request and
/// `published_maintenance_record` names the durable exclusion. For
/// `PublishedExclusion` it may equal the requested record: that exclusion is
/// already durable and the caller can resume it. For `MaintenanceRecord` it
/// names another record. Owner-supplied causes may carry their own value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum MaintenanceCause {
    /// Valid evidence does not satisfy a maintenance phase prerequisite.
    Conflict {
        /// Record requested by this operation, when one was supplied.
        maintenance_record: Option<String>,
        /// Durable exclusion's record, which may equal the requested record.
        published_maintenance_record: Option<String>,
        precondition_kind: MaintenancePrecondition,
        precondition: String,
        next_action: String,
    },
    /// The capability or its protected binding is damaged.
    Invalid(String),
    /// The retained closure or its verification is unavailable.
    SetUnavailable(String),
    /// The bounded lifetime-lease wait expired.
    LeaseTimeout(String),
}

fn maintenance_failure(
    store: &str,
    context: &str,
    known_record: Option<&str>,
    cause: MaintenanceCause,
) -> SelectionFailure {
    let cause = match cause {
        MaintenanceCause::Conflict {
            maintenance_record,
            published_maintenance_record,
            precondition_kind,
            precondition,
            next_action,
        } => MaintenanceCause::Conflict {
            maintenance_record: known_record.map(str::to_owned).or(maintenance_record),
            published_maintenance_record,
            precondition_kind,
            precondition,
            next_action,
        },
        other => other,
    };
    let failure = match &cause {
        MaintenanceCause::Conflict {
            maintenance_record,
            precondition,
            next_action,
            ..
        } => SelectionFailure::new(
            SelectionFailureKind::Conflict,
            store,
            format!(
                "{context}; maintenance={}; precondition={precondition}; next={next_action}",
                maintenance_record.as_deref().unwrap_or("unknown")
            ),
        ),
        MaintenanceCause::Invalid(reason) => invalid(store, &format!("{context}: {reason}")),
        MaintenanceCause::SetUnavailable(reason) => SelectionFailure::new(
            SelectionFailureKind::SetUnavailable,
            store,
            format!("{context}: {reason}"),
        ),
        MaintenanceCause::LeaseTimeout(reason) => SelectionFailure::new(
            SelectionFailureKind::LeaseTimeout,
            store,
            format!("{context}: {reason}"),
        ),
    };
    failure.with_maintenance_cause(cause)
}

fn maintenance_conflict(
    store: &str,
    context: &str,
    maintenance_record: Option<&str>,
    precondition_kind: MaintenancePrecondition,
    precondition: &str,
    next_action: &str,
) -> SelectionFailure {
    maintenance_failure(
        store,
        context,
        maintenance_record,
        MaintenanceCause::Conflict {
            maintenance_record: None,
            published_maintenance_record: None,
            precondition_kind,
            precondition: precondition.to_owned(),
            next_action: next_action.to_owned(),
        },
    )
}

fn revision_conflict(store: &str, maintenance_record: &str, phase: &str) -> SelectionFailure {
    let revision_name = if phase == "return" { "next" } else { "target" };
    maintenance_conflict(
        store,
        &format!("{phase} revision did not increase"),
        Some(maintenance_record),
        MaintenancePrecondition::RevisionAdvance,
        &format!("{revision_name} revision exceeds the current selection revision"),
        &format!("advance the {revision_name} revision in the conversion record before retrying"),
    )
}

fn published_record_conflict(
    store: &str,
    maintenance_record: &str,
    published_record: &str,
    phase: &str,
    kind: MaintenancePrecondition,
) -> SelectionFailure {
    let (precondition, next_action) = if kind == MaintenancePrecondition::PublishedExclusion {
        (
            "a prior exclusion is still durable",
            "resume_excluded for that record or recover from the conversion record",
        )
    } else {
        (
            "target names the published exclusion's maintenance record",
            "reconcile the target with the conversion record before retrying",
        )
    };
    let context = if kind == MaintenancePrecondition::PublishedExclusion {
        phase.to_owned()
    } else {
        format!("{phase} does not match the recorded maintenance")
    };
    maintenance_failure(
        store,
        &context,
        Some(maintenance_record),
        MaintenanceCause::Conflict {
            maintenance_record: None,
            published_maintenance_record: Some(published_record.to_owned()),
            precondition_kind: kind,
            precondition: precondition.into(),
            next_action: next_action.into(),
        },
    )
}

fn require_excluded_record(
    store: &str,
    admission: &AdmissionState,
    requested: &str,
    phase: &str,
) -> Result<(), SelectionFailure> {
    match admission {
        AdmissionState::Active => Err(maintenance_conflict(
            store,
            &format!("{phase} requires excluded admission"),
            Some(requested),
            MaintenancePrecondition::ExcludedAdmission,
            "selection admission is excluded",
            "inspect the completed activation or return before another maintenance operation",
        )),
        AdmissionState::Excluded {
            maintenance_record: recorded,
            ..
        } if recorded != requested => Err(published_record_conflict(
            store,
            requested,
            recorded,
            phase,
            MaintenancePrecondition::MaintenanceRecord,
        )),
        AdmissionState::Excluded { .. } => Ok(()),
    }
}

/// The selected request-store representation.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StoreFormat {
    LegacyJournal,
    SerialV1,
}

/// Reference to one retained, complete installed inventory.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProgramSetRef {
    pub identity: String,
    pub inventory_sha256: String,
}

// Prepared comparison data only. The installer adapter and publication API are
// agreed separately; no production caller constructs this descriptor yet.
#[allow(dead_code)]
mod prepared_invocations {
    use super::{InstallationMaintenanceGuard, MaintenanceCause, ProgramSetRef, StoreFormat};

    // Keep descriptor vocabulary in one replaceable table until S1 and S2
    // agree its installed spelling. Unknown strings never acquire a meaning.
    const DESCRIPTOR_FORMATS: &[(&str, StoreFormat)] = &[
        ("legacy_journal", StoreFormat::LegacyJournal),
        ("serial_v1", StoreFormat::SerialV1),
    ];

    /// One complete fixed invocation, including the argument order.
    #[derive(Clone, Debug, Eq, PartialEq)]
    pub struct InvocationIdentity {
        pub program: String,
        pub arguments: Vec<String>,
    }

    /// Checked descriptor information retained only while its guard is held.
    ///
    /// The installer adapter validates the parts before construction. Consuming
    /// release of that guard cannot occur while its view is still used:
    ///
    /// ```compile_fail,E0505
    /// use loop_home::program_selection::{
    ///     InstallationMaintenanceGuard, InstallationReleaseFailure, MaintenanceCause,
    ///     ProgramSetRef, VerifiedSetDescriptor,
    /// };
    /// struct Held;
    /// impl InstallationMaintenanceGuard for Held {
    ///     fn check_held(&self) -> Result<(), MaintenanceCause> { Ok(()) }
    ///     fn verify_set<'g>(
    ///         &'g self, _: &ProgramSetRef,
    ///     ) -> Result<VerifiedSetDescriptor<'g, Self>, MaintenanceCause> {
    ///         unreachable!()
    ///     }
    ///     fn release(self) -> Result<(), InstallationReleaseFailure> { Ok(()) }
    /// }
    /// let guard = Held;
    /// let reference = ProgramSetRef { identity: "set".into(), inventory_sha256: "a".repeat(64) };
    /// let view = VerifiedSetDescriptor::from_prepared(
    ///     &guard, reference, "serial_v1".into(), "route-v1".into(), Vec::new(),
    /// ).unwrap();
    /// guard.release().unwrap();
    /// drop(view);
    /// ```
    ///
    /// With the release omitted, the same borrowed view compiles:
    ///
    /// ```
    /// use loop_home::program_selection::{
    ///     InstallationMaintenanceGuard, InstallationReleaseFailure, MaintenanceCause,
    ///     ProgramSetRef, VerifiedSetDescriptor,
    /// };
    /// struct Held;
    /// impl InstallationMaintenanceGuard for Held {
    ///     fn check_held(&self) -> Result<(), MaintenanceCause> { Ok(()) }
    ///     fn verify_set<'g>(
    ///         &'g self, _: &ProgramSetRef,
    ///     ) -> Result<VerifiedSetDescriptor<'g, Self>, MaintenanceCause> {
    ///         unreachable!()
    ///     }
    ///     fn release(self) -> Result<(), InstallationReleaseFailure> { Ok(()) }
    /// }
    /// let guard = Held;
    /// let reference = ProgramSetRef { identity: "set".into(), inventory_sha256: "a".repeat(64) };
    /// let view = VerifiedSetDescriptor::from_prepared(
    ///     &guard, reference, "serial_v1".into(), "route-v1".into(), Vec::new(),
    /// ).unwrap();
    /// drop(view);
    /// ```
    pub struct GuardBoundDescriptor<'g, G: InstallationMaintenanceGuard + ?Sized> {
        guard: &'g G,
        reference: ProgramSetRef,
        format: String,
        protocol: String,
        invocations: Vec<InvocationIdentity>,
    }

    /// Comparisons that must refuse before publication or invocation.
    #[derive(Clone, Debug, Eq, PartialEq)]
    pub(super) enum ComparisonFailure {
        Guard(MaintenanceCause),
        Reference,
        UnknownFormat,
        Format,
        EmptyProtocol,
        Protocol,
        EmptyRequirements,
        MissingInvocation,
        AmbiguousPath,
    }

    impl<'g, G: InstallationMaintenanceGuard + ?Sized> GuardBoundDescriptor<'g, G> {
        /// Retain the installer's prepared evidence under its held guard.
        /// The installer verifies bytes and runtime prerequisites before this call.
        ///
        /// # Errors
        /// Refuses a guard that is no longer held.
        pub fn from_prepared(
            guard: &'g G,
            reference: ProgramSetRef,
            format: String,
            protocol: String,
            invocations: Vec<InvocationIdentity>,
        ) -> Result<Self, MaintenanceCause> {
            guard.check_held()?;
            Ok(Self {
                guard,
                reference,
                format,
                protocol,
                invocations,
            })
        }

        pub(super) fn compare(
            &self,
            reference: &ProgramSetRef,
            format: StoreFormat,
            protocol: &str,
            required: &[InvocationIdentity],
        ) -> Result<Vec<usize>, ComparisonFailure> {
            self.guard.check_held().map_err(ComparisonFailure::Guard)?;
            if &self.reference != reference {
                return Err(ComparisonFailure::Reference);
            }
            let actual_format = DESCRIPTOR_FORMATS
                .iter()
                .find_map(|(name, value)| (*name == self.format).then_some(*value))
                .ok_or(ComparisonFailure::UnknownFormat)?;
            if actual_format != format {
                return Err(ComparisonFailure::Format);
            }
            if self.protocol.is_empty() || protocol.is_empty() {
                return Err(ComparisonFailure::EmptyProtocol);
            }
            if self.protocol != protocol {
                return Err(ComparisonFailure::Protocol);
            }
            if required.is_empty() {
                return Err(ComparisonFailure::EmptyRequirements);
            }
            required
                .iter()
                .map(|vector| {
                    self.invocations
                        .iter()
                        .position(|candidate| candidate == vector)
                        .ok_or(ComparisonFailure::MissingInvocation)
                })
                .collect()
        }

        pub(super) fn resolve_path(&self, path: &str) -> Result<usize, ComparisonFailure> {
            self.guard.check_held().map_err(ComparisonFailure::Guard)?;
            let mut matching = self
                .invocations
                .iter()
                .enumerate()
                .filter(|(_, vector)| vector.program == path);
            let (first_index, first) = matching
                .next()
                .ok_or(ComparisonFailure::MissingInvocation)?;
            if matching.any(|(_, vector)| vector.arguments != first.arguments) {
                return Err(ComparisonFailure::AmbiguousPath);
            }
            Ok(first_index)
        }
    }
}

pub use prepared_invocations::{GuardBoundDescriptor as VerifiedSetDescriptor, InvocationIdentity};

/// A route from the saved original serving configuration.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedRoute {
    pub participant: String,
    pub holder: String,
    pub registration: String,
    pub binding_sha256: String,
}

/// What served before an excluded selection was published.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum SavedServing {
    PriorSelection {
        selection: Box<SelectionEnvelope>,
    },
    OriginalRoutes {
        inventory: ProgramSetRef,
        routes: Vec<SavedRoute>,
    },
}

/// Whether stable dispatch may admit a participant.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
#[serde(deny_unknown_fields)]
pub enum AdmissionState {
    Active,
    Excluded {
        maintenance_record: String,
        saved: SavedServing,
    },
}

/// Complete version-one selection body.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionBody {
    pub version: u32,
    pub registry_identity: String,
    pub registered_root: PathBuf,
    pub selected_format: StoreFormat,
    pub selected_root: PathBuf,
    pub program_set: ProgramSetRef,
    pub revision: u64,
    pub admission: AdmissionState,
}

/// The stored body and its versioned full checksum.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelectionEnvelope {
    pub body: SelectionBody,
    /// Full lowercase SHA-256 of the domain, zero byte and canonical body.
    /// It detects accidental alteration, not owner replacement or valid replay.
    /// It costs one body hash per read or write and stores 64 hexadecimal digits.
    pub checksum: String,
}

fn full_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn plain_absolute(path: &Path) -> bool {
    path.is_absolute()
        && path.components().count() > 1
        && path
            .components()
            .skip(1)
            .all(|part| matches!(part, Component::Normal(_)))
        && path.to_str().is_some()
}

fn valid_ref(reference: &ProgramSetRef) -> bool {
    !reference.identity.is_empty()
        && reference.identity.len() <= 256
        && full_hex(&reference.inventory_sha256)
}

fn validate_body(body: &SelectionBody, nested: bool) -> Result<(), &'static str> {
    if body.version != 1 {
        return Err("unsupported selection version");
    }
    if crate::validate_name(&body.registry_identity).is_err()
        || !plain_absolute(&body.registered_root)
        || !plain_absolute(&body.selected_root)
        || !body.selected_root.starts_with(&body.registered_root)
        || !valid_ref(&body.program_set)
        || body.revision == 0
    {
        return Err("selection body has an invalid identity, root, inventory or revision");
    }
    let expected_root = match body.selected_format {
        StoreFormat::LegacyJournal => body.registered_root.clone(),
        StoreFormat::SerialV1 => body.registered_root.join("store"),
    };
    if body.selected_root != expected_root {
        return Err("selected root does not match store format");
    }
    match &body.admission {
        AdmissionState::Active => Ok(()),
        AdmissionState::Excluded {
            maintenance_record,
            saved,
        } => {
            if nested || maintenance_record.is_empty() || maintenance_record.len() > 256 {
                return Err("excluded selection has an invalid maintenance record");
            }
            match saved {
                SavedServing::PriorSelection { selection } => {
                    validate_envelope(selection, true)?;
                    if selection.body.registry_identity != body.registry_identity
                        || selection.body.registered_root != body.registered_root
                        || selection.body.revision >= body.revision
                        || !matches!(selection.body.admission, AdmissionState::Active)
                    {
                        return Err("saved selection does not precede this store selection");
                    }
                }
                SavedServing::OriginalRoutes { inventory, routes } => {
                    if !valid_ref(inventory) || routes.is_empty() {
                        return Err("saved original serving configuration is incomplete");
                    }
                    let mut participants = BTreeSet::new();
                    for route in routes {
                        if route.participant.is_empty()
                            || route.holder.is_empty()
                            || route.registration.is_empty()
                            || !full_hex(&route.binding_sha256)
                            || !participants.insert(&route.participant)
                        {
                            return Err("saved original route binding is invalid");
                        }
                    }
                }
            }
            Ok(())
        }
    }
}

fn canonical_value(value: &Value, out: &mut String) -> Result<(), &'static str> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
        Value::Number(value) => write!(out, "{value}").map_err(|_| "canonical number")?,
        Value::String(value) => {
            out.push_str(&serde_json::to_string(value).map_err(|_| "canonical string")?);
        }
        Value::Array(values) => {
            out.push('[');
            for (index, item) in values.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                canonical_value(item, out)?;
            }
            out.push(']');
        }
        Value::Object(values) => {
            out.push('{');
            let mut keys = values.keys().collect::<Vec<_>>();
            keys.sort_unstable();
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).map_err(|_| "canonical key")?);
                out.push(':');
                canonical_value(&values[key], out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

fn body_bytes(body: &SelectionBody) -> Result<Vec<u8>, &'static str> {
    let value = serde_json::to_value(body).map_err(|_| "selection serialization")?;
    let mut output = String::new();
    canonical_value(&value, &mut output)?;
    Ok(output.into_bytes())
}

fn checksum(body: &SelectionBody) -> Result<String, &'static str> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hasher = Sha256::new();
    hasher.update(CHECKSUM_DOMAIN);
    hasher.update(body_bytes(body)?);
    let mut result = String::with_capacity(64);
    for byte in hasher.finalize() {
        result.push(char::from(HEX[usize::from(byte >> 4)]));
        result.push(char::from(HEX[usize::from(byte & 15)]));
    }
    Ok(result)
}

fn validate_envelope(envelope: &SelectionEnvelope, nested: bool) -> Result<(), &'static str> {
    validate_body(&envelope.body, nested)?;
    if !full_hex(&envelope.checksum) || checksum(&envelope.body)? != envelope.checksum {
        return Err("selection checksum differs from its body");
    }
    Ok(())
}

/// Construct the exact bytes for a version-one selection publication.
///
/// # Errors
/// Refuses an invalid body or an encoding above the metadata byte ceiling.
pub fn encode_selection(body: SelectionBody) -> Result<Vec<u8>, SelectionFailure> {
    let store = body.registry_identity.clone();
    validate_body(&body, false).map_err(|reason| invalid(&store, reason))?;
    let checksum = checksum(&body).map_err(|reason| invalid(&store, reason))?;
    let envelope = SelectionEnvelope { body, checksum };
    let bytes = serde_json::to_vec(&envelope)
        .map_err(|_| invalid(&store, "selection serialization failed"))?;
    if bytes.len() as u64 > MAX_SELECTION_BYTES {
        return Err(invalid(&store, "selection exceeds metadata byte limit"));
    }
    Ok(bytes)
}

/// Decode a bounded document, rejecting duplicate and unknown fields and a changed checksum.
///
/// # Errors
/// Refuses malformed, oversized or inconsistent selection bytes.
pub fn decode_selection(source: &[u8], store: &str) -> Result<SelectionEnvelope, SelectionFailure> {
    if source.len() as u64 > MAX_SELECTION_BYTES {
        return Err(invalid(store, "selection exceeds metadata byte limit"));
    }
    let envelope: SelectionEnvelope = serde_json::from_slice(source)
        .map_err(|_| invalid(store, "selection document is malformed"))?;
    validate_envelope(&envelope, false).map_err(|reason| invalid(store, reason))?;
    Ok(envelope)
}

/// A row validated by the entry registry, with its domain-checked store root held open.
#[derive(Debug)]
pub struct StoreRegistration {
    row: crate::LoopRecord,
    canonical_root: PathBuf,
    root: File,
}

impl StoreRegistration {
    /// The domain-checked root remains held for the life of this registration.
    #[must_use]
    pub const fn held_root(&self) -> &File {
        &self.root
    }
}

/// Validate the entry registry row and compare the participant's held root with its named root.
/// The participant remains responsible for its domain's registered-root authority check.
///
/// # Errors
/// Refuses an unknown row, noncanonical path, or a held root with a different identity.
pub fn bind_registered_store(
    registry: &Registry,
    caller_home: &Path,
    name: &str,
    canonical_root: &Path,
    held_root: File,
) -> Result<StoreRegistration, SelectionFailure> {
    let row = registry.row(name, caller_home).map_err(|_| {
        SelectionFailure::new(
            SelectionFailureKind::Conflict,
            name,
            "requested store does not match its registration",
        )
    })?;
    if !plain_absolute(canonical_root) {
        return Err(invalid(
            name,
            "registered store root is not a plain absolute path",
        ));
    }
    let named = open_directory(canonical_root, name)?;
    let named_stat = named
        .metadata()
        .map_err(|_| invalid(name, "registered root metadata"))?;
    let held_stat = held_root
        .metadata()
        .map_err(|_| invalid(name, "held registered root metadata"))?;
    if !named_stat.is_dir()
        || !held_stat.is_dir()
        || named_stat.dev() != held_stat.dev()
        || named_stat.ino() != held_stat.ino()
    {
        return Err(SelectionFailure::new(
            SelectionFailureKind::Conflict,
            name,
            "requested store does not match its registration; held root identity differs",
        ));
    }
    Ok(StoreRegistration {
        row,
        canonical_root: canonical_root.to_path_buf(),
        root: held_root,
    })
}

fn open_directory(path: &Path, store: &str) -> Result<File, SelectionFailure> {
    let mut descriptor = open(
        "/",
        OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
        Mode::empty(),
    )
    .map_err(|_| invalid(store, "cannot open registered root anchor"))?;
    for component in path.components().skip(1) {
        let Component::Normal(name) = component else {
            return Err(invalid(store, "registered root has a dotted component"));
        };
        descriptor = openat2(
            &descriptor,
            name,
            OpenHow::new()
                .flags(OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
                .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_BENEATH),
        )
        .map_err(|_| {
            invalid(
                store,
                "registered root has an unavailable or linked component",
            )
        })?;
    }
    Ok(File::from(descriptor))
}

/// A protected, held selection directory shared by all registered stores.
#[derive(Debug)]
pub struct SelectionRoot {
    pub path: PathBuf,
    directory: File,
    owner_uid: u32,
}

fn parent_replaceable(
    parent: &nix::sys::stat::FileStat,
    child: &nix::sys::stat::FileStat,
    owner: u32,
) -> bool {
    let mode = parent.st_mode & 0o7777;
    ![0, 65534, owner].contains(&parent.st_uid)
        || (mode & 0o022 != 0 && (mode & 0o1000 == 0 || ![0, 65534, owner].contains(&child.st_uid)))
}

impl SelectionRoot {
    /// Open the derived owner-side selection root, not an ordinary input path.
    ///
    /// # Errors
    /// Refuses an absent root, links, replaceable ancestors or a root other than owner-owned mode 0755.
    pub fn open_bound(path: &Path, owner: u32) -> Result<Self, SelectionFailure> {
        if !plain_absolute(path) {
            return Err(invalid(
                "registration",
                "selection root must be a plain absolute path",
            ));
        }
        let mut descriptor = open(
            "/",
            OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
            Mode::empty(),
        )
        .map_err(|_| invalid("registration", "selection root anchor is unavailable"))?;
        let mut previous = fstat(&descriptor)
            .map_err(|_| invalid("registration", "selection root anchor metadata"))?;
        for component in path.components().skip(1) {
            let Component::Normal(name) = component else {
                return Err(invalid(
                    "registration",
                    "selection root has a dotted component",
                ));
            };
            let next: OwnedFd = openat2(
                &descriptor,
                name,
                OpenHow::new()
                    .flags(OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
                    .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_BENEATH),
            )
            .map_err(|error| {
                if error == nix::errno::Errno::ENOENT {
                    SelectionFailure::new(
                        SelectionFailureKind::Missing,
                        "registration",
                        format!(
                            "selection directory {} is absent; ask the deployment owner to establish it",
                            path.display()
                        ),
                    )
                } else {
                    invalid(
                        "registration",
                        "selection root has an unavailable or linked component",
                    )
                }
            })?;
            let stat =
                fstat(&next).map_err(|_| invalid("registration", "selection root metadata"))?;
            if parent_replaceable(&previous, &stat, owner) {
                return Err(invalid(
                    "registration",
                    "selection root has a replaceable ancestor",
                ));
            }
            previous = stat;
            descriptor = next;
        }
        if previous.st_uid != owner || previous.st_mode & 0o7777 != 0o755 {
            return Err(invalid(
                "registration",
                "selection root must be owner-owned at mode 0755",
            ));
        }
        Ok(Self {
            path: path.to_path_buf(),
            directory: File::from(descriptor),
            owner_uid: owner,
        })
    }

    /// Read one registered store's selection while its caller holds the publication lock.
    /// This method remains private to the checked admission and publication paths.
    ///
    /// # Errors
    /// Refuses a missing, unsafe, altered or differently bound selection.
    pub(crate) fn read_unlocked(
        &self,
        registration: &StoreRegistration,
    ) -> Result<SelectionEnvelope, SelectionFailure> {
        let store = &registration.row.name;
        let source = self.read_document_bytes(store)?.ok_or_else(|| {
            SelectionFailure::new(
                SelectionFailureKind::Missing,
                store,
                "establish dispatch in the store conversion window",
            )
        })?;
        let selection = decode_selection(&source, store)?;
        if selection.body.registry_identity != *store
            || selection.body.registered_root != registration.canonical_root
        {
            return Err(SelectionFailure::new(
                SelectionFailureKind::Conflict,
                store,
                "requested store does not match its registration",
            ));
        }
        Ok(selection)
    }

    fn read_document_bytes(&self, store: &str) -> Result<Option<Vec<u8>>, SelectionFailure> {
        let filename = selection_filename(store);
        let file = openat2(
            &self.directory,
            filename.as_str(),
            OpenHow::new()
                .flags(OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK)
                .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_BENEATH),
        );
        let file = match file {
            Ok(file) => file,
            Err(nix::errno::Errno::ENOENT) => return Ok(None),
            Err(_) => return Err(invalid(store, "selection document cannot be opened safely")),
        };
        let file = File::from(file);
        let metadata = file
            .metadata()
            .map_err(|_| invalid(store, "selection metadata"))?;
        if !metadata.is_file()
            || metadata.uid() != self.owner_uid
            || metadata.mode() & 0o7777 != 0o644
            || metadata.nlink() != 1
        {
            return Err(invalid(
                store,
                "selection is not a single owner-owned mode-0644 regular file",
            ));
        }
        let mut source = Vec::new();
        file.take(MAX_SELECTION_BYTES + 1)
            .read_to_end(&mut source)
            .map_err(|_| invalid(store, "selection document cannot be read"))?;
        Ok(Some(source))
    }

    fn selection_exists(&self, store: &str) -> Result<bool, SelectionFailure> {
        let filename = selection_filename(store);
        match openat2(
            &self.directory,
            filename.as_str(),
            OpenHow::new()
                .flags(OFlag::O_PATH | OFlag::O_CLOEXEC)
                .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_BENEATH),
        ) {
            Ok(_) => Ok(true),
            Err(nix::errno::Errno::ENOENT) => Ok(false),
            Err(_) => Err(invalid(
                store,
                "selection document cannot be inspected safely",
            )),
        }
    }
}

/// Stable filename from the validated registry identity alone.
#[must_use]
pub fn selection_filename(registry_identity: &str) -> String {
    format!("{registry_identity}.selection.json")
}

/// Derive the owner-wide selection directory from the validated caller home.
/// Registry overrides do not relocate this directory.
#[must_use]
pub fn selection_root_path(caller_home: &Path) -> PathBuf {
    caller_home.join(".config/loops/program-selections.d")
}

/// A checked installed set and the retained file capabilities that pin it.
/// The installation owner supplies this after validating its protected inventory.
#[derive(Debug)]
pub struct PinnedProgramSet {
    reference: ProgramSetRef,
    programs: Vec<PinnedInvocation>,
}

/// One executable capability bound to its complete fixed invocation vector.
#[derive(Debug)]
pub struct PinnedInvocation {
    identity: InvocationIdentity,
    executable: File,
}

impl PinnedInvocation {
    /// Retain the checked path, ordered arguments and executable together.
    #[must_use]
    pub const fn new(identity: InvocationIdentity, executable: File) -> Self {
        Self {
            identity,
            executable,
        }
    }

    /// Complete vector authorized by this pin.
    #[must_use]
    pub const fn identity(&self) -> &InvocationIdentity {
        &self.identity
    }
}

impl PinnedProgramSet {
    /// Retain the installation owner's verified inventory reference and program handles.
    #[must_use]
    pub const fn new(reference: ProgramSetRef, programs: Vec<PinnedInvocation>) -> Self {
        Self {
            reference,
            programs,
        }
    }

    /// The inventory identity held by these program handles.
    #[must_use]
    pub const fn reference(&self) -> &ProgramSetRef {
        &self.reference
    }
}

/// Installation-owned resolver for the selected, complete retained set.
///
/// It checks inventory binding, file identities, types and modes and returns held handles.
/// Its inventory authority is prepared before admission; `pin` performs no registry,
/// settings or request-store lock acquisition while the publication lock is held.
pub trait ProgramSetResolver {
    /// # Errors
    /// Names an unavailable or mismatched retained set without request contents.
    fn pin(&self, reference: &ProgramSetRef) -> Result<PinnedProgramSet, String>;
}

/// Conversion-owned check of a completed active store and selected program set.
///
/// Its conversion-record authority is prepared before admission; this check does
/// not acquire a registry, settings or request-store lock under the publication lock.
pub trait SelectionPhase {
    /// # Errors
    /// Names a disagreement with the durable conversion record.
    fn confirms_active(&self, selection: &SelectionBody) -> Result<(), String>;
}

/// The admitted store and installed set, with a lifetime lease held until the last user exits.
#[must_use]
#[derive(Debug)]
pub struct AdmittedSelection {
    selection: SelectionEnvelope,
    registered_root: File,
    selected_root: File,
    programs: PinnedProgramSet,
    lease: SharedSelectionLease,
}

impl AdmittedSelection {
    /// The checked selection that all descendants of this admission use.
    #[must_use]
    pub const fn selection(&self) -> &SelectionEnvelope {
        &self.selection
    }

    /// The held selected store root, opened beneath the held registered root.
    #[must_use]
    pub const fn selected_root(&self) -> &File {
        &self.selected_root
    }

    /// The pinned installed set.
    #[must_use]
    pub const fn programs(&self) -> &PinnedProgramSet {
        &self.programs
    }

    /// End this invocation's participation. A lease already prepared for a
    /// descendant handoff closes locally; an unhanded lease is unlocked first.
    ///
    /// # Errors
    /// Reports an unconfirmed unlock as `program-selection-release-failed`.
    pub fn release(self) -> Result<(), SelectionFailure> {
        let store = &self.selection.body.registry_identity;
        self.lease
            .release()
            .map_err(|error| SelectionFailure::release_failed(store, None, error, None))
    }

    /// Require a real admission for a directly invoked implementation.
    /// A loop word or descriptor number alone is not an admission context.
    ///
    /// # Errors
    /// Refuses missing context or a different registered store, root or set.
    pub fn require_context<'a>(
        context: Option<&'a Self>,
        registration: &StoreRegistration,
        expected_set: &ProgramSetRef,
    ) -> Result<&'a Self, SelectionFailure> {
        let store = &registration.row.name;
        let context = context.ok_or_else(|| {
            SelectionFailure::new(
                SelectionFailureKind::MissingContext,
                store,
                "invoke through the registered entry",
            )
        })?;
        let expected = registration
            .root
            .metadata()
            .map_err(|_| invalid(store, "registered root metadata"))?;
        let held = context
            .registered_root
            .metadata()
            .map_err(|_| invalid(store, "admission root metadata"))?;
        if context.selection.body.registry_identity != *store
            || context.selection.body.registered_root != registration.canonical_root
            || context.programs.reference != *expected_set
            || expected.dev() != held.dev()
            || expected.ino() != held.ino()
        {
            return Err(SelectionFailure::new(
                SelectionFailureKind::Conflict,
                store,
                "requested store does not match its registration or admitted set",
            ));
        }
        Ok(context)
    }

    /// Prepare one selected child with only its lease, store root and program handles.
    /// The parent handles remain close-on-exec; the existing runner makes only these
    /// explicit duplicates inheritable in the child immediately before exec.
    ///
    /// # Errors
    /// Refuses a program outside the pinned set or a failed descriptor handoff.
    pub fn admit_descendant(
        &self,
        invocation: &InvocationIdentity,
    ) -> Result<DescendantHandoff, SelectionFailure> {
        let store = &self.selection.body.registry_identity;
        let pinned = self
            .programs
            .programs
            .iter()
            .find(|candidate| candidate.identity == *invocation)
            .ok_or_else(|| {
                SelectionFailure::new(
                    SelectionFailureKind::Conflict,
                    store,
                    "requested child is not in the admitted program set",
                )
            })?;
        let lease = self.lease.prepare_handoff(store)?;
        let selected_root = clone_cloexec(&self.selected_root, store)?;
        let executable = clone_cloexec(&pinned.executable, store)?;
        let numbers = [
            lease.as_raw_fd(),
            selected_root.as_raw_fd(),
            executable.as_raw_fd(),
        ];
        let descriptors = crate::runner::CommandDescriptors::inherit(vec![
            OwnedFd::from(lease),
            OwnedFd::from(selected_root),
            OwnedFd::from(executable),
        ])
        .map_err(|_| invalid(store, "descendant descriptor handoff"))?;
        Ok(DescendantHandoff {
            descriptors,
            numbers,
            store: store.clone(),
            set: self.programs.reference.clone(),
            invocation: pinned.identity.clone(),
        })
    }
}

fn clone_cloexec(file: &File, store: &str) -> Result<File, SelectionFailure> {
    let duplicate = file
        .try_clone()
        .map_err(|_| invalid(store, "descendant descriptor duplication"))?;
    nix::fcntl::fcntl(
        &duplicate,
        nix::fcntl::FcntlArg::F_SETFD(nix::fcntl::FdFlag::FD_CLOEXEC),
    )
    .map_err(|_| invalid(store, "descendant descriptor flags"))?;
    Ok(duplicate)
}

/// Explicit store-using child handoff. No descriptor is inheritable in the parent.
#[derive(Debug)]
pub struct DescendantHandoff {
    descriptors: crate::runner::CommandDescriptors,
    numbers: [i32; 3],
    store: String,
    set: ProgramSetRef,
    invocation: InvocationIdentity,
}

impl DescendantHandoff {
    /// Lease, selected-root and executable descriptor numbers for the protected child frame.
    #[must_use]
    pub const fn descriptor_numbers(&self) -> [i32; 3] {
        self.numbers
    }

    /// Registered store named by this handoff.
    #[must_use]
    pub fn store(&self) -> &str {
        &self.store
    }

    /// Pinned set named by this handoff.
    #[must_use]
    pub const fn set(&self) -> &ProgramSetRef {
        &self.set
    }

    /// Complete checked invocation carried into the child handoff.
    #[must_use]
    pub const fn invocation(&self) -> &InvocationIdentity {
        &self.invocation
    }

    /// Admit only these capabilities into the next store-using exec.
    ///
    /// # Errors
    /// Refuses a child descriptor setup failure.
    pub fn configure(&self, command: &mut Command) -> io::Result<()> {
        self.descriptors.configure(command)
    }
}

/// The installation owner's held maintenance lock and verified retained inventory.
///
/// S1 neither names nor creates that outer lock; S2 supplies this capability.
/// Callback errors contain public maintenance reasons only, without document or
/// request contents.
///
/// Registry, owner settings and conversion-record authority are prepared before
/// selection locking. Ordinary admission takes lifetime shared, then publication
/// shared. Maintenance holds this installation guard, takes publication exclusive
/// only for a reference change, releases it, and then waits for lifetime exclusive.
/// No request-store lock is held during that wait.
pub trait InstallationMaintenanceGuard {
    /// # Errors
    /// Refuses a missing or lost installation maintenance guard.
    fn check_held(&self) -> Result<(), MaintenanceCause>;

    /// Match the exact set reference to full byte and runtime checks already
    /// prepared under this guard, and return its descriptor information borrowed
    /// from this same held acquisition. No scan or lock is taken here.
    /// # Errors
    /// Refuses expired evidence or a set that cannot serve the requested reference.
    fn verify_set<'g>(
        &'g self,
        reference: &ProgramSetRef,
    ) -> Result<VerifiedSetDescriptor<'g, Self>, MaintenanceCause>
    where
        Self: Sized;

    /// Release installation maintenance before a lifetime-lease wait or return.
    /// A failed unlock still consumes and closes the local descriptor; the
    /// adapter reports its operating-system cause without claiming release.
    ///
    /// # Errors
    /// Reports an unconfirmed installation-maintenance unlock.
    fn release(self) -> Result<(), InstallationReleaseFailure>;
}

/// The conversion owner's already-validated record and phase evidence.
///
/// Its callbacks make no registry, settings or request-store lock acquisition.
/// Callback errors contain public phase reasons only, without document or request contents.
pub trait SelectionConversionAuthority {
    /// # Errors
    /// Refuses a publication not justified by the governing conversion record.
    fn confirms(&self, event: PublicationEvent<'_>) -> Result<(), MaintenanceCause>;
}

/// The phase and exact selection bodies presented to the conversion authority.
#[derive(Clone, Copy, Debug)]
pub enum PublicationEvent<'a> {
    Exclude(&'a SelectionBody),
    NewAttempt {
        predecessor: &'a SelectionBody,
        excluded: &'a SelectionBody,
    },
    Candidate {
        excluded: &'a SelectionBody,
        candidate: &'a SelectionBody,
    },
    Activate {
        excluded: &'a SelectionBody,
        active: &'a SelectionBody,
    },
    Return {
        excluded: &'a SelectionBody,
        restored: &'a SelectionBody,
    },
    ReturnOriginal(&'a SelectionBody),
    Recover {
        observed: Option<&'a SelectionEnvelope>,
        observed_error: Option<&'a str>,
        excluded: &'a SelectionBody,
    },
}

/// The previous selection from the conversion record, including explicit absence.
#[derive(Clone, Debug)]
pub enum ExpectedSelection {
    Absent,
    Exact(Box<SelectionEnvelope>),
}

/// Explicit exclusion inputs persisted in the governing conversion record.
pub struct ExclusionRequest {
    pub expected: ExpectedSelection,
    pub target: SelectionTarget,
    pub maintenance_record: String,
    pub saved: SavedServing,
}

/// A new conversion record after a verified return to original routes.
pub struct NewAttemptRequest {
    pub expected_predecessor: SelectionEnvelope,
    pub target: SelectionTarget,
    pub maintenance_record: String,
    pub saved: SavedServing,
}

fn matches_expected_predecessor(
    expected: &ExpectedSelection,
    current: Option<&SelectionEnvelope>,
    saved: &SavedServing,
) -> bool {
    match (expected, current, saved) {
        (ExpectedSelection::Absent, None, SavedServing::OriginalRoutes { .. }) => true,
        (
            ExpectedSelection::Exact(expected),
            Some(current),
            SavedServing::PriorSelection { selection },
        ) => {
            expected.as_ref() == current
                && selection.as_ref() == expected.as_ref()
                && matches!(expected.body.admission, AdmissionState::Active)
        }
        _ => false,
    }
}

/// The selection target supplied by conversion, without deriving its saved routes.
#[derive(Clone, Debug)]
pub struct SelectionTarget {
    pub selected_format: StoreFormat,
    pub selected_root: PathBuf,
    pub program_set: ProgramSetRef,
    pub revision: u64,
}

impl SelectionTarget {
    fn body(self, registration: &StoreRegistration, admission: AdmissionState) -> SelectionBody {
        SelectionBody {
            version: 1,
            registry_identity: registration.row.name.clone(),
            registered_root: registration.canonical_root.clone(),
            selected_format: self.selected_format,
            selected_root: self.selected_root,
            program_set: self.program_set,
            revision: self.revision,
            admission,
        }
    }
}

/// A durable exclusion and the stable lifetime lock to wait on after publication.
#[must_use]
#[derive(Debug)]
pub struct PublishedExclusion {
    selection: SelectionEnvelope,
    lease: File,
    observed_before: Option<SelectionEnvelope>,
    prior_refusal: Option<String>,
}

/// A recovered exclusion published while its caller retains lifetime exclusive.
///
/// Unlike an initial publication, this result has no lease-wait operation: the
/// caller already holds the exclusive lease until its maintenance phase ends.
#[derive(Debug)]
pub struct RecoveredExclusion {
    selection: SelectionEnvelope,
    observed_before: Option<SelectionEnvelope>,
    prior_refusal: Option<String>,
}

/// A checked recovery observation before the lifetime-lease wait.
///
/// It retains exact bounded document bytes, including a damaged copy, so
/// publication can reject an intervening change.
#[derive(Debug)]
pub struct RecoveryObservation {
    store: String,
    registered_root: PathBuf,
    selection_directory_device: u64,
    selection_directory_inode: u64,
    bytes: Option<Vec<u8>>,
    excluded: SelectionBody,
}

impl RecoveryObservation {
    fn excluded_record(&self) -> Option<&str> {
        match &self.excluded.admission {
            AdmissionState::Excluded {
                maintenance_record, ..
            } => Some(maintenance_record),
            AdmissionState::Active => None,
        }
    }
}

impl PublishedExclusion {
    /// The excluded document, including the saved return references.
    #[must_use]
    pub const fn selection(&self) -> &SelectionEnvelope {
        &self.selection
    }

    /// What the checked reader could establish before this publication.
    #[must_use]
    pub const fn observed_before(&self) -> Option<&SelectionEnvelope> {
        self.observed_before.as_ref()
    }

    /// A damaged prior selection's refusal, retained for the conversion report.
    #[must_use]
    pub fn prior_refusal(&self) -> Option<&str> {
        self.prior_refusal.as_deref()
    }

    /// Wait at most the smaller of the requested duration and the maintenance ceiling.
    /// Timeout leaves the durable excluded document in place for recovery.
    ///
    /// # Errors
    /// Returns `program-selection-lease-timeout` if admitted users do not drain in time.
    pub fn wait_exclusive(
        self,
        requested: Duration,
    ) -> Result<ExclusiveSelectionLease, SelectionFailure> {
        let store = &self.selection.body.registry_identity;
        wait_for_exclusive_lease(
            store,
            self.lease,
            requested,
            "excluded selection remains published; admitted users did not drain",
            "resume recorded maintenance",
        )
    }
}

impl RecoveredExclusion {
    /// The recovered excluded document, including saved return references.
    #[must_use]
    pub const fn selection(&self) -> &SelectionEnvelope {
        &self.selection
    }

    /// What the checked reader could establish before recovery publication.
    #[must_use]
    pub const fn observed_before(&self) -> Option<&SelectionEnvelope> {
        self.observed_before.as_ref()
    }

    /// A damaged prior selection's refusal for the conversion report.
    #[must_use]
    pub fn prior_refusal(&self) -> Option<&str> {
        self.prior_refusal.as_deref()
    }
}

fn wait_for_exclusive_lease(
    store: &str,
    lease: File,
    requested: Duration,
    timeout_context: &str,
    timeout_action: &str,
) -> Result<ExclusiveSelectionLease, SelectionFailure> {
    let bound = requested.min(MAX_EXCLUSIVE_LEASE_WAIT);
    let started = Instant::now();
    loop {
        match lock_exclusive(&lease, true) {
            Ok(()) => {
                return Ok(ExclusiveSelectionLease {
                    store: store.to_owned(),
                    lease: SelectionLockGuard::new(lease, SelectionLockRole::LifetimeExclusive),
                });
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                let remaining = bound.saturating_sub(started.elapsed());
                if remaining.is_zero() {
                    return Err(SelectionFailure::new(
                        SelectionFailureKind::LeaseTimeout,
                        store,
                        format!(
                            "{timeout_context} within {} ms; {timeout_action}",
                            bound.as_millis(),
                        ),
                    ));
                }
                std::thread::sleep(remaining.min(Duration::from_millis(25)));
            }
            Err(_) => {
                return Err(invalid(
                    store,
                    "exclusive lifetime lease cannot be acquired",
                ));
            }
        }
    }
}

/// Exclusive lifetime lease held while maintenance changes serving routes.
#[must_use]
#[derive(Debug)]
pub struct ExclusiveSelectionLease {
    store: String,
    lease: SelectionLockGuard,
}

impl ExclusiveSelectionLease {
    /// Registered store guarded by this lease.
    #[must_use]
    pub fn store(&self) -> &str {
        &self.store
    }

    /// End the exclusive phase after its durable publications have completed.
    ///
    /// # Errors
    /// Reports an unlock failure without claiming that the lease was released.
    pub fn release(self) -> Result<(), SelectionFailure> {
        let Self { store, lease } = self;
        lease
            .release()
            .map_err(|error| SelectionFailure::release_failed(&store, None, error, None))
    }
}

/// Checked current and saved selection references for installation retirement.
#[derive(Clone, Debug)]
pub struct SelectionReferences {
    pub current: Option<SelectionEnvelope>,
    pub retained_sets: Vec<ProgramSetRef>,
}

/// One checked selection observation for a caller that cannot wait on publication.
#[derive(Clone, Debug)]
pub enum SelectionObservation {
    Present(Box<SelectionEnvelope>),
    ConfirmedAbsent,
    Unavailable(SelectionUnavailableReason),
}

/// Reason a nonblocking observation could not read the selection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum SelectionUnavailableReason {
    PublicationBusy,
}

#[allow(unsafe_code)]
fn flock_lock(file: &File, operation: i32) -> io::Result<()> {
    #[cfg(test)]
    {
        LOCK_CALLS.with(|calls| calls.borrow_mut().push(operation));
        if operation == libc::LOCK_UN
            && (FAIL_NEXT_UNLOCK.with(Cell::take)
                || FAIL_UNLOCK_COUNT.with(|remaining| {
                    let count = remaining.get();
                    remaining.set(count.saturating_sub(1));
                    count > 0
                }))
        {
            return Err(io::Error::from_raw_os_error(libc::EIO));
        }
    }
    // SAFETY: flock receives the live file descriptor and only changes its advisory lock.
    if unsafe { libc::flock(file.as_raw_fd(), operation) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
thread_local! {
    static LOCK_CALLS: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) };
    static FAIL_NEXT_UNLOCK: Cell<bool> = const { Cell::new(false) };
    static FAIL_UNLOCK_COUNT: Cell<u8> = const { Cell::new(0) };
}

fn unlock(file: &File) -> io::Result<()> {
    flock_lock(file, libc::LOCK_UN)
}

#[derive(Debug)]
struct SelectionLockGuard {
    file: Option<File>,
    role: SelectionLockRole,
}

impl SelectionLockGuard {
    const fn new(file: File, role: SelectionLockRole) -> Self {
        Self {
            file: Some(file),
            role,
        }
    }

    const fn file(&self) -> &File {
        self.file.as_ref().expect("lock guard owns its descriptor")
    }

    fn release(mut self) -> Result<(), SelectionReleaseFailure> {
        let file = self.file.take().expect("lock guard owns its descriptor");
        let result = unlock(&file).map_err(|cause| SelectionReleaseFailure {
            role: self.role,
            cause,
            close_cause: None,
        });
        drop(file);
        result
    }
}

impl Drop for SelectionLockGuard {
    fn drop(&mut self) {
        if let Some(file) = self.file.take() {
            let _result = unlock(&file);
            drop(file);
        }
    }
}

/// A shared participant lease keeps its unlock decision with the file description.
/// Every in-process guard copy shares this state. Handoff preparation and release take
/// the same mutex, so release cannot unlock after a handoff has been marked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SharedLeaseState {
    NeverHanded,
    Handed,
    Released,
}

#[derive(Debug)]
struct SharedSelectionLease {
    file: Option<File>,
    state: Arc<Mutex<SharedLeaseState>>,
}

impl SharedSelectionLease {
    fn new(file: File) -> Self {
        Self {
            file: Some(file),
            state: Arc::new(Mutex::new(SharedLeaseState::NeverHanded)),
        }
    }

    // Child reconstruction starts with a description already prepared for handoff.
    #[allow(dead_code)]
    fn inherited(file: File) -> Self {
        Self {
            file: Some(file),
            state: Arc::new(Mutex::new(SharedLeaseState::Handed)),
        }
    }

    const fn file(&self) -> &File {
        self.file
            .as_ref()
            .expect("shared lease owns its descriptor")
    }

    fn prepare_handoff(&self, store: &str) -> Result<File, SelectionFailure> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if *state == SharedLeaseState::Released {
            return Err(invalid(store, "shared lifetime lease has ended"));
        }
        // Mark before duplicating. Even a failed preparation cannot make a
        // description that may have been handed on eligible for unlock again.
        *state = SharedLeaseState::Handed;
        let duplicate = clone_cloexec(self.file(), store);
        drop(state);
        duplicate
    }

    #[cfg(test)]
    fn in_process_copy(&self, store: &str) -> Result<Self, SelectionFailure> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if *state == SharedLeaseState::Released {
            return Err(invalid(store, "shared lifetime lease has ended"));
        }
        let file = clone_cloexec(self.file(), store)?;
        drop(state);
        Ok(Self {
            file: Some(file),
            state: Arc::clone(&self.state),
        })
    }

    fn release(mut self) -> Result<(), SelectionReleaseFailure> {
        let file = self.file.take().expect("shared lease owns its descriptor");
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let result = if *state == SharedLeaseState::NeverHanded {
            *state = SharedLeaseState::Released;
            unlock(&file).map_err(|cause| SelectionReleaseFailure {
                role: SelectionLockRole::LifetimeShared,
                cause,
                close_cause: None,
            })
        } else {
            Ok(())
        };
        drop(file);
        drop(state);
        result
    }
}

fn release_abandoned_lease(
    store: &str,
    lease: SharedSelectionLease,
    primary: SelectionFailure,
) -> SelectionFailure {
    match lease.release() {
        Ok(()) => primary,
        Err(release) if primary.kind() == SelectionFailureKind::ReleaseFailed => {
            primary.with_additional_release(release)
        }
        Err(release) => SelectionFailure::release_failed(store, Some(primary), release, None),
    }
}

impl AsFd for SharedSelectionLease {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.file().as_fd()
    }
}

impl Drop for SharedSelectionLease {
    fn drop(&mut self) {
        if let Some(file) = self.file.take() {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if *state == SharedLeaseState::NeverHanded {
                *state = SharedLeaseState::Released;
                let _result = unlock(&file);
            }
            drop(file);
            drop(state);
        }
    }
}

fn lock_shared(file: &File, nonblocking: bool) -> io::Result<()> {
    flock_lock(
        file,
        libc::LOCK_SH | if nonblocking { libc::LOCK_NB } else { 0 },
    )
}

fn lock_exclusive(file: &File, nonblocking: bool) -> io::Result<()> {
    flock_lock(
        file,
        libc::LOCK_EX | if nonblocking { libc::LOCK_NB } else { 0 },
    )
}

fn open_selected_root(
    registration: &StoreRegistration,
    selected: &Path,
) -> Result<File, SelectionFailure> {
    let store = &registration.row.name;
    let suffix = selected
        .strip_prefix(&registration.canonical_root)
        .map_err(|_| {
            SelectionFailure::new(
                SelectionFailureKind::Conflict,
                store,
                "selected root is outside the registered store",
            )
        })?;
    let mut held = registration
        .root
        .try_clone()
        .map_err(|_| invalid(store, "registered root descriptor"))?;
    for component in suffix.components() {
        let Component::Normal(name) = component else {
            return Err(invalid(store, "selected root has a dotted component"));
        };
        let next = openat2(
            &held,
            name,
            OpenHow::new()
                .flags(OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
                .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_BENEATH),
        )
        .map_err(|_| {
            invalid(
                store,
                "selected root cannot be opened beneath registered root",
            )
        })?;
        held = File::from(next);
    }
    Ok(held)
}

impl SelectionRoot {
    /// Wait for the checked stable lifetime lease without reading or publishing
    /// a selection. The caller releases installation maintenance, selection
    /// publication and request-store locks before this wait, then reacquires
    /// and revalidates the required guards before a recovery publication.
    ///
    /// # Errors
    /// Refuses an absent or unsafe stable lease and reports a bounded timeout
    /// without changing the selection document.
    pub fn wait_exclusive_lease(
        &self,
        registration: &StoreRegistration,
        requested: Duration,
    ) -> Result<ExclusiveSelectionLease, SelectionFailure> {
        let store = &registration.row.name;
        let lease = self.open_lock(store, "lease")?;
        wait_for_exclusive_lease(
            store,
            lease,
            requested,
            "admitted users did not drain; this wait made no selection publication",
            "inspect the conversion record before retrying",
        )
    }

    fn open_lock(&self, store: &str, role: &str) -> Result<File, SelectionFailure> {
        let name = format!("{store}.selection.{role}.lock");
        let file = openat2(
            &self.directory,
            name.as_str(),
            OpenHow::new()
                .flags(OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK)
                .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_BENEATH),
        )
        .map_err(|error| {
            if error == nix::errno::Errno::ENOENT {
                SelectionFailure::new(
                    SelectionFailureKind::Missing,
                    store,
                    "stable selection lock is absent; establish dispatch in the store conversion window",
                )
            } else {
                invalid(store, "stable selection lock file is unsafe or cannot be opened")
            }
        })?;
        let file = File::from(file);
        let metadata = file
            .metadata()
            .map_err(|_| invalid(store, "selection lock metadata"))?;
        if !metadata.is_file()
            || metadata.uid() != self.owner_uid
            || metadata.mode() & 0o7777 != 0o644
            || metadata.nlink() != 1
        {
            return Err(invalid(
                store,
                "selection lock must be a single owner-owned mode-0644 regular file",
            ));
        }
        Ok(file)
    }

    fn publication_lock_or_absent(&self, store: &str) -> Result<Option<File>, SelectionFailure> {
        match self.open_lock(store, "publication") {
            Ok(file) => Ok(Some(file)),
            Err(error) if error.kind() == SelectionFailureKind::Missing => {
                if self.selection_exists(store)? {
                    Err(error)
                } else {
                    Ok(None)
                }
            }
            Err(error) => Err(error),
        }
    }

    fn sync_directory(&self, store: &str) -> Result<(), SelectionFailure> {
        let opened = openat2(
            &self.directory,
            ".",
            OpenHow::new()
                .flags(OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
                .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_BENEATH),
        )
        .map_err(|_| invalid(store, "selection directory cannot be opened for sync"))?;
        File::from(opened)
            .sync_all()
            .map_err(|_| invalid(store, "selection directory sync failed"))
    }

    fn ensure_lock(&self, store: &str, role: &str) -> Result<(), SelectionFailure> {
        let name = format!("{store}.selection.{role}.lock");
        let existing = openat2(
            &self.directory,
            name.as_str(),
            OpenHow::new()
                .flags(OFlag::O_PATH | OFlag::O_CLOEXEC)
                .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_BENEATH),
        );
        if !matches!(existing, Err(nix::errno::Errno::ENOENT)) {
            return self.open_lock(store, role).map(|_| ());
        }
        let created = openat2(
            &self.directory,
            name.as_str(),
            OpenHow::new()
                .flags(OFlag::O_RDWR | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_CLOEXEC)
                .mode(Mode::from_bits_truncate(0o644))
                .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_BENEATH),
        )
        .map_err(|_| invalid(store, "stable selection lock file cannot be established"))?;
        let created = File::from(created);
        created
            .set_permissions(std::fs::Permissions::from_mode(0o644))
            .map_err(|_| invalid(store, "selection lock mode cannot be established"))?;
        created
            .sync_all()
            .map_err(|_| invalid(store, "selection lock sync failed"))?;
        self.sync_directory(store)?;
        self.open_lock(store, role).map(|_| ())
    }

    fn ensure_locks<G: InstallationMaintenanceGuard>(
        &self,
        store: &str,
        maintenance_record: &str,
        guard: &G,
    ) -> Result<(), SelectionFailure> {
        guard.check_held().map_err(|reason| {
            maintenance_failure(
                store,
                "installation maintenance guard is absent",
                Some(maintenance_record),
                reason,
            )
        })?;
        self.ensure_lock(store, "lease")?;
        self.ensure_lock(store, "publication")
    }

    fn prepare_selection_temporary(
        &self,
        body: &SelectionBody,
    ) -> Result<(String, Vec<u8>), SelectionFailure> {
        let store = &body.registry_identity;
        let bytes = encode_selection(body.clone())?;
        let temporary_name = format!(
            ".{store}.selection.{}-{}.tmp",
            std::process::id(),
            NEXT_PUBLICATION.fetch_add(1, Ordering::Relaxed)
        );
        let temporary = openat2(
            &self.directory,
            temporary_name.as_str(),
            OpenHow::new()
                .flags(OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_CLOEXEC)
                .mode(Mode::from_bits_truncate(0o600))
                .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_BENEATH),
        )
        .map_err(|_| invalid(store, "selection temporary cannot be established"))?;
        let mut temporary = File::from(temporary);
        let result = (|| {
            temporary
                .write_all(&bytes)
                .map_err(|_| invalid(store, "selection temporary write failed"))?;
            temporary
                .set_permissions(std::fs::Permissions::from_mode(0o644))
                .map_err(|_| invalid(store, "selection temporary mode failed"))?;
            temporary
                .sync_all()
                .map_err(|_| invalid(store, "selection temporary sync failed"))?;
            Ok((temporary_name.clone(), bytes))
        })();
        if result.is_err() {
            let _removed = unlinkat(
                &self.directory,
                temporary_name.as_str(),
                UnlinkatFlags::NoRemoveDir,
            );
        }
        result
    }

    fn write_selection(
        &self,
        body: &SelectionBody,
        absent: bool,
    ) -> Result<SelectionEnvelope, SelectionFailure> {
        let store = &body.registry_identity;
        let (temporary_name, bytes) = self.prepare_selection_temporary(body)?;
        let result = (|| {
            renameat2(
                &self.directory,
                temporary_name.as_str(),
                &self.directory,
                selection_filename(store).as_str(),
                if absent {
                    RenameFlags::RENAME_NOREPLACE
                } else {
                    RenameFlags::empty()
                },
            )
            .map_err(|_| {
                invalid(
                    store,
                    "selection replacement failed; inspect recorded maintenance",
                )
            })?;
            self.sync_directory(store).map_err(|_| {
                invalid(
                    store,
                    "selection publication may have occurred; resume recorded maintenance",
                )
            })?;
            decode_selection(&bytes, store)
        })();
        if result.is_err() {
            let _removed = unlinkat(
                &self.directory,
                temporary_name.as_str(),
                UnlinkatFlags::NoRemoveDir,
            );
        }
        result
    }

    fn read_optional(
        &self,
        registration: &StoreRegistration,
    ) -> Result<Option<SelectionEnvelope>, SelectionFailure> {
        match self.read_unlocked(registration) {
            Ok(selection) => Ok(Some(selection)),
            Err(error) if error.kind() == SelectionFailureKind::Missing => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Admit one registered store under its lifetime lease and short publication lock.
    /// Registry and owner settings must be validated before this call. Lock order is
    /// lifetime shared, then publication shared; no registry, settings or store lock
    /// is acquired while either is held. The lease remains close-on-exec until an
    /// explicit `admit_descendant` handoff configures a store-using child.
    ///
    /// # Errors
    /// Refuses missing locks or selection, excluded admission, an unavailable set,
    /// phase disagreement or an unsafe selected root before returning a capability.
    pub fn admit<R: ProgramSetResolver, P: SelectionPhase>(
        &self,
        registration: &StoreRegistration,
        resolver: &R,
        phase: &P,
    ) -> Result<AdmittedSelection, SelectionFailure> {
        let store = &registration.row.name;
        let lease = self.open_lock(store, "lease")?;
        match lock_shared(&lease, true) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                return Err(self.diagnose_busy_lifetime(registration));
            }
            Err(_) => {
                return Err(invalid(
                    store,
                    "selection lifetime lease cannot be acquired",
                ));
            }
        }
        let lease = SharedSelectionLease::new(lease);
        let publication = match self.open_lock(store, "publication") {
            Ok(publication) => publication,
            Err(primary) => return Err(release_abandoned_lease(store, lease, primary)),
        };
        if let Err(error) = lock_shared(&publication, true) {
            let primary = if error.kind() == io::ErrorKind::WouldBlock {
                busy(store)
            } else {
                invalid(store, "selection publication lock cannot be acquired")
            };
            return Err(release_abandoned_lease(store, lease, primary));
        }
        let publication =
            SelectionLockGuard::new(publication, SelectionLockRole::PublicationShared);
        let pinned = Self::with_publication(
            store,
            publication,
            || self.pin_active_selection(registration, resolver, phase),
            |_| None,
        );
        match pinned {
            Ok((selection, registered_root, selected_root, programs)) => Ok(AdmittedSelection {
                selection,
                registered_root,
                selected_root,
                programs,
                lease,
            }),
            Err(primary) => Err(release_abandoned_lease(store, lease, primary)),
        }
    }

    fn diagnose_busy_lifetime(&self, registration: &StoreRegistration) -> SelectionFailure {
        let store = &registration.row.name;
        let publication = match self.open_lock(store, "publication") {
            Ok(publication) => publication,
            Err(error) => return error,
        };
        if let Err(error) = lock_shared(&publication, true) {
            return if error.kind() == io::ErrorKind::WouldBlock {
                busy(store)
            } else {
                invalid(store, "selection publication lock cannot be acquired")
            };
        }
        let publication =
            SelectionLockGuard::new(publication, SelectionLockRole::PublicationShared);
        match Self::with_publication(
            store,
            publication,
            || {
                let selection = self.read_unlocked(registration)?;
                if matches!(selection.body.admission, AdmissionState::Excluded { .. }) {
                    Err(excluded(store))
                } else {
                    Err(busy(store))
                }
            },
            |()| None,
        ) {
            Err(error) => error,
            Ok(()) => busy(store),
        }
    }

    fn pin_active_selection<R: ProgramSetResolver, P: SelectionPhase>(
        &self,
        registration: &StoreRegistration,
        resolver: &R,
        phase: &P,
    ) -> Result<(SelectionEnvelope, File, File, PinnedProgramSet), SelectionFailure> {
        let store = &registration.row.name;
        let selection = self.read_unlocked(registration)?;
        if !matches!(selection.body.admission, AdmissionState::Active) {
            return Err(excluded(store));
        }
        if selection.body.selected_format != StoreFormat::SerialV1 {
            return Err(invalid(
                store,
                "active stable dispatch requires the converted store format",
            ));
        }
        phase
            .confirms_active(&selection.body)
            .map_err(|reason| invalid(store, &format!("conversion phase disagrees: {reason}")))?;
        let selected_root = open_selected_root(registration, &selection.body.selected_root)?;
        let programs = resolver
            .pin(&selection.body.program_set)
            .map_err(|reason| {
                SelectionFailure::new(
                    SelectionFailureKind::SetUnavailable,
                    store,
                    format!(
                        "set={}: restore the recorded installed set; {reason}",
                        selection.body.program_set.identity
                    ),
                )
            })?;
        if programs.reference != selection.body.program_set
            || programs.programs.is_empty()
            || programs
                .programs
                .iter()
                .any(|program| program.identity.program.is_empty())
        {
            return Err(SelectionFailure::new(
                SelectionFailureKind::SetUnavailable,
                store,
                format!(
                    "set={}: restore the recorded installed set; inventory pins disagree",
                    selection.body.program_set.identity
                ),
            ));
        }
        let registered_root = registration
            .root
            .try_clone()
            .map_err(|_| invalid(store, "registered root descriptor"))?;
        Ok((selection, registered_root, selected_root, programs))
    }

    fn publication_exclusive(&self, store: &str) -> Result<SelectionLockGuard, SelectionFailure> {
        let publication = self.open_lock(store, "publication")?;
        lock_exclusive(&publication, false)
            .map_err(|_| invalid(store, "selection publication lock cannot be acquired"))?;
        Ok(SelectionLockGuard::new(
            publication,
            SelectionLockRole::PublicationExclusive,
        ))
    }

    fn with_publication<T>(
        store: &str,
        guard: SelectionLockGuard,
        operation: impl FnOnce() -> Result<T, SelectionFailure>,
        completed: impl FnOnce(&T) -> Option<SelectionEnvelope>,
    ) -> Result<T, SelectionFailure> {
        let result = operation();
        let released = guard.release();
        match (result, released) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(primary), Ok(())) => Err(primary),
            (Ok(value), Err(release)) => Err(SelectionFailure::release_failed(
                store,
                None,
                release,
                completed(&value),
            )),
            (Err(primary), Err(release)) => Err(SelectionFailure::release_failed(
                store,
                Some(primary),
                release,
                None,
            )),
        }
    }

    fn with_installation<T, G: InstallationMaintenanceGuard>(
        store: &str,
        guard: G,
        operation: impl FnOnce(&G) -> Result<T, SelectionFailure>,
        completed: impl FnOnce(&T) -> Option<SelectionEnvelope>,
    ) -> Result<T, SelectionFailure> {
        let result = operation(&guard);
        let released = guard.release().map_err(SelectionReleaseFailure::from);
        match (result, released) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(primary), Ok(())) => Err(primary),
            (Ok(value), Err(release)) => Err(SelectionFailure::release_failed(
                store,
                None,
                release,
                completed(&value),
            )),
            (Err(primary), Err(release)) if primary.kind == SelectionFailureKind::ReleaseFailed => {
                Err(primary.with_additional_release(release))
            }
            (Err(primary), Err(release)) => Err(SelectionFailure::release_failed(
                store,
                Some(primary),
                release,
                None,
            )),
        }
    }

    fn verify_exclusive_lease(
        &self,
        registration: &StoreRegistration,
        exclusive: &ExclusiveSelectionLease,
    ) -> Result<(), SelectionFailure> {
        let store = &registration.row.name;
        let named = self.open_lock(store, "lease")?;
        let named_meta = named
            .metadata()
            .map_err(|_| invalid(store, "selection lease metadata"))?;
        let held_meta = exclusive
            .lease
            .file()
            .metadata()
            .map_err(|_| invalid(store, "held selection lease metadata"))?;
        if exclusive.store != *store
            || named_meta.dev() != held_meta.dev()
            || named_meta.ino() != held_meta.ino()
        {
            return Err(SelectionFailure::new(
                SelectionFailureKind::Conflict,
                store,
                "exclusive lifetime lease does not match registered store",
            ));
        }
        Ok(())
    }

    /// Publish durable exclusion under S2's installation guard, including the
    /// conversion record's maintenance identity and saved serving configuration.
    /// A caller records original routes and excludes their launches before first
    /// establishment; this method never derives them from a current route.
    ///
    /// # Errors
    /// Refuses a changed or damaged predecessor, incomplete saved configuration,
    /// lost installation guard, or an unconfirmed conversion phase.
    pub fn publish_excluded<G: InstallationMaintenanceGuard, C: SelectionConversionAuthority>(
        &self,
        registration: &StoreRegistration,
        guard: G,
        authority: &C,
        request: ExclusionRequest,
    ) -> Result<PublishedExclusion, SelectionFailure> {
        let store = &registration.row.name;
        Self::with_installation(
            store,
            guard,
            |guard| {
                self.ensure_locks(store, &request.maintenance_record, guard)?;
                let publication = self.publication_exclusive(store)?;
                Self::with_publication(
                    store,
                    publication,
                    || self.publish_exclusion_locked(registration, authority, request),
                    |published| Some(published.selection.clone()),
                )
            },
            |published| Some(published.selection.clone()),
        )
    }

    /// Begin another recorded maintenance attempt after a verified return to
    /// original routes. The prior exclusion remains durable until this guarded
    /// replacement, and the conversion authority confirms the completed return
    /// and newly captured serving configuration together.
    ///
    /// # Errors
    /// Refuses a changed predecessor, incomplete return evidence, reused record,
    /// stale revision, changed tuple or lost maintenance capability.
    pub fn publish_new_attempt_excluded<
        G: InstallationMaintenanceGuard,
        C: SelectionConversionAuthority,
    >(
        &self,
        registration: &StoreRegistration,
        guard: &G,
        authority: &C,
        exclusive: &ExclusiveSelectionLease,
        request: NewAttemptRequest,
    ) -> Result<SelectionEnvelope, SelectionFailure> {
        let store = &registration.row.name;
        let NewAttemptRequest {
            expected_predecessor,
            target,
            maintenance_record,
            saved,
        } = request;
        guard.check_held().map_err(|reason| {
            maintenance_failure(
                store,
                "installation maintenance guard is absent",
                Some(&maintenance_record),
                reason,
            )
        })?;
        self.verify_exclusive_lease(registration, exclusive)?;
        let publication = self.publication_exclusive(store)?;
        Self::with_publication(
            store,
            publication,
            || {
                let current = self.read_unlocked(registration)?;
                let AdmissionState::Excluded {
                    maintenance_record: predecessor_record,
                    saved: SavedServing::OriginalRoutes { .. },
                } = &current.body.admission
                else {
                    return Err(maintenance_conflict(
                        store,
                        "new attempt requires the returned original routes' exclusion",
                        Some(&maintenance_record),
                        MaintenancePrecondition::ExcludedAdmission,
                        "the prior record completed a return to original routes",
                        "complete and verify that return before beginning another attempt",
                    ));
                };
                if current != expected_predecessor
                    || !matches!(saved, SavedServing::OriginalRoutes { .. })
                {
                    return Err(maintenance_conflict(
                        store,
                        "new attempt's predecessor or saved routes differ from the conversion record",
                        Some(&maintenance_record),
                        MaintenancePrecondition::SavedPredecessor,
                        "the expected predecessor and saved original routes match the checked record",
                        "reconcile the conversion record and returned routes before retrying",
                    ));
                }
                if predecessor_record == &maintenance_record {
                    return Err(published_record_conflict(
                        store,
                        &maintenance_record,
                        predecessor_record,
                        "new attempt must use a new maintenance record",
                        MaintenancePrecondition::PublishedExclusion,
                    ));
                }
                if target.revision <= current.body.revision {
                    return Err(revision_conflict(store, &maintenance_record, "new attempt"));
                }
                if target.selected_format != current.body.selected_format
                    || target.selected_root != current.body.selected_root
                    || target.program_set != current.body.program_set
                {
                    return Err(maintenance_conflict(
                        store,
                        "new attempt cannot replace the retained selection's format, root or set",
                        Some(&maintenance_record),
                        MaintenancePrecondition::InitialExclusionTuple,
                        "new exclusion keeps the retained format, root and set until participants drain",
                        "publish the unchanged tuple under the new record, then publish a candidate",
                    ));
                }
                let excluded = target.body(
                    registration,
                    AdmissionState::Excluded {
                        maintenance_record: maintenance_record.clone(),
                        saved,
                    },
                );
                authority
                    .confirms(PublicationEvent::NewAttempt {
                        predecessor: &current.body,
                        excluded: &excluded,
                    })
                    .map_err(|reason| {
                        maintenance_failure(
                            store,
                            "conversion record does not confirm the prior return and new attempt",
                            Some(&maintenance_record),
                            reason,
                        )
                    })?;
                self.write_selection(&excluded, false)
            },
            |selection| Some(selection.clone()),
        )
    }

    fn publish_exclusion_locked<C: SelectionConversionAuthority>(
        &self,
        registration: &StoreRegistration,
        authority: &C,
        request: ExclusionRequest,
    ) -> Result<PublishedExclusion, SelectionFailure> {
        let store = &registration.row.name;
        let ExclusionRequest {
            expected,
            target,
            maintenance_record,
            saved,
        } = request;
        let current = self.read_optional(registration)?;
        if !matches_expected_predecessor(&expected, current.as_ref(), &saved) {
            if let Some(SelectionEnvelope {
                body:
                    SelectionBody {
                        admission:
                            AdmissionState::Excluded {
                                maintenance_record: recorded,
                                ..
                            },
                        ..
                    },
                ..
            }) = &current
            {
                return Err(published_record_conflict(
                    store,
                    &maintenance_record,
                    recorded,
                    "exclusion is already published",
                    MaintenancePrecondition::PublishedExclusion,
                ));
            }
            return Err(maintenance_conflict(
                store,
                "saved serving configuration or prior absence differs from the conversion record",
                Some(&maintenance_record),
                MaintenancePrecondition::SavedPredecessor,
                "saved serving configuration matches the current selection or prior absence",
                "reconcile the conversion record with the current selection before retrying",
            ));
        }
        if current
            .as_ref()
            .is_some_and(|prior| target.revision <= prior.body.revision)
        {
            return Err(maintenance_conflict(
                store,
                "selection revision did not increase",
                Some(&maintenance_record),
                MaintenancePrecondition::RevisionAdvance,
                "target revision exceeds the current selection revision",
                "reconcile the conversion record with the current selection before retrying",
            ));
        }
        if current.as_ref().is_some_and(|prior| {
            target.selected_format != prior.body.selected_format
                || target.selected_root != prior.body.selected_root
                || target.program_set != prior.body.program_set
        }) {
            return Err(maintenance_conflict(
                store,
                "initial exclusion cannot replace the serving selection",
                Some(&maintenance_record),
                MaintenancePrecondition::InitialExclusionTuple,
                "target keeps the current format, root and program set until admitted users drain",
                "publish the unchanged tuple as excluded, then publish a candidate under the exclusive lifetime lease",
            ));
        }
        let body = target.body(
            registration,
            AdmissionState::Excluded {
                maintenance_record: maintenance_record.clone(),
                saved,
            },
        );
        authority
            .confirms(PublicationEvent::Exclude(&body))
            .map_err(|reason| {
                maintenance_failure(
                    store,
                    "conversion record does not confirm exclusion",
                    Some(&maintenance_record),
                    reason,
                )
            })?;
        let lease = self.open_lock(store, "lease")?;
        let selection = self.write_selection(&body, current.is_none())?;
        Ok(PublishedExclusion {
            selection,
            lease,
            observed_before: current,
            prior_refusal: None,
        })
    }

    /// Resume a durable exclusion after a maintenance process stopped or timed out.
    /// The governing conversion record is checked before waiting again.
    ///
    /// # Errors
    /// Refuses a missing or changed exclusion and an unconfirmed record.
    pub fn resume_excluded<G: InstallationMaintenanceGuard, C: SelectionConversionAuthority>(
        &self,
        registration: &StoreRegistration,
        guard: G,
        authority: &C,
        maintenance_record: &str,
    ) -> Result<PublishedExclusion, SelectionFailure> {
        let store = &registration.row.name;
        Self::with_installation(
            store,
            guard,
            |guard| {
                guard.check_held().map_err(|reason| {
                    maintenance_failure(
                        store,
                        "installation maintenance guard is absent",
                        Some(maintenance_record),
                        reason,
                    )
                })?;
                let publication = self.publication_exclusive(store)?;
                Self::with_publication(
                    store,
                    publication,
                    || {
                        let selection = self.read_unlocked(registration)?;
                        require_excluded_record(
                            store,
                            &selection.body.admission,
                            maintenance_record,
                            "resume",
                        )?;
                        authority
                            .confirms(PublicationEvent::Exclude(&selection.body))
                            .map_err(|reason| {
                                maintenance_failure(
                                    store,
                                    "conversion record does not confirm exclusion",
                                    Some(maintenance_record),
                                    reason,
                                )
                            })?;
                        let lease = self.open_lock(store, "lease")?;
                        Ok(PublishedExclusion {
                            observed_before: Some(selection.clone()),
                            selection,
                            lease,
                            prior_refusal: None,
                        })
                    },
                    |_| None,
                )
            },
            |_| None,
        )
    }

    /// Replace the excluded selection with the conversion record's candidate,
    /// retaining its maintenance identity and saved serving configuration. The
    /// caller holds the exclusive lifetime lease after the earlier drain.
    /// Admission remains excluded until a later completed-record activation.
    ///
    /// # Errors
    /// Refuses a changed exclusion, unverified set, unsafe selected root or
    /// candidate not confirmed by the conversion record.
    pub fn publish_candidate_excluded<
        G: InstallationMaintenanceGuard,
        C: SelectionConversionAuthority,
    >(
        &self,
        registration: &StoreRegistration,
        guard: &G,
        authority: &C,
        exclusive: &ExclusiveSelectionLease,
        maintenance_record: &str,
        target: SelectionTarget,
    ) -> Result<SelectionEnvelope, SelectionFailure> {
        let store = &registration.row.name;
        guard.check_held().map_err(|reason| {
            maintenance_failure(
                store,
                "installation maintenance guard is absent",
                Some(maintenance_record),
                reason,
            )
        })?;
        self.verify_exclusive_lease(registration, exclusive)?;
        guard.verify_set(&target.program_set).map_err(|reason| {
            maintenance_failure(
                store,
                &format!(
                    "set={}: restore the recorded installed set before candidate publication",
                    target.program_set.identity
                ),
                Some(maintenance_record),
                reason,
            )
        })?;
        let publication = self.publication_exclusive(store)?;
        Self::with_publication(
            store,
            publication,
            || {
                let current = self.read_unlocked(registration)?;
                let AdmissionState::Excluded {
                    maintenance_record: recorded,
                    saved,
                } = &current.body.admission
                else {
                    return Err(maintenance_conflict(
                        store,
                        "candidate publication requires excluded admission",
                        Some(maintenance_record),
                        MaintenancePrecondition::ExcludedAdmission,
                        "selection admission is excluded",
                        "publish exclusion under the recorded maintenance before publishing a candidate",
                    ));
                };
                if recorded != maintenance_record {
                    return Err(published_record_conflict(
                        store,
                        maintenance_record,
                        recorded,
                        "candidate",
                        MaintenancePrecondition::MaintenanceRecord,
                    ));
                }
                if target.revision <= current.body.revision {
                    return Err(maintenance_conflict(
                        store,
                        "candidate revision did not increase",
                        Some(maintenance_record),
                        MaintenancePrecondition::RevisionAdvance,
                        "candidate revision exceeds the excluded selection revision",
                        "advance the candidate revision in the conversion record before retrying",
                    ));
                }
                let candidate = target.body(
                    registration,
                    AdmissionState::Excluded {
                        maintenance_record: recorded.clone(),
                        saved: saved.clone(),
                    },
                );
                if candidate.selected_format != StoreFormat::SerialV1 {
                    return Err(maintenance_conflict(
                        store,
                        "candidate requires the converted store format",
                        Some(maintenance_record),
                        MaintenancePrecondition::CandidateFormat,
                        "candidate target format is serial_v1",
                        "reconcile the candidate target with the conversion record before retrying",
                    ));
                }
                authority
                    .confirms(PublicationEvent::Candidate {
                        excluded: &current.body,
                        candidate: &candidate,
                    })
                    .map_err(|reason| {
                        maintenance_failure(
                            store,
                            "conversion record does not confirm candidate",
                            Some(maintenance_record),
                            reason,
                        )
                    })?;
                let _selected = open_selected_root(registration, &candidate.selected_root)?;
                self.write_selection(&candidate, false)
            },
            |selection| Some(selection.clone()),
        )
    }

    /// Activate a completed conversion as the last durable selection change.
    /// The caller retains the exclusive lifetime lease until its service routes
    /// and participant starts are ready; S2 verifies the full retained set here.
    ///
    /// # Errors
    /// Refuses a changed exclusion, set, root, phase or maintenance capability.
    pub fn publish_active<G: InstallationMaintenanceGuard, C: SelectionConversionAuthority>(
        &self,
        registration: &StoreRegistration,
        guard: &G,
        authority: &C,
        exclusive: &ExclusiveSelectionLease,
        maintenance_record: &str,
        target: SelectionTarget,
    ) -> Result<SelectionEnvelope, SelectionFailure> {
        let store = &registration.row.name;
        guard.check_held().map_err(|reason| {
            maintenance_failure(
                store,
                "installation maintenance guard is absent",
                Some(maintenance_record),
                reason,
            )
        })?;
        self.verify_exclusive_lease(registration, exclusive)?;
        guard.verify_set(&target.program_set).map_err(|reason| {
            maintenance_failure(
                store,
                &format!(
                    "set={}: restore the recorded installed set before activation",
                    target.program_set.identity
                ),
                Some(maintenance_record),
                reason,
            )
        })?;
        let publication = self.publication_exclusive(store)?;
        Self::with_publication(
            store,
            publication,
            || {
                let current = self.read_unlocked(registration)?;
                require_excluded_record(
                    store,
                    &current.body.admission,
                    maintenance_record,
                    "activation",
                )?;
                if target.revision <= current.body.revision {
                    return Err(maintenance_conflict(
                        store,
                        "activation revision did not increase",
                        Some(maintenance_record),
                        MaintenancePrecondition::RevisionAdvance,
                        "activation revision exceeds the excluded candidate revision",
                        "advance the activation revision in the completed conversion record",
                    ));
                }
                if target.selected_format != current.body.selected_format
                    || target.selected_root != current.body.selected_root
                    || target.program_set != current.body.program_set
                {
                    return Err(maintenance_conflict(
                        store,
                        "activation target differs from the published excluded candidate's format, root or set",
                        Some(maintenance_record),
                        MaintenancePrecondition::PublishedCandidate,
                        "activation keeps the published candidate's format, root and set",
                        "reconcile activation with the published candidate before retrying",
                    ));
                }
                let active = target.body(registration, AdmissionState::Active);
                if active.selected_format != StoreFormat::SerialV1 {
                    return Err(maintenance_conflict(
                        store,
                        "activation requires the converted store format",
                        Some(maintenance_record),
                        MaintenancePrecondition::ActivationFormat,
                        "activation target format is serial_v1",
                        "reconcile the published candidate and completed conversion record before retrying",
                    ));
                }
                authority
                    .confirms(PublicationEvent::Activate {
                        excluded: &current.body,
                        active: &active,
                    })
                    .map_err(|reason| {
                        maintenance_failure(
                            store,
                            "completed conversion record does not confirm activation",
                            Some(maintenance_record),
                            reason,
                        )
                    })?;
                let _selected = open_selected_root(registration, &active.selected_root)?;
                self.write_selection(&active, false)
            },
            |selection| Some(selection.clone()),
        )
    }

    /// Return the recorded prior stable selection with a new revision, or leave
    /// exclusion durable if the conversion record says no selection existed.
    /// The original routes are restored by their holders, outside this API.
    ///
    /// # Errors
    /// Refuses a return not confirmed by the conversion record and its holder checks.
    pub fn publish_return<G: InstallationMaintenanceGuard, C: SelectionConversionAuthority>(
        &self,
        registration: &StoreRegistration,
        guard: &G,
        authority: &C,
        exclusive: &ExclusiveSelectionLease,
        maintenance_record: &str,
        next_revision: u64,
    ) -> Result<Option<SelectionEnvelope>, SelectionFailure> {
        let store = &registration.row.name;
        guard.check_held().map_err(|reason| {
            maintenance_failure(
                store,
                "installation maintenance guard is absent",
                Some(maintenance_record),
                reason,
            )
        })?;
        self.verify_exclusive_lease(registration, exclusive)?;
        let publication = self.publication_exclusive(store)?;
        Self::with_publication(
            store,
            publication,
            || {
                let current = self.read_unlocked(registration)?;
                let AdmissionState::Excluded {
                    maintenance_record: recorded,
                    saved,
                } = &current.body.admission
                else {
                    return Err(maintenance_conflict(
                        store,
                        "return requires excluded admission",
                        Some(maintenance_record),
                        MaintenancePrecondition::ExcludedAdmission,
                        "selection admission is excluded",
                        "publish or resume exclusion under the recorded maintenance before return",
                    ));
                };
                if recorded != maintenance_record {
                    return Err(published_record_conflict(
                        store,
                        maintenance_record,
                        recorded,
                        "return",
                        MaintenancePrecondition::MaintenanceRecord,
                    ));
                }
                if next_revision <= current.body.revision {
                    return Err(revision_conflict(store, maintenance_record, "return"));
                }
                let prior = match saved {
                    SavedServing::PriorSelection { selection } => selection,
                    SavedServing::OriginalRoutes { inventory, .. } => {
                        authority
                            .confirms(PublicationEvent::ReturnOriginal(&current.body))
                            .map_err(|reason| {
                                maintenance_failure(
                                    store,
                                    "conversion record does not confirm original-route return",
                                    Some(maintenance_record),
                                    reason,
                                )
                            })?;
                        guard.verify_set(inventory).map_err(|reason| {
                            maintenance_failure(
                                store,
                                &format!(
                                    "set={}: restore the recorded installed set before return",
                                    inventory.identity
                                ),
                                Some(maintenance_record),
                                reason,
                            )
                        })?;
                        return Ok(None);
                    }
                };
                let mut restored = prior.body.clone();
                restored.revision = next_revision;
                authority
                    .confirms(PublicationEvent::Return {
                        excluded: &current.body,
                        restored: &restored,
                    })
                    .map_err(|reason| {
                        maintenance_failure(
                            store,
                            "conversion record does not confirm prior-selection return",
                            Some(maintenance_record),
                            reason,
                        )
                    })?;
                guard.verify_set(&restored.program_set).map_err(|reason| {
                    maintenance_failure(
                        store,
                        &format!(
                            "set={}: restore the recorded installed set before return",
                            restored.program_set.identity
                        ),
                        Some(maintenance_record),
                        reason,
                    )
                })?;
                let _selected = open_selected_root(registration, &restored.selected_root)?;
                self.write_selection(&restored, false).map(Some)
            },
            Clone::clone,
        )
    }

    /// Observe recovery under installation maintenance and the publication lock.
    /// Publication is released before return; the caller releases installation
    /// maintenance and every request-store lock before waiting for the lease.
    /// An absent document is an explicit
    /// observation; it is not evidence of first establishment or drainage.
    ///
    /// # Errors
    /// Refuses missing or unsafe stable locks, unsafe document custody, and an
    /// unconfirmed recovery.
    pub fn observe_recovery<G: InstallationMaintenanceGuard, C: SelectionConversionAuthority>(
        &self,
        registration: &StoreRegistration,
        guard: G,
        authority: &C,
        target: SelectionTarget,
        maintenance_record: &str,
        saved: SavedServing,
    ) -> Result<RecoveryObservation, SelectionFailure> {
        let store = &registration.row.name;
        Self::with_installation(
            store,
            guard,
            |guard| {
                guard.check_held().map_err(|reason| {
                    maintenance_failure(
                        store,
                        "installation maintenance guard is absent",
                        Some(maintenance_record),
                        reason,
                    )
                })?;
                let directory = self
                    .directory
                    .metadata()
                    .map_err(|_| invalid(store, "held selection directory metadata"))?;
                self.open_lock(store, "lease")?;
                let publication = self.publication_exclusive(store)?;
                Self::with_publication(
                    store,
                    publication,
                    || {
                        let bytes = self.read_document_bytes(store)?;
                        let excluded = target.body(
                            registration,
                            AdmissionState::Excluded {
                                maintenance_record: maintenance_record.to_owned(),
                                saved,
                            },
                        );
                        Self::check_recovery(
                            registration,
                            guard,
                            authority,
                            bytes.as_deref(),
                            &excluded,
                        )?;
                        Ok(RecoveryObservation {
                            store: store.as_str().to_owned(),
                            registered_root: registration.canonical_root.clone(),
                            selection_directory_device: directory.dev(),
                            selection_directory_inode: directory.ino(),
                            bytes,
                            excluded,
                        })
                    },
                    |_| None,
                )
            },
            |_| None,
        )
    }

    /// Republish exclusion from the governing conversion record after a bounded
    /// exclusive lifetime-lease wait. The caller retains that lease, reacquires
    /// installation maintenance, and supplies the earlier observation. This
    /// method rechecks the record and exact observed bytes under publication
    /// exclusive before replacement; it never creates stable locks.
    ///
    /// # Errors
    /// Refuses a changed document, lost guard or lease, and unconfirmed recovery.
    pub fn recover_excluded<G: InstallationMaintenanceGuard, C: SelectionConversionAuthority>(
        &self,
        registration: &StoreRegistration,
        guard: &G,
        authority: &C,
        exclusive: &ExclusiveSelectionLease,
        observation: &RecoveryObservation,
    ) -> Result<RecoveredExclusion, SelectionFailure> {
        let store = &registration.row.name;
        self.verify_exclusive_lease(registration, exclusive)?;
        let directory = self
            .directory
            .metadata()
            .map_err(|_| invalid(store, "held selection directory metadata"))?;
        if observation.store != *store
            || observation.registered_root != registration.canonical_root
            || observation.selection_directory_device != directory.dev()
            || observation.selection_directory_inode != directory.ino()
        {
            return Err(SelectionFailure::new(
                SelectionFailureKind::Conflict,
                store,
                "recovery observation does not match registered store, root or selection directory; observe recovery again under the registered store",
            ));
        }
        guard.check_held().map_err(|reason| {
            maintenance_failure(
                store,
                "installation maintenance guard is absent",
                observation.excluded_record(),
                reason,
            )
        })?;
        let publication = self.publication_exclusive(store)?;
        Self::with_publication(
            store,
            publication,
            || {
                let bytes = self.read_document_bytes(store)?;
                if bytes.as_deref() != observation.bytes.as_deref() {
                    return Err(maintenance_conflict(
                        store,
                        "selection changed while recovery waited for admitted users",
                        observation.excluded_record(),
                        MaintenancePrecondition::InterveningSelection,
                        "the observed selection remains unchanged through recovery publication",
                        "reconcile the new selection and conversion record before retrying",
                    ));
                }
                let (observed_before, prior_refusal) = Self::check_recovery(
                    registration,
                    guard,
                    authority,
                    bytes.as_deref(),
                    &observation.excluded,
                )?;
                let selection = self.write_selection(&observation.excluded, bytes.is_none())?;
                Ok(RecoveredExclusion {
                    selection,
                    observed_before,
                    prior_refusal,
                })
            },
            |published| Some(published.selection.clone()),
        )
    }

    fn check_recovery<G: InstallationMaintenanceGuard, C: SelectionConversionAuthority>(
        registration: &StoreRegistration,
        guard: &G,
        authority: &C,
        bytes: Option<&[u8]>,
        excluded: &SelectionBody,
    ) -> Result<(Option<SelectionEnvelope>, Option<String>), SelectionFailure> {
        let store = &registration.row.name;
        let record = match &excluded.admission {
            AdmissionState::Excluded {
                maintenance_record, ..
            } => maintenance_record.as_str(),
            AdmissionState::Active => return Err(invalid(store, "recovery target is active")),
        };
        let (observed, prior_refusal) =
            bytes.map_or((None, None), |source| {
                match decode_selection(source, store).and_then(|selection| {
                    if selection.body.registry_identity != *store
                        || selection.body.registered_root != registration.canonical_root
                    {
                        Err(SelectionFailure::new(
                            SelectionFailureKind::Conflict,
                            store,
                            "requested store does not match its registration",
                        ))
                    } else {
                        Ok(selection)
                    }
                }) {
                    Ok(selection) => (Some(selection), None),
                    Err(error) => (None, Some(error.to_string())),
                }
            });
        if observed
            .as_ref()
            .is_some_and(|prior| excluded.revision <= prior.body.revision)
        {
            return Err(maintenance_conflict(
                store,
                "recovery selection revision did not increase",
                Some(record),
                MaintenancePrecondition::RevisionAdvance,
                "recovery target revision exceeds the observed selection revision",
                "reconcile the governing conversion record with the observed selection before retrying",
            ));
        }
        guard.verify_set(&excluded.program_set).map_err(|reason| {
            maintenance_failure(
                store,
                "recovery set verification is unavailable",
                Some(record),
                reason,
            )
        })?;
        authority
            .confirms(PublicationEvent::Recover {
                observed: observed.as_ref(),
                observed_error: prior_refusal.as_deref(),
                excluded,
            })
            .map_err(|reason| {
                maintenance_failure(
                    store,
                    "conversion record and published store do not confirm recovery",
                    Some(record),
                    reason,
                )
            })?;
        Ok((observed, prior_refusal))
    }

    /// Read every active and saved-return set named by this store's selection.
    /// S2 also accounts for original routes, prepared candidates, live leases and
    /// retained-run pins, which do not all live in this document.
    ///
    /// # Errors
    /// Refuses a lost guard, unsafe lock or damaged selection, never an empty guess.
    pub fn references<G: InstallationMaintenanceGuard>(
        &self,
        registration: &StoreRegistration,
        guard: &G,
    ) -> Result<SelectionReferences, SelectionFailure> {
        let store = &registration.row.name;
        guard.check_held().map_err(|reason| {
            maintenance_failure(
                store,
                "installation maintenance guard is absent",
                None,
                reason,
            )
        })?;
        let Some(publication) = self.publication_lock_or_absent(store)? else {
            return Ok(SelectionReferences {
                current: None,
                retained_sets: Vec::new(),
            });
        };
        lock_shared(&publication, false)
            .map_err(|_| invalid(store, "selection publication lock cannot be acquired"))?;
        let publication =
            SelectionLockGuard::new(publication, SelectionLockRole::PublicationShared);
        Self::with_publication(
            store,
            publication,
            || {
                let current = self.read_optional(registration)?;
                let mut retained_sets = Vec::new();
                if let Some(selection) = &current {
                    retained_sets.push(selection.body.program_set.clone());
                    if let AdmissionState::Excluded { saved, .. } = &selection.body.admission {
                        let saved_set = match saved {
                            SavedServing::PriorSelection { selection } => {
                                &selection.body.program_set
                            }
                            SavedServing::OriginalRoutes { inventory, .. } => inventory,
                        };
                        if !retained_sets.contains(saved_set) {
                            retained_sets.push(saved_set.clone());
                        }
                    }
                }
                Ok(SelectionReferences {
                    current,
                    retained_sets,
                })
            },
            |_| None,
        )
    }

    /// Observe one registered store without waiting for its publication lock.
    /// The caller checks its authority over the held registration before this read.
    /// A busy publication returns no selection and no admitted capability.
    ///
    /// # Errors
    /// Refuses unsafe custody, a damaged selection, I/O failure or failed lock release.
    pub fn observe_selection_nonblocking(
        &self,
        registration: &StoreRegistration,
    ) -> Result<SelectionObservation, SelectionFailure> {
        let store = &registration.row.name;
        let Some(publication) = self.publication_lock_or_absent(store)? else {
            return Ok(SelectionObservation::ConfirmedAbsent);
        };
        match lock_shared(&publication, true) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                return Ok(SelectionObservation::Unavailable(
                    SelectionUnavailableReason::PublicationBusy,
                ));
            }
            Err(_) => {
                return Err(invalid(
                    store,
                    "selection publication lock cannot be acquired",
                ));
            }
        }
        let publication =
            SelectionLockGuard::new(publication, SelectionLockRole::PublicationShared);
        Self::with_publication(
            store,
            publication,
            || {
                Ok(self
                    .read_optional(registration)?
                    .map_or(SelectionObservation::ConfirmedAbsent, |selection| {
                        SelectionObservation::Present(Box::new(selection))
                    }))
            },
            |_| None,
        )
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::fs::{self, File};
    use std::os::fd::{AsFd as _, AsRawFd as _};
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

    use super::{
        AdmissionState, AdmittedSelection, ExclusionRequest, ExclusiveSelectionLease,
        ExpectedSelection, FAIL_NEXT_UNLOCK, FAIL_UNLOCK_COUNT, InstallationMaintenanceGuard,
        LOCK_CALLS, MaintenanceCause, MaintenancePrecondition, NewAttemptRequest, PinnedProgramSet,
        ProgramSetRef, ProgramSetResolver, PublicationEvent, RecoveredExclusion, SavedRoute,
        SavedServing, SelectionBody, SelectionConversionAuthority, SelectionFailure,
        SelectionFailureKind, SelectionLockRole, SelectionObservation, SelectionPhase,
        SelectionRoot, SelectionTarget, SelectionUnavailableReason, SharedSelectionLease,
        StoreFormat, StoreRegistration, bind_registered_store, body_bytes, decode_selection,
        encode_selection, lock_exclusive, lock_shared, maintenance_failure, selection_filename,
        selection_root_path, unlock,
    };

    static NEXT: AtomicU64 = AtomicU64::new(0);

    fn prepared_invocation(
        program: &str,
        arguments: &[&str],
    ) -> super::prepared_invocations::InvocationIdentity {
        super::prepared_invocations::InvocationIdentity {
            program: program.into(),
            arguments: arguments
                .iter()
                .map(|argument| (*argument).into())
                .collect(),
        }
    }

    /// # Panics
    /// Panics if distinct complete vectors fail to resolve or path-only selection admits ambiguity.
    /// ´claim:loophome:prepared-descriptor-complete-vector´
    /// ´test:unit:selection-prepared-descriptor-matches-complete-vectors´
    #[test]
    fn selection_prepared_descriptor_matches_complete_vectors() {
        use super::prepared_invocations::{ComparisonFailure, GuardBoundDescriptor};

        let guard = FixtureInstallation;
        let reference = ProgramSetRef {
            identity: "set-a".into(),
            inventory_sha256: "a".repeat(64),
        };
        let vectors = [
            prepared_invocation("bin/hook", &["--audit"]),
            prepared_invocation("bin/hook", &["--enforce"]),
        ];
        let checked = GuardBoundDescriptor::from_prepared(
            &guard,
            reference.clone(),
            "serial_v1".into(),
            "route-v1".into(),
            vectors.to_vec(),
        )
        .expect("held prepared descriptor");

        assert_eq!(
            checked.compare(&reference, StoreFormat::SerialV1, "route-v1", &vectors),
            Ok(vec![0, 1])
        );
        assert_eq!(
            checked.resolve_path("bin/hook"),
            Err(ComparisonFailure::AmbiguousPath)
        );
        assert_eq!(
            checked.compare(
                &reference,
                StoreFormat::SerialV1,
                "route-v1",
                &[prepared_invocation("bin/hook", &["--enforce", "--audit"])],
            ),
            Err(ComparisonFailure::MissingInvocation)
        );
        let repeated = GuardBoundDescriptor::from_prepared(
            &guard,
            reference.clone(),
            "serial_v1".into(),
            "route-v1".into(),
            vec![vectors[0].clone(), vectors[0].clone()],
        )
        .expect("held repeated-vector descriptor");
        assert_eq!(repeated.resolve_path("bin/hook"), Ok(0));
        assert_eq!(
            repeated.compare(&reference, StoreFormat::SerialV1, "route-v1", &vectors[..1]),
            Ok(vec![0])
        );
    }

    /// # Panics
    /// Panics if set, format, protocol or an unknown descriptor format is accepted incorrectly.
    /// ´claim:loophome:prepared-descriptor-target-comparison´
    /// ´test:unit:selection-prepared-descriptor-refuses-incompatible-target´
    #[test]
    fn selection_prepared_descriptor_refuses_incompatible_target() {
        use super::prepared_invocations::{ComparisonFailure, GuardBoundDescriptor};

        let guard = FixtureInstallation;
        let reference = ProgramSetRef {
            identity: "set-a".into(),
            inventory_sha256: "a".repeat(64),
        };
        let other = ProgramSetRef {
            identity: "set-b".into(),
            inventory_sha256: "b".repeat(64),
        };
        let vectors = [prepared_invocation("bin/hook", &["--audit"])];
        let checked = GuardBoundDescriptor::from_prepared(
            &guard,
            reference.clone(),
            "serial_v1".into(),
            "route-v1".into(),
            vectors.to_vec(),
        )
        .expect("held prepared descriptor");
        assert_eq!(
            checked.compare(&other, StoreFormat::SerialV1, "route-v1", &vectors),
            Err(ComparisonFailure::Reference)
        );
        assert_eq!(
            checked.compare(&reference, StoreFormat::LegacyJournal, "route-v1", &vectors),
            Err(ComparisonFailure::Format)
        );
        assert_eq!(
            checked.compare(&reference, StoreFormat::SerialV1, "route-v2", &vectors),
            Err(ComparisonFailure::Protocol)
        );
        let unknown = GuardBoundDescriptor::from_prepared(
            &guard,
            reference.clone(),
            "another-format".into(),
            "route-v1".into(),
            vectors.to_vec(),
        )
        .expect("held unknown-format descriptor");
        assert_eq!(
            unknown.compare(&reference, StoreFormat::SerialV1, "route-v1", &vectors),
            Err(ComparisonFailure::UnknownFormat)
        );
        let old_fixture = GuardBoundDescriptor::from_prepared(
            &guard,
            reference.clone(),
            "serial-v1".into(),
            "route-v1".into(),
            vectors.to_vec(),
        )
        .expect("held old fixture descriptor");
        assert_eq!(
            old_fixture.compare(&reference, StoreFormat::SerialV1, "route-v1", &vectors),
            Err(ComparisonFailure::UnknownFormat)
        );
        assert_eq!(
            checked.compare(&reference, StoreFormat::SerialV1, "", &vectors),
            Err(ComparisonFailure::EmptyProtocol)
        );
        assert_eq!(
            checked.compare(&reference, StoreFormat::SerialV1, "route-v1", &[]),
            Err(ComparisonFailure::EmptyRequirements)
        );
    }

    /// # Panics
    /// Panics if a prepared view can be compared after its guard loses its hold.
    /// ´claim:loophome:prepared-descriptor-rechecks-held-guard´
    /// ´test:unit:selection-prepared-descriptor-rechecks-held-guard´
    #[test]
    fn selection_prepared_descriptor_rechecks_held_guard() {
        use super::prepared_invocations::{ComparisonFailure, GuardBoundDescriptor};

        struct ToggleGuard(std::cell::Cell<bool>);
        impl InstallationMaintenanceGuard for ToggleGuard {
            fn check_held(&self) -> Result<(), MaintenanceCause> {
                if self.0.get() {
                    Ok(())
                } else {
                    Err(MaintenanceCause::Invalid("guard no longer held".into()))
                }
            }

            fn verify_set<'g>(
                &'g self,
                reference: &ProgramSetRef,
            ) -> Result<super::VerifiedSetDescriptor<'g, Self>, MaintenanceCause> {
                fixture_verified(self, reference)
            }

            fn release(self) -> Result<(), super::InstallationReleaseFailure> {
                Ok(())
            }
        }

        let guard = ToggleGuard(std::cell::Cell::new(true));
        let reference = ProgramSetRef {
            identity: "set-a".into(),
            inventory_sha256: "a".repeat(64),
        };
        let vector = prepared_invocation("bin/hook", &["--audit"]);
        let view = GuardBoundDescriptor::from_prepared(
            &guard,
            reference.clone(),
            "serial_v1".into(),
            "route-v1".into(),
            vec![vector.clone()],
        )
        .expect("initial hold");
        guard.0.set(false);
        assert_eq!(
            view.compare(&reference, StoreFormat::SerialV1, "route-v1", &[vector]),
            Err(ComparisonFailure::Guard(MaintenanceCause::Invalid(
                "guard no longer held".into()
            )))
        );
    }

    #[derive(Clone, Copy)]
    enum PreconditionOperation {
        ExcludeAgain,
        Resume,
        Candidate,
        Activate,
        Return,
    }

    /// # Panics
    /// Panics if a maintenance conflict lacks the expected typed precondition.
    fn assert_conflict_precondition(error: &SelectionFailure, expected: MaintenancePrecondition) {
        assert_eq!(error.kind(), SelectionFailureKind::Conflict);
        assert!(matches!(
            error.maintenance_cause(),
            Some(MaintenanceCause::Conflict { precondition_kind, .. }) if *precondition_kind == expected
        ));
    }

    struct Fixture {
        home: PathBuf,
        state: PathBuf,
        selection: PathBuf,
    }

    impl Fixture {
        fn new() -> Self {
            let home = std::env::temp_dir().join(format!(
                "selection-document-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&home).expect("fixture home");
            fs::set_permissions(&home, fs::Permissions::from_mode(0o700))
                .expect("private fixture home");
            let state = home.join("state");
            fs::create_dir(&state).expect("registered store root");
            let selection = home.join("selections");
            fs::create_dir(&selection).expect("selection root");
            fs::set_permissions(&selection, fs::Permissions::from_mode(0o755))
                .expect("readable selection root");
            Self {
                home,
                state,
                selection,
            }
        }

        fn body(&self) -> SelectionBody {
            SelectionBody {
                version: 1,
                registry_identity: "alpha".into(),
                registered_root: self.state.clone(),
                selected_format: StoreFormat::SerialV1,
                selected_root: self.state.join("store"),
                program_set: ProgramSetRef {
                    identity: "set-a".into(),
                    inventory_sha256: "0".repeat(64),
                },
                revision: 1,
                admission: AdmissionState::Active,
            }
        }

        fn registry() -> crate::Registry {
            crate::registry::parse_registry(
                "namespace = 'org.superloop-tools.loophome.registry'\nversion = [1, 0, 0]\n[[loops]]\nname = 'alpha'\nuid = 41001\nlaunch = 'alpha/launch'\n",
            )
            .expect("validated fixture registry")
        }

        fn registration(&self) -> super::StoreRegistration {
            bind_registered_store(
                &Self::registry(),
                &self.home,
                "alpha",
                &self.state,
                File::open(&self.state).expect("held store root"),
            )
            .expect("bound registered store")
        }

        fn publish(&self, body: SelectionBody) {
            let bytes = encode_selection(body).expect("valid selection document");
            let path = self.selection.join(selection_filename("alpha"));
            fs::write(&path, bytes).expect("selection fixture write");
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644))
                .expect("readable selection fixture");
        }

        fn prepare_admission(&self) {
            fs::create_dir(self.state.join("store")).expect("selected store root");
            for role in ["lease", "publication"] {
                let path = self.selection.join(format!("alpha.selection.{role}.lock"));
                fs::write(&path, "").expect("stable lock file");
                fs::set_permissions(&path, fs::Permissions::from_mode(0o644))
                    .expect("readable lock file");
            }
            self.publish(self.body());
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _removed = fs::remove_dir_all(&self.home);
        }
    }

    fn body_at(path: &Path) -> SelectionBody {
        SelectionBody {
            version: 1,
            registry_identity: "alpha".into(),
            registered_root: path.to_path_buf(),
            selected_format: StoreFormat::SerialV1,
            selected_root: path.join("store"),
            program_set: ProgramSetRef {
                identity: "set-a".into(),
                inventory_sha256: "0".repeat(64),
            },
            revision: 1,
            admission: AdmissionState::Active,
        }
    }

    struct FixtureResolver;

    impl ProgramSetResolver for FixtureResolver {
        fn pin(&self, reference: &ProgramSetRef) -> Result<PinnedProgramSet, String> {
            let current = std::env::current_exe().map_err(|error| error.to_string())?;
            let program = File::open(current).map_err(|error| error.to_string())?;
            Ok(PinnedProgramSet::new(
                reference.clone(),
                vec![super::PinnedInvocation::new(
                    prepared_invocation("helper", &[]),
                    program,
                )],
            ))
        }
    }

    struct FixturePhase;

    impl SelectionPhase for FixturePhase {
        fn confirms_active(&self, _selection: &SelectionBody) -> Result<(), String> {
            Ok(())
        }
    }

    struct FixtureInstallation;

    fn fixture_verified<'g, G: InstallationMaintenanceGuard>(
        guard: &'g G,
        reference: &ProgramSetRef,
    ) -> Result<super::VerifiedSetDescriptor<'g, G>, MaintenanceCause> {
        super::VerifiedSetDescriptor::from_prepared(
            guard,
            reference.clone(),
            "serial_v1".into(),
            "route-v1".into(),
            vec![prepared_invocation("helper", &[])],
        )
    }

    impl InstallationMaintenanceGuard for FixtureInstallation {
        fn check_held(&self) -> Result<(), MaintenanceCause> {
            Ok(())
        }

        fn verify_set<'g>(
            &'g self,
            reference: &ProgramSetRef,
        ) -> Result<super::VerifiedSetDescriptor<'g, Self>, MaintenanceCause> {
            fixture_verified(self, reference)
        }

        fn release(self) -> Result<(), super::InstallationReleaseFailure> {
            Ok(())
        }
    }

    struct FixtureUnavailableSet;

    impl InstallationMaintenanceGuard for FixtureUnavailableSet {
        fn check_held(&self) -> Result<(), MaintenanceCause> {
            Ok(())
        }

        fn verify_set<'g>(
            &'g self,
            _reference: &ProgramSetRef,
        ) -> Result<super::VerifiedSetDescriptor<'g, Self>, MaintenanceCause> {
            Err(MaintenanceCause::SetUnavailable(
                "fixture set is unavailable".into(),
            ))
        }

        fn release(self) -> Result<(), super::InstallationReleaseFailure> {
            Ok(())
        }
    }

    struct FixtureLostGuard;

    impl InstallationMaintenanceGuard for FixtureLostGuard {
        fn check_held(&self) -> Result<(), MaintenanceCause> {
            Err(MaintenanceCause::Conflict {
                maintenance_record: None,
                published_maintenance_record: None,
                precondition_kind: MaintenancePrecondition::OwnerDefined,
                precondition: "fixture installation lock was released".into(),
                next_action: "reacquire installation maintenance and reverify".into(),
            })
        }

        fn verify_set<'g>(
            &'g self,
            reference: &ProgramSetRef,
        ) -> Result<super::VerifiedSetDescriptor<'g, Self>, MaintenanceCause> {
            fixture_verified(self, reference)
        }

        fn release(self) -> Result<(), super::InstallationReleaseFailure> {
            Ok(())
        }
    }

    struct FixtureReleaseFails {
        calls: Arc<AtomicUsize>,
    }

    impl InstallationMaintenanceGuard for FixtureReleaseFails {
        fn check_held(&self) -> Result<(), MaintenanceCause> {
            Ok(())
        }

        fn verify_set<'g>(
            &'g self,
            reference: &ProgramSetRef,
        ) -> Result<super::VerifiedSetDescriptor<'g, Self>, MaintenanceCause> {
            fixture_verified(self, reference)
        }

        fn release(self) -> Result<(), super::InstallationReleaseFailure> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Err(
                super::InstallationReleaseFailure::new(std::io::Error::from_raw_os_error(5))
                    .with_close_cause(std::io::Error::from_raw_os_error(9)),
            )
        }
    }

    struct FixtureConversion {
        permit: bool,
    }

    impl SelectionConversionAuthority for FixtureConversion {
        fn confirms(&self, _event: PublicationEvent<'_>) -> Result<(), MaintenanceCause> {
            if self.permit {
                Ok(())
            } else {
                Err(MaintenanceCause::Conflict {
                    maintenance_record: None,
                    published_maintenance_record: None,
                    precondition_kind: MaintenancePrecondition::OwnerDefined,
                    precondition: "fixture phase refuses".into(),
                    next_action: "resume recorded maintenance after completing the phase".into(),
                })
            }
        }
    }

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    enum ExpectedPublication {
        Exclude,
        NewAttempt,
        Candidate,
        Activate,
        Return,
        ReturnOriginal,
    }

    struct FixtureEventAuthority {
        expected: Vec<ExpectedPublication>,
        seen: std::cell::RefCell<Vec<ExpectedPublication>>,
    }

    impl FixtureEventAuthority {
        fn new(expected: Vec<ExpectedPublication>) -> Self {
            Self {
                expected,
                seen: std::cell::RefCell::new(Vec::new()),
            }
        }

        /// # Panics
        /// Panics if a fixture omitted or reordered a required authority event.
        fn assert_complete(&self) {
            assert_eq!(self.seen.borrow().as_slice(), self.expected.as_slice());
        }
    }

    impl SelectionConversionAuthority for FixtureEventAuthority {
        fn confirms(&self, event: PublicationEvent<'_>) -> Result<(), MaintenanceCause> {
            let (kind, valid) = match event {
                PublicationEvent::Exclude(body) => (
                    ExpectedPublication::Exclude,
                    matches!(&body.admission, AdmissionState::Excluded { .. }),
                ),
                PublicationEvent::NewAttempt {
                    predecessor,
                    excluded,
                } => (
                    ExpectedPublication::NewAttempt,
                    matches!(
                        (&predecessor.admission, &excluded.admission),
                        (
                            AdmissionState::Excluded {
                                maintenance_record: old,
                                saved: SavedServing::OriginalRoutes { .. },
                            },
                            AdmissionState::Excluded {
                                maintenance_record: new,
                                saved: SavedServing::OriginalRoutes { .. },
                            }
                        ) if old != new
                    ) && excluded.revision > predecessor.revision,
                ),
                PublicationEvent::Candidate {
                    excluded,
                    candidate,
                } => (
                    ExpectedPublication::Candidate,
                    matches!(&excluded.admission, AdmissionState::Excluded { .. })
                        && matches!(&candidate.admission, AdmissionState::Excluded { .. })
                        && candidate.revision > excluded.revision,
                ),
                PublicationEvent::Activate { excluded, active } => (
                    ExpectedPublication::Activate,
                    matches!(&excluded.admission, AdmissionState::Excluded { .. })
                        && matches!(&active.admission, AdmissionState::Active)
                        && active.revision > excluded.revision
                        && active.program_set == excluded.program_set
                        && active.selected_root == excluded.selected_root,
                ),
                PublicationEvent::Return { excluded, restored } => (
                    ExpectedPublication::Return,
                    matches!(
                        &excluded.admission,
                        AdmissionState::Excluded {
                            saved: SavedServing::PriorSelection { .. },
                            ..
                        }
                    ) && matches!(&restored.admission, AdmissionState::Active)
                        && restored.revision > excluded.revision,
                ),
                PublicationEvent::ReturnOriginal(excluded) => (
                    ExpectedPublication::ReturnOriginal,
                    matches!(
                        &excluded.admission,
                        AdmissionState::Excluded {
                            saved: SavedServing::OriginalRoutes { .. },
                            ..
                        }
                    ),
                ),
                PublicationEvent::Recover { .. } => return Err(fixture_event_refusal()),
            };
            let mut seen = self.seen.borrow_mut();
            if !valid || self.expected.get(seen.len()) != Some(&kind) {
                return Err(fixture_event_refusal());
            }
            seen.push(kind);
            Ok(())
        }
    }

    fn fixture_event_refusal() -> MaintenanceCause {
        MaintenanceCause::Conflict {
            maintenance_record: None,
            published_maintenance_record: None,
            precondition_kind: MaintenancePrecondition::OwnerDefined,
            precondition: "conversion authority receives the expected checked transition".into(),
            next_action: "reconcile the conversion record before publication".into(),
        }
    }

    struct FixtureNewAttemptAuthority {
        permit: bool,
    }

    impl SelectionConversionAuthority for FixtureNewAttemptAuthority {
        fn confirms(&self, event: PublicationEvent<'_>) -> Result<(), MaintenanceCause> {
            if self.permit
                && matches!(
                    event,
                    PublicationEvent::NewAttempt {
                        predecessor: SelectionBody {
                            admission: AdmissionState::Excluded { .. },
                            ..
                        },
                        excluded: SelectionBody {
                            admission: AdmissionState::Excluded { .. },
                            ..
                        },
                    }
                )
            {
                Ok(())
            } else {
                Err(MaintenanceCause::Conflict {
                    maintenance_record: None,
                    published_maintenance_record: None,
                    precondition_kind: MaintenancePrecondition::OwnerDefined,
                    precondition: "completed return and linked new record are verified".into(),
                    next_action: "complete return verification before beginning the new attempt"
                        .into(),
                })
            }
        }
    }

    fn original_routes() -> SavedServing {
        SavedServing::OriginalRoutes {
            inventory: ProgramSetRef {
                identity: "set-old".into(),
                inventory_sha256: "1".repeat(64),
            },
            routes: vec![SavedRoute {
                participant: "owner".into(),
                holder: "deployment".into(),
                registration: "entry".into(),
                binding_sha256: "2".repeat(64),
            }],
        }
    }

    fn target(body: &SelectionBody, revision: u64) -> SelectionTarget {
        SelectionTarget {
            selected_format: body.selected_format,
            selected_root: body.selected_root.clone(),
            program_set: body.program_set.clone(),
            revision,
        }
    }

    /// # Panics
    /// Panics if the fixture cannot publish and drain its initial exclusion.
    fn drained_candidate_fixture() -> (
        Fixture,
        SelectionRoot,
        StoreRegistration,
        ExclusiveSelectionLease,
        SelectionTarget,
    ) {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let prior = root
            .references(&registration, &FixtureInstallation)
            .expect("current selection")
            .current
            .expect("active selection");
        let published = root
            .publish_excluded(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit: true },
                ExclusionRequest {
                    expected: ExpectedSelection::Exact(Box::new(prior.clone())),
                    target: target(&prior.body, 2),
                    maintenance_record: "maintenance-2".into(),
                    saved: SavedServing::PriorSelection {
                        selection: Box::new(prior.clone()),
                    },
                },
            )
            .expect("durable initial exclusion");
        let exclusive = published
            .wait_exclusive(std::time::Duration::from_millis(20))
            .expect("drained admission");
        let mut candidate = target(&prior.body, 3);
        candidate.program_set.identity = "set-b".into();
        (fixture, root, registration, exclusive, candidate)
    }

    /// # Panics
    /// Panics if canonical bytes or their full domain-separated checksum drift.
    /// ´claim:loophome:selection-document-fixed-canonical-checksum´
    /// ´test:unit:selection-document-fixed-canonical-checksum´
    #[test]
    fn selection_document_fixed_canonical_checksum() {
        let body = body_at(Path::new("/fixture/state"));
        let canonical = concat!(
            "{\"admission\":{\"state\":\"active\"},",
            "\"program_set\":{\"identity\":\"set-a\",\"inventory_sha256\":\"",
            "0000000000000000000000000000000000000000000000000000000000000000",
            "\"},\"registered_root\":\"/fixture/state\",\"registry_identity\":\"alpha\",",
            "\"revision\":1,\"selected_format\":\"serial_v1\",",
            "\"selected_root\":\"/fixture/state/store\",\"version\":1}"
        );
        assert_eq!(
            body_bytes(&body).expect("canonical body"),
            canonical.as_bytes()
        );
        let encoded = encode_selection(body).expect("fixed selection");
        let decoded = decode_selection(&encoded, "alpha").expect("fixed checksum");
        assert_eq!(
            decoded.checksum,
            "080b27e9b75ed030068310485d470e035b0f797d6d857e6d26c8cb2a41cc7d33"
        );
    }

    /// # Panics
    /// Panics if malformed, duplicated or altered selection bytes are accepted.
    /// ´claim:loophome:selection-document-refuses-damaged-grammar-and-body´
    /// ´test:unit:selection-document-refuses-damaged-grammar-and-body´
    #[test]
    fn selection_document_refuses_damaged_grammar_and_body() {
        let encoded = encode_selection(body_at(Path::new("/fixture/state")))
            .expect("valid selection document");
        let source = String::from_utf8(encoded).expect("JSON UTF-8");
        let changed = source.replace("/fixture/state/store", "/fixture/state/other");
        assert_eq!(
            decode_selection(changed.as_bytes(), "alpha")
                .expect_err("changed body")
                .kind(),
            SelectionFailureKind::Invalid
        );
        let duplicate = source.replacen("\"checksum\":", "\"checksum\":\"x\",\"checksum\":", 1);
        assert!(decode_selection(duplicate.as_bytes(), "alpha").is_err());
        let unknown = source.replacen("\"version\":1", "\"version\":1,\"unknown\":true", 1);
        assert!(decode_selection(unknown.as_bytes(), "alpha").is_err());
    }

    /// # Panics
    /// Panics if a format's exact selected root is refused, or a deeper root or
    /// textual-prefix lookalike is accepted.
    /// ´claim:loophome:selection-document-requires-contained-representation´
    /// ´test:unit:selection-document-requires-contained-representation´
    #[test]
    fn selection_document_requires_contained_representation() {
        let mut body = body_at(Path::new("/fixture/state"));
        body.selected_root = PathBuf::from("/fixture/state/store");
        let encoded = encode_selection(body.clone()).expect("child representation");
        let decoded = decode_selection(&encoded, "alpha").expect("checked child representation");
        assert_eq!(
            decoded.body.selected_root,
            Path::new("/fixture/state/store")
        );
        body.selected_root = body.registered_root.clone();
        assert_eq!(
            encode_selection(body.clone())
                .expect_err("serial format cannot select the registered root")
                .kind(),
            SelectionFailureKind::Invalid
        );
        body.selected_format = StoreFormat::LegacyJournal;
        encode_selection(body.clone()).expect("legacy format selects registered root");
        body.selected_format = StoreFormat::SerialV1;
        body.selected_root = PathBuf::from("/fixture/state/store/deeper");
        assert_eq!(
            encode_selection(body.clone())
                .expect_err("deeper child is not a serving root")
                .kind(),
            SelectionFailureKind::Invalid
        );
        body.selected_root = PathBuf::from("/fixture/serial-state");
        assert_eq!(
            encode_selection(body)
                .expect_err("sibling representation")
                .kind(),
            SelectionFailureKind::Invalid
        );
        let mut lookalike = body_at(Path::new("/fixture/state"));
        lookalike.selected_root = PathBuf::from("/fixture/state-lookalike/store");
        assert_eq!(
            encode_selection(lookalike)
                .expect_err("textual-prefix sibling representation")
                .kind(),
            SelectionFailureKind::Invalid
        );
    }

    /// # Panics
    /// Panics if the public row and held root fail to bind the selected store.
    /// ´claim:loophome:selection-reader-binds-registry-and-root-identity´
    /// ´test:unit:selection-reader-binds-registry-and-root-identity´
    #[test]
    fn selection_reader_binds_registry_and_root_identity() {
        let fixture = Fixture::new();
        fixture.publish(fixture.body());
        let reader =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("held selection root");
        let registration = fixture.registration();
        assert_eq!(
            reader
                .read_unlocked(&registration)
                .expect("selection")
                .body
                .program_set
                .identity,
            "set-a"
        );
        let peer = fixture.home.join("peer");
        fs::create_dir(&peer).expect("peer root");
        let mut mismatched = fixture.body();
        mismatched.registered_root = peer.clone();
        mismatched.selected_root = peer.join("store");
        fixture.publish(mismatched);
        assert_eq!(
            reader
                .read_unlocked(&registration)
                .expect_err("document names another root")
                .kind(),
            SelectionFailureKind::Conflict
        );
        let error = bind_registered_store(
            &Fixture::registry(),
            &fixture.home,
            "alpha",
            &fixture.state,
            File::open(&peer).expect("held peer root"),
        )
        .expect_err("mismatched root identity");
        assert_eq!(error.kind(), SelectionFailureKind::Conflict);
        let error = bind_registered_store(
            &Fixture::registry(),
            &fixture.home,
            "beta",
            &fixture.state,
            File::open(&fixture.state).expect("held store root"),
        )
        .expect_err("missing registry row");
        assert_eq!(error.kind(), SelectionFailureKind::Conflict);
    }

    /// # Panics
    /// Panics if a missing, linked or unsafe selection is treated as usable.
    /// ´claim:loophome:selection-reader-refuses-missing-and-unsafe-record´
    /// ´test:unit:selection-reader-refuses-missing-and-unsafe-record´
    #[test]
    fn selection_reader_refuses_missing_and_unsafe_record() {
        let fixture = Fixture::new();
        let reader =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("held selection root");
        let registration = fixture.registration();
        assert_eq!(
            reader
                .read_unlocked(&registration)
                .expect_err("missing")
                .kind(),
            SelectionFailureKind::Missing
        );
        fixture.publish(fixture.body());
        let path = fixture.selection.join(selection_filename("alpha"));
        fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).expect("unsafe mode");
        assert_eq!(
            reader
                .read_unlocked(&registration)
                .expect_err("unsafe mode")
                .kind(),
            SelectionFailureKind::Invalid
        );
        fs::remove_file(&path).expect("remove record");
        std::os::unix::fs::symlink(&fixture.state, &path).expect("linked record");
        assert_eq!(
            reader
                .read_unlocked(&registration)
                .expect_err("linked")
                .kind(),
            SelectionFailureKind::Invalid
        );
    }

    /// # Panics
    /// Panics if a writable ancestor can supply the selection root.
    /// ´claim:loophome:selection-root-refuses-replaceable-ancestor´
    /// ´test:unit:selection-root-refuses-replaceable-ancestor´
    #[test]
    fn selection_root_refuses_replaceable_ancestor() {
        let fixture = Fixture::new();
        fs::set_permissions(&fixture.home, fs::Permissions::from_mode(0o777))
            .expect("replaceable ancestor");
        let error =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect_err("replaceable ancestor refused");
        assert!(error.to_string().contains("replaceable ancestor"));
    }

    /// # Panics
    /// Panics if changing the validated owner home does not move both default paths.
    /// ´claim:loophome:selection-root-tracks-owner-home´
    /// ´test:unit:selection-root-tracks-owner-home´
    #[test]
    fn selection_root_tracks_owner_home() {
        let first = Fixture::new();
        let second = Fixture::new();
        let first_root = selection_root_path(&first.home);
        let second_root = selection_root_path(&second.home);
        assert_ne!(first_root, second_root);
        assert_ne!(
            crate::registry_path(None, &first.home),
            crate::registry_path(None, &second.home)
        );
        for (home, root) in [(&first.home, &first_root), (&second.home, &second_root)] {
            assert_eq!(root, &home.join(".config/loops/program-selections.d"));
            assert_eq!(
                crate::registry_path(None, home),
                home.join(".config/loops/registry.toml")
            );
            fs::create_dir_all(root).expect("derived selection directory");
            fs::set_permissions(root, fs::Permissions::from_mode(0o755))
                .expect("readable selection directory");
            let held = SelectionRoot::open_bound(root, nix::unistd::Uid::effective().as_raw())
                .expect("held derived selection directory");
            assert_eq!(&held.path, root);
        }
    }

    /// # Panics
    /// Panics if a registry override relocates the selection directory or bypasses binding.
    /// ´claim:loophome:selection-root-ignores-registry-override´
    /// ´test:unit:selection-root-ignores-registry-override´
    #[test]
    fn selection_root_ignores_registry_override() {
        let fixture = Fixture::new();
        let root = selection_root_path(&fixture.home);
        let override_path = OsStr::new("/fixture/alternate-registry.toml");
        assert_ne!(
            crate::registry_path(Some(override_path), &fixture.home),
            crate::registry_path(None, &fixture.home)
        );
        assert_eq!(
            root,
            fixture.home.join(".config/loops/program-selections.d")
        );
        let selected_registry = crate::registry::parse_registry(
            "namespace = 'org.superloop-tools.loophome.registry'\nversion = [1, 0, 0]\n[[loops]]\nname = 'beta'\nuid = 41002\nlaunch = 'beta/launch'\n",
        )
        .expect("alternate registry");
        let error = bind_registered_store(
            &selected_registry,
            &fixture.home,
            "alpha",
            &fixture.state,
            File::open(&fixture.state).expect("held store root"),
        )
        .expect_err("override cannot supply a missing registration");
        assert_eq!(error.kind(), SelectionFailureKind::Conflict);
    }

    /// # Panics
    /// Panics if an ordinary read creates a missing owner-wide selection directory.
    /// ´claim:loophome:selection-root-missing-refuses-without-creation´
    /// ´test:unit:selection-root-missing-refuses-without-creation´
    #[test]
    fn selection_root_missing_refuses_without_creation() {
        let fixture = Fixture::new();
        let root = selection_root_path(&fixture.home);
        assert!(!root.exists());
        let error = SelectionRoot::open_bound(&root, nix::unistd::Uid::effective().as_raw())
            .expect_err("missing selection directory");
        assert_eq!(error.kind(), SelectionFailureKind::Missing);
        assert!(error.detail().contains(&root.display().to_string()));
        assert!(error.detail().contains("deployment owner"));
        assert!(!root.exists());
    }

    /// # Panics
    /// Panics if the retired per-loop selection-root setting remains accepted.
    /// ´claim:loophome:per-loop-selection-root-setting-is-unknown´
    /// ´test:unit:per-loop-selection-root-setting-is-unknown´
    #[test]
    fn per_loop_selection_root_setting_is_unknown() {
        let error = crate::workers_settings::validate_workers_settings(
            "program_selection_root = '/fixture/selections'\n",
            Path::new("/fixture/workers.toml"),
        )
        .expect_err("retired selection-root setting");
        assert!(error.to_string().contains("unknown-setting"));
        assert!(error.to_string().contains("program_selection_root"));
    }

    /// # Panics
    /// Panics if admitted work lacks a pinned root or lifetime lease.
    /// ´claim:loophome:selection-admission-pins-root-and-lease´
    /// ´test:unit:selection-admission-pins-root-and-lease´
    #[test]
    #[allow(unsafe_code)]
    fn selection_admission_pins_root_and_lease() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let admission = root
            .admit(&fixture.registration(), &FixtureResolver, &FixturePhase)
            .expect("admitted selection");
        assert_eq!(admission.selection().body.registry_identity, "alpha");
        assert_eq!(
            admission
                .selected_root()
                .metadata()
                .expect("held root")
                .ino(),
            fs::metadata(fixture.state.join("store"))
                .expect("named store")
                .ino()
        );
        let writer = File::open(fixture.selection.join("alpha.selection.lease.lock"))
            .expect("independent lease descriptor");
        // SAFETY: the live fixture descriptor is valid for this nonblocking lock probe.
        assert_eq!(
            unsafe { libc::flock(writer.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
            -1
        );
        drop(admission);
        // SAFETY: the same live fixture descriptor is valid after the reader exits.
        assert_eq!(
            unsafe { libc::flock(writer.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
            0
        );
    }

    /// # Panics
    /// Panics if a symlink can escape the held registered root despite a contained path.
    /// ´claim:loophome:selection-admission-refuses-contained-symlink-escape´
    /// ´test:unit:selection-admission-refuses-contained-symlink-escape´
    #[test]
    fn selection_admission_refuses_contained_symlink_escape() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let peer = fixture.home.join("peer");
        fs::create_dir(&peer).expect("peer root");
        fs::remove_dir(fixture.state.join("store")).expect("replace selected root");
        std::os::unix::fs::symlink(&peer, fixture.state.join("store"))
            .expect("linked selected root");
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let error = root
            .admit(&fixture.registration(), &FixtureResolver, &FixturePhase)
            .expect_err("linked selected root");
        assert_eq!(error.kind(), SelectionFailureKind::Invalid);
        assert!(error.detail().contains("beneath registered root"));
    }

    /// # Panics
    /// Panics if a direct call or a different set is accepted as an admission.
    /// ´claim:loophome:selection-admission-requires-context-and-bound-set´
    /// ´test:unit:selection-admission-requires-context-and-bound-set´
    #[test]
    fn selection_admission_requires_context_and_bound_set() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let reference = fixture.body().program_set;
        let error = AdmittedSelection::require_context(None, &registration, &reference)
            .expect_err("direct invocation");
        assert_eq!(error.kind(), SelectionFailureKind::MissingContext);
        assert!(error.detail().contains("registered entry"));
        let admission = root
            .admit(&registration, &FixtureResolver, &FixturePhase)
            .expect("admitted selection");
        let mut other = reference.clone();
        other.identity = "different-set".into();
        assert_eq!(
            AdmittedSelection::require_context(Some(&admission), &registration, &other)
                .expect_err("different set")
                .kind(),
            SelectionFailureKind::Conflict
        );
        AdmittedSelection::require_context(Some(&admission), &registration, &reference)
            .expect("matching admission");
    }

    /// # Panics
    /// Panics if a repeated executable path selects a different fixed argument vector.
    /// ´claim:loophome:pinned-child-keeps-complete-invocation´
    /// ´test:unit:selection-pinned-child-keeps-complete-invocation´
    #[test]
    fn selection_pinned_child_keeps_complete_invocation() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let mut admission = root
            .admit(&fixture.registration(), &FixtureResolver, &FixturePhase)
            .expect("admitted selection");
        let executable = std::env::current_exe().expect("fixture executable");
        admission.programs = PinnedProgramSet::new(
            admission.selection.body.program_set.clone(),
            vec![
                super::PinnedInvocation::new(
                    prepared_invocation("bin/hook", &["--audit"]),
                    File::open(&executable).expect("audit executable"),
                ),
                super::PinnedInvocation::new(
                    prepared_invocation("bin/hook", &["--enforce"]),
                    File::open(&executable).expect("enforce executable"),
                ),
            ],
        );
        let missing = admission
            .admit_descendant(&prepared_invocation("bin/hook", &["--other"]))
            .expect_err("unlisted vector");
        assert_eq!(missing.kind(), SelectionFailureKind::Conflict);
        let handoff = admission
            .admit_descendant(&prepared_invocation("bin/hook", &["--enforce"]))
            .expect("complete selected vector");
        assert_eq!(
            handoff.invocation(),
            &prepared_invocation("bin/hook", &["--enforce"])
        );
    }

    /// # Panics
    /// Panics if an unrelated exec inherits a lease or the explicit handoff loses it.
    /// ´claim:loophome:selection-descendant-lease-requires-explicit-handoff´
    /// ´test:unit:selection-descendant-lease-requires-explicit-handoff´
    #[test]
    #[allow(unsafe_code)]
    fn selection_descendant_lease_requires_explicit_handoff() {
        if std::env::var_os("SUPERLOOP_SELECTION_HANDOFF_CHILD").is_none() {
            let output = Command::new(std::env::current_exe().expect("test image"))
                .args([
                    "--exact",
                    "program_selection::tests::selection_descendant_lease_requires_explicit_handoff",
                    "--nocapture",
                ])
                .env("SUPERLOOP_SELECTION_HANDOFF_CHILD", "1")
                .output()
                .expect("isolated handoff witness");
            assert!(
                output.status.success(),
                "isolated handoff witness: {output:?}"
            );
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("running 1 test"),
                "isolated handoff witness selected no test: {output:?}"
            );
            return;
        }
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let admission = root
            .admit(&fixture.registration(), &FixtureResolver, &FixturePhase)
            .expect("admitted selection");
        let flags = nix::fcntl::fcntl(admission.lease.as_fd(), nix::fcntl::FcntlArg::F_GETFD)
            .expect("parent lease flags");
        assert_ne!(flags & libc::FD_CLOEXEC, 0);
        let handoff = admission
            .admit_descendant(&prepared_invocation("helper", &[]))
            .expect("selected child");
        assert_eq!(handoff.invocation(), &prepared_invocation("helper", &[]));
        let lease = handoff.descriptor_numbers()[0];
        let fd_path = format!("/proc/self/fd/{lease}");
        let unrelated = Command::new("/usr/bin/readlink")
            .arg(&fd_path)
            .output()
            .expect("unrelated child");
        assert!(
            !String::from_utf8_lossy(&unrelated.stdout).contains("alpha.selection.lease.lock"),
            "unrelated exec must not inherit the lease"
        );
        let mut child = Command::new("/usr/bin/readlink");
        child.arg(&fd_path);
        handoff.configure(&mut child).expect("explicit child frame");
        let output = child.output().expect("admitted child");
        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("alpha.selection.lease.lock"));
        drop(child);
        drop(admission);
        let writer = File::open(fixture.selection.join("alpha.selection.lease.lock"))
            .expect("independent lease descriptor");
        // SAFETY: the live fixture descriptor is valid for this nonblocking lock probe.
        assert_eq!(
            unsafe { libc::flock(writer.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
            -1
        );
        drop(handoff);
        // SAFETY: the same fixture descriptor is valid after the handoff exits.
        assert_eq!(
            unsafe { libc::flock(writer.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
            0
        );
    }

    /// # Panics
    /// Panics if initial exclusion guesses a prior selection or omits a saved set reference.
    /// ´claim:loophome:selection-initial-exclusion-records-absence´
    /// ´test:unit:selection-initial-exclusion-records-absence-and-saved-routes´
    #[test]
    fn selection_initial_exclusion_records_absence_and_saved_routes() {
        let fixture = Fixture::new();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let before = root
            .references(&registration, &FixtureInstallation)
            .expect("explicit prior absence");
        assert!(before.current.is_none());
        assert_eq!(before.retained_sets.len(), 0);
        let published = root
            .publish_excluded(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit: true },
                ExclusionRequest {
                    expected: ExpectedSelection::Absent,
                    target: target(&fixture.body(), 1),
                    maintenance_record: "maintenance-1".into(),
                    saved: original_routes(),
                },
            )
            .expect("first excluded selection");
        assert!(published.observed_before().is_none());
        assert!(published.prior_refusal().is_none());
        assert!(matches!(
            published.selection().body.admission,
            AdmissionState::Excluded {
                saved: SavedServing::OriginalRoutes { .. },
                ..
            }
        ));
        let references = root
            .references(&registration, &FixtureInstallation)
            .expect("checked references");
        assert_eq!(references.retained_sets.len(), 2);
        assert_eq!(references.retained_sets[0].identity, "set-a");
        assert_eq!(references.retained_sets[1].identity, "set-old");
        assert!(
            fixture
                .selection
                .join("alpha.selection.lease.lock")
                .exists()
        );
        assert!(
            fixture
                .selection
                .join("alpha.selection.publication.lock")
                .exists()
        );
        let exclusive = published
            .wait_exclusive(std::time::Duration::from_millis(20))
            .expect("exclusive lease");
        assert!(
            root.publish_return(
                &registration,
                &FixtureInstallation,
                &FixtureConversion { permit: true },
                &exclusive,
                "maintenance-1",
                2,
            )
            .expect("verified original-route return")
            .is_none()
        );
        drop(exclusive);
        assert_eq!(
            root.admit(&registration, &FixtureResolver, &FixturePhase)
                .expect_err("new dispatch stays excluded")
                .kind(),
            SelectionFailureKind::Excluded
        );
    }

    /// # Panics
    /// Panics if a completed no-prior return cannot begin a distinct guarded
    /// attempt, or if an unverified return replaces its durable exclusion.
    /// ´claim:loophome:selection-new-attempt-after-original-return´
    /// ´test:unit:selection-new-attempt-after-original-return´
    #[test]
    fn selection_new_attempt_after_original_return() {
        let fixture = Fixture::new();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let first = root
            .publish_excluded(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit: true },
                ExclusionRequest {
                    expected: ExpectedSelection::Absent,
                    target: target(&fixture.body(), 1),
                    maintenance_record: "maintenance-1".into(),
                    saved: original_routes(),
                },
            )
            .expect("first exclusion");
        let predecessor = first.selection().clone();
        let exclusive = first
            .wait_exclusive(std::time::Duration::from_millis(20))
            .expect("drained first attempt");
        assert!(
            root.publish_return(
                &registration,
                &FixtureInstallation,
                &FixtureConversion { permit: true },
                &exclusive,
                "maintenance-1",
                2,
            )
            .expect("verified original return")
            .is_none()
        );
        exclusive
            .release()
            .expect("completed return releases its lease");
        let exclusive = root
            .wait_exclusive_lease(&registration, std::time::Duration::from_millis(20))
            .expect("new attempt independently drains its lifetime lease");
        let request = || NewAttemptRequest {
            expected_predecessor: predecessor.clone(),
            target: target(&predecessor.body, 2),
            maintenance_record: "maintenance-2".into(),
            saved: original_routes(),
        };
        let refused = root
            .publish_new_attempt_excluded(
                &registration,
                &FixtureInstallation,
                &FixtureNewAttemptAuthority { permit: false },
                &exclusive,
                request(),
            )
            .expect_err("unverified prior return and new record");
        assert_conflict_precondition(&refused, MaintenancePrecondition::OwnerDefined);
        assert_eq!(
            root.read_unlocked(&registration).expect("unchanged"),
            predecessor
        );
        let authority = FixtureEventAuthority::new(vec![ExpectedPublication::NewAttempt]);
        let next = root
            .publish_new_attempt_excluded(
                &registration,
                &FixtureInstallation,
                &authority,
                &exclusive,
                request(),
            )
            .expect("new excluded attempt");
        authority.assert_complete();
        assert_eq!(next.body.revision, 2);
        assert!(matches!(
            next.body.admission,
            AdmissionState::Excluded {
                ref maintenance_record,
                saved: SavedServing::OriginalRoutes { .. }
            } if maintenance_record == "maintenance-2"
        ));
        let stale = root
            .publish_new_attempt_excluded(
                &registration,
                &FixtureInstallation,
                &FixtureNewAttemptAuthority { permit: true },
                &exclusive,
                request(),
            )
            .expect_err("replayed predecessor cannot overwrite next exclusion");
        assert_conflict_precondition(&stale, MaintenancePrecondition::SavedPredecessor);
        assert_eq!(
            root.read_unlocked(&registration).expect("still excluded"),
            next
        );
    }

    /// # Panics
    /// Panics if exclusion, candidate or activation bypasses its supplied
    /// conversion authority or sends a different transition to it.
    /// ´claim:loophome:selection-conversion-authority-transition-sequence´
    /// ´test:unit:selection-conversion-authority-checks-exclusion-candidate-active´
    #[test]
    fn selection_conversion_authority_checks_exclusion_candidate_active() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let prior = root
            .read_unlocked(&registration)
            .expect("prior active selection");
        let exclusion = || ExclusionRequest {
            expected: ExpectedSelection::Exact(Box::new(prior.clone())),
            target: target(&prior.body, 2),
            maintenance_record: "maintenance-2".into(),
            saved: SavedServing::PriorSelection {
                selection: Box::new(prior.clone()),
            },
        };
        let wrong = FixtureEventAuthority::new(vec![ExpectedPublication::Activate]);
        let refused = root
            .publish_excluded(&registration, FixtureInstallation, &wrong, exclusion())
            .expect_err("wrong conversion event must refuse before publication");
        assert_conflict_precondition(&refused, MaintenancePrecondition::OwnerDefined);
        assert_eq!(root.read_unlocked(&registration).expect("unchanged"), prior);

        let authority = FixtureEventAuthority::new(vec![
            ExpectedPublication::Exclude,
            ExpectedPublication::Candidate,
            ExpectedPublication::Activate,
        ]);
        let published = root
            .publish_excluded(&registration, FixtureInstallation, &authority, exclusion())
            .expect("recorded exclusion");
        assert_eq!(published.selection().body.revision, 2);
        let exclusive = published
            .wait_exclusive(std::time::Duration::from_millis(20))
            .expect("drained admission");
        let mut candidate = target(&prior.body, 3);
        candidate.program_set.identity = "set-b".into();
        let excluded_candidate = root
            .publish_candidate_excluded(
                &registration,
                &FixtureInstallation,
                &authority,
                &exclusive,
                "maintenance-2",
                candidate.clone(),
            )
            .expect("recorded candidate");
        assert_eq!(excluded_candidate.body.program_set.identity, "set-b");
        let active = root
            .publish_active(
                &registration,
                &FixtureInstallation,
                &authority,
                &exclusive,
                "maintenance-2",
                SelectionTarget {
                    revision: 4,
                    ..candidate
                },
            )
            .expect("completed conversion activation");
        assert!(matches!(active.body.admission, AdmissionState::Active));
        authority.assert_complete();
    }

    /// # Panics
    /// Panics if a return to a saved stable selection or the original routes
    /// omits the corresponding conversion-authority event.
    /// ´claim:loophome:selection-conversion-authority-saved-return´
    /// ´test:unit:selection-conversion-authority-checks-saved-return´
    #[test]
    fn selection_conversion_authority_checks_saved_return() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let prior = root
            .read_unlocked(&registration)
            .expect("prior active selection");
        let authority = FixtureEventAuthority::new(vec![
            ExpectedPublication::Exclude,
            ExpectedPublication::Return,
        ]);
        let published = root
            .publish_excluded(
                &registration,
                FixtureInstallation,
                &authority,
                ExclusionRequest {
                    expected: ExpectedSelection::Exact(Box::new(prior.clone())),
                    target: target(&prior.body, 2),
                    maintenance_record: "maintenance-2".into(),
                    saved: SavedServing::PriorSelection {
                        selection: Box::new(prior.clone()),
                    },
                },
            )
            .expect("recorded exclusion");
        let exclusive = published
            .wait_exclusive(std::time::Duration::from_millis(20))
            .expect("drained admission");
        let restored = root
            .publish_return(
                &registration,
                &FixtureInstallation,
                &authority,
                &exclusive,
                "maintenance-2",
                3,
            )
            .expect("recorded stable return")
            .expect("saved selection restored");
        assert_eq!(restored.body.program_set, prior.body.program_set);
        authority.assert_complete();

        let first = Fixture::new();
        let first_root =
            SelectionRoot::open_bound(&first.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let first_registration = first.registration();
        let first_authority = FixtureEventAuthority::new(vec![
            ExpectedPublication::Exclude,
            ExpectedPublication::ReturnOriginal,
        ]);
        let first_published = first_root
            .publish_excluded(
                &first_registration,
                FixtureInstallation,
                &first_authority,
                ExclusionRequest {
                    expected: ExpectedSelection::Absent,
                    target: target(&first.body(), 1),
                    maintenance_record: "maintenance-1".into(),
                    saved: original_routes(),
                },
            )
            .expect("recorded first exclusion");
        let old_exclusion = first_published.selection().clone();
        let first_exclusive = first_published
            .wait_exclusive(std::time::Duration::from_millis(20))
            .expect("drained first admission");
        assert!(
            first_root
                .publish_return(
                    &first_registration,
                    &FixtureInstallation,
                    &first_authority,
                    &first_exclusive,
                    "maintenance-1",
                    2,
                )
                .expect("recorded original-route return")
                .is_none()
        );
        assert_eq!(
            first_root
                .read_unlocked(&first_registration)
                .expect("durable exclusion"),
            old_exclusion
        );
        first_authority.assert_complete();
    }

    /// # Panics
    /// Panics if initial exclusion changes a live selection's serving tuple,
    /// treats a stale revision as damaged deployment, or rejects an unchanged tuple.
    /// ´claim:loophome:selection-initial-exclusion-preserves-serving-tuple´
    /// ´test:unit:selection-initial-exclusion-preserves-serving-tuple´
    #[test]
    fn selection_initial_exclusion_preserves_serving_tuple() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let prior = root.read_unlocked(&registration).expect("active selection");
        let unchanged = target(&prior.body, 2);
        let changed_set = SelectionTarget {
            program_set: ProgramSetRef {
                identity: "set-b".into(),
                ..unchanged.program_set.clone()
            },
            ..unchanged.clone()
        };
        let changed_root = SelectionTarget {
            selected_root: fixture.state.join("different"),
            ..unchanged.clone()
        };
        let changed_format = SelectionTarget {
            selected_format: StoreFormat::LegacyJournal,
            ..unchanged.clone()
        };
        for (name, candidate) in [
            ("set", changed_set),
            ("root", changed_root),
            ("format", changed_format),
            (
                "revision",
                SelectionTarget {
                    revision: prior.body.revision,
                    ..unchanged.clone()
                },
            ),
        ] {
            let error = root
                .publish_excluded(
                    &registration,
                    FixtureInstallation,
                    &FixtureConversion { permit: true },
                    ExclusionRequest {
                        expected: ExpectedSelection::Exact(Box::new(prior.clone())),
                        target: candidate,
                        maintenance_record: "maintenance-2".into(),
                        saved: SavedServing::PriorSelection {
                            selection: Box::new(prior.clone()),
                        },
                    },
                )
                .expect_err("initial exclusion cannot change serving selection");
            assert_eq!(error.kind(), SelectionFailureKind::Conflict, "{name}");
            assert_eq!(error.store(), "alpha");
            assert!(matches!(
                error.maintenance_cause(),
                Some(MaintenanceCause::Conflict { maintenance_record: Some(record), .. })
                    if record == "maintenance-2"
            ));
            let expected = if name == "revision" {
                MaintenancePrecondition::RevisionAdvance
            } else {
                MaintenancePrecondition::InitialExclusionTuple
            };
            assert!(matches!(
                error.maintenance_cause(),
                Some(MaintenanceCause::Conflict { precondition_kind, .. })
                    if *precondition_kind == expected
            ));
            assert_eq!(
                root.read_unlocked(&registration)
                    .expect("unchanged selection"),
                prior
            );
        }
        let published = root
            .publish_excluded(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit: true },
                ExclusionRequest {
                    expected: ExpectedSelection::Exact(Box::new(prior.clone())),
                    target: unchanged,
                    maintenance_record: "maintenance-2".into(),
                    saved: SavedServing::PriorSelection {
                        selection: Box::new(prior.clone()),
                    },
                },
            )
            .expect("unchanged tuple may close admission");
        assert_eq!(
            published.selection().body.selected_format,
            prior.body.selected_format
        );
        assert_eq!(
            published.selection().body.selected_root,
            prior.body.selected_root
        );
        assert_eq!(
            published.selection().body.program_set,
            prior.body.program_set
        );
    }

    /// # Panics
    /// Panics if a confirmed absent selection and publication lock imply a retained set.
    /// ´claim:loophome:selection-references-confirm-absent-pair´
    /// ´test:unit:selection-references-confirm-absent-pair´
    #[test]
    fn selection_references_confirm_absent_pair() {
        let fixture = Fixture::new();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let references = root
            .references(&fixture.registration(), &FixtureInstallation)
            .expect("confirmed absent pair");
        assert!(references.current.is_none());
        assert_eq!(references.retained_sets.len(), 0);
    }

    /// # Panics
    /// Panics if an unsafe publication lock is mistaken for confirmed absence.
    /// ´claim:loophome:selection-references-refuse-unsafe-lock-without-document´
    /// ´test:unit:selection-references-refuse-unsafe-lock-without-document´
    #[test]
    fn selection_references_refuse_unsafe_lock_without_document() {
        let fixture = Fixture::new();
        let lock = fixture.selection.join("alpha.selection.publication.lock");
        fs::write(&lock, "").expect("fixture lock");
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o600))
            .expect("unsafe fixture lock mode");
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let error = root
            .references(&fixture.registration(), &FixtureInstallation)
            .expect_err("unsafe lock cannot mean absent references");
        assert_eq!(error.kind(), SelectionFailureKind::Invalid);
    }

    /// # Panics
    /// Panics if one contended publication attempt waits or claims a selection.
    /// ´claim:loophome:selection-observation-publication-busy´
    /// ´test:unit:selection-observation-publication-busy´
    #[test]
    fn selection_observation_publication_busy() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let holder = File::open(fixture.selection.join("alpha.selection.publication.lock"))
            .expect("independent publication descriptor");
        lock_exclusive(&holder, true).expect("hold publication exclusively");
        LOCK_CALLS.with(|calls| calls.borrow_mut().clear());
        let observed = root
            .observe_selection_nonblocking(&fixture.registration())
            .expect("contention is an observation");
        assert!(matches!(
            observed,
            SelectionObservation::Unavailable(SelectionUnavailableReason::PublicationBusy)
        ));
        assert_eq!(
            LOCK_CALLS.with(|calls| calls.borrow().clone()),
            vec![libc::LOCK_SH | libc::LOCK_NB]
        );
        unlock(&holder).expect("release holder");
        assert!(matches!(
            root.observe_selection_nonblocking(&fixture.registration())
                .expect("observe after publication"),
            SelectionObservation::Present(_)
        ));
    }

    /// # Panics
    /// Panics if either form of checked absence claims a present selection.
    /// ´claim:loophome:selection-observation-confirmed-absence´
    /// ´test:unit:selection-observation-confirmed-absence´
    #[test]
    fn selection_observation_confirmed_absence() {
        let fixture = Fixture::new();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        assert!(matches!(
            root.observe_selection_nonblocking(&fixture.registration())
                .expect("absent lock and document"),
            SelectionObservation::ConfirmedAbsent
        ));
        fixture.prepare_admission();
        fs::remove_file(fixture.selection.join(selection_filename("alpha")))
            .expect("remove selection document");
        assert!(matches!(
            root.observe_selection_nonblocking(&fixture.registration())
                .expect("absent document under publication lock"),
            SelectionObservation::ConfirmedAbsent
        ));
    }

    /// # Panics
    /// Panics if a present selection with no publication lock is treated as absent.
    /// ´claim:loophome:selection-observation-missing-lock-with-document´
    /// ´test:unit:selection-observation-missing-lock-with-document´
    #[test]
    fn selection_observation_missing_lock_with_document() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        fs::remove_file(fixture.selection.join("alpha.selection.publication.lock"))
            .expect("remove publication lock but keep selection document");
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let error = root
            .observe_selection_nonblocking(&fixture.registration())
            .expect_err("present selection without publication lock must refuse");
        assert_eq!(error.kind(), SelectionFailureKind::Missing);
    }

    /// # Panics
    /// Panics if a checked active selection is not returned with its binding.
    /// ´claim:loophome:selection-observation-present´
    /// ´test:unit:selection-observation-present´
    #[test]
    fn selection_observation_present() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let observed = root
            .observe_selection_nonblocking(&fixture.registration())
            .expect("checked selection");
        let SelectionObservation::Present(selection) = observed else {
            panic!("expected a present selection");
        };
        assert_eq!(selection.body, fixture.body());
    }

    /// # Panics
    /// Panics if unsafe custody or a damaged document is reported as unavailable or absent.
    /// ´claim:loophome:selection-observation-refuses-unsafe-or-damaged´
    /// ´test:unit:selection-observation-refuses-unsafe-or-damaged´
    #[test]
    fn selection_observation_refuses_unsafe_or_damaged() {
        let fixture = Fixture::new();
        let lock = fixture.selection.join("alpha.selection.publication.lock");
        fs::write(&lock, "").expect("fixture lock");
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o600))
            .expect("unsafe fixture lock mode");
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let error = root
            .observe_selection_nonblocking(&fixture.registration())
            .expect_err("unsafe lock is a refusal");
        assert_eq!(error.kind(), SelectionFailureKind::Invalid);
        fixture.prepare_admission();
        fs::write(
            fixture.selection.join(selection_filename("alpha")),
            b"damaged",
        )
        .expect("damage selection document");
        let error = root
            .observe_selection_nonblocking(&fixture.registration())
            .expect_err("damaged document is a refusal");
        assert_eq!(error.kind(), SelectionFailureKind::Invalid);
    }

    /// # Panics
    /// Panics if an unconfirmed publication unlock yields a successful observation.
    /// ´claim:loophome:selection-observation-release-failure´
    /// ´test:unit:selection-observation-release-failure´
    #[test]
    fn selection_observation_release_failure() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        FAIL_NEXT_UNLOCK.with(|fault| fault.set(true));
        let error = root
            .observe_selection_nonblocking(&fixture.registration())
            .expect_err("failed release cannot claim a checked selection");
        assert_eq!(error.kind(), SelectionFailureKind::ReleaseFailed);
        assert_eq!(error.release_failures().len(), 1);
        assert_eq!(
            error.release_failures()[0].role(),
            SelectionLockRole::PublicationShared
        );
        assert!(error.primary_failure().is_none());
    }

    /// # Panics
    /// Panics if a lost installation guard hides its reason in maintenance output.
    /// ´claim:loophome:selection-maintenance-refusals-retain-safe-reasons´
    /// ´test:unit:selection-maintenance-refusals-retain-safe-reasons´
    #[test]
    fn selection_maintenance_refusals_retain_safe_reasons() {
        let fixture = Fixture::new();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let error = root
            .publish_excluded(
                &fixture.registration(),
                FixtureLostGuard,
                &FixtureConversion { permit: true },
                ExclusionRequest {
                    expected: ExpectedSelection::Absent,
                    target: target(&fixture.body(), 1),
                    maintenance_record: "maintenance-1".into(),
                    saved: original_routes(),
                },
            )
            .expect_err("guard lost");
        assert_eq!(error.kind(), SelectionFailureKind::Conflict);
        assert!(
            error
                .detail()
                .contains("fixture installation lock was released")
        );
        assert!(
            error
                .detail()
                .contains("next=reacquire installation maintenance and reverify")
        );
        assert!(error.detail().contains("maintenance=maintenance-1"));
        assert_eq!(error.store(), "alpha");
        assert_eq!(
            error.maintenance_cause(),
            Some(&MaintenanceCause::Conflict {
                maintenance_record: Some("maintenance-1".into()),
                published_maintenance_record: None,
                precondition_kind: MaintenancePrecondition::OwnerDefined,
                precondition: "fixture installation lock was released".into(),
                next_action: "reacquire installation maintenance and reverify".into(),
            })
        );
        assert!(
            root.read_optional(&fixture.registration())
                .expect("no publication")
                .is_none()
        );
    }

    /// # Panics
    /// Panics if a typed maintenance cause loses its distinct refusal class or safe detail.
    /// ´claim:loophome:selection-maintenance-causes-keep-classes´
    /// ´test:unit:selection-maintenance-causes-keep-classes´
    #[test]
    fn selection_maintenance_causes_keep_classes() {
        for (cause, expected) in [
            (
                MaintenanceCause::Invalid("unsafe retained root".into()),
                SelectionFailureKind::Invalid,
            ),
            (
                MaintenanceCause::SetUnavailable("byte check failed".into()),
                SelectionFailureKind::SetUnavailable,
            ),
            (
                MaintenanceCause::LeaseTimeout("reader did not drain".into()),
                SelectionFailureKind::LeaseTimeout,
            ),
        ] {
            let refusal = maintenance_failure("alpha", "maintenance check", None, cause.clone());
            assert_eq!(refusal.kind(), expected);
            assert!(refusal.detail().contains("maintenance check"));
            assert_eq!(refusal.maintenance_cause(), Some(&cause));
        }
    }

    /// # Panics
    /// Panics if a refused pre-publication phase writes a selection or a dropped
    /// maintenance handle reopens admission after publication.
    /// ´claim:loophome:selection-exclusion-survives-interruption´
    /// ´test:unit:selection-exclusion-survives-interruption-boundaries´
    #[test]
    fn selection_exclusion_survives_interruption_boundaries() {
        let fixture = Fixture::new();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let call = |permit| {
            root.publish_excluded(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit },
                ExclusionRequest {
                    expected: ExpectedSelection::Absent,
                    target: target(&fixture.body(), 1),
                    maintenance_record: "maintenance-1".into(),
                    saved: original_routes(),
                },
            )
        };
        let error = call(false).expect_err("phase refused before publication");
        assert_eq!(error.kind(), SelectionFailureKind::Conflict);
        assert!(error.detail().contains("maintenance=maintenance-1"));
        assert!(!fixture.selection.join(selection_filename("alpha")).exists());
        let (temporary, _) = root
            .prepare_selection_temporary(&fixture.body())
            .expect("synced temporary before interrupted rename");
        assert!(fixture.selection.join(&temporary).exists());
        assert!(!fixture.selection.join(selection_filename("alpha")).exists());
        let published = call(true).expect("durable excluded publication");
        drop(published);
        let rerun = call(true).expect_err("repeated first publication names exclusion");
        assert_eq!(rerun.kind(), SelectionFailureKind::Conflict);
        assert!(rerun.detail().contains("maintenance-1"));
        assert!(rerun.detail().contains("resume_excluded"));
        let recovered = root
            .resume_excluded(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit: true },
                "maintenance-1",
            )
            .expect("excluded admission survives dropped publisher");
        assert!(matches!(
            recovered.selection().body.admission,
            AdmissionState::Excluded { .. }
        ));
        assert_eq!(
            root.admit(&registration, &FixtureResolver, &FixturePhase)
                .expect_err("ordinary admission remains excluded")
                .kind(),
            SelectionFailureKind::Excluded
        );
    }

    use PreconditionOperation::{Activate, Candidate, ExcludeAgain, Resume, Return};
    type PreconditionCase = (
        &'static str,
        PreconditionOperation,
        bool,
        bool,
        MaintenancePrecondition,
        bool,
    );
    const PRECONDITION_CASES: &[PreconditionCase] = &[
        (
            "published exclusion",
            ExcludeAgain,
            false,
            false,
            MaintenancePrecondition::PublishedExclusion,
            true,
        ),
        (
            "resume active",
            Resume,
            true,
            false,
            MaintenancePrecondition::ExcludedAdmission,
            false,
        ),
        (
            "resume other record",
            Resume,
            false,
            true,
            MaintenancePrecondition::MaintenanceRecord,
            true,
        ),
        (
            "candidate active",
            Candidate,
            true,
            false,
            MaintenancePrecondition::ExcludedAdmission,
            false,
        ),
        (
            "candidate other record",
            Candidate,
            false,
            true,
            MaintenancePrecondition::MaintenanceRecord,
            true,
        ),
        (
            "candidate revision",
            Candidate,
            false,
            false,
            MaintenancePrecondition::RevisionAdvance,
            false,
        ),
        (
            "activate active",
            Activate,
            true,
            false,
            MaintenancePrecondition::ExcludedAdmission,
            false,
        ),
        (
            "activate other record",
            Activate,
            false,
            true,
            MaintenancePrecondition::MaintenanceRecord,
            true,
        ),
        (
            "activate revision",
            Activate,
            false,
            false,
            MaintenancePrecondition::RevisionAdvance,
            false,
        ),
        (
            "return active",
            Return,
            true,
            false,
            MaintenancePrecondition::ExcludedAdmission,
            false,
        ),
        (
            "return other record",
            Return,
            false,
            true,
            MaintenancePrecondition::MaintenanceRecord,
            true,
        ),
        (
            "return revision",
            Return,
            false,
            false,
            MaintenancePrecondition::RevisionAdvance,
            false,
        ),
    ];

    /// # Panics
    /// Panics if a maintenance transition reports another precondition or loses
    /// the requested or published maintenance identity.
    /// ´claim:loophome:selection-maintenance-preconditions-typed´
    /// ´test:unit:selection-maintenance-preconditions-are-typed-at-each-transition´
    #[test]
    fn selection_maintenance_preconditions_are_typed_at_each_transition() {
        for (name, operation, active, other_record, expected, published_record) in
            PRECONDITION_CASES.iter().copied()
        {
            assert_precondition_case(
                name,
                operation,
                active,
                other_record,
                expected,
                published_record,
            );
        }
    }

    /// # Panics
    /// Panics if the named transition's typed refusal differs from the table.
    fn assert_precondition_case(
        name: &str,
        operation: PreconditionOperation,
        active: bool,
        other_record: bool,
        expected: MaintenancePrecondition,
        published_record: bool,
    ) {
        let (fixture, root, registration, exclusive, candidate) = drained_candidate_fixture();
        if active {
            fixture.publish(fixture.body());
        }
        let requested = if other_record {
            "maintenance-other"
        } else {
            "maintenance-2"
        };
        let stale = matches!(expected, MaintenancePrecondition::RevisionAdvance);
        let error = match operation {
            ExcludeAgain => root
                .publish_excluded(
                    &registration,
                    FixtureInstallation,
                    &FixtureConversion { permit: true },
                    ExclusionRequest {
                        expected: ExpectedSelection::Absent,
                        target: target(&fixture.body(), 3),
                        maintenance_record: requested.into(),
                        saved: original_routes(),
                    },
                )
                .expect_err(name),
            Resume => root
                .resume_excluded(
                    &registration,
                    FixtureInstallation,
                    &FixtureConversion { permit: true },
                    requested,
                )
                .expect_err(name),
            Candidate => root
                .publish_candidate_excluded(
                    &registration,
                    &FixtureInstallation,
                    &FixtureConversion { permit: true },
                    &exclusive,
                    requested,
                    SelectionTarget {
                        revision: if stale { 2 } else { 3 },
                        ..candidate
                    },
                )
                .expect_err(name),
            Activate => root
                .publish_active(
                    &registration,
                    &FixtureInstallation,
                    &FixtureConversion { permit: true },
                    &exclusive,
                    requested,
                    SelectionTarget {
                        revision: if stale { 2 } else { 3 },
                        ..candidate
                    },
                )
                .expect_err(name),
            Return => root
                .publish_return(
                    &registration,
                    &FixtureInstallation,
                    &FixtureConversion { permit: true },
                    &exclusive,
                    requested,
                    if stale { 2 } else { 3 },
                )
                .expect_err(name),
        };
        assert_conflict_precondition(&error, expected);
        if matches!(operation, Return) && stale {
            assert!(error.detail().contains("next revision"), "{name}");
            assert!(!error.detail().contains("target revision"), "{name}");
        }
        let Some(MaintenanceCause::Conflict {
            maintenance_record,
            published_maintenance_record,
            ..
        }) = error.maintenance_cause()
        else {
            panic!("{name}: expected typed maintenance conflict");
        };
        assert_eq!(maintenance_record.as_deref(), Some(requested), "{name}");
        if matches!(operation, ExcludeAgain) {
            assert!(
                error.detail().contains("exclusion is already published;"),
                "{name}"
            );
            assert!(!error.detail().contains("does not match"), "{name}");
        }
        assert_eq!(
            published_maintenance_record.as_deref(),
            published_record.then_some("maintenance-2"),
            "{name}"
        );
    }

    /// # Panics
    /// Panics if the bounded lease wait blocks forever or erases exclusion on timeout.
    /// ´claim:loophome:selection-excluded-wait-is-bounded´
    /// ´test:unit:selection-excluded-wait-times-out-without-reopening´
    #[test]
    fn selection_excluded_wait_times_out_without_reopening() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let prior = root
            .references(&registration, &FixtureInstallation)
            .expect("current selection")
            .current
            .expect("active selection");
        let admission = root
            .admit(&registration, &FixtureResolver, &FixturePhase)
            .expect("current reader");
        let published = root
            .publish_excluded(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit: true },
                ExclusionRequest {
                    expected: ExpectedSelection::Exact(Box::new(prior.clone())),
                    target: target(&prior.body, 2),
                    maintenance_record: "maintenance-2".into(),
                    saved: SavedServing::PriorSelection {
                        selection: Box::new(prior),
                    },
                },
            )
            .expect("durable exclusion");
        let error = published
            .wait_exclusive(std::time::Duration::from_millis(5))
            .expect_err("reader holds lease");
        assert_eq!(error.kind(), SelectionFailureKind::LeaseTimeout);
        assert!(
            error
                .detail()
                .contains("excluded selection remains published")
        );
        assert_eq!(
            root.admit(&registration, &FixtureResolver, &FixturePhase)
                .expect_err("new reader remains excluded")
                .kind(),
            SelectionFailureKind::Excluded
        );
        let resumed = root
            .resume_excluded(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit: true },
                "maintenance-2",
            )
            .expect("resume exclusion");
        drop(admission);
        let exclusive = resumed
            .wait_exclusive(std::time::Duration::from_millis(20))
            .expect("drained reader");
        assert_eq!(exclusive.store(), "alpha");
    }

    /// # Panics
    /// Panics if a wait over a damaged document replaces it before admitted
    /// users drain, or cannot acquire the lease after they finish.
    /// ´claim:loophome:selection-stable-wait-leaves-damaged-copy-untouched´
    /// ´test:unit:selection-stable-wait-leaves-damaged-copy-untouched´
    #[test]
    fn selection_stable_wait_leaves_damaged_copy_untouched() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let admission = root
            .admit(&registration, &FixtureResolver, &FixturePhase)
            .expect("existing admitted user");
        let document = fixture.selection.join(selection_filename("alpha"));
        let damaged = b"{damaged selection";
        fs::write(&document, damaged).expect("damaged fixture copy");
        let error = root
            .wait_exclusive_lease(&registration, std::time::Duration::ZERO)
            .expect_err("existing user prevents recovery lease");
        assert_eq!(error.kind(), SelectionFailureKind::LeaseTimeout);
        assert!(error.detail().contains("made no selection publication"));
        assert_eq!(fs::read(&document).expect("damaged copy remains"), damaged);
        admission.release().expect("admitted user finishes");
        let exclusive = root
            .wait_exclusive_lease(&registration, std::time::Duration::from_millis(20))
            .expect("stable lease drains without reading damaged copy");
        assert_eq!(exclusive.store(), "alpha");
        assert_eq!(fs::read(&document).expect("still damaged"), damaged);
        exclusive.release().expect("maintenance releases lease");
    }

    /// # Panics
    /// Panics if an independent wait creates a missing stable lock file.
    /// ´claim:loophome:selection-stable-wait-refuses-absent-lease´
    /// ´test:unit:selection-stable-wait-refuses-absent-lease´
    #[test]
    fn selection_stable_wait_refuses_absent_lease() {
        let fixture = Fixture::new();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let error = root
            .wait_exclusive_lease(&fixture.registration(), std::time::Duration::ZERO)
            .expect_err("maintenance establishes the stable lease first");
        assert_eq!(error.kind(), SelectionFailureKind::Missing);
        assert!(
            !fixture
                .selection
                .join("alpha.selection.lease.lock")
                .exists()
        );
    }

    /// # Panics
    /// Panics if a copied descriptor keeps a completed exclusive lease held.
    /// ´claim:loophome:selection-exclusive-lease-explicit-release´
    /// ´test:unit:selection-exclusive-lease-explicit-release´
    #[test]
    fn selection_exclusive_lease_explicit_release() {
        let fixture = Fixture::new();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let published = root
            .publish_excluded(
                &fixture.registration(),
                FixtureInstallation,
                &FixtureConversion { permit: true },
                ExclusionRequest {
                    expected: ExpectedSelection::Absent,
                    target: target(&fixture.body(), 1),
                    maintenance_record: "maintenance-1".into(),
                    saved: original_routes(),
                },
            )
            .expect("durable exclusion");
        let exclusive = published
            .wait_exclusive(std::time::Duration::from_millis(20))
            .expect("exclusive lifetime lease");
        let path = fixture.selection.join("alpha.selection.lease.lock");
        let incidental = exclusive.lease.file().try_clone().expect("incidental copy");
        exclusive.release().expect("explicit lifetime release");
        let independent = File::open(&path).expect("independent lease descriptor");
        super::lock_exclusive(&independent, true).expect("release ended the lease");
        drop(incidental);
    }

    /// # Panics
    /// Panics if release of a never-handed description leaves an incidental
    /// copy's shared lock held, or permits a later handoff from that copy.
    /// ´claim:loophome:selection-shared-lease-release-before-handoff´
    /// ´test:unit:selection-shared-lease-release-before-handoff´
    #[test]
    fn selection_shared_lease_release_before_handoff() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let path = fixture.selection.join("alpha.selection.lease.lock");
        let file = File::open(&path).expect("lifetime lock");
        lock_shared(&file, false).expect("shared lease");
        let lease = SharedSelectionLease::new(file);
        let releasing_copy = lease.in_process_copy("alpha").expect("in-process copy");
        let worker = std::thread::spawn(move || releasing_copy.release());
        worker.join().expect("release thread").expect("release");
        assert_eq!(
            lease
                .prepare_handoff("alpha")
                .expect_err("released description cannot be handed on")
                .kind(),
            SelectionFailureKind::Invalid
        );
        let probe = File::open(&path).expect("independent probe");
        lock_exclusive(&probe, true).expect("unlock ended lease despite incidental copy");
    }

    /// # Panics
    /// Panics if a marked handoff is unlocked by another in-process holder's
    /// release or drop while its duplicate still carries the description.
    /// ´claim:loophome:selection-shared-lease-handoff-before-release´
    /// ´test:unit:selection-shared-lease-handoff-before-release´
    #[test]
    fn selection_shared_lease_handoff_before_release() {
        if std::env::var_os("SUPERLOOP_SELECTION_HANDOFF_RELEASE_CHILD").is_none() {
            let output = Command::new(std::env::current_exe().expect("test image"))
                .args([
                    "--exact",
                    "program_selection::tests::selection_shared_lease_handoff_before_release",
                    "--nocapture",
                ])
                .env("SUPERLOOP_SELECTION_HANDOFF_RELEASE_CHILD", "1")
                .output()
                .expect("isolated handoff release witness");
            assert!(
                output.status.success(),
                "isolated handoff release witness: {output:?}"
            );
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("running 1 test"),
                "isolated handoff release witness selected no test: {output:?}"
            );
            return;
        }
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let path = fixture.selection.join("alpha.selection.lease.lock");
        let file = File::open(&path).expect("lifetime lock");
        lock_shared(&file, false).expect("shared lease");
        let lease = SharedSelectionLease::new(file);
        let preparing_copy = lease.in_process_copy("alpha").expect("in-process copy");
        let incidental = lease.in_process_copy("alpha").expect("incidental copy");
        let worker = std::thread::spawn(move || {
            let handoff = preparing_copy
                .prepare_handoff("alpha")
                .expect("marked handoff");
            (preparing_copy, handoff)
        });
        let (preparing_copy, handoff) = worker.join().expect("handoff thread");
        LOCK_CALLS.with(|calls| calls.borrow_mut().clear());
        lease.release().expect("handed holder closes only");
        preparing_copy.release().expect("handed copy closes only");
        drop(incidental);
        assert!(LOCK_CALLS.with(|calls| !calls.borrow().contains(&libc::LOCK_UN)));
        let probe = File::open(&path).expect("independent probe");
        assert_eq!(
            lock_exclusive(&probe, true)
                .expect_err("handoff still holds lease")
                .kind(),
            std::io::ErrorKind::WouldBlock
        );
        drop(handoff);
        lock_exclusive(&probe, true).expect("last close ends handed lease");
    }

    /// # Panics
    /// Panics if a failed shared-lease unlock is reported as successful release.
    /// ´claim:loophome:selection-shared-lease-release-failure´
    /// ´test:unit:selection-shared-lease-release-failure´
    #[test]
    fn selection_shared_lease_release_failure() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let admission = root
            .admit(&fixture.registration(), &FixtureResolver, &FixturePhase)
            .expect("admitted selection");
        FAIL_NEXT_UNLOCK.with(|fault| fault.set(true));
        let error = admission.release().expect_err("injected release failure");
        assert_eq!(error.kind(), SelectionFailureKind::ReleaseFailed);
        let failure = &error.release_failures()[0];
        assert_eq!(failure.role(), SelectionLockRole::LifetimeShared);
        assert_eq!(failure.cause().raw_os_error(), Some(libc::EIO));
    }

    /// # Panics
    /// Panics if a reconstructed handed lease unlocks while an incidental copy remains.
    /// ´claim:loophome:selection-inherited-lease-closes-only´
    /// ´test:unit:selection-inherited-lease-closes-only´
    #[test]
    fn selection_inherited_lease_closes_only() {
        if std::env::var_os("SUPERLOOP_SELECTION_INHERITED_LEASE_CHILD").is_none() {
            let output = Command::new(std::env::current_exe().expect("test image"))
                .args([
                    "--exact",
                    "program_selection::tests::selection_inherited_lease_closes_only",
                    "--nocapture",
                ])
                .env("SUPERLOOP_SELECTION_INHERITED_LEASE_CHILD", "1")
                .output()
                .expect("isolated inherited lease witness");
            assert!(
                output.status.success(),
                "isolated inherited lease witness: {output:?}"
            );
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("running 1 test"),
                "isolated inherited lease witness selected no test: {output:?}"
            );
            return;
        }
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let path = fixture.selection.join("alpha.selection.lease.lock");
        let file = File::open(&path).expect("inherited lifetime descriptor");
        lock_shared(&file, true).expect("shared lease");
        let inherited = SharedSelectionLease::inherited(file);
        let incidental = inherited.in_process_copy("alpha").expect("incidental copy");
        LOCK_CALLS.with(|calls| calls.borrow_mut().clear());
        inherited.release().expect("handed holder closes only");
        assert!(LOCK_CALLS.with(|calls| !calls.borrow().contains(&libc::LOCK_UN)));
        let probe = File::open(&path).expect("independent lease probe");
        assert_eq!(
            lock_exclusive(&probe, true)
                .expect_err("incidental copy still carries lease")
                .kind(),
            std::io::ErrorKind::WouldBlock
        );
        drop(incidental);
        lock_exclusive(&probe, true).expect("last close ends inherited lease");
    }

    /// # Panics
    /// Panics if lock contention alone claims exclusion, or a validated exclusion claims only contention.
    /// ´claim:loophome:selection-admission-busy-diagnostic´
    /// ´test:unit:selection-admission-busy-diagnostic´
    #[test]
    fn selection_admission_busy_diagnostic() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let lease = root.open_lock("alpha", "lease").expect("lifetime lock");
        lock_exclusive(&lease, true).expect("maintenance holds lifetime");
        let active = root
            .admit(&registration, &FixtureResolver, &FixturePhase)
            .expect_err("active selection with busy lifetime");
        assert_eq!(active.kind(), SelectionFailureKind::Busy);
        fixture.publish(SelectionBody {
            admission: AdmissionState::Excluded {
                maintenance_record: "maintenance-1".into(),
                saved: original_routes(),
            },
            ..fixture.body()
        });
        let excluded = root
            .admit(&registration, &FixtureResolver, &FixturePhase)
            .expect_err("validated excluded selection");
        assert_eq!(excluded.kind(), SelectionFailureKind::Excluded);
        let publication = root
            .open_lock("alpha", "publication")
            .expect("publication lock");
        lock_exclusive(&publication, true).expect("publication in progress");
        let busy = root
            .admit(&registration, &FixtureResolver, &FixturePhase)
            .expect_err("diagnostic publication attempt is nonblocking");
        assert_eq!(busy.kind(), SelectionFailureKind::Busy);
    }

    /// # Panics
    /// Panics if lease contention hides a missing or damaged selection document.
    /// ´claim:loophome:selection-busy-preserves-document-refusal´
    /// ´test:unit:selection-busy-preserves-document-refusal´
    #[test]
    fn selection_busy_preserves_document_refusal() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let lease = root.open_lock("alpha", "lease").expect("lifetime lock");
        lock_exclusive(&lease, true).expect("maintenance holds lifetime");
        let selection = fixture.selection.join(selection_filename("alpha"));
        fs::remove_file(&selection).expect("remove fixture selection");
        assert_eq!(
            root.admit(&registration, &FixtureResolver, &FixturePhase)
                .expect_err("missing selection while lease busy")
                .kind(),
            SelectionFailureKind::Missing
        );
        fs::write(&selection, b"damaged selection").expect("damage fixture selection");
        fs::set_permissions(&selection, fs::Permissions::from_mode(0o644))
            .expect("readable damaged fixture");
        assert_eq!(
            root.admit(&registration, &FixtureResolver, &FixturePhase)
                .expect_err("invalid selection while lease busy")
                .kind(),
            SelectionFailureKind::Invalid
        );
    }

    /// # Panics
    /// Panics if the busy-lifetime diagnostic waits or hides its publication release failure.
    /// ´claim:loophome:selection-busy-diagnostic-release-failure´
    /// ´test:unit:selection-busy-diagnostic-release-failure´
    #[test]
    fn selection_busy_diagnostic_release_failure() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let lease = root.open_lock("alpha", "lease").expect("lifetime lock");
        lock_exclusive(&lease, true).expect("maintenance holds lifetime");
        LOCK_CALLS.with(|calls| calls.borrow_mut().clear());
        FAIL_NEXT_UNLOCK.with(|fault| fault.set(true));
        let failed = root
            .admit(&fixture.registration(), &FixtureResolver, &FixturePhase)
            .expect_err("failed diagnostic release cannot claim Busy");
        assert_eq!(failed.kind(), SelectionFailureKind::ReleaseFailed);
        assert_eq!(
            failed.primary_failure().expect("busy primary").kind(),
            SelectionFailureKind::Busy
        );
        assert_eq!(
            failed.release_failures()[0].role(),
            SelectionLockRole::PublicationShared
        );
        let nonblocking_shared = libc::LOCK_SH | libc::LOCK_NB;
        assert_eq!(
            LOCK_CALLS.with(|calls| {
                calls
                    .borrow()
                    .iter()
                    .filter(|&&call| call == nonblocking_shared)
                    .count()
            }),
            2
        );
    }

    /// # Panics
    /// Panics if a busy publication leaves an acquired shared lifetime lease held
    /// or hides a failed release behind Busy.
    /// ´claim:loophome:selection-admission-busy-releases-lease´
    /// ´test:unit:selection-admission-busy-releases-lease´
    #[test]
    fn selection_admission_busy_releases_lease() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let publication = root
            .open_lock("alpha", "publication")
            .expect("publication lock");
        lock_exclusive(&publication, true).expect("publication in progress");
        let busy = root
            .admit(&registration, &FixtureResolver, &FixturePhase)
            .expect_err("publication busy");
        assert_eq!(busy.kind(), SelectionFailureKind::Busy);
        let probe = root.open_lock("alpha", "lease").expect("independent lease");
        lock_exclusive(&probe, true).expect("abandoned admission released lifetime");
        super::unlock(&probe).expect("release probe");
        FAIL_NEXT_UNLOCK.with(|fault| fault.set(true));
        let failed = root
            .admit(&registration, &FixtureResolver, &FixturePhase)
            .expect_err("failed lifetime release cannot claim Busy");
        assert_eq!(failed.kind(), SelectionFailureKind::ReleaseFailed);
        assert_eq!(
            failed.primary_failure().expect("busy primary").kind(),
            SelectionFailureKind::Busy
        );
        assert_eq!(
            failed.release_failures()[0].role(),
            SelectionLockRole::LifetimeShared
        );
    }

    /// # Panics
    /// Panics if a failed shared publication release returns an admitted capability
    /// or leaves its never-handed lifetime lease held.
    /// ´claim:loophome:selection-admission-publication-release-failure´
    /// ´test:unit:selection-admission-publication-release-failure´
    #[test]
    fn selection_admission_publication_release_failure() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        FAIL_NEXT_UNLOCK.with(|fault| fault.set(true));
        let failed = root
            .admit(&fixture.registration(), &FixtureResolver, &FixturePhase)
            .expect_err("failed publication release returns no admission");
        assert_eq!(failed.kind(), SelectionFailureKind::ReleaseFailed);
        assert_eq!(failed.release_failures().len(), 1);
        assert_eq!(
            failed.release_failures()[0].role(),
            SelectionLockRole::PublicationShared
        );
        let probe = root
            .open_lock("alpha", "lease")
            .expect("independent lifetime probe");
        lock_exclusive(&probe, true).expect("abandoned lifetime released");
    }

    /// # Panics
    /// Panics if failure of both admission releases loses either lock role and cause.
    /// ´claim:loophome:selection-admission-retains-both-release-failures´
    /// ´test:unit:selection-admission-retains-both-release-failures´
    #[test]
    fn selection_admission_retains_both_release_failures() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        FAIL_UNLOCK_COUNT.with(|remaining| remaining.set(2));
        let failed = root
            .admit(&fixture.registration(), &FixtureResolver, &FixturePhase)
            .expect_err("neither release may be reported as success");
        assert_eq!(failed.kind(), SelectionFailureKind::ReleaseFailed);
        assert_eq!(failed.release_failures().len(), 2);
        assert_eq!(
            failed.release_failures()[0].role(),
            SelectionLockRole::PublicationShared
        );
        assert_eq!(
            failed.release_failures()[1].role(),
            SelectionLockRole::LifetimeShared
        );
        assert!(
            failed
                .release_failures()
                .iter()
                .all(|failure| failure.cause().raw_os_error() == Some(libc::EIO))
        );
    }

    /// # Panics
    /// Panics if a copied descriptor keeps a completed publication lock held.
    /// ´claim:loophome:selection-publication-explicit-release´
    /// ´test:unit:selection-publication-explicit-release´
    #[test]
    fn selection_publication_explicit_release() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let guard = root
            .publication_exclusive("alpha")
            .expect("publication guard");
        let incidental = guard.file().try_clone().expect("incidental copy");
        LOCK_CALLS.with(|calls| calls.borrow_mut().clear());
        guard.release().expect("explicit publication release");
        let independent = File::open(fixture.selection.join("alpha.selection.publication.lock"))
            .expect("independent publication descriptor");
        super::lock_exclusive(&independent, true).expect("release ended the lock");
        assert!(LOCK_CALLS.with(|calls| calls.borrow().contains(&libc::LOCK_UN)));
        drop(incidental);
    }

    /// # Panics
    /// Panics if a failed unlock claims success or loses a durable publication.
    /// ´claim:loophome:selection-release-failure-keeps-phase´
    /// ´test:unit:selection-release-failure-keeps-phase´
    #[test]
    fn selection_release_failure_keeps_phase() {
        let fixture = Fixture::new();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        FAIL_NEXT_UNLOCK.with(|fault| fault.set(true));
        let error = root
            .publish_excluded(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit: true },
                ExclusionRequest {
                    expected: ExpectedSelection::Absent,
                    target: target(&fixture.body(), 1),
                    maintenance_record: "maintenance-1".into(),
                    saved: original_routes(),
                },
            )
            .expect_err("failed release cannot claim success");
        assert_eq!(error.kind(), SelectionFailureKind::ReleaseFailed);
        assert_eq!(error.release_failures().len(), 1);
        assert_eq!(
            error.release_failures()[0].role(),
            SelectionLockRole::PublicationExclusive
        );
        assert_eq!(
            error.release_failures()[0].cause().raw_os_error(),
            Some(libc::EIO)
        );
        assert!(error.primary_failure().is_none());
        let completed = error
            .completed_publication()
            .expect("durable publication retained");
        assert_eq!(
            completed,
            &root
                .read_unlocked(&registration)
                .expect("published exclusion")
        );
        assert!(matches!(
            completed.body.admission,
            AdmissionState::Excluded { .. }
        ));
    }

    /// # Panics
    /// Panics if an earlier refusal disappears when its guard also fails to release.
    /// ´claim:loophome:selection-release-failure-keeps-primary´
    /// ´test:unit:selection-release-failure-keeps-primary´
    #[test]
    fn selection_release_failure_keeps_primary() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        FAIL_NEXT_UNLOCK.with(|fault| fault.set(true));
        let error = root
            .publish_excluded(
                &fixture.registration(),
                FixtureInstallation,
                &FixtureConversion { permit: true },
                ExclusionRequest {
                    expected: ExpectedSelection::Absent,
                    target: target(&fixture.body(), 2),
                    maintenance_record: "maintenance-2".into(),
                    saved: original_routes(),
                },
            )
            .expect_err("present selection and failed release");
        assert_eq!(error.kind(), SelectionFailureKind::ReleaseFailed);
        assert_conflict_precondition(
            error.primary_failure().expect("primary refusal"),
            MaintenancePrecondition::SavedPredecessor,
        );
        assert!(error.completed_publication().is_none());
    }

    /// # Panics
    /// Panics if initial exclusion loses its completed phase when installation release fails.
    /// ´claim:loophome:exclusion-releases-installation-guard´
    /// ´test:unit:selection-exclusion-releases-installation-guard´
    #[test]
    fn selection_exclusion_releases_installation_guard() {
        let fixture = Fixture::new();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let calls = Arc::new(AtomicUsize::new(0));
        let error = root
            .publish_excluded(
                &registration,
                FixtureReleaseFails {
                    calls: Arc::clone(&calls),
                },
                &FixtureConversion { permit: true },
                ExclusionRequest {
                    expected: ExpectedSelection::Absent,
                    target: target(&fixture.body(), 1),
                    maintenance_record: "maintenance-1".into(),
                    saved: original_routes(),
                },
            )
            .expect_err("failed installation release refuses success");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(error.kind(), SelectionFailureKind::ReleaseFailed);
        assert_eq!(error.release_failures().len(), 1);
        assert_eq!(
            error.release_failures()[0].role(),
            SelectionLockRole::InstallationMaintenance
        );
        assert_eq!(error.release_failures()[0].cause().raw_os_error(), Some(5));
        assert_eq!(
            error.release_failures()[0]
                .close_cause()
                .and_then(std::io::Error::raw_os_error),
            Some(9)
        );
        assert!(error.detail().contains("local descriptor close failed"));
        assert_eq!(
            error.completed_publication(),
            Some(
                &root
                    .read_unlocked(&registration)
                    .expect("durable exclusion")
            )
        );
    }

    /// # Panics
    /// Panics if two failed releases lose either cause or the completed phase.
    /// ´claim:loophome:exclusion-retains-both-release-failures´
    /// ´test:unit:selection-exclusion-retains-publication-and-installation-release-failures´
    #[test]
    fn selection_exclusion_retains_publication_and_installation_release_failures() {
        let fixture = Fixture::new();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let calls = Arc::new(AtomicUsize::new(0));
        FAIL_NEXT_UNLOCK.with(|fault| fault.set(true));
        let error = root
            .publish_excluded(
                &registration,
                FixtureReleaseFails {
                    calls: Arc::clone(&calls),
                },
                &FixtureConversion { permit: true },
                ExclusionRequest {
                    expected: ExpectedSelection::Absent,
                    target: target(&fixture.body(), 1),
                    maintenance_record: "maintenance-1".into(),
                    saved: original_routes(),
                },
            )
            .expect_err("both releases failed");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(error.kind(), SelectionFailureKind::ReleaseFailed);
        assert_eq!(error.release_failures().len(), 2);
        assert_eq!(
            error.release_failures()[0].role(),
            SelectionLockRole::PublicationExclusive
        );
        assert!(error.release_failures()[0].close_cause().is_none());
        assert_eq!(
            error.release_failures()[1].role(),
            SelectionLockRole::InstallationMaintenance
        );
        assert_eq!(
            error.release_failures()[1]
                .close_cause()
                .and_then(std::io::Error::raw_os_error),
            Some(9)
        );
        assert!(error.detail().contains("local descriptor close failed"));
        assert_eq!(
            error.completed_publication(),
            Some(
                &root
                    .read_unlocked(&registration)
                    .expect("durable exclusion")
            )
        );
    }

    /// # Panics
    /// Panics if a refused resume does not consume and report its installation guard.
    /// ´claim:loophome:resume-releases-installation-guard´
    /// ´test:unit:selection-resume-releases-installation-guard´
    #[test]
    fn selection_resume_releases_installation_guard() {
        let fixture = Fixture::new();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let calls = Arc::new(AtomicUsize::new(0));
        let error = root
            .resume_excluded(
                &registration,
                FixtureReleaseFails {
                    calls: Arc::clone(&calls),
                },
                &FixtureConversion { permit: true },
                "maintenance-1",
            )
            .expect_err("missing selection and failed installation release");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(error.kind(), SelectionFailureKind::ReleaseFailed);
        assert_eq!(error.release_failures().len(), 1);
        assert_eq!(
            error.release_failures()[0].role(),
            SelectionLockRole::InstallationMaintenance
        );
        assert_eq!(
            error.release_failures()[0]
                .close_cause()
                .and_then(std::io::Error::raw_os_error),
            Some(9)
        );
        assert!(error.detail().contains("local descriptor close failed"));
        assert_eq!(
            error
                .primary_failure()
                .expect("missing selection retained")
                .kind(),
            SelectionFailureKind::Missing
        );
    }

    /// # Panics
    /// Panics if a checked recovery observation escapes a failed installation release.
    /// ´claim:loophome:recovery-observation-releases-installation-guard´
    /// ´test:unit:selection-recovery-observation-releases-installation-guard´
    #[test]
    fn selection_recovery_observation_releases_installation_guard() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        fs::remove_file(fixture.selection.join(selection_filename("alpha")))
            .expect("confirmed absent selection");
        let calls = Arc::new(AtomicUsize::new(0));
        let error = root
            .observe_recovery(
                &registration,
                FixtureReleaseFails {
                    calls: Arc::clone(&calls),
                },
                &FixtureConversion { permit: true },
                target(&fixture.body(), 2),
                "maintenance-1",
                original_routes(),
            )
            .expect_err("failed release cannot return observation");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(error.kind(), SelectionFailureKind::ReleaseFailed);
        assert!(error.primary_failure().is_none());
        assert_eq!(error.release_failures().len(), 1);
        assert_eq!(
            error.release_failures()[0].role(),
            SelectionLockRole::InstallationMaintenance
        );
        assert_eq!(
            error.release_failures()[0]
                .close_cause()
                .and_then(std::io::Error::raw_os_error),
            Some(9)
        );
        assert!(error.detail().contains("local descriptor close failed"));
        assert!(!fixture.selection.join(selection_filename("alpha")).exists());
    }

    /// # Panics
    /// Panics if activation changes the published excluded candidate or fails to
    /// admit the exact candidate after the conversion record confirms completion.
    /// ´claim:loophome:selection-activation-matches-published-candidate´
    /// ´test:unit:selection-activation-matches-published-candidate´
    #[test]
    fn selection_activation_matches_published_candidate() {
        let (_fixture, root, registration, exclusive, candidate) = drained_candidate_fixture();
        let denied = root
            .publish_candidate_excluded(
                &registration,
                &FixtureInstallation,
                &FixtureConversion { permit: false },
                &exclusive,
                "maintenance-2",
                candidate.clone(),
            )
            .expect_err("unconfirmed candidate is not published");
        assert_eq!(denied.kind(), SelectionFailureKind::Conflict);
        assert!(denied.detail().contains("fixture phase refuses"));
        assert!(denied.detail().contains("maintenance=maintenance-2"));
        assert_eq!(
            root.read_unlocked(&registration)
                .expect("initial exclusion remains")
                .body
                .revision,
            2
        );
        let excluded = root
            .publish_candidate_excluded(
                &registration,
                &FixtureInstallation,
                &FixtureConversion { permit: true },
                &exclusive,
                "maintenance-2",
                candidate.clone(),
            )
            .expect("candidate published while excluded");
        assert_eq!(excluded.body.revision, 3);
        assert!(matches!(
            excluded.body.admission,
            AdmissionState::Excluded { .. }
        ));
        for mismatch in [
            SelectionTarget {
                program_set: ProgramSetRef {
                    identity: "set-c".into(),
                    ..candidate.program_set.clone()
                },
                revision: 4,
                ..candidate.clone()
            },
            SelectionTarget {
                selected_format: StoreFormat::LegacyJournal,
                revision: 4,
                ..candidate.clone()
            },
            SelectionTarget {
                selected_root: registration.canonical_root.clone(),
                revision: 4,
                ..candidate.clone()
            },
        ] {
            let error = root
                .publish_active(
                    &registration,
                    &FixtureInstallation,
                    &FixtureConversion { permit: true },
                    &exclusive,
                    "maintenance-2",
                    mismatch,
                )
                .expect_err("active target differs from excluded candidate");
            assert_conflict_precondition(&error, MaintenancePrecondition::PublishedCandidate);
        }
        assert!(matches!(
            root.read_unlocked(&registration)
                .expect("still excluded after mismatches")
                .body
                .admission,
            AdmissionState::Excluded { .. }
        ));
        let active = root
            .publish_active(
                &registration,
                &FixtureInstallation,
                &FixtureConversion { permit: true },
                &exclusive,
                "maintenance-2",
                SelectionTarget {
                    revision: 4,
                    ..candidate
                },
            )
            .expect("completed conversion activates exact candidate");
        assert!(matches!(active.body.admission, AdmissionState::Active));
        assert_eq!(active.body.program_set.identity, "set-b");
        drop(exclusive);
        assert_eq!(
            root.admit(&registration, &FixtureResolver, &FixturePhase)
                .expect("selected candidate admits")
                .selection()
                .body
                .program_set
                .identity,
            "set-b"
        );
    }

    /// # Panics
    /// Panics if activation bypasses the conversion record or a return replays an old revision.
    /// ´claim:loophome:selection-activation-and-return-follow-record´
    /// ´test:unit:selection-activation-and-return-follow-record´
    #[test]
    fn selection_activation_and_return_follow_record() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let prior = root
            .references(&registration, &FixtureInstallation)
            .expect("current selection")
            .current
            .expect("active selection");
        let published = root
            .publish_excluded(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit: true },
                ExclusionRequest {
                    expected: ExpectedSelection::Exact(Box::new(prior.clone())),
                    target: target(&prior.body, 2),
                    maintenance_record: "maintenance-2".into(),
                    saved: SavedServing::PriorSelection {
                        selection: Box::new(prior.clone()),
                    },
                },
            )
            .expect("excluded selection");
        let exclusive = published
            .wait_exclusive(std::time::Duration::from_millis(20))
            .expect("exclusive lease");
        let error = root
            .publish_active(
                &registration,
                &FixtureInstallation,
                &FixtureConversion { permit: false },
                &exclusive,
                "maintenance-2",
                target(&prior.body, 3),
            )
            .expect_err("unconfirmed activation");
        assert_eq!(error.kind(), SelectionFailureKind::Conflict);
        assert!(error.detail().contains("fixture phase refuses"));
        let error = root
            .publish_active(
                &registration,
                &FixtureUnavailableSet,
                &FixtureConversion { permit: true },
                &exclusive,
                "maintenance-2",
                target(&prior.body, 3),
            )
            .expect_err("unverified installed set");
        assert_eq!(error.kind(), SelectionFailureKind::SetUnavailable);
        assert!(error.detail().contains("fixture set is unavailable"));
        let restored = root
            .publish_return(
                &registration,
                &FixtureInstallation,
                &FixtureConversion { permit: true },
                &exclusive,
                "maintenance-2",
                3,
            )
            .expect("checked return")
            .expect("prior selection restored");
        assert_eq!(restored.body.revision, 3);
        assert_eq!(restored.body.program_set, prior.body.program_set);
        drop(exclusive);
        let admitted = root
            .admit(&registration, &FixtureResolver, &FixturePhase)
            .expect("restored set admits");
        assert_eq!(admitted.selection(), &restored);
    }

    /// # Panics
    /// Panics if recovery derives a saved route from damaged selection bytes.
    /// ´claim:loophome:selection-recovery-uses-conversion-record´
    /// ´test:unit:selection-recovery-uses-record-after-damaged-copy´
    #[test]
    fn selection_recovery_uses_record_after_damaged_copy() {
        let fixture = Fixture::new();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let first = root
            .publish_excluded(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit: true },
                ExclusionRequest {
                    expected: ExpectedSelection::Absent,
                    target: target(&fixture.body(), 1),
                    maintenance_record: "maintenance-1".into(),
                    saved: original_routes(),
                },
            )
            .expect("first exclusion");
        let earlier_lease = root.open_lock("alpha", "lease").expect("stable lease");
        lock_shared(&earlier_lease, false).expect("earlier shared lease");
        let mut wrong = first.selection().body.clone();
        if let AdmissionState::Excluded {
            saved: SavedServing::OriginalRoutes { routes, .. },
            ..
        } = &mut wrong.admission
        {
            routes[0].registration = "different-route".into();
        } else {
            panic!("fixture exclusion has original routes");
        }
        let mut damaged = decode_selection(
            &encode_selection(wrong).expect("valid alternate saved routes"),
            "alpha",
        )
        .expect("valid alternate selection");
        let replacement = if damaged.checksum.starts_with('0') {
            "1"
        } else {
            "0"
        };
        damaged.checksum.replace_range(0..1, replacement);
        drop(first);
        fs::write(
            fixture.selection.join(selection_filename("alpha")),
            serde_json::to_vec(&damaged).expect("valid JSON with stale checksum"),
        )
        .expect("damage fixture copy");
        let observation = root
            .observe_recovery(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit: true },
                target(&fixture.body(), 2),
                "maintenance-1",
                original_routes(),
            )
            .expect("checked recovery observation");
        let damaged_bytes =
            fs::read(fixture.selection.join(selection_filename("alpha"))).expect("damaged copy");
        let error = root
            .wait_exclusive_lease(&registration, std::time::Duration::ZERO)
            .expect_err("earlier user prevents damaged-copy recovery");
        assert_eq!(error.kind(), SelectionFailureKind::LeaseTimeout);
        assert_eq!(
            fs::read(fixture.selection.join(selection_filename("alpha")))
                .expect("untouched damaged copy"),
            damaged_bytes
        );
        unlock(&earlier_lease).expect("earlier lease drains");
        let exclusive = root
            .wait_exclusive_lease(&registration, std::time::Duration::from_millis(20))
            .expect("existing lease drained");
        let recovered: RecoveredExclusion = root
            .recover_excluded(
                &registration,
                &FixtureInstallation,
                &FixtureConversion { permit: true },
                &exclusive,
                &observation,
            )
            .expect("recovery from governing record");
        assert!(recovered.observed_before().is_none());
        assert!(
            recovered
                .prior_refusal()
                .is_some_and(|reason| reason.contains("checksum"))
        );
        assert_eq!(recovered.selection().body.revision, 2);
        assert!(matches!(
            &recovered.selection().body.admission,
            AdmissionState::Excluded { saved, .. } if saved == &original_routes()
        ));
        exclusive.release().expect("release recovery lease");
        assert_eq!(
            root.admit(&registration, &FixtureResolver, &FixturePhase)
                .expect_err("recovery remains excluded")
                .kind(),
            SelectionFailureKind::Excluded
        );
    }

    /// # Panics
    /// Panics if absent-document recovery publishes before earlier users drain.
    /// ´claim:loophome:selection-recovery-absence-waits-for-existing-users´
    /// ´test:unit:selection-recovery-absence-waits-for-existing-users´
    #[test]
    fn selection_recovery_absence_waits_for_existing_users() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let admitted = root
            .admit(&registration, &FixtureResolver, &FixturePhase)
            .expect("earlier admitted user");
        let document = fixture.selection.join(selection_filename("alpha"));
        fs::remove_file(&document).expect("confirmed absent document");
        let observation = root
            .observe_recovery(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit: true },
                target(&fixture.body(), 2),
                "maintenance-1",
                original_routes(),
            )
            .expect("absence observed under maintenance");
        let error = root
            .wait_exclusive_lease(&registration, std::time::Duration::ZERO)
            .expect_err("earlier user prevents recovery publication");
        assert_eq!(error.kind(), SelectionFailureKind::LeaseTimeout);
        assert!(!document.exists(), "timeout cannot publish selection");
        admitted.release().expect("earlier user finishes");
        let exclusive = root
            .wait_exclusive_lease(&registration, std::time::Duration::from_millis(20))
            .expect("exclusive lease after drainage");
        let error = root
            .recover_excluded(
                &registration,
                &FixtureLostGuard,
                &FixtureConversion { permit: true },
                &exclusive,
                &observation,
            )
            .expect_err("installation maintenance must be reacquired");
        assert_conflict_precondition(&error, MaintenancePrecondition::OwnerDefined);
        assert!(!document.exists(), "lost guard cannot publish");
        let error = root
            .recover_excluded(
                &registration,
                &FixtureInstallation,
                &FixtureConversion { permit: false },
                &exclusive,
                &observation,
            )
            .expect_err("reacquired phase refuses stale conversion authority");
        assert_eq!(error.kind(), SelectionFailureKind::Conflict);
        assert!(!document.exists(), "unconfirmed recovery cannot publish");
        let published = root
            .recover_excluded(
                &registration,
                &FixtureInstallation,
                &FixtureConversion { permit: true },
                &exclusive,
                &observation,
            )
            .expect("recovery after drainage");
        assert_eq!(published.selection().body.revision, 2);
        assert!(document.exists());
        exclusive.release().expect("release recovery lease");
    }

    /// # Panics
    /// Panics if recovery establishes a missing stable lock or accepts unsafe custody.
    /// ´claim:loophome:selection-recovery-refuses-unsafe-stable-locks´
    /// ´test:unit:selection-recovery-refuses-missing-and-unsafe-stable-locks´
    #[test]
    fn selection_recovery_refuses_missing_and_unsafe_stable_locks() {
        for (role, unsafe_lock) in [
            ("lease", false),
            ("lease", true),
            ("publication", false),
            ("publication", true),
        ] {
            let fixture = Fixture::new();
            fixture.prepare_admission();
            let root = SelectionRoot::open_bound(
                &fixture.selection,
                nix::unistd::Uid::effective().as_raw(),
            )
            .expect("selection root");
            let registration = fixture.registration();
            let lock = fixture
                .selection
                .join(format!("alpha.selection.{role}.lock"));
            fs::remove_file(&lock).expect("remove stable lock");
            if unsafe_lock {
                std::os::unix::fs::symlink(fixture.state.join("store"), &lock)
                    .expect("unsafe lock link");
            }
            let before = fs::read(fixture.selection.join(selection_filename("alpha")))
                .expect("prior document");
            let error = root
                .observe_recovery(
                    &registration,
                    FixtureInstallation,
                    &FixtureConversion { permit: true },
                    target(&fixture.body(), 2),
                    "maintenance-1",
                    original_routes(),
                )
                .expect_err("missing or unsafe stable lock");
            assert_eq!(
                error.kind(),
                if unsafe_lock {
                    SelectionFailureKind::Invalid
                } else {
                    SelectionFailureKind::Missing
                }
            );
            assert_eq!(lock.is_symlink(), unsafe_lock);
            if !unsafe_lock {
                assert!(!lock.exists(), "missing stable lock must stay absent");
            }
            assert_eq!(
                fs::read(fixture.selection.join(selection_filename("alpha")))
                    .expect("unchanged document"),
                before
            );
        }
    }

    /// # Panics
    /// Panics if a recovery observation for another directory becomes a saved-route fault.
    /// ´claim:loophome:selection-recovery-observation-binding-refuses´
    /// ´test:unit:selection-recovery-observation-binding-refuses´
    #[test]
    fn selection_recovery_observation_binding_refuses() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let document = fixture.selection.join(selection_filename("alpha"));
        let before = fs::read(&document).expect("existing selection");
        let mut observation = root
            .observe_recovery(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit: true },
                target(&fixture.body(), 2),
                "maintenance-1",
                original_routes(),
            )
            .expect("recovery observation");
        let exclusive = root
            .wait_exclusive_lease(&registration, std::time::Duration::from_millis(20))
            .expect("exclusive lease");
        observation.selection_directory_device ^= 1;
        let error = root
            .recover_excluded(
                &registration,
                &FixtureInstallation,
                &FixtureConversion { permit: true },
                &exclusive,
                &observation,
            )
            .expect_err("a different observed directory refuses recovery");
        assert_eq!(error.kind(), SelectionFailureKind::Conflict);
        assert!(error.maintenance_cause().is_none());
        assert!(error.detail().contains("observe recovery again"));
        assert_eq!(fs::read(&document).expect("unchanged selection"), before);
        exclusive.release().expect("release recovery lease");
    }

    /// # Panics
    /// Panics if recovery replaces a document published after absent observation.
    /// ´claim:loophome:selection-recovery-revalidates-absence´
    /// ´test:unit:selection-recovery-refuses-intervening-document-after-absence´
    #[test]
    fn selection_recovery_refuses_intervening_document_after_absence() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let document = fixture.selection.join(selection_filename("alpha"));
        fs::remove_file(&document).expect("confirmed absent document");
        let observation = root
            .observe_recovery(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit: true },
                target(&fixture.body(), 2),
                "maintenance-1",
                original_routes(),
            )
            .expect("absence observed under maintenance");
        let exclusive = root
            .wait_exclusive_lease(&registration, std::time::Duration::from_millis(20))
            .expect("exclusive lease");
        fixture.publish(fixture.body());
        let intervening = fs::read(&document).expect("intervening document");
        let error = root
            .recover_excluded(
                &registration,
                &FixtureInstallation,
                &FixtureConversion { permit: true },
                &exclusive,
                &observation,
            )
            .expect_err("intervening publication refuses recovery");
        assert_conflict_precondition(&error, MaintenancePrecondition::InterveningSelection);
        assert_eq!(
            fs::read(&document).expect("unchanged document"),
            intervening
        );
        exclusive.release().expect("release recovery lease");
    }

    /// # Panics
    /// Panics if recovery accepts a stale revision or loses its typed cause.
    /// ´claim:loophome:selection-recovery-requires-revision-advance´
    /// ´test:unit:selection-recovery-stale-revision-is-typed´
    #[test]
    fn selection_recovery_stale_revision_is_typed() {
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let document = fixture.selection.join(selection_filename("alpha"));
        let before = fs::read(&document).expect("existing selection");
        let error = root
            .observe_recovery(
                &registration,
                FixtureInstallation,
                &FixtureConversion { permit: true },
                target(&fixture.body(), 1),
                "maintenance-1",
                original_routes(),
            )
            .expect_err("recovery revision must advance");
        assert_conflict_precondition(&error, MaintenancePrecondition::RevisionAdvance);
        assert_eq!(fs::read(&document).expect("unchanged selection"), before);
    }

    /// # Panics
    /// Panics if a refused retained-set pin grants admission or keeps its lease.
    /// ´claim:loophome:resolver-refusal-grants-no-admission´
    /// ´test:unit:selection-resolver-refusal-grants-no-admission´
    #[test]
    fn selection_resolver_refusal_grants_no_admission() {
        struct RefusingResolver(std::cell::Cell<usize>);

        impl ProgramSetResolver for RefusingResolver {
            fn pin(&self, _reference: &ProgramSetRef) -> Result<PinnedProgramSet, String> {
                self.0.set(self.0.get() + 1);
                Err("fixture retained pin refused".into())
            }
        }

        if std::env::var_os("SUPERLOOP_SELECTION_RESOLVER_REFUSAL_CHILD").is_none() {
            let output = Command::new(std::env::current_exe().expect("test image"))
                .args([
                    "--exact",
                    "program_selection::tests::selection_resolver_refusal_grants_no_admission",
                    "--nocapture",
                ])
                .env("SUPERLOOP_SELECTION_RESOLVER_REFUSAL_CHILD", "1")
                .output()
                .expect("isolated resolver refusal witness");
            assert!(
                output.status.success(),
                "isolated resolver refusal witness: {output:?}"
            );
            assert!(
                String::from_utf8_lossy(&output.stdout).contains("running 1 test"),
                "isolated resolver refusal witness selected no test: {output:?}"
            );
            return;
        }
        let fixture = Fixture::new();
        fixture.prepare_admission();
        let root =
            SelectionRoot::open_bound(&fixture.selection, nix::unistd::Uid::effective().as_raw())
                .expect("selection root");
        let registration = fixture.registration();
        let resolver = RefusingResolver(std::cell::Cell::new(0));
        let error = root
            .admit(&registration, &resolver, &FixturePhase)
            .expect_err("resolver refusal must grant no admission");
        assert_eq!(resolver.0.get(), 1);
        assert_eq!(error.kind(), SelectionFailureKind::SetUnavailable);
        assert!(error.detail().contains("fixture retained pin refused"));
        root.wait_exclusive_lease(&registration, std::time::Duration::ZERO)
            .expect("failed admission released its lease")
            .release()
            .expect("release exclusive probe");
    }
}
