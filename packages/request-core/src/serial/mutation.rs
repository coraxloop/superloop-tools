//! Checked rows and one durable write transaction under the stable store lock.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::os::unix::fs::MetadataExt as _;
use std::time::{Duration, Instant};

use nix::errno::Errno;
use nix::fcntl::{AtFlags, Flock, FlockArg};
use nix::sys::stat::fstatat;
use redb::{
    Durability, ReadableDatabase as _, ReadableTable as _, TableDefinition, TableError,
    WriteTransaction,
};
use serde_json::{Value, json};

use super::{
    Field, Key, NestedSchemas, Opened, Table, checked, entry_charge, envelope, key_handle,
};
use crate::{Error, State};

fn unavailable(error: impl std::fmt::Display) -> Error {
    Error::new("request-store-unavailable", error.to_string())
}

fn conflict(detail: impl Into<String>) -> Error {
    Error::new("request-store-conflict", detail)
}

fn stored_agreement_fault(check: &str, key: &Key) -> Error {
    Error::new(
        "request-store-integrity",
        format!(
            "{}: {}: {}",
            key.table().name(),
            check,
            key_handle(&key.encode())
        ),
    )
}

const fn definition(table: Table) -> TableDefinition<'static, &'static [u8], &'static [u8]> {
    TableDefinition::new(table.name())
}

fn metadata_key(name: &str) -> Result<Key, Error> {
    Key::new(Table::Metadata, vec![Field::String(name.to_owned())])
}

fn history_current(
    read: &mut impl FnMut(&Key) -> Result<Option<Value>, Error>,
    id: &str,
    ordinal: u64,
) -> Result<Value, Error> {
    let key = Key::new(
        Table::History,
        vec![Field::String(id.to_owned()), Field::Unsigned(ordinal)],
    )?;
    let event = read(&key)?.ok_or_else(|| conflict(format!("review history absent: {id}")))?;
    Ok(event["current"].clone())
}

fn history_review(
    read: &mut impl FnMut(&Key) -> Result<Option<Value>, Error>,
    id: &str,
    ordinal: u64,
) -> Result<Value, Error> {
    Ok(history_current(read, id, ordinal)?["review"].clone())
}

fn review_binding(
    read: &mut impl FnMut(&Key) -> Result<Option<Value>, Error>,
    id: &str,
    review: &Value,
    latest: u64,
) -> Result<u64, Error> {
    let review_id = review["review_id"]
        .as_str()
        .ok_or_else(|| conflict(format!("review identifier absent: {id}")))?;
    let key = Key::new(
        Table::ReviewIds,
        vec![
            Field::String(id.to_owned()),
            Field::String(review_id.to_owned()),
        ],
    )?;
    let binding =
        read(&key)?.ok_or_else(|| conflict(format!("review identity binding absent: {id}")))?;
    let ordinal = binding["ordinal"]
        .as_u64()
        .ok_or_else(|| conflict(format!("review identity ordinal absent: {id}")))?;
    if ordinal > latest || history_review(read, id, ordinal)? != *review {
        return Err(conflict(format!("review identity binding differs: {id}")));
    }
    if ordinal > 0 && history_review(read, id, ordinal - 1)?["review_id"] == review_id {
        return Err(conflict(format!(
            "review identity is not first occurrence: {id}"
        )));
    }
    Ok(ordinal)
}

pub(super) fn pending_key(current: &Value) -> Result<Option<Key>, Error> {
    let state: State = serde_json::from_value(current["state"].clone())
        .map_err(|_| conflict("current pending state"))?;
    if !state.pending() {
        return Ok(None);
    }
    let name = |field: &str| {
        current[field]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| conflict(format!("current {field} absent")))
    };
    let filed = current["filed_ns"]
        .as_u64()
        .ok_or_else(|| conflict("current filing instant absent"))?;
    Ok(Some(Key::new(
        Table::Pending,
        vec![
            Field::String(name("kind")?),
            Field::String(state.as_str().into()),
            Field::Unsigned(filed),
            Field::String(name("id")?),
        ],
    )?))
}

fn logical_bytes(value: &Value) -> Result<u64, Error> {
    value["logical_bytes"]
        .as_u64()
        .ok_or_else(|| conflict("logical charge absent"))
}

type SummaryChargeDeltas = (BTreeMap<String, i128>, BTreeMap<String, i128>);

fn add_named_delta(
    deltas: &mut BTreeMap<String, i128>,
    name: &str,
    delta: i128,
) -> Result<(), Error> {
    let before = deltas.get(name).copied().unwrap_or(0);
    let after = before
        .checked_add(delta)
        .ok_or_else(|| unavailable("summary charge overflow"))?;
    deltas.insert(name.to_owned(), after);
    Ok(())
}

fn add_kind_delta(
    deltas: &mut BTreeMap<(String, String), i128>,
    value: &Value,
    delta: i128,
) -> Result<(), Error> {
    let kind = value["kind"]
        .as_str()
        .ok_or_else(|| conflict("request kind absent"))?;
    let state = value["state"]
        .as_str()
        .ok_or_else(|| conflict("request state absent"))?;
    let entry = deltas
        .entry((kind.to_owned(), state.to_owned()))
        .or_insert(0);
    *entry = entry
        .checked_add(delta)
        .ok_or_else(|| unavailable("kind and state count overflow"))?;
    Ok(())
}

impl Opened {
    /// Fetch one checked row into owned memory; an absent table has no member.
    ///
    /// # Errors
    /// Refuses engine I/O, a damaged selected row or invalid domain content.
    pub fn row(&self, key: &Key, domains: &dyn NestedSchemas) -> Result<Option<Value>, Error> {
        super::read::observe_read("row", None, |_| {
            let read = self.database.begin_read().map_err(unavailable)?;
            let table = match read.open_table(definition(key.table())) {
                Ok(table) => table,
                Err(TableError::TableDoesNotExist(_)) => return Ok(None),
                Err(error) => return Err(unavailable(error)),
            };
            let encoded = key.encode();
            table
                .get(encoded.as_slice())
                .map_err(unavailable)?
                .map(|guard| {
                    checked(
                        &self.identity,
                        key.table(),
                        &encoded,
                        guard.value(),
                        domains,
                    )
                })
                .transpose()
        })
    }

