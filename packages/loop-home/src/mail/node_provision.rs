//! Administrator-only mailbox root preparation and retained-root inspection.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fmt;
use std::fs::File;
use std::io;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use nix::fcntl::{Flock, FlockArg, RenameFlags, renameat2};
use nix::sys::stat::{Mode, fchmod, mkdirat};
use nix::unistd::{Gid, Uid, UnlinkatFlags, fchown, unlinkat};

use super::acl::{self, NodeRootAcl};
use super::io as mail_io;
use super::journal::MailError;
use super::node_resolver::{Identity, NodeResolver};

const FOLDERS: [&str; 5] = ["draft", "outbox", "inbox", "sent", "read"];

#[derive(Debug)]
pub struct ProvisionError(String);

impl fmt::Display for ProvisionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProvisionError {}

impl From<io::Error> for ProvisionError {
    fn from(error: io::Error) -> Self {
        Self(error.to_string())
    }
}

impl From<nix::errno::Errno> for ProvisionError {
    fn from(error: nix::errno::Errno) -> Self {
        Self(error.to_string())
    }
}

impl From<super::journal::MailError> for ProvisionError {
    fn from(error: super::journal::MailError) -> Self {
        Self(error.to_string())
    }
}

type Result<T> = std::result::Result<T, ProvisionError>;

fn refuse(reason: impl Into<String>) -> ProvisionError {
    ProvisionError(reason.into())
}

fn acl_at<T>(path: &Path, result: std::result::Result<T, MailError>) -> Result<T> {
    result.map_err(|error| refuse(format!("mailbox {}: {error}", path.display())))
}

fn folder_custody(folder: &str, account: Identity, service: Identity) -> (Identity, u32) {
    if folder == "draft" || folder == "read" {
        (account, 0o700)
    } else {
        (service, 0o1770)
    }
}

fn checked_directory(file: &File, path: &Path, owner: Identity, mode: u32) -> Result<()> {
    let metadata = file.metadata()?;
    if !metadata.is_dir()
        || metadata.uid() != owner.uid
        || metadata.gid() != owner.gid
        || metadata.mode() & 0o7777 != mode
    {
        return Err(refuse(format!(
            "mailbox {}: expected directory owner {}:{} and mode {mode:04o}; found {}:{} and {:04o}",
            path.display(),
            owner.uid,
            owner.gid,
            metadata.uid(),
            metadata.gid(),
            metadata.mode() & 0o7777
        )));
    }
    Ok(())
}

fn child(parent: &File, name: &str) -> Result<File> {
    Ok(mail_io::child(parent, Path::new(name), true)?)
}

fn owner_directory(parent: &File, name: &str, owner: Identity, mode: u32) -> Result<File> {
    mkdirat(parent, name, Mode::from_bits_truncate(0o700))?;
    let directory = child(parent, name)?;
    fchown(
        &directory,
        Some(Uid::from_raw(owner.uid)),
        Some(Gid::from_raw(owner.gid)),
    )?;
    fchmod(&directory, Mode::from_bits_truncate(mode))?;
    directory.sync_all()?;
    parent.sync_all()?;
    Ok(directory)
}

const fn root_identity() -> Identity {
    Identity { uid: 0, gid: 0 }
}

/// Read back the five folders' owners, modes and ACLs under one opened root.
fn verify_folders(root: &File, base: &Path, account: Identity, service: Identity) -> Result<()> {
    for folder in FOLDERS {
        let path = base.join(folder);
        let directory = mail_io::search_child(root, Path::new(folder))
            .map_err(|error| refuse(format!("mailbox {}: {error}", path.display())))?;
        let account_owned = folder == "draft" || folder == "read";
        let (owner, mode) = folder_custody(folder, account, service);
        checked_directory(&directory, &path, owner, mode)?;
        let acls = if account_owned {
            acl::node_no_acl(&directory)
        } else {
            acl::node_exchange_verify(&directory, account.uid).and_then(|()| {
                if folder == "outbox" {
                    acl::node_outbox_default_verify(&directory, service.uid)
                } else {
                    acl::node_no_default(&directory)
                }
            })
        };
        acl_at(&path, acls)?;
    }
    Ok(())
}

