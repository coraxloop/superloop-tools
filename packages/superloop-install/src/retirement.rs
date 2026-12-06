//! Reviewed staged inventories and narrow home-prefix retirement.

mod filesystem;

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::Parser;
use serde::{Deserialize, Serialize};

type Result<T> = std::result::Result<T, String>;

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
        if !inventory
            .files
            .iter()
            .any(|entry| entry.destination == invocation.program && entry.mode & 0o111 != 0)
        {
            return Err(format!(
                "invocation executable absent from reviewed inventory: {}",
                invocation.program.display()
            ));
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
    let retained = filesystem::directory(args.retained_root)?;
    let _guard = filesystem::maintenance_guard(&retained, args.lock_timeout)?;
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
    if let Some(existing) = filesystem::optional_directory(&retained, Path::new(&identity))? {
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
    } else {
        filesystem::publish_retained_copy(
            &retained,
            &staged,
            &expected.files,
            &identity,
            &inventory_bytes,
            &descriptor_bytes,
            &report_bytes,
        )?;
    }
    filesystem::publish(args.report, &report)?;
    Ok(report)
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
    use std::os::unix::fs::{PermissionsExt as _, symlink};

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
            stage_retained_set(&RetainedSetArgs {
                inventory: &self.path("reviewed.json"),
                stage: &self.path("source"),
                retained_root: &self.path("sets"),
                report: &self.path("report.json"),
                build_identity: "fixture-build-v1",
                invocations,
                store_format: "serial-v1",
                protocol: "fixture-v1",
                runtime_prerequisites: &["system libc".into()],
                lock_timeout: timeout,
            })
        }

        fn stage(&self, timeout: Duration) -> Result<RetainedSetReport> {
            self.stage_with(timeout, &Self::invocations())
        }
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
            filesystem::maintenance_guard(&root, Duration::from_secs(1)).expect("first guard");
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
        assert!(error.contains("invocation executable absent from reviewed inventory: bin/hook"));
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
        let fixture = Fixture::new();
        let root = filesystem::directory(&fixture.path("sets")).expect("retained root");
        let guard = filesystem::maintenance_guard(&root, Duration::from_secs(1))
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
        let error = filesystem::maintenance_guard(&root, Duration::from_secs(1))
            .expect_err("wrong-mode refusal");
        assert!(error.contains("must have mode 0644"));
    }
}
