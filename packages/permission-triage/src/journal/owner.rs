//! The custody owner's two-phase request protocol. Preview is pure; commit
//! compares its complete preimage while holding the permission journal lock.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use request_core::{Collection, Error, Request, transaction::Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::{CallerRole, Journal, Scope};
use crate::requests::{SNAPSHOT_SCHEMA, failure, kinds};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OwnerInput {
    schema: u32,
    records: Vec<Request>,
    document: Option<Value>,
    id: Option<String>,
    pending: bool,
    now_ns: u64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DeclaredScope {
    kinds: Vec<String>,
    operations: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct NamedPreimage {
    id: String,
    #[serde(deserialize_with = "required_nullable")]
    token: Option<String>,
}

fn required_nullable<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScopedInput {
    schema: u32,
    scope: DeclaredScope,
    preimages: Vec<NamedPreimage>,
    records: Vec<Request>,
    document: Option<Value>,
    id: Option<String>,
    pending: bool,
    now_ns: u64,
    publication: Option<Vec<Request>>,
}

struct TransactionPlan {
    input: OwnerInput,
    scope: Option<DeclaredScope>,
    preimages: Vec<NamedPreimage>,
    scoped_publication: Option<Vec<Request>>,
    bulk: bool,
}

impl TransactionPlan {
    const fn legacy(input: OwnerInput) -> Self {
        Self {
            input,
            scope: None,
            preimages: Vec::new(),
            scoped_publication: None,
            bulk: false,
        }
    }

    fn scoped(input: ScopedInput, bulk: bool) -> Self {
        Self {
            input: OwnerInput {
                schema: input.schema,
                records: input.records,
                document: input.document,
                id: input.id,
                pending: input.pending,
                now_ns: input.now_ns,
            },
            scope: Some(input.scope),
            preimages: input.preimages,
            scoped_publication: input.publication,
            bulk,
        }
    }
}

fn check_bulk_scope(input: &ScopedInput, action: &str, bulk: bool) -> Result<(), Error> {
    if bulk
        && (action != "rewrite-door"
            || input.scope.kinds.len() != 2
            || !input
                .scope
                .kinds
                .iter()
                .any(|kind| kind == "door-before-effect")
            || !input
                .scope
                .kinds
                .iter()
                .any(|kind| kind == "door-after-effect")
            || input.scope.operations.as_slice() != ["rewrite-door"])
    {
        return Err(failure("bulk door selection and operation"));
    }
    Ok(())
}

fn decode_scoped(input: &[u8], action: &str, bulk: bool) -> Result<ScopedInput, Error> {
    let value: Value = serde_json::from_slice(input).map_err(failure)?;
    let fields = [
        "schema",
        "scope",
        "preimages",
        "records",
        "document",
        "id",
        "pending",
        "now_ns",
        "publication",
    ];
    if !value.as_object().is_some_and(|object| {
        object.len() == fields.len() && fields.iter().all(|field| object.contains_key(*field))
    }) {
        return Err(failure("scoped owner envelope fields"));
    }
    let input: ScopedInput = serde_json::from_value(value).map_err(failure)?;
    let allowed = [
        "file",
        "triage",
        "review",
        "adjudicate",
        "claim",
        "complete",
        "withdraw",
        "rewrite-door",
    ];
    if input.schema != 1
        || (action == "rewrite-door" && input.publication.is_none())
        || input.scope.kinds.is_empty()
        || input.scope.operations.is_empty()
        || input.scope.kinds.len() > kinds().len()
        || input.scope.operations.len() > allowed.len()
        || input
            .scope
            .kinds
            .iter()
            .any(|kind| !kinds().iter().any(|known| known.name == kind))
        || input
            .scope
            .operations
            .iter()
            .any(|operation| !allowed.contains(&operation.as_str()))
        || !input
            .scope
            .operations
            .iter()
            .any(|operation| operation == action)
        || input
            .scope
            .kinds
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != input.scope.kinds.len()
        || input
            .scope
            .operations
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != input.scope.operations.len()
        || (!bulk && input.preimages.len() > 4096)
        || input
            .preimages
            .iter()
            .map(|preimage| &preimage.id)
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != input.preimages.len()
        || input.preimages.iter().any(|preimage| {
            !valid_id(&preimage.id)
                || preimage
                    .token
                    .as_ref()
                    .is_some_and(|token| !valid_id(token))
        })
    {
        return Err(failure("scoped owner envelope fields"));
    }
    check_bulk_scope(&input, action, bulk)?;
    Ok(input)
}

fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn valid_run(run: &str) -> bool {
    !run.is_empty()
        && run.len() <= 64
        && run
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && run
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

fn requested_ids(plan: &TransactionPlan) -> std::collections::BTreeSet<&str> {
    let mut ids = std::collections::BTreeSet::new();
    for row in &plan.input.records {
        ids.insert(row.id.as_str());
    }
    if let Some(id) = &plan.input.id {
        ids.insert(id.as_str());
    }
    if let Some(document) = &plan.input.document {
        if let Some(id) = document["id"].as_str() {
            ids.insert(id);
        }
        if let Some(items) = document["items"].as_array() {
            for item in items {
                if let Some(id) = item["id"].as_str() {
                    ids.insert(id);
                }
            }
        }
    }
    if let Some(candidates) = &plan.scoped_publication {
        for row in candidates {
            ids.insert(row.id.as_str());
        }
    }
    ids
}

fn decode(input: &[u8]) -> Result<OwnerInput, Error> {
    let value: Value = serde_json::from_slice(input).map_err(failure)?;
    let fields = ["schema", "records", "document", "id", "pending", "now_ns"];
    if !value.as_object().is_some_and(|object| {
        object.len() == fields.len() && fields.iter().all(|field| object.contains_key(*field))
    }) {
        return Err(failure("owner envelope fields"));
    }
    let input: OwnerInput = serde_json::from_value(value).map_err(failure)?;
    if input.schema != 1 {
        return Err(failure("owner envelope schema"));
    }
    Ok(input)
}

fn merge(collection: &mut Collection, records: Vec<Request>) -> Result<(), Error> {
    let supplied = Collection {
        schema: 1,
        revision: 0,
        requests: records,
    };
    supplied.validate(&kinds())?;
    let mut positions = collection
        .requests
        .iter()
        .enumerate()
        .map(|(index, row)| (row.id.clone(), index))
        .collect::<BTreeMap<_, _>>();
    for request in supplied.requests {
        if request.kind == "gateway-proposal" {
            let filed = Request::filed(
                request.id.clone(),
                request.kind.clone(),
                request.body.clone(),
                request.worker.clone(),
                request.run.clone(),
                request.filed_ns,
            );
            if request != filed {
                return Err(failure(
                    "gateway filing cannot supply a decision or service state",
                ));
            }
            if let Some(old) = positions
                .get(&request.id)
                .map(|index| collection.requests.get(*index).expect("indexed row"))
            {
                if old.body != request.body
                    || old.worker != request.worker
                    || old.run != request.run
                    || old.filed_ns != request.filed_ns
                {
                    return Err(Error::new("requests-conflict", &request.id));
                }
            } else {
                positions.insert(request.id.clone(), collection.requests.len());
                collection.requests.push(request);
            }
            continue;
        }
        if !matches!(
            request.kind.as_str(),
            "door-before-effect" | "door-after-effect"
        ) {
            return Err(failure("custody owner supplied a foreign kind"));
        }
        if let Some(old) = positions
            .get(&request.id)
            .map(|index| collection.requests.get_mut(*index).expect("indexed row"))
        {
            let mut comparison = request.clone();
            comparison.body = old.body.clone();
            comparison.waiter_gone = old.waiter_gone;
            if comparison != *old || (old.waiter_gone && !request.waiter_gone) {
                return Err(Error::new("requests-conflict", &request.id));
            }
            *old = request;
        } else {
            positions.insert(request.id.clone(), collection.requests.len());
            collection.requests.push(request);
        }
    }
    Ok(())
}

fn apply(collection: &mut Collection, action: &str, input: &OwnerInput) -> Result<Value, Error> {
    if action == "rewrite-door" {
        if input.pending
            || input.id.is_some()
            || input.document.is_some()
            || !input.records.is_empty()
        {
            return Err(failure("door rewrite envelope fields"));
        }
        collection.revision = collection
            .revision
            .checked_add(1)
            .ok_or_else(|| failure("revision exhausted"))?;
        return Ok(json!({"rewritten":true}));
    }
    if action == "file" {
        if input.pending
            || input.id.is_some()
            || input.document.is_some()
            || input
                .records
                .iter()
                .any(|row| row.kind != "gateway-proposal")
        {
            return Err(failure("gateway filing envelope fields"));
        }
        collection.revision = collection
            .revision
            .checked_add(1)
            .ok_or_else(|| failure("revision exhausted"))?;
        return Ok(json!({"filed":input.records.len()}));
    }
    if !matches!(action, "claim" | "complete" | "withdraw") {
        return crate::requests::apply(
            collection,
            action,
            input.document.as_ref(),
            input.id.as_deref(),
            input.pending,
            input.now_ns,
        );
    }
    if input.pending || input.id.is_some() {
        return Err(failure("service envelope fields"));
    }
    let document = input
        .document
        .as_ref()
        .ok_or_else(|| failure("service document absent"))?;
    let fields: &[&str] = match action {
        "claim" => &["schema", "id", "claim"],
        "complete" => &["schema", "id", "claim", "result"],
        _ => &["schema", "id"],
    };
    if document["schema"] != 1
        || !document.as_object().is_some_and(|object| {
            object.len() == fields.len() && fields.iter().all(|field| object.contains_key(*field))
        })
    {
        return Err(failure("service document fields"));
    }
    let id = document["id"]
        .as_str()
        .ok_or_else(|| failure("service id absent"))?;
    if !collection.requests.iter().any(|row| {
        row.id == id && matches!(row.kind.as_str(), "door-before-effect" | "gateway-proposal")
    }) {
        return Err(Error::new("requests-kind", id));
    }
    let result = match action {
        "claim" => {
            json!({"claimed":collection.claim(id, document["claim"].as_str().ok_or_else(|| failure("claim absent"))?)?})
        }
        "complete" => {
            collection.complete(
                id,
                document["claim"]
                    .as_str()
                    .ok_or_else(|| failure("claim absent"))?,
                document["result"].clone(),
            )?;
            json!({"completed":true})
        }
        _ => {
            collection.waiter_gone(id)?;
            json!({"waiter_gone":true})
        }
    };
    collection.revision = collection
        .revision
        .checked_add(1)
        .ok_or_else(|| failure("revision exhausted"))?;
    collection.validate(&kinds())?;
    Ok(result)
}

fn scoped_publication(next: &mut Collection, candidates: &[Request]) -> Result<(), Error> {
    let mut seen = std::collections::BTreeSet::new();
    let positions = next
        .requests
        .iter()
        .enumerate()
        .map(|(position, row)| (row.id.as_str().to_owned(), position))
        .collect::<BTreeMap<_, _>>();
    for candidate in candidates {
        if !seen.insert(&candidate.id) {
            return Err(failure("duplicate scoped publication"));
        }
        let current = positions
            .get(&candidate.id)
            .and_then(|position| next.requests.get_mut(*position))
            .ok_or_else(|| Error::new("requests-conflict", &candidate.id))?;
        if !matches!(
            current.kind.as_str(),
            "door-before-effect" | "door-after-effect"
        ) || current.body.get("source_id") != candidate.body.get("source_id")
        {
            return Err(Error::new("requests-conflict", &candidate.id));
        }
        let mut comparison = candidate.clone();
        comparison.body = current.body.clone();
        if comparison != *current {
            return Err(failure(
                "scoped publication changes the evaluated transition",
            ));
        }
        current.body = candidate.body.clone();
    }
    next.validate(&kinds())?;
    Ok(())
}

fn gateway_authority(
    journal: &Journal,
    caller: &CallerRole,
    action: &str,
    before: &Collection,
    next: &Collection,
) -> Result<(), Error> {
    let sources = by_id(before);
    for row in next
        .requests
        .iter()
        .filter(|row| row.kind == "gateway-proposal")
    {
        let old = sources.get(row.id.as_str()).copied();
        let judgement_changed = old.is_some_and(|old| {
            (matches!(action, "triage" | "review" | "adjudicate") && old != row)
                || old.decision != row.decision
                || old.review != row.review
                || old.review_history != row.review_history
        });
        if judgement_changed
            && (!caller.is_orchestrator()
                || caller
                    .entry()
                    .and_then(crate::role::RegistryEntry::state_root)
                    != journal.registered_root.as_deref()
                || row.body.get("loop_name").and_then(Value::as_str) != caller.loop_name())
        {
            return Err(Error::new("requests-authority", &row.id));
        }
    }
    Ok(())
}

// Callers supply collections admitted by the collection reader or evaluator.
fn by_id(collection: &Collection) -> BTreeMap<&str, &Request> {
    collection
        .requests
        .iter()
        .map(|row| (row.id.as_str(), row))
        .collect()
}

#[derive(Serialize)]
struct AnsweredRow<'a> {
    id: &'a str,
    token: Option<String>,
    record: Option<&'a Request>,
}

/// Bind canonical JSON bytes of a complete validated row with SHA-256.
///
/// The domain prefix is the ASCII bytes `superloop-request-preimage-v1` and a
/// zero byte. The journal's current validated row is the trusted comparison;
/// the caller's token grants no authority. A full digest protects this content
/// precondition against substitution as required by
/// (´[TOOLS-def:digests:binding]´) and
/// (´[TOOLS-rule:digests:full-digest-justification]´).
fn row_token(row: &Request) -> Result<String, Error> {
    let bytes =
        serde_json::to_vec(&serde_json::to_value(row).map_err(failure)?).map_err(failure)?;
    let mut digest = Sha256::new();
    digest.update(b"superloop-request-preimage-v1\0");
    digest.update(&bytes);
    let mut token = String::with_capacity(64);
    for byte in digest.finalize() {
        write!(&mut token, "{byte:02x}").map_err(failure)?;
    }
    Ok(token)
}

fn answered<'a>(id: &'a str, row: Option<&'a Request>) -> Result<AnsweredRow<'a>, Error> {
    Ok(AnsweredRow {
        id,
        token: row.map(row_token).transpose()?,
        record: row,
    })
}

fn scoped_answer(
    scope: &DeclaredScope,
    preimages: &[NamedPreimage],
    sources: &BTreeMap<&str, &Request>,
    before: &Collection,
    next: &Collection,
    result: &Value,
) -> Result<Value, Error> {
    let named = preimages
        .iter()
        .map(|preimage| preimage.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let changed = next
        .requests
        .iter()
        .filter(|row| sources.get(row.id.as_str()).copied() != Some(*row))
        .map(|row| {
            if !named.contains(row.id.as_str()) || !scope.kinds.contains(&row.kind) {
                return Err(failure("scoped change exceeds named preimages or kinds"));
            }
            answered(&row.id, Some(row))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let before_rows = before
        .requests
        .iter()
        .filter(|row| named.contains(row.id.as_str()))
        .collect::<Vec<_>>();
    let before_tokens = preimages
        .iter()
        .map(|preimage| {
            let token = sources
                .get(preimage.id.as_str())
                .map(|row| row_token(row))
                .transpose()?;
            Ok(json!({"id":preimage.id,"token":token}))
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(
        json!({"schema":1,"revision":next.revision,"before_rows":before_rows,"before_tokens":before_tokens,"rows":changed,"result":result}),
    )
}

fn bulk_answer(
    scope: &DeclaredScope,
    preimages: &[NamedPreimage],
    sources: &BTreeMap<&str, &Request>,
    before: &Collection,
    next: &Collection,
    result: &Value,
) -> Result<Value, Error> {
    let mut answer = scoped_answer(scope, preimages, sources, before, next, result)?;
    let selection = before
        .requests
        .iter()
        .filter(|row| {
            matches!(
                row.kind.as_str(),
                "door-before-effect" | "door-after-effect"
            )
        })
        .map(|row| answered(&row.id, Some(row)))
        .collect::<Result<Vec<_>, _>>()?;
    let object = answer
        .as_object_mut()
        .ok_or_else(|| failure("bulk answer object"))?;
    object.remove("before_rows");
    object.remove("before_tokens");
    object.insert(
        "selection".to_owned(),
        serde_json::to_value(selection).map_err(failure)?,
    );
    Ok(answer)
}

fn check_bulk_membership(saved: &Collection, preimages: &[NamedPreimage]) -> Result<(), Error> {
    let selected = saved
        .requests
        .iter()
        .filter(|row| {
            matches!(
                row.kind.as_str(),
                "door-before-effect" | "door-after-effect"
            )
        })
        .map(|row| row.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let named = preimages
        .iter()
        .map(|row| row.id.as_str())
        .collect::<std::collections::BTreeSet<_>>();
    if selected != named {
        return Err(Error::new(
            "requests-conflict",
            "bulk door membership changed",
        ));
    }
    Ok(())
}

fn check_bulk_size_with_caps(
    answer: &Value,
    published: &[u8],
    selected: usize,
    answer_cap: u64,
    replacement_cap: u64,
) -> Result<(), Error> {
    let answer_bytes = serde_json::to_vec(answer).map_err(failure)?.len();
    let replacement_bytes = published.len();
    if answer_bytes as u64 > answer_cap || replacement_bytes as u64 > replacement_cap {
        return Err(Error::new(
            "requests-bulk-size",
            format!(
                "selected={selected} answer bytes={answer_bytes} cap={answer_cap} replacement bytes={replacement_bytes} cap={replacement_cap}; no row changed"
            ),
        ));
    }
    Ok(())
}

fn check_bulk_size(answer: &Value, published: &[u8], selected: usize) -> Result<(), Error> {
    check_bulk_size_with_caps(
        answer,
        published,
        selected,
        request_core::OWNER_INPUT_CAP,
        request_core::COLLECTION_STORAGE_CAP,
    )
}

fn check_scoped_records(plan: &TransactionPlan) -> Result<(), Error> {
    if let Some(scope) = &plan.scope
        && plan
            .input
            .records
            .iter()
            .any(|row| !scope.kinds.contains(&row.kind))
    {
        return Err(failure("scoped records exceed declared kinds"));
    }
    Ok(())
}

fn check_scoped_ids(plan: &TransactionPlan) -> Result<(), Error> {
    if plan.scope.is_some() {
        let named = plan
            .preimages
            .iter()
            .map(|preimage| preimage.id.as_str())
            .collect::<std::collections::BTreeSet<_>>();
        if requested_ids(plan).iter().any(|id| !named.contains(id)) {
            return Err(failure("scoped request lacks a named preimage"));
        }
    }
    Ok(())
}

fn check_named_preimages(
    sources: &BTreeMap<&str, &Request>,
    preimages: &[NamedPreimage],
) -> Result<(), Error> {
    for preimage in preimages {
        let current = sources
            .get(preimage.id.as_str())
            .copied()
            .map(row_token)
            .transpose()?;
        if current != preimage.token {
            return Err(Error::new("requests-conflict", &preimage.id));
        }
    }
    Ok(())
}

fn permission_authority(
    journal: &Journal,
    caller: &CallerRole,
    before: &Collection,
    next: &Collection,
) -> Result<(), Error> {
    let sources = by_id(before);
    // Permission records stay behind the established caller and scope checks,
    // even when a door-owning process transports the transaction.
    for row in next
        .requests
        .iter()
        .filter(|row| row.kind == "permission-case")
    {
        if sources.get(row.id.as_str()).copied() != Some(row)
            && (!caller.is_orchestrator()
                || caller
                    .entry()
                    .and_then(crate::role::RegistryEntry::state_root)
                    != journal.registered_root.as_deref()
                || row.body.get("scope").and_then(Value::as_str) != Some("loop")
                || row.body.get("loop_name").and_then(Value::as_str) != caller.loop_name())
        {
            return Err(Error::new("requests-authority", &row.id));
        }
    }
    Ok(())
}

fn append_dispositions(
    published: &mut Vec<u8>,
    saved: &Collection,
    next: &Collection,
    caller: &CallerRole,
) -> Result<(), Error> {
    let sources = by_id(saved);
    for row in next
        .requests
        .iter()
        .filter(|row| row.kind == "permission-case" && row.decision.is_some())
    {
        if sources
            .get(row.id.as_str())
            .is_some_and(|old| old.decision.is_none())
        {
            published.extend(
                serde_json::to_vec(&super::requests::disposition(row, caller)?).map_err(failure)?,
            );
            published.push(b'\n');
        }
    }
    Ok(())
}

fn publication_bytes(
    bytes: &[u8],
    saved: &Collection,
    next: &Collection,
    caller: &CallerRole,
) -> Result<Vec<u8>, Error> {
    let mut published = super::requests::publication_base(bytes)?;
    append_dispositions(&mut published, saved, next, caller)?;
    published.extend(
        serde_json::to_vec(&json!({"schema":SNAPSHOT_SCHEMA,"collection":next}))
            .map_err(failure)?,
    );
    published.push(b'\n');
    Ok(published)
}

impl super::ReviewJournal {
    /// Read only named validated requests, including distinct absent answers.
    ///
    /// # Errors
    /// Refuses an invalid collection or duplicate and malformed identities.
    pub fn owner_rows(&self, ids: &[String]) -> Result<Value, Error> {
        if ids.len() > 4096
            || ids.iter().any(|id| !valid_id(id))
            || ids.iter().collect::<std::collections::BTreeSet<_>>().len() != ids.len()
        {
            return Err(failure("named request identities"));
        }
        let collection = self.owner_read()?;
        let index = by_id(&collection);
        let rows = ids
            .iter()
            .map(|id| answered(id, index.get(id.as_str()).copied()))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"schema":1,"revision":collection.revision,"rows":rows}))
    }

    /// Read the validated pending set without exporting terminal history.
    ///
    /// # Errors
    /// Refuses an invalid collection or a row that cannot be encoded.
    pub fn owner_pending(&self) -> Result<Value, Error> {
        let collection = self.owner_read()?;
        let rows = collection
            .requests
            .iter()
            .filter(|row| row.state.pending())
            .map(|row| answered(&row.id, Some(row)))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"schema":1,"revision":collection.revision,"rows":rows}))
    }

    /// Return door requests for the named live run inventory only.
    ///
    /// # Errors
    /// Refuses malformed run selectors or an invalid stored collection.
    pub fn owner_door_rows(&self, runs: &[String]) -> Result<Value, Error> {
        if runs.len() > 512
            || runs.iter().any(|run| !valid_run(run))
            || runs.iter().collect::<std::collections::BTreeSet<_>>().len() != runs.len()
        {
            return Err(failure("door run selectors"));
        }
        let collection = self.owner_read()?;
        let selected = runs
            .iter()
            .map(String::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        let rows = collection
            .requests
            .iter()
            .filter(|row| row.kind.starts_with("door-") && selected.contains(row.run.as_str()))
            .collect::<Vec<_>>();
        let tokens = rows
            .iter()
            .map(|row| row_token(row))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"schema":1,"revision":collection.revision,"rows":rows,"tokens":tokens}))
    }

    /// Return proposals for one gateway, optionally limited to pending rows.
    ///
    /// # Errors
    /// Refuses a malformed gateway identity or an invalid stored collection.
    pub fn owner_gateway_rows(
        &self,
        gateway_id: &str,
        loop_name: &str,
        pending_only: bool,
    ) -> Result<Value, Error> {
        if !valid_id(gateway_id) {
            return Err(failure("gateway identity"));
        }
        let collection = self.owner_read()?;
        let rows = collection
            .requests
            .iter()
            .filter(|row| {
                row.kind == "gateway-proposal"
                    && row.body.get("gateway_id").and_then(Value::as_str) == Some(gateway_id)
                    && row.body.get("loop_name").and_then(Value::as_str) == Some(loop_name)
                    && (!pending_only || row.state.pending())
            })
            .collect::<Vec<_>>();
        Ok(json!({"schema":1,"revision":collection.revision,"rows":rows}))
    }

    /// Return the complete door selection for one guarded run inspection.
    ///
    /// # Errors
    /// Refuses an invalid run, collection or answer exceeding the transport cap.
    pub fn owner_run_rows(&self, run: &str) -> Result<Value, Error> {
        if !valid_run(run) {
            return Err(failure("door run selector"));
        }
        let collection = self.owner_read()?;
        let rows = collection
            .requests
            .iter()
            .filter(|row| row.run == run && row.kind.starts_with("door-"))
            .collect::<Vec<_>>();
        let selected = rows.len();
        let answer = json!({"schema":1,"revision":collection.revision,"complete":true,
            "selected":selected,"rows":rows});
        let bytes = serde_json::to_vec(&answer).map_err(failure)?.len();
        if bytes as u64 > request_core::OWNER_INPUT_CAP {
            return Err(Error::new(
                "requests-run-size",
                format!(
                    "selected={} answer bytes={bytes} exceeds cap={}",
                    selected,
                    request_core::OWNER_INPUT_CAP
                ),
            ));
        }
        Ok(answer)
    }

    /// Return the door rows covered by an explicit history rewrite.
    ///
    /// # Errors
    /// Refuses an invalid stored collection or an unencodable row.
    pub fn owner_rewrite_rows(&self) -> Result<Value, Error> {
        let collection = self.owner_read()?;
        let rows = collection
            .requests
            .iter()
            .filter(|row| {
                matches!(
                    row.kind.as_str(),
                    "door-before-effect" | "door-after-effect"
                )
            })
            .map(|row| answered(&row.id, Some(row)))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(json!({"schema":1,"revision":collection.revision,"rows":rows}))
    }

    /// Export the common record for its custody owner without modifying state.
    ///
    /// # Errors
    /// Refuses unsafe or inconsistent journal records.
    pub fn owner_read(&self) -> Result<Collection, Error> {
        super::requests::collection(&self.journal.request_bytes()?)
    }

    /// Preview one owner transaction without taking a write lock.
    ///
    /// # Errors
    /// Refuses the same invalid inputs and authority as a changing transaction.
    pub fn owner_preview(
        &self,
        caller: &CallerRole,
        action: &str,
        input: &[u8],
    ) -> Result<Value, Error> {
        self.journal.owner_transaction(caller, action, input)
    }

    /// Preview a named batch without taking the transaction lock.
    ///
    /// # Errors
    /// Refuses an invalid scope or domain transition; the commit checks named values.
    pub fn owner_scoped_preview(
        &self,
        caller: &CallerRole,
        action: &str,
        input: &[u8],
    ) -> Result<Value, Error> {
        self.journal
            .owner_scoped_transaction(caller, action, input, false)
    }

    /// Preview a complete selected door rewrite without taking the transaction lock.
    ///
    /// # Errors
    /// Refuses stale selected values, changed membership or invalid publication.
    pub fn owner_bulk_preview(
        &self,
        caller: &CallerRole,
        action: &str,
        input: &[u8],
    ) -> Result<Value, Error> {
        self.journal
            .owner_bulk_transaction(caller, action, input, false)
    }
}

