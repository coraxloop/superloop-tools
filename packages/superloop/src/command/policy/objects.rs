//! Inactive descriptor-bound reader for addressed public learned objects.

use super::*;
use execute_command::request::MatchKey;
use execute_command::snapshot::{
    AdmittedPolicyBinding, PolicyObjectKind, SelectedPolicy, SmallPolicySnapshot, SnapshotRefusal,
    read_selected_group,
};
use nix::errno::Errno;
use nix::fcntl::{OpenHow, ResolveFlag, openat2};
use nix::sys::stat::FileStat;
use std::io::Read as _;

/// Object acquisition faults distinguish custody from unavailable content.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::command) enum ObjectReadFault {
    MissingObjectsDirectory,
    MissingObject,
    Read,
    AccessDenied,
    UnsafeCustody(CustodyFault),
    ByteBound,
}

/// Whether a custody failure was observed or the required check could not be established.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::command) enum CustodyFault {
    Observed,
    Unestablished,
}

#[cfg(test)]
type StatInspector = fn(&OwnedFd) -> Result<FileStat, Errno>;

/// A selection refusal retains the custody subcause until the command boundary.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(in crate::command) enum PolicySelectionRefusal {
    Snapshot(SnapshotRefusal),
    Custody(CustodyFault),
}

impl PolicySelectionRefusal {
    /// Render the existing public class and bounded detail at the command boundary.
    pub(in crate::command) fn into_command_error(self) -> Error {
        match self {
            Self::Snapshot(refusal) => public_snapshot_refusal(refusal),
            Self::Custody(CustodyFault::Observed) => Error::named(
                "execute-command-snapshot-custody",
                "published policy object custody check failed; ask the provisioning principal to restore the required custody",
            ),
            Self::Custody(CustodyFault::Unestablished) => Error::named(
                "execute-command-snapshot-custody",
                "published policy object custody could not be established; ask the provisioning principal to establish the required custody",
            ),
        }
    }
}

const fn custody_open_fault(error: Errno) -> ObjectReadFault {
    match error {
        Errno::ELOOP | Errno::EXDEV | Errno::ENOTDIR => {
            ObjectReadFault::UnsafeCustody(CustodyFault::Observed)
        }
        _ => ObjectReadFault::UnsafeCustody(CustodyFault::Unestablished),
    }
}

const fn content_open_fault(error: Errno) -> ObjectReadFault {
    match error {
        Errno::EACCES | Errno::EPERM => ObjectReadFault::AccessDenied,
        Errno::ENOENT => ObjectReadFault::MissingObject,
        Errno::ELOOP | Errno::EXDEV | Errno::ENOTDIR => custody_open_fault(error),
        _ => ObjectReadFault::Read,
    }
}