fn inspect_active_root(
    root: &File,
    path: &Path,
    name: &str,
    account: Identity,
    service: Identity,
) -> Result<()> {
    checked_directory(root, path, root_identity(), 0o710)?;
    let state = acl_at(
        path,
        acl::node_no_default(root)
            .and_then(|()| acl::node_root_state(root, service.uid, account.uid)),
    )?;
    match state {
        NodeRootAcl::Active => verify_folders(root, path, account, service),
        NodeRootAcl::Sealed => Err(refuse(format!(
            "Mailbox {name} contains retained mail for its previous holder at {}. Choose another name, or ask the administrator to reopen it for that same holder.",
            path.display()
        ))),
        NodeRootAcl::DifferentAccount(previous) => Err(refuse(format!(
            "mailbox {}: changed uid from {previous} to {}; withdraw and reconcile this root, never change its ownership in place",
            path.display(),
            account.uid
        ))),
    }
}

/// Open an administrator-owned spool whose accounts directory already exists.
/// The preparation directory is created only after a complete candidate is checked.
pub struct NodeProvisioner {
    root: File,
    accounts: File,
    path: PathBuf,
}

fn inspect_opened_spool(path: &Path, root: &File, accounts: &File) -> Result<()> {
    checked_directory(root, path, root_identity(), 0o711)?;
    acl_at(path, acl::node_no_acl(root))?;
    checked_directory(accounts, &path.join("accounts"), root_identity(), 0o711)?;
    acl_at(&path.join("accounts"), acl::node_no_acl(accounts))?;
    Ok(())
}

/// Read the shared search-only root and accounts directory without provisioning.
pub(crate) fn inspect_spool(path: &Path) -> Result<()> {
    let root = mail_io::search_directory(path)?;
    let accounts = mail_io::search_child(&root, Path::new("accounts"))?;
    inspect_opened_spool(path, &root, &accounts)
}

fn retained_roots(path: &Path, accounts: &File, resolver: &NodeResolver) -> Result<Vec<String>> {
    let mut candidate_uids = BTreeMap::new();
    for row in resolver.accounts() {
        let name = row.name();
        let account = resolver.identity(name).ok_or_else(|| {
            refuse(format!(
                "mailbox {}: resolved account absent",
                path.join("accounts").join(name).display()
            ))
        })?;
        candidate_uids.insert(account.uid, name);
    }
    let mut awaiting_seal = Vec::new();
    for entry in mail_io::names(accounts)? {
        let name = entry.to_str().ok_or_else(|| {
            refuse(format!(
                "mailbox {}: retained root name is not text",
                path.join("accounts").join(&entry).display()
            ))
        })?;
        if resolver.identity(name).is_some() {
            continue;
        }
        let place = path.join("accounts").join(name);
        let root = mail_io::search_child(accounts, Path::new(name))
            .map_err(|error| refuse(format!("mailbox {}: {error}", place.display())))?;
        checked_directory(&root, &place, root_identity(), 0o710)?;
        acl_at(&place, acl::node_no_default(&root))?;
        if let Some(uid) = acl_at(
            &place,
            acl::node_root_grantee(&root, resolver.service().uid),
        )? {
            if let Some(candidate) = candidate_uids.get(&uid) {
                return Err(refuse(format!(
                    "mailbox {} still grants uid {uid} claimed by {}; seal the retained root before activating that identity",
                    place.display(),
                    path.join("accounts").join(candidate).display()
                )));
            }
            awaiting_seal.push(name.to_owned());
        }
    }
    awaiting_seal.sort();
    Ok(awaiting_seal)
}

/// Read retained roots awaiting sealing without inspecting unrelated active folders.
pub(crate) fn retained_roots_awaiting_seal(
    path: &Path,
    resolver: &NodeResolver,
) -> Result<Vec<String>> {
    inspect_spool(path)?;
    let accounts = mail_io::search_child(&mail_io::search_directory(path)?, Path::new("accounts"))?;
    retained_roots(path, &accounts, resolver)
}

