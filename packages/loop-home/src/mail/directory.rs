//! The host registry supplies loops; only the loop-owned mail file supplies workers.
use super::journal::{MailError, Result, digest};
use super::publication::{Durability, Endpoint};
use super::refusal::{HostRefusalReadCustody, RefusalReadCustody};
use super::{
    Address, acl,
    configuration::{Configuration, WorkerState},
    io,
};
use crate::{LoopRecord, Registry, allocations::Allocations};
use nix::fcntl::{Flock, FlockArg};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Implementation bound on loop mail configuration; the specification declares no maximum.
pub(super) const MAX_CONFIGURATION_BYTES: u64 = 1_048_576;

fn directory_bound(error: MailError, reason: &'static str) -> MailError {
    match error {
        MailError::Invalid(found) if found.starts_with("oversize:") => MailError::Invalid(reason),
        error => error,
    }
}

fn inventory_failure(error: MailError, label: &str, failures: &mut Vec<String>) -> Result<()> {
    if matches!(error, MailError::Entry(_)) {
        return Err(error);
    }
    failures.push(format!("{label}: {error}"));
    Ok(())
}

pub(super) struct Snapshot {
    pub config: Configuration,
    pub digest: String,
    _lock: Flock<File>,
    path: PathBuf,
    held: Option<Arc<crate::anchor::Anchor>>,
    home: PathBuf,
    identity: (u64, u64),
    service: u32,
    owner: u32,
}
impl Snapshot {
    fn open(row: &LoopRecord, service: u32) -> Result<Self> {
        Self::open_with(row, service, None)
    }
    pub(super) fn open_with(
        row: &LoopRecord,
        service: u32,
        held: Option<Arc<crate::anchor::Anchor>>,
    ) -> Result<Self> {
        let mut path = row.home.join("private");
        for component in ["", ".config", "mail"] {
            path = path.join(component);
            let directory = snapshot_file(&path, &row.home, held.as_deref(), true)?;
            if directory.metadata()?.uid() != row.uid {
                return Err(MailError::Invalid(
                    "unsafe-storage: mail configuration ancestor owner",
                ));
            }
            acl::verify(&directory, service, true)?;
        }
        path = path.join("loop.toml");
        let file = snapshot_file(&path, &row.home, held.as_deref(), false)?;
        if file.metadata()?.uid() != row.uid {
            return Err(MailError::Invalid(
                "unsafe-storage: mail configuration owner",
            ));
        }
        acl::verify(&file, service, false)?;
        let lock = Flock::lock(file, FlockArg::LockSharedNonblock).map_err(|(_, error)| {
            // Refuse only this candidate; a loop writer cannot stall the service.
            if error == nix::errno::Errno::EWOULDBLOCK {
                MailError::Invalid("changed-source: configuration update in progress")
            } else {
                MailError::from(error)
            }
        })?;
        if let Some(anchor) = &held {
            anchor.revalidate()?;
        }
        let bytes = io::bounded(&lock, MAX_CONFIGURATION_BYTES).map_err(|error| {
            directory_bound(
                error,
                "invalid-directory: mail configuration exceeds its bound",
            )
        })?;
        let info = lock.metadata()?;
        Ok(Self {
            config: Configuration::parse(&bytes)?,
            digest: digest(&bytes),
            _lock: lock,
            path,
            held,
            home: row.home.clone(),
            identity: (info.dev(), info.ino()),
            service,
            owner: row.uid,
        })
    }
    pub(super) fn current(&self) -> Result<()> {
        let file = snapshot_file(&self.path, &self.home, self.held.as_deref(), false)?;
        let info = file.metadata()?;
        acl::verify(&file, self.service, false)?;
        if (info.dev(), info.ino()) != self.identity
            || info.uid() != self.owner
            || digest(
                &io::bounded(&file, MAX_CONFIGURATION_BYTES).map_err(|error| {
                    directory_bound(
                        error,
                        "invalid-directory: mail configuration exceeds its bound",
                    )
                })?,
            ) != self.digest
        {
            return Err(MailError::Invalid(
                "changed-source: configuration replaced before acceptance",
            ));
        }
        Ok(())
    }
}
fn held_file(anchor: &crate::anchor::Anchor, path: &Path, search: bool) -> Result<File> {
    let (_, descriptor) = anchor.relay()?;
    let root = File::from(descriptor);
    if search {
        io::search_child(&root, path)
    } else {
        io::child(&root, path, true)
    }
}
fn snapshot_file(
    path: &Path,
    home: &Path,
    anchor: Option<&crate::anchor::Anchor>,
    search: bool,
) -> Result<File> {
    if let Some(anchor) = anchor {
        let relative = path
            .strip_prefix(home.join("private"))
            .map_err(|_| MailError::Invalid("anchor-escape: private snapshot"))?;
        let relative = if relative.as_os_str().is_empty() {
            Path::new(".")
        } else {
            relative
        };
        let (_, descriptor) = anchor.relay()?;
        let root = File::from(descriptor);
        if search {
            io::search_child(&root, relative)
        } else {
            io::child(&root, relative, false)
        }
    } else if search {
        io::search_directory(path)
    } else {
        io::absolute(path, false)
    }
}
pub(super) struct LoopCustody {
    pub row: LoopRecord,
    pub storage: Arc<crate::anchor::Anchor>,
    pub private: Arc<crate::anchor::Anchor>,
}
impl LoopCustody {
    fn open(&self, path: &Path, search: bool) -> Result<File> {
        let relative = path
            .strip_prefix(&self.row.home)
            .map_err(|_| MailError::Invalid("anchor-escape: loop inventory"))?;
        held_file(
            &self.storage,
            if relative.as_os_str().is_empty() {
                Path::new(".")
            } else {
                relative
            },
            search,
        )
    }
}
fn storage_file(path: &Path, custody: Option<&LoopCustody>, search: bool) -> Result<File> {
    custody.map_or_else(
        || {
            if search {
                io::search_directory(path)
            } else {
                io::absolute(path, true)
            }
        },
        |custody| custody.open(path, search),
    )
}

