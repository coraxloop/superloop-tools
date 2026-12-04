//! Owned reads from short snapshots of a descriptor-held read-only database.

use std::cell::Cell;
use std::ops::Bound;
use std::time::{Duration, Instant};

use redb::{
    ReadTransaction, ReadableDatabase as _, ReadableTable as _, TableDefinition, TableError,
};
use serde_json::Value;

use super::{
    Field, Key, KeyPrefix, KindSchemas, NestedSchemas, ReadOpened, Table, checked, key_handle,
};
use crate::{Error, Kind};

const PAGE_ROWS: usize = 256;
const PAGE_BYTES: usize = 1024 * 1024;
const READ_DEADLINE: Duration = Duration::from_millis(100);

struct PageBudget<F> {
    rows: usize,
    expired: F,
}

impl<F> PageBudget<F> {
    const fn new(rows: usize, expired: F) -> Self {
        Self { rows, expired }
    }
}

fn bounded_due(caller_due: Instant) -> Instant {
    caller_due.min(Instant::now() + READ_DEADLINE)
}

fn unavailable(detail: impl std::fmt::Display) -> Error {
    Error::new("request-store-unavailable", detail.to_string())
}

#[derive(Default)]
pub(super) struct ReadDeadlineObservation(Cell<bool>);

impl ReadDeadlineObservation {
    fn check(&self, expired: bool) -> bool {
        if expired {
            self.0.set(true);
        }
        expired
    }

    const fn reached(&self) -> bool {
        self.0.get()
    }
}

pub(super) fn observe_read<T>(
    operation: &'static str,
    due: Option<Instant>,
    action: impl FnOnce(&ReadDeadlineObservation) -> Result<T, Error>,
) -> Result<T, Error> {
    let process = std::process::id();
    let started = Instant::now();
    tracing::info!(operation, process, start = ?started, "request store read started");
    let deadline = ReadDeadlineObservation::default();
    let result = action(&deadline);
    let ended = Instant::now();
    if deadline.reached() || due.is_some_and(|due| ended > due) {
        tracing::warn!(operation, process, start = ?started, end = ?ended,
            "request store read deadline overrun");
    }
    tracing::info!(operation, process, start = ?started, end = ?ended,
        success = result.is_ok(), "request store read ended");
    result
}

fn integrity(key: &Key, category: &str) -> Error {
    Error::new(
        "request-store-integrity",
        format!(
            "{}: {}: {}",
            key.table().name(),
            category,
            key_handle(&key.encode())
        ),
    )
}

fn deadline(due: Instant, expired: &dyn Fn(Instant) -> bool) -> Result<(), Error> {
    if expired(due) {
        Err(unavailable("read deadline"))
    } else {
        Ok(())
    }
}

fn row(
    read: &ReadTransaction,
    identity: &str,
    key: &Key,
    domains: &dyn NestedSchemas,
) -> Result<Option<Value>, Error> {
    let table = match read.open_table(TableDefinition::<&[u8], &[u8]>::new(key.table().name())) {
        Ok(table) => table,
        Err(TableError::TableDoesNotExist(_)) => return Ok(None),
        Err(error) => return Err(unavailable(error)),
    };
    let encoded = key.encode();
    table
        .get(encoded.as_slice())
        .map_err(unavailable)?
        .map(|guard| checked(identity, key.table(), &encoded, guard.value(), domains))
        .transpose()
}

/// A request and its selected body and service-result payloads, copied out of one snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CheckedRequest {
    pub current: Value,
    pub body: Value,
    pub service_result: Option<Value>,
}

/// One owned page. The continuation is an exclusive last key, not a held guard.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequestPage {
    pub requests: Vec<CheckedRequest>,
    pub continuation: Option<Key>,
}

/// One checked index membership and the request selected by it in the same snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IndexedRequest {
    pub key: Key,
    pub index_value: Value,
    pub request: CheckedRequest,
}

/// One owned page selected by a pending, run-member or unresolved index.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IndexPage {
    pub members: Vec<IndexedRequest>,
    pub continuation: Option<Key>,
}

struct SelectedRow {
    key: Key,
    index_value: Option<Value>,
    request: CheckedRequest,
}

struct SelectedPage {
    rows: Vec<SelectedRow>,
    continuation: Option<Key>,
}

/// One owned page of a named request's immutable history.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HistoryPage {
    pub events: Vec<Value>,
    pub continuation: Option<Key>,
}

/// Several checked, owned reads from one short snapshot.
///
/// Keep all work within the caller's operation; no engine guard leaves it.
pub struct ReadScope<'a> {
    read: ReadTransaction,
    identity: &'a str,
    due: Instant,
    expired: &'a dyn Fn(Instant) -> bool,
}