fn relative_open(parent: &OwnedFd, name: &Path, flags: OFlag) -> Result<OwnedFd, Errno> {
    openat2(
        parent,
        name,
        OpenHow::new()
            .flags(flags | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )
}

fn checked_objects(policy: &OwnedFd, owner: u32, gid: u32) -> Result<OwnedFd, ObjectReadFault> {
    let objects = relative_open(
        policy,
        Path::new("objects"),
        OFlag::O_PATH | OFlag::O_DIRECTORY,
    )
    .map_err(|error| match error {
        Errno::ENOENT => ObjectReadFault::MissingObjectsDirectory,
        _ => custody_open_fault(error),
    })?;
    let stat =
        fstat(&objects).map_err(|_| ObjectReadFault::UnsafeCustody(CustodyFault::Unestablished))?;
    if stat.st_uid != owner
        || stat.st_gid != gid
        || stat.st_mode & 0o7777 != 0o2750
        || stat.st_mode & nix::libc::S_IFMT != nix::libc::S_IFDIR
    {
        return Err(ObjectReadFault::UnsafeCustody(CustodyFault::Observed));
    }
    Ok(objects)
}

fn checked_object_bytes(
    objects: &OwnedFd,
    kind: PolicyObjectKind,
    digest: &str,
    limit: usize,
    owner: u32,
    gid: u32,
) -> Result<Vec<u8>, ObjectReadFault> {
    checked_object_bytes_with(
        objects,
        kind,
        digest,
        limit,
        owner,
        gid,
        (
            |name| {
                relative_open(objects, name, OFlag::O_RDONLY | OFlag::O_NONBLOCK)
                    .map_err(content_open_fault)
            },
            |file| fstat(file),
        ),
    )
}

fn checked_object_bytes_with(
    objects: &OwnedFd,
    kind: PolicyObjectKind,
    digest: &str,
    limit: usize,
    owner: u32,
    gid: u32,
    checks: (
        impl FnOnce(&Path) -> Result<OwnedFd, ObjectReadFault>,
        impl FnOnce(&OwnedFd) -> Result<FileStat, Errno>,
    ),
) -> Result<Vec<u8>, ObjectReadFault> {
    let (open_content, inspect_first) = checks;
    let suffix = match kind {
        PolicyObjectKind::Manifest => "manifest",
        PolicyObjectKind::Group => "group",
    };
    let name = format!("{digest}.{suffix}");
    let name = Path::new(&name);
    let checked = relative_open(objects, name, OFlag::O_PATH).map_err(|error| match error {
        Errno::ENOENT => ObjectReadFault::MissingObject,
        _ => custody_open_fault(error),
    })?;
    let expected = inspect_first(&checked)
        .map_err(|_| ObjectReadFault::UnsafeCustody(CustodyFault::Unestablished))?;
    if expected.st_mode & nix::libc::S_IFMT != nix::libc::S_IFREG
        || expected.st_uid != owner
        || expected.st_gid != gid
        || expected.st_mode & 0o7777 != 0o640
    {
        return Err(ObjectReadFault::UnsafeCustody(CustodyFault::Observed));
    }
    let file = match open_content(name) {
        Ok(file) => File::from(file),
        Err(fault) => {
            if matches!(fault, ObjectReadFault::UnsafeCustody(_)) {
                return Err(fault);
            }
            // A denied content open is unavailable only if the checked entry
            // still names that object. A replacement has no established custody.
            let current =
                relative_open(objects, name, OFlag::O_PATH).map_err(|error| match error {
                    Errno::ENOENT => ObjectReadFault::MissingObject,
                    _ => custody_open_fault(error),
                })?;
            let current = fstat(&current)
                .map_err(|_| ObjectReadFault::UnsafeCustody(CustodyFault::Unestablished))?;
            if !same_checked_object(&expected, &current, owner, gid) {
                return Err(ObjectReadFault::UnsafeCustody(CustodyFault::Observed));
            }
            if fault == ObjectReadFault::MissingObject {
                return Err(ObjectReadFault::UnsafeCustody(CustodyFault::Unestablished));
            }
            return Err(fault);
        }
    };
    let actual =
        fstat(&file).map_err(|_| ObjectReadFault::UnsafeCustody(CustodyFault::Unestablished))?;
    if !same_checked_object(&expected, &actual, owner, gid) {
        return Err(ObjectReadFault::UnsafeCustody(CustodyFault::Observed));
    }
    let mut bytes = Vec::new();
    file.take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| ObjectReadFault::Read)?;
    if bytes.len() > limit {
        return Err(ObjectReadFault::ByteBound);
    }
    Ok(bytes)
}

const fn same_checked_object(expected: &FileStat, actual: &FileStat, owner: u32, gid: u32) -> bool {
    actual.st_dev == expected.st_dev
        && actual.st_ino == expected.st_ino
        && actual.st_mode & nix::libc::S_IFMT == nix::libc::S_IFREG
        && actual.st_uid == owner
        && actual.st_gid == gid
        && actual.st_mode & 0o7777 == 0o640
}

/// Retained admission evidence and the held policy directory for one selection.
pub(in crate::command) struct PolicyObjects {
    policy: OwnedFd,
    snapshot_bytes: Vec<u8>,
    loop_name: String,
    uid: u32,
    root: String,
    owner: u32,
    gid: u32,
    #[cfg(test)]
    inspect_first: Option<StatInspector>,
}

impl PolicyObjects {
    /// Validate the retained envelope for a command that needs no learned group.
    pub(in crate::command) fn admitted_snapshot(
        &self,
    ) -> Result<(SmallPolicySnapshot, String), PolicySelectionRefusal> {
        let binding = AdmittedPolicyBinding {
            loop_name: &self.loop_name,
            loop_uid: self.uid,
            root: &self.root,
        };
        let snapshot = SmallPolicySnapshot::decode_admitted(&self.snapshot_bytes, binding)
            .map_err(PolicySelectionRefusal::Snapshot)?;
        let digest = execute_command::rubric::sha256_digest(&self.snapshot_bytes);
        Ok((snapshot, digest))
    }

    #[cfg(test)]
    pub(in crate::command) fn from_fixture(
        policy: File,
        snapshot_bytes: Vec<u8>,
        loop_name: &str,
        root: &str,
    ) -> Self {
        Self {
            policy: policy.into(),
            snapshot_bytes,
            loop_name: loop_name.to_owned(),
            uid: nix::unistd::geteuid().as_raw(),
            root: root.to_owned(),
            owner: nix::unistd::geteuid().as_raw(),
            gid: nix::unistd::getegid().as_raw(),
            inspect_first: None,
        }
    }

    /// Capture the same authenticated root and policy directory as the direct reader.
    /// The current production route continues to use its schema-one reader.
    pub(in crate::command) fn capture_registered(loop_name: &str) -> Result<Self, Error> {
        Self::capture_registered_with(loop_name, admitted_policy)
    }