impl Journal {
    /// Evaluate or publish a named batch with only affected rows in its answer.
    /// The request lock and the existing journal transaction remain the custody
    /// authority; scope restricts the requested work and grants no caller role.
    ///
    /// # Errors
    /// Refuses stale named preimages, undeclared changes, domain or authority
    /// failures and failed publication without changing any batch member.
    pub fn owner_scoped_transaction(
        &self,
        caller: &CallerRole,
        action: &str,
        input: &[u8],
        commit: bool,
    ) -> Result<Value, Error> {
        let plan = TransactionPlan::scoped(decode_scoped(input, action, false)?, false);
        self.owner_transaction_plan(caller, action, &plan, commit)
    }

    /// Preview or atomically apply a complete selected door rewrite.
    ///
    /// # Errors
    /// Refuses a changed selection, a stale selected row or any invalid or
    /// oversized replacement before writing the request collection.
    pub fn owner_bulk_transaction(
        &self,
        caller: &CallerRole,
        action: &str,
        input: &[u8],
        commit: bool,
    ) -> Result<Value, Error> {
        if input.len() as u64 > request_core::OWNER_INPUT_CAP {
            return Err(failure(format!(
                "bulk input bytes={} exceeds cap={}",
                input.len(),
                request_core::OWNER_INPUT_CAP
            )));
        }
        let plan = TransactionPlan::scoped(decode_scoped(input, action, true)?, true);
        self.owner_transaction_plan(caller, action, &plan, commit)
    }

