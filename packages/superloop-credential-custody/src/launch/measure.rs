//! Measure held artifact bytes and typed configuration; declarations are references only.
use super::{
    Result,
    policy::{Artifact, ArtifactRole, Case, Policy, Properties},
    require,
};
use crate::{identity::hash, receipt, record};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::CString;
use std::fs::File;
use std::io::ErrorKind;
use std::os::fd::AsRawFd as _;
use std::os::unix::fs::FileExt as _;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct ObjectIdentity {
    pub device: u64,
    pub inode: u64,
}
impl ObjectIdentity {
    pub fn of(file: &File) -> Result<Self> {
        let m = file.metadata().map_err(|_| "file-metadata")?;
        Ok(Self {
            device: m.dev(),
            inode: m.ino(),
        })
    }
}
#[derive(Debug)]
pub(super) struct HeldArtifact {
    pub id: String,
    pub role: ArtifactRole,
    pub file: File,
    path: PathBuf,
    pub object: ObjectIdentity,
    pub sha256: String,
    pub length: u64,
    owner: u32,
    mode: u32,
    stamp: (i64, i64, i64, i64),
    accepted_ctime: Mutex<(i64, i64)>,
    xattrs: BTreeMap<Vec<u8>, Vec<u8>>,
}
impl HeldArtifact {
    fn held_bytes(&self) -> Result<Vec<u8>> {
        let length = usize::try_from(self.length).map_err(|_| "file-read")?;
        let mut bytes = vec![0; length];
        let mut offset = 0;
        while offset < length {
            match self.file.read_at(&mut bytes[offset..], offset as u64) {
                Ok(0) => return Err("file-read"),
                Ok(n) => offset += n,
                Err(error) if error.kind() == ErrorKind::Interrupted => (),
                Err(_) => return Err("file-read"),
            }
        }
        Ok(bytes)
    }
    pub fn verify_bytes(&self) -> Result<()> {
        self.unchanged()?;
        let bytes = self.held_bytes()?;
        require(hash(&bytes) == self.sha256, "launch-artifact-drift")?;
        self.unchanged()
    }
    pub fn unchanged(&self) -> Result<()> {
        self.unchanged_with_hook(|| {})
    }
    pub(super) fn unchanged_with_hook(&self, hook: impl FnOnce()) -> Result<()> {
        let started = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "launch-artifact-changed")?;
        let m = self.file.metadata().map_err(|_| "file-metadata")?;
        require(
            ObjectIdentity::of(&self.file)? == self.object
                && m.len() == self.length
                && m.nlink() > 0
                && m.uid() == self.owner
                && m.mode() == self.mode
                && (m.mtime(), m.mtime_nsec()) == (self.stamp.0, self.stamp.1),
            "launch-artifact-changed",
        )?;
        let mut accepted_ctime = self
            .accepted_ctime
            .lock()
            .map_err(|_| "launch-artifact-changed")?;
        if (m.ctime(), m.ctime_nsec()) == *accepted_ctime {
            return Ok(());
        }
        // Path binding is checked on this slow path only; execution rebinds by inode.
        // A link or unlink changes ctime without changing this held inode's bytes.
        // Recheck the bytes and custody before accepting that metadata-only change.
        let bytes = self.held_bytes()?;
        require(hash(&bytes) == self.sha256, "launch-artifact-changed")?;
        require(
            file_xattrs(&self.file)? == self.xattrs,
            "launch-artifact-changed",
        )?;
        let current_path =
            receipt::walk(&self.path, false, true).map_err(|_| "launch-artifact-changed")?;
        require(
            ObjectIdentity::of(&current_path)? == self.object,
            "launch-artifact-changed",
        )?;
        hook();
        let after = self.file.metadata().map_err(|_| "file-metadata")?;
        require(
            ObjectIdentity::of(&self.file)? == self.object
                && after.len() == self.length
                && after.nlink() > 0
                && after.uid() == self.owner
                && after.mode() == self.mode
                && (after.mtime(), after.mtime_nsec()) == (self.stamp.0, self.stamp.1)
                && (after.ctime(), after.ctime_nsec()) == (m.ctime(), m.ctime_nsec()),
            "launch-artifact-changed",
        )?;
        // A recent ctime may share a filesystem timestamp tick with a later change.
        // Keep remeasuring until it is safely older than this check's start.
        if ctime_old_enough(m.ctime(), started) {
            *accepted_ctime = (m.ctime(), m.ctime_nsec());
        }
        drop(accepted_ctime);
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn cached_ctime(&self) -> Result<(i64, i64)> {
        self.accepted_ctime
            .lock()
            .map(|stamp| *stamp)
            .map_err(|_| "launch-artifact-changed")
    }
}

const RECENT_CTIME: (i64, i64) = (i64::MIN, -1);

