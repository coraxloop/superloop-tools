//! Checked rows and one durable write transaction under the stable store lock.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::ops::Bound;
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
    Field, Key, KeyPrefix, NestedSchemas, Opened, PermissionEscalation, PermissionFollowup,
    PermissionFollowupKind, Table, checked, entry_charge, envelope, key_handle,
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

fn escalation_agreement_fault(check: &str, key: &Key, id: &str, proposed: bool) -> Error {
    if proposed {
        conflict(format!("{check}: {id}"))
    } else {
        stored_agreement_fault(check, key)
    }
}

fn permission_agreement_fault(
    error: Error,
    check: &str,
    key: &Key,
    id: &str,
    proposed: bool,
) -> Error {
    if error.class == "request-store-schema" {
        error
    } else {
        escalation_agreement_fault(check, key, id, proposed)
    }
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

pub(super) fn gateway_member_key(current: &Value, body: &Value) -> Result<Option<Key>, Error> {
    if current["kind"] != "gateway-proposal" {
        return Ok(None);
    }
    let field = |value: &Value, name: &str| {
        value[name]
            .as_str()
            .map(|text| Field::String(text.to_owned()))
            .ok_or_else(|| conflict(format!("gateway {name} absent")))
    };
    let filed = current["filed_ns"]
        .as_u64()
        .ok_or_else(|| conflict("gateway filing instant absent"))?;
    Ok(Some(Key::new(
        Table::GatewayMembers,
        vec![
            field(body, "loop_name")?,
            field(body, "gateway_id")?,
            field(current, "state")?,
            Field::Unsigned(filed),
            field(current, "id")?,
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
            previous_approvals: BTreeMap::new(),
            approval_changes: Vec::new(),
            touched_review_ids: BTreeSet::new(),
            touched_payloads: BTreeSet::new(),
            touched_pending: BTreeSet::new(),
            touched_gateway_members: BTreeSet::new(),
            touched_run_members: BTreeSet::new(),
            touched_unresolved: BTreeSet::new(),
            touched_operations: BTreeSet::new(),
            #[cfg(test)]
            accessed_keys: std::rc::Rc::new(std::cell::RefCell::new(Vec::new())),
            #[cfg(test)]
            accessed_ranges: std::cell::RefCell::new(Vec::new()),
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
    previous_approvals: BTreeMap<Vec<u8>, Option<Value>>,
    approval_changes: Vec<ApprovalChange>,
    touched_review_ids: BTreeSet<(String, String)>,
    touched_payloads: BTreeSet<(String, String)>,
    touched_pending: BTreeSet<Vec<u8>>,
    touched_gateway_members: BTreeSet<Vec<u8>>,
    touched_run_members: BTreeSet<Vec<u8>>,
    touched_unresolved: BTreeSet<Vec<u8>>,
    touched_operations: BTreeSet<String>,
    #[cfg(test)]
    accessed_keys: std::rc::Rc<std::cell::RefCell<Vec<Key>>>,
    #[cfg(test)]
    accessed_ranges: std::cell::RefCell<Vec<(Vec<u8>, Vec<u8>)>>,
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

struct ApprovalChange {
    key: Key,
    before: Option<Value>,
    after: Option<Value>,
}

struct FollowupAt {
    key: Key,
    event: Value,
    meaning: PermissionFollowup,
}

/// An owned approval member and checked evidence from one write transaction.
///
/// The visit includes source and disposition history and the current row.
/// Private fields allow later correlation evidence without changing the visitor signature.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ApprovalVisit {
    key: Key,
    value: Value,
    source: Value,
    disposition: Value,
    current: Value,
    correlation: PermissionEscalation,
}

impl ApprovalVisit {
    #[must_use]
    pub const fn key(&self) -> &Key {
        &self.key
    }

    #[must_use]
    pub const fn value(&self) -> &Value {
        &self.value
    }

    #[must_use]
    pub const fn source(&self) -> &Value {
        &self.source
    }

    #[must_use]
    pub const fn disposition(&self) -> &Value {
        &self.disposition
    }

    #[must_use]
    pub const fn current(&self) -> &Value {
        &self.current
    }

    #[must_use]
    pub const fn correlation(&self) -> &PermissionEscalation {
        &self.correlation
    }
}

/// The owner either keeps looking or selects this checked candidate.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ApprovalStep {
    Continue,
    Select,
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
    pub(super) fn take_accessed_ranges(&self) -> Vec<(Vec<u8>, Vec<u8>)> {
        std::mem::take(&mut *self.accessed_ranges.borrow_mut())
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

    fn approval_evidence(&self, reference: &Value) -> Result<Value, Error> {
        let id = reference["request_id"]
            .as_str()
            .ok_or_else(|| conflict("approval reference identity"))?;
        let ordinal = reference["ordinal"]
            .as_u64()
            .ok_or_else(|| conflict("approval reference ordinal"))?;
        let key = Key::new(
            Table::History,
            vec![Field::String(id.into()), Field::Unsigned(ordinal)],
        )?;
        let event = self
            .row(&key)?
            .ok_or_else(|| stored_agreement_fault("approval history absent", &key))?;
        if event["journal"].is_null() {
            return Err(stored_agreement_fault(
                "approval journal evidence absent",
                &key,
            ));
        }
        Ok(event)
    }

    fn interpreted_escalation(
        &self,
        key: &Key,
        event: &Value,
        proposed: bool,
    ) -> Result<Option<PermissionEscalation>, Error> {
        let [Field::String(id), Field::Unsigned(ordinal)] = key.fields.as_slice() else {
            return Err(conflict("escalation history key shape"));
        };
        if event["journal"].is_null() {
            return Ok(None);
        }
        let interpretation = self
            .domains
            .permission_escalation(&event["journal"])
            .map_err(|error| {
                permission_agreement_fault(
                    error,
                    "permission escalation interpretation differs",
                    key,
                    id,
                    proposed,
                )
            })?;
        if let Some(identity) = &interpretation
            && (identity.canonical_request_id != crate::request_id(identity.event_id.as_bytes())
                || identity.canonical_request_id != *id
                || *ordinal != 0
                || event["current"]["id"] != *id
                || event["current"]["run"] != identity.event_id)
        {
            return Err(escalation_agreement_fault(
                "escalation filing association differs",
                key,
                id,
                proposed,
            ));
        }
        Ok(interpretation)
    }

    fn interpreted_followup(
        &self,
        key: &Key,
        event: &Value,
        proposed: bool,
    ) -> Result<Option<PermissionFollowup>, Error> {
        let [Field::String(id), Field::Unsigned(ordinal)] = key.fields.as_slice() else {
            return Err(conflict("permission history key shape"));
        };
        if event["journal"].is_null() {
            return Ok(None);
        }
        let meaning = self
            .domains
            .permission_followup(&event["journal"])
            .map_err(|error| {
                permission_agreement_fault(
                    error,
                    "permission followup interpretation differs",
                    key,
                    id,
                    proposed,
                )
            })?;
        if let Some(meaning) = &meaning
            && (meaning.canonical_request_id != crate::request_id(meaning.event_id.as_bytes())
                || meaning.canonical_request_id != *id
                || *ordinal == 0
                || event["current"]["id"] != *id
                || event["current"]["run"] != meaning.event_id)
        {
            return Err(escalation_agreement_fault(
                "permission followup filing association differs",
                key,
                id,
                proposed,
            ));
        }
        Ok(meaning)
    }

    fn approval_source_binding(
        &self,
        approval_key: &Key,
        member: &Value,
        source: &Value,
        proposed: bool,
        read: &mut impl FnMut(&Key) -> Result<Option<Value>, Error>,
    ) -> Result<(PermissionEscalation, Value), Error> {
        let id = member["source"]["request_id"]
            .as_str()
            .ok_or_else(|| conflict("approval source request absent"))?;
        let ordinal = member["source"]["ordinal"]
            .as_u64()
            .ok_or_else(|| conflict("approval source ordinal absent"))?;
        let source_key = Key::new(
            Table::History,
            vec![Field::String(id.into()), Field::Unsigned(ordinal)],
        )?;
        if ordinal != 0 {
            return Err(escalation_agreement_fault(
                "approval source is not initial history",
                approval_key,
                id,
                proposed,
            ));
        }
        let source_proposed = self.touched_history.contains(&(id.to_owned(), ordinal));
        let identity = self
            .interpreted_escalation(&source_key, source, source_proposed)?
            .ok_or_else(|| {
                escalation_agreement_fault(
                    "approval source is not an escalation",
                    &source_key,
                    id,
                    source_proposed,
                )
            })?;
        let Some(Field::String(key_event_id)) = approval_key.fields.last() else {
            return Err(conflict("approval event identity absent"));
        };
        let current_key = Key::new(Table::Requests, vec![Field::String(id.into())])?;
        let current_missing_proposed = self.previous_requests.contains_key(id);
        let current = read(&current_key)?.ok_or_else(|| {
            escalation_agreement_fault(
                "escalation current row absent",
                &current_key,
                id,
                current_missing_proposed,
            )
        })?;
        if *key_event_id != identity.event_id {
            return Err(escalation_agreement_fault(
                "approval escalation binding differs",
                approval_key,
                id,
                proposed || source_proposed,
            ));
        }
        if current["run"] != identity.event_id {
            let current_proposed = self
                .previous_requests
                .get(id)
                .is_some_and(|prior| prior.as_ref() != Some(&current));
            return Err(escalation_agreement_fault(
                "approval escalation binding differs",
                &current_key,
                id,
                current_proposed || source_proposed,
            ));
        }
        Ok((identity, current))
    }

    /// Visit checked approval members under the complete nine-field match tuple.
    /// The callback owns eligibility and correlation policy. Its error refuses and
    /// poisons this mutation; a selected owned visit outlives the range guards,
    /// while the write transaction and its commit exclusion remain held.
    ///
    /// # Errors
    /// Refuses an incomplete prefix, damaged member or reference, callback
    /// refusal, or engine failure. A refusal makes this mutation uncommittable.
    pub fn select_approval(
        &mut self,
        prefix: &KeyPrefix,
        mut visit: impl FnMut(&ApprovalVisit) -> Result<ApprovalStep, Error>,
    ) -> Result<Option<ApprovalVisit>, Error> {
        self.guarded(|this| {
            if prefix.table() != Table::Approvals || prefix.field_count() != 9 {
                return Err(Error::new("request-store-schema", "approval match prefix"));
            }
            let (lower, upper) = prefix.bounds();
            #[cfg(test)]
            this.accessed_ranges
                .borrow_mut()
                .push((lower.clone(), upper.clone()));
            let table = this
                .transaction
                .open_table(definition(Table::Approvals))
                .map_err(unavailable)?;
            let range = (
                Bound::Included(lower.as_slice()),
                Bound::Excluded(upper.as_slice()),
            );
            for entry in table.range(range).map_err(unavailable)? {
                let (key, value) = {
                    let (key_guard, value_guard) = entry.map_err(unavailable)?;
                    let encoded = key_guard.value();
                    let value = checked(
                        this.identity,
                        Table::Approvals,
                        encoded,
                        value_guard.value(),
                        this.domains,
                    )?;
                    (Key::decode(Table::Approvals, encoded)?, value)
                };
                #[cfg(test)]
                this.accessed_keys.borrow_mut().push(key.clone());
                let source = this.approval_evidence(&value["source"])?;
                let disposition = this.approval_evidence(&value["disposition"])?;
                let proposed = this
                    .previous_approvals
                    .get(&key.encode())
                    .is_some_and(|prior| prior.as_ref() != Some(&value));
                let (correlation, current) =
                    this.approval_source_binding(&key, &value, &source, proposed, &mut |key| {
                        this.row(key)
                    })?;
                let candidate = ApprovalVisit {
                    key,
                    value,
                    source,
                    disposition,
                    current,
                    correlation,
                };
                if visit(&candidate)? == ApprovalStep::Select {
                    return Ok(Some(candidate));
                }
            }
            Ok(None)
        })
    }

    fn inspected_member(&self, key: Key, value: Value) -> Result<super::IndexedRequest, Error> {
        let id_field = match key.table() {
            Table::Pending => 3,
            Table::GatewayMembers => 4,
            Table::RunMembers => 1,
            Table::Unresolved => 0,
            _ => return Err(conflict("selected index table")),
        };
        let Some(Field::String(id)) = key.fields.get(id_field) else {
            return Err(conflict("selected member identity"));
        };
        let id = id.clone();
        let encoded = key.encode();
        let proposed = self.previous_requests.contains_key(&id)
            || match key.table() {
                Table::Pending => self.touched_pending.contains(&encoded),
                Table::GatewayMembers => self.touched_gateway_members.contains(&encoded),
                Table::RunMembers => self.touched_run_members.contains(&encoded),
                Table::Unresolved => self.touched_unresolved.contains(&encoded),
                _ => false,
            };
        let request = self.request(&id)?.ok_or_else(|| {
            escalation_agreement_fault("selected member current absent", &key, &id, proposed)
        })?;
        if key.table() == Table::Pending && pending_key(&request.current)?.as_ref() != Some(&key) {
            return Err(escalation_agreement_fault(
                "selected pending member differs",
                &key,
                &id,
                proposed,
            ));
        }
        if key.table() == Table::GatewayMembers
            && gateway_member_key(&request.current, &request.body)?.as_ref() != Some(&key)
        {
            return Err(escalation_agreement_fault(
                "selected gateway member differs",
                &key,
                &id,
                proposed,
            ));
        }
        if key.table() == Table::RunMembers
            && let Some(Field::String(run)) = key.fields.first()
            && request.current["run"].as_str() != Some(run.as_str())
        {
            return Err(escalation_agreement_fault(
                "selected run member differs",
                &key,
                &id,
                proposed,
            ));
        }
        Ok(super::IndexedRequest {
            key,
            index_value: value,
            request,
        })
    }

    /// Inspect a complete checked index prefix while retaining this write
    /// transaction and its commit exclusion. The callback selects members and
    /// may refuse; only a successful return certifies a complete selection.
    /// The caller supplies its operation deadline and owned-answer byte bound.
    ///
    /// # Errors
    /// Refuses an invalid index prefix, deadline, damaged member, callback
    /// refusal, answer bound or engine failure. A refusal poisons the mutation.
    pub fn inspect_members(
        &mut self,
        prefix: &KeyPrefix,
        due: Instant,
        max_owned_bytes: usize,
        select: impl FnMut(&super::IndexedRequest) -> Result<bool, Error>,
    ) -> Result<Vec<super::IndexedRequest>, Error> {
        self.inspect_members_with_deadline(
            prefix,
            due,
            max_owned_bytes,
            |due| Instant::now() >= due,
            select,
        )
    }

    pub(super) fn inspect_members_with_deadline(
        &mut self,
        prefix: &KeyPrefix,
        due: Instant,
        max_owned_bytes: usize,
        mut expired: impl FnMut(Instant) -> bool,
        mut select: impl FnMut(&super::IndexedRequest) -> Result<bool, Error>,
    ) -> Result<Vec<super::IndexedRequest>, Error> {
        self.guarded(|this| {
            if !matches!(
                prefix.table(),
                Table::Pending | Table::GatewayMembers | Table::RunMembers | Table::Unresolved
            ) {
                return Err(Error::new("request-store-schema", "selected index prefix"));
            }
            if expired(due) {
                return Err(unavailable("membership inspection deadline"));
            }
            let (lower, upper) = prefix.bounds();
            #[cfg(test)]
            this.accessed_ranges
                .borrow_mut()
                .push((lower.clone(), upper.clone()));
            let table = this
                .transaction
                .open_table(definition(prefix.table()))
                .map_err(unavailable)?;
            let range = (
                Bound::Included(lower.as_slice()),
                Bound::Excluded(upper.as_slice()),
            );
            let mut selected = Vec::new();
            let mut owned_bytes = 0_usize;
            for entry in table.range(range).map_err(unavailable)? {
                if expired(due) {
                    return Err(unavailable("membership inspection deadline"));
                }
                let (key_guard, value_guard) = entry.map_err(unavailable)?;
                let encoded = key_guard.value();
                let value = checked(
                    this.identity,
                    prefix.table(),
                    encoded,
                    value_guard.value(),
                    this.domains,
                )?;
                let key = Key::decode(prefix.table(), encoded)?;
                #[cfg(test)]
                this.accessed_keys.borrow_mut().push(key.clone());
                let member = this.inspected_member(key, value)?;
                if select(&member)? {
                    let value_bytes = serde_json::to_vec(&member.index_value)
                        .map_err(unavailable)?
                        .len();
                    let size = super::read::request_bytes(&member.request)?
                        .checked_add(member.key.encode().len())
                        .and_then(|bytes| bytes.checked_add(value_bytes))
                        .ok_or_else(|| unavailable("membership answer size"))?;
                    owned_bytes = owned_bytes
                        .checked_add(size)
                        .ok_or_else(|| unavailable("membership answer size"))?;
                    if owned_bytes > max_owned_bytes {
                        return Err(unavailable("complete membership answer exceeds bound"));
                    }
                    selected.push(member);
                }
            }
            if expired(due) {
                return Err(unavailable("membership inspection deadline"));
            }
            Ok(selected)
        })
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
        let approval_before = (key.table() == Table::Approvals).then(|| before.clone());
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
        if let Some(prior) = approval_before {
            self.previous_approvals
                .entry(encoded.clone())
                .or_insert_with(|| prior.clone());
            self.approval_changes.push(ApprovalChange {
                key: key.clone(),
                before: prior,
                after: next.cloned(),
            });
        }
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
        if key.table() == Table::GatewayMembers {
            self.touched_gateway_members.insert(encoded.clone());
            if let Some(Field::String(id)) = key.fields.get(4) {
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
        if key.table() == Table::Unresolved {
            self.touched_unresolved.insert(key.encode());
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

    /// Check only changed history and approval keys, with reads supplied by the
    /// transaction or a fixture that records the exact agreement footprint.
    pub(super) fn check_escalation_agreement_with(
        &self,
        mut read: impl FnMut(&Key) -> Result<Option<Value>, Error>,
    ) -> Result<(), Error> {
        for (id, ordinal) in &self.touched_history {
            let key = Key::new(
                Table::History,
                vec![Field::String(id.clone()), Field::Unsigned(*ordinal)],
            )?;
            let event = read(&key)?
                .ok_or_else(|| conflict(format!("changed escalation history absent: {id}")))?;
            if let Some(identity) = self.interpreted_escalation(&key, &event, true)? {
                let current_key = Key::new(Table::Requests, vec![Field::String(id.clone())])?;
                let current = read(&current_key)?
                    .ok_or_else(|| conflict(format!("escalation current row absent: {id}")))?;
                if current["run"] != identity.event_id {
                    return Err(conflict(format!(
                        "escalation filing association differs: {id}"
                    )));
                }
            }
        }
        for (encoded, prior) in &self.previous_approvals {
            let key = Key::decode(Table::Approvals, encoded)?;
            let final_member = read(&key)?;
            for (member, proposed) in prior.iter().map(|member| (member, false)).chain(
                final_member
                    .iter()
                    .map(|member| (member, prior.as_ref() != Some(member))),
            ) {
                let id = member["source"]["request_id"]
                    .as_str()
                    .ok_or_else(|| conflict("approval source request absent"))?;
                let ordinal = member["source"]["ordinal"]
                    .as_u64()
                    .ok_or_else(|| conflict("approval source ordinal absent"))?;
                let source_key = Key::new(
                    Table::History,
                    vec![Field::String(id.into()), Field::Unsigned(ordinal)],
                )?;
                let source = read(&source_key)?.ok_or_else(|| {
                    escalation_agreement_fault(
                        "approval source history absent",
                        &source_key,
                        id,
                        proposed,
                    )
                })?;
                self.approval_source_binding(&key, member, &source, proposed, &mut read)?;
            }
        }
        Ok(())
    }

    fn check_escalation_agreement(&self) -> Result<(), Error> {
        self.check_escalation_agreement_with(|key| self.row(key))
    }

    /// Compare each appended followup and every approval transition. Keeping
    /// the transitions, rather than only the final membership, makes a removal
    /// followed by reinsertion visible at commit.
    #[allow(clippy::too_many_lines)] // The two directions share the same affected-key witness.
    pub(super) fn check_consumption_agreement_with(
        &self,
        mut read: impl FnMut(&Key) -> Result<Option<Value>, Error>,
    ) -> Result<(), Error> {
        let mut dispositions = BTreeMap::<String, FollowupAt>::new();
        let mut consumptions = BTreeMap::<String, FollowupAt>::new();
        for (id, ordinal) in &self.touched_history {
            let key = Key::new(
                Table::History,
                vec![Field::String(id.clone()), Field::Unsigned(*ordinal)],
            )?;
            let event = read(&key)?
                .ok_or_else(|| conflict(format!("changed permission history absent: {id}")))?;
            if event["journal"].is_null()
                || self.interpreted_escalation(&key, &event, true)?.is_some()
            {
                continue;
            }
            let Some(meaning) = self.interpreted_followup(&key, &event, true)? else {
                continue;
            };
            let source_key = Key::new(
                Table::History,
                vec![Field::String(id.clone()), Field::Unsigned(0)],
            )?;
            let source = read(&source_key)?.ok_or_else(|| {
                escalation_agreement_fault(
                    "permission escalation source absent",
                    &source_key,
                    id,
                    self.touched_history.contains(&(id.clone(), 0)),
                )
            })?;
            let source_proposed = self.touched_history.contains(&(id.clone(), 0));
            let source_meaning = self
                .interpreted_escalation(&source_key, &source, source_proposed)?
                .ok_or_else(|| {
                    escalation_agreement_fault(
                        "permission escalation source differs",
                        &source_key,
                        id,
                        source_proposed,
                    )
                })?;
            if source_meaning.event_id != meaning.event_id {
                return Err(conflict(format!("permission event source differs: {id}")));
            }
            match meaning.kind {
                PermissionFollowupKind::Disposition { .. } => {
                    let predecessor_key = Key::new(
                        Table::History,
                        vec![Field::String(id.clone()), Field::Unsigned(ordinal - 1)],
                    )?;
                    let predecessor = read(&predecessor_key)?.ok_or_else(|| {
                        escalation_agreement_fault(
                            "permission decision predecessor absent",
                            &predecessor_key,
                            id,
                            self.touched_history.contains(&(id.clone(), ordinal - 1)),
                        )
                    })?;
                    if !predecessor["current"]["decision"].is_null()
                        || event["current"]["decision"].is_null()
                    {
                        return Err(conflict(format!(
                            "permission disposition lacks first decision: {id}"
                        )));
                    }
                    self.domains
                        .permission_correlates(&source["journal"], &event["journal"], None)
                        .map_err(|error| {
                            permission_agreement_fault(
                                error,
                                "permission disposition differs",
                                &key,
                                id,
                                true,
                            )
                        })?;
                    if dispositions
                        .insert(
                            meaning.event_id.clone(),
                            FollowupAt {
                                key,
                                event,
                                meaning,
                            },
                        )
                        .is_some()
                    {
                        return Err(conflict(format!("duplicate permission disposition: {id}")));
                    }
                }
                PermissionFollowupKind::Consumption => {
                    if consumptions
                        .insert(
                            meaning.event_id.clone(),
                            FollowupAt {
                                key,
                                event,
                                meaning,
                            },
                        )
                        .is_some()
                    {
                        return Err(conflict(format!("duplicate approval consumption: {id}")));
                    }
                }
            }
        }

        let mut inserted = BTreeMap::<String, usize>::new();
        let mut removed = BTreeMap::<String, usize>::new();
        for change in &self.approval_changes {
            let Some(Field::String(event_id)) = change.key.fields.last() else {
                return Err(conflict("approval event identity absent"));
            };
            let id = crate::request_id(event_id.as_bytes());
            if let Some(before) = &change.before {
                let before_proposed = self
                    .previous_approvals
                    .get(&change.key.encode())
                    .is_some_and(|prior| prior.as_ref() != Some(before));
                let count = removed.entry(event_id.clone()).or_default();
                *count += 1;
                if *count > 1 {
                    return Err(conflict(format!("approval removed twice: {id}")));
                }
                let Some(consumption) = consumptions.get(event_id) else {
                    return Err(conflict(format!("approval consumption absent: {id}")));
                };
                let source_key = Key::new(
                    Table::History,
                    vec![Field::String(id.clone()), Field::Unsigned(0)],
                )?;
                let source = read(&source_key)?.ok_or_else(|| {
                    escalation_agreement_fault(
                        "approval source absent",
                        &source_key,
                        &id,
                        self.touched_history.contains(&(id.clone(), 0)),
                    )
                })?;
                let source_meaning = self
                    .interpreted_escalation(
                        &source_key,
                        &source,
                        self.touched_history.contains(&(id.clone(), 0)),
                    )?
                    .ok_or_else(|| {
                        escalation_agreement_fault(
                            "approval source differs",
                            &source_key,
                            &id,
                            self.touched_history.contains(&(id.clone(), 0)),
                        )
                    })?;
                let disposition_id = before["disposition"]["request_id"]
                    .as_str()
                    .ok_or_else(|| conflict(format!("approval disposition identity: {id}")))?;
                let disposition_ordinal = before["disposition"]["ordinal"]
                    .as_u64()
                    .ok_or_else(|| conflict(format!("approval disposition ordinal: {id}")))?;
                let disposition_key = Key::new(
                    Table::History,
                    vec![
                        Field::String(disposition_id.to_owned()),
                        Field::Unsigned(disposition_ordinal),
                    ],
                )?;
                let disposition = read(&disposition_key)?.ok_or_else(|| {
                    escalation_agreement_fault(
                        "approval disposition absent",
                        &disposition_key,
                        &id,
                        self.touched_history
                            .contains(&(id.clone(), disposition_ordinal)),
                    )
                })?;
                let disposition_meaning = self
                    .interpreted_followup(
                        &disposition_key,
                        &disposition,
                        self.touched_history
                            .contains(&(id.clone(), disposition_ordinal)),
                    )?
                    .ok_or_else(|| {
                        escalation_agreement_fault(
                            "approval disposition differs",
                            &disposition_key,
                            &id,
                            self.touched_history
                                .contains(&(id.clone(), disposition_ordinal)),
                        )
                    })?;
                if disposition_id != id
                    || source_meaning.event_id != *event_id
                    || disposition_meaning.event_id != *event_id
                    || !matches!(
                        disposition_meaning.kind,
                        PermissionFollowupKind::Disposition { eligible: true }
                    )
                    || before["source"]["request_id"] != id
                    || before["source"]["ordinal"].as_u64() != Some(0)
                    || before["disposition"]["request_id"] != id
                {
                    return Err(escalation_agreement_fault(
                        "approval stored binding differs",
                        &change.key,
                        &id,
                        before_proposed,
                    ));
                }
                if !matches!(consumption.key.fields.get(1), Some(Field::Unsigned(ordinal)) if *ordinal > disposition_ordinal)
                {
                    return Err(conflict(format!(
                        "approval consumption binding differs: {id}"
                    )));
                }
                let reference_proposed = self.touched_history.contains(&(id.clone(), 0))
                    || self
                        .touched_history
                        .contains(&(id.clone(), disposition_ordinal));
                self.domains
                    .permission_correlates(&source["journal"], &disposition["journal"], None)
                    .map_err(|error| {
                        permission_agreement_fault(
                            error,
                            "approval disposition correlation differs",
                            &disposition_key,
                            &id,
                            reference_proposed,
                        )
                    })?;
                self.domains
                    .permission_correlates(
                        &source["journal"],
                        &disposition["journal"],
                        Some(&consumption.event["journal"]),
                    )
                    .map_err(|error| {
                        permission_agreement_fault(
                            error,
                            "approval consumption differs",
                            &consumption.key,
                            &id,
                            true,
                        )
                    })?;
            }
            if let Some(after) = &change.after {
                if removed.contains_key(event_id) {
                    return Err(conflict(format!("approval membership recreated: {id}")));
                }
                let count = inserted.entry(event_id.clone()).or_default();
                *count += 1;
                if *count > 1 {
                    return Err(conflict(format!("approval inserted twice: {id}")));
                }
                let Some(disposition) = dispositions.get(event_id) else {
                    return Err(conflict(format!("approval first decision absent: {id}")));
                };
                if !matches!(
                    disposition.meaning.kind,
                    PermissionFollowupKind::Disposition { eligible: true }
                ) || after["source"]["request_id"] != id
                    || after["source"]["ordinal"].as_u64() != Some(0)
                    || after["disposition"]["request_id"] != id
                    || after["disposition"]["ordinal"].as_u64()
                        != disposition.key.fields.get(1).and_then(|field| match field {
                            Field::Unsigned(value) => Some(*value),
                            _ => None,
                        })
                {
                    return Err(conflict(format!("approval first decision differs: {id}")));
                }
            }
        }
        for (event_id, disposition) in dispositions {
            let PermissionFollowupKind::Disposition { eligible } = disposition.meaning.kind else {
                continue;
            };
            let count = inserted.get(&event_id).copied().unwrap_or(0);
            if (eligible && count != 1) || (!eligible && count != 0) {
                return Err(conflict(format!(
                    "approval first decision membership differs: {}",
                    disposition.meaning.canonical_request_id
                )));
            }
        }
        for (event_id, consumption) in consumptions {
            if removed.get(&event_id) != Some(&1) {
                return Err(conflict(format!(
                    "approval consumption membership differs: {}",
                    consumption.meaning.canonical_request_id
                )));
            }
        }
        Ok(())
    }

    fn check_consumption_agreement(&self) -> Result<(), Error> {
        self.check_consumption_agreement_with(|key| self.row(key))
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
            self.check_gateway_for_request(id)?;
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
        self.check_touched_gateway_members()?;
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

    fn check_gateway_for_request(&self, id: &str) -> Result<(), Error> {
        let request = self
            .request(id)?
            .ok_or_else(|| Error::new("request-store-integrity", "gateway member owner absent"))?;
        let gateway = gateway_member_key(&request.current, &request.body)?;
        if let Some(key) = &gateway
            && self.row(key)?.is_none()
        {
            return Err(conflict(format!(
                "gateway membership absent for final request: {id}"
            )));
        }
        if let Some(Some(before)) = self.previous_requests.get(id)
            && before["kind"] == "gateway-proposal"
        {
            let role = before["body"]
                .as_str()
                .ok_or_else(|| conflict("prior gateway body role absent"))?;
            let body_key = Key::new(
                Table::Payloads,
                vec![Field::String(id.to_owned()), Field::String(role.to_owned())],
            )?;
            let body = self.row(&body_key)?.ok_or_else(|| {
                Error::new("request-store-integrity", "prior gateway body absent")
            })?;
            if let Some(previous_key) = gateway_member_key(before, &body)?
                && gateway.as_ref() != Some(&previous_key)
                && self.row(&previous_key)?.is_some()
            {
                return Err(conflict(format!("prior gateway membership remains: {id}")));
            }
        }
        Ok(())
    }

    fn check_touched_gateway_members(&self) -> Result<(), Error> {
        for encoded in &self.touched_gateway_members {
            let key = Key::decode(Table::GatewayMembers, encoded)?;
            let Some(Field::String(id)) = key.fields.get(4) else {
                return Err(conflict("gateway member identity"));
            };
            if self.row(&key)?.is_some() {
                let request = self.request(id)?.ok_or_else(|| {
                    Error::new("request-store-integrity", "gateway member owner absent")
                })?;
                if gateway_member_key(&request.current, &request.body)?.as_ref() != Some(&key) {
                    return Err(conflict(format!(
                        "gateway membership differs from final request: {id}"
                    )));
                }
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
        self.check_escalation_agreement()?;
        self.check_consumption_agreement()?;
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