    fn capture_registered_with(
        loop_name: &str,
        admit: impl FnOnce(&str) -> Result<PolicyAdmission, Error>,
    ) -> Result<Self, Error> {
        let PolicyAdmission {
            root,
            policy,
            owner,
            uid,
            gid,
            ..
        } = admit(loop_name)?;
        let snapshot_bytes = read_snapshot_bytes(&policy, owner, gid)?;
        let root = root
            .to_str()
            .ok_or_else(|| custody("registered root is not UTF-8"))?
            .to_owned();
        Ok(Self {
            policy,
            snapshot_bytes,
            loop_name: loop_name.to_owned(),
            uid,
            root,
            owner,
            gid,
            #[cfg(test)]
            inspect_first: None,
        })
    }

    /// Validate the retained snapshot before asking for the selected objects.
    fn select(&self, key: &MatchKey) -> Result<SelectedPolicy<ObjectReadFault>, SnapshotRefusal> {
        self.select_observed(key, |_| {})
    }

    /// Map custody before a selected observation can enter judgement.
    pub(in crate::command) fn select_public(
        &self,
        key: &MatchKey,
    ) -> Result<SelectedPolicy<ObjectReadFault>, PolicySelectionRefusal> {
        public_selection(self.select(key).map_err(PolicySelectionRefusal::Snapshot)?)
    }

    fn select_observed(
        &self,
        key: &MatchKey,
        after_read: impl FnMut(PolicyObjectKind),
    ) -> Result<SelectedPolicy<ObjectReadFault>, SnapshotRefusal> {
        self.select_with_content(key, after_read, |directory, name| {
            relative_open(directory, name, OFlag::O_RDONLY | OFlag::O_NONBLOCK)
        })
    }

    fn select_with_content(
        &self,
        key: &MatchKey,
        after_read: impl FnMut(PolicyObjectKind),
        open_content: impl FnMut(&OwnedFd, &Path) -> Result<OwnedFd, Errno>,
    ) -> Result<SelectedPolicy<ObjectReadFault>, SnapshotRefusal> {
        self.select_with_checks(key, after_read, open_content, |file| {
            #[cfg(test)]
            if let Some(inspect) = self.inspect_first {
                return inspect(file);
            }
            fstat(file)
        })
    }

    fn select_with_checks(
        &self,
        key: &MatchKey,
        mut after_read: impl FnMut(PolicyObjectKind),
        mut open_content: impl FnMut(&OwnedFd, &Path) -> Result<OwnedFd, Errno>,
        mut inspect_first: impl FnMut(&OwnedFd) -> Result<FileStat, Errno>,
    ) -> Result<SelectedPolicy<ObjectReadFault>, SnapshotRefusal> {
        let binding = AdmittedPolicyBinding {
            loop_name: &self.loop_name,
            loop_uid: self.uid,
            root: &self.root,
        };
        let mut objects: Option<Result<OwnedFd, ObjectReadFault>> = None;
        read_selected_group(&self.snapshot_bytes, binding, key, |kind, digest, limit| {
            let held =
                objects.get_or_insert_with(|| checked_objects(&self.policy, self.owner, self.gid));
            let result = match held {
                Ok(directory) => checked_object_bytes_with(
                    directory,
                    kind,
                    digest,
                    limit,
                    self.owner,
                    self.gid,
                    (
                        |name| open_content(directory, name).map_err(content_open_fault),
                        |file| inspect_first(file),
                    ),
                ),
                Err(fault) => Err(*fault),
            };
            if result.is_ok() {
                after_read(kind);
            }
            result
        })
    }
}

/// Existing direct-command classes for failures before learned-object selection.
fn public_snapshot_refusal(refusal: SnapshotRefusal) -> Error {
    match refusal {
        SnapshotRefusal::Shape => Error::named(
            "execute-command-record-shape",
            "published policy snapshot is invalid; ask the owner to republish it",
        ),
        SnapshotRefusal::Binding(_) => Error::named(
            "execute-command-snapshot-identity",
            "published policy snapshot differs from its admitted loop binding; ask the owner to republish it",
        ),
    }
}

fn public_selection(
    selected: SelectedPolicy<ObjectReadFault>,
) -> Result<SelectedPolicy<ObjectReadFault>, PolicySelectionRefusal> {
    if let execute_command::snapshot::SelectedLearned::Unavailable(
        execute_command::snapshot::LearnedUnavailable::Read {
            cause: ObjectReadFault::UnsafeCustody(cause),
            ..
        },
    ) = &selected.learned
    {
        Err(PolicySelectionRefusal::Custody(*cause))
    } else {
        Ok(selected)
    }
}

#[cfg(test)]
mod tests;