pub(super) struct Actor {
    pub endpoint: Endpoint,
    pub outbox: File,
    pub staging: File,
    pub inbox: File,
    pub uid: u32,
    pub group: u32,
    pub active: bool,
}
pub(super) struct Directory {
    pub configuration: Option<Arc<crate::anchor::Anchor>>,
    pub home: PathBuf,
    pub service: u32,
    pub owner: u32,
    pub durability: Durability,
}
pub(super) struct Inventory {
    /// Loop names from this inventory's fresh trusted registry read.
    pub loops: BTreeSet<String>,
    pub actors: BTreeMap<Address, Actor>,
    /// Endpoints excluded from this scan, each failing closed for itself only.
    pub failures: Vec<String>,
    /// A fresh trusted directory, independently of endpoint availability.
    pub retired: BTreeSet<Address>,
}
/// Exact address keys presented to the shared delivery loop by the host resolver.
pub(super) struct KeyedInventory {
    pub loops: BTreeSet<String>,
    pub actors: BTreeMap<String, Actor>,
    pub failures: Vec<String>,
    pub retired: BTreeSet<String>,
}
impl Inventory {
    pub(super) fn into_keys(self) -> KeyedInventory {
        KeyedInventory {
            loops: self.loops,
            actors: self
                .actors
                .into_iter()
                .map(|(key, actor)| (key.to_string(), actor))
                .collect(),
            failures: self.failures,
            retired: self
                .retired
                .into_iter()
                .map(|key| key.to_string())
                .collect(),
        }
    }
}
impl KeyedInventory {
    pub fn could_have_active_inbox(&self, key: &str) -> bool {
        Address::parse(key).is_ok_and(|address| {
            self.loops.contains(address.loop_name()) && !self.retired.contains(key)
        })
    }
}
/// Read custody for recognizing a sender's own refusal sidecars when its outbox changes.
/// The host check needs neither the registry nor an opened endpoint, so a change
/// notification costs no resolution.
pub(super) fn refusal_read_custody(_sender: &str) -> &'static dyn RefusalReadCustody {
    &HostRefusalReadCustody
}
pub(super) struct Decision {
    configuration: Option<Arc<crate::anchor::Anchor>>,
    pub registry_digest: String,
    pub configs: Vec<Snapshot>,
    registry_path: PathBuf,
    registry_identity: (u64, u64),
}
impl Decision {
    pub fn current(&self) -> Result<()> {
        let file = configuration_file(&self.registry_path, self.configuration.as_deref())?;
        let info = file.metadata()?;
        if (info.dev(), info.ino()) != self.registry_identity
            || info.mode() & 0o022 != 0
            || digest(&io::bounded(&file, 65_536).map_err(|error| {
                directory_bound(error, "invalid-directory: loop registry exceeds its bound")
            })?) != self.registry_digest
        {
            return Err(MailError::Invalid(
                "changed-source: registry replaced before acceptance",
            ));
        }
        for config in &self.configs {
            config.current()?;
        }
        Ok(())
    }
    pub fn digests(&self) -> Vec<String> {
        self.configs
            .iter()
            .map(|config| config.digest.clone())
            .collect()
    }
}
fn configuration_file(path: &Path, anchor: Option<&crate::anchor::Anchor>) -> Result<File> {
    if let Some(anchor) = anchor {
        let name = path
            .file_name()
            .ok_or(MailError::Invalid("anchor-escape: configuration file name"))?;
        super::entry_anchors::configuration_file(anchor, Path::new(name))
    } else {
        io::absolute(path, false)
    }
}