    /// Preview the custody owner's common transaction without changing the store.
    ///
    /// # Errors
    /// Refuses unvalidated kinds and authority failures.
    pub fn owner_transaction(
        &self,
        caller: &CallerRole,
        action: &str,
        input: &[u8],
    ) -> Result<Value, Error> {
        let plan = TransactionPlan::legacy(decode(input)?);
        self.owner_transaction_plan(caller, action, &plan, false)
    }

    fn owner_transaction_plan(
        &self,
        caller: &CallerRole,
        action: &str,
        plan: &TransactionPlan,
        commit: bool,
    ) -> Result<Value, Error> {
        if self.scope != Scope::Loop || self.registered_root.is_none() {
            return Err(failure("owner transaction requires registered loop"));
        }
        let input = &plan.input;
        check_scoped_records(plan)?;
        let directory = self.request_directory()?;
        let _lock = if commit {
            Some(super::request_lock::acquire(&directory, self)?)
        } else {
            None
        };
        let snapshot =
            request_core::transaction::snapshot(&directory, super::journal_filename(self.scope))?;
        let bytes = snapshot
            .as_ref()
            .map(request_core::transaction::Snapshot::bytes)
            .unwrap_or_default();
        let saved = super::requests::collection(bytes)?;
        let sources = by_id(&saved);
        if plan.bulk {
            check_bulk_membership(&saved, &plan.preimages)?;
        }
        // A scoped preview answers the current named tokens; only publication
        // treats them as preconditions. Bulk previews retain their complete
        // selected preimage check along with the membership check above.
        if commit || plan.bulk {
            check_named_preimages(&sources, &plan.preimages)?;
        }
        let mut before = saved.clone();
        merge(&mut before, input.records.clone())?;
        let mut next = before.clone();
        let result = apply(&mut next, action, input)?;
        if action == "file" && before == saved {
            next.revision = saved.revision;
        }
        if let Some(candidates) = &plan.scoped_publication {
            scoped_publication(&mut next, candidates)?;
        }
        check_scoped_ids(plan)?;
        gateway_authority(self, caller, action, &before, &next)?;
        permission_authority(self, caller, &before, &next)?;
        if commit && matches!(action, "status" | "list") {
            return Err(failure("read command cannot commit"));
        }
        let answer = if let Some(scope) = &plan.scope {
            if plan.bulk {
                bulk_answer(scope, &plan.preimages, &sources, &before, &next, &result)?
            } else {
                scoped_answer(scope, &plan.preimages, &sources, &before, &next, &result)?
            }
        } else {
            json!({"schema":1,"before":before,"collection":next,"result":result})
        };
        let published = if plan.bulk || (commit && next != saved) {
            Some(publication_bytes(bytes, &saved, &next, caller)?)
        } else {
            None
        };
        if plan.bulk {
            check_bulk_size(
                &answer,
                published
                    .as_deref()
                    .ok_or_else(|| failure("bulk publication absent"))?,
                plan.preimages.len(),
            )?;
        }
        if commit && next != saved {
            let mut transaction = Transaction::open(
                &directory,
                super::journal_filename(self.scope),
                ".requests-transaction.lock",
            )?;
            if !transaction.matches_snapshot(&snapshot) {
                return Err(failure("journal identity changed under owner lock"));
            }
            transaction.replace(
                published
                    .as_deref()
                    .ok_or_else(|| failure("changed publication absent"))?,
            )?;
        }
        Ok(answer)
    }
}

