//! Reviewed staged inventories and narrow home-prefix retirement.

mod filesystem;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use clap::Parser;
use loop_home::program_selection::{
    InstallationMaintenanceGuard, InstallationReleaseFailure as SelectionReleaseFailure,
    InvocationIdentity, MaintenanceCause, PinnedInvocation, PinnedProgramSet, ProgramSetRef,
    ProgramSetResolver, VerifiedSetDescriptor,
};
use serde::{Deserialize, Serialize};

type Result<T> = std::result::Result<T, String>;
const SUPPORTED_INSTALL_FORMATS: [&str; 2] = ["legacy_journal", "serial_v1"];

/// Capture expected bytes from a reviewed staged release, never from live targets.
#[derive(Debug, Parser)]
#[command(name = "superloop-install inventory")]
pub struct InventoryArgs {
    #[arg(long)]
    pub stage: PathBuf,
    #[arg(long)]
    pub prefix: PathBuf,
    #[arg(long)]
    pub repository: String,
    #[arg(long)]
    pub source_commit: String,
    #[arg(long)]
    pub report: PathBuf,
}

/// Retire only reviewed old destinations absent from the newer release.
#[derive(Debug, Parser)]
#[command(name = "superloop-install retire")]
pub struct RetireArgs {
    #[arg(long)]
    pub old_inventory: PathBuf,
    #[arg(long)]
    pub new_inventory: PathBuf,
    #[arg(long)]
    pub prefix: PathBuf,
    #[arg(long)]
    pub destdir: Option<PathBuf>,
    #[arg(long)]
    pub recovery: PathBuf,
    #[arg(long)]
    pub report: PathBuf,
    #[arg(long)]
    pub destination: Vec<PathBuf>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Entry {
    destination: PathBuf,
    /// Full SHA-256 binds the opened target to the independently reviewed
    /// manifest against an actor able to replace the target and its sidecar.
    /// The manifest's custody supplies the trusted reference
    /// (´[TOOLS-req:deployment:reviewed-removal-digest]´).
    sha256: String,
    mode: u32,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    schema: u32,
    repository: String,
    source_commit: String,
    prefix: PathBuf,
    files: Vec<Entry>,
}

/// A fixed invocation whose executable belongs to the reviewed closure.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RetainedInvocation {
    pub arguments: Vec<String>,
    pub program: PathBuf,
}

/// Inputs for staging a complete reviewed program closure beside earlier sets.
pub struct RetainedSetArgs<'a> {
    pub inventory: &'a Path,
    pub stage: &'a Path,
    pub retained_root: &'a Path,
    pub report: &'a Path,
    pub build_identity: &'a str,
    pub invocations: &'a [RetainedInvocation],
    pub store_format: &'a str,
    pub protocol: &'a str,
    pub runtime_prerequisites: &'a [String],
    pub lock_timeout: Duration,
}

/// Held installation maintenance bound to the named retained root and lock inode.
pub struct RetainedInstallationGuard {
    inner: filesystem::RetainedMaintenanceGuard,
    acquisition: Arc<()>,
}

/// Installation lock whose release failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallationLockRole {
    Maintenance,
}

impl InstallationLockRole {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Maintenance => "installation-maintenance",
        }
    }
}

/// A failed unlock, including any failure to close the local descriptor afterward.
#[derive(Debug)]
pub struct InstallationReleaseFailure {
    pub role: InstallationLockRole,
    pub unlock: std::io::Error,
    pub close: Option<std::io::Error>,
}

impl std::fmt::Display for InstallationReleaseFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "installation-maintenance guard unlock failed: {}",
            self.unlock
        )?;
        if let Some(close) = &self.close {
            write!(formatter, "; local descriptor close failed: {close}")?;
        }
        Ok(())
    }
}

impl RetainedInstallationGuard {
    /// Acquire bounded installation maintenance over a checked retained root.
    ///
    /// # Errors
    /// Refuses unsafe custody, a damaged lock, a timeout or changed root/lock identity.
    pub fn acquire(retained_root: &Path, timeout: Duration) -> Result<Self> {
        Ok(Self {
            inner: filesystem::RetainedMaintenanceGuard::acquire(retained_root, timeout)?,
            acquisition: Arc::new(()),
        })
    }

    /// Check that the stable names still identify this guard's held root and lock.
    ///
    /// # Errors
    /// Refuses a replaced or unavailable root or installation lock.
    pub fn check_held(&self) -> Result<()> {
        self.inner.check_held()
    }

    /// Consume the held guard and report an installation-lock unlock failure.
    ///
    /// # Errors
    /// Reports the operating-system unlock cause; failure does not prove release.
    pub fn release(self) -> std::result::Result<(), InstallationReleaseFailure> {
        self.inner.release()
    }

    /// Release after an operation, retaining both an earlier error and a release error.
    ///
    /// # Errors
    /// Reports either failure and names the phase completed before release.
    pub fn finish<T>(self, result: Result<T>, completed_phase: &str) -> Result<T> {
        let release = self.release();
        match (result, release) {
            (Ok(value), Ok(())) => Ok(value),
            (Err(primary), Ok(())) => Err(primary),
            (Ok(_), Err(release)) => Err(format!(
                "{release}; completed phase: {completed_phase}; examine remaining maintenance state before another maintenance operation"
            )),
            (Err(primary), Err(release)) => Err(format!(
                "{primary}; {release}; completed phase: {completed_phase}; examine remaining maintenance state before another maintenance operation"
            )),
        }
    }

    const fn root(&self) -> &File {
        self.inner.root()
    }

    fn root_path(&self) -> &Path {
        self.inner.root_path()
    }
}

/// Observed result of an owner-side selection directory establishment.
#[derive(Debug, PartialEq, Eq)]
pub struct SelectionDirectoryReport {
    pub path: PathBuf,
    pub owner: u32,
    pub mode: u32,
    pub created: bool,
}

/// The class of an establishment refusal, independent of display text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionDirectoryErrorKind {
    InvalidHome,
    Custody,
}

/// A selection-directory establishment refusal with its failing check.
#[derive(Debug)]
pub struct SelectionDirectoryError {
    kind: SelectionDirectoryErrorKind,
    detail: String,
}

impl SelectionDirectoryError {
    #[must_use]
    pub const fn kind(&self) -> SelectionDirectoryErrorKind {
        self.kind
    }

    const fn invalid_home(detail: String) -> Self {
        Self {
            kind: SelectionDirectoryErrorKind::InvalidHome,
            detail,
        }
    }
}

impl From<String> for SelectionDirectoryError {
    fn from(detail: String) -> Self {
        Self {
            kind: SelectionDirectoryErrorKind::Custody,
            detail,
        }
    }
}

impl std::fmt::Display for SelectionDirectoryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.detail)
    }
}

/// Establish the fixed owner-wide selection directory derived from this process's HOME.
#[derive(Debug, Parser)]
#[command(name = "superloop-install selection-root-establish")]
pub struct SelectionRootEstablishArgs {}

/// Establish the deployment owner's derived selection directory once.
/// Missing intermediate directories are owner-private; existing directories are not modified.
///
/// # Errors
/// Refuses an unsafe owner home, replaceable ancestor, linked component or wrong root mode.
pub fn establish_owner_selection_directory(
    owner_home: &Path,
) -> std::result::Result<SelectionDirectoryReport, SelectionDirectoryError> {
    filesystem::establish_selection_directory(owner_home)
}

/// List retained candidates without changing the retained root.
#[derive(Debug, Parser)]
#[command(name = "superloop-install retained-list")]
pub struct RetainedListArgs {
    #[arg(long)]
    pub retained_root: PathBuf,
}

/// Verify one retained candidate against its carried inventory.
#[derive(Debug, Parser)]
#[command(name = "superloop-install retained-verify")]
pub struct RetainedVerifyArgs {
    #[arg(long)]
    pub retained_root: PathBuf,
    #[arg(long)]
    pub set: String,
}

/// Enumeration is read-only and records historical observations, not fresh checks.
///
/// # Errors
/// Refuses an unsafe or unavailable retained root.
pub fn retained_list(args: &RetainedListArgs) -> Result<String> {
    let root = filesystem::directory(&args.retained_root)?;
    let mut output = String::new();
    let mut published = 0_usize;
    let mut incomplete = 0_usize;
    let mut damaged = 0_usize;
    for name in filesystem::directory_entries(&root)? {
        if name == ".installation-maintenance.lock" {
            continue;
        }
        let display = name
            .to_str()
            .map_or_else(
                || serde_json::to_string(name.as_encoded_bytes()),
                serde_json::to_string,
            )
            .map_err(|error| error.to_string())?;
        if name.as_encoded_bytes().starts_with(b".retained-") {
            incomplete += 1;
            writeln!(output, "candidate name={display} status=incomplete-private check=unpublished-private-sibling")
                .map_err(|error| error.to_string())?;
            continue;
        }
        let check = name
            .to_str()
            .ok_or_else(|| "candidate name is not UTF-8".to_string())
            .and_then(|identity| inspect_retained(&root, &args.retained_root, identity, false));
        match check {
            Ok(report) => {
                published += 1;
                writeln!(output, "candidate name={display} status=published-staged set={} recorded_bytes={} recorded_prerequisites={} format={:?} protocol={:?}", report.set_identity, report.byte_verification, report.prerequisite_verification, report.store_format, report.protocol)
                    .map_err(|error| error.to_string())?;
            }
            Err(error) => {
                damaged += 1;
                let check = serde_json::to_string(&error).map_err(|error| error.to_string())?;
                writeln!(output, "candidate name={display} status=damaged failed_check={check}; ask the deployment owner to inspect it under maintenance")
                    .map_err(|error| error.to_string())?;
            }
        }
    }
    writeln!(
        output,
        "retained-list published={published} incomplete={incomplete} damaged={damaged}"
    )
    .map_err(|error| error.to_string())?;
    output.push_str("limits: listing reads recorded staging metadata only; it proves no fresh payload or runtime check, installation, selection or retirement eligibility\n");
    Ok(output)
}

/// Verify one retained wrapper's carried bindings and every payload byte, read-only.
///
/// # Errors
/// Refuses a damaged wrapper or a name that does not match its descriptor identity.
pub fn retained_verify(args: &RetainedVerifyArgs) -> Result<String> {
    let root = filesystem::directory(&args.retained_root)?;
    if !full_lower_hex(&args.set) {
        return Err("set ID is not a full lowercase identity; run retained-list to inspect published candidates".into());
    }
    let wrapper = args.retained_root.join(&args.set);
    let candidate = filesystem::optional_directory(&root, Path::new(&args.set)).map_err(|error| {
        format!("retained set {} failed check: {error}; ask the deployment owner to inspect it under maintenance", wrapper.display())
    })?;
    if candidate.is_none() {
        return Err("set ID is absent from the retained root; run retained-list to inspect published candidates".into());
    }
    let report = inspect_retained(&root, &args.retained_root, &args.set, true).map_err(|error| {
        format!("retained set {} failed check: {error}; ask the deployment owner to inspect it under maintenance", wrapper.display())
    })?;
    let invocations =
        serde_json::to_string(&report.invocations).map_err(|error| error.to_string())?;
    let prerequisites =
        serde_json::to_string(&report.runtime_prerequisites).map_err(|error| error.to_string())?;
    Ok(format!(
        "retained-verify set={} inventory_sha256={} build_identity={:?} format={:?} protocol={:?} files={} byte_verification=verified runtime_prerequisites=unverified\ninvocations={invocations} prerequisites={prerequisites}\nlimits: verification compares this set with its carried inventory; it proves no independent review approval, runtime compatibility, installation, selection or retirement eligibility\n",
        report.set_identity,
        report.inventory_sha256,
        report.build_identity,
        report.store_format,
        report.protocol,
        report.file_count
    ))
}

fn inspect_retained(
    root: &File,
    root_path: &Path,
    identity: &str,
    full: bool,
) -> Result<RetainedSetReport> {
    inspect_retained_with_descriptor(root, root_path, identity, full)
        .map(|inspected| inspected.report)
}

struct InspectedRetainedSet {
    report: RetainedSetReport,
    descriptor: RetainedSetDescriptor,
    inventory: Inventory,
    inventory_file: File,
    wrapper: File,
}

fn inspect_retained_with_descriptor(
    root: &File,
    root_path: &Path,
    identity: &str,
    full: bool,
) -> Result<InspectedRetainedSet> {
    if !full_lower_hex(identity) {
        return Err("published wrapper name must be a full lowercase set identity".into());
    }
    let wrapper = filesystem::optional_directory(root, Path::new(identity))?
        .ok_or("published wrapper is absent")?;
    let filesystem::RetainedMetadata {
        inventory_file,
        inventory_bytes,
        descriptor_bytes,
        report_bytes,
    } = filesystem::retained_metadata(&wrapper)?;
    let inventory: Inventory = serde_json::from_slice(&inventory_bytes)
        .map_err(|error| format!("read carried inventory: {error}"))?;
    inventory_validate(&inventory)?;
    let descriptor = canonical_descriptor(&descriptor_bytes, &inventory)?;
    if descriptor.inventory_sha256 != filesystem::digest(&inventory_bytes) {
        return Err("descriptor inventory digest differs from carried exact bytes".into());
    }
    if set_identity(&descriptor_bytes) != identity {
        return Err("wrapper name differs from framed descriptor identity".into());
    }
    let report: RetainedSetReport = serde_json::from_slice(&report_bytes)
        .map_err(|error| format!("read staging report: {error}"))?;
    if serde_json::to_vec(&report).map_err(|error| error.to_string())? != report_bytes {
        return Err("staging report is not canonical JSON".into());
    }
    let expected = RetainedSetReport {
        build_identity: descriptor.build_identity.clone(),
        byte_verification: "verified".into(),
        file_count: inventory.files.len(),
        inventory_sha256: descriptor.inventory_sha256.clone(),
        invocations: descriptor.invocations.clone(),
        outcome: "staged".into(),
        prerequisite_verification: "unverified".into(),
        protocol: descriptor.protocol.clone(),
        repository: inventory.repository.clone(),
        retained_directory: root_path.join(identity),
        runtime_prerequisites: descriptor.runtime_prerequisites.clone(),
        schema: 1,
        set_identity: identity.into(),
        source_commit: inventory.source_commit.clone(),
        store_format: descriptor.store_format.clone(),
    };
    if report != expected {
        return Err("staging report differs from carried descriptor or inventory".into());
    }
    if full && filesystem::retained_payload(&wrapper)? != inventory.files {
        return Err("retained payload differs from carried inventory bytes or modes".into());
    }
    filesystem::named_directory_still_matches(root, Path::new(identity), &wrapper)?;
    Ok(InspectedRetainedSet {
        report,
        descriptor,
        inventory,
        inventory_file,
        wrapper,
    })
}

/// A canonical descriptor binds the reviewed inventory and fixed invocation contract.
#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct RetainedSetDescriptor {
    build_identity: String,
    /// Full SHA-256 of the exact reviewed inventory file bytes. The protected
    /// selection or conversion record supplies the independent expected reference.
    inventory_sha256: String,
    invocations: Vec<RetainedInvocation>,
    protocol: String,
    runtime_prerequisites: Vec<String>,
    schema: u32,
    store_format: String,
}

/// Expected identity and exact reviewed inventory digest for installation verification.
#[derive(Debug, Parser)]
#[command(name = "superloop-install retained-install-verify")]
pub struct RetainedInstallVerifyArgs {
    #[arg(long)]
    pub retained_root: PathBuf,
    #[arg(long)]
    pub set: String,
    #[arg(long)]
    pub inventory_sha256: String,
}

/// Context observed by the installer, not supplied by an operator flag.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct PrerequisiteContext {
    pub process_id: u32,
    pub effective_user_id: u32,
}

impl PrerequisiteContext {
    /// Observe the current installer process.
    #[must_use]
    pub fn current() -> Self {
        Self {
            process_id: std::process::id(),
            effective_user_id: nix::unistd::Uid::effective().as_raw(),
        }
    }
}

/// A check result is tied to one declared description and observed context.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PrerequisiteStatus {
    Passed,
    Failed,
    Unsupported,
}

/// One current-invocation prerequisite observation.
#[derive(Debug, Serialize)]
pub struct PrerequisiteResult {
    pub position: usize,
    pub description: String,
    pub check_name: String,
    pub observation: String,
    pub context: PrerequisiteContext,
    pub status: PrerequisiteStatus,
}