    /// Begin one write under the held store's stable application lock.
    ///
    /// The caller holds its outer domain guards and supplies a monotonic deadline
    /// and a nonzero polling interval. The interval trades CPU use for wake latency.
    ///
    /// # Errors
    /// Refuses an expired lock wait, absent or replaced lock, unsafe custody or engine failure.
    pub fn begin_mutation_until<'a>(
        &'a self,
        domains: &'a dyn NestedSchemas,
        due: Instant,
        poll_interval: Duration,
    ) -> Result<Mutation<'a>, Error> {
        self.begin_mutation_with_deadline(
            domains,
            due,
            poll_interval,
            |due| Instant::now() >= due,
            std::thread::sleep,
        )
    }

    #[cfg(test)]
    pub(crate) fn begin_mutation<'a>(
        &'a self,
        domains: &'a dyn NestedSchemas,
    ) -> Result<Mutation<'a>, Error> {
        self.begin_mutation_until(
            domains,
            Instant::now() + Duration::from_secs(120),
            Duration::from_millis(1),
        )
    }

    pub(super) fn begin_mutation_with_deadline<'a>(
        &'a self,
        domains: &'a dyn NestedSchemas,
        due: Instant,
        poll_interval: Duration,
        mut expired: impl FnMut(Instant) -> bool,
        mut wait: impl FnMut(Duration),
    ) -> Result<Mutation<'a>, Error> {
        if poll_interval.is_zero() {
            return Err(unavailable("commit lock polling interval must be nonzero"));
        }
        if expired(due) {
            return Err(unavailable("commit lock deadline"));
        }
        let mut file = super::open::leaf(&self.store, "commit.lock", true)?;
        let lock = loop {
            if expired(due) {
                return Err(unavailable("commit lock deadline"));
            }
            match Flock::lock(file, FlockArg::LockExclusiveNonblock) {
                Ok(lock) => break lock,
                Err((returned, Errno::EWOULDBLOCK)) => {
                    file = returned;
                    wait(poll_interval.min(due.saturating_duration_since(Instant::now())));
                }
                Err((_, error)) => return Err(unavailable(error)),
            }
        };
        let named = fstatat(&self.store, "commit.lock", AtFlags::AT_SYMLINK_NOFOLLOW)
            .map_err(unavailable)?;
        let held = lock.metadata().map_err(unavailable)?;
        if held.dev() != named.st_dev || held.ino() != named.st_ino {
            return Err(conflict("commit lock identity changed"));
        }
        if expired(due) {
            return Err(unavailable("commit lock deadline"));
        }
        let mut transaction = self.database.begin_write().map_err(unavailable)?;
        transaction
            .set_durability(Durability::Immediate)
            .map_err(unavailable)?;
        Ok(Mutation {
            transaction,
            identity: &self.identity,
            domains,
            _lock: lock,
            charge_delta: 0,
            touched_requests: BTreeSet::new(),
            previous_requests: BTreeMap::new(),
            previous_classes: BTreeMap::new(),
            request_charge_delta: BTreeMap::new(),
            event_charge_delta: BTreeMap::new(),
            kind_count_before: BTreeMap::new(),
            run_summary_before: BTreeMap::new(),
            class_summary_before: BTreeMap::new(),
            touched_history: BTreeSet::new(),
            touched_review_ids: BTreeSet::new(),
            touched_payloads: BTreeSet::new(),
            touched_pending: BTreeSet::new(),
            touched_run_members: BTreeSet::new(),
            touched_operations: BTreeSet::new(),
            #[cfg(test)]
            accessed_keys: std::rc::Rc::new(std::cell::RefCell::new(Vec::new())),
            preparation: Preparation::Unrequested,
            dirty: false,
            poisoned: false,
        })
    }
}

/// A checked write transaction. Domain-specific methods choose the affected rows.
pub struct Mutation<'a> {
    transaction: WriteTransaction,
    identity: &'a str,
    pub(super) domains: &'a dyn NestedSchemas,
    _lock: Flock<File>,
    charge_delta: i128,
    touched_requests: BTreeSet<String>,
    previous_requests: BTreeMap<String, Option<Value>>,
    previous_classes: BTreeMap<String, Option<String>>,
    request_charge_delta: BTreeMap<String, i128>,
    pub(super) event_charge_delta: BTreeMap<String, i128>,
    kind_count_before: BTreeMap<(String, String), u64>,
    run_summary_before: BTreeMap<String, Option<Value>>,
    class_summary_before: BTreeMap<String, Option<Value>>,
    touched_history: BTreeSet<(String, u64)>,
    touched_review_ids: BTreeSet<(String, String)>,
    touched_payloads: BTreeSet<(String, String)>,
    touched_pending: BTreeSet<Vec<u8>>,
    touched_run_members: BTreeSet<Vec<u8>>,
    touched_operations: BTreeSet<String>,
    #[cfg(test)]
    accessed_keys: std::rc::Rc<std::cell::RefCell<Vec<Key>>>,
    preparation: Preparation,
    dirty: bool,
    poisoned: bool,
}

/// Owned byte totals prepared from one write transaction.
pub struct PreparedTotals {
    /// Final charges of requests changed by this transaction.
    pub requests: BTreeMap<String, u64>,
    /// Final charges of affected runs.
    pub runs: BTreeMap<String, u64>,
}

enum Preparation {
    Unrequested,
    Valid,
    Invalid,
}