impl ReadScope<'_> {
    /// Fetch one checked row without starting a second snapshot.
    ///
    /// # Errors
    /// Refuses a deadline, damaged selected row, invalid domain value or I/O.
    pub fn row(&self, key: &Key, domains: &dyn NestedSchemas) -> Result<Option<Value>, Error> {
        deadline(self.due, self.expired)?;
        let value = row(&self.read, self.identity, key, domains)?;
        deadline(self.due, self.expired)?;
        Ok(value)
    }

    /// Fetch a request and its selected payloads from this same snapshot.
    ///
    /// # Errors
    /// Refuses a deadline, damaged selected row or required reference, or I/O.
    pub fn request(
        &self,
        id: &str,
        kinds: &[Kind<'_>],
        nested: &dyn NestedSchemas,
    ) -> Result<Option<CheckedRequest>, Error> {
        let domains = KindSchemas::new(kinds, nested);
        let key = Key::new(Table::Requests, vec![Field::String(id.into())])?;
        self.row(&key, &domains)?
            .map(|current| request_from_current(current, &domains, |key| self.row(key, &domains)))
            .transpose()
    }
}

pub(super) fn request_from_current(
    current: Value,
    domains: &dyn NestedSchemas,
    row: impl Fn(&Key) -> Result<Option<Value>, Error>,
) -> Result<CheckedRequest, Error> {
    let id = current["id"]
        .as_str()
        .ok_or_else(|| unavailable("request identity"))?;
    let role = current["body"]
        .as_str()
        .ok_or_else(|| unavailable("body role"))?;
    let body_key = Key::new(
        Table::Payloads,
        vec![Field::String(id.into()), Field::String(role.into())],
    )?;
    let body = row(&body_key)?.ok_or_else(|| integrity(&body_key, "required body absent"))?;
    super::schema::request_context(&current, &body, domains)?;
    let service_result = current["service_result"]
        .as_str()
        .map(|role| {
            let key = Key::new(
                Table::Payloads,
                vec![Field::String(id.into()), Field::String(role.into())],
            )?;
            row(&key)?.ok_or_else(|| integrity(&key, "required result absent"))
        })
        .transpose()?;
    Ok(CheckedRequest {
        current,
        body,
        service_result,
    })
}

fn selected_request(
    read: &ReadTransaction,
    identity: &str,
    key: &Key,
    selected: Value,
    domains: &dyn NestedSchemas,
) -> Result<(CheckedRequest, Option<Value>), Error> {
    let id_field = match key.table() {
        Table::Requests => {
            let request =
                request_from_current(selected, domains, |key| row(read, identity, key, domains))?;
            return Ok((request, None));
        }
        Table::Pending => 3,
        Table::RunMembers => 1,
        Table::Unresolved => 0,
        _ => return Err(integrity(key, "unsupported request page table")),
    };
    let Some(Field::String(id)) = key.fields.get(id_field) else {
        return Err(integrity(key, "member identity"));
    };
    let request_key = Key::new(Table::Requests, vec![Field::String(id.clone())])?;
    let current = row(read, identity, &request_key, domains)?
        .ok_or_else(|| integrity(key, "member current absent"))?;
    if key.table() == Table::Pending
        && super::mutation::pending_key(&current)
            .map_err(|_| integrity(key, "pending member state"))?
            .as_ref()
            != Some(key)
    {
        return Err(integrity(key, "pending member differs from current"));
    }
    if key.table() == Table::RunMembers {
        let Some(Field::String(run)) = key.fields.first() else {
            return Err(integrity(key, "run member key"));
        };
        if current["run"].as_str() != Some(run.as_str()) {
            return Err(integrity(key, "run member differs from current"));
        }
    }
    let request = request_from_current(current, domains, |key| row(read, identity, key, domains))?;
    Ok((request, Some(selected)))
}

fn request_bytes(request: &CheckedRequest) -> Result<usize, Error> {
    let current = serde_json::to_vec(&request.current)
        .map_err(unavailable)?
        .len();
    let body = serde_json::to_vec(&request.body)
        .map_err(unavailable)?
        .len();
    let result = request
        .service_result
        .as_ref()
        .map(serde_json::to_vec)
        .transpose()
        .map_err(unavailable)?
        .map_or(0, |value| value.len());
    Ok(current + body + result)
}

fn history_context(
    read: &ReadTransaction,
    identity: &str,
    id: &str,
    event: &Value,
    domains: &dyn NestedSchemas,
) -> Result<(), Error> {
    let role = event["current"]["body"]
        .as_str()
        .ok_or_else(|| unavailable("history body role"))?;
    let body_key = Key::new(
        Table::Payloads,
        vec![Field::String(id.into()), Field::String(role.into())],
    )?;
    let body = row(read, identity, &body_key, domains)?
        .ok_or_else(|| integrity(&body_key, "required history body absent"))?;
    super::schema::request_context(&event["current"], &body, domains)
}

fn checked_ordinal(key: &Key, previous: Option<u64>, tip: Option<u64>) -> Result<u64, Error> {
    let ordinal = match key.fields.get(1) {
        Some(Field::Unsigned(ordinal)) => *ordinal,
        _ => return Err(integrity(key, "history ordinal")),
    };
    if previous.map_or(ordinal != 0, |previous| {
        previous.checked_add(1) != Some(ordinal)
    }) || tip.is_none_or(|tip| ordinal > tip)
    {
        return Err(integrity(key, "history sequence"));
    }
    Ok(ordinal)
}