/// Injected checks see the verified descriptor and expected reference; descriptions are data.
pub trait RuntimePrerequisiteChecker {
    fn implementation(&self) -> &'static str;
    fn check(
        &self,
        set: &str,
        inventory_sha256: &str,
        descriptor: &RetainedDescriptorView<'_>,
        context: &PrerequisiteContext,
        position: usize,
        description: &str,
    ) -> PrerequisiteResult;
}

/// Validated descriptor facts available to a checker under the held guard.
pub struct RetainedDescriptorView<'a> {
    pub build_identity: &'a str,
    pub invocations: &'a [RetainedInvocation],
    pub store_format: &'a str,
    pub protocol: &'a str,
    pub runtime_prerequisites: &'a [String],
}

/// Conservative production implementation until reviewed recognizers exist.
pub struct ProductionPrerequisiteChecker;

impl RuntimePrerequisiteChecker for ProductionPrerequisiteChecker {
    fn implementation(&self) -> &'static str {
        "superloop-install-production-v1"
    }

    fn check(
        &self,
        _set: &str,
        _inventory_sha256: &str,
        _descriptor: &RetainedDescriptorView<'_>,
        context: &PrerequisiteContext,
        position: usize,
        description: &str,
    ) -> PrerequisiteResult {
        PrerequisiteResult {
            position,
            description: description.into(),
            check_name: "no-reviewed-recognizer".into(),
            observation: "no reviewed production recognizer for this description and context"
                .into(),
            context: context.clone(),
            status: PrerequisiteStatus::Unsupported,
        }
    }
}

/// Per-set byte and runtime evidence prepared during one installation acquisition.
///
/// The retained-root path is bound to the held root identity by the acquisition
/// token; every view rechecks that identity through its guard. The owned data can
/// be kept beside the guard but yields a publication view only for that same
/// uninterrupted acquisition.
#[derive(Debug)]
pub struct PreparedRetainedSet {
    acquisition: Weak<()>,
    retained_root: PathBuf,
    reference: ProgramSetRef,
    format: String,
    protocol: String,
    invocations: Vec<InvocationIdentity>,
    file_count: usize,
    checker_implementation: &'static str,
    context: PrerequisiteContext,
    prerequisite_results: Vec<PrerequisiteResult>,
}

/// Short-lived access to prepared data, tied to the guard that checked it.
pub struct HeldPreparedSet<'g> {
    guard: &'g RetainedInstallationGuard,
    data: &'g PreparedRetainedSet,
}

/// Reason a prepared set cannot lend evidence through a guard.
#[derive(Debug)]
pub enum PreparedViewFailure {
    /// The held root, lock or acquisition binding is unavailable or changed.
    Guard(String),
    /// The requested reference differs from the prepared evidence.
    Evidence(String),
}

impl std::fmt::Display for PreparedViewFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Guard(cause) | Self::Evidence(cause) => formatter.write_str(cause),
        }
    }
}

impl PreparedRetainedSet {
    /// Borrow the prepared set only through its original, still-held acquisition.
    ///
    /// # Errors
    /// Refuses a different or released guard, changed root or lock, or wrong reference.
    pub fn view<'g>(
        &'g self,
        guard: &'g RetainedInstallationGuard,
        reference: &ProgramSetRef,
    ) -> std::result::Result<HeldPreparedSet<'g>, PreparedViewFailure> {
        guard.check_held().map_err(PreparedViewFailure::Guard)?;
        let same_acquisition = self
            .acquisition
            .upgrade()
            .is_some_and(|acquisition| Arc::ptr_eq(&acquisition, &guard.acquisition));
        if !same_acquisition || self.retained_root != guard.root_path() {
            return Err(PreparedViewFailure::Guard(
                "prepared set belongs to another or released installation guard".into(),
            ));
        }
        if &self.reference != reference {
            return Err(PreparedViewFailure::Evidence(
                "prepared set differs from requested set identity or inventory digest".into(),
            ));
        }
        Ok(HeldPreparedSet { guard, data: self })
    }
}

impl HeldPreparedSet<'_> {
    fn check_held(&self) -> std::result::Result<(), PreparedViewFailure> {
        self.guard.check_held().map_err(PreparedViewFailure::Guard)
    }

    /// Return the exact types consumed by the selection descriptor constructor.
    /// No wrapper scan, prerequisite check or lock acquisition occurs here.
    ///
    /// # Errors
    /// Refuses a changed retained-root or installation-lock identity.
    pub fn descriptor_parts(
        &self,
    ) -> std::result::Result<
        (ProgramSetRef, String, String, Vec<InvocationIdentity>),
        PreparedViewFailure,
    > {
        self.check_held()?;
        Ok((
            self.data.reference.clone(),
            self.data.format.clone(),
            self.data.protocol.clone(),
            self.data.invocations.clone(),
        ))
    }

    /// # Errors
    /// Refuses a changed retained-root or installation-lock identity.
    pub fn retained_root(&self) -> std::result::Result<&Path, PreparedViewFailure> {
        self.check_held()?;
        Ok(&self.data.retained_root)
    }

    /// # Errors
    /// Refuses a changed retained-root or installation-lock identity.
    pub fn checked_file_count(&self) -> std::result::Result<usize, PreparedViewFailure> {
        self.check_held()?;
        Ok(self.data.file_count)
    }

    /// # Errors
    /// Refuses a changed retained-root or installation-lock identity.
    pub fn checker_implementation(&self) -> std::result::Result<&'static str, PreparedViewFailure> {
        self.check_held()?;
        Ok(self.data.checker_implementation)
    }

    /// # Errors
    /// Refuses a changed retained-root or installation-lock identity.
    pub fn context(&self) -> std::result::Result<&PrerequisiteContext, PreparedViewFailure> {
        self.check_held()?;
        Ok(&self.data.context)
    }

    /// # Errors
    /// Refuses a changed retained-root or installation-lock identity.
    pub fn prerequisite_results(
        &self,
    ) -> std::result::Result<&[PrerequisiteResult], PreparedViewFailure> {
        self.check_held()?;
        Ok(&self.data.prerequisite_results)
    }
}

/// Held inventory and directory capabilities checked for one selected set.
/// These handles are retained from admission's own metadata and custody checks.
#[derive(Debug)]
pub struct AdmissionInventoryEvidence {
    reference: ProgramSetRef,
    retained_root: File,
    wrapper: File,
    inventory_file: File,
}

impl AdmissionInventoryEvidence {
    /// Exact selected reference checked against the held inventory bytes.
    #[must_use]
    pub const fn reference(&self) -> &ProgramSetRef {
        &self.reference
    }

    /// Held retained-root directory used for admission.
    #[must_use]
    pub const fn retained_root(&self) -> &File {
        &self.retained_root
    }

    /// Held wrapper directory beneath that root.
    #[must_use]
    pub const fn wrapper(&self) -> &File {
        &self.wrapper
    }

    /// The inventory file whose exact bytes admission checked.
    #[must_use]
    pub const fn inventory_file(&self) -> &File {
        &self.inventory_file
    }
}

/// File capabilities for one selected retained set, with exact invocation keys.
#[derive(Debug)]
pub struct AdmissionPinnedSet {
    evidence: AdmissionInventoryEvidence,
    programs: Vec<PinnedInvocation>,
}

impl AdmissionPinnedSet {
    /// Borrow the checked inventory and retained-directory capabilities.
    #[must_use]
    pub const fn inventory_evidence(&self) -> &AdmissionInventoryEvidence {
        &self.evidence
    }

    /// Resolve one complete program path and ordered fixed argument vector.
    ///
    /// # Errors
    /// Refuses a vector absent from the pinned descriptor.
    pub fn resolve(&self, requested: &InvocationIdentity) -> Result<&PinnedInvocation> {
        self.programs
            .iter()
            .find(|pin| pin.identity() == requested)
            .ok_or_else(|| "complete invocation vector is absent from the pinned set".into())
    }

    /// Resolve a path only when all its retained vectors agree on arguments.
    ///
    /// # Errors
    /// Refuses an absent path or distinct vectors sharing it.
    pub fn resolve_path(&self, path: &str) -> Result<&PinnedInvocation> {
        let mut matches = self
            .programs
            .iter()
            .filter(|pin| pin.identity().program == path);
        let first = matches
            .next()
            .ok_or("invocation path is absent from the pinned set")?;
        if matches.any(|pin| pin.identity().arguments != first.identity().arguments) {
            return Err("invocation path is ambiguous; use its complete fixed vector".into());
        }
        Ok(first)
    }

    /// Split the checked executable pins and owned inventory evidence.
    #[must_use]
    pub fn into_parts(self) -> (PinnedProgramSet, AdmissionInventoryEvidence) {
        let Self { evidence, programs } = self;
        (
            PinnedProgramSet::new(evidence.reference.clone(), programs),
            evidence,
        )
    }

    /// Hand the already checked executable handles to the selection's admission type.
    /// Selection's current type cannot yet carry the inventory evidence.
    #[must_use]
    pub fn into_selection_pins(self) -> PinnedProgramSet {
        self.into_parts().0
    }
}

/// Pin the selected retained inventory and every declared executable without
/// taking installation maintenance or hashing payload bytes on admission.
///
/// # Errors
/// Refuses a damaged wrapper, wrong reference, unsafe or changed custody,
/// or a required file whose identity, type or mode is unsuitable.
pub fn pin_retained_set(
    retained_root: &Path,
    reference: &ProgramSetRef,
) -> Result<AdmissionPinnedSet> {
    pin_retained_set_with(retained_root, reference, |_| {})
}

/// Resolve the protected set reference into checked executable capabilities.
/// The caller supplies the retained root from protected configuration.
#[derive(Debug)]
pub struct RetainedSetResolver {
    retained_root: PathBuf,
}

impl RetainedSetResolver {
    #[must_use]
    pub const fn new(retained_root: PathBuf) -> Self {
        Self { retained_root }
    }
}

impl ProgramSetResolver for RetainedSetResolver {
    fn pin(&self, reference: &ProgramSetRef) -> Result<PinnedProgramSet> {
        pin_retained_set(&self.retained_root, reference)
            .map(AdmissionPinnedSet::into_selection_pins)
    }
}

fn pin_retained_set_with(
    retained_root: &Path,
    reference: &ProgramSetRef,
    mut after_open: impl FnMut(&Path),
) -> Result<AdmissionPinnedSet> {
    if !full_lower_hex(&reference.identity) || !full_lower_hex(&reference.inventory_sha256) {
        return Err(
            "set identity and inventory digest must be full lowercase SHA-256 values".into(),
        );
    }
    let root = filesystem::directory(retained_root)?;
    let InspectedRetainedSet {
        report,
        descriptor,
        inventory,
        inventory_file,
        wrapper,
    } = inspect_retained_with_descriptor(&root, retained_root, &reference.identity, false)?;
    if report.inventory_sha256 != reference.inventory_sha256 {
        return Err("carried inventory digest differs from the selected reference".into());
    }
    if !SUPPORTED_INSTALL_FORMATS.contains(&descriptor.store_format.as_str()) {
        return Err("retained descriptor has an unknown store format".into());
    }
    let payload = filesystem::retained_payload_root(&wrapper)?;
    let needed: BTreeSet<PathBuf> = descriptor
        .invocations
        .iter()
        .map(|invocation| invocation.program.clone())
        .collect();
    let mut executables = BTreeMap::new();
    for entry in &inventory.files {
        if !needed.contains(&entry.destination) {
            continue;
        }
        let file = filesystem::pin_retained_file_with(&payload, entry, || {
            after_open(&entry.destination);
        })?;
        if entry.mode & 0o111 == 0 {
            return Err(format!(
                "retained invocation is not executable: {}",
                entry.destination.display()
            ));
        }
        executables.insert(entry.destination.clone(), file);
    }
    let programs = descriptor
        .invocations
        .into_iter()
        .map(|invocation| {
            let file = executables
                .get(&invocation.program)
                .ok_or("retained invocation has no checked executable")?
                .try_clone()
                .map_err(|error| format!("clone pinned executable: {error}"))?;
            Ok(PinnedInvocation::new(
                InvocationIdentity {
                    program: invocation
                        .program
                        .to_str()
                        .ok_or("retained invocation path is not UTF-8")?
                        .into(),
                    arguments: invocation.arguments,
                },
                file,
            ))
        })
        .collect::<Result<Vec<_>>>()?;
    filesystem::named_directory_still_matches(&root, Path::new(&reference.identity), &wrapper)?;
    filesystem::directory_still_matches_path(&root, retained_root)?;
    Ok(AdmissionPinnedSet {
        evidence: AdmissionInventoryEvidence {
            reference: reference.clone(),
            retained_root: root,
            wrapper,
            inventory_file,
        },
        programs,
    })
}

/// Prepare one retained set under an existing installation guard.
///
/// Each call checks full retained bytes and every declared runtime prerequisite.
/// Several sets may be prepared in one acquisition. The caller releases the guard
/// fallibly when its protected work ends.
///
/// # Errors
/// Refuses a changed guard, damaged closure, wrong reference or format, or a
/// failed, unsupported or mismatched prerequisite observation.
pub fn prepare_retained_set(
    guard: &RetainedInstallationGuard,
    reference: &ProgramSetRef,
    checker: &impl RuntimePrerequisiteChecker,
    context: &PrerequisiteContext,
) -> Result<PreparedRetainedSet> {
    if !full_lower_hex(&reference.identity) || !full_lower_hex(&reference.inventory_sha256) {
        return Err(
            "set identity and inventory digest must be full lowercase SHA-256 values".into(),
        );
    }
    guard.check_held()?;
    let InspectedRetainedSet {
        report: observed,
        descriptor,
        ..
    } = inspect_retained_with_descriptor(
        guard.root(),
        guard.root_path(),
        &reference.identity,
        true,
    )?;
    if observed.inventory_sha256 != reference.inventory_sha256 {
        return Err(
            "carried inventory digest differs from the independently expected digest".into(),
        );
    }
    if !SUPPORTED_INSTALL_FORMATS.contains(&descriptor.store_format.as_str()) {
        return Err(format!(
            "unknown descriptor store_format {}",
            descriptor.store_format
        ));
    }
    let view = RetainedDescriptorView {
        build_identity: &descriptor.build_identity,
        invocations: &descriptor.invocations,
        store_format: &descriptor.store_format,
        protocol: &descriptor.protocol,
        runtime_prerequisites: &descriptor.runtime_prerequisites,
    };
    let mut prerequisite_results = Vec::with_capacity(descriptor.runtime_prerequisites.len());
    for (position, description) in descriptor.runtime_prerequisites.iter().enumerate() {
        let result = checked_prerequisite_observation(
            checker,
            reference,
            &view,
            context,
            position,
            description,
        )?;
        prerequisite_results.push(result);
    }
    guard.check_held()?;
    if prerequisite_results
        .iter()
        .any(|result| result.status == PrerequisiteStatus::Failed)
    {
        return Err("runtime incompatibility: a declared prerequisite failed".into());
    }
    if prerequisite_results
        .iter()
        .any(|result| result.status == PrerequisiteStatus::Unsupported)
    {
        return Err("unsupported prerequisite: a reviewed production check is required".into());
    }
    let invocations = descriptor
        .invocations
        .into_iter()
        .map(|invocation| {
            Ok(InvocationIdentity {
                program: invocation
                    .program
                    .to_str()
                    .ok_or("retained invocation path is not UTF-8")?
                    .into(),
                arguments: invocation.arguments,
            })
        })
        .collect::<Result<Vec<_>>>()?;
    guard.check_held()?;
    Ok(PreparedRetainedSet {
        acquisition: Arc::downgrade(&guard.acquisition),
        retained_root: guard.root_path().to_path_buf(),
        reference: reference.clone(),
        format: descriptor.store_format,
        protocol: descriptor.protocol,
        invocations,
        file_count: observed.file_count,
        checker_implementation: checker.implementation(),
        context: context.clone(),
        prerequisite_results,
    })
}

/// Owned preparation for several sets under one uninterrupted installation guard.
/// Publication borrows this adapter only after every full-byte and runtime check.
pub struct RetainedSelectionAdapter {
    guard: RetainedInstallationGuard,
    prepared: Vec<PreparedRetainedSet>,
}

impl RetainedSelectionAdapter {
    #[must_use]
    pub const fn new(guard: RetainedInstallationGuard) -> Self {
        Self {
            guard,
            prepared: Vec::new(),
        }
    }