impl Directory {
    pub fn mailbox_for_key(&self, key: &str) -> Result<PathBuf> {
        let address = Address::parse(key)
            .map_err(|_| MailError::Invalid("invalid-directory: mailbox address"))?;
        Ok(self
            .home
            .join(".var/loops")
            .join(address.relative_mailbox()))
    }
    pub fn inventory_keys(&self) -> Result<KeyedInventory> {
        self.inventory().map(Inventory::into_keys)
    }
    pub fn resolve_keys(&self, selected: &BTreeSet<String>) -> Result<KeyedInventory> {
        let selected = selected
            .iter()
            .map(|key| {
                Address::parse(key)
                    .map_err(|_| MailError::Invalid("invalid-directory: selected address"))
            })
            .collect::<Result<BTreeSet<_>>>()?;
        self.resolve(&selected).map(Inventory::into_keys)
    }
    pub fn resolve_for_admission_keys(
        &self,
        selected: &BTreeSet<String>,
    ) -> Result<(KeyedInventory, KeyedInventory)> {
        let selected = selected
            .iter()
            .map(|key| {
                Address::parse(key)
                    .map_err(|_| MailError::Invalid("invalid-directory: selected address"))
            })
            .collect::<Result<BTreeSet<_>>>()?;
        self.resolve_for_admission(&selected)
            .map(|(targets, accounting)| (targets.into_keys(), accounting.into_keys()))
    }
    pub fn decision_key(&self, sender: &str, recipient: &str) -> Result<Decision> {
        let sender = Address::parse(sender)
            .map_err(|_| MailError::Invalid("invalid-directory: sender address"))?;
        let recipient = Address::parse(recipient)
            .map_err(|_| MailError::Invalid("invalid-directory: recipient address"))?;
        self.decision(&sender, &recipient)
    }
    pub(super) fn watch_configuration(
        &self,
        notifications: &mut super::notify::Notifications,
    ) -> Result<()> {
        for name in ["registry.toml", "allocations.toml"] {
            let path = self.home.join(".config/loops").join(name);
            let file = configuration_file(&path, self.configuration.as_deref())?;
            notifications.hint(&path, &file);
            let current = configuration_file(&path, self.configuration.as_deref())?;
            let before = file.metadata()?;
            let after = current.metadata()?;
            if (before.dev(), before.ino()) != (after.dev(), after.ino()) {
                notifications.reconcile();
            }
        }
        Ok(())
    }
    pub(super) fn watch_roots(
        &self,
        notifications: &mut super::notify::Notifications,
    ) -> Result<()> {
        self.watch_configuration(notifications)?;
        notifications.path(&self.home.join(".var/loops"), true)?;
        let (registry, _, _) = self.registry()?;
        for row in registry.rows(&self.home) {
            notifications.path(&row.home, true)?;
            notifications.path(&row.home.join("workers"), true)?;
            notifications.path(&row.home.join("private/.config/mail/loop.toml"), false)?;
        }
        Ok(())
    }
    fn registry(&self) -> Result<(Registry, Vec<u8>, File)> {
        let path = self.home.join(".config/loops/registry.toml");
        let file = configuration_file(&path, self.configuration.as_deref())?;
        let info = file.metadata()?;
        if info.uid() != self.owner || info.mode() & 0o022 != 0 {
            return Err(MailError::Invalid("unsafe-storage: registry custody"));
        }
        let bytes = io::bounded(&file, 65_536).map_err(|error| {
            directory_bound(error, "invalid-directory: loop registry exceeds its bound")
        })?;
        let mut reader = configuration_file(&path, self.configuration.as_deref())?;
        let registry = crate::registry::load_registry_from_file(&mut reader)
            .map_err(|_| MailError::Invalid("invalid-directory: global registry"))?;
        if reader.metadata()?.ino() != info.ino() || reader.metadata()?.dev() != info.dev() {
            return Err(MailError::Invalid("changed-source: registry replacement"));
        }
        Ok((registry, bytes, file))
    }
    pub fn decision(&self, sender: &Address, recipient: &Address) -> Result<Decision> {
        let (registry, bytes, file) = self.registry()?;
        let mut configs = Vec::new();
        for address in [sender, recipient] {
            let row = registry
                .row(address.loop_name(), &self.home)
                .map_err(|_| MailError::Invalid("unknown-recipient: loop is not registered"))?;
            if let Some(worker) = address.worker() {
                let snapshot = Snapshot::open(&row, self.service).map_err(|error| match error {
                    MailError::Io(_) => MailError::Invalid(
                        "invalid-directory: mail configuration is absent or unreadable",
                    ),
                    error => error,
                })?;
                snapshot.config.active(worker)?;
                if address == sender {
                    snapshot.config.authorize(sender, recipient)?;
                }
                configs.push(snapshot);
            }
        }
        let info = file.metadata()?;
        Ok(Decision {
            configuration: self.configuration.clone(),
            registry_digest: digest(&bytes),
            configs,
            registry_path: self.home.join(".config/loops/registry.toml"),
            registry_identity: (info.dev(), info.ino()),
        })
    }
    fn allocations(&self) -> Result<Allocations> {
        if let Some(anchor) = &self.configuration {
            let allocations = anchor.read_configuration(&self.home, false)?.allocations;
            if allocations.mail_uid() != Some(self.service) {
                return Err(MailError::Invalid(
                    "unsafe-storage: service identity reservation mismatch",
                ));
            }
            return Ok(allocations);
        }
        let allocation_file =
            io::absolute(&self.home.join(".config/loops/allocations.toml"), false)?;
        if allocation_file.metadata()?.uid() != self.owner
            || allocation_file.metadata()?.mode() & 0o022 != 0
        {
            return Err(MailError::Invalid("unsafe-storage: allocation owner"));
        }
        let allocation_bytes = io::bounded(&allocation_file, 65_536).map_err(|error| {
            directory_bound(
                error,
                "invalid-directory: allocations ledger exceeds its bound",
            )
        })?;
        let allocations = Allocations::parse(
            std::str::from_utf8(&allocation_bytes)
                .map_err(|_| MailError::Invalid("invalid-directory: allocation encoding"))?,
        )
        .map_err(|_| MailError::Invalid("invalid-directory: allocations"))?;
        if allocations.mail_uid() != Some(self.service) {
            return Err(MailError::Invalid(
                "unsafe-storage: service identity reservation mismatch",
            ));
        }
        Ok(allocations)
    }
    fn verify_credentials(&self, rows: &[LoopRecord], allocations: &Allocations) -> Result<()> {
        let private = rows
            .iter()
            .map(|row| row.uid)
            .chain(allocations.iter().flat_map(|(_, block)| block.uids()))
            .collect::<BTreeSet<_>>();
        if allocations
            .mail_group_ids()
            .any(|group| private.contains(&group))
            || private.contains(&self.service)
        {
            return Err(MailError::Invalid(
                "unsafe-storage: mail credential collides with actor identity",
            ));
        }
        if nix::unistd::getgroups()?
            .iter()
            .any(|group| private.contains(&group.as_raw()))
        {
            return Err(MailError::Invalid(
                "unsafe-storage: service holds an actor private credential",
            ));
        }
        Ok(())
    }
    pub fn inventory(&self) -> Result<Inventory> {
        let _span = tracing::debug_span!("mail.inventory", home = %self.home.display()).entered();
        let (registry, _, _) = self.registry()?;
        let allocations = self.allocations()?;
        self.inventory_with(&registry, &allocations, None, None)
    }
    /// Resolve named transport endpoints with the same per-actor custody verifier.
    /// The global capacity census separately retains cross-mailbox identity admission.
    pub fn resolve(&self, selected: &BTreeSet<Address>) -> Result<Inventory> {
        if selected.is_empty() {
            return Ok(Inventory {
                loops: BTreeSet::new(),
                actors: BTreeMap::new(),
                failures: Vec::new(),
                retired: BTreeSet::new(),
            });
        }
        let (registry, _, _) = self.registry()?;
        let allocations = self.allocations()?;
        self.inventory_with(&registry, &allocations, None, Some(selected))
    }
    /// Share fresh authorization files between transport resolution and accounting.
    pub fn resolve_for_admission(
        &self,
        selected: &BTreeSet<Address>,
    ) -> Result<(Inventory, Inventory)> {
        let (registry, _, _) = self.registry()?;
        let allocations = self.allocations()?;
        let targets = self.inventory_with(&registry, &allocations, None, Some(selected))?;
        let accounting = self.inventory_with(&registry, &allocations, None, None)?;
        Ok((targets, accounting))
    }
    pub(super) fn inventory_beneath(
        &self,
        configuration: &crate::anchor::Configuration,
        custody: &LoopCustody,
    ) -> Result<Inventory> {
        custody.storage.revalidate()?;
        custody.private.revalidate()?;
        self.inventory_with(
            &configuration.registry,
            &configuration.allocations,
            Some(custody),
            None,
        )
    }
    fn inventory_with(
        &self,
        registry: &Registry,
        allocations: &Allocations,
        custody: Option<&LoopCustody>,
        selected: Option<&BTreeSet<Address>>,
    ) -> Result<Inventory> {
        let mut rows = registry.rows(&self.home);
        self.verify_credentials(&rows, allocations)?;
        if let Some(custody) = custody {
            rows.retain(|row| row.name == custody.row.name);
        }
        let loops: BTreeSet<_> = rows.iter().map(|row| row.name.clone()).collect();
        if let Some(selected) = selected {
            let wanted: BTreeSet<_> = selected.iter().map(Address::loop_name).collect();
            rows.retain(|row| wanted.contains(row.name.as_str()));
        }
        let mut actors = BTreeMap::new();
        let mut identities = BTreeSet::from([self.service, self.owner]);
        let mut failures = Vec::new();
        let mut retired = BTreeSet::new();
        for row in rows {
            let _span =
                tracing::debug_span!("mail.inventory.loop", loop_name = %row.name).entered();
            let address = Address::parse(&row.name)
                .map_err(|_| MailError::Invalid("invalid-name: registered loop"))?;
            if selected.is_none_or(|selected| selected.contains(&address)) {
                let label = address.to_string();
                let added = allocations
                    .mail_group(&row.name, None)
                    .map_err(|_| {
                        MailError::Invalid("unsafe-storage: loop mailbox group is not reserved")
                    })
                    .and_then(|group| {
                        self.add_actor(
                            &mut actors,
                            &mut identities,
                            address,
                            (row.uid, group),
                            true,
                            custody,
                        )
                    });
                observe_admission(&added, &row.name, &label, "loop");
                if let Err(error) = added {
                    inventory_failure(error, &label, &mut failures)?;
                }
            }
            if selected.is_none_or(|selected| {
                selected
                    .iter()
                    .any(|address| address.loop_name() == row.name && address.worker().is_some())
            }) {
                let config = Snapshot::open_with(
                    &row,
                    self.service,
                    custody.map(|c| Arc::clone(&c.private)),
                );
                match config {
                    Ok(snapshot) => collect_retired(&row.name, &snapshot, &mut retired)?,
                    Err(error) if custody.is_some() => return Err(error),
                    Err(_) => {}
                }
            }
            let names = Self::worker_names(&row, custody, selected, &mut failures)?;
            for name in names {
                let label = format!("{}+{}", row.name, name.to_string_lossy());
                let _span =
                    tracing::debug_span!("mail.inventory.worker", worker = %label).entered();
                let added = (|| -> Result<()> {
                    let name = name
                        .to_str()
                        .ok_or(MailError::Invalid("unsafe-storage: worker folder encoding"))?;
                    let address = Address::parse(&format!("{}+{name}", row.name))
                        .map_err(|_| MailError::Invalid("unsafe-storage: worker folder name"))?;
                    let active = !retired.contains(&address);
                    let (uid, group) =
                        self.worker_identity(allocations, &row, &address, active, custody)?;
                    self.add_actor(
                        &mut actors,
                        &mut identities,
                        address,
                        (uid, group),
                        active,
                        custody,
                    )
                })();
                observe_admission(&added, &row.name, &label, "worker");
                if let Err(error) = added {
                    inventory_failure(error, &label, &mut failures)?;
                }
            }
        }
        inventory_trace(loops.len(), actors.len(), failures.len(), retired.len());
        Ok(Inventory {
            loops,
            actors,
            failures,
            retired,
        })
    }
    fn worker_names(
        row: &LoopRecord,
        custody: Option<&LoopCustody>,
        selected: Option<&BTreeSet<Address>>,
        failures: &mut Vec<String>,
    ) -> Result<Vec<std::ffi::OsString>> {
        if let Some(selected) = selected {
            return Ok(selected
                .iter()
                .filter(|address| address.loop_name() == row.name)
                .filter_map(|address| address.worker().map(std::ffi::OsString::from))
                .collect());
        }
        let workers = match storage_file(&row.home.join("workers"), custody, false) {
            Ok(workers) => workers,
            Err(MailError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                tracing::trace!(loop_name = %row.name, "no worker directory");
                return Ok(Vec::new());
            }
            Err(error) => {
                let action = admission_action(&error);
                tracing::warn!(loop_name = %row.name, reason = %error, "workers {action}");
                inventory_failure(error, &row.name, failures)?;
                return Ok(Vec::new());
            }
        };
        match io::names(&workers) {
            Ok(names) => Ok(names),
            Err(error) => {
                tracing::warn!(loop_name = %row.name, reason = %error, "workers skipped");
                failures.push(format!("{}: {error}", row.name));
                Ok(Vec::new())
            }
        }
    }
    fn worker_identity(
        &self,
        allocations: &Allocations,
        row: &LoopRecord,
        address: &Address,
        active: bool,
        custody: Option<&LoopCustody>,
    ) -> Result<(u32, u32)> {
        let outbox = storage_file(
            &self
                .home
                .join(".var/loops")
                .join(address.relative_mailbox())
                .join("outbox"),
            custody,
            false,
        )?;
        let uid = outbox.metadata()?.uid();
        let group = if active {
            if !allocations
                .get(&row.name)
                .is_some_and(|block| block.contains(uid))
            {
                return Err(MailError::Invalid(
                    "unsafe-storage: worker identity outside allocation",
                ));
            }
            allocations.mail_group(&row.name, Some(uid)).map_err(|_| {
                MailError::Invalid("unsafe-storage: worker mailbox group is not reserved")
            })?
        } else {
            if uid != self.service {
                return Err(MailError::Invalid("unsafe-storage: retired outbox custody"));
            }
            let inbox = storage_file(
                &self
                    .home
                    .join(".var/loops")
                    .join(address.relative_mailbox())
                    .join("inbox"),
                custody,
                false,
            )?;
            let group = inbox.metadata()?.gid();
            if !allocations.get(&row.name).is_some_and(|block| {
                block.uids().any(|worker| {
                    allocations
                        .mail_group(&row.name, Some(worker))
                        .is_ok_and(|reserved| reserved == group)
                })
            }) {
                return Err(MailError::Invalid(
                    "unsafe-storage: retired mailbox group is not reserved",
                ));
            }
            group
        };
        Ok((uid, group))
    }
    fn add_actor(
        &self,
        actors: &mut BTreeMap<Address, Actor>,
        identities: &mut BTreeSet<u32>,
        address: Address,
        identity: (u32, u32),
        active: bool,
        custody: Option<&LoopCustody>,
    ) -> Result<()> {
        let (uid, group) = identity;
        if active && !identities.insert(uid) {
            return Err(MailError::Invalid(
                "unsafe-storage: colliding actor identities",
            ));
        }
        let root = self.home.join(".var/loops");
        let path = root.join(address.relative_mailbox());
        let mut ancestor = path.parent();
        while let Some(parent) = ancestor {
            let info = storage_file(parent, custody, true)?.metadata()?;
            if ![self.owner, self.service].contains(&info.uid()) || info.mode() & 0o022 != 0 {
                return Err(MailError::Invalid(
                    "unsafe-storage: actor-replaceable mailbox ancestor",
                ));
            }
            if parent == custody.map_or(root.as_path(), |c| c.row.home.as_path()) {
                break;
            }
            ancestor = parent.parent();
        }
        let mailbox = storage_file(&path, custody, false)?;
        let mut names = io::names(&mailbox)?;
        names.sort();
        if names != ["draft", "inbox", "outbox", "read", "sent"].map(std::ffi::OsString::from) {
            return Err(MailError::Invalid(
                "unsafe-storage: incomplete mailbox folder",
            ));
        }
        for name in ["draft", "read"] {
            let folder = storage_file(&path.join(name), custody, true)?;
            let info = folder.metadata()?;
            if info.uid() != uid || info.gid() != uid || info.mode() & 0o777 != 0o700 {
                return Err(MailError::Invalid(
                    "unsafe-storage: actor private mail directory",
                ));
            }
            acl::transport(&folder)?;
        }
        let outbox = storage_file(&path.join("outbox"), custody, false)?;
        verify_outbox(&outbox, uid, self.service, active)?;
        for directory in [&path, &path.join("inbox"), &path.join("sent")] {
            acl::transport(&storage_file(directory, custody, false)?)?;
        }
        let endpoint = if let Some(custody) = custody {
            Endpoint::open_held(
                &custody.storage,
                &custody.row,
                address.clone(),
                group,
                self.durability,
                !active,
            )?
        } else if active {
            Endpoint::open(&root, address.clone(), group, self.durability)?
        } else {
            Endpoint::open_retired(&root, address.clone(), group, self.durability)?
        };
        let staging = storage_file(
            &path
                .parent()
                .ok_or(MailError::Invalid("endpoint parent"))?
                .join(".mail-staging"),
            custody,
            false,
        )?;
        let inbox = storage_file(&path.join("inbox"), custody, false)?;
        actors.insert(
            address,
            Actor {
                endpoint,
                outbox,
                staging,
                inbox,
                uid,
                group,
                active,
            },
        );
        Ok(())
    }
}