fn ctime_old_enough(ctime_seconds: i64, started: std::time::Duration) -> bool {
    ctime_seconds < i64::try_from(started.as_secs()).unwrap_or(i64::MAX) - 1
}

pub(super) fn xattr_list_size(result: isize, errno: Option<i32>) -> Result<Option<usize>> {
    if result >= 0 {
        return usize::try_from(result).map(Some).map_err(|_| "file-xattr");
    }
    if matches!(errno, Some(code) if code == nix::libc::ENOTSUP || code == nix::libc::EOPNOTSUPP) {
        return Ok(None);
    }
    Err("file-xattr")
}

#[allow(unsafe_code)]
fn file_xattrs(file: &File) -> Result<BTreeMap<Vec<u8>, Vec<u8>>> {
    let fd = file.as_raw_fd();
    // Both calls use the held descriptor. A concurrent metadata change makes the
    // second call fail closed; admission and remeasurement then refuse the file.
    let names_len = unsafe { nix::libc::flistxattr(fd, std::ptr::null_mut(), 0) };
    let Some(names_len) =
        xattr_list_size(names_len, std::io::Error::last_os_error().raw_os_error())?
    else {
        return Ok(BTreeMap::new());
    };
    let mut names = vec![0u8; names_len];
    let read = unsafe { nix::libc::flistxattr(fd, names.as_mut_ptr().cast(), names.len()) };
    require(usize::try_from(read).ok() == Some(names_len), "file-xattr")?;
    let mut attributes = BTreeMap::new();
    for name in names
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
    {
        let name = CString::new(name).map_err(|_| "file-xattr")?;
        let length = unsafe { nix::libc::fgetxattr(fd, name.as_ptr(), std::ptr::null_mut(), 0) };
        let length = usize::try_from(length).map_err(|_| "file-xattr")?;
        let mut value = vec![0u8; length];
        let read = unsafe {
            nix::libc::fgetxattr(fd, name.as_ptr(), value.as_mut_ptr().cast(), value.len())
        };
        require(usize::try_from(read).ok() == Some(length), "file-xattr")?;
        attributes.insert(name.as_bytes().to_vec(), value);
    }
    Ok(attributes)
}
pub(super) struct CaseMeasurement {
    pub id: String,
    pub sha256: String,
}
pub(super) struct Admission {
    owner: u32,
    policy: Policy,
    policy_sha256: String,
    code_sha256: String,
    artifacts: Vec<HeldArtifact>,
    cases: Vec<CaseMeasurement>,
    fixture_image: ObjectIdentity,
}
impl Admission {
    pub const fn owner(&self) -> u32 {
        self.owner
    }
    pub const fn policy(&self) -> &Policy {
        &self.policy
    }
    pub fn policy_sha256(&self) -> &str {
        &self.policy_sha256
    }
    pub fn code_sha256(&self) -> &str {
        &self.code_sha256
    }
    pub fn artifacts(&self) -> &[HeldArtifact] {
        &self.artifacts
    }
    pub fn cases(&self) -> &[CaseMeasurement] {
        &self.cases
    }
    pub const fn fixture_image(&self) -> ObjectIdentity {
        self.fixture_image
    }
}
#[cfg(test)]
pub(super) fn admit_for_owner(bytes: &[u8], owner: u32) -> Result<Admission> {
    admit_bytes(bytes, owner)
}

pub(super) fn root_admission(path: &Path) -> Result<Admission> {
    require(
        nix::unistd::geteuid().is_root(),
        "launch-privilege-required",
    )?;
    admit_bytes(&receipt::parameters(path)?, 0)
}

// Observation opens measured metadata without granting any launcher effect.
pub(super) fn observation_admission(path: &Path) -> Result<Admission> {
    admit_bytes(&receipt::parameters(path)?, nix::unistd::geteuid().as_raw())
}

// The owner parameter belongs to the private core, never a CLI or policy field.
// The root adapter always passes zero. Ordinary-user tests exercise held files.
fn admit_bytes(bytes: &[u8], owner: u32) -> Result<Admission> {
    #[cfg(test)]
    super::test_support::assert_owned();
    let policy = super::policy::parse(bytes)?;
    // Empty-environment native sealing uses this fixed host-key path. Compare
    // before touching artifacts; the test-only owner adapter uses synthetic keys.
    require(
        owner != 0 || policy.host_key == Path::new("/var/lib/systemd/credential.secret"),
        "launch-host-key",
    )?;
    let mut objects = BTreeSet::new();
    let mut artifacts = Vec::new();
    for expected in &policy.artifacts {
        artifacts.push(measure_artifact(
            expected,
            policy.limits.artifact_bytes,
            owner,
            &mut objects,
        )?);
    }
    let cases = policy
        .cases
        .iter()
        .map(|case| measure_case(case, owner, policy.limits.case_ms))
        .collect::<Result<Vec<_>>>()?;
    artifacts.sort_by(|a, b| a.id.cmp(&b.id));
    let measured: Vec<_> = artifacts
        .iter()
        .map(|a| (&a.id, a.role, &a.sha256))
        .collect();
    let fixture_image = artifacts
        .iter()
        .find(|a| a.role == ArtifactRole::Fixture)
        .ok_or("launch-artifact-roster")?
        .object;
    Ok(Admission {
        owner,
        policy,
        policy_sha256: hash(bytes),
        code_sha256: canonical("custody-artifacts-v1", &measured)?,
        artifacts,
        cases,
        fixture_image,
    })
}