    /// Refresh one set's evidence in this acquisition.
    ///
    /// # Errors
    /// Refuses a damaged closure or failed or unsupported runtime check.
    pub fn prepare(
        &mut self,
        reference: &ProgramSetRef,
        checker: &impl RuntimePrerequisiteChecker,
        context: &PrerequisiteContext,
    ) -> Result<()> {
        self.prepared.retain(|entry| &entry.reference != reference);
        let prepared = prepare_retained_set(&self.guard, reference, checker, context)?;
        self.prepared.push(prepared);
        Ok(())
    }

    fn verify_set_after_check<'g>(
        &'g self,
        reference: &ProgramSetRef,
        after_check: impl FnOnce(),
    ) -> std::result::Result<VerifiedSetDescriptor<'g, Self>, MaintenanceCause> {
        let prepared = self
            .prepared
            .iter()
            .find(|entry| &entry.reference == reference);
        self.check_held()?;
        after_check();
        let Some(prepared) = prepared else {
            self.check_held()?;
            return Err(MaintenanceCause::SetUnavailable(
                "set has no prepared evidence in this installation acquisition".into(),
            ));
        };
        let parts = prepared
            .view(&self.guard, reference)
            .and_then(|view| view.descriptor_parts())
            .map_err(|error| match error {
                PreparedViewFailure::Guard(cause) => MaintenanceCause::Invalid(cause),
                PreparedViewFailure::Evidence(cause) => MaintenanceCause::SetUnavailable(cause),
            })?;
        VerifiedSetDescriptor::from_prepared(self, parts.0, parts.1, parts.2, parts.3)
    }
}

impl InstallationMaintenanceGuard for RetainedSelectionAdapter {
    fn check_held(&self) -> std::result::Result<(), MaintenanceCause> {
        self.guard.check_held().map_err(MaintenanceCause::Invalid)
    }

    fn verify_set<'g>(
        &'g self,
        reference: &ProgramSetRef,
    ) -> std::result::Result<VerifiedSetDescriptor<'g, Self>, MaintenanceCause> {
        self.verify_set_after_check(reference, || {})
    }

    fn release(self) -> std::result::Result<(), SelectionReleaseFailure> {
        RetainedInstallationGuard::release(self.guard).map_err(|failure| {
            let mut mapped = SelectionReleaseFailure::new(failure.unlock);
            if let Some(close) = failure.close {
                mapped = mapped.with_close_cause(close);
            }
            mapped
        })
    }
}

fn checked_prerequisite_observation(
    checker: &impl RuntimePrerequisiteChecker,
    reference: &ProgramSetRef,
    descriptor: &RetainedDescriptorView<'_>,
    context: &PrerequisiteContext,
    position: usize,
    description: &str,
) -> Result<PrerequisiteResult> {
    let result = checker.check(
        &reference.identity,
        &reference.inventory_sha256,
        descriptor,
        context,
        position,
        description,
    );
    if result.position != position
        || result.description != description
        || result.context != *context
    {
        return Err(
            "checker returned an observation for another prerequisite or execution context".into(),
        );
    }
    Ok(result)
}

/// Current observation, separate from the immutable staging report.
#[derive(Debug, Serialize)]
pub struct InstallationVerificationReport {
    pub operation: &'static str,
    pub outcome: &'static str,
    pub retained_root: PathBuf,
    pub wrapper_path: PathBuf,
    pub set_identity: String,
    pub inventory_sha256: String,
    pub repository: Option<String>,
    pub source_commit: Option<String>,
    pub build_identity: Option<String>,
    pub invocations: Vec<RetainedInvocation>,
    pub store_format: Option<String>,
    pub protocol: Option<String>,
    pub byte_verification: &'static str,
    pub file_count: Option<usize>,
    pub prerequisite_results: Vec<PrerequisiteResult>,
    pub prerequisite_verification: &'static str,
    pub declared_prerequisite_count: Option<usize>,
    pub installer_implementation: &'static str,
    pub checker_implementation: &'static str,
    /// Seconds since the Unix epoch, observed in UTC.
    pub observation_utc_unix_seconds: u64,
    pub elapsed_seconds: f64,
    pub failed_phase: Option<&'static str>,
    pub cause: Option<String>,
    pub completed_phase: Option<&'static str>,
    pub release_failure: Option<InstallationReleaseReport>,
    pub limits: &'static str,
}

/// A separate release refusal, preserving any earlier verification fault.
#[derive(Debug, Serialize)]
pub struct InstallationReleaseReport {
    pub phase: &'static str,
    pub role: &'static str,
    pub unlock_os_error: String,
    pub close_os_error: Option<String>,
    pub direction: &'static str,
}

/// Check a retained set under the held installation guard and release it fallibly.
/// The returned report is historical; it grants no reusable guard-bound evidence.
pub fn retained_install_verify_with(
    args: &RetainedInstallVerifyArgs,
    checker: &impl RuntimePrerequisiteChecker,
    context: &PrerequisiteContext,
    timeout: Duration,
) -> InstallationVerificationReport {
    retained_install_verify_with_acquire(
        args,
        checker,
        context,
        timeout,
        RetainedInstallationGuard::acquire,
    )
}

fn retained_install_verify_with_acquire(
    args: &RetainedInstallVerifyArgs,
    checker: &impl RuntimePrerequisiteChecker,
    context: &PrerequisiteContext,
    timeout: Duration,
    acquire: impl FnOnce(&Path, Duration) -> Result<RetainedInstallationGuard>,
) -> InstallationVerificationReport {
    let started = Instant::now();
    let mut report = InstallationVerificationReport {
        operation: "retained-install-verify",
        outcome: "failed",
        retained_root: args.retained_root.clone(),
        wrapper_path: args.retained_root.join(&args.set),
        set_identity: args.set.clone(),
        inventory_sha256: args.inventory_sha256.clone(),
        repository: None,
        source_commit: None,
        build_identity: None,
        invocations: Vec::new(),
        store_format: None,
        protocol: None,
        byte_verification: "unverified",
        file_count: None,
        prerequisite_results: Vec::new(),
        prerequisite_verification: "unverified",
        declared_prerequisite_count: None,
        installer_implementation: env!("CARGO_PKG_VERSION"),
        checker_implementation: checker.implementation(),
        observation_utc_unix_seconds: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_secs()),
        elapsed_seconds: 0.0,
        failed_phase: None,
        cause: None,
        completed_phase: None,
        release_failure: None,
        limits: "No selection or registration changed; no retirement eligibility was established. Empty prerequisites mean zero declared checks, not a comprehensive runtime survey. This observation does not prove participant dispatch, service drainage, application behaviour, or continuing compatibility.",
    };
    if !full_lower_hex(&args.set) || !full_lower_hex(&args.inventory_sha256) {
        report.failed_phase = Some("reference");
        report.cause = Some("set identity and inventory digest must be full lowercase SHA-256 values; obtain the expected reference from reviewed deployment inputs".into());
    } else {
        match acquire(&args.retained_root, timeout) {
            Err(error) => {
                report.failed_phase = Some("guard-acquire");
                report.cause = Some(error);
            }
            Ok(guard) => {
                let check = verify_under_guard(&guard, args, checker, context, &mut report);
                let release = guard.release();
                if let Err(error) = check {
                    if report.failed_phase.is_none() {
                        report.failed_phase = Some("retained-closure");
                    }
                    report.cause = Some(error);
                }
                if let Err(error) = release {
                    if report.failed_phase.is_none() {
                        report.failed_phase = Some("guard-release");
                        report.cause = Some(error.to_string());
                    }
                    report.release_failure = Some(InstallationReleaseReport {
                        phase: "guard-release",
                        role: error.role.as_str(),
                        unlock_os_error: error.unlock.to_string(),
                        close_os_error: error.close.map(|cause| cause.to_string()),
                        direction: "examine remaining maintenance state before another maintenance operation",
                    });
                } else if report.cause.is_none() {
                    report.outcome = "verified";
                }
            }
        }
    }
    report.elapsed_seconds = started.elapsed().as_secs_f64();
    report
}

fn verify_under_guard(
    guard: &RetainedInstallationGuard,
    args: &RetainedInstallVerifyArgs,
    checker: &impl RuntimePrerequisiteChecker,
    context: &PrerequisiteContext,
    report: &mut InstallationVerificationReport,
) -> Result<()> {
    report.failed_phase = Some("guard-check");
    guard.check_held()?;
    report.completed_phase = Some("guard-held");
    let root = guard.root();
    report.failed_phase = Some("retained-closure");
    let InspectedRetainedSet {
        report: observed,
        descriptor,
        ..
    } = inspect_retained_with_descriptor(
        root,
        &args.retained_root,
        &args.set,
        true,
    )
    .map_err(|error| {
        format!("{error}; ask deployment maintenance to inspect and restore the retained wrapper from reviewed evidence")
    })?;
    report.completed_phase = Some("retained-closure");
    report.byte_verification = "verified";
    report.file_count = Some(observed.file_count);
    report.repository = Some(observed.repository);
    report.source_commit = Some(observed.source_commit);
    report.build_identity = Some(descriptor.build_identity.clone());
    report.invocations.clone_from(&descriptor.invocations);
    report.store_format = Some(descriptor.store_format.clone());
    report.protocol = Some(descriptor.protocol.clone());
    report.declared_prerequisite_count = Some(descriptor.runtime_prerequisites.len());
    report.failed_phase = Some("reference");
    if observed.inventory_sha256 != args.inventory_sha256 {
        return Err(
            "carried inventory digest differs from the independently expected digest".into(),
        );
    }
    report.completed_phase = Some("reference");
    report.failed_phase = Some("descriptor-format");
    if !SUPPORTED_INSTALL_FORMATS.contains(&descriptor.store_format.as_str()) {
        return Err(format!(
            "unknown descriptor store_format {}; ask deployment maintenance to check the reviewed target format",
            descriptor.store_format
        ));
    }
    report.completed_phase = Some("descriptor-format");
    report.failed_phase = Some("prerequisite-observation");
    let view = RetainedDescriptorView {
        build_identity: &descriptor.build_identity,
        invocations: &descriptor.invocations,
        store_format: &descriptor.store_format,
        protocol: &descriptor.protocol,
        runtime_prerequisites: &descriptor.runtime_prerequisites,
    };
    let reference = ProgramSetRef {
        identity: args.set.clone(),
        inventory_sha256: args.inventory_sha256.clone(),
    };
    for (position, description) in descriptor.runtime_prerequisites.iter().enumerate() {
        let result = checked_prerequisite_observation(
            checker,
            &reference,
            &view,
            context,
            position,
            description,
        )?;
        report.prerequisite_results.push(result);
    }
    report.failed_phase = Some("guard-check");
    guard.check_held()?;
    report.completed_phase = Some("prerequisite-observations");
    if report
        .prerequisite_results
        .iter()
        .any(|result| result.status == PrerequisiteStatus::Failed)
    {
        report.prerequisite_verification = "failed";
        report.failed_phase = Some("prerequisite-failed");
        return Err(
            "runtime incompatibility: resolve the named failed check and rerun verification".into(),
        );
    }
    if report
        .prerequisite_results
        .iter()
        .any(|result| result.status == PrerequisiteStatus::Unsupported)
    {
        report.failed_phase = Some("prerequisite-unsupported");
        return Err("unsupported prerequisite: ask deployment maintenance for a supported production check for the exact description and context".into());
    }
    report.prerequisite_verification = "verified";
    report.failed_phase = None;
    report.completed_phase = Some("installation-verification");
    Ok(())
}

/// Immutable evidence of a published candidate, not present serving eligibility.
#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RetainedSetReport {
    pub build_identity: String,
    pub byte_verification: String,
    pub file_count: usize,
    /// Full SHA-256 of the exact reviewed inventory file bytes, compared with
    /// an independently protected selection or conversion reference.
    pub inventory_sha256: String,
    pub invocations: Vec<RetainedInvocation>,
    pub outcome: String,
    pub prerequisite_verification: String,
    pub protocol: String,
    pub repository: String,
    pub retained_directory: PathBuf,
    pub runtime_prerequisites: Vec<String>,
    pub schema: u32,
    /// Full SHA-256 of the domain, zero byte and canonical descriptor bytes.
    /// The protected selection or conversion record supplies the independent
    /// expected reference; self-consistency alone grants no authority.
    pub set_identity: String,
    pub source_commit: String,
    pub store_format: String,
}