impl ReadOpened {
    /// Run several checked reads in one snapshot, returning only owned data.
    ///
    /// The caller performs no external effect or wait while the scope is held.
    ///
    /// # Errors
    /// Refuses a deadline, engine error or the operation's own error.
    pub fn with_scope<T>(
        &self,
        due: Instant,
        operation: impl FnOnce(&ReadScope<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        observe_read("scope", Some(bounded_due(due)), |deadline| {
            self.with_scope_with_deadline(
                due,
                |due| deadline.check(Instant::now() >= due),
                operation,
            )
        })
    }

    fn with_scope_with_deadline<T>(
        &self,
        due: Instant,
        expired: impl Fn(Instant) -> bool,
        operation: impl FnOnce(&ReadScope<'_>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let due = bounded_due(due);
        deadline(due, &expired)?;
        let read = self.database.begin_read().map_err(unavailable)?;
        let scope = ReadScope {
            read,
            identity: &self.identity,
            due,
            expired: &expired,
        };
        let result = operation(&scope)?;
        deadline(due, &expired)?;
        Ok(result)
    }

    /// Read checked current state and its selected payloads into owned memory.
    /// It does not reconstruct historical events.
    ///
    /// # Errors
    /// Refuses a deadline, damaged selected row or required reference, or I/O.
    pub fn request(
        &self,
        id: &str,
        kinds: &[Kind<'_>],
        nested: &dyn NestedSchemas,
        due: Instant,
    ) -> Result<Option<CheckedRequest>, Error> {
        observe_read("request", Some(bounded_due(due)), |deadline| {
            self.request_with_deadline(id, kinds, nested, due, |due| {
                deadline.check(Instant::now() >= due)
            })
        })
    }

    fn request_with_deadline(
        &self,
        id: &str,
        kinds: &[Kind<'_>],
        nested: &dyn NestedSchemas,
        due: Instant,
        mut expired: impl FnMut(Instant) -> bool,
    ) -> Result<Option<CheckedRequest>, Error> {
        let due = bounded_due(due);
        if expired(due) {
            return Err(unavailable("read deadline"));
        }
        let domains = KindSchemas::new(kinds, nested);
        let key = Key::new(Table::Requests, vec![Field::String(id.into())])?;
        let read = self.database.begin_read().map_err(unavailable)?;
        let current = row(&read, &self.identity, &key, &domains)?;
        let result = current
            .map(|value| {
                request_from_current(value, &domains, |key| {
                    row(&read, &self.identity, key, &domains)
                })
            })
            .transpose()?;
        if expired(due) {
            return Err(unavailable("read deadline"));
        }
        Ok(result)
    }

    /// Read at most 256 requests and approximately 1 MiB of owned output.
    /// The caller can resume after the returned exclusive continuation key.
    ///
    /// # Errors
    /// Refuses an invalid prefix or continuation, a deadline, damage or I/O.
    pub fn requests_page(
        &self,
        prefix: &KeyPrefix,
        after: Option<&Key>,
        kinds: &[Kind<'_>],
        nested: &dyn NestedSchemas,
        due: Instant,
    ) -> Result<RequestPage, Error> {
        observe_read("requests page", Some(bounded_due(due)), |deadline| {
            self.requests_page_bounded(
                prefix,
                after,
                kinds,
                nested,
                due,
                PageBudget::new(PAGE_ROWS, |due| deadline.check(Instant::now() >= due)),
            )
        })
    }

    fn requests_page_bounded(
        &self,
        prefix: &KeyPrefix,
        after: Option<&Key>,
        kinds: &[Kind<'_>],
        nested: &dyn NestedSchemas,
        due: Instant,
        budget: PageBudget<impl FnMut(Instant) -> bool>,
    ) -> Result<RequestPage, Error> {
        if prefix.table() != Table::Requests {
            return Err(unavailable("request page key table"));
        }
        let selected = self.selected_page_bounded(prefix, after, kinds, nested, due, budget)?;
        Ok(RequestPage {
            requests: selected.rows.into_iter().map(|row| row.request).collect(),
            continuation: selected.continuation,
        })
    }

    /// Read checked requests selected by pending, run-member or unresolved keys.
    /// Each index value, selected current row and payload come from one snapshot.
    ///
    /// # Errors
    /// Refuses another table, an invalid continuation, damaged membership or I/O.
    pub fn index_page(
        &self,
        prefix: &KeyPrefix,
        after: Option<&Key>,
        kinds: &[Kind<'_>],
        nested: &dyn NestedSchemas,
        due: Instant,
    ) -> Result<IndexPage, Error> {
        observe_read("index page", Some(bounded_due(due)), |deadline| {
            self.index_page_bounded(
                prefix,
                after,
                kinds,
                nested,
                due,
                PageBudget::new(PAGE_ROWS, |due| deadline.check(Instant::now() >= due)),
            )
        })
    }

    fn index_page_bounded(
        &self,
        prefix: &KeyPrefix,
        after: Option<&Key>,
        kinds: &[Kind<'_>],
        nested: &dyn NestedSchemas,
        due: Instant,
        budget: PageBudget<impl FnMut(Instant) -> bool>,
    ) -> Result<IndexPage, Error> {
        if !matches!(
            prefix.table(),
            Table::Pending | Table::RunMembers | Table::Unresolved
        ) {
            return Err(unavailable("request index page key table"));
        }
        let selected = self.selected_page_bounded(prefix, after, kinds, nested, due, budget)?;
        let members = selected
            .rows
            .into_iter()
            .map(|row| {
                Ok(IndexedRequest {
                    key: row.key,
                    index_value: row
                        .index_value
                        .ok_or_else(|| unavailable("selected index value absent"))?,
                    request: row.request,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(IndexPage {
            members,
            continuation: selected.continuation,
        })
    }

    fn selected_page_bounded(
        &self,
        prefix: &KeyPrefix,
        after: Option<&Key>,
        kinds: &[Kind<'_>],
        nested: &dyn NestedSchemas,
        due: Instant,
        budget: PageBudget<impl FnMut(Instant) -> bool>,
    ) -> Result<SelectedPage, Error> {
        let PageBudget { rows, mut expired } = budget;
        let due = bounded_due(due);
        let table_kind = prefix.table();
        if after.is_some_and(|key| key.table() != table_kind) {
            return Err(unavailable("request page key table"));
        }
        let (lower, upper) = prefix.bounds();
        let after_bytes = after.map(Key::encode);
        if after_bytes
            .as_ref()
            .is_some_and(|bytes| bytes < &lower || bytes >= &upper)
        {
            return Err(unavailable("request page continuation"));
        }
        let start = after_bytes
            .as_deref()
            .map_or(Bound::Included(lower.as_slice()), Bound::Excluded);
        let read = self.database.begin_read().map_err(unavailable)?;
        let table = match read.open_table(TableDefinition::<&[u8], &[u8]>::new(table_kind.name())) {
            Ok(table) => table,
            Err(TableError::TableDoesNotExist(_)) => {
                return Ok(SelectedPage {
                    rows: Vec::new(),
                    continuation: None,
                });
            }
            Err(error) => return Err(unavailable(error)),
        };
        let domains = KindSchemas::new(kinds, nested);
        let mut rows_out = Vec::new();
        let mut bytes = 0_usize;
        let mut more = false;
        let range = (start, Bound::Excluded(upper.as_slice()));
        for item in table.range(range).map_err(unavailable)? {
            if !rows_out.is_empty() && expired(due) {
                more = true;
                break;
            }
            let (key_guard, value_guard) = item.map_err(unavailable)?;
            let encoded = key_guard.value();
            let selected = checked(
                &self.identity,
                table_kind,
                encoded,
                value_guard.value(),
                &domains,
            )?;
            let key = Key::decode(table_kind, encoded)?;
            let (request, index_value) =
                selected_request(&read, &self.identity, &key, selected, &domains)?;
            let index_bytes = index_value
                .as_ref()
                .map(serde_json::to_vec)
                .transpose()
                .map_err(unavailable)?
                .map_or(0, |value| encoded.len().saturating_add(value.len()));
            let size = request_bytes(&request)?.saturating_add(index_bytes);
            if !rows_out.is_empty()
                && (rows_out.len() == rows || bytes.saturating_add(size) > PAGE_BYTES)
            {
                more = true;
                break;
            }
            bytes = bytes.saturating_add(size);
            rows_out.push(SelectedRow {
                key,
                index_value,
                request,
            });
        }
        let continuation = if more {
            rows_out.last().map(|row| row.key.clone())
        } else {
            None
        };
        Ok(SelectedPage {
            rows: rows_out,
            continuation,
        })
    }

    /// Read checked history for one request from a fresh short snapshot.
    ///
    /// # Errors
    /// Refuses an invalid identity or continuation, a deadline, damage or I/O.
    pub fn history_page(
        &self,
        id: &str,
        after: Option<&Key>,
        kinds: &[Kind<'_>],
        nested: &dyn NestedSchemas,
        due: Instant,
    ) -> Result<HistoryPage, Error> {
        observe_read("history page", Some(bounded_due(due)), |deadline| {
            self.history_page_with_deadline(id, after, kinds, nested, due, |due| {
                deadline.check(Instant::now() >= due)
            })
        })
    }

    fn history_page_with_deadline(
        &self,
        id: &str,
        after: Option<&Key>,
        kinds: &[Kind<'_>],
        nested: &dyn NestedSchemas,
        due: Instant,
        mut expired: impl FnMut(Instant) -> bool,
    ) -> Result<HistoryPage, Error> {
        let due = bounded_due(due);
        let prefix = KeyPrefix::new(Table::History, vec![Field::String(id.into())])?;
        if after.is_some_and(|key| key.table() != Table::History) {
            return Err(unavailable("history page key table"));
        }
        let (lower, upper) = prefix.bounds();
        let after_bytes = after.map(Key::encode);
        if after_bytes
            .as_ref()
            .is_some_and(|bytes| bytes < &lower || bytes >= &upper)
        {
            return Err(unavailable("history page continuation"));
        }
        let start = after_bytes
            .as_deref()
            .map_or(Bound::Included(lower.as_slice()), Bound::Excluded);
        let read = self.database.begin_read().map_err(unavailable)?;
        let domains = KindSchemas::new(kinds, nested);
        let current_key = Key::new(Table::Requests, vec![Field::String(id.into())])?;
        let current = row(&read, &self.identity, &current_key, &domains)?;
        let tip = current
            .map(|value| {
                let tip = value["history_tip"]
                    .as_u64()
                    .ok_or_else(|| integrity(&current_key, "history tip"))?;
                request_from_current(value, &domains, |key| {
                    row(&read, &self.identity, key, &domains)
                })?;
                Ok::<u64, Error>(tip)
            })
            .transpose()?;
        let mut last_ordinal = if let Some(after_key) = after {
            let event = row(&read, &self.identity, after_key, &domains)?
                .ok_or_else(|| integrity(after_key, "continuation absent"))?;
            history_context(&read, &self.identity, id, &event, &domains)?;
            match after_key.fields.get(1) {
                Some(Field::Unsigned(ordinal)) => Some(*ordinal),
                _ => return Err(unavailable("history page continuation")),
            }
        } else {
            None
        };
        let table =
            match read.open_table(TableDefinition::<&[u8], &[u8]>::new(Table::History.name())) {
                Ok(table) => table,
                Err(TableError::TableDoesNotExist(_)) => {
                    if tip.is_some_and(|tip| last_ordinal != Some(tip)) {
                        return Err(integrity(&current_key, "required history absent"));
                    }
                    return Ok(HistoryPage {
                        events: Vec::new(),
                        continuation: None,
                    });
                }
                Err(error) => return Err(unavailable(error)),
            };
        let mut events = Vec::new();
        let mut last = None;
        let mut bytes = 0_usize;
        let mut more = false;
        for item in table
            .range((start, Bound::Excluded(upper.as_slice())))
            .map_err(unavailable)?
        {
            if !events.is_empty() && expired(due) {
                more = true;
                break;
            }
            let (key_guard, value_guard) = item.map_err(unavailable)?;
            let encoded = key_guard.value();
            let event = checked(
                &self.identity,
                Table::History,
                encoded,
                value_guard.value(),
                &domains,
            )?;
            let key = Key::decode(Table::History, encoded)?;
            let ordinal = checked_ordinal(&key, last_ordinal, tip)?;
            history_context(&read, &self.identity, id, &event, &domains)?;
            let size = serde_json::to_vec(&event).map_err(unavailable)?.len();
            if !events.is_empty()
                && (events.len() == PAGE_ROWS || bytes.saturating_add(size) > PAGE_BYTES)
            {
                more = true;
                break;
            }
            bytes = bytes.saturating_add(size);
            last_ordinal = Some(ordinal);
            last = Some(key);
            events.push(event);
        }
        if !more && tip.is_some_and(|tip| last_ordinal != Some(tip)) {
            return Err(integrity(&current_key, "required history absent"));
        }
        Ok(HistoryPage {
            events,
            continuation: if more { last } else { None },
        })
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::fs::File;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::serial::{open, open_read_only};

    struct CapturedReadEvents(Arc<Mutex<Vec<u8>>>);

    impl std::io::Write for CapturedReadEvents {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("event buffer").write(bytes)
        }

        fn flush(&mut self) -> std::io::Result<()> {
            self.0.lock().expect("event buffer").flush()
        }
    }

    /// ´test:unit:read-diagnostics-name-operation-process-and-deadline´
    #[test]
    fn read_diagnostics_name_operation_process_and_deadline() {
        let temp = tempfile::tempdir().expect("fixture root");
        super::super::open::tests::fixture(temp.path());
        // Callsite interest is process-wide; other tests may register scoped
        // subscribers while this capture runs. The existing peer image runs
        // only its named child test in a separate process.
        let output = super::super::open::tests::peer(temp.path(), "read-diagnostics");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    pub fn capture_read_diagnostics(root: &File) {
        let reader = open_read_only(root).expect("reader");
        let events = Arc::new(Mutex::new(Vec::new()));
        let output = Arc::clone(&events);
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .without_time()
            .with_writer(move || CapturedReadEvents(Arc::clone(&output)))
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let writer = open(root).expect("writer");
            let key = Key::new(Table::Metadata, vec![Field::String("generation".into())])
                .expect("generation key");
            assert_eq!(
                writer.row(&key, &super::super::open::tests::FixtureDomains),
                Ok(Some(json!(0)))
            );
            assert_eq!(reader.generation(), Ok(0));
            assert_eq!(
                reader
                    .with_scope(Instant::now(), |_| Ok(()))
                    .expect_err("expired scope")
                    .class,
                "request-store-unavailable"
            );
        });
        let lines = String::from_utf8(events.lock().expect("event buffer").clone())
            .expect("utf-8 diagnostics");
        assert!(lines.contains("generation"));
        assert!(lines.contains("scope"));
        assert!(lines.contains("open metadata"));
        assert!(lines.contains("operation=\"row\""));
        assert!(lines.contains("request store read started"));
        assert!(lines.contains("request store read ended"));
        assert!(lines.contains("request store read deadline overrun"));
        assert!(lines.contains(&format!("process={}", std::process::id())));
    }

    /// ´test:unit:read-diagnostics-do-not-treat-error-text-as-deadline´
    #[test]
    fn read_diagnostics_do_not_treat_error_text_as_deadline() {
        let temp = tempfile::tempdir().expect("fixture root");
        super::super::open::tests::fixture(temp.path());
        let output = super::super::open::tests::peer(temp.path(), "read-no-false-deadline");
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    pub fn capture_no_false_deadline() {
        let events = Arc::new(Mutex::new(Vec::new()));
        let output = Arc::clone(&events);
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .without_time()
            .with_writer(move || CapturedReadEvents(Arc::clone(&output)))
            .finish();
        tracing::subscriber::with_default(subscriber, || {
            let error = observe_read::<()>(
                "unrelated refusal",
                Some(Instant::now() + Duration::from_secs(5)),
                |_| Err(unavailable("read deadline")),
            )
            .expect_err("unrelated refusal");
            assert_eq!(error.detail, "read deadline");
        });
        let lines = String::from_utf8(events.lock().expect("event buffer").clone())
            .expect("utf-8 diagnostics");
        assert!(lines.contains("request store read ended"));
        assert!(!lines.contains("request store read deadline overrun"));
    }

    fn body(value: &Value) -> bool {
        value["allowed"] == true
    }

    fn answer(body: &Value, value: &Value) -> bool {
        value["allow"] == body["allowed"]
    }

    fn assert_forced_deadline_progress(
        reader: &ReadOpened,
        prefix: &KeyPrefix,
        kinds: &[Kind<'_>],
        nested: &dyn NestedSchemas,
        due: Instant,
    ) {
        let stopped = reader
            .requests_page_bounded(
                prefix,
                None,
                kinds,
                nested,
                due,
                PageBudget::new(PAGE_ROWS, |_| true),
            )
            .expect("forced deadline returns progress");
        assert_eq!(stopped.requests.len(), 1);
        let after_deadline = stopped.continuation.expect("exclusive last key");
        let resumed = reader
            .requests_page_bounded(
                prefix,
                Some(&after_deadline),
                kinds,
                nested,
                due,
                PageBudget::new(PAGE_ROWS, |_| false),
            )
            .expect("resumed page");
        assert_eq!(resumed.requests.len(), 2);
        assert!(resumed.continuation.is_none());
    }

    fn indexed_requests() -> (tempfile::TempDir, ReadOpened) {
        let temp = tempfile::tempdir().expect("fixture root");
        super::super::open::tests::fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let writer = open(&root).expect("writer");
        let kinds = [Kind {
            name: "permission-case",
            service: false,
            body,
            answer,
        }];
        let nested = super::super::open::tests::FixtureDomains;
        let domains = KindSchemas::new(&kinds, &nested);
        let mut mutation = writer.begin_mutation(&domains).expect("write lock");
        let mut run_charge = 0;
        for number in 0..3 {
            let id = format!("{number:064x}");
            let mut current = json!({
                "id":id,"kind":"permission-case","worker":"actor","run":"run","filed_ns":1,
                "state":"filed","waiter_gone":false,"body":"body/0","decision":null,
                "decision_state":null,"review":null,"service_claim":null,"service_result":null,
                "history_tip":0,"logical_bytes":0,
            });
            let body = json!({"allowed":true});
            let (history, charge) =
                super::super::open::tests::charged_initial(&mut current, &body, &"1".repeat(32));
            run_charge += charge;
            mutation.add_payload(&id, "body/0", &body).expect("body");
            mutation.set_current(&id, None, &current).expect("current");
            mutation.append_history(&id, 0, &history).expect("history");
            mutation
                .set_pending("permission-case", "filed", 1, &id, true)
                .expect("pending");
            mutation.add_run_member("run", &id).expect("run member");
            if number == 0 {
                mutation
                    .change_unresolved(
                        &id,
                        None,
                        Some(
                            &json!({"claim":true,"effect":false,"reply":false,"publication":false}),
                        ),
                    )
                    .expect("unfinished work");
            }
        }
        mutation
            .set_run("run", None, &json!({"state":"live","custody":".launch-run","live":3,"pending":3,"corrections":0,"unpublished":0,"logical_bytes":run_charge}))
            .expect("run charge");
        assert_eq!(
            mutation.adjust_kind_count("permission-case", "filed", 3),
            Ok(3)
        );
        assert_eq!(mutation.commit(), Ok(1));
        let reader = open_read_only(&root).expect("reader");
        (temp, reader)
    }

    /// ´test:unit:checked-read-scope-keeps-one-snapshot´
    #[test]
    fn checked_read_scope_keeps_one_snapshot() {
        let temp = tempfile::tempdir().expect("fixture root");
        super::super::open::tests::fixture(temp.path());
        let root = File::open(temp.path()).expect("root descriptor");
        let reader = open_read_only(&root).expect("reader");
        let writer = open(&root).expect("writer");
        let domains = super::super::open::tests::FixtureDomains;
        let generation = Key::new(Table::Metadata, vec![Field::String("generation".into())])
            .expect("generation key");
        let due = Instant::now();
        reader
            .with_scope_with_deadline(due, |_| false, |scope| {
                assert_eq!(scope.row(&generation, &domains)?, Some(Value::from(0)));
                let mut mutation = writer.begin_mutation(&domains)?;
                let attempt = json!({"phase":"incomplete","run":"run","reason":"repair","rollback":"not-required","at_unix_ns":1});
                mutation.set_attempt("incomplete", &Value::Null, &attempt)?;
                assert_eq!(mutation.commit()?, 1);
                assert_eq!(scope.row(&generation, &domains)?, Some(Value::from(0)));
                Ok(())
            })
            .expect("one snapshot");
        assert_eq!(
            reader.with_scope_with_deadline(
                due,
                |_| false,
                |scope| { scope.row(&generation, &domains) }
            ),
            Ok(Some(Value::from(1)))
        );
        assert_eq!(
            reader
                .with_scope_with_deadline(due, |_| true, |scope| scope.row(&generation, &domains))
                .expect_err("forced deadline")
                .class,
            "request-store-unavailable"
        );
    }

    /// ´test:unit:write-context-refuses-invalid-payload-in-either-call-order´
    #[test]
    fn write_context_refuses_invalid_payload_in_either_call_order() {
        for invalid_first in [true, false] {
            let temp = tempfile::tempdir().expect("fixture root");
            super::super::open::tests::fixture(temp.path());
            let root = File::open(temp.path()).expect("root descriptor");
            let writer = open(&root).expect("writer");
            let kinds = [Kind {
                name: "permission-case",
                service: false,
                body,
                answer,
            }];
            let nested = super::super::open::tests::FixtureDomains;
            let domains = KindSchemas::new(&kinds, &nested);
            let id = "0".repeat(64);
            let current = json!({
                "id":id,"kind":"permission-case","worker":"actor","run":"run","filed_ns":1,
                "state":"filed","waiter_gone":false,"body":"body/0","decision":null,
                "decision_state":null,"review":null,"service_claim":null,"service_result":null,
                "history_tip":0,"logical_bytes":0,
            });
            let mut mutation = writer.begin_mutation(&domains).expect("write lock");
            if invalid_first {
                mutation
                    .add_payload(&id, "body/1", &json!({"allowed":false}))
                    .expect("structural payload");
            }
            mutation
                .add_payload(&id, "body/0", &json!({"allowed":true}))
                .expect("valid body");
            mutation.set_current(&id, None, &current).expect("current");
            mutation
                .append_history(&id, 0, &json!({
                    "operation_id":"1".repeat(32),"previous":null,"current":current,"journal":null,
                }))
                .expect("history");
            mutation
                .set_pending("permission-case", "filed", 1, &id, true)
                .expect("pending");
            if !invalid_first {
                mutation
                    .add_payload(&id, "body/1", &json!({"allowed":false}))
                    .expect("structural payload");
            }
            assert!(mutation.commit().is_err(), "invalid first: {invalid_first}");
            assert_eq!(writer.generation(), Ok(0));
        }
    }

    /// ´test:unit:owned-request-pages-release-snapshots-and-keep-continuations´
    #[test]
    fn owned_request_pages_release_snapshots_and_keep_continuations() {
        let (_temp, reader) = indexed_requests();
        let kinds = [Kind {
            name: "permission-case",
            service: false,
            body,
            answer,
        }];
        let nested = super::super::open::tests::FixtureDomains;
        let first_id = format!("{:064x}", 0);
        let due = Instant::now() + Duration::from_secs(120);
        let owned = reader
            .request_with_deadline(&first_id, &kinds, &nested, due, |_| false)
            .expect("checked request")
            .expect("present");
        assert_eq!(owned.body, json!({"allowed":true}));
        let prefix = KeyPrefix::new(Table::Requests, Vec::new()).expect("request prefix");
        let first = reader
            .requests_page_bounded(
                &prefix,
                None,
                &kinds,
                &nested,
                due,
                PageBudget::new(2, |_| false),
            )
            .expect("first page");
        assert_eq!(first.requests.len(), 2);
        let continuation = first.continuation.expect("next page key");
        drop(first.requests);
        let last = reader
            .requests_page_bounded(
                &prefix,
                Some(&continuation),
                &kinds,
                &nested,
                due,
                PageBudget::new(2, |_| false),
            )
            .expect("last page");
        assert_eq!(last.requests.len(), 1);
        assert!(last.continuation.is_none());
        assert_eq!(last.requests[0].current["id"], format!("{:064x}", 2));
        assert_eq!(last.requests[0].body, json!({"allowed":true}));
        assert_forced_deadline_progress(&reader, &prefix, &kinds, &nested, due);
        let history = reader
            .history_page_with_deadline(&first_id, None, &kinds, &nested, due, |_| true)
            .expect("explicit history page");
        assert_eq!(history.events.len(), 1);
        assert!(history.continuation.is_none());
        assert!(
            reader
                .request_with_deadline(&first_id, &kinds, &nested, due, |_| true)
                .is_err()
        );
    }

    /// ´test:unit:index-pages-select-checked-current-rows´
    #[test]
    fn index_pages_select_checked_current_rows() {
        let (_temp, reader) = indexed_requests();
        let kinds = [Kind {
            name: "permission-case",
            service: false,
            body,
            answer,
        }];
        let nested = super::super::open::tests::FixtureDomains;
        let due = Instant::now() + Duration::from_secs(120);
        let pending = KeyPrefix::new(
            Table::Pending,
            vec![
                Field::String("permission-case".into()),
                Field::String("filed".into()),
            ],
        )
        .expect("pending prefix");
        let first = reader
            .index_page_bounded(
                &pending,
                None,
                &kinds,
                &nested,
                due,
                PageBudget::new(2, |_| false),
            )
            .expect("pending page");
        assert_eq!(first.members.len(), 2);
        assert_eq!(
            first.members[0].request.current["id"],
            format!("{:064x}", 0)
        );
        let continuation = first.continuation.expect("pending continuation");
        let last = reader
            .index_page_bounded(
                &pending,
                Some(&continuation),
                &kinds,
                &nested,
                due,
                PageBudget::new(PAGE_ROWS, |_| false),
            )
            .expect("remaining pending");
        assert_eq!(last.members.len(), 1);
        assert_eq!(last.members[0].request.current["id"], format!("{:064x}", 2));
        assert!(last.continuation.is_none());

        let run = KeyPrefix::new(Table::RunMembers, vec![Field::String("run".into())])
            .expect("run prefix");
        let members = reader
            .index_page_bounded(
                &run,
                None,
                &kinds,
                &nested,
                due,
                PageBudget::new(PAGE_ROWS, |_| false),
            )
            .expect("run members");
        assert_eq!(members.members.len(), 3);
        assert!(
            members
                .members
                .iter()
                .all(|member| member.request.current["run"] == "run")
        );

        let unresolved = KeyPrefix::new(Table::Unresolved, Vec::new()).expect("work prefix");
        let work = reader
            .index_page_bounded(
                &unresolved,
                None,
                &kinds,
                &nested,
                due,
                PageBudget::new(PAGE_ROWS, |_| false),
            )
            .expect("unfinished work");
        assert_eq!(work.members.len(), 1);
        assert_eq!(work.members[0].key.table(), Table::Unresolved);
        assert_eq!(work.members[0].index_value["claim"], true);
        assert_eq!(work.members[0].request.current["id"], format!("{:064x}", 0));
        assert_eq!(work.members[0].request.body, json!({"allowed":true}));
    }

    /// ´test:unit:index-page-continuations-stay-in-their-prefix´
    #[test]
    fn index_page_continuations_stay_in_their_prefix() {
        let (_temp, reader) = indexed_requests();
        let kinds = [Kind {
            name: "permission-case",
            service: false,
            body,
            answer,
        }];
        let nested = super::super::open::tests::FixtureDomains;
        let due = Instant::now() + Duration::from_secs(120);
        let pending = KeyPrefix::new(
            Table::Pending,
            vec![
                Field::String("permission-case".into()),
                Field::String("filed".into()),
            ],
        )
        .expect("pending prefix");
        let requests = KeyPrefix::new(Table::Requests, Vec::new()).expect("request prefix");
        assert!(
            reader
                .index_page(&requests, None, &kinds, &nested, due)
                .is_err()
        );
        let wrong_after = Key::new(Table::Requests, vec![Field::String(format!("{:064x}", 0))])
            .expect("wrong continuation table");
        assert!(
            reader
                .index_page(&pending, Some(&wrong_after), &kinds, &nested, due)
                .is_err()
        );
        let outside = Key::new(
            Table::Pending,
            vec![
                Field::String("permission-case".into()),
                Field::String("marked".into()),
                Field::Unsigned(1),
                Field::String(format!("{:064x}", 0)),
            ],
        )
        .expect("continuation outside prefix");
        assert!(
            reader
                .index_page_bounded(
                    &pending,
                    Some(&outside),
                    &kinds,
                    &nested,
                    due,
                    PageBudget::new(PAGE_ROWS, |_| false),
                )
                .is_err()
        );
    }
}
