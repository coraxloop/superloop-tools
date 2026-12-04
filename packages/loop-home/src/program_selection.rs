//! Checked store-program selection documents and their registered-store binding.
//!
//! Publication locks and admission leases are supplied by the next part of this cut.

use std::collections::BTreeSet;
use std::fmt::{self, Write as _};
use std::fs::File;
use std::io::Read as _;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Component, Path, PathBuf};

use nix::fcntl::{OFlag, OpenHow, ResolveFlag, open, openat2};
use nix::sys::stat::{Mode, fstat};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::registry::Registry;

/// A selection is metadata, including a saved configuration, rather than request history.
/// The byte ceiling bounds one read even if a damaged document grows without limit.
pub const MAX_SELECTION_BYTES: u64 = 1_048_576;
const CHECKSUM_DOMAIN: &[u8] = b"superloop-store-program-selection-v1\0";

/// Stable classes for a selection read or binding refusal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectionFailureKind {
    Missing,
    Invalid,
    Conflict,
}

impl SelectionFailureKind {
    /// Stable detail prefix used by a later dispatch adapter.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Missing => "program-selection-missing",
            Self::Invalid => "program-selection-invalid",
            Self::Conflict => "program-selection-conflict",
        }
    }
}

/// A refusal names the registered store but never includes document contents.
#[derive(Debug)]
pub struct SelectionFailure {
    kind: SelectionFailureKind,
    store: String,
    detail: String,
}

impl SelectionFailure {
    fn new(kind: SelectionFailureKind, store: &str, detail: impl Into<String>) -> Self {
        Self {
            kind,
            store: store.to_owned(),
            detail: detail.into(),
        }
    }

    /// Stable refusal class.
    #[must_use]
    pub const fn kind(&self) -> SelectionFailureKind {
        self.kind
    }

    /// Actionable detail for the registered store.
    #[must_use]
    pub fn detail(&self) -> &str {
        &self.detail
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

    /// Read one registered store's selection before the guarded admission wrapper is added.
    /// This method is confined to this crate until that wrapper supplies the publication lock.
    ///
    /// # Errors
    /// Refuses a missing, unsafe, altered or differently bound selection.
    #[allow(dead_code)] // The locked admission wrapper follows in the next commit.
    pub(crate) fn read_unlocked(
        &self,
        registration: &StoreRegistration,
    ) -> Result<SelectionEnvelope, SelectionFailure> {
        let store = &registration.row.name;
        let filename = selection_filename(store);
        let file = openat2(
            &self.directory,
            filename.as_str(),
            OpenHow::new()
                .flags(OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK)
                .resolve(ResolveFlag::RESOLVE_NO_SYMLINKS | ResolveFlag::RESOLVE_BENEATH),
        )
        .map_err(|error| {
            if error == nix::errno::Errno::ENOENT {
                SelectionFailure::new(
                    SelectionFailureKind::Missing,
                    store,
                    "establish dispatch in the store conversion window",
                )
            } else {
                invalid(store, "selection document cannot be opened safely")
            }
        })?;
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

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::fs::{self, File};
    use std::os::unix::fs::PermissionsExt as _;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{
        AdmissionState, ProgramSetRef, SelectionBody, SelectionFailureKind, SelectionRoot,
        StoreFormat, bind_registered_store, body_bytes, decode_selection, encode_selection,
        selection_filename, selection_root_path,
    };

    static NEXT: AtomicU64 = AtomicU64::new(0);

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
    /// Panics if a selected root within the registration is refused, or a sibling is accepted.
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
        assert!(
            encode_selection(body.clone()).is_ok(),
            "root representation"
        );
        body.selected_root = PathBuf::from("/fixture/serial-state");
        assert_eq!(
            encode_selection(body)
                .expect_err("sibling representation")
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
}