fn full_lower_hex(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn validate_descriptor(descriptor: &RetainedSetDescriptor, inventory: &Inventory) -> Result<()> {
    if descriptor.schema != 1
        || !full_lower_hex(&descriptor.inventory_sha256)
        || descriptor.build_identity.trim().is_empty()
        || descriptor.store_format.trim().is_empty()
        || descriptor.protocol.trim().is_empty()
        || descriptor.invocations.is_empty()
        || descriptor
            .runtime_prerequisites
            .iter()
            .any(|item| item.trim().is_empty())
    {
        return Err("retained set descriptor has invalid fields".into());
    }
    for invocation in &descriptor.invocations {
        filesystem::relative(&invocation.program)?;
        match inventory
            .files
            .iter()
            .find(|entry| entry.destination == invocation.program)
        {
            None => {
                return Err(format!(
                    "invocation executable absent from reviewed inventory: {}",
                    invocation.program.display()
                ));
            }
            Some(entry) if entry.mode & 0o111 == 0 => {
                return Err(format!(
                    "invocation target is not executable in reviewed inventory: {}",
                    invocation.program.display()
                ));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

fn canonical_descriptor(bytes: &[u8], inventory: &Inventory) -> Result<RetainedSetDescriptor> {
    let descriptor: RetainedSetDescriptor = serde_json::from_slice(bytes)
        .map_err(|error| format!("read retained set descriptor: {error}"))?;
    validate_descriptor(&descriptor, inventory)?;
    if serde_json::to_vec(&descriptor).map_err(|error| error.to_string())? != bytes {
        return Err("retained set descriptor is not canonical JSON".into());
    }
    Ok(descriptor)
}

fn set_identity(descriptor_bytes: &[u8]) -> String {
    let mut framed = b"superloop-retained-program-set-v1\0".to_vec();
    framed.extend_from_slice(descriptor_bytes);
    filesystem::digest(&framed)
}

/// Stage a reviewed closure under the installation owner's maintenance lock.
///
/// The caller supplies the complete private executable and data staging tree, fixed
/// invocation vectors and external prerequisites. This operation checks every staged
/// file against its independently captured inventory, copies to a private sibling,
/// verifies that sibling, then publishes it without replacing an earlier set.
///
/// # Errors
/// Refuses unsafe custody, incomplete or changed inventory, invalid invocation
/// targets, lock timeout, conflicting published sets or report publication failure.
pub fn stage_retained_set(args: &RetainedSetArgs<'_>) -> Result<RetainedSetReport> {
    stage_retained_set_with_acquire(args, RetainedInstallationGuard::acquire)
}

fn stage_retained_set_with_acquire(
    args: &RetainedSetArgs<'_>,
    acquire: impl FnOnce(&Path, Duration) -> Result<RetainedInstallationGuard>,
) -> Result<RetainedSetReport> {
    let inventory_bytes = filesystem::read_file_bytes(args.inventory)?;
    let expected: Inventory = serde_json::from_slice(&inventory_bytes)
        .map_err(|error| format!("read inventory {}: {error}", args.inventory.display()))?;
    inventory_validate(&expected)?;
    let staged_path = staged_root(args.stage, &expected.prefix)?;
    filesystem::absolute(args.retained_root)?;
    if staged_path.starts_with(args.retained_root) || args.retained_root.starts_with(&staged_path) {
        return Err("staging and retained roots must be separate".into());
    }
    outside(args.report, &[&staged_path, args.retained_root])?;
    let descriptor = RetainedSetDescriptor {
        build_identity: args.build_identity.into(),
        inventory_sha256: filesystem::digest(&inventory_bytes),
        invocations: args.invocations.to_vec(),
        protocol: args.protocol.into(),
        runtime_prerequisites: args.runtime_prerequisites.to_vec(),
        schema: 1,
        store_format: args.store_format.into(),
    };
    validate_descriptor(&descriptor, &expected)?;
    let descriptor_bytes = serde_json::to_vec(&descriptor).map_err(|error| error.to_string())?;
    canonical_descriptor(&descriptor_bytes, &expected)?;
    let identity = set_identity(&descriptor_bytes);
    let staged = filesystem::directory(&staged_path)?;
    let actual = filesystem::inventory(&staged, Path::new(""))?;
    if actual != expected.files {
        return Err("staged closure differs from reviewed inventory".into());
    }
    let guard = acquire(args.retained_root, args.lock_timeout)?;
    let mut completed_phase = "reviewed source verification";
    let result = (|| {
        let retained = guard.root();
        let destination = args.retained_root.join(&identity);
        let report = RetainedSetReport {
            build_identity: descriptor.build_identity.clone(),
            byte_verification: "verified".into(),
            file_count: expected.files.len(),
            inventory_sha256: descriptor.inventory_sha256.clone(),
            invocations: descriptor.invocations.clone(),
            outcome: "staged".into(),
            prerequisite_verification: "unverified".into(),
            protocol: descriptor.protocol.clone(),
            repository: expected.repository.clone(),
            retained_directory: destination.clone(),
            runtime_prerequisites: descriptor.runtime_prerequisites.clone(),
            schema: 1,
            set_identity: identity.clone(),
            source_commit: expected.source_commit.clone(),
            store_format: descriptor.store_format,
        };
        let report_bytes = serde_json::to_vec(&report).map_err(|error| error.to_string())?;
        if let Some(existing) = filesystem::optional_directory(retained, Path::new(&identity))? {
            filesystem::verify_retained_wrapper(
                &existing,
                &expected.files,
                &inventory_bytes,
                &descriptor_bytes,
                &report_bytes,
            )
            .map_err(|error| {
                format!(
                    "retained set {} cannot be verified: {error}; ask the deployment owner to restore it from reviewed evidence under maintenance",
                    destination.display()
                )
            })?;
            completed_phase = "existing wrapper verification";
        } else {
            filesystem::publish_retained_copy(
                retained,
                &staged,
                &expected.files,
                &identity,
                &inventory_bytes,
                &descriptor_bytes,
                &report_bytes,
            )?;
            completed_phase = "retained wrapper publication";
        }
        guard.check_held()?;
        filesystem::publish(args.report, &report)?;
        completed_phase = "staging report publication";
        Ok(report)
    })();
    guard.finish(result, completed_phase)
}

#[derive(Debug, Serialize)]
struct Retired {
    destination: PathBuf,
    recovery: PathBuf,
    sha256: String,
    outcome: &'static str,
}

#[derive(Debug, Serialize)]
struct Report {
    schema: u32,
    repository: String,
    old_source_commit: String,
    new_source_commit: String,
    prefix: PathBuf,
    planned: Vec<Retired>,
    changes: Vec<Retired>,
    already_retired: Vec<Retired>,
    conflict: Option<String>,
}

fn inventory_validate(inventory: &Inventory) -> Result<()> {
    if inventory.schema != 1 || inventory.repository.trim().is_empty() {
        return Err("inventory schema or repository identity is invalid".into());
    }
    if ![40, 64].contains(&inventory.source_commit.len())
        || !inventory
            .source_commit
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("inventory source_commit must be a full lowercase Git object ID".into());
    }
    filesystem::absolute(&inventory.prefix)?;
    let mut names = BTreeSet::new();
    for entry in &inventory.files {
        filesystem::relative(&entry.destination)?;
        if !names.insert(&entry.destination) {
            return Err(format!(
                "duplicate inventory destination: {}",
                entry.destination.display()
            ));
        }
        if entry.sha256.len() != 64
            || !entry
                .sha256
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(format!(
                "inventory requires a full SHA-256: {}",
                entry.destination.display()
            ));
        }
        if entry.mode & !0o777 != 0 || entry.mode & 0o022 != 0 {
            return Err(format!(
                "unsafe inventory mode: {}",
                entry.destination.display()
            ));
        }
    }
    Ok(())
}

fn staged_root(stage: &Path, prefix: &Path) -> Result<PathBuf> {
    filesystem::absolute(stage)?;
    filesystem::absolute(prefix)?;
    if stage == Path::new("/") {
        return Err("stage must be a separate staging directory".into());
    }
    Ok(stage.join(
        prefix
            .strip_prefix("/")
            .map_err(|error| error.to_string())?,
    ))
}

fn outside(report: &Path, roots: &[&Path]) -> Result<()> {
    filesystem::absolute(report)?;
    if roots.iter().any(|root| report.starts_with(root)) {
        return Err("report must be outside the managed prefix and recovery bytes".into());
    }
    Ok(())
}

/// Write a durable inventory of regular, exclusively linked staged files.
///
/// # Errors
/// Refuses unsafe paths, links, ownership, concurrent source changes or report publication failure.
pub fn inventory(args: &InventoryArgs) -> Result<usize> {
    let root = staged_root(&args.stage, &args.prefix)?;
    outside(&args.report, &[&root])?;
    let directory = filesystem::directory(&root)?;
    let mut inventory = Inventory {
        schema: 1,
        repository: args.repository.clone(),
        source_commit: args.source_commit.clone(),
        prefix: args.prefix.clone(),
        files: filesystem::inventory(&directory, Path::new(""))?,
    };
    inventory
        .files
        .sort_by(|left, right| left.destination.cmp(&right.destination));
    inventory_validate(&inventory)?;
    filesystem::publish(&args.report, &inventory)?;
    Ok(inventory.files.len())
}

fn read_inventory(path: &Path) -> Result<Inventory> {
    let inventory = serde_json::from_reader(filesystem::read_file(path)?)
        .map_err(|error| format!("read inventory {}: {error}", path.display()))?;
    inventory_validate(&inventory)?;
    Ok(inventory)
}

fn candidates<'a>(
    old: &'a Inventory,
    new: &Inventory,
    requested: &[PathBuf],
) -> Result<Vec<&'a Entry>> {
    let current: BTreeSet<_> = new.files.iter().map(|entry| &entry.destination).collect();
    let old_names: BTreeMap<_, _> = old
        .files
        .iter()
        .map(|entry| (&entry.destination, entry))
        .collect();
    if requested.is_empty() {
        return Ok(old
            .files
            .iter()
            .filter(|entry| !current.contains(&entry.destination))
            .collect());
    }
    let mut selected = BTreeSet::new();
    for name in requested {
        filesystem::relative(name)?;
        if current.contains(name) {
            return Err(format!("new release owns destination: {}", name.display()));
        }
        if !old_names.contains_key(name) || !selected.insert(name) {
            return Err(format!(
                "unknown or duplicate retirement destination: {}",
                name.display()
            ));
        }
    }
    Ok(selected
        .into_iter()
        .filter_map(|name| old_names.get(name).copied())
        .collect())
}

struct Pending<'a> {
    entry: &'a Entry,
    source_parent: File,
    source: File,
    recovery_name: String,
}

fn preflight<'a>(
    root: &File,
    recovery: &File,
    old: &Inventory,
    selected: &[&'a Entry],
    report: &mut Report,
    recovery_path: &Path,
) -> Result<Vec<Pending<'a>>> {
    let mut pending = Vec::new();
    for entry in selected {
        let identity = format!(
            "{}\0{}\0{}",
            old.repository,
            old.source_commit,
            entry.destination.display()
        );
        let recovery_name = format!(
            "{}-{}",
            old.source_commit,
            filesystem::digest(identity.as_bytes())
        );
        report.planned.push(Retired {
            destination: entry.destination.clone(),
            recovery: recovery_path.join(&recovery_name),
            sha256: entry.sha256.clone(),
            outcome: "planned",
        });
        let prior = filesystem::optional_file(recovery, Path::new(&recovery_name))?;
        let parent = filesystem::optional_parent(root, &entry.destination)?;
        let leaf = Path::new(
            entry
                .destination
                .file_name()
                .ok_or("retirement filename missing")?,
        );
        let source = parent
            .as_ref()
            .map(|parent| filesystem::optional_file(parent, leaf))
            .transpose()?
            .flatten();
        match (source, prior) {
            (Some(source), None) => {
                filesystem::verify(&source, entry)?;
                pending.push(Pending {
                    entry,
                    source_parent: parent.ok_or("retirement parent missing")?,
                    source,
                    recovery_name,
                });
            }
            (None, Some(prior)) => {
                filesystem::verify(&prior, entry)?;
                report.already_retired.push(Retired {
                    destination: entry.destination.clone(),
                    recovery: recovery_path.join(recovery_name),
                    sha256: entry.sha256.clone(),
                    outcome: "already-retired",
                });
            }
            (Some(_), Some(_)) => {
                return Err(format!(
                    "recovery destination already exists while source remains: {}",
                    entry.destination.display()
                ));
            }
            (None, None) => {
                return Err(format!(
                    "retirement source and recovery are both absent: {}",
                    entry.destination.display()
                ));
            }
        }
    }
    Ok(pending)
}

fn apply(
    pending: Vec<Pending<'_>>,
    recovery: &File,
    args: &RetireArgs,
    report: &mut Report,
) -> Result<()> {
    for item in pending {
        let leaf = Path::new(
            item.entry
                .destination
                .file_name()
                .ok_or("retirement filename missing")?,
        );
        filesystem::move_verified(
            &item.source_parent,
            leaf,
            &item.source,
            recovery,
            Path::new(&item.recovery_name),
            item.entry,
        )?;
        report.changes.push(Retired {
            destination: item.entry.destination.clone(),
            recovery: args.recovery.join(item.recovery_name),
            sha256: item.entry.sha256.clone(),
            outcome: "retired",
        });
        filesystem::publish(&args.report, report)?;
    }
    Ok(())
}

/// Move reviewed old files absent from the new release into a caller-only recovery directory.
///
/// # Errors
/// Refuses digest, ownership, link, source identity, new-release ownership and recovery conflicts.
/// A report records completed moves and a later conflict if a concurrent change prevents completion.
pub fn retire(args: &RetireArgs) -> Result<usize> {
    let old = read_inventory(&args.old_inventory)?;
    let new = read_inventory(&args.new_inventory)?;
    if old.prefix != args.prefix || new.prefix != args.prefix || old.repository != new.repository {
        return Err("inventory repository or prefix identity differs".into());
    }
    let root_path = args.destdir.as_ref().map_or_else(
        || Ok(args.prefix.clone()),
        |stage| staged_root(stage, &args.prefix),
    )?;
    outside(&args.recovery, &[&root_path])?;
    outside(&args.report, &[&root_path, &args.recovery])?;
    if args.report == args.old_inventory || args.report == args.new_inventory {
        return Err("retirement report must preserve both reviewed inventories".into());
    }
    let root = filesystem::directory(&root_path)?;
    let recovery = filesystem::recovery(&args.recovery)?;
    let mut report = Report {
        schema: 1,
        repository: old.repository.clone(),
        old_source_commit: old.source_commit.clone(),
        new_source_commit: new.source_commit.clone(),
        prefix: args.prefix.clone(),
        planned: Vec::new(),
        changes: Vec::new(),
        already_retired: Vec::new(),
        conflict: None,
    };
    let result = candidates(&old, &new, &args.destination)
        .and_then(|selected| {
            preflight(
                &root,
                &recovery,
                &old,
                &selected,
                &mut report,
                &args.recovery,
            )
        })
        .and_then(|pending| {
            filesystem::publish(&args.report, &report)?;
            apply(pending, &recovery, args, &mut report)
        });
    if let Err(error) = &result {
        report.conflict = Some(error.clone());
    }
    filesystem::publish(&args.report, &report)?;
    result?;
    Ok(report
        .changes
        .iter()
        .filter(|change| change.outcome == "retired")
        .count())
}