pub(super) fn canonical<T: Serialize>(domain: &str, value: &T) -> Result<String> {
    let encoded = serde_json::to_vec(value).map_err(|_| "launch-evidence-encoding")?;
    let mut framed = Vec::new();
    framed.extend_from_slice(&(domain.len() as u64).to_be_bytes());
    framed.extend_from_slice(domain.as_bytes());
    framed.extend_from_slice(&(encoded.len() as u64).to_be_bytes());
    framed.extend_from_slice(&encoded);
    Ok(hash(&framed))
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct ConfigurationMeasurement {
    pub raw_sha256: String,
    pub typed_sha256: String,
}
// A later adapter must supply actual loaded properties. This strict
// comparison/measurement core cannot attest to a manager it never contacts.
pub(super) fn configuration(
    expected: &Properties,
    observed: &[u8],
) -> Result<ConfigurationMeasurement> {
    require(
        observed.len() <= record::RECORD_LIMIT,
        "launch-configuration-size",
    )?;
    let actual: Properties =
        serde_json::from_slice(observed).map_err(|_| "launch-configuration-shape")?;
    require(&actual == expected, "launch-configuration-drift")?;
    Ok(ConfigurationMeasurement {
        raw_sha256: hash(observed),
        typed_sha256: canonical("custody-unit-properties-v1", &actual)?,
    })
}

fn measure_artifact(
    expected: &Artifact,
    limit: u64,
    owner: u32,
    objects: &mut BTreeSet<(u64, u64)>,
) -> Result<HeldArtifact> {
    let started = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "launch-artifact-custody")?;
    let file = receipt::walk(&expected.path, false, true)?;
    let m = file.metadata().map_err(|_| "file-metadata")?;
    require(
        m.is_file()
            && (m.uid() == owner
                || (matches!(
                    expected.role,
                    ArtifactRole::Library | ArtifactRole::Interpreter
                ) && m.uid() == 0))
            && m.nlink() > 0
            && m.mode() & 0o7022 == 0
            && m.len() <= limit,
        "launch-artifact-custody",
    )?;
    require(objects.insert((m.dev(), m.ino())), "launch-artifact-alias")?;
    let content = receipt::read_file(
        file.try_clone()
            .map_err(|error| crate::process::io_failure("file-read", error))?,
        limit,
        false,
    )?;
    let sha256 = hash(&content);
    require(sha256 == expected.expected_sha256, "launch-artifact-drift")?;
    let xattrs = file_xattrs(&file)?;
    let held = HeldArtifact {
        id: expected.id.clone(),
        role: expected.role,
        object: ObjectIdentity::of(&file)?,
        file,
        path: expected.path.clone(),
        sha256,
        length: m.len(),
        owner: m.uid(),
        mode: m.mode(),
        stamp: (m.mtime(), m.mtime_nsec(), m.ctime(), m.ctime_nsec()),
        accepted_ctime: Mutex::new(if ctime_old_enough(m.ctime(), started) {
            (m.ctime(), m.ctime_nsec())
        } else {
            RECENT_CTIME
        }),
        xattrs,
    };
    held.unchanged()?;
    Ok(held)
}
fn measure_case(case: &Case, owner: u32, timeout: u64) -> Result<CaseMeasurement> {
    let file = receipt::walk(&case.record, false, true)?;
    let m = file.metadata().map_err(|_| "file-metadata")?;
    require(
        m.is_file()
            && m.uid() == owner
            && m.mode() & 0o7777 == 0o444
            && m.nlink() == 1
            && m.len() <= record::RECORD_LIMIT as u64,
        "launch-public-case-custody",
    )?;
    let bytes = receipt::read_file(file, record::RECORD_LIMIT as u64, false)?;
    let sha256 = hash(&bytes);
    require(
        sha256 == case.expected_case_sha256,
        "launch-public-case-drift",
    )?;
    let streams = case
        .streams
        .each_ref()
        .map(|s| (s.name.as_str(), s.length, s.pattern.id()));
    crate::fixture::validate_launch_case(&bytes, &case.id, &streams, timeout)?;
    Ok(CaseMeasurement {
        id: case.id.clone(),
        sha256,
    })
}