impl Mutation<'_> {
    pub(super) fn row(&self, key: &Key) -> Result<Option<Value>, Error> {
        #[cfg(test)]
        self.accessed_keys.borrow_mut().push(key.clone());
        let table = self
            .transaction
            .open_table(definition(key.table()))
            .map_err(unavailable)?;
        let encoded = key.encode();
        table
            .get(encoded.as_slice())
            .map_err(unavailable)?
            .map(|guard| {
                checked(
                    self.identity,
                    key.table(),
                    &encoded,
                    guard.value(),
                    self.domains,
                )
            })
            .transpose()
    }

    #[cfg(test)]
    pub(super) fn take_accessed_keys(&self) -> Vec<Key> {
        std::mem::take(&mut *self.accessed_keys.borrow_mut())
    }

    #[cfg(test)]
    pub(super) fn accessed_keys_after_commit(&self) -> std::rc::Rc<std::cell::RefCell<Vec<Key>>> {
        std::rc::Rc::clone(&self.accessed_keys)
    }

    /// Read one checked row from this transaction's current state.
    ///
    /// # Errors
    /// Refuses a damaged selected row or engine failure.
    pub fn checked_row(&self, key: &Key) -> Result<Option<Value>, Error> {
        self.row(key)
    }

    /// Read a request and its selected payloads from this transaction's state.
    ///
    /// # Errors
    /// Refuses a damaged or incomplete request or engine failure.
    pub fn request(&self, id: &str) -> Result<Option<super::CheckedRequest>, Error> {
        let key = Key::new(Table::Requests, vec![Field::String(id.into())])?;
        self.row(&key)?
            .map(|current| {
                super::read::request_from_current(current, self.domains, |key| self.row(key))
            })
            .transpose()
    }

    /// Find a committed operation's checked replay evidence in this transaction.
    /// A different input with the same identity is a conflict, not a replay.
    ///
    /// # Errors
    /// Refuses damaged evidence, reused identity, absent outcome history or I/O.
    pub fn replay(&self, id: &str, input: &Value) -> Result<Option<Value>, Error> {
        if self.touched_operations.contains(id) {
            return Err(conflict("operation has not committed"));
        }
        let key = Key::new(Table::Operations, vec![Field::String(id.into())])?;
        let Some(operation) = self.row(&key)? else {
            return Ok(None);
        };
        if operation["input"] != *input {
            return Err(conflict("operation identity reused with different input"));
        }
        let outcomes = operation["outcomes"]
            .as_array()
            .ok_or_else(|| conflict("operation outcomes absent"))?;
        for outcome in outcomes {
            let request = outcome["request_id"]
                .as_str()
                .ok_or_else(|| conflict("operation outcome identity"))?;
            let ordinal = outcome["ordinal"]
                .as_u64()
                .ok_or_else(|| conflict("operation outcome ordinal"))?;
            let history_key = Key::new(
                Table::History,
                vec![Field::String(request.into()), Field::Unsigned(ordinal)],
            )?;
            let history = self.row(&history_key)?.ok_or_else(|| {
                Error::new("request-store-integrity", "replay outcome history absent")
            })?;
            if history["operation_id"] != id {
                return Err(conflict("replay outcome names another operation"));
            }
        }
        Ok(Some(operation))
    }

    fn class_for(&self, current: &Value) -> Result<Option<String>, Error> {
        let kind = current["kind"]
            .as_str()
            .ok_or_else(|| conflict("request kind absent"))?;
        if !matches!(kind, "door-before-effect" | "door-after-effect") {
            return Ok(None);
        }
        let id = current["id"]
            .as_str()
            .ok_or_else(|| conflict("request identity absent"))?;
        let role = current["body"]
            .as_str()
            .ok_or_else(|| conflict("request body role absent"))?;
        let key = Key::new(
            Table::Payloads,
            vec![Field::String(id.into()), Field::String(role.into())],
        )?;
        let body = self.row(&key)?.ok_or_else(|| {
            Error::new("request-store-integrity", "request body absent for class")
        })?;
        super::schema::request_context(current, &body, self.domains)?;
        Ok(self.domains.door_class(kind, &body))
    }

    pub(super) fn guarded<T>(
        &mut self,
        operation: impl FnOnce(&mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let result = operation(self);
        if result.is_err() {
            self.poisoned = true;
        }
        result
    }

    pub(super) fn replace(
        &mut self,
        key: &Key,
        expected: Option<&Value>,
        next: Option<&Value>,
    ) -> Result<(), Error> {
        let result = self.replace_checked(key, expected, next);
        if result.is_err() {
            self.poisoned = true;
        }
        result
    }

    fn remember_request_before(
        &mut self,
        key: &Key,
        before: Option<&Value>,
    ) -> Result<Option<String>, Error> {
        let id = if matches!(
            key.table(),
            Table::Requests | Table::History | Table::Payloads
        ) {
            match key.fields.first() {
                Some(Field::String(id)) => Some(id.clone()),
                _ => None,
            }
        } else {
            None
        };
        if let Some(id) = &id
            && !self.previous_requests.contains_key(id)
        {
            let prior_key = Key::new(Table::Requests, vec![Field::String(id.clone())])?;
            let prior = if key.table() == Table::Requests {
                before.cloned()
            } else {
                self.row(&prior_key)?
            };
            let class = prior
                .as_ref()
                .map(|value| self.class_for(value))
                .transpose()?
                .flatten();
            self.previous_requests.insert(id.clone(), prior);
            self.previous_classes.insert(id.clone(), class);
        }
        Ok(id)
    }

    fn remember_summary_before(&mut self, key: &Key, before: Option<Value>) -> Result<(), Error> {
        if key.table() == Table::Runs
            && let Some(Field::String(name)) = key.fields.first()
        {
            self.run_summary_before
                .entry(name.clone())
                .or_insert(before);
        } else if key.table() == Table::Policy
            && let [
                Field::String(family),
                Field::String(name),
                Field::String(detail),
            ] = key.fields.as_slice()
        {
            if family == "class" {
                self.class_summary_before
                    .entry(name.clone())
                    .or_insert(before);
            } else if family == "counts" {
                let count = before
                    .as_ref()
                    .and_then(Value::as_u64)
                    .ok_or_else(|| conflict("kind and state counter absent"))?;
                self.kind_count_before
                    .entry((name.clone(), detail.clone()))
                    .or_insert(count);
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_lines)] // One replacement records all affected keys and charge deltas atomically.
    fn replace_checked(
        &mut self,
        key: &Key,
        expected: Option<&Value>,
        next: Option<&Value>,
    ) -> Result<(), Error> {
        let before = self.row(key)?;
        if before.as_ref() != expected {
            return Err(conflict(format!("{} preimage changed", key.table().name())));
        }
        if before.as_ref() == next {
            return Ok(());
        }
        let request_id = self.remember_request_before(key, before.as_ref())?;
        let new_bytes = next
            .map(|value| envelope(self.identity, key, value, self.domains))
            .transpose()?;
        let old_charge = before
            .as_ref()
            .map(|value| entry_charge(key, value))
            .transpose()?
            .unwrap_or(0);
        let new_charge = next
            .map(|value| entry_charge(key, value))
            .transpose()?
            .unwrap_or(0);
        let charge_delta = self
            .charge_delta
            .checked_add(i128::from(new_charge) - i128::from(old_charge))
            .ok_or_else(|| unavailable("store charge overflow"))?;
        let next_request_delta = request_id
            .as_ref()
            .map(|id| {
                self.request_charge_delta
                    .get(id)
                    .copied()
                    .unwrap_or(0)
                    .checked_add(i128::from(new_charge) - i128::from(old_charge))
                    .ok_or_else(|| unavailable("request charge overflow"))
            })
            .transpose()?;
        let next_event_delta = request_id
            .as_ref()
            .map(|id| {
                self.event_charge_delta
                    .get(id)
                    .copied()
                    .unwrap_or(0)
                    .checked_add(i128::from(new_charge) - i128::from(old_charge))
                    .ok_or_else(|| unavailable("event charge overflow"))
            })
            .transpose()?;
        self.remember_summary_before(key, before)?;
        let mut table = self
            .transaction
            .open_table(definition(key.table()))
            .map_err(unavailable)?;
        let encoded = key.encode();
        if let Some(bytes) = new_bytes {
            table
                .insert(encoded.as_slice(), bytes.as_slice())
                .map_err(unavailable)?;
        } else {
            table.remove(encoded.as_slice()).map_err(unavailable)?;
        }
        self.charge_delta = charge_delta;
        if matches!(self.preparation, Preparation::Valid)
            && (matches!(
                key.table(),
                Table::Requests | Table::History | Table::Payloads | Table::Runs
            ) || matches!(key.fields.first(), Some(Field::String(family)) if key.table() == Table::Policy && family == "class"))
        {
            self.preparation = Preparation::Invalid;
        }
        if let (Some(id), Some(delta)) = (request_id.as_ref(), next_request_delta) {
            self.request_charge_delta.insert(id.clone(), delta);
        }
        if let (Some(id), Some(delta)) = (request_id.as_ref(), next_event_delta) {
            self.event_charge_delta.insert(id.clone(), delta);
        }
        if matches!(
            key.table(),
            Table::Requests | Table::History | Table::Payloads
        ) && let Field::String(id) = &key.fields[0]
        {
            self.touched_requests.insert(id.clone());
            match (key.table(), key.fields.get(1)) {
                (Table::History, Some(Field::Unsigned(ordinal))) => {
                    self.touched_history.insert((id.clone(), *ordinal));
                }
                (Table::Payloads, Some(Field::String(role))) => {
                    self.touched_payloads.insert((id.clone(), role.clone()));
                }
                _ => {}
            }
        }
        if key.table() == Table::Pending {
            self.touched_pending.insert(encoded.clone());
            if let Some(Field::String(id)) = key.fields.get(3) {
                self.touched_requests.insert(id.clone());
            }
        }
        if key.table() == Table::ReviewIds
            && let [Field::String(id), Field::String(review_id)] = key.fields.as_slice()
        {
            self.touched_review_ids
                .insert((id.clone(), review_id.clone()));
        }
        if key.table() == Table::RunMembers {
            self.touched_run_members.insert(encoded);
            if let Some(Field::String(id)) = key.fields.get(1) {
                self.touched_requests.insert(id.clone());
            }
        }
        if key.table() == Table::Operations
            && let Field::String(id) = &key.fields[0]
        {
            self.touched_operations.insert(id.clone());
        }
        self.dirty = true;
        Ok(())
    }

    fn check_current_references(&self) -> Result<(), Error> {
        for id in &self.touched_requests {
            let current_key = Key::new(Table::Requests, vec![Field::String(id.clone())])?;
            let current = self.row(&current_key)?.ok_or_else(|| {
                Error::new("request-store-integrity", "changed current row absent")
            })?;
            let committed_current = self
                .previous_requests
                .get(id)
                .is_none_or(|prior| prior.as_ref() == Some(&current));
            let body = current["body"]
                .as_str()
                .ok_or_else(|| Error::new("request-store-integrity", "current body role absent"))?;
            let body_key = Key::new(
                Table::Payloads,
                vec![Field::String(id.clone()), Field::String(body.to_owned())],
            )?;
            let body_value = self.row(&body_key)?.ok_or_else(|| {
                Error::new("request-store-integrity", "current body payload absent")
            })?;
            super::schema::request_context(&current, &body_value, self.domains)?;
            if let Some(role) = current["service_result"].as_str() {
                let result_key = Key::new(
                    Table::Payloads,
                    vec![Field::String(id.clone()), Field::String(role.to_owned())],
                )?;
                self.row(&result_key)?.ok_or_else(|| {
                    Error::new(
                        "request-store-integrity",
                        "current service-result payload absent",
                    )
                })?;
            }
            let ordinal = current["history_tip"].as_u64().ok_or_else(|| {
                if committed_current {
                    stored_agreement_fault("current history tip absent", &current_key)
                } else {
                    conflict(format!("current history tip absent: {id}"))
                }
            })?;
            let history_key = Key::new(
                Table::History,
                vec![Field::String(id.clone()), Field::Unsigned(ordinal)],
            )?;
            let history = self.row(&history_key)?.ok_or_else(|| {
                if committed_current {
                    stored_agreement_fault("current tip history absent", &history_key)
                } else {
                    conflict(format!("current tip history absent: {id}"))
                }
            })?;
            if history["current"] != current {
                return Err(if committed_current {
                    stored_agreement_fault("tip history differs from current request", &current_key)
                } else {
                    conflict(format!("tip history differs from current request: {id}"))
                });
            }
        }
        Ok(())
    }

    fn check_filing_runs(&self) -> Result<(), Error> {
        for (id, prior) in &self.previous_requests {
            let Some(before) = prior else {
                continue;
            };
            let key = Key::new(Table::Requests, vec![Field::String(id.clone())])?;
            let current = self.row(&key)?.ok_or_else(|| {
                Error::new("request-store-integrity", "changed current row absent")
            })?;
            if before["run"] != current["run"] {
                return Err(conflict(format!("filing run changed: {id}")));
            }
        }
        Ok(())
    }

    /// Validate review identity and first-occurrence bindings using only keyed
    /// reads of the affected requests, history entries, and identity rows.
    #[allow(clippy::too_many_lines)] // The three agreement directions share one keyed-read witness.
    pub(super) fn check_review_identities_with(
        &self,
        mut read: impl FnMut(&Key) -> Result<Option<Value>, Error>,
    ) -> Result<(), Error> {
        let mut last_id: Option<&str> = None;
        for (id, ordinal) in &self.touched_history {
            let current = history_current(&mut read, id, *ordinal)?;
            let previous = if last_id == Some(id.as_str()) {
                history_current(&mut read, id, *ordinal - 1)?
            } else {
                match self.previous_requests.get(id) {
                    Some(Some(committed)) => {
                        let current_key =
                            Key::new(Table::Requests, vec![Field::String(id.clone())])?;
                        let tip = committed["history_tip"].as_u64().ok_or_else(|| {
                            stored_agreement_fault("review baseline tip absent", &current_key)
                        })?;
                        if tip.checked_add(1) != Some(*ordinal) {
                            return Err(conflict(format!(
                                "review history does not follow committed tip: {id}"
                            )));
                        }
                        let baseline_key = Key::new(
                            Table::History,
                            vec![Field::String(id.clone()), Field::Unsigned(tip)],
                        )?;
                        let baseline = read(&baseline_key)?.ok_or_else(|| {
                            stored_agreement_fault("review baseline history absent", &baseline_key)
                        })?["current"]
                            .clone();
                        if baseline != *committed {
                            return Err(stored_agreement_fault(
                                "review baseline differs from committed current request",
                                &current_key,
                            ));
                        }
                        baseline
                    }
                    Some(None) if *ordinal == 0 => Value::Null,
                    _ => return Err(conflict(format!("review history has no baseline: {id}"))),
                }
            };
            last_id = Some(id.as_str());
            let review = current["review"].clone();
            let prior_review = if previous.is_null() {
                Value::Null
            } else {
                previous["review"].clone()
            };
            if review.is_null() {
                if !prior_review.is_null() {
                    return Err(conflict(format!("review cleared: {id}")));
                }
                continue;
            }
            if review == prior_review {
                review_binding(&mut read, id, &review, *ordinal)?;
                continue;
            }
            let review_id = review["review_id"]
                .as_str()
                .ok_or_else(|| conflict(format!("review identifier absent: {id}")))?;
            if prior_review["review_id"] == review_id {
                return Err(conflict(format!(
                    "review value changed under identity: {id}"
                )));
            }
            let bound = review_binding(&mut read, id, &review, *ordinal)?;
            if let Some(prior_ns) = prior_review["at_ns"].as_u64() {
                let next_ns = review["at_ns"]
                    .as_u64()
                    .ok_or_else(|| conflict(format!("review instant absent: {id}")))?;
                if next_ns <= prior_ns {
                    return Err(conflict(format!("review instant did not advance: {id}")));
                }
            }
            if !self
                .touched_review_ids
                .contains(&(id.clone(), review_id.to_owned()))
            {
                return Err(conflict(format!("new review identity not inserted: {id}")));
            }
            if bound != *ordinal {
                return Err(conflict(format!(
                    "review identity first ordinal differs: {id}"
                )));
            }
        }
        for id in &self.touched_requests {
            let key = Key::new(Table::Requests, vec![Field::String(id.clone())])?;
            let current = read(&key)?
                .ok_or_else(|| conflict(format!("review current request absent: {id}")))?;
            if !current["review"].is_null() {
                let tip = current["history_tip"]
                    .as_u64()
                    .ok_or_else(|| conflict(format!("review current tip absent: {id}")))?;
                review_binding(&mut read, id, &current["review"], tip)?;
            }
        }
        for (id, review_id) in &self.touched_review_ids {
            let key = Key::new(
                Table::ReviewIds,
                vec![Field::String(id.clone()), Field::String(review_id.clone())],
            )?;
            let binding = read(&key)?
                .ok_or_else(|| conflict(format!("inserted review identity absent: {id}")))?;
            let ordinal = binding["ordinal"]
                .as_u64()
                .ok_or_else(|| conflict(format!("review identity ordinal absent: {id}")))?;
            if !self.touched_history.contains(&(id.clone(), ordinal))
                || history_review(&mut read, id, ordinal)?["review_id"] != *review_id
                || (ordinal > 0
                    && history_review(&mut read, id, ordinal - 1)?["review_id"] == *review_id)
            {
                return Err(conflict(format!(
                    "review identity has no first event: {id}"
                )));
            }
        }
        Ok(())
    }

    fn check_review_identities(&self) -> Result<(), Error> {
        self.check_review_identities_with(|key| self.row(key))
    }

    fn check_final_memberships(&self) -> Result<(), Error> {
        for id in &self.touched_requests {
            let current_key = Key::new(Table::Requests, vec![Field::String(id.clone())])?;
            let current = self.row(&current_key)?.ok_or_else(|| {
                Error::new("request-store-integrity", "changed current row absent")
            })?;
            let run = current["run"]
                .as_str()
                .ok_or_else(|| conflict("request run absent"))?;
            let run_member = Key::new(
                Table::RunMembers,
                vec![Field::String(run.to_owned()), Field::String(id.clone())],
            )?;
            if self.row(&run_member)?.is_none() {
                return Err(conflict(format!(
                    "run membership absent for final request: {id}"
                )));
            }
            let expected = pending_key(&current)?;
            if let Some(key) = &expected
                && self.row(key)?.is_none()
            {
                return Err(conflict(format!(
                    "pending membership absent for final state: {id}"
                )));
            }
            if let Some(Some(before)) = self.previous_requests.get(id)
                && let Some(previous_key) = pending_key(before)?
                && expected.as_ref() != Some(&previous_key)
                && self.row(&previous_key)?.is_some()
            {
                return Err(conflict(format!("prior pending membership remains: {id}")));
            }
        }
        for encoded in &self.touched_pending {
            let key = Key::decode(Table::Pending, encoded)?;
            let Some(Field::String(id)) = key.fields.get(3) else {
                return Err(conflict("pending member identity"));
            };
            let current_key = Key::new(Table::Requests, vec![Field::String(id.clone())])?;
            let current = self
                .row(&current_key)?
                .ok_or_else(|| Error::new("request-store-integrity", "pending owner absent"))?;
            if pending_key(&current)?.as_ref() != Some(&key) && self.row(&key)?.is_some() {
                return Err(conflict(format!(
                    "pending membership differs from final state: {id}"
                )));
            }
        }
        for encoded in &self.touched_run_members {
            let key = Key::decode(Table::RunMembers, encoded)?;
            let [Field::String(run), Field::String(id)] = key.fields.as_slice() else {
                return Err(conflict("run member identity"));
            };
            let current_key = Key::new(Table::Requests, vec![Field::String(id.clone())])?;
            let current = self
                .row(&current_key)?
                .ok_or_else(|| Error::new("request-store-integrity", "run member owner absent"))?;
            if self.row(&key)?.is_some() && current["run"].as_str() != Some(run.as_str()) {
                return Err(conflict(format!(
                    "run membership differs from final request: {id}"
                )));
            }
        }
        Ok(())
    }

    fn check_final_counts(&self) -> Result<(), Error> {
        let mut kind_deltas = BTreeMap::new();
        let mut pending_deltas = BTreeMap::new();
        for (id, prior) in &self.previous_requests {
            let key = Key::new(Table::Requests, vec![Field::String(id.clone())])?;
            let current = self
                .row(&key)?
                .ok_or_else(|| Error::new("request-store-integrity", "changed request absent"))?;
            if let Some(before) = prior {
                add_kind_delta(&mut kind_deltas, before, -1)?;
                if pending_key(before)?.is_some() {
                    let run = before["run"]
                        .as_str()
                        .ok_or_else(|| conflict("prior request run absent"))?;
                    add_named_delta(&mut pending_deltas, run, -1)?;
                }
            }
            add_kind_delta(&mut kind_deltas, &current, 1)?;
            if pending_key(&current)?.is_some() {
                let run = current["run"]
                    .as_str()
                    .ok_or_else(|| conflict("request run absent"))?;
                add_named_delta(&mut pending_deltas, run, 1)?;
            }
        }
        for key in self.kind_count_before.keys() {
            kind_deltas.entry(key.clone()).or_insert(0);
        }
        for ((kind, state), delta) in kind_deltas {
            let Some(before) = self.kind_count_before.get(&(kind.clone(), state.clone())) else {
                if delta == 0 {
                    continue;
                }
                return Err(conflict("kind and state counter not updated"));
            };
            let expected = i128::from(*before)
                .checked_add(delta)
                .and_then(|value| u64::try_from(value).ok())
                .ok_or_else(|| conflict("kind and state counter overflow or underflow"))?;
            let key = Key::new(
                Table::Policy,
                vec![
                    Field::String("counts".into()),
                    Field::String(kind),
                    Field::String(state),
                ],
            )?;
            if self.row(&key)? != Some(Value::from(expected)) {
                return Err(conflict(
                    "kind and state counter differs from changed requests",
                ));
            }
        }
        for run in self.run_summary_before.keys() {
            pending_deltas.entry(run.clone()).or_insert(0);
        }
        for (run, delta) in pending_deltas {
            let Some(before) = self.run_summary_before.get(&run) else {
                if delta == 0 {
                    continue;
                }
                return Err(conflict("run pending count not updated"));
            };
            let baseline = match before {
                Some(value) => value["pending"]
                    .as_u64()
                    .ok_or_else(|| conflict("prior run pending count absent"))?,
                None => 0,
            };
            let expected = i128::from(baseline)
                .checked_add(delta)
                .and_then(|value| u64::try_from(value).ok())
                .ok_or_else(|| conflict("run pending count overflow or underflow"))?;
            let key = Key::new(Table::Runs, vec![Field::String(run)])?;
            let current = self.row(&key)?.ok_or_else(|| {
                Error::new("request-store-integrity", "changed run summary absent")
            })?;
            if current["pending"].as_u64() != Some(expected) {
                return Err(conflict("run pending count differs from changed requests"));
            }
        }
        Ok(())
    }

    fn check_final_operations(&self) -> Result<(), Error> {
        for id in &self.touched_operations {
            let key = Key::new(Table::Operations, vec![Field::String(id.clone())])?;
            let operation = self
                .row(&key)?
                .ok_or_else(|| Error::new("request-store-integrity", "changed operation absent"))?;
            let outcomes = operation["outcomes"]
                .as_array()
                .ok_or_else(|| conflict("operation outcomes absent"))?;
            for outcome in outcomes {
                let request = outcome["request_id"]
                    .as_str()
                    .ok_or_else(|| conflict("operation request identity"))?;
                let current_key = Key::new(Table::Requests, vec![Field::String(request.into())])?;
                let current = self.row(&current_key)?.ok_or_else(|| {
                    Error::new("request-store-integrity", "operation request absent")
                })?;
                if current["history_tip"] != outcome["ordinal"] {
                    return Err(conflict("operation outcome is not a final tip"));
                }
            }
        }
        Ok(())
    }

    fn check_changed_context(&self) -> Result<(), Error> {
        for (id, role) in &self.touched_payloads {
            if !role.starts_with("body/") {
                continue;
            }
            let current_key = Key::new(Table::Requests, vec![Field::String(id.clone())])?;
            let current = self
                .row(&current_key)?
                .ok_or_else(|| Error::new("request-store-integrity", "payload owner absent"))?;
            let key = Key::new(
                Table::Payloads,
                vec![Field::String(id.clone()), Field::String(role.clone())],
            )?;
            let body = self.row(&key)?.ok_or_else(|| {
                Error::new("request-store-integrity", "changed body payload absent")
            })?;
            let kind = current["kind"]
                .as_str()
                .ok_or_else(|| conflict("payload owner kind absent"))?;
            if !self.domains.body(kind, &body) {
                return Err(conflict("changed body fails its registered kind"));
            }
        }
        for (id, ordinal) in &self.touched_history {
            let current_key = Key::new(Table::Requests, vec![Field::String(id.clone())])?;
            let current = self.row(&current_key)?.ok_or_else(|| {
                Error::new("request-store-integrity", "changed history owner absent")
            })?;
            let tip = current["history_tip"]
                .as_u64()
                .ok_or_else(|| conflict("final history tip absent"))?;
            if *ordinal > tip {
                return Err(conflict("changed history exceeds final tip"));
            }
            let key = Key::new(
                Table::History,
                vec![Field::String(id.clone()), Field::Unsigned(*ordinal)],
            )?;
            let event = self
                .row(&key)?
                .ok_or_else(|| Error::new("request-store-integrity", "changed history absent"))?;
            if event["current"]["run"] != current["run"] {
                return Err(conflict(format!(
                    "history filing run differs from final request: {id}"
                )));
            }
            let role = event["current"]["body"]
                .as_str()
                .ok_or_else(|| conflict("changed history body role absent"))?;
            let body_key = Key::new(
                Table::Payloads,
                vec![Field::String(id.clone()), Field::String(role.into())],
            )?;
            let body = self.row(&body_key)?.ok_or_else(|| {
                Error::new("request-store-integrity", "changed history body absent")
            })?;
            super::schema::request_context(&event["current"], &body, self.domains)?;
        }
        Ok(())
    }

    fn check_summary_charge(
        &self,
        key: &Key,
        before: Option<&Option<Value>>,
        delta: i128,
    ) -> Result<(), Error> {
        let final_value = self
            .row(key)?
            .ok_or_else(|| Error::new("request-store-integrity", "charge summary absent"))?;
        let baseline = match before {
            Some(Some(value)) => i128::from(logical_bytes(value)?),
            Some(None) => 0,
            None => i128::from(logical_bytes(&final_value)?),
        };
        let expected = baseline
            .checked_add(delta)
            .and_then(|charge| u64::try_from(charge).ok())
            .ok_or_else(|| unavailable("summary charge overflow or underflow"))?;
        if logical_bytes(&final_value)? != expected {
            return Err(conflict(format!(
                "{} logical charge differs from changed requests",
                key.table().name()
            )));
        }
        Ok(())
    }

    fn charge_deltas(&self) -> Result<SummaryChargeDeltas, Error> {
        let mut run_deltas = BTreeMap::new();
        let mut class_deltas = BTreeMap::new();
        for (id, delta) in &self.request_charge_delta {
            let key = Key::new(Table::Requests, vec![Field::String(id.clone())])?;
            let current = self
                .row(&key)?
                .ok_or_else(|| Error::new("request-store-integrity", "charged request absent"))?;
            let prior = self.previous_requests.get(id).ok_or_else(|| {
                Error::new("request-store-integrity", "request charge baseline absent")
            })?;
            let old_charge = prior.as_ref().map(logical_bytes).transpose()?.unwrap_or(0);
            let expected = i128::from(old_charge)
                .checked_add(*delta)
                .and_then(|charge| u64::try_from(charge).ok())
                .ok_or_else(|| unavailable("request charge overflow or underflow"))?;
            if logical_bytes(&current)? != expected {
                return Err(conflict(
                    "request logical charge differs from changed entries",
                ));
            }
            let run = current["run"]
                .as_str()
                .ok_or_else(|| conflict("request run absent"))?;
            add_named_delta(&mut run_deltas, run, *delta)?;
            if let Some(Some(old_class)) = self.previous_classes.get(id) {
                add_named_delta(&mut class_deltas, old_class, -i128::from(old_charge))?;
            }
            if let Some(class) = self.class_for(&current)? {
                add_named_delta(&mut class_deltas, &class, i128::from(expected))?;
            }
        }
        Ok((run_deltas, class_deltas))
    }

    fn check_request_charges(&self) -> Result<(), Error> {
        let (mut run_deltas, mut class_deltas) = self.charge_deltas()?;
        for name in self.run_summary_before.keys() {
            run_deltas.entry(name.clone()).or_insert(0);
        }
        for name in self.class_summary_before.keys() {
            class_deltas.entry(name.clone()).or_insert(0);
        }
        for (name, delta) in &run_deltas {
            let key = Key::new(Table::Runs, vec![Field::String(name.clone())])?;
            self.check_summary_charge(&key, self.run_summary_before.get(name), *delta)?;
        }
        for (name, delta) in &class_deltas {
            let key = Key::new(
                Table::Policy,
                vec![
                    Field::String("class".into()),
                    Field::String(name.clone()),
                    Field::String(String::new()),
                ],
            )?;
            self.check_summary_charge(&key, self.class_summary_before.get(name), *delta)?;
        }
        Ok(())
    }

    fn fill_summary_charge(
        &mut self,
        key: &Key,
        before: Option<&Option<Value>>,
        delta: i128,
    ) -> Result<u64, Error> {
        let final_value = self
            .row(key)?
            .ok_or_else(|| Error::new("request-store-integrity", "charge summary absent"))?;
        let baseline = match before {
            Some(Some(value)) => i128::from(logical_bytes(value)?),
            Some(None) => 0,
            None => i128::from(logical_bytes(&final_value)?),
        };
        let total = baseline
            .checked_add(delta)
            .and_then(|value| u64::try_from(value).ok())
            .ok_or_else(|| unavailable("summary charge overflow or underflow"))?;
        if logical_bytes(&final_value)? != total {
            let mut filled = final_value.clone();
            filled["logical_bytes"] = Value::from(total);
            self.replace(key, Some(&final_value), Some(&filled))?;
        }
        Ok(total)
    }

    fn fill_totals(&mut self) -> Result<PreparedTotals, Error> {
        let (mut run_deltas, mut class_deltas) = self.charge_deltas()?;
        for name in self.run_summary_before.keys() {
            run_deltas.entry(name.clone()).or_insert(0);
        }
        for name in self.class_summary_before.keys() {
            class_deltas.entry(name.clone()).or_insert(0);
        }
        let mut runs = BTreeMap::new();
        for (name, delta) in run_deltas {
            let key = Key::new(Table::Runs, vec![Field::String(name.clone())])?;
            let before = self.run_summary_before.get(&name).cloned();
            let total = self.fill_summary_charge(&key, before.as_ref(), delta)?;
            runs.insert(name, total);
        }
        for (name, delta) in class_deltas {
            let key = Key::new(
                Table::Policy,
                vec![
                    Field::String("class".into()),
                    Field::String(name.clone()),
                    Field::String(String::new()),
                ],
            )?;
            let before = self.class_summary_before.get(&name).cloned();
            self.fill_summary_charge(&key, before.as_ref(), delta)?;
        }
        self.check_request_charges()?;
        let mut requests = BTreeMap::new();
        for id in self.request_charge_delta.keys() {
            let key = Key::new(Table::Requests, vec![Field::String(id.clone())])?;
            let value = self
                .row(&key)?
                .ok_or_else(|| Error::new("request-store-integrity", "charged request absent"))?;
            requests.insert(id.clone(), logical_bytes(&value)?);
        }
        Ok(PreparedTotals { requests, runs })
    }

    /// Finalize derived byte totals and return owned totals for admission checks.
    ///
    /// A later request, history, payload, run or class-summary write invalidates
    /// this view; call again before commit after such a write. A refused admission
    /// drops the transaction without publication.
    ///
    /// # Errors
    /// Refuses incomplete or inconsistent staged rows, damaged prior accounting,
    /// or arithmetic overflow.
    pub fn prepare_totals(&mut self) -> Result<PreparedTotals, Error> {
        self.preparation = Preparation::Invalid;
        self.guarded(|this| {
            let totals = this.fill_totals()?;
            this.preparation = Preparation::Valid;
            Ok(totals)
        })
    }

    /// Replace the latest attempt for one phase, after checking its old value.
    ///
    /// # Errors
    /// Refuses changed, damaged or invalid rows and engine failures.
    pub fn set_attempt(
        &mut self,
        phase: &str,
        expected: &Value,
        next: &Value,
    ) -> Result<(), Error> {
        let key = Key::new(
            Table::Policy,
            vec![
                Field::String("attempt".into()),
                Field::String(phase.into()),
                Field::String(String::new()),
            ],
        )
        .inspect_err(|_| {
            self.poisoned = true;
        })?;
        self.replace(&key, Some(expected), Some(next))
    }

    /// Commit all changed rows, generation and store charge together.
    ///
    /// # Errors
    /// Refuses damaged metadata, overflow or an engine failure. A commit error
    /// has uncertain durability and must be resolved from its operation identity.
    pub fn commit(mut self) -> Result<u64, Error> {
        if self.poisoned {
            return Err(conflict("transaction contains a refused change"));
        }
        if matches!(self.preparation, Preparation::Invalid) {
            return Err(conflict(
                "prepared byte totals invalidated by a later write",
            ));
        }
        let generation_key = metadata_key("generation")?;
        let before = self
            .row(&generation_key)?
            .ok_or_else(|| unavailable("generation metadata absent"))?;
        let generation = before
            .as_u64()
            .and_then(|value| value.checked_add(u64::from(self.dirty)))
            .ok_or_else(|| unavailable("generation overflow"))?;
        if !self.dirty {
            self.transaction.abort().map_err(unavailable)?;
            return Ok(generation);
        }
        self.check_filing_runs()?;
        self.check_review_identities()?;
        self.check_changed_context()?;
        self.check_current_references()?;
        self.check_final_memberships()?;
        self.check_final_counts()?;
        self.check_final_operations()?;
        if matches!(self.preparation, Preparation::Unrequested) {
            self.fill_totals()?;
        }
        self.check_request_charges()?;
        let next_generation = Value::from(generation);
        let generation_delta = i128::from(entry_charge(&generation_key, &next_generation)?)
            - i128::from(entry_charge(&generation_key, &before)?);
        let capacity_key = Key::new(
            Table::Policy,
            vec![
                Field::String("capacity".into()),
                Field::String(String::new()),
                Field::String(String::new()),
            ],
        )?;
        let capacity = self
            .row(&capacity_key)?
            .ok_or_else(|| unavailable("capacity row absent"))?;
        let old_total = capacity["logical_bytes"]
            .as_u64()
            .ok_or_else(|| unavailable("capacity row charge"))?;
        let new_total = i128::from(old_total)
            .checked_add(self.charge_delta)
            .and_then(|sum| sum.checked_add(generation_delta))
            .and_then(|sum| u64::try_from(sum).ok())
            .ok_or_else(|| unavailable("store charge overflow or underflow"))?;
        let next_capacity = json!({"live":capacity["live"],"logical_bytes":new_total});
        let mut metadata_table = self
            .transaction
            .open_table(definition(Table::Metadata))
            .map_err(unavailable)?;
        let encoded_generation = generation_key.encode();
        let generation_bytes = envelope(
            self.identity,
            &generation_key,
            &next_generation,
            self.domains,
        )?;
        metadata_table
            .insert(encoded_generation.as_slice(), generation_bytes.as_slice())
            .map_err(unavailable)?;
        drop(metadata_table);
        let mut policy_table = self
            .transaction
            .open_table(definition(Table::Policy))
            .map_err(unavailable)?;
        let encoded_capacity = capacity_key.encode();
        let capacity_bytes = envelope(self.identity, &capacity_key, &next_capacity, self.domains)?;
        policy_table
            .insert(encoded_capacity.as_slice(), capacity_bytes.as_slice())
            .map_err(unavailable)?;
        drop(policy_table);
        self.transaction
            .commit()
            .map_err(|error| Error::new("request-store-commit-uncertain", error.to_string()))?;
        Ok(generation)
    }
}