/// Check active roots and read unsealed retained roots from the folders alone.
pub(crate) fn inspect_snapshot_roots(path: &Path, resolver: &NodeResolver) -> Result<Vec<String>> {
    inspect_spool(path)?;
    let accounts = mail_io::search_child(&mail_io::search_directory(path)?, Path::new("accounts"))?;
    for row in resolver.accounts() {
        let name = row.name();
        let place = path.join("accounts").join(name);
        let account = resolver.identity(name).ok_or_else(|| {
            refuse(format!(
                "mailbox {}: resolved account absent",
                place.display()
            ))
        })?;
        let root = mail_io::search_child(&accounts, Path::new(name)).map_err(|error| {
            refuse(format!(
                "mailbox {}: {error}; prepare this root before reload",
                place.display()
            ))
        })?;
        inspect_active_root(&root, &place, name, account, resolver.service())?;
    }
    retained_roots(path, &accounts, resolver)
}

impl NodeProvisioner {
    /// # Errors
    /// Refuses nonadministrative callers, links and parents wider than search-only.
    pub fn open(path: &Path) -> Result<Self> {
        if !nix::unistd::geteuid().is_root() {
            return Err(refuse("mailbox provisioning requires administrator uid 0"));
        }
        let root = mail_io::absolute(path, true)?;
        let accounts = child(&root, "accounts")?;
        inspect_opened_spool(path, &root, &accounts)?;
        Ok(Self {
            root,
            accounts,
            path: path.to_owned(),
        })
    }

    fn root_path(&self, name: &str) -> PathBuf {
        self.path.join("accounts").join(name)
    }