fn collect_retired(name: &str, snapshot: &Snapshot, retired: &mut BTreeSet<Address>) -> Result<()> {
    for worker in &snapshot.config.workers {
        if worker.state == WorkerState::Retired {
            retired.insert(
                Address::parse(&format!("{name}+{}", worker.name))
                    .map_err(|_| MailError::Invalid("invalid-directory: retired worker address"))?,
            );
        }
    }
    Ok(())
}

fn inventory_trace(loops: usize, actors: usize, skipped: usize, retired: usize) {
    tracing::debug!(loops, actors, skipped, retired, "inventory refreshed");
}

const fn admission_action(error: &MailError) -> &'static str {
    if matches!(error, MailError::Entry(_)) {
        "refused"
    } else {
        "skipped"
    }
}

fn observe_admission(result: &Result<()>, loop_name: &str, address: &str, kind: &str) {
    if let Err(error) = result {
        let action = admission_action(error);
        tracing::warn!(loop_name, address, reason = %error, "{kind} {action}");
    } else {
        tracing::debug!(loop_name, address, "{kind} admitted");
    }
}

#[cfg(test)]
#[path = "configuration_tests.rs"]
mod tests;

/// Recheck the held outbox at admission rather than trusting scan-time metadata.
pub(super) fn verify_outbox(outbox: &File, uid: u32, service: u32, active: bool) -> Result<()> {
    let info = outbox.metadata()?;
    if info.uid() != uid || info.gid() != uid || info.mode() & 0o007 != 0 {
        return Err(MailError::Invalid("unsafe-storage: actor outbox custody"));
    }
    if active {
        acl::outbox(outbox, service)?;
    } else {
        if info.mode() & 0o7777 != 0o700 {
            return Err(MailError::Invalid("unsafe-storage: retired outbox mode"));
        }
        acl::transport(outbox)?;
    }
    Ok(())
}

#[cfg(test)]
pub(super) use tests::bounded;