#[cfg(test)]
#[path = "owner_index_tests.rs"]
mod index_tests;

#[cfg(test)]
mod token_tests {
    use super::*;

    /// ´test:unit:owner-preimage-token-binds-complete-validated-row´
    #[test]
    fn owner_preimage_token_binds_complete_validated_row() {
        let row = Request::filed(
            "a".repeat(64),
            "door-before-effect".to_owned(),
            json!({"source_id":"run:a","record":{"fraction":0.125,"id":"run:a"}}),
            "worker".to_owned(),
            "run".to_owned(),
            0,
        );
        Collection {
            schema: 1,
            revision: 0,
            requests: vec![row.clone()],
        }
        .validate(&kinds())
        .expect("validated example");
        let declared = serde_json::to_vec(&row).expect("declared bytes");
        let canonical = serde_json::to_vec(&serde_json::to_value(&row).expect("value"))
            .expect("canonical bytes");
        assert_ne!(declared, canonical, "fixture distinguishes field order");
        assert_eq!(canonical.len(), 365);
        assert_eq!(
            row_token(&row).expect("token"),
            "32a4b84f83f04e436d0b1ae0b739ce391bc435c85a4410936cf4a1cc01682299"
        );
    }

    /// ´test:unit:bulk-selection-refuses-a-removed-selected-row´
    #[test]
    fn bulk_selection_refuses_a_removed_selected_row() {
        let saved = Collection {
            schema: 1,
            revision: 1,
            requests: Vec::new(),
        };
        let selected = vec![NamedPreimage {
            id: "a".repeat(64),
            token: Some("b".repeat(64)),
        }];
        let error = check_bulk_membership(&saved, &selected).expect_err("removed member");
        assert_eq!(error.class, "requests-conflict");
        assert_eq!(error.detail, "bulk door membership changed");
    }