    fn present_root(&self, name: &str) -> Result<Option<File>> {
        match mail_io::child(&self.accounts, Path::new(name), true) {
            Ok(file) => Ok(Some(file)),
            Err(super::journal::MailError::Io(error))
                if error.kind() == io::ErrorKind::NotFound =>
            {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    fn inspect_account(&self, name: &str, account: Identity, service: Identity) -> Result<bool> {
        let Some(root) = self.present_root(name)? else {
            return Ok(false);
        };
        self.inspect_root(&root, name, account, service)?;
        Ok(true)
    }

    /// Check an already opened root, so that a later change acts on the object checked.
    fn inspect_root(
        &self,
        root: &File,
        name: &str,
        account: Identity,
        service: Identity,
    ) -> Result<()> {
        let path = self.root_path(name);
        inspect_active_root(root, &path, name, account, service)
    }

    /// Inspect every candidate root before creating or changing any one of them.
    ///
    /// # Errors
    /// Refuses sealed, mismapped or drifted existing roots with a named path.
    pub fn inspect_candidate(&self, resolver: &NodeResolver) -> Result<()> {
        for row in resolver.accounts() {
            let account = resolver.identity(row.name()).ok_or_else(|| {
                refuse(format!(
                    "account {:?}: identity absent from resolved snapshot",
                    row.name()
                ))
            })?;
            self.inspect_account(row.name(), account, resolver.service())?;
        }
        Ok(())
    }

    fn preparation_parent(&self) -> Result<File> {
        match mkdirat(&self.root, ".provisioning", Mode::from_bits_truncate(0o700)) {
            Ok(()) | Err(nix::errno::Errno::EEXIST) => {}
            Err(error) => return Err(error.into()),
        }
        let parent = child(&self.root, ".provisioning")?;
        checked_directory(
            &parent,
            &self.path.join(".provisioning"),
            root_identity(),
            0o700,
        )?;
        acl_at(&self.path.join(".provisioning"), acl::node_no_acl(&parent))?;
        Ok(parent)
    }

    fn inspect_incomplete(
        &self,
        parent: &File,
        name: &str,
    ) -> Result<Option<(File, Vec<std::ffi::OsString>)>> {
        let stage = match mail_io::child(parent, Path::new(name), true) {
            Ok(stage) => stage,
            Err(super::journal::MailError::Io(error))
                if error.kind() == io::ErrorKind::NotFound =>
            {
                return Ok(None);
            }
            Err(error) => {
                return Err(refuse(format!(
                    "unfinished preparation {}: {error}",
                    self.path.join(".provisioning").join(name).display()
                )));
            }
        };
        let stage_path = self.path.join(".provisioning").join(name);
        let info = stage.metadata()?;
        if info.uid() != 0 || info.gid() != 0 {
            return Err(refuse(format!(
                "unfinished preparation {}: owner differs",
                stage_path.display()
            )));
        }
        let names = mail_io::names(&stage)?;
        for entry in &names {
            if !FOLDERS.iter().any(|folder| OsStr::new(folder) == entry) {
                return Err(refuse(format!(
                    "unfinished preparation {} contains unexpected entry {}",
                    stage_path.display(),
                    entry.to_string_lossy()
                )));
            }
            let directory = mail_io::child(&stage, Path::new(entry), true).map_err(|error| {
                refuse(format!(
                    "unfinished preparation {}: {error}",
                    stage_path.join(entry).display()
                ))
            })?;
            if !mail_io::names(&directory)?.is_empty() {
                return Err(refuse(format!(
                    "unfinished preparation {} is not empty",
                    stage_path.join(entry).display()
                )));
            }
        }
        Ok(Some((stage, names)))
    }

    fn clear_incomplete(&self, parent: &File, name: &str) -> Result<()> {
        let Some((stage, names)) = self.inspect_incomplete(parent, name)? else {
            return Ok(());
        };
        for folder in FOLDERS {
            if names.iter().any(|entry| entry == OsStr::new(folder)) {
                unlinkat(&stage, folder, UnlinkatFlags::RemoveDir)?;
            }
        }
        unlinkat(parent, name, UnlinkatFlags::RemoveDir)?;
        parent.sync_all()?;
        Ok(())
    }

    fn prepare_one(
        &self,
        parent: &File,
        name: &str,
        account: Identity,
        service: Identity,
    ) -> Result<()> {
        self.clear_incomplete(parent, name)?;
        let stage = owner_directory(parent, name, root_identity(), 0o700)?;
        for folder in FOLDERS {
            let (owner, mode) = folder_custody(folder, account, service);
            let directory = owner_directory(&stage, folder, owner, mode)?;
            if folder != "draft" && folder != "read" {
                let path = self.path.join(".provisioning").join(name).join(folder);
                acl_at(&path, acl::node_exchange_grant(&directory, account.uid))?;
                if folder == "outbox" {
                    acl_at(
                        &path,
                        acl::node_outbox_default_grant(&directory, service.uid),
                    )?;
                }
            }
            directory.sync_all()?;
        }
        let stage_path = self.path.join(".provisioning").join(name);
        acl_at(
            &stage_path,
            acl::node_root_grant(&stage, service.uid, account.uid),
        )?;
        checked_directory(&stage, &stage_path, root_identity(), 0o710)?;
        verify_folders(&stage, &stage_path, account, service)?;
        stage.sync_all()?;
        parent.sync_all()?;
        renameat2(
            parent,
            name,
            &self.accounts,
            name,
            RenameFlags::RENAME_NOREPLACE,
        )?;
        self.accounts.sync_all()?;
        Ok(())
    }

    /// Create missing mailbox roots after all candidate roots have passed inspection.
    /// A private interrupted preparation is cleared only when it contains the five
    /// empty directories made by this routine; any other content is preserved and refused.
    ///
    /// # Errors
    /// Refuses a stale or occupied root, unexpected preparation content, or failed custody writes.
    pub fn prepare_all(&self, resolver: &NodeResolver) -> Result<usize> {
        let _lock = Flock::lock(self.root.try_clone()?, FlockArg::LockExclusive)
            .map_err(|(_, error)| refuse(format!("mailbox provisioning lock: {error}")))?;
        self.inspect_candidate(resolver)?;
        let parent = self.preparation_parent()?;
        let stages = mail_io::names(&parent)?;
        for stage in &stages {
            let name = stage.to_str().ok_or_else(|| {
                refuse(format!(
                    "unfinished preparation {}: name is not UTF-8",
                    self.path.join(".provisioning").join(stage).display()
                ))
            })?;
            self.inspect_incomplete(&parent, name)?;
        }
        for stage in stages {
            let name = stage
                .to_str()
                .ok_or_else(|| refuse("inspected preparation name changed encoding"))?;
            self.clear_incomplete(&parent, name)?;
        }
        let mut made = 0;
        for row in resolver.accounts() {
            let account = resolver
                .identity(row.name())
                .ok_or_else(|| refuse("resolved account missing"))?;
            if self.present_root(row.name())?.is_none() {
                self.prepare_one(&parent, row.name(), account, resolver.service())?;
                made += 1;
            }
        }
        Ok(made)
    }

    /// Remove only the account's traversal entry on a retained root.
    ///
    /// # Errors
    /// Refuses a root whose identity or ACL differs from the active binding.
    pub fn seal(&self, resolver: &NodeResolver, name: &str) -> Result<()> {
        let _lock = Flock::lock(self.root.try_clone()?, FlockArg::LockExclusive)
            .map_err(|(_, error)| refuse(format!("mailbox provisioning lock: {error}")))?;
        let account = resolver
            .identity(name)
            .ok_or_else(|| refuse(format!("unknown account {name:?}")))?;
        let root = self.present_root(name)?.ok_or_else(|| {
            refuse(format!(
                "missing mailbox {}",
                self.root_path(name).display()
            ))
        })?;
        checked_directory(&root, &self.root_path(name), root_identity(), 0o710)?;
        if acl_at(
            &self.root_path(name),
            acl::node_root_state(&root, resolver.service().uid, account.uid),
        )? == NodeRootAcl::Sealed
        {
            return Err(refuse(format!(
                "mailbox {}: already sealed; no access changed",
                self.root_path(name).display()
            )));
        }
        self.inspect_root(&root, name, account, resolver.service())?;
        acl_at(
            &self.root_path(name),
            acl::node_root_seal(&root, resolver.service().uid, account.uid),
        )?;
        root.sync_all()?;
        self.accounts.sync_all()?;
        Ok(())
    }

    /// Restore root traversal only after an administrator establishes the same holder.
    /// The retained draft and read owners must still match the resolved uid and gid.
    ///
    /// # Errors
    /// Refuses missing or active roots, or changed identities.
    pub fn reopen_same_holder(&self, resolver: &NodeResolver, name: &str) -> Result<()> {
        let _lock = Flock::lock(self.root.try_clone()?, FlockArg::LockExclusive)
            .map_err(|(_, error)| refuse(format!("mailbox provisioning lock: {error}")))?;
        let account = resolver
            .identity(name)
            .ok_or_else(|| refuse(format!("unknown account {name:?}")))?;
        let root = self.present_root(name)?.ok_or_else(|| {
            refuse(format!(
                "missing mailbox {}",
                self.root_path(name).display()
            ))
        })?;
        checked_directory(&root, &self.root_path(name), root_identity(), 0o710)?;
        if acl_at(
            &self.root_path(name),
            acl::node_root_state(&root, resolver.service().uid, account.uid),
        )? != NodeRootAcl::Sealed
        {
            return Err(refuse(format!(
                "mailbox {name}: sealed root required for explicit reopening"
            )));
        }
        verify_folders(&root, &self.root_path(name), account, resolver.service())?;
        acl_at(
            &self.root_path(name),
            acl::node_root_grant(&root, resolver.service().uid, account.uid),
        )?;
        root.sync_all()?;
        self.accounts.sync_all()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mail::node_registration::NodeRegistration;
    use crate::mail::node_resolver::AccountDatabase;
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::atomic::{AtomicU64, Ordering};

    struct Database(BTreeMap<String, Identity>);

    impl AccountDatabase for Database {
        fn identity(&self, name: &str) -> std::result::Result<Option<Identity>, String> {
            Ok(self.0.get(name).copied())
        }
    }

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!(
                "node-mail-provision-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir(&path).expect("spool");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o711))
                .expect("spool mode");
            std::fs::create_dir(path.join("accounts")).expect("accounts");
            std::fs::set_permissions(
                path.join("accounts"),
                std::fs::Permissions::from_mode(0o711),
            )
            .expect("accounts mode");
            Self(path)
        }

        fn resolver(rows: &str, identities: &[(&str, u32)]) -> NodeResolver {
            let text = format!("recipients = 'open'\naccounts = [{rows}]");
            let registration =
                NodeRegistration::parse("fixture", text.as_bytes()).expect("registration");
            let service = Identity {
                uid: 1001,
                gid: 1001,
            };
            let mut values = BTreeMap::from([("superloop-node-mail".to_owned(), service)]);
            for &(name, uid) in identities {
                values.insert(name.to_owned(), Identity { uid, gid: uid });
            }
            NodeResolver::new(registration, &Database(values), service).expect("resolved")
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            drop(std::fs::remove_dir_all(&self.0));
        }
    }

    /// ´claim:loophome:node-provisioning-seals-only-root´
    /// ´test:unit:node-provisioning-seals-only-root´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001 and 1002 mapped"]
    fn node_provisioning_seals_only_root() {
        assert!(nix::unistd::geteuid().is_root());
        let fixture = Fixture::new();
        let resolver = Fixture::resolver("{name='build.team',uid=1002}", &[("build.team", 1002)]);
        let provisioner = NodeProvisioner::open(&fixture.0).expect("open spool");
        assert_eq!(provisioner.prepare_all(&resolver).expect("prepare"), 1);
        assert_eq!(provisioner.prepare_all(&resolver).expect("idempotent"), 0);
        let root = child(&provisioner.accounts, "build.team").expect("root");
        let draft = child(&root, "draft").expect("draft");
        let before = draft.metadata().expect("draft metadata");
        provisioner.seal(&resolver, "build.team").expect("seal");
        assert!(
            provisioner
                .seal(&resolver, "build.team")
                .unwrap_err()
                .to_string()
                .contains("already sealed; no access changed")
        );
        assert_eq!(
            acl::node_root_state(&root, 1001, 1002).expect("root ACL"),
            NodeRootAcl::Sealed
        );
        let after = draft.metadata().expect("draft metadata");
        assert_eq!(
            (before.uid(), before.gid(), before.mode()),
            (after.uid(), after.gid(), after.mode())
        );
        provisioner
            .reopen_same_holder(&resolver, "build.team")
            .expect("explicit reopen");
        assert_eq!(
            acl::node_root_state(&root, 1001, 1002).expect("root ACL"),
            NodeRootAcl::Active
        );
    }

    /// ´claim:loophome:node-registration-refuses-reused-root´
    /// ´test:unit:node-registration-refuses-reused-root´
    #[test]
    #[ignore = "requires namespace root with UID/GID 0, 1001, 1002 and 1004 mapped"]
    fn node_registration_refuses_reused_root() {
        assert!(nix::unistd::geteuid().is_root());
        let fixture = Fixture::new();
        let original = Fixture::resolver("{name='build.team',uid=1002}", &[("build.team", 1002)]);
        let provisioner = NodeProvisioner::open(&fixture.0).expect("open spool");
        provisioner.prepare_all(&original).expect("prepare");
        let changed = Fixture::resolver("{name='build.team',uid=1003}", &[("build.team", 1003)]);
        assert!(
            provisioner
                .inspect_candidate(&changed)
                .unwrap_err()
                .to_string()
                .contains("changed uid")
        );
        provisioner.seal(&original, "build.team").expect("seal");
        assert!(
            provisioner
                .inspect_candidate(&original)
                .unwrap_err()
                .to_string()
                .contains("retained mail")
        );

        let extra = Fixture::resolver(
            "{name='build.team',uid=1002},{name='other.team',uid=1004}",
            &[("build.team", 1002), ("other.team", 1004)],
        );
        provisioner
            .reopen_same_holder(&original, "build.team")
            .expect("reopen");
        let parent = provisioner.preparation_parent().expect("private parent");
        let stage = owner_directory(&parent, "other.team", root_identity(), 0o700).expect("stage");
        std::fs::write(fixture.0.join(".provisioning/other.team/unexpected"), [])
            .expect("unexpected entry");
        let error = provisioner.prepare_all(&extra).unwrap_err().to_string();
        assert!(error.contains("unexpected") && error.contains("other.team"));
        assert_eq!(mail_io::names(&stage).expect("stage names").len(), 1);
        std::fs::remove_file(fixture.0.join(".provisioning/other.team/unexpected"))
            .expect("clear fixture obstruction");
        owner_directory(
            &stage,
            "draft",
            Identity {
                uid: 1004,
                gid: 1004,
            },
            0o700,
        )
        .expect("half-made folder");
        assert_eq!(
            provisioner
                .prepare_all(&extra)
                .expect("recover empty preparation"),
            1
        );
        assert!(
            provisioner
                .present_root("other.team")
                .expect("root")
                .is_some()
        );
    }
}