#[cfg(test)]
mod retained_tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{FileExt as _, MetadataExt as _, PermissionsExt as _, symlink};

    struct Fixture {
        root: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let root = tempfile::tempdir().expect("fixture root");
            for name in [
                "source",
                "source/opt",
                "source/opt/tools",
                "source/opt/tools/bin",
                "sets",
            ] {
                let path = root.path().join(name);
                fs::create_dir_all(&path).expect("fixture directory");
                fs::set_permissions(path, fs::Permissions::from_mode(0o700))
                    .expect("private fixture directory");
            }
            let fixture = Self { root };
            for name in [
                "hook",
                "helper",
                "entry",
                "owner",
                "door",
                "gateway",
                "policy-reader",
                "child",
            ] {
                fixture.write(
                    &format!("source/opt/tools/bin/{name}"),
                    format!("second {name}").as_bytes(),
                    0o700,
                );
            }
            fixture.write("source/opt/tools/data", b"second policy data", 0o600);
            fixture
        }

        fn path(&self, name: &str) -> PathBuf {
            self.root.path().join(name)
        }

        fn write(&self, name: &str, bytes: &[u8], mode: u32) {
            let path = self.path(name);
            fs::write(&path, bytes).expect("fixture bytes");
            fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("fixture mode");
        }

        fn inventory(&self) {
            inventory(&InventoryArgs {
                stage: self.path("source"),
                prefix: PathBuf::from("/opt/tools"),
                repository: "fixture".into(),
                source_commit: "a".repeat(40),
                report: self.path("reviewed.json"),
            })
            .expect("reviewed inventory");
        }

        fn invocations() -> Vec<RetainedInvocation> {
            [
                "hook",
                "helper",
                "entry",
                "owner",
                "door",
                "gateway",
                "policy-reader",
                "child",
            ]
            .into_iter()
            .map(|name| RetainedInvocation {
                program: PathBuf::from(format!("bin/{name}")),
                arguments: vec!["--fixture".into()],
            })
            .collect()
        }

        fn stage_with(
            &self,
            timeout: Duration,
            invocations: &[RetainedInvocation],
        ) -> Result<RetainedSetReport> {
            self.stage_with_format(timeout, invocations, "serial_v1")
        }

        fn stage_with_format(
            &self,
            timeout: Duration,
            invocations: &[RetainedInvocation],
            store_format: &str,
        ) -> Result<RetainedSetReport> {
            stage_retained_set(&RetainedSetArgs {
                inventory: &self.path("reviewed.json"),
                stage: &self.path("source"),
                retained_root: &self.path("sets"),
                report: &self.path("report.json"),
                build_identity: "fixture-build-v1",
                invocations,
                store_format,
                protocol: "fixture-v1",
                runtime_prerequisites: &["system libc".into()],
                lock_timeout: timeout,
            })
        }

        fn stage(&self, timeout: Duration) -> Result<RetainedSetReport> {
            self.stage_with(timeout, &Self::invocations())
        }
    }

    struct FixtureChecker(PrerequisiteStatus);

    impl RuntimePrerequisiteChecker for FixtureChecker {
        fn implementation(&self) -> &'static str {
            "injected-fixture"
        }

        fn check(
            &self,
            set: &str,
            inventory_sha256: &str,
            descriptor: &RetainedDescriptorView<'_>,
            context: &PrerequisiteContext,
            position: usize,
            description: &str,
        ) -> PrerequisiteResult {
            assert_eq!(descriptor.runtime_prerequisites[position], description);
            assert!(full_lower_hex(set));
            assert!(full_lower_hex(inventory_sha256));
            PrerequisiteResult {
                position,
                description: description.into(),
                check_name: "fixture-observation".into(),
                observation: "injected fixture measurement".into(),
                context: context.clone(),
                status: self.0.clone(),
            }
        }
    }

    struct OrderedChecker {
        statuses: Vec<PrerequisiteStatus>,
        wrong_context: bool,
    }

    impl RuntimePrerequisiteChecker for OrderedChecker {
        fn implementation(&self) -> &'static str {
            "ordered-fixture"
        }

        fn check(
            &self,
            _set: &str,
            _inventory_sha256: &str,
            _descriptor: &RetainedDescriptorView<'_>,
            context: &PrerequisiteContext,
            position: usize,
            description: &str,
        ) -> PrerequisiteResult {
            let mut observed = context.clone();
            if self.wrong_context {
                observed.process_id += 1;
            }
            PrerequisiteResult {
                position,
                description: description.into(),
                check_name: "ordered-fixture".into(),
                observation: "injected fixture measurement".into(),
                context: observed,
                status: self.statuses[position].clone(),
            }
        }
    }

    /// # Panics
    /// Panics only if the disposable fixture or observation binding differs.
    /// ´test:unit:installation-verification-keeps-mixed-results-and-refuses-other-context´
    #[test]
    fn installation_verification_keeps_mixed_results_and_refuses_other_context() {
        let fixture = Fixture::new();
        fixture.inventory();
        let invocations = Fixture::invocations();
        let prerequisites = ["system libc".into(), "fixture network".into()];
        let staged = stage_retained_set(&RetainedSetArgs {
            inventory: &fixture.path("reviewed.json"),
            stage: &fixture.path("source"),
            retained_root: &fixture.path("sets"),
            report: &fixture.path("report.json"),
            build_identity: "fixture-build-v1",
            invocations: &invocations,
            store_format: "serial_v1",
            protocol: "fixture-v1",
            runtime_prerequisites: &prerequisites,
            lock_timeout: Duration::from_secs(1),
        })
        .expect("stage two descriptions");
        let args = RetainedInstallVerifyArgs {
            retained_root: fixture.path("sets"),
            set: staged.set_identity,
            inventory_sha256: staged.inventory_sha256,
        };
        let context = PrerequisiteContext::current();
        let mixed = retained_install_verify_with(
            &args,
            &OrderedChecker {
                statuses: vec![PrerequisiteStatus::Passed, PrerequisiteStatus::Unsupported],
                wrong_context: false,
            },
            &context,
            Duration::from_secs(1),
        );
        assert_eq!(mixed.outcome, "failed");
        assert_eq!(mixed.failed_phase, Some("prerequisite-unsupported"));
        assert_eq!(mixed.completed_phase, Some("prerequisite-observations"));
        assert_eq!(mixed.prerequisite_verification, "unverified");
        assert_eq!(mixed.prerequisite_results.len(), 2);
        assert_eq!(
            mixed.prerequisite_results[0].status,
            PrerequisiteStatus::Passed
        );
        assert_eq!(
            mixed.prerequisite_results[1].status,
            PrerequisiteStatus::Unsupported
        );
        assert!(
            mixed
                .prerequisite_results
                .iter()
                .all(|result| result.context == context)
        );

        let wrong_context = retained_install_verify_with(
            &args,
            &OrderedChecker {
                statuses: vec![PrerequisiteStatus::Passed, PrerequisiteStatus::Passed],
                wrong_context: true,
            },
            &context,
            Duration::from_secs(1),
        );
        assert_eq!(wrong_context.outcome, "failed");
        assert_eq!(wrong_context.failed_phase, Some("prerequisite-observation"));
        assert!(wrong_context.prerequisite_results.is_empty());
        assert!(
            wrong_context
                .cause
                .as_deref()
                .unwrap_or_default()
                .contains("execution context")
        );
    }

    /// # Panics
    /// Panics only if the serialized command report loses a release or primary refusal.
    /// ´test:unit:installation-verification-report-keeps-primary-and-release-failures´
    #[test]
    fn installation_verification_report_keeps_primary_and_release_failures() {
        let fixture = Fixture::new();
        fixture.inventory();
        let staged = fixture.stage(Duration::from_secs(1)).expect("stage");
        let mut args = RetainedInstallVerifyArgs {
            retained_root: fixture.path("sets"),
            set: staged.set_identity,
            inventory_sha256: staged.inventory_sha256,
        };
        let context = PrerequisiteContext::current();
        let check = |args: &RetainedInstallVerifyArgs| {
            retained_install_verify_with_acquire(
                args,
                &FixtureChecker(PrerequisiteStatus::Passed),
                &context,
                Duration::from_secs(1),
                |root, timeout| {
                    let mut guard = RetainedInstallationGuard::acquire(root, timeout)?;
                    guard.inner.fail_unlock_for_test();
                    Ok(guard)
                },
            )
        };
        let release_only = check(&args);
        let json = serde_json::to_value(&release_only).expect("command JSON");
        assert_eq!(json["outcome"], "failed");
        assert_eq!(json["failed_phase"], "guard-release");
        assert_eq!(json["completed_phase"], "installation-verification");
        assert_eq!(json["release_failure"]["phase"], "guard-release");
        assert_eq!(json["release_failure"]["role"], "installation-maintenance");
        assert!(
            json["release_failure"]["unlock_os_error"]
                .as_str()
                .is_some()
        );
        assert!(json["release_failure"]["close_os_error"].is_null());
        assert!(
            json["release_failure"]["direction"]
                .as_str()
                .unwrap_or_default()
                .contains("examine remaining maintenance state")
        );

        args.inventory_sha256 = "f".repeat(64);
        let combined = check(&args);
        let json = serde_json::to_value(&combined).expect("combined command JSON");
        assert_eq!(json["outcome"], "failed");
        assert_eq!(json["failed_phase"], "reference");
        assert_eq!(json["completed_phase"], "retained-closure");
        assert!(
            json["cause"]
                .as_str()
                .unwrap_or_default()
                .contains("independently expected digest")
        );
        assert_eq!(json["release_failure"]["phase"], "guard-release");
    }

    /// ´test:unit:installation-verification-reports-injected-and-production-prerequisite-outcomes´
    #[test]
    fn installation_verification_reports_injected_and_production_prerequisite_outcomes() {
        let fixture = Fixture::new();
        fixture.inventory();
        let staged = fixture.stage(Duration::from_secs(1)).expect("stage");
        let args = RetainedInstallVerifyArgs {
            retained_root: fixture.path("sets"),
            set: staged.set_identity,
            inventory_sha256: staged.inventory_sha256,
        };
        let context = PrerequisiteContext::current();
        for (status, outcome, aggregate, phase) in [
            (PrerequisiteStatus::Passed, "verified", "verified", None),
            (
                PrerequisiteStatus::Failed,
                "failed",
                "failed",
                Some("prerequisite-failed"),
            ),
            (
                PrerequisiteStatus::Unsupported,
                "failed",
                "unverified",
                Some("prerequisite-unsupported"),
            ),
        ] {
            let report = retained_install_verify_with(
                &args,
                &FixtureChecker(status.clone()),
                &context,
                Duration::from_secs(1),
            );
            assert_eq!(report.outcome, outcome);
            assert_eq!(report.byte_verification, "verified");
            assert_eq!(report.prerequisite_verification, aggregate);
            assert_eq!(report.failed_phase, phase);
            assert_eq!(report.declared_prerequisite_count, Some(1));
            assert_eq!(report.prerequisite_results[0].status, status);
            assert_eq!(report.prerequisite_results[0].description, "system libc");
        }
        let production = retained_install_verify_with(
            &args,
            &ProductionPrerequisiteChecker,
            &context,
            Duration::from_secs(1),
        );
        assert_eq!(production.outcome, "failed");
        assert_eq!(
            production.prerequisite_results[0].status,
            PrerequisiteStatus::Unsupported
        );
        assert!(
            production
                .cause
                .as_deref()
                .unwrap_or_default()
                .contains("supported production check")
        );
    }

    /// # Panics
    /// Panics only if the disposable fixture or format boundary differs.
    /// ´test:unit:installation-verification-accepts-agreed-formats-and-refuses-unknown-spelling´
    #[test]
    fn installation_verification_accepts_agreed_formats_and_refuses_unknown_spelling() {
        for (format, accepted) in [
            ("legacy_journal", true),
            ("serial_v1", true),
            ("serial-v1", false),
        ] {
            let fixture = Fixture::new();
            fixture.inventory();
            let staged = fixture
                .stage_with_format(Duration::from_secs(1), &Fixture::invocations(), format)
                .expect("staging accepts reviewed nonempty format");
            assert_eq!(staged.outcome, "staged");
            let report = retained_install_verify_with(
                &RetainedInstallVerifyArgs {
                    retained_root: fixture.path("sets"),
                    set: staged.set_identity,
                    inventory_sha256: staged.inventory_sha256,
                },
                &FixtureChecker(PrerequisiteStatus::Passed),
                &PrerequisiteContext::current(),
                Duration::from_secs(1),
            );
            assert_eq!(report.outcome == "verified", accepted, "{format}");
            if !accepted {
                assert_eq!(report.failed_phase, Some("descriptor-format"));
                assert_eq!(report.byte_verification, "verified");
                assert!(
                    report
                        .cause
                        .as_deref()
                        .unwrap_or_default()
                        .contains("unknown descriptor store_format")
                );
            }
        }
    }

    /// # Panics
    /// Panics only if the disposable sets share evidence or a wrong reference is accepted.
    /// ´test:unit:prepared-retained-sets-keep-separate-references-in-one-acquisition´
    #[test]
    fn prepared_retained_sets_keep_separate_references_in_one_acquisition() {
        let fixture = Fixture::new();
        fixture.inventory();
        let first = fixture
            .stage(Duration::from_secs(1))
            .expect("first staged set");
        let mut other_invocations = Fixture::invocations();
        other_invocations[0].arguments.push("--other".into());
        let second = fixture
            .stage_with(Duration::from_secs(1), &other_invocations)
            .expect("second staged set");
        assert_ne!(first.set_identity, second.set_identity);
        let first_reference = ProgramSetRef {
            identity: first.set_identity,
            inventory_sha256: first.inventory_sha256,
        };
        let second_reference = ProgramSetRef {
            identity: second.set_identity,
            inventory_sha256: second.inventory_sha256,
        };
        let root = fixture.path("sets");
        let guard = RetainedInstallationGuard::acquire(&root, Duration::from_secs(1))
            .expect("held maintenance");
        let context = PrerequisiteContext::current();
        let checker = FixtureChecker(PrerequisiteStatus::Passed);
        let first_prepared = prepare_retained_set(&guard, &first_reference, &checker, &context)
            .expect("first prepared");
        let second_prepared = prepare_retained_set(&guard, &second_reference, &checker, &context)
            .expect("second prepared");
        let first_view = first_prepared
            .view(&guard, &first_reference)
            .expect("first held view");
        let second_view = second_prepared
            .view(&guard, &second_reference)
            .expect("second held view");
        assert_eq!(first_view.retained_root().expect("held root"), root);
        assert_eq!(first_view.checked_file_count().expect("held files"), 9);
        assert_eq!(first_view.context().expect("held context"), &context);
        assert_eq!(
            first_view
                .prerequisite_results()
                .expect("held checks")
                .len(),
            1
        );
        assert_eq!(
            first_view.checker_implementation().expect("held checker"),
            "injected-fixture"
        );
        let (first_parts, first_format, _, first_vectors) =
            first_view.descriptor_parts().expect("first parts");
        let (second_parts, second_format, _, second_vectors) =
            second_view.descriptor_parts().expect("second parts");
        assert_eq!(first_parts, first_reference);
        assert_eq!(second_parts, second_reference);
        assert_eq!(first_format, "serial_v1");
        assert_eq!(second_format, "serial_v1");
        assert_ne!(first_vectors[0], second_vectors[0]);
        assert_eq!(second_vectors[0].arguments, vec!["--fixture", "--other"]);
        assert!(matches!(
            first_prepared.view(&guard, &second_reference),
            Err(PreparedViewFailure::Evidence(_))
        ));
        let wrong_digest = ProgramSetRef {
            inventory_sha256: "0".repeat(64),
            ..first_reference.clone()
        };
        assert!(matches!(
            first_prepared.view(&guard, &wrong_digest),
            Err(PreparedViewFailure::Evidence(_))
        ));
        assert!(prepare_retained_set(&guard, &wrong_digest, &checker, &context).is_err());
        guard.release().expect("release maintenance");
    }

    /// # Panics
    /// Panics only if a replacement stable name is accepted for prepared evidence.
    /// ´test:unit:prepared-retained-set-refuses-changed-guard-identities´
    #[test]
    fn prepared_retained_set_refuses_changed_guard_identities() {
        for replace_root in [false, true] {
            let fixture = Fixture::new();
            fixture.inventory();
            let staged = fixture.stage(Duration::from_secs(1)).expect("staged set");
            let reference = ProgramSetRef {
                identity: staged.set_identity,
                inventory_sha256: staged.inventory_sha256,
            };
            let root = fixture.path("sets");
            let guard = RetainedInstallationGuard::acquire(&root, Duration::from_secs(1))
                .expect("held maintenance");
            let prepared = prepare_retained_set(
                &guard,
                &reference,
                &FixtureChecker(PrerequisiteStatus::Passed),
                &PrerequisiteContext::current(),
            )
            .expect("prepared set");
            let view = prepared
                .view(&guard, &reference)
                .expect("initial held view");
            if replace_root {
                fs::rename(&root, fixture.path("moved-sets")).expect("rename retained root");
                fs::create_dir(&root).expect("replace retained root");
            } else {
                let lock = root.join(".installation-maintenance.lock");
                fs::rename(&lock, root.join("old-lock")).expect("rename lock");
                fs::write(&lock, b"").expect("replace lock");
                fs::set_permissions(&lock, fs::Permissions::from_mode(0o644))
                    .expect("replacement lock mode");
            }
            assert!(matches!(
                prepared.view(&guard, &reference),
                Err(PreparedViewFailure::Guard(_))
            ));
            assert!(matches!(
                view.descriptor_parts(),
                Err(PreparedViewFailure::Guard(_))
            ));
            assert!(view.retained_root().is_err());
            assert!(view.checked_file_count().is_err());
            assert!(view.checker_implementation().is_err());
            assert!(view.context().is_err());
            assert!(view.prerequisite_results().is_err());
            guard.release().expect("release old guard");
        }
    }

    /// # Panics
    /// Panics only if old evidence survives release or a new acquisition skips checks.
    /// ´test:unit:prepared-retained-set-expires-and-rechecks-after-reacquisition´
    #[test]
    fn prepared_retained_set_expires_and_rechecks_after_reacquisition() {
        use std::cell::Cell;

        struct CountingChecker(Cell<usize>);
        impl RuntimePrerequisiteChecker for CountingChecker {
            fn implementation(&self) -> &'static str {
                "counting-fixture"
            }

            fn check(
                &self,
                _set: &str,
                _inventory_sha256: &str,
                _descriptor: &RetainedDescriptorView<'_>,
                context: &PrerequisiteContext,
                position: usize,
                description: &str,
            ) -> PrerequisiteResult {
                self.0.set(self.0.get() + 1);
                PrerequisiteResult {
                    position,
                    description: description.into(),
                    check_name: "counting-fixture".into(),
                    observation: "checked now".into(),
                    context: context.clone(),
                    status: PrerequisiteStatus::Passed,
                }
            }
        }

        let fixture = Fixture::new();
        fixture.inventory();
        let staged = fixture.stage(Duration::from_secs(1)).expect("staged set");
        let reference = ProgramSetRef {
            identity: staged.set_identity.clone(),
            inventory_sha256: staged.inventory_sha256,
        };
        let root = fixture.path("sets");
        let checker = CountingChecker(Cell::new(0));
        let context = PrerequisiteContext::current();
        let first_guard = RetainedInstallationGuard::acquire(&root, Duration::from_secs(1))
            .expect("first acquisition");
        let old = prepare_retained_set(&first_guard, &reference, &checker, &context)
            .expect("first preparation");
        assert_eq!(checker.0.get(), 1);
        first_guard.release().expect("release first guard");
        let second_guard = RetainedInstallationGuard::acquire(&root, Duration::from_secs(1))
            .expect("second acquisition");
        assert!(old.view(&second_guard, &reference).is_err());
        let fresh = prepare_retained_set(&second_guard, &reference, &checker, &context)
            .expect("fresh preparation");
        assert_eq!(checker.0.get(), 2);
        assert!(fresh.view(&second_guard, &reference).is_ok());
        second_guard.release().expect("release second guard");
        let executable = root.join(staged.set_identity).join("payload/bin/hook");
        fs::write(executable, b"tampered bytes").expect("change retained payload");
        let third_guard = RetainedInstallationGuard::acquire(&root, Duration::from_secs(1))
            .expect("third acquisition");
        assert!(prepare_retained_set(&third_guard, &reference, &checker, &context).is_err());
        assert_eq!(checker.0.get(), 2);
        third_guard.release().expect("release third guard");
    }

    /// # Panics
    /// Panics only if complete vectors do not distinguish repeated program paths.
    /// ´test:unit:admission-pin-keeps-distinct-vectors-on-one-program-path´
    #[test]
    fn admission_pin_keeps_distinct_vectors_on_one_program_path() {
        let fixture = Fixture::new();
        fixture.inventory();
        let mut invocations = Fixture::invocations();
        invocations.push(RetainedInvocation {
            program: PathBuf::from("bin/hook"),
            arguments: vec!["--different".into(), "second".into()],
        });
        let staged = fixture
            .stage_with(Duration::from_secs(1), &invocations)
            .expect("stage repeated path");
        let reference = ProgramSetRef {
            identity: staged.set_identity,
            inventory_sha256: staged.inventory_sha256,
        };
        let pinned = pin_retained_set(&fixture.path("sets"), &reference).expect("pin set");
        for vector in [
            InvocationIdentity {
                program: "bin/hook".into(),
                arguments: vec!["--fixture".into()],
            },
            InvocationIdentity {
                program: "bin/hook".into(),
                arguments: vec!["--different".into(), "second".into()],
            },
        ] {
            assert_eq!(
                pinned.resolve(&vector).expect("exact vector").identity(),
                &vector
            );
        }
        assert!(
            pinned
                .resolve_path("bin/hook")
                .expect_err("ambiguous path")
                .contains("ambiguous")
        );
        assert_eq!(
            pinned
                .resolve_path("bin/door")
                .expect("unambiguous path")
                .identity()
                .program,
            "bin/door"
        );
        let selected = pinned.into_selection_pins();
        assert_eq!(selected.reference(), &reference);

        fs::write(
            fixture
                .path("sets")
                .join(&reference.identity)
                .join("payload/data"),
            b"changed data bytes under the same owned inode",
        )
        .expect("change payload bytes without changing identity or mode");
        assert!(pin_retained_set(&fixture.path("sets"), &reference).is_ok());
        fs::write(
            fixture
                .path("sets")
                .join(&reference.identity)
                .join("payload/bin/hook"),
            b"changed executable bytes under the same inode",
        )
        .expect("change executable bytes in place");
        assert!(pin_retained_set(&fixture.path("sets"), &reference).is_ok());
    }

    /// # Panics
    /// Panics only if a changed payload mode or name identity is accepted by pinning.
    /// ´test:unit:admission-pin-refuses-changed-file-identity-or-mode´
    #[test]
    fn admission_pin_refuses_changed_file_identity_or_mode() {
        for replace_identity in [false, true] {
            let fixture = Fixture::new();
            fixture.inventory();
            let staged = fixture.stage(Duration::from_secs(1)).expect("stage");
            let reference = ProgramSetRef {
                identity: staged.set_identity,
                inventory_sha256: staged.inventory_sha256,
            };
            let executable = fixture
                .path("sets")
                .join(&reference.identity)
                .join("payload/bin/hook");
            let error = if replace_identity {
                pin_retained_set_with(&fixture.path("sets"), &reference, |path| {
                    if path == Path::new("bin/hook") {
                        let moved = executable.with_file_name("hook-old");
                        fs::rename(&executable, moved).expect("replace pin name");
                        fs::write(&executable, b"other executable").expect("replacement bytes");
                        fs::set_permissions(&executable, fs::Permissions::from_mode(0o700))
                            .expect("replacement mode");
                    }
                })
                .expect_err("changed identity refusal")
            } else {
                fs::set_permissions(&executable, fs::Permissions::from_mode(0o600))
                    .expect("change executable mode");
                pin_retained_set(&fixture.path("sets"), &reference)
                    .expect_err("changed mode refusal")
            };
            assert!(
                error.contains("retained file identity or mode changed"),
                "{error}"
            );
            assert!(error.contains("bin/hook"), "{error}");
        }
    }

    /// # Panics
    /// Panics only if a wrong expected digest or unsafe retained root is admitted.
    /// ´test:unit:admission-pin-refuses-wrong-reference-and-unsafe-custody´
    #[test]
    fn admission_pin_refuses_wrong_reference_and_unsafe_custody() {
        let fixture = Fixture::new();
        fixture.inventory();
        let staged = fixture.stage(Duration::from_secs(1)).expect("stage");
        let reference = ProgramSetRef {
            identity: staged.set_identity,
            inventory_sha256: staged.inventory_sha256,
        };
        let root = fixture.path("sets");
        assert_eq!(
            pin_retained_set(&root, &reference)
                .expect("checked reference")
                .inventory_evidence()
                .reference(),
            &reference
        );
        let wrong = ProgramSetRef {
            inventory_sha256: "0".repeat(64),
            ..reference.clone()
        };
        assert!(
            pin_retained_set(&root, &wrong)
                .expect_err("wrong digest")
                .contains("selected reference")
        );
        fixture.write("source/opt/tools/data", b"different reviewed data", 0o600);
        fixture.inventory();
        let other = fixture
            .stage(Duration::from_secs(1))
            .expect("stage other set");
        assert_ne!(other.set_identity, reference.identity);
        assert_ne!(other.inventory_sha256, reference.inventory_sha256);
        let wrong_identity = ProgramSetRef {
            identity: other.set_identity,
            ..reference.clone()
        };
        assert!(
            pin_retained_set(&root, &wrong_identity)
                .expect_err("real wrapper with wrong digest")
                .contains("selected reference")
        );
        fs::set_permissions(&root, fs::Permissions::from_mode(0o777)).expect("unsafe root mode");
        assert!(
            pin_retained_set(&root, &reference)
                .expect_err("unsafe custody")
                .contains("not writable by another account")
        );
    }

    /// # Panics
    /// Panics only if the pin loses its checked inventory file or held directories.
    /// ´test:unit:admission-inventory-evidence-retains-checked-capabilities´
    #[test]
    fn admission_inventory_evidence_retains_checked_capabilities() {
        let fixture = Fixture::new();
        fixture.inventory();
        let staged = fixture.stage(Duration::from_secs(1)).expect("stage");
        let reference = ProgramSetRef {
            identity: staged.set_identity,
            inventory_sha256: staged.inventory_sha256,
        };
        let root = fixture.path("sets");
        let wrapper = root.join(&reference.identity);
        let inventory_path = wrapper.join("inventory.json");
        let checked_bytes = fs::read(&inventory_path).expect("checked inventory bytes");
        let root_before = fs::metadata(&root).expect("retained root identity");
        let wrapper_before = fs::metadata(&wrapper).expect("wrapper identity");
        let inventory_before = fs::metadata(&inventory_path).expect("inventory identity");
        let mut swapped = false;
        let pinned = pin_retained_set_with(&root, &reference, |_| {
            if !swapped {
                fs::rename(&inventory_path, wrapper.join("inventory-old.json"))
                    .expect("move checked inventory name");
                fs::write(&inventory_path, b"replacement inventory")
                    .expect("replace inventory name");
                fs::set_permissions(&inventory_path, fs::Permissions::from_mode(0o644))
                    .expect("replacement inventory mode");
                swapped = true;
            }
        })
        .expect("pin from checked inventory file");
        assert!(swapped);
        let (selection_pins, evidence) = pinned.into_parts();
        assert_eq!(selection_pins.reference(), &reference);
        assert_eq!(evidence.reference(), &reference);
        let mut held_bytes = vec![0; checked_bytes.len()];
        evidence
            .inventory_file()
            .read_exact_at(&mut held_bytes, 0)
            .expect("read held inventory file");
        assert_eq!(held_bytes, checked_bytes);
        assert_eq!(filesystem::digest(&held_bytes), reference.inventory_sha256);
        let held_inventory = evidence
            .inventory_file()
            .metadata()
            .expect("held inventory identity");
        assert_eq!(
            (held_inventory.dev(), held_inventory.ino()),
            (inventory_before.dev(), inventory_before.ino())
        );
        let replaced_inventory =
            fs::metadata(&inventory_path).expect("replacement inventory identity");
        assert_ne!(
            (held_inventory.dev(), held_inventory.ino()),
            (replaced_inventory.dev(), replaced_inventory.ino())
        );

        let moved_root = root.with_extension("moved");
        fs::rename(&root, &moved_root).expect("move retained root name");
        fs::create_dir(&root).expect("replace retained root name");
        fs::create_dir(root.join(&reference.identity)).expect("replace wrapper name");
        let held_root = evidence
            .retained_root()
            .metadata()
            .expect("held root identity");
        let held_wrapper = evidence
            .wrapper()
            .metadata()
            .expect("held wrapper identity");
        assert_eq!(
            (held_root.dev(), held_root.ino()),
            (root_before.dev(), root_before.ino())
        );
        assert_eq!(
            (held_wrapper.dev(), held_wrapper.ino()),
            (wrapper_before.dev(), wrapper_before.ino())
        );
        let new_root = fs::metadata(&root).expect("new root identity");
        let new_wrapper =
            fs::metadata(root.join(&reference.identity)).expect("new wrapper identity");
        assert_ne!(
            (held_root.dev(), held_root.ino()),
            (new_root.dev(), new_root.ino())
        );
        assert_ne!(
            (held_wrapper.dev(), held_wrapper.ino()),
            (new_wrapper.dev(), new_wrapper.ino())
        );
    }

    /// # Panics
    /// Panics if admission opens unrelated data, maintenance skips it, or a direct read open fails unexpectedly.
    /// ´test:unit:admission-pin-opens-only-needed-executables´
    #[test]
    #[allow(clippy::print_stderr)] // State which observation the direct open supports.
    fn admission_pin_opens_only_needed_executables() {
        let fixture = Fixture::new();
        fixture.inventory();
        let staged = fixture.stage(Duration::from_secs(1)).expect("stage");
        let reference = ProgramSetRef {
            identity: staged.set_identity,
            inventory_sha256: staged.inventory_sha256,
        };
        let root = fixture.path("sets");
        let mut opened = Vec::new();
        pin_retained_set_with(&root, &reference, |path| opened.push(path.to_path_buf()))
            .expect("pin needed programs");
        assert!(opened.contains(&PathBuf::from("bin/hook")));
        assert!(opened.contains(&PathBuf::from("bin/door")));
        assert!(!opened.contains(&PathBuf::from("data")));
        let unrelated_data = root.join(&reference.identity).join("payload/data");
        fs::set_permissions(&unrelated_data, fs::Permissions::from_mode(0o000))
            .expect("remove unrelated data permissions");
        assert_eq!(
            fs::metadata(&unrelated_data)
                .expect("unrelated data metadata")
                .permissions()
                .mode()
                & 0o777,
            0
        );
        assert!(pin_retained_set(&root, &reference).is_ok());
        match fs::File::open(&unrelated_data) {
            Ok(_) => eprintln!(
                "admission pin hook observed no data-file pin; permission-bit evidence is unavailable because a direct read open succeeded"
            ),
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => eprintln!(
                "admission pin hook observed no data-file pin; pin success independently proves no read open of the zero-permission data file because a direct read open was refused"
            ),
            Err(error) => {
                panic!("direct read open of zero-permission data failed unexpectedly: {error}")
            }
        }
        let guard = RetainedInstallationGuard::acquire(&root, Duration::from_secs(1))
            .expect("maintenance guard");
        assert!(
            prepare_retained_set(
                &guard,
                &reference,
                &FixtureChecker(PrerequisiteStatus::Passed),
                &PrerequisiteContext::current(),
            )
            .is_err()
        );
        guard.release().expect("release guard");
    }

    /// # Panics
    /// Panics only if a wrapper or root changed during pinning is admitted.
    /// ´test:unit:admission-pin-refuses-wrapper-or-root-swap´
    #[test]
    fn admission_pin_refuses_wrapper_or_root_swap() {
        for swap_root in [false, true] {
            let fixture = Fixture::new();
            fixture.inventory();
            let staged = fixture.stage(Duration::from_secs(1)).expect("stage");
            let reference = ProgramSetRef {
                identity: staged.set_identity,
                inventory_sha256: staged.inventory_sha256,
            };
            let root = fixture.path("sets");
            let changed = if swap_root {
                root.clone()
            } else {
                root.join(&reference.identity)
            };
            let mut swapped = false;
            let result = pin_retained_set_with(&root, &reference, |_| {
                if !swapped {
                    fs::rename(&changed, changed.with_extension("moved"))
                        .expect("move stable name");
                    fs::create_dir(&changed).expect("replace with another directory");
                    swapped = true;
                }
            });
            let error = result.expect_err("changed stable name must refuse");
            if swap_root {
                assert!(error.contains("retained root"), "{error}");
                assert!(error.contains(&root.display().to_string()), "{error}");
            } else {
                assert!(error.contains("retained wrapper name changed"), "{error}");
            }
        }
    }

    /// # Panics
    /// Panics only if the adapter accepts unprepared evidence or loses exact pins.
    /// ´test:unit:retained-selection-adapter-binds-evidence-and-resolver´
    #[test]
    fn retained_selection_adapter_binds_evidence_and_resolver() {
        let fixture = Fixture::new();
        fixture.inventory();
        let staged = fixture.stage(Duration::from_secs(1)).expect("stage");
        let mut other_invocations = Fixture::invocations();
        other_invocations[0].arguments.push("--other".into());
        let other = fixture
            .stage_with(Duration::from_secs(1), &other_invocations)
            .expect("stage other set");
        let reference = ProgramSetRef {
            identity: staged.set_identity,
            inventory_sha256: staged.inventory_sha256,
        };
        let other_reference = ProgramSetRef {
            identity: other.set_identity,
            inventory_sha256: other.inventory_sha256,
        };
        let root = fixture.path("sets");
        let guard = RetainedInstallationGuard::acquire(&root, Duration::from_secs(1))
            .expect("maintenance guard");
        let mut adapter = RetainedSelectionAdapter::new(guard);
        assert!(matches!(
            adapter.verify_set(&reference),
            Err(MaintenanceCause::SetUnavailable(_))
        ));
        adapter
            .prepare(
                &reference,
                &FixtureChecker(PrerequisiteStatus::Passed),
                &PrerequisiteContext::current(),
            )
            .expect("prepare under guard");
        adapter
            .prepare(
                &other_reference,
                &FixtureChecker(PrerequisiteStatus::Passed),
                &PrerequisiteContext::current(),
            )
            .expect("prepare other under same guard");
        assert!(adapter.verify_set(&reference).is_ok());
        assert!(adapter.verify_set(&other_reference).is_ok());
        let wrong = ProgramSetRef {
            inventory_sha256: "0".repeat(64),
            ..reference.clone()
        };
        assert!(matches!(
            adapter.verify_set(&wrong),
            Err(MaintenanceCause::SetUnavailable(_))
        ));
        adapter.release().expect("release adapter");
        let selected = RetainedSetResolver::new(root)
            .pin(&reference)
            .expect("resolve pinned set");
        assert_eq!(selected.reference(), &reference);
    }

    /// # Panics
    /// Panics only if a lost guard is reported as an unavailable set.
    /// ´test:unit:retained-selection-adapter-classifies-lost-guard-after-check´
    #[test]
    fn retained_selection_adapter_classifies_lost_guard_after_check() {
        for prepared in [false, true] {
            let fixture = Fixture::new();
            fixture.inventory();
            let staged = fixture.stage(Duration::from_secs(1)).expect("stage");
            let reference = ProgramSetRef {
                identity: staged.set_identity,
                inventory_sha256: staged.inventory_sha256,
            };
            let root = fixture.path("sets");
            let guard = RetainedInstallationGuard::acquire(&root, Duration::from_secs(1))
                .expect("maintenance guard");
            let mut adapter = RetainedSelectionAdapter::new(guard);
            if prepared {
                adapter
                    .prepare(
                        &reference,
                        &FixtureChecker(PrerequisiteStatus::Passed),
                        &PrerequisiteContext::current(),
                    )
                    .expect("prepare under guard");
            }
            let lock = root.join(".installation-maintenance.lock");
            let Err(cause) = adapter.verify_set_after_check(&reference, || {
                fs::rename(&lock, root.join("replaced-lock")).expect("replace stable lock name");
            }) else {
                panic!("lost guard must refuse");
            };
            assert!(matches!(cause, MaintenanceCause::Invalid(_)), "{cause:?}");
            adapter.release().expect("release old descriptor");
        }
    }

    /// ´test:unit:installation-verification-refuses-wrong-expected-digest-and-damaged-closure´
    #[test]
    fn installation_verification_refuses_wrong_expected_digest_and_damaged_closure() {
        let fixture = Fixture::new();
        fixture.inventory();
        let staged = fixture.stage(Duration::from_secs(1)).expect("stage");
        let mut args = RetainedInstallVerifyArgs {
            retained_root: fixture.path("sets"),
            set: staged.set_identity,
            inventory_sha256: "f".repeat(64),
        };
        let wrong = retained_install_verify_with(
            &args,
            &FixtureChecker(PrerequisiteStatus::Passed),
            &PrerequisiteContext::current(),
            Duration::from_secs(1),
        );
        assert_eq!(wrong.outcome, "failed");
        assert_eq!(wrong.byte_verification, "verified");
        assert_eq!(wrong.failed_phase, Some("reference"));
        assert_eq!(wrong.completed_phase, Some("retained-closure"));
        assert!(
            wrong
                .cause
                .as_deref()
                .unwrap_or_default()
                .contains("independently expected digest")
        );
        args.inventory_sha256 = staged.inventory_sha256;
        fs::write(
            staged.retained_directory.join("payload/bin/hook"),
            b"damaged",
        )
        .expect("damage copied payload");
        let damaged = retained_install_verify_with(
            &args,
            &FixtureChecker(PrerequisiteStatus::Passed),
            &PrerequisiteContext::current(),
            Duration::from_secs(1),
        );
        assert_eq!(damaged.outcome, "failed");
        assert_eq!(damaged.byte_verification, "unverified");
        assert_eq!(damaged.failed_phase, Some("retained-closure"));
        assert!(
            damaged
                .cause
                .as_deref()
                .unwrap_or_default()
                .contains("payload differs")
        );
        assert!(
            damaged
                .cause
                .as_deref()
                .unwrap_or_default()
                .contains("ask deployment maintenance to inspect and restore")
        );
    }

    /// # Panics
    /// Panics only if the isolated wrapper differs from its reviewed fixture.
    fn assert_wrapper_contract(fixture: &Fixture, report: &RetainedSetReport) {
        let members = fs::read_dir(&report.retained_directory)
            .expect("wrapper members")
            .map(|entry| entry.expect("member").file_name())
            .collect::<BTreeSet<_>>();
        assert_eq!(
            members,
            [
                "inventory.json",
                "payload",
                "set.json",
                "staging-report.json"
            ]
            .into_iter()
            .map(std::ffi::OsString::from)
            .collect()
        );
        for name in ["inventory.json", "set.json", "staging-report.json"] {
            assert_eq!(
                fs::metadata(report.retained_directory.join(name))
                    .expect("metadata")
                    .permissions()
                    .mode()
                    & 0o777,
                0o644
            );
        }
        for name in ["", "payload", "payload/bin"] {
            assert_eq!(
                fs::metadata(report.retained_directory.join(name))
                    .expect("directory")
                    .permissions()
                    .mode()
                    & 0o777,
                0o755
            );
        }
        let reviewed = fs::read(fixture.path("reviewed.json")).expect("reviewed bytes");
        assert_eq!(
            fs::read(report.retained_directory.join("inventory.json")).expect("carried inventory"),
            reviewed
        );
        assert_eq!(report.inventory_sha256, filesystem::digest(&reviewed));
        let descriptor = fs::read(report.retained_directory.join("set.json")).expect("descriptor");
        assert_eq!(report.set_identity, set_identity(&descriptor));
        assert_eq!(
            report.retained_directory.file_name().expect("wrapper name"),
            std::ffi::OsStr::new(&report.set_identity)
        );
        assert_eq!(
            fs::read(report.retained_directory.join("staging-report.json"))
                .expect("carried report"),
            serde_json::to_vec(report).expect("canonical report")
        );
    }

    /// # Panics
    /// Panics only if the staged fixture loses recursive lexical JSON key order.
    /// ´test:unit:retained-wrapper-metadata-has-independent-canonical-order´
    #[test]
    fn retained_wrapper_metadata_has_independent_canonical_order() {
        let fixture = Fixture::new();
        fixture.inventory();
        let report = fixture
            .stage(Duration::from_secs(1))
            .expect("stage wrapper");
        for name in ["set.json", "staging-report.json"] {
            let bytes = fs::read(report.retained_directory.join(name)).expect("carried metadata");
            let sorted: serde_json::Value =
                serde_json::from_slice(&bytes).expect("closed metadata JSON");
            assert_eq!(
                bytes,
                serde_json::to_vec(&sorted).expect("sorted canonical JSON"),
                "{name} keys must be recursively lexical independently of struct field order"
            );
        }
    }

    /// # Panics
    /// Panics only if the isolated fixture or retained-set contract fails.
    /// ´test:unit:staged-second-closure-preserves-original-and-route-bytes´
    #[test]
    fn staged_second_closure_preserves_original_and_route_bytes() {
        let fixture = Fixture::new();
        fixture.inventory();
        fs::create_dir(fixture.path("sets/original")).expect("original closure");
        fs::create_dir(fixture.path("sets/original/bin")).expect("original program directory");
        fixture.write("sets/original/bin/hook", b"original hook", 0o700);
        fixture.write("sets/original/data", b"original data", 0o600);
        fixture.write("selection", b"original selection", 0o600);
        fixture.write("registration", b"original route", 0o600);
        let original_hook =
            fs::read(fixture.path("sets/original/bin/hook")).expect("original hook");
        let original_data = fs::read(fixture.path("sets/original/data")).expect("original data");
        let selection = fs::read(fixture.path("selection")).expect("selection bytes");
        let registration = fs::read(fixture.path("registration")).expect("route bytes");
        let first = fixture
            .stage(Duration::from_secs(1))
            .expect("stage second set");
        assert_eq!(first.outcome, "staged");
        assert_eq!(first.prerequisite_verification, "unverified");
        assert_eq!(first.byte_verification, "verified");
        assert_eq!(first.file_count, 9);
        assert_wrapper_contract(&fixture, &first);
        assert_eq!(
            fs::read(first.retained_directory.join("payload/bin/hook")).expect("hook"),
            b"second hook"
        );
        assert_eq!(
            fs::read(first.retained_directory.join("payload/bin/helper")).expect("helper"),
            b"second helper"
        );
        assert_eq!(
            fs::read(first.retained_directory.join("payload/data")).expect("data"),
            b"second policy data"
        );
        assert_eq!(
            fs::read(fixture.path("sets/original/bin/hook")).expect("original hook"),
            original_hook
        );
        assert_eq!(
            fs::read(fixture.path("sets/original/data")).expect("original data"),
            original_data
        );
        assert_eq!(
            fs::read(fixture.path("selection")).expect("selection"),
            selection
        );
        assert_eq!(
            fs::read(fixture.path("registration")).expect("route"),
            registration
        );
        let second = fixture
            .stage(Duration::from_secs(1))
            .expect("verify existing set");
        assert_eq!(second, first);
    }

    /// # Panics
    /// Panics only if the isolated fixture or identity contract fails.
    /// ´test:unit:exact-reviewed-bytes-and-invocation-order-change-set-identity´
    #[test]
    fn exact_reviewed_bytes_and_invocation_order_change_set_identity() {
        let fixture = Fixture::new();
        fixture.inventory();
        let first = fixture.stage(Duration::from_secs(1)).expect("first set");
        let mut reviewed = fs::read(fixture.path("reviewed.json")).expect("reviewed inventory");
        reviewed.push(b' ');
        fs::write(fixture.path("reviewed.json"), &reviewed).expect("whitespace variant");
        let second = fixture.stage(Duration::from_secs(1)).expect("second set");
        assert_ne!(first.inventory_sha256, second.inventory_sha256);
        assert_ne!(first.set_identity, second.set_identity);
        assert_eq!(
            fs::read(first.retained_directory.join("inventory.json")).expect("first inventory"),
            &reviewed[..reviewed.len() - 1]
        );
        assert_eq!(
            fs::read(second.retained_directory.join("inventory.json")).expect("second inventory"),
            reviewed
        );

        let fixture = Fixture::new();
        fixture.inventory();
        let mut invocations = Fixture::invocations();
        invocations[0].arguments = vec!["--first".into(), "--second".into()];
        let first = fixture
            .stage_with(Duration::from_secs(1), &invocations)
            .expect("first argument order");
        invocations[0].arguments.swap(0, 1);
        let second = fixture
            .stage_with(Duration::from_secs(1), &invocations)
            .expect("second argument order");
        assert_eq!(first.inventory_sha256, second.inventory_sha256);
        assert_ne!(first.set_identity, second.set_identity);
    }

    /// # Panics
    /// Panics only if descriptor framing or canonical validation differs from the contract.
    /// ´test:unit:descriptor-refuses-unknown-fields-and-noncanonical-bytes´
    #[test]
    fn descriptor_refuses_unknown_fields_and_noncanonical_bytes() {
        let fixture = Fixture::new();
        fixture.inventory();
        let report = fixture.stage(Duration::from_secs(1)).expect("staged set");
        let inventory = read_inventory(&fixture.path("reviewed.json")).expect("inventory");
        let bytes = fs::read(report.retained_directory.join("set.json")).expect("descriptor");
        let mut unknown = bytes[..bytes.len() - 1].to_vec();
        unknown.extend_from_slice(b",\"unknown\":true}");
        assert!(
            canonical_descriptor(&unknown, &inventory)
                .expect_err("unknown descriptor member")
                .contains("unknown field")
        );
        let mut noncanonical = bytes;
        noncanonical.push(b' ');
        assert!(
            canonical_descriptor(&noncanonical, &inventory)
                .expect_err("noncanonical descriptor")
                .contains("not canonical JSON")
        );
        assert_eq!(
            set_identity(b"{}"),
            "1c93a9ae83a1d161a1a3c821ca392e38c743a8593494542bc9136eb352e8fd3d"
        );
        assert_ne!(set_identity(b"{}"), filesystem::digest(b"{}"));
    }

    /// # Panics
    /// Panics only if a damaged published wrapper is accepted.
    /// ´test:unit:repeated-stage-refuses-tampered-or-missing-wrapper-members´
    #[test]
    fn repeated_stage_refuses_tampered_or_missing_wrapper_members() {
        for damaged_member in [
            "set.json",
            "staging-report.json",
            "inventory.json",
            "payload/data",
        ] {
            let fixture = Fixture::new();
            fixture.inventory();
            let report = fixture.stage(Duration::from_secs(1)).expect("staged set");
            fs::write(report.retained_directory.join(damaged_member), b"damaged")
                .expect("damage member");
            let error = fixture
                .stage(Duration::from_secs(1))
                .expect_err("damaged wrapper");
            assert!(error.contains(&report.retained_directory.display().to_string()));
            assert!(error.contains("cannot be verified"));
        }
        let fixture = Fixture::new();
        fixture.inventory();
        let report = fixture.stage(Duration::from_secs(1)).expect("staged set");
        fs::remove_file(report.retained_directory.join("set.json")).expect("remove descriptor");
        assert!(
            fixture
                .stage(Duration::from_secs(1))
                .expect_err("missing member")
                .contains("exactly four members")
        );

        let fixture = Fixture::new();
        fixture.inventory();
        let report = fixture.stage(Duration::from_secs(1)).expect("staged set");
        fs::set_permissions(
            report.retained_directory.join("set.json"),
            fs::Permissions::from_mode(0o666),
        )
        .expect("unsafe metadata mode");
        assert!(
            fixture
                .stage(Duration::from_secs(1))
                .expect_err("unsafe custody")
                .contains("file must be regular, caller-owned")
        );
    }

    /// # Panics
    /// Panics only if the isolated fixture or refusal contract fails.
    /// ´test:unit:staged-closure-refuses-changed-bytes-and-unsafe-custody´
    #[test]
    fn staged_closure_refuses_changed_bytes_and_unsafe_custody() {
        let fixture = Fixture::new();
        fixture.inventory();
        fixture.write("source/opt/tools/data", b"changed", 0o600);
        let changed = fixture
            .stage(Duration::from_secs(1))
            .expect_err("changed bytes");
        assert!(changed.contains("staged closure differs from reviewed inventory"));
        assert_eq!(fs::read_dir(fixture.path("sets")).expect("sets").count(), 0);

        let fixture = Fixture::new();
        fixture.inventory();
        fs::remove_file(fixture.path("source/opt/tools/data")).expect("remove data");
        symlink(
            fixture.path("selection"),
            fixture.path("source/opt/tools/data"),
        )
        .expect("unsafe source link");
        let linked = fixture
            .stage(Duration::from_secs(1))
            .expect_err("linked source");
        assert!(linked.contains("staged inventory refuses links"));
        assert_eq!(fs::read_dir(fixture.path("sets")).expect("sets").count(), 0);
    }

    /// # Panics
    /// Panics only if the isolated fixture or lock contract fails.
    /// ´test:unit:maintenance-lock-contention-is-bounded-and-releases´
    #[test]
    fn maintenance_lock_contention_is_bounded_and_releases() {
        let fixture = Fixture::new();
        fixture.inventory();
        let root = filesystem::directory(&fixture.path("sets")).expect("retained root");
        let held =
            filesystem::maintenance_guard(&root, &fixture.path("sets"), Duration::from_secs(1))
                .expect("first guard");
        let error = fixture
            .stage(Duration::from_millis(40))
            .expect_err("lock contention");
        assert!(error.contains("timed out"));
        drop(held);
        assert_eq!(
            fixture
                .stage(Duration::from_secs(1))
                .expect("released")
                .outcome,
            "staged"
        );
    }

    /// # Panics
    /// Panics only if the isolated fixture or damaged-set refusal fails.
    /// ´test:unit:damaged-retained-set-names-restoration-boundary´
    #[test]
    fn damaged_retained_set_names_restoration_boundary() {
        let fixture = Fixture::new();
        fixture.inventory();
        let set = fixture.stage(Duration::from_secs(1)).expect("stage set");
        fs::write(set.retained_directory.join("payload/data"), b"damaged").expect("damage fixture");
        let error = fixture
            .stage(Duration::from_secs(1))
            .expect_err("damaged set");
        assert!(error.contains(&set.retained_directory.display().to_string()));
        assert!(error.contains("restore it from reviewed evidence under maintenance"));
    }

    /// # Panics
    /// Panics only if the isolated fixture or refused-copy cleanup fails.
    /// ´test:unit:failed-retained-copy-removes-private-sibling´
    #[test]
    fn failed_retained_copy_removes_private_sibling() {
        let fixture = Fixture::new();
        let source = filesystem::directory(&fixture.path("source/opt/tools")).expect("source");
        let retained = filesystem::directory(&fixture.path("sets")).expect("retained");
        let mut entries = filesystem::inventory(&source, Path::new("")).expect("source inventory");
        entries[1].sha256 = "0".repeat(64);
        let error = filesystem::publish_retained_copy(
            &retained,
            &source,
            &entries,
            "candidate",
            b"inventory",
            b"descriptor",
            b"report",
        )
        .expect_err("second copy refused");
        assert!(error.contains("reviewed digest or mode differs"));
        assert!(
            fs::read_dir(fixture.path("sets"))
                .expect("retained root")
                .next()
                .is_none()
        );
    }

    /// # Panics
    /// Panics only if the isolated fixture or invocation refusal fails.
    /// ´test:unit:nonexecutable-invocation-refuses-before-publication´
    #[test]
    fn nonexecutable_invocation_refuses_before_publication() {
        let fixture = Fixture::new();
        fixture.write("source/opt/tools/bin/hook", b"second hook", 0o600);
        fixture.inventory();
        let error = fixture
            .stage(Duration::from_secs(1))
            .expect_err("nonexecutable hook");
        assert!(
            error.contains("invocation target is not executable in reviewed inventory: bin/hook")
        );
        assert!(
            fs::read_dir(fixture.path("sets"))
                .expect("retained root")
                .next()
                .is_none()
        );
    }

    /// # Panics
    /// Panics only if the isolated fixture or maintenance-lock mode fails.
    /// ´test:unit:maintenance-lock-has-exact-mode-and-refuses-existing-wrong-mode´
    #[test]
    fn maintenance_lock_has_exact_mode_and_refuses_existing_wrong_mode() {
        if std::env::var_os("SUPERLOOP_INSTALL_RESTRICTIVE_UMASK_CHILD").is_none() {
            let test_name = "retirement::retained_tests::maintenance_lock_has_exact_mode_and_refuses_existing_wrong_mode";
            let result = std::process::Command::new(std::env::current_exe().expect("test image"))
                .arg("--exact")
                .arg(test_name)
                .arg("--nocapture")
                .env("SUPERLOOP_INSTALL_RESTRICTIVE_UMASK_CHILD", "1")
                .output()
                .expect("run restrictive-umask witness");
            assert!(
                result.status.success(),
                "stdout={} stderr={}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            let output = String::from_utf8_lossy(&result.stdout);
            assert!(
                output.contains(&format!("test {test_name} ... ok")),
                "stdout={output}"
            );
            assert!(output.contains("1 passed; 0 failed"), "stdout={output}");
            return;
        }
        nix::sys::stat::umask(nix::sys::stat::Mode::from_bits_truncate(0o077));
        let fixture = Fixture::new();
        let root = filesystem::directory(&fixture.path("sets")).expect("retained root");
        let guard =
            filesystem::maintenance_guard(&root, &fixture.path("sets"), Duration::from_secs(1))
                .expect("maintenance guard");
        let lock = fixture.path("sets/.installation-maintenance.lock");
        assert_eq!(
            fs::metadata(&lock)
                .expect("lock metadata")
                .permissions()
                .mode()
                & 0o777,
            0o644
        );
        drop(guard);
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o600)).expect("wrong mode");
        let error =
            filesystem::maintenance_guard(&root, &fixture.path("sets"), Duration::from_secs(1))
                .expect_err("wrong-mode refusal");
        assert!(error.contains("must have mode 0644"));
        assert!(error.contains(&lock.display().to_string()));
        assert!(error.contains("deployment owner"));
    }

    /// # Panics
    /// Panics only if held installation custody survives a replaced stable name.
    /// ´test:unit:installation-guard-refuses-replaced-root-and-lock-names´
    #[test]
    fn installation_guard_refuses_replaced_root_and_lock_names() {
        let fixture = Fixture::new();
        let root = fixture.path("sets");
        let guard = RetainedInstallationGuard::acquire(&root, Duration::from_secs(1))
            .expect("held installation guard");
        guard.check_held().expect("unchanged root and lock");
        fs::rename(&root, fixture.path("moved-sets")).expect("move held root");
        fs::create_dir(&root).expect("replace retained root");
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700))
            .expect("private replacement root");
        let error = guard.check_held().expect_err("replaced root refusal");
        assert!(error.contains("no longer names the held installation root"));
        drop(guard);

        let guard = RetainedInstallationGuard::acquire(&root, Duration::from_secs(1))
            .expect("replacement root guard");
        let lock = root.join(".installation-maintenance.lock");
        fs::rename(&lock, root.join("former-lock")).expect("move held lock");
        fs::write(&lock, b"replacement").expect("replace lock");
        fs::set_permissions(&lock, fs::Permissions::from_mode(0o644)).expect("replacement mode");
        let error = guard.check_held().expect_err("replaced lock refusal");
        assert!(error.contains("no longer names the held mode-0644 lock"));
    }

    /// # Panics
    /// Panics only if the isolated fixture or guard release contract fails.
    /// ´test:unit:installation-guard-release-reports-unlock-and-retains-primary´
    #[test]
    fn installation_guard_release_reports_unlock_and_retains_primary() {
        let fixture = Fixture::new();
        let root = fixture.path("sets");
        let mut typed = RetainedInstallationGuard::acquire(&root, Duration::from_secs(1))
            .expect("acquire typed release guard");
        typed.inner.fail_unlock_for_test();
        let cause = typed.release().expect_err("typed unlock refusal");
        assert_eq!(cause.role, InstallationLockRole::Maintenance);
        assert_eq!(
            cause.unlock.raw_os_error(),
            Some(nix::errno::Errno::EIO as i32)
        );
        assert!(cause.close.is_none());
        let mut guard = RetainedInstallationGuard::acquire(&root, Duration::from_secs(1))
            .expect("acquire installation guard");
        guard.inner.fail_unlock_for_test();
        let error = std::panic::catch_unwind(|| guard.finish(Ok(()), "staging report publication"))
            .expect("failed unlock must not panic")
            .expect_err("failed unlock must refuse completion");
        assert!(error.contains("installation-maintenance guard unlock failed"));
        assert!(error.contains("completed phase: staging report publication"));
        assert!(error.contains("examine remaining maintenance state"));

        let second = Fixture::new();
        let root = second.path("sets");
        let mut guard = RetainedInstallationGuard::acquire(&root, Duration::from_secs(1))
            .expect("reacquire installation guard");
        guard.inner.fail_unlock_for_test();
        let error = guard
            .finish(
                Err::<(), _>("earlier verification refused".into()),
                "verification",
            )
            .expect_err("both failures must be reported");
        assert!(error.contains("earlier verification refused"));
        assert!(error.contains("installation-maintenance guard unlock failed"));
        assert!(error.contains("completed phase: verification"));
        let guard = RetainedInstallationGuard::acquire(&root, Duration::from_millis(100))
            .expect("failed release closed the local descriptor");
        guard.release().expect("release reacquired guard");
    }

    /// # Panics
    /// Panics only if the disposable fixture or staging release contract differs.
    /// ´test:unit:staging-release-failure-closes-lock-and-reports-last-completed-step´
    #[test]
    fn staging_release_failure_closes_lock_and_reports_last_completed_step() {
        for (existing, fail_report) in [(false, false), (false, true), (true, true)] {
            let fixture = Fixture::new();
            fixture.inventory();
            if existing {
                fixture
                    .stage(Duration::from_secs(1))
                    .expect("existing wrapper");
                fs::remove_file(fixture.path("report.json")).expect("remove first report");
            }
            if fail_report {
                fs::create_dir(fixture.path("report.json")).expect("blocked report path");
            }
            let invocations = Fixture::invocations();
            let inventory = fixture.path("reviewed.json");
            let stage = fixture.path("source");
            let retained_root = fixture.path("sets");
            let report = fixture.path("report.json");
            let prerequisites = ["system libc".into()];
            let args = RetainedSetArgs {
                inventory: &inventory,
                stage: &stage,
                retained_root: &retained_root,
                report: &report,
                build_identity: "fixture-build-v1",
                invocations: &invocations,
                store_format: "serial_v1",
                protocol: "fixture-v1",
                runtime_prerequisites: &prerequisites,
                lock_timeout: Duration::from_secs(1),
            };
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                stage_retained_set_with_acquire(&args, |root, timeout| {
                    let mut guard = RetainedInstallationGuard::acquire(root, timeout)?;
                    guard.inner.fail_unlock_for_test();
                    Ok(guard)
                })
            }))
            .expect("failed release does not panic");
            let error = outcome.expect_err("failed release refuses success");
            assert!(
                error.contains("installation-maintenance guard unlock failed"),
                "{error}"
            );
            assert!(
                error.contains("completed phase: retained wrapper publication")
                    == (fail_report && !existing),
                "{error}"
            );
            assert!(
                error.contains("completed phase: existing wrapper verification")
                    == (fail_report && existing),
                "{error}"
            );
            assert!(
                error.contains("completed phase: staging report publication") != fail_report,
                "{error}"
            );
            assert!(
                fixture
                    .path("sets")
                    .read_dir()
                    .expect("retained entries")
                    .any(|entry| { entry.expect("entry").file_type().expect("type").is_dir() })
            );
            if fail_report {
                assert!(error.contains("file must be regular"), "{error}");
            } else {
                let published: RetainedSetReport = serde_json::from_slice(
                    &fs::read(fixture.path("report.json")).expect("published report bytes"),
                )
                .expect("published report shape");
                assert_eq!(published.outcome, "staged");
                assert_eq!(published.prerequisite_verification, "unverified");
                assert!(published.retained_directory.join("set.json").is_file());
            }
            let guard = RetainedInstallationGuard::acquire(
                &fixture.path("sets"),
                Duration::from_millis(100),
            )
            .expect("staging failure closed its descriptor");
            guard.release().expect("release reacquired guard");
        }
    }

    /// # Panics
    /// Panics only if the isolated owner directory changes on a repeated establishment.
    /// ´test:unit:selection-directory-establishment-is-idempotent-and-keeps-ancestors-private´
    #[test]
    fn selection_directory_establishment_is_idempotent_and_keeps_ancestors_private() {
        let fixture = tempfile::tempdir().expect("fixture");
        let home = fixture.path().join("owner");
        fs::create_dir(&home).expect("owner home");
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).expect("private owner home");
        let target = home.join(".config/loops/program-selections.d");
        let established = establish_owner_selection_directory(&home).expect("establish");
        assert_eq!(established.path, target);
        assert_eq!(established.owner, nix::unistd::Uid::effective().as_raw());
        assert_eq!(established.mode, 0o755);
        assert!(established.created);
        for parent in [home.join(".config"), home.join(".config/loops")] {
            assert_eq!(
                fs::metadata(parent).expect("private ancestor").mode() & 0o777,
                0o700
            );
        }
        let before = fs::metadata(&target).expect("selection root");
        assert_eq!(before.mode() & 0o777, 0o755);
        let repeated = establish_owner_selection_directory(&home).expect("repeat");
        assert_eq!(repeated.path, target);
        assert_eq!(repeated.owner, established.owner);
        assert_eq!(repeated.mode, 0o755);
        assert!(!repeated.created);
        let after = fs::metadata(&target).expect("same root");
        assert_eq!(
            (before.dev(), before.ino(), before.mode()),
            (after.dev(), after.ino(), after.mode())
        );
    }

    /// # Panics
    /// Panics only if unsafe existing selection custody is accepted or changed.
    /// ´test:unit:selection-directory-establishment-refuses-unsafe-existing-custody´
    #[test]
    fn selection_directory_establishment_refuses_unsafe_existing_custody() {
        let fixture = tempfile::tempdir().expect("fixture");
        let replaceable = fixture.path().join("replaceable");
        let home = replaceable.join("owner");
        fs::create_dir(&replaceable).expect("parent");
        fs::create_dir(&home).expect("owner home");
        fs::set_permissions(&replaceable, fs::Permissions::from_mode(0o777))
            .expect("replaceable parent");
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).expect("private owner home");
        let error = establish_owner_selection_directory(&home).expect_err("replaceable ancestor");
        assert!(error.to_string().contains("replaceable ancestor"));
        assert!(!home.join(".config").exists());

        let safe_home = fixture.path().join("safe-owner");
        fs::create_dir(&safe_home).expect("safe home");
        fs::set_permissions(&safe_home, fs::Permissions::from_mode(0o700))
            .expect("private safe home");
        let target = safe_home.join(".config/loops/program-selections.d");
        fs::create_dir_all(&target).expect("existing selection root");
        fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).expect("wrong mode");
        let error = establish_owner_selection_directory(&safe_home).expect_err("wrong root mode");
        assert!(error.to_string().contains("mode 0755"));
        assert_eq!(
            fs::metadata(target).expect("unchanged root").mode() & 0o777,
            0o700
        );

        let linked_home = fixture.path().join("linked-owner");
        fs::create_dir(&linked_home).expect("linked owner home");
        fs::set_permissions(&linked_home, fs::Permissions::from_mode(0o700))
            .expect("private linked owner home");
        symlink(&safe_home, linked_home.join(".config")).expect("linked ancestor");
        let error = establish_owner_selection_directory(&linked_home).expect_err("linked ancestor");
        assert!(
            error
                .to_string()
                .contains("open selection directory component")
        );
        assert!(
            error
                .to_string()
                .contains(&linked_home.join(".config").display().to_string())
        );
        assert!(
            linked_home
                .join(".config")
                .symlink_metadata()
                .expect("unchanged link")
                .file_type()
                .is_symlink()
        );
    }

    /// # Panics
    /// Panics only if a non-directory HOME is classified as selection custody.
    /// ´test:unit:selection-directory-establishment-classifies-unopenable-home´
    #[test]
    fn selection_directory_establishment_classifies_unopenable_home() {
        let fixture = tempfile::tempdir().expect("fixture");
        let home = fixture.path().join("blocked-home");
        fs::write(&home, b"not a directory").expect("regular file at HOME");
        let error = establish_owner_selection_directory(&home).expect_err("unopenable HOME");
        assert_eq!(error.kind(), SelectionDirectoryErrorKind::InvalidHome);
        assert!(error.to_string().contains(&home.display().to_string()));
    }

    /// # Panics
    /// Panics only if a replaceable HOME parent is accepted as safe custody.
    /// ´test:unit:selection-directory-establishment-refuses-replaceable-home-parent´
    #[test]
    fn selection_directory_establishment_refuses_replaceable_home_parent() {
        let fixture = tempfile::tempdir().expect("fixture");
        let home = fixture.path().join("home");
        fs::create_dir(&home).expect("owner HOME");
        fs::set_permissions(fixture.path(), fs::Permissions::from_mode(0o777))
            .expect("replaceable HOME parent");
        let error = establish_owner_selection_directory(&home)
            .expect_err("replaceable HOME parent must refuse");
        assert_eq!(error.kind(), SelectionDirectoryErrorKind::InvalidHome);
        assert!(
            error
                .to_string()
                .contains(&fixture.path().display().to_string()),
            "{error}"
        );
    }

    /// # Panics
    /// Panics only if the system directory changes owner during this isolated check.
    /// ´test:unit:selection-directory-establishment-refuses-another-owner-home´
    #[test]
    #[allow(clippy::print_stderr)] // A skipped ownership witness must be visible to the test runner.
    fn selection_directory_establishment_refuses_another_owner_home() {
        let system_home = Path::new("/usr");
        let system_owner = fs::metadata(system_home).expect("system directory").uid();
        if system_owner == nix::unistd::Uid::effective().as_raw() {
            eprintln!("skipped other-owner HOME witness: /usr is owned by this test user");
            return;
        }
        let error = establish_owner_selection_directory(system_home).expect_err("other owner");
        assert!(error.to_string().contains("caller-owned"), "{error}");
        assert_eq!(error.kind(), SelectionDirectoryErrorKind::InvalidHome);
    }

    /// # Panics
    /// Panics only if the isolated retained-set reader differs from the fixture.
    /// ´test:unit:retained-set-lists-and-verifies-after-source-removal´
    #[test]
    fn retained_set_lists_and_verifies_after_source_removal() {
        let fixture = Fixture::new();
        fixture.inventory();
        let set = fixture.stage(Duration::from_secs(1)).expect("stage");
        fs::remove_dir_all(fixture.path("source")).expect("remove staging source");
        let listed = retained_list(&RetainedListArgs {
            retained_root: fixture.path("sets"),
        })
        .expect("list");
        assert!(listed.contains("status=published-staged"));
        assert!(listed.contains("recorded_bytes=verified"));
        assert!(listed.contains("proves no fresh payload"));
        let verified = retained_verify(&RetainedVerifyArgs {
            retained_root: fixture.path("sets"),
            set: set.set_identity,
        })
        .expect("verify");
        assert!(verified.contains("byte_verification=verified"));
        assert!(verified.contains("runtime_prerequisites=unverified"));
        assert!(verified.contains("no independent review approval"));
    }

    /// # Panics
    /// Panics only if damaged and incomplete fixture candidates are misclassified.
    /// ´test:unit:retained-list-keeps-damaged-and-incomplete-candidates-visible´
    #[test]
    fn retained_list_keeps_damaged_and_incomplete_candidates_visible() {
        let fixture = Fixture::new();
        fixture.inventory();
        let good = fixture.stage(Duration::from_secs(1)).expect("stage");
        fs::create_dir(fixture.path("sets/.retained-interrupted")).expect("private sibling");
        let bad = fixture.path(&format!("sets/{}", "b".repeat(64)));
        fs::create_dir(&bad).expect("damaged candidate");
        let listed = retained_list(&RetainedListArgs {
            retained_root: fixture.path("sets"),
        })
        .expect("list");
        assert!(listed.contains(&good.set_identity));
        assert!(listed.contains("status=incomplete-private"));
        assert!(listed.contains("status=damaged"));
        assert!(listed.contains("retained-list published=1 incomplete=1 damaged=1"));
    }

    /// # Panics
    /// Panics only if the read-only verification misses changed payload bytes.
    /// ´test:unit:retained-verification-refuses-payload-damage-without-mutating-it´
    #[test]
    fn retained_verification_refuses_payload_damage_without_mutating_it() {
        let fixture = Fixture::new();
        fixture.inventory();
        let set = fixture.stage(Duration::from_secs(1)).expect("stage");
        let path = set.retained_directory.join("payload/data");
        fs::write(&path, b"damaged bytes").expect("damage");
        let listed = retained_list(&RetainedListArgs {
            retained_root: fixture.path("sets"),
        })
        .expect("list metadata");
        assert!(listed.contains("status=published-staged"));
        let error = retained_verify(&RetainedVerifyArgs {
            retained_root: fixture.path("sets"),
            set: set.set_identity,
        })
        .expect_err("damaged payload");
        assert!(error.contains("retained payload differs"));
        assert_eq!(fs::read(path).expect("unchanged damage"), b"damaged bytes");
    }
}