    /// ´test:unit:bulk-size-refuses-answer-and-replacement-before-publication´
    #[test]
    fn bulk_size_refuses_answer_and_replacement_before_publication() {
        let answer = json!({"schema":1,"selection":[]});
        let next = Collection {
            schema: 1,
            revision: 1,
            requests: Vec::new(),
        };
        let answer_bytes = serde_json::to_vec(&answer).expect("answer bytes").len() as u64;
        let retained = b"{\"schema\":\"permission-case\",\"event_id\":\"retained\"}\n";
        let published = publication_bytes(retained, &next, &next, &CallerRole::Unknown)
            .expect("publication with retained permission");
        let snapshot_only = publication_bytes(&[], &next, &next, &CallerRole::Unknown)
            .expect("snapshot without retained permission");
        let replacement_bytes = published.len() as u64;
        assert!(replacement_bytes > snapshot_only.len() as u64);
        assert_eq!(
            check_bulk_size_with_caps(&answer, &published, 0, answer_bytes - 1, replacement_bytes)
                .expect_err("answer cap")
                .class,
            "requests-bulk-size"
        );
        assert_eq!(
            check_bulk_size_with_caps(
                &answer,
                &published,
                0,
                answer_bytes,
                snapshot_only.len() as u64,
            )
            .expect_err("replacement cap")
            .class,
            "requests-bulk-size"
        );
        check_bulk_size_with_caps(&answer, &published, 0, answer_bytes, replacement_bytes)
            .expect("at both bounds");
    }
}
