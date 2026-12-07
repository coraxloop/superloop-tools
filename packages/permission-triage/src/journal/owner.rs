//! The custody owner's two-phase request protocol. Preview is pure; commit
//! compares its complete preimage while holding the permission journal lock.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::{Duration, Instant};

use request_core::serial::{ApprovalStep, ApprovalVisit, CheckedRequest, Mutation};
use request_core::serial::{
    DomainValue, Field, Key, KeyPrefix, KindSchemas, NestedSchemas, PermissionEscalation,
    PermissionFollowup, PermissionFollowupKind, ReadOpened, Table,
};
use request_core::{Collection, Error, Request, transaction::Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};

use super::{CallerRole, Journal, Scope};
use crate::requests::{AddressedQuery, SNAPSHOT_SCHEMA, failure, kinds};

mod service;
mod stage;
pub use stage::OwnerStage;

/// Keep permission-event meaning with the journal owner while another domain
/// supplies validation for its own nested request values.
struct PermissionEvidence<'a> {
    nested: &'a dyn NestedSchemas,
}

impl NestedSchemas for PermissionEvidence<'_> {
    fn kind(&self, name: &str) -> Option<bool> {
        self.nested.kind(name)
    }

    fn valid(&self, domain: DomainValue<'_>, value: &Value) -> bool {
        if matches!(domain, DomainValue::PermissionJournal) {
            value
                .as_object()
                .is_some_and(|object| super::validate_record(object).is_ok())
        } else {
            self.nested.valid(domain, value)
        }
    }

    fn body(&self, kind: &str, body: &Value) -> bool {
        self.nested.body(kind, body)
    }

    fn answer(&self, kind: &str, body: &Value, answer: &Value) -> bool {
        self.nested.answer(kind, body, answer)
    }

    fn door_class(&self, kind: &str, body: &Value) -> Option<String> {
        self.nested.door_class(kind, body)
    }

    fn permission_escalation(
        &self,
        journal: &Value,
    ) -> Result<Option<PermissionEscalation>, Error> {
        let object = journal
            .as_object()
            .ok_or_else(|| Error::new("request-store-schema", "permission journal object"))?;
        super::validate_record(object)
            .map_err(|error| Error::new("request-store-schema", error.to_string()))?;
        if journal["event"] != "escalated" {
            return Ok(None);
        }
        let event_id = journal["event_id"]
            .as_str()
            .ok_or_else(|| Error::new("request-store-schema", "escalation event identity"))?;
        Ok(Some(PermissionEscalation {
            event_id: event_id.to_owned(),
            canonical_request_id: request_core::request_id(event_id.as_bytes()),
        }))
    }

    fn permission_followup(&self, journal: &Value) -> Result<Option<PermissionFollowup>, Error> {
        let object = journal
            .as_object()
            .ok_or_else(|| Error::new("request-store-schema", "permission journal object"))?;
        super::validate_record(object)
            .map_err(|error| Error::new("request-store-schema", error.to_string()))?;
        let kind = match journal["event"].as_str() {
            Some("disposition") => PermissionFollowupKind::Disposition {
                eligible: journal["outcome"] == "adjudicated-approved"
                    && journal["adjudicator_role"] == "orchestrator"
                    && journal["source_scope"] == "loop",
            },
            Some("approval-consumed") => PermissionFollowupKind::Consumption,
            _ => return Ok(None),
        };
        let event_id = journal["event_id"]
            .as_str()
            .ok_or_else(|| Error::new("request-store-schema", "followup event identity"))?;
        Ok(Some(PermissionFollowup {
            event_id: event_id.to_owned(),
            canonical_request_id: request_core::request_id(event_id.as_bytes()),
            kind,
        }))
    }

    fn permission_correlates(
        &self,
        source: &Value,
        disposition: &Value,
        consumption: Option<&Value>,
    ) -> Result<(), Error> {
        let (Some(source), Some(disposition)) = (source.as_object(), disposition.as_object())
        else {
            return Err(Error::new(
                "request-store-schema",
                "permission correlation objects",
            ));
        };
        if !super::disposition_matches_source(disposition, source) {
            return Err(Error::new(
                "requests-permission",
                "approval disposition correlation mismatch",
            ));
        }
        if let Some(consumption) = consumption {
            let consumption = consumption
                .as_object()
                .ok_or_else(|| Error::new("request-store-schema", "approval consumption object"))?;
            if !super::consumption_matches_source(consumption, source) {
                return Err(Error::new(
                    "requests-permission",
                    "approval consumption correlation mismatch",
                ));
            }
        }
        Ok(())
    }
}

fn addressed_cursor(key: &Key) -> Result<String, Error> {
    let mut text = String::new();
    for byte in key.encode() {
        write!(&mut text, "{byte:02x}").map_err(failure)?;
    }
    Ok(text)
}

fn addressed_after(cursor: Option<String>, prefix: &KeyPrefix) -> Result<Option<Key>, Error> {
    cursor
        .map(|cursor| {
            let (pairs, remainder) = cursor.as_bytes().as_chunks::<2>();
            if !remainder.is_empty() {
                return Err(failure("addressed continuation"));
            }
            let bytes = pairs
                .iter()
                .map(|pair| {
                    let pair = std::str::from_utf8(pair).map_err(failure)?;
                    u8::from_str_radix(pair, 16).map_err(failure)
                })
                .collect::<Result<Vec<_>, _>>()?;
            let key = Key::decode(prefix.table(), &bytes)
                .map_err(|_| failure("addressed continuation"))?;
            let (lower, upper) = prefix.bounds();
            if bytes < lower || bytes >= upper {
                return Err(failure("addressed continuation outside selection"));
            }
            Ok(key)
        })
        .transpose()
}

fn addressed_record(row: &request_core::serial::CheckedRequest) -> Value {
    json!({"current":row.current,"body":row.body,"service_result":row.service_result})
}

/// Answer a closed addressed question from one checked store. Only the
/// permission owner supplies the registered root and the existing domain
/// validators; a requester cannot choose validators to widen a read.
///
/// # Errors
/// Refuses a malformed selector, unavailable or damaged selected state, or an
/// invalid nested domain value. A page never claims complete selection when it
/// carries a continuation.
pub fn addressed_answer(
    read: &ReadOpened,
    nested: &dyn NestedSchemas,
    input: &[u8],
    due: Instant,
) -> Result<Value, Error> {
    let query = crate::requests::parse_addressed_query(input)?;
    let kinds = kinds();
    match query {
        AddressedQuery::Rows { ids } => read.with_scope(due, |scope| {
            let rows = ids
                .iter()
                .map(|id| {
                    let row = scope
                        .request(id, &kinds, nested)?
                        .as_ref()
                        .map(addressed_record);
                    Ok::<_, Error>(json!({"id":id,"record":row}))
                })
                .collect::<Result<Vec<_>, _>>()?;
            Ok(json!({"schema":1,"query":"rows","rows":rows}))
        }),
        AddressedQuery::Pending { cursor } => {
            let prefix = KeyPrefix::new(Table::Pending, vec![])?;
            let after = addressed_after(cursor, &prefix)?;
            let page = read.index_page(&prefix, after.as_ref(), &kinds, nested, due)?;
            let rows: Vec<_> = page
                .members
                .into_iter()
                .map(|member| addressed_record(&member.request))
                .collect();
            let complete = page.continuation.is_none();
            Ok(
                json!({"schema":1,"query":"pending","rows":rows,"complete":complete,
                "cursor":page.continuation.as_ref().map(addressed_cursor).transpose()?}),
            )
        }
        AddressedQuery::RunRows { run, cursor } => {
            let prefix = KeyPrefix::new(Table::RunMembers, vec![Field::String(run)])?;
            let after = addressed_after(cursor, &prefix)?;
            let page = read.index_page(&prefix, after.as_ref(), &kinds, nested, due)?;
            let rows: Vec<_> = page
                .members
                .into_iter()
                .map(|member| addressed_record(&member.request))
                .collect();
            let complete = page.continuation.is_none();
            Ok(
                json!({"schema":1,"query":"run-rows","rows":rows,"complete":complete,
                "cursor":page.continuation.as_ref().map(addressed_cursor).transpose()?}),
            )
        }
        AddressedQuery::History { id, cursor } => {
            let prefix = KeyPrefix::new(Table::History, vec![Field::String(id.clone())])?;
            let after = addressed_after(cursor, &prefix)?;
            if let Some(key) = after.as_ref() {
                let domains = KindSchemas::new(&kinds, nested);
                let exists = read.with_scope(due, |scope| scope.row(key, &domains))?;
                if exists.is_none() {
                    return Err(failure("addressed history continuation absent"));
                }
            }
            let page = read.history_page(&id, after.as_ref(), &kinds, nested, due)?;
            let complete = page.continuation.is_none();
            Ok(
                json!({"schema":1,"query":"history","id":id,"events":page.events,
                "complete":complete,"cursor":page.continuation.as_ref().map(addressed_cursor).transpose()?}),
            )
        }
        AddressedQuery::Operation { operation_id } => read.with_scope(due, |scope| {
            let key = Key::new(Table::Operations, vec![Field::String(operation_id.clone())])?;
            let domains = KindSchemas::new(&kinds, nested);
            let outcome = scope.row(&key, &domains)?;
            Ok(
                json!({"schema":1,"query":"operation","operation_id":operation_id,
                "outcome":outcome}),
            )
        }),
    }
}

// Rehydrate only the checked current row and its latest review. Earlier history
// remains in the engine and is never needed for a current-state transition.
fn checked_request(row: &CheckedRequest) -> Result<Request, Error> {
    let mut current = row
        .current
        .as_object()
        .cloned()
        .ok_or_else(|| failure("checked current shape"))?;
    current.remove("history_tip");
    current.remove("logical_bytes");
    current.insert("body".to_owned(), row.body.clone());
    current.insert(
        "service_result".to_owned(),
        row.service_result.clone().unwrap_or(Value::Null),
    );
    let history = if current.get("review").is_some_and(Value::is_null) {
        Vec::new()
    } else {
        vec![
            current
                .get("review")
                .cloned()
                .ok_or_else(|| failure("checked review absent"))?,
        ]
    };
    current.insert("review_history".to_owned(), Value::Array(history));
    let request: Request = serde_json::from_value(Value::Object(current)).map_err(failure)?;
    request.validate(&kinds())?;
    Ok(request)
}

// Review and adjudication still return the complete common Request result.
// Rebuild only this named request's review list for that explicit answer;
// transitions above use the checked current row and its latest review only.
fn complete_request_result(
    write: &Mutation<'_>,
    next: &Request,
    ordinal: u64,
) -> Result<Value, Error> {
    let mut complete = next.clone();
    complete.review_history.clear();
    for index in 0..=ordinal {
        let key = Key::new(
            Table::History,
            vec![Field::String(next.id.clone()), Field::Unsigned(index)],
        )?;
        let event = write
            .checked_row(&key)?
            .ok_or_else(|| Error::new("request-store-integrity", "named result history absent"))?;
        let review_value = event
            .pointer("/current/review")
            .ok_or_else(|| Error::new("request-store-integrity", "named result review absent"))?;
        if !review_value.is_null() {
            let review: request_core::Review =
                serde_json::from_value(review_value.clone()).map_err(failure)?;
            if complete.review_history.last() != Some(&review) {
                complete.review_history.push(review);
            }
        }
    }
    if complete.review_history.last() != next.review.as_ref() {
        return Err(Error::new(
            "request-store-integrity",
            "named result review differs from current request",
        ));
    }
    complete.validate(&kinds())?;
    serde_json::to_value(complete).map_err(failure)
}

fn stage_run_summary(
    write: &mut Mutation<'_>,
    next: &Request,
    old: Option<&Request>,
) -> Result<(), Error> {
    let run_key = Key::new(Table::Runs, vec![Field::String(next.run.clone())])?;
    let prior_run = write.checked_row(&run_key)?;
    let mut run = prior_run.clone().unwrap_or_else(|| {
        json!({"state":"live","custody":format!(".launch-{}",next.run),
            "live":0,"pending":0,"corrections":0,"unpublished":0,"logical_bytes":0})
    });
    let live_delta = u64::from(old.is_none());
    let old_pending = old.is_some_and(|row| row.state.pending());
    let pending_delta = i64::from(next.state.pending()) - i64::from(old_pending);
    let live = run
        .get("live")
        .and_then(Value::as_u64)
        .and_then(|live| live.checked_add(live_delta))
        .ok_or_else(|| failure("run live count overflow"))?;
    let pending = run
        .get("pending")
        .and_then(Value::as_u64)
        .and_then(|pending| pending.checked_add_signed(pending_delta))
        .ok_or_else(|| failure("run pending count overflow"))?;
    let fields = run
        .as_object_mut()
        .ok_or_else(|| failure("run summary shape"))?;
    fields.insert("live".to_owned(), Value::from(live));
    fields.insert("pending".to_owned(), Value::from(pending));
    write.set_run(&next.run, prior_run.as_ref(), &run)
}

/// Keep a gateway proposal's selected membership with its current state.
///
/// # Errors
/// Refuses a missing gateway identity or an invalid membership change.
fn stage_gateway_membership(
    write: &mut Mutation<'_>,
    old: Option<&Request>,
    next: &Request,
) -> Result<(), Error> {
    if next.kind != "gateway-proposal" {
        return Ok(());
    }
    let loop_name = next
        .body
        .get("loop_name")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::new("request-store-schema", "gateway loop name"))?;
    let gateway_id = next
        .body
        .get("gateway_id")
        .and_then(Value::as_str)
        .ok_or_else(|| Error::new("request-store-schema", "gateway identity"))?;
    if let Some(old) = old
        && old.state != next.state
    {
        write.set_gateway_member(
            loop_name,
            gateway_id,
            old.state.as_str(),
            old.filed_ns,
            &old.id,
            false,
        )?;
    }
    if old.is_none_or(|old| old.state != next.state) {
        write.set_gateway_member(
            loop_name,
            gateway_id,
            next.state.as_str(),
            next.filed_ns,
            &next.id,
            true,
        )?;
    }
    Ok(())
}

/// Stage one owner-validated filing or current-state change through the named
/// request, history, membership and summary writes. The caller retains the
/// transaction until it has staged its operation outcome and commits it.
///
/// # Errors
/// Refuses a changed filing identity, invalid transition or damaged stored row.
fn stage_current_change(
    write: &mut Mutation<'_>,
    before: Option<&CheckedRequest>,
    next: &Request,
    operation_id: &str,
    journal_event: Option<&Value>,
) -> Result<u64, Error> {
    next.validate(&kinds())?;
    let old = before.map(checked_request).transpose()?;
    if let Some(old) = &old
        && (old.id != next.id
            || old.kind != next.kind
            || old.body != next.body
            || old.worker != next.worker
            || old.run != next.run
            || old.filed_ns != next.filed_ns)
    {
        return Err(Error::new("requests-conflict", &next.id));
    }
    let ordinal = before
        .map(|row| {
            row.current
                .get("history_tip")
                .unwrap_or(&Value::Null)
                .as_u64()
                .and_then(|tip| tip.checked_add(1))
                .ok_or_else(|| failure("history ordinal exhausted"))
        })
        .transpose()?
        .unwrap_or(0);
    let mut current = serde_json::to_value(next).map_err(failure)?;
    let fields = current
        .as_object_mut()
        .ok_or_else(|| failure("current projection"))?;
    fields.remove("review_history");
    fields.insert("history_tip".to_owned(), Value::from(ordinal));
    fields.insert("logical_bytes".to_owned(), Value::from(0));
    fields.insert(
        "body".to_owned(),
        before.map_or_else(
            || Value::from("body/0"),
            |row| row.current.get("body").cloned().unwrap_or(Value::Null),
        ),
    );
    let result_role = if next.service_result.as_ref()
        == old
            .as_ref()
            .and_then(|request| request.service_result.as_ref())
    {
        before.map_or(Value::Null, |row| {
            row.current
                .get("service_result")
                .cloned()
                .unwrap_or(Value::Null)
        })
    } else {
        let result = next
            .service_result
            .as_ref()
            .ok_or_else(|| failure("service result cannot be cleared"))?;
        let role = format!("service-result/{ordinal}");
        write.add_payload(&next.id, &role, result)?;
        Value::String(role)
    };
    fields.insert("service_result".to_owned(), result_role);
    if before.is_none() {
        write.add_payload(&next.id, "body/0", &next.body)?;
    }
    write.set_current(&next.id, before.map(|row| &row.current), &current)?;
    let event = json!({"operation_id":operation_id,"previous":ordinal.checked_sub(1),
        "current":current,"journal":journal_event});
    write.append_history(&next.id, ordinal, &event)?;
    stage_gateway_membership(write, old.as_ref(), next)?;
    if old.as_ref().and_then(|row| row.review.as_ref()) != next.review.as_ref()
        && let Some(review) = next.review.as_ref()
    {
        write.add_review_id(&next.id, &review.review_id, ordinal)?;
    }
    if let Some(old) = &old {
        if old.state.pending() {
            write.set_pending(&old.kind, old.state.as_str(), old.filed_ns, &old.id, false)?;
        }
        write.adjust_kind_count(&old.kind, old.state.as_str(), -1)?;
    } else {
        write.add_run_member(&next.run, &next.id)?;
        write.adjust_live_count(1)?;
    }
    if next.state.pending() {
        write.set_pending(
            &next.kind,
            next.state.as_str(),
            next.filed_ns,
            &next.id,
            true,
        )?;
    }
    write.adjust_kind_count(&next.kind, next.state.as_str(), 1)?;
    stage_run_summary(write, next, old.as_ref())?;
    Ok(ordinal)
}

/// A service stage returns one of the existing closed domain results. The
/// result is provisional until the common owner entry commits it.
#[allow(dead_code)] // The service entry consumes this after the module is wired.
#[derive(Debug)]
pub struct StagedServiceAnswer {
    result: ServiceResult,
    newly_acquired: bool,
}

#[allow(dead_code)] // Constructors are used by the subordinate service module.
impl StagedServiceAnswer {
    pub(crate) const fn claimed(newly_acquired: bool) -> Self {
        Self {
            result: ServiceResult::Claimed(newly_acquired),
            newly_acquired,
        }
    }

    pub(crate) const fn completed() -> Self {
        Self {
            result: ServiceResult::Completed,
            newly_acquired: false,
        }
    }

    pub(crate) const fn waiter_gone() -> Self {
        Self {
            result: ServiceResult::WaiterGone,
            newly_acquired: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)] // Converted by the service entry when wired.
enum ServiceResult {
    Claimed(bool),
    Completed,
    WaiterGone,
}

#[allow(dead_code)] // Service results have the same closed forms as the installed helper.
impl ServiceResult {
    fn into_value(self) -> Value {
        match self {
            Self::Claimed(claimed) => json!({"claimed":claimed}),
            Self::Completed => json!({"completed":true}),
            Self::WaiterGone => json!({"waiter_gone":true}),
        }
    }
}

/// The owner validates the command and authority; the subordinate service
/// module supplies only the domain transition within the borrowed stage.
#[allow(dead_code)] // Implemented by the separately owned service module.
pub trait ServiceStager {
    fn stage_service(
        &self,
        stage: &mut OwnerStage<'_, '_>,
        command: &ValidatedServiceCommand,
        before: Option<&CheckedRequest>,
    ) -> Result<StagedServiceAnswer, Error>;
}

/// The closed service document, validated before the stage receives it.
#[allow(dead_code)] // The command is passed to the subordinate service module.
pub struct ValidatedServiceCommand {
    action: ServiceAction,
    id: String,
    claim: Option<String>,
    result: Option<Value>,
    document: Value,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code)] // Door and gateway service commands share this closed selector.
pub enum ServiceAction {
    DoorClaim,
    DoorEffect,
    DoorWithdraw,
    DoorReply,
    GatewayClaim,
    GatewayComplete,
    GatewayWithdraw,
}

impl ServiceAction {
    const fn name(self) -> &'static str {
        match self {
            Self::DoorClaim => "claim",
            Self::DoorEffect => "effect",
            Self::DoorWithdraw => "withdraw",
            Self::DoorReply => "reply",
            Self::GatewayClaim => "gateway-claim",
            Self::GatewayComplete => "gateway-complete",
            Self::GatewayWithdraw => "gateway-withdraw",
        }
    }

    const fn kind(self) -> &'static str {
        match self {
            Self::DoorClaim | Self::DoorEffect | Self::DoorWithdraw | Self::DoorReply => {
                "door-before-effect"
            }
            Self::GatewayClaim | Self::GatewayComplete | Self::GatewayWithdraw => {
                "gateway-proposal"
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServiceEnvelopeWire {
    schema: u32,
    command: String,
    operation_id: String,
    preimages: BTreeMap<String, Option<Value>>,
    document: Value,
}

/// A closed envelope whose named current row remains a precondition, not
/// authority. The owner checks that row after replay lookup for fresh work.
#[allow(dead_code)] // Consumed by helper dispatch after the service module is wired.
pub struct ValidatedServiceEnvelope {
    pub(crate) operation_id: String,
    pub(crate) expected: Value,
    pub(crate) command: ValidatedServiceCommand,
    pub(crate) input: Value,
}

#[allow(dead_code)] // The private helper gains the selector after service wiring.
impl ValidatedServiceEnvelope {
    pub(crate) fn parse(input: &[u8]) -> Result<Self, Error> {
        if input.len() > 64 * 1024 {
            return Err(failure("service envelope too large"));
        }
        let value: Value = serde_json::from_slice(input).map_err(failure)?;
        let wire: ServiceEnvelopeWire = serde_json::from_value(value.clone()).map_err(failure)?;
        if wire.schema != 1
            || wire.operation_id.len() != 32
            || !wire
                .operation_id
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(failure("service envelope schema or operation identity"));
        }
        let action = match wire.command.as_str() {
            "claim" => ServiceAction::DoorClaim,
            "effect" => ServiceAction::DoorEffect,
            "withdraw" => ServiceAction::DoorWithdraw,
            "gateway-claim" => ServiceAction::GatewayClaim,
            "gateway-complete" => ServiceAction::GatewayComplete,
            "gateway-withdraw" => ServiceAction::GatewayWithdraw,
            "reply" => ServiceAction::DoorReply,
            _ => return Err(failure("service command")),
        };
        let command = ValidatedServiceCommand::parse(action, &wire.document)?;
        if wire.preimages.len() != 1 {
            return Err(failure("service preimage count"));
        }
        let expected = wire
            .preimages
            .get(command.id())
            .and_then(Option::as_ref)
            .cloned()
            .ok_or_else(|| failure("service current preimage absent"))?;
        if !expected.is_object() {
            return Err(failure("service current preimage"));
        }
        Ok(Self {
            operation_id: wire.operation_id,
            expected,
            command,
            input: value,
        })
    }
}

fn service_staging_available(action: ServiceAction) -> Result<(), Error> {
    if matches!(
        action,
        ServiceAction::DoorClaim
            | ServiceAction::DoorEffect
            | ServiceAction::DoorWithdraw
            | ServiceAction::DoorReply
    ) {
        return Err(Error::new(
            "request-store-unavailable",
            "door contribution validation unavailable",
        ));
    }
    Ok(())
}

fn validate_door_document(action: ServiceAction, document: &Value) -> Result<(), Error> {
    if matches!(
        action,
        ServiceAction::DoorEffect | ServiceAction::DoorWithdraw | ServiceAction::DoorReply
    ) && ![
        "record",
        "shape_contribution",
        "learning_contribution",
        "status_contribution",
    ]
    .iter()
    .all(|field| document[*field].is_object())
    {
        return Err(failure("door contribution document"));
    }
    if action == ServiceAction::DoorReply
        && !matches!(
            document["final_write"].as_str(),
            Some("unknown" | "not-attempted" | "failed" | "succeeded-locally")
        )
    {
        return Err(failure("door final-write observation"));
    }
    Ok(())
}

#[allow(dead_code)] // Called when the service command is wired into the owner.
impl ValidatedServiceCommand {
    /// Decode the existing service forms and the closed door fields. Door
    /// contributions and reply evidence remain unavailable for staging until
    /// their shared validators can check the nested values.
    pub(crate) fn parse(action: ServiceAction, document: &Value) -> Result<Self, Error> {
        let fields: &[&str] = match action {
            ServiceAction::DoorClaim | ServiceAction::GatewayClaim => &["schema", "id", "claim"],
            ServiceAction::DoorEffect => &[
                "schema",
                "id",
                "claim",
                "result",
                "record",
                "shape_contribution",
                "learning_contribution",
                "status_contribution",
            ],
            ServiceAction::GatewayComplete => &["schema", "id", "claim", "result"],
            ServiceAction::DoorWithdraw => &[
                "schema",
                "id",
                "record",
                "shape_contribution",
                "learning_contribution",
                "status_contribution",
            ],
            ServiceAction::DoorReply => &[
                "schema",
                "id",
                "final_write",
                "record",
                "shape_contribution",
                "learning_contribution",
                "status_contribution",
            ],
            ServiceAction::GatewayWithdraw => &["schema", "id"],
        };
        if document["schema"] != 1
            || !document.as_object().is_some_and(|object| {
                object.len() == fields.len()
                    && fields.iter().all(|field| object.contains_key(*field))
            })
        {
            return Err(failure("service document fields"));
        }
        let id = document["id"]
            .as_str()
            .filter(|id| {
                id.len() == 64
                    && id
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            })
            .ok_or_else(|| failure("service request identity"))?;
        let claim = if matches!(
            action,
            ServiceAction::GatewayWithdraw | ServiceAction::DoorWithdraw | ServiceAction::DoorReply
        ) {
            None
        } else {
            Some(
                document["claim"]
                    .as_str()
                    .filter(|claim| !claim.trim().is_empty())
                    .ok_or_else(|| failure("service claim"))?
                    .to_owned(),
            )
        };
        let result = if matches!(
            action,
            ServiceAction::DoorEffect | ServiceAction::GatewayComplete
        ) {
            if !document["result"].is_object() {
                return Err(failure("service result"));
            }
            Some(document["result"].clone())
        } else {
            None
        };
        validate_door_document(action, document)?;
        Ok(Self {
            action,
            id: id.to_owned(),
            claim,
            result,
            document: document.clone(),
        })
    }

    pub(crate) const fn action(&self) -> ServiceAction {
        self.action
    }

    pub(crate) fn id(&self) -> &str {
        &self.id
    }

    pub(crate) fn claim(&self) -> Option<&str> {
        self.claim.as_deref()
    }

    pub(crate) const fn result(&self) -> Option<&Value> {
        self.result.as_ref()
    }

    /// The closed document, including door contribution fields whose nested
    /// interpretation belongs to the shared record domain.
    pub(crate) const fn document(&self) -> &Value {
        &self.document
    }
}

/// One current-state command. The permission owner interprets the command and
/// its caller; a supplied record or selector does not confer authority.
#[derive(Clone, Copy)]
pub enum AddressedChange<'a> {
    File(&'a Request),
    Triage(&'a Value),
    Review { id: &'a str, now_ns: u64 },
    Adjudicate(&'a Value),
}

impl AddressedChange<'_> {
    const fn name(&self) -> &'static str {
        match self {
            Self::File(_) => "file",
            Self::Triage(_) => "triage",
            Self::Review { .. } => "review",
            Self::Adjudicate(_) => "adjudicate",
        }
    }

    fn document(&self) -> Value {
        match self {
            Self::File(record) => json!({"record":record}),
            Self::Triage(document) | Self::Adjudicate(document) => (*document).clone(),
            Self::Review { id, now_ns } => json!({"id":id,"now_ns":now_ns}),
        }
    }
}

fn checked_preimage(
    write: &Mutation<'_>,
    id: &str,
    expected: Option<&Value>,
) -> Result<Option<CheckedRequest>, Error> {
    let before = write.request(id)?;
    if before.as_ref().map(|row| &row.current) != expected {
        return Err(Error::new(
            "request-store-conflict",
            format!("current preimage changed for {id}"),
        ));
    }
    Ok(before)
}

fn approval_member(
    write: &mut Mutation<'_>,
    request: &Request,
    disposition_ordinal: u64,
) -> Result<(), Error> {
    let source = &request.body;
    let string = |field: &str| {
        source[field]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| failure(format!("approval source {field}")))
    };
    let optional = |field: &str| source[field].as_str().map(str::to_owned);
    let event_id = string("event_id")?;
    let order = write.allocate_approval_order()?;
    let key = Key::new(
        Table::Approvals,
        vec![
            Field::String(string("scope")?),
            Field::String(string("loop_name")?),
            Field::String(string("role")?),
            Field::String(string("tool")?),
            Field::String(string("cwd")?),
            Field::String(string("request_digest")?),
            Field::String(string("general_rubric_digest")?),
            Field::OptionalString(optional("owner_rubric_digest")),
            Field::OptionalString(optional("domain_rubric_digest")),
            Field::Unsigned(order),
            Field::String(event_id),
        ],
    )?;
    let value = json!({"source":{"request_id":request.id,"ordinal":0},
        "disposition":{"request_id":request.id,"ordinal":disposition_ordinal}});
    write.change_approval(&key, None, Some(&value))
}

fn stage_decided(
    write: &mut Mutation<'_>,
    before: &CheckedRequest,
    next: &Request,
    operation_id: &str,
    caller: &CallerRole,
) -> Result<u64, Error> {
    let first_decision =
        before.current.get("decision").is_some_and(Value::is_null) && next.decision.is_some();
    let disposition = if next.kind == "permission-case" && first_decision {
        Some(super::requests::disposition(next, caller)?)
    } else {
        None
    };
    let ordinal = stage_current_change(
        write,
        Some(before),
        next,
        operation_id,
        disposition.as_ref(),
    )?;
    if disposition
        .as_ref()
        .is_some_and(|row| row["outcome"] == "adjudicated-approved")
    {
        approval_member(write, next, ordinal)?;
    }
    Ok(ordinal)
}

fn checked_change_authority(
    journal: &Journal,
    caller: &CallerRole,
    action: &str,
    before: Option<&Request>,
    next: &Request,
) -> Result<(), Error> {
    let mut previous = Collection::default();
    previous.requests.extend(before.cloned());
    let mut changed = Collection::default();
    changed.requests.push(next.clone());
    gateway_authority(journal, caller, action, &previous, &changed)?;
    permission_authority(journal, caller, &previous, &changed)
}

fn checked_receiving_binding(caller: &CallerRole, request: &Request) -> Result<(), Error> {
    let wrong_loop = matches!(
        request.kind.as_str(),
        "gateway-proposal" | "permission-case"
    ) && request.body.get("loop_name").and_then(Value::as_str)
        != caller.loop_name();
    let wrong_scope = request.kind == "permission-case"
        && request.body.get("scope").and_then(Value::as_str) != Some("loop");
    if wrong_loop || wrong_scope {
        return Err(Error::new("requests-authority", &request.id));
    }
    Ok(())
}

// Replay cannot use a caller's old preimage as authority: the successful
// operation may already have changed that row. Read the checked current row,
// or validate the filing document, before consulting the saved outcome.
fn checked_receiving_change_authority(
    caller: &CallerRole,
    write: &Mutation<'_>,
    command: AddressedChange<'_>,
) -> Result<(), Error> {
    let check_id = |id: &str| {
        let before = write
            .request(id)?
            .ok_or_else(|| Error::new("requests-unknown-id", id))?;
        checked_receiving_binding(caller, &checked_request(&before)?)
    };
    match command {
        AddressedChange::File(record) => {
            record.validate(&kinds())?;
            checked_receiving_binding(caller, record)
        }
        AddressedChange::Triage(document) => {
            let items = document["items"]
                .as_array()
                .ok_or_else(|| failure("triage items"))?;
            for item in items {
                let id = item["id"]
                    .as_str()
                    .ok_or_else(|| failure("triage identity"))?;
                check_id(id)?;
            }
            Ok(())
        }
        AddressedChange::Review { id, .. } => check_id(id),
        AddressedChange::Adjudicate(document) => check_id(
            document["id"]
                .as_str()
                .ok_or_else(|| failure("adjudication identity"))?,
        ),
    }
}

fn checked_service_authority(
    journal: &Journal,
    caller: &CallerRole,
    loop_entry: &crate::role::RegistryEntry,
    write: &Mutation<'_>,
    command: &ValidatedServiceCommand,
) -> Result<(), Error> {
    if journal.scope != Scope::Loop || loop_entry.state_root() != journal.registered_root.as_deref()
    {
        return Err(failure("service requires a registered loop root"));
    }
    let entry = caller
        .entry()
        .ok_or_else(|| Error::new("requests-authority", command.id()))?;
    if entry.state_root() != journal.registered_root.as_deref() || entry.name() != loop_entry.name()
    {
        return Err(Error::new("requests-authority", command.id()));
    }
    let before = write
        .request(command.id())?
        .ok_or_else(|| Error::new("requests-unknown-id", command.id()))?;
    let row = checked_request(&before)?;
    if row.kind != command.action().kind() {
        return Err(Error::new("requests-kind", command.id()));
    }
    if row.kind == "gateway-proposal"
        && row.body.get("loop_name").and_then(Value::as_str) != Some(loop_entry.name())
    {
        return Err(Error::new("requests-authority", command.id()));
    }
    Ok(())
}

fn addressed_caller(journal: &Journal, caller: &CallerRole) -> Result<(), Error> {
    if journal.scope != Scope::Loop
        || !caller.is_orchestrator()
        || journal.registered_root.is_none()
        || caller
            .entry()
            .and_then(crate::role::RegistryEntry::state_root)
            != journal.registered_root.as_deref()
    {
        return Err(failure("adjudicator has no registered loop authority"));
    }
    Ok(())
}

fn approval_match_prefix(request: &super::ApprovalRequest<'_>) -> Result<KeyPrefix, Error> {
    let loop_name = request
        .role()
        .loop_name()
        .ok_or_else(|| failure("approval request has no loop name"))?;
    KeyPrefix::new(
        Table::Approvals,
        vec![
            Field::String(request.scope().as_str().to_owned()),
            Field::String(loop_name.to_owned()),
            Field::String("orchestrator".to_owned()),
            Field::String(request.tool().to_owned()),
            Field::String(request.cwd().to_owned()),
            Field::String(request.request_digest().to_owned()),
            Field::String(request.general_rubric_digest().to_owned()),
            Field::OptionalString(request.owner_rubric_digest().map(str::to_owned)),
            Field::OptionalString(request.domain_rubric_digest().map(str::to_owned)),
        ],
    )
}

fn approval_journal(value: &Value) -> Result<&serde_json::Map<String, Value>, Error> {
    value
        .get("journal")
        .and_then(Value::as_object)
        .ok_or_else(|| Error::new("request-store-integrity", "approval evidence absent"))
}

fn approval_candidate(
    candidate: &ApprovalVisit,
    request: &super::ApprovalRequest<'_>,
    loop_name: &str,
) -> Result<ApprovalStep, Error> {
    let source = approval_journal(candidate.source())?;
    let disposition = approval_journal(candidate.disposition())?;
    if !super::candidate_has_unconsumed_approval(&[disposition], &[], source, loop_name)
        .map_err(failure)?
    {
        return Ok(ApprovalStep::Continue);
    }
    super::validate_approval_binding(source, request).map_err(failure)?;
    let decided = candidate
        .current()
        .pointer("/decision/answer/outcome")
        .and_then(Value::as_str);
    if decided != disposition.get("outcome").and_then(Value::as_str) {
        return Err(Error::new(
            "request-store-integrity",
            "approval decision differs from disposition",
        ));
    }
    Ok(ApprovalStep::Select)
}

#[allow(dead_code)] // The service reply uses the invocation-only fields when wired.
struct AddressedMutationAnswer {
    result: Value,
    replayed: bool,
    fresh_claim: bool,
}

struct StagedMutationAnswer {
    result: Value,
    newly_acquired: bool,
}

// Every addressed writer uses this one owner-held transaction sequence. The
// authority callback runs before outcome replay; the stage borrows the live
// mutation and cannot commit or return a fresh-claim indication itself.
#[allow(clippy::too_many_arguments)] // Authority, staging and admission share the transaction.
fn run_addressed_mutation(
    journal: &Journal,
    nested: &dyn NestedSchemas,
    operation_id: &str,
    input: &Value,
    due: Instant,
    authorize: impl FnOnce(&Mutation<'_>) -> Result<(), Error>,
    stage: impl FnOnce(&mut OwnerStage<'_, '_>) -> Result<Option<StagedMutationAnswer>, Error>,
    admit: impl FnOnce(&request_core::serial::PreparedTotals) -> Result<(), Error>,
) -> Result<Option<AddressedMutationAnswer>, Error> {
    if operation_id.len() != 32
        || !operation_id
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(failure("operation identity"));
    }
    let directory = journal.request_directory()?;
    let _outer = super::request_lock::acquire(&directory, journal)?;
    let store = request_core::serial::open(&directory)?;
    let registry = kinds();
    let evidence = PermissionEvidence { nested };
    let domains = KindSchemas::new(&registry, &evidence);
    let mut write = store.begin_mutation_until(&domains, due, Duration::from_millis(10))?;
    authorize(&write)?;
    if let Some(operation) = write.replay(operation_id, input)? {
        let result = operation
            .get("result")
            .cloned()
            .ok_or_else(|| Error::new("request-store-integrity", "saved result absent"))?;
        return Ok(Some(AddressedMutationAnswer {
            result,
            replayed: true,
            fresh_claim: false,
        }));
    }
    let (staged, named, outcomes) = {
        let mut owner_stage = OwnerStage::new(&mut write, operation_id);
        let Some(staged) = stage(&mut owner_stage)? else {
            return Ok(None);
        };
        let (named, outcomes) = owner_stage.finish();
        (staged, named, outcomes)
    };
    let generation_key = Key::new(
        Table::Metadata,
        vec![Field::String("generation".to_owned())],
    )?;
    let generation = write
        .checked_row(&generation_key)?
        .and_then(|value| value.as_u64())
        .and_then(|value| value.checked_add(1))
        .ok_or_else(|| failure("operation generation"))?;
    let totals = write.prepare_totals()?;
    admit(&totals)?;
    let operation = json!({"input":input,
        "generation":generation,"outcomes":outcomes,"result":staged.result});
    write.add_operation(operation_id, &operation, &named)?;
    write.commit()?;
    Ok(Some(AddressedMutationAnswer {
        result: staged.result,
        replayed: false,
        fresh_claim: staged.newly_acquired,
    }))
}

#[allow(clippy::too_many_lines)] // Keep the four existing domain commands at one stage.
fn stage_addressed_change(
    stage: &mut OwnerStage<'_, '_>,
    journal: &Journal,
    caller: &CallerRole,
    command: AddressedChange<'_>,
    expected: &BTreeMap<String, Value>,
) -> Result<Value, Error> {
    let registry = kinds();
    match command {
        AddressedChange::File(record) => {
            record.validate(&registry)?;
            if *record
                != Request::filed(
                    record.id.clone(),
                    record.kind.clone(),
                    record.body.clone(),
                    record.worker.clone(),
                    record.run.clone(),
                    record.filed_ns,
                )
            {
                return Err(failure("filing is not an undecided current request"));
            }
            checked_change_authority(journal, caller, command.name(), None, record)?;
            if !expected.is_empty() {
                return Err(failure("file requires an absent current preimage"));
            }
            stage.preimage(&record.id, None)?;
            if record.kind == "permission-case"
                && (record.body.get("event").and_then(Value::as_str) != Some("escalated")
                    || record.body.get("event_id").and_then(Value::as_str)
                        != Some(record.run.as_str())
                    || record.id != request_core::request_id(record.run.as_bytes()))
            {
                return Err(failure("permission filing source binding"));
            }
            let journal_event = (record.kind == "permission-case").then_some(&record.body);
            stage.stage_current(None, record, journal_event)?;
            Ok(json!({"filed":1}))
        }
        AddressedChange::Triage(document) => {
            let items = document["items"]
                .as_array()
                .ok_or_else(|| failure("triage items"))?;
            let mut selected = Collection::default();
            let mut befores = Vec::new();
            for item in items {
                let id = item["id"]
                    .as_str()
                    .ok_or_else(|| failure("triage identity"))?;
                let prior = expected
                    .get(id)
                    .ok_or_else(|| failure("triage preimage absent"))?;
                let before = stage
                    .preimage(id, Some(prior))?
                    .ok_or_else(|| Error::new("requests-unknown-id", id))?;
                selected.requests.push(checked_request(&before)?);
                befores.push(before);
            }
            let result = selected.triage(document, &registry)?;
            for (before, next) in befores.iter().zip(&selected.requests) {
                let old = checked_request(before)?;
                checked_change_authority(journal, caller, command.name(), Some(&old), next)?;
                stage.stage_decided(before, next, caller)?;
            }
            Ok(result)
        }
        AddressedChange::Review { id, now_ns } => {
            let prior = expected
                .get(id)
                .ok_or_else(|| failure("review preimage absent"))?;
            let before = stage
                .preimage(id, Some(prior))?
                .ok_or_else(|| Error::new("requests-unknown-id", id))?;
            let mut next = checked_request(&before)?;
            next.review_at_with_index(now_ns, |review_id| stage.review_id_occupied(id, review_id))?;
            let old = checked_request(&before)?;
            checked_change_authority(journal, caller, command.name(), Some(&old), &next)?;
            let ordinal = stage.stage_current(Some(&before), &next, None)?;
            stage.complete_request_result(&next, ordinal)
        }
        AddressedChange::Adjudicate(document) => {
            let id = document["id"]
                .as_str()
                .ok_or_else(|| failure("adjudication identity"))?;
            let prior = expected
                .get(id)
                .ok_or_else(|| failure("adjudication preimage absent"))?;
            let before = stage
                .preimage(id, Some(prior))?
                .ok_or_else(|| Error::new("requests-unknown-id", id))?;
            let mut selected = Collection::default();
            selected.requests.push(checked_request(&before)?);
            let next = selected.adjudicate(document, &registry)?;
            let old = checked_request(&before)?;
            checked_change_authority(journal, caller, command.name(), Some(&old), &next)?;
            let ordinal = stage.stage_decided(&before, &next, caller)?;
            stage.complete_request_result(&next, ordinal)
        }
    }
}

impl super::ReviewJournal {
    /// Ask one private custody-owner question under a held registered loop root.
    /// The registered-root and effective-owner checks admit this read without a
    /// mutation role; selectors grant no authority. The permission owner supplies
    /// validators for its nested forms, and unknown forms refuse. Processes that
    /// share the custody owner's identity are not separated by this method.
    /// It does not select a live store format; no helper selector dispatches it.
    ///
    /// # Errors
    /// Refuses an unregistered root, unavailable addressed store, malformed
    /// question, or damaged selected state.
    pub fn addressed_query(
        &self,
        nested: &dyn NestedSchemas,
        input: &[u8],
        due: Instant,
    ) -> Result<Value, Error> {
        if self.journal.scope != Scope::Loop || self.journal.registered_root.is_none() {
            return Err(failure("addressed query requires registered loop"));
        }
        let root = self.journal.request_directory()?;
        let read = request_core::serial::open_read_only(&root)?;
        addressed_answer(&read, &PermissionEvidence { nested }, input, due)
    }

    /// Apply one current-state command under the registered permission owner's
    /// custody lock. The preimages are complete checked current rows supplied by
    /// the owner; an operation identity permits reconciliation after a lost reply.
    /// The calling domain checks the engine-prepared request and run totals for
    /// its existing admission limits before the outcome is recorded.
    /// This callable path does not change installed helper dispatch.
    ///
    /// # Errors
    /// Refuses unregistered authority, stale named rows, invalid transitions,
    /// damaged evidence or an uncommittable batch. A commit I/O failure retains
    /// the engine's distinct uncertain-outcome class.
    #[allow(clippy::too_many_arguments, clippy::too_many_lines)] // Keep authority, staging and the single commit boundary together.
    pub fn addressed_change(
        &self,
        caller: &CallerRole,
        nested: &dyn NestedSchemas,
        command: AddressedChange<'_>,
        expected: &BTreeMap<String, Value>,
        operation_id: &str,
        due: Instant,
        admit: impl FnOnce(&request_core::serial::PreparedTotals) -> Result<(), Error>,
    ) -> Result<Value, Error> {
        addressed_caller(&self.journal, caller)?;
        let input = json!({"command":command.name(),
            "document":{"command":command.document(),"expected":expected}});
        let answer = run_addressed_mutation(
            &self.journal,
            nested,
            operation_id,
            &input,
            due,
            |write| checked_receiving_change_authority(caller, write, command),
            |stage| {
                let result =
                    stage_addressed_change(stage, &self.journal, caller, command, expected)?;
                Ok(Some(StagedMutationAnswer {
                    result,
                    newly_acquired: false,
                }))
            },
            admit,
        )?
        .ok_or_else(|| Error::new("request-store-integrity", "current-state result absent"))?;
        Ok(answer.result)
    }

    /// Stage one closed service command through the common owner mutation. The
    /// owner checks authority before replay, compares the named preimage and
    /// applies admission and commit around the borrowed `OwnerStage`.
    ///
    /// # Errors
    /// Refuses unregistered custody, a wrong kind or loop binding, an invalid
    /// command or stale named row, or an uncommittable batch. A lost commit
    /// reply retains the engine's distinct uncertain-outcome class.
    #[allow(clippy::too_many_arguments)] // The selected loop, domain and admission are separate owner checks.
    pub fn addressed_service(
        &self,
        caller: &CallerRole,
        loop_entry: &crate::role::RegistryEntry,
        nested: &dyn NestedSchemas,
        input: &[u8],
        stager: &impl ServiceStager,
        due: Instant,
        admit: impl FnOnce(&request_core::serial::PreparedTotals) -> Result<(), Error>,
    ) -> Result<Value, Error> {
        let envelope = ValidatedServiceEnvelope::parse(input)?;
        let command = &envelope.command;
        let operation_input = json!({"command":command.action().name(),"document":envelope.input});
        let answer = run_addressed_mutation(
            &self.journal,
            nested,
            &envelope.operation_id,
            &operation_input,
            due,
            |write| checked_service_authority(&self.journal, caller, loop_entry, write, command),
            |stage| {
                let before = stage.preimage(command.id(), Some(&envelope.expected))?;
                let service_answer = stage.stage_service(stager, command, before.as_ref())?;
                if service_answer.newly_acquired && !stage.has_staged(command.id()) {
                    return Err(Error::new(
                        "request-store-integrity",
                        "fresh claim has no staged row",
                    ));
                }
                let after = stage
                    .request(command.id())?
                    .ok_or_else(|| Error::new("request-store-integrity", "service row absent"))?;
                Ok(Some(StagedMutationAnswer {
                    result: json!({"result":service_answer.result.into_value(),"rows":[
                        {"id":command.id(),"record":addressed_record(&after)}]}),
                    newly_acquired: service_answer.newly_acquired,
                }))
            },
            admit,
        )?
        .ok_or_else(|| Error::new("request-store-integrity", "service answer absent"))?;
        let mut reply = answer.result;
        let object = reply
            .as_object_mut()
            .ok_or_else(|| Error::new("request-store-integrity", "saved service answer"))?;
        object.insert("schema".to_owned(), json!(1));
        object.insert("command".to_owned(), json!(command.action().name()));
        object.insert("operation_id".to_owned(), json!(envelope.operation_id));
        object.insert("replayed".to_owned(), json!(answer.replayed));
        if matches!(
            command.action(),
            ServiceAction::DoorClaim | ServiceAction::GatewayClaim
        ) {
            object.insert("fresh_claim".to_owned(), json!(answer.fresh_claim));
        }
        Ok(reply)
    }

    /// Stage a checked gateway command through the common in-process service
    /// entry. This callable adds no helper selector or execution authority.
    ///
    /// # Errors
    /// Refuses the same authority, preimage, domain or commit failures as
    /// `addressed_service`.
    #[allow(clippy::too_many_arguments)] // The selected loop, domain and admission remain separate checks.
    pub fn addressed_gateway_service(
        &self,
        caller: &CallerRole,
        loop_entry: &crate::role::RegistryEntry,
        nested: &dyn NestedSchemas,
        input: &[u8],
        due: Instant,
        admit: impl FnOnce(&request_core::serial::PreparedTotals) -> Result<(), Error>,
    ) -> Result<Value, Error> {
        self.addressed_service(
            caller,
            loop_entry,
            nested,
            input,
            &service::GatewayService,
            due,
            admit,
        )
    }

    /// Consume the first eligible approval under the registered permission
    /// owner's transaction, retaining its correlated consumption and the
    /// issuing verdict. A repeated operation reads its committed answer; a
    /// fresh operation after consumption grants no second approval. This path
    /// is callable but not yet selected by the installed hook.
    ///
    /// # Errors
    /// Refuses unregistered authority, damaged reached evidence, an invalid
    /// binding, failed admission or a batch the engine cannot commit.
    #[allow(clippy::too_many_lines)] // Selection, paired evidence and the commit share one exclusion.
    pub fn addressed_consume_approval(
        &self,
        request: &super::ApprovalRequest<'_>,
        nested: &dyn NestedSchemas,
        operation_id: &str,
        due: Instant,
        admit: impl FnOnce(&request_core::serial::PreparedTotals) -> Result<(), Error>,
    ) -> Result<Option<String>, Error> {
        if request.scope() != Scope::Loop || !request.role().is_orchestrator() {
            return Ok(None);
        }
        addressed_caller(&self.journal, request.role())?;
        if request.mode() != super::Mode::Enforce {
            return Err(failure("consuming approval requires enforce mode"));
        }
        if request.request_digest()
            != super::request_digest(request.tool(), request.cwd(), request.command())
        {
            return Err(failure("approval request digest differs from command"));
        }
        let verdict = super::escalation_value(request.verdict()).map_err(failure)?;
        let input = json!({"command":"consume-approval","document":{
            "verdict":verdict,"tool_use_id":request.tool_use_id(),
            "request_digest":request.request_digest(),"tool":request.tool(),
            "cwd":request.cwd(),"command":request.command(),
            "general_rubric_digest":request.general_rubric_digest(),
            "owner_rubric_digest":request.owner_rubric_digest(),
            "domain_rubric_digest":request.domain_rubric_digest(),
            "loop_name":request.role().loop_name()}});
        let answer = run_addressed_mutation(
            &self.journal,
            nested,
            operation_id,
            &input,
            due,
            |_| addressed_caller(&self.journal, request.role()),
            |stage| {
                let Some(event_id) = stage.consume_approval(request)? else {
                    return Ok(None);
                };
                Ok(Some(StagedMutationAnswer {
                    result: Value::String(event_id),
                    newly_acquired: false,
                }))
            },
            admit,
        )?;
        answer
            .map(|answer| {
                answer.result.as_str().map(str::to_owned).ok_or_else(|| {
                    Error::new("request-store-integrity", "saved approval result absent")
                })
            })
            .transpose()
    }
}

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
#[allow(clippy::indexing_slicing)] // Fixture JSON has fixed fields and an absent one must fail visibly.
mod addressed_tests {
    use super::super::{approval_consumed_value, requests::disposition};
    use super::*;
    use std::fs::File;
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    /// ´test:unit:service-stage-documents-are-closed-before-staging´
    #[test]
    fn service_stage_documents_are_closed_before_staging() {
        let id = "a".repeat(64);
        let claim = json!({"schema":1,"id":id,"claim":"claim-one"});
        let gateway = ValidatedServiceCommand::parse(ServiceAction::GatewayClaim, &claim)
            .expect("closed gateway claim");
        assert_eq!(gateway.id(), id);
        assert_eq!(gateway.claim(), Some("claim-one"));
        assert!(gateway.result().is_none());
        assert_eq!(gateway.action(), ServiceAction::GatewayClaim);

        let mut extra = claim.clone();
        extra["unexpected"] = json!(true);
        assert!(ValidatedServiceCommand::parse(ServiceAction::GatewayClaim, &extra).is_err());
        let empty_claim = json!({"schema":1,"id":id,"claim":" "});
        assert!(ValidatedServiceCommand::parse(ServiceAction::GatewayClaim, &empty_claim).is_err());
        let bad_result = json!({"schema":1,"id":id,"claim":"claim-one","result":"text"});
        assert!(
            ValidatedServiceCommand::parse(ServiceAction::GatewayComplete, &bad_result).is_err()
        );
        let withdrawal = json!({"schema":1,"id":id});
        assert!(
            ValidatedServiceCommand::parse(ServiceAction::GatewayWithdraw, &withdrawal).is_ok()
        );
        let door_withdrawal = json!({"schema":1,"id":id,"record":{},
            "shape_contribution":{},"learning_contribution":{},"status_contribution":{}});
        let door_command =
            ValidatedServiceCommand::parse(ServiceAction::DoorWithdraw, &door_withdrawal)
                .expect("closed door withdrawal");
        assert_eq!(door_command.document(), &door_withdrawal);
        assert!(ValidatedServiceCommand::parse(ServiceAction::DoorWithdraw, &withdrawal).is_err());
        let reply = json!({"schema":1,"id":id,"final_write":"succeeded-locally",
            "record":{},"shape_contribution":{},"learning_contribution":{},"status_contribution":{}});
        assert!(ValidatedServiceCommand::parse(ServiceAction::DoorReply, &reply).is_ok());
        let mut bad_reply = reply;
        bad_reply["final_write"] = json!("peer-received");
        assert!(ValidatedServiceCommand::parse(ServiceAction::DoorReply, &bad_reply).is_err());
        assert_eq!(
            service_staging_available(ServiceAction::DoorClaim)
                .expect_err("door calculation absent")
                .class,
            "request-store-unavailable"
        );
        assert_eq!(
            service_staging_available(ServiceAction::DoorEffect)
                .expect_err("door calculation absent")
                .class,
            "request-store-unavailable"
        );
        assert_eq!(
            service_staging_available(ServiceAction::DoorReply)
                .expect_err("door reply validator absent")
                .class,
            "request-store-unavailable"
        );
        assert!(service_staging_available(ServiceAction::GatewayClaim).is_ok());

        let mut preimages = serde_json::Map::new();
        preimages.insert(id.clone(), json!({"id":id}));
        let envelope = json!({"schema":1,"command":"gateway-claim",
            "operation_id":"1".repeat(32),"preimages":preimages,"document":claim});
        let bytes = serde_json::to_vec(&envelope).expect("closed envelope bytes");
        let parsed = ValidatedServiceEnvelope::parse(&bytes).expect("closed envelope");
        assert_eq!(parsed.command.action(), ServiceAction::GatewayClaim);
        assert!(parsed.expected.is_object());
        let mut extra = envelope;
        extra["unexpected"] = json!(true);
        assert!(
            ValidatedServiceEnvelope::parse(
                &serde_json::to_vec(&extra).expect("extra field bytes")
            )
            .is_err()
        );

        let claimed = StagedServiceAnswer::claimed(true);
        assert!(claimed.newly_acquired);
        assert_eq!(claimed.result.into_value(), json!({"claimed":true}));
        let completed = StagedServiceAnswer::completed();
        assert!(!completed.newly_acquired);
        assert_eq!(completed.result.into_value(), json!({"completed":true}));
        let withdrawn = StagedServiceAnswer::waiter_gone();
        assert!(!withdrawn.newly_acquired);
        assert_eq!(withdrawn.result.into_value(), json!({"waiter_gone":true}));
    }

    struct UnreachedService;

    impl ServiceStager for UnreachedService {
        fn stage_service(
            &self,
            _: &mut OwnerStage<'_, '_>,
            _: &ValidatedServiceCommand,
            _: Option<&CheckedRequest>,
        ) -> Result<StagedServiceAnswer, Error> {
            panic!("a wrong gateway binding must refuse before staging")
        }
    }

    struct StageProbe<'a> {
        other_id: Option<&'a str>,
        omit_withdrawal: bool,
        false_claim: bool,
    }

    impl ServiceStager for StageProbe<'_> {
        fn stage_service(
            &self,
            stage: &mut OwnerStage<'_, '_>,
            _: &ValidatedServiceCommand,
            before: Option<&CheckedRequest>,
        ) -> Result<StagedServiceAnswer, Error> {
            let before = before.expect("checked named row");
            let mut next = checked_request(before)?;
            if !self.omit_withdrawal {
                next.mark_waiter_gone();
            }
            if let Some(other_id) = self.other_id {
                next.id = other_id.to_owned();
            }
            stage.stage_current(Some(before), &next, None)?;
            Ok(if self.false_claim {
                StagedServiceAnswer::claimed(true)
            } else {
                StagedServiceAnswer::waiter_gone()
            })
        }
    }

    struct SwallowedStageRefusal;

    impl ServiceStager for SwallowedStageRefusal {
        fn stage_service(
            &self,
            stage: &mut OwnerStage<'_, '_>,
            _: &ValidatedServiceCommand,
            before: Option<&CheckedRequest>,
        ) -> Result<StagedServiceAnswer, Error> {
            let before = before.expect("checked named row");
            let mut next = checked_request(before)?;
            next.mark_waiter_gone();
            stage.stage_current(Some(before), &next, None)?;
            let suppressed = stage.stage_current(Some(before), &next, None);
            assert_eq!(
                suppressed.expect_err("second stage must refuse").class,
                "request-store-conflict"
            );
            Ok(StagedServiceAnswer::waiter_gone())
        }
    }

    struct ExtraDecidedRow<'a> {
        other_id: &'a str,
        caller: &'a CallerRole,
    }

    impl ServiceStager for ExtraDecidedRow<'_> {
        fn stage_service(
            &self,
            stage: &mut OwnerStage<'_, '_>,
            _: &ValidatedServiceCommand,
            before: Option<&CheckedRequest>,
        ) -> Result<StagedServiceAnswer, Error> {
            let other = stage
                .request(self.other_id)?
                .ok_or_else(|| Error::new("requests-unknown-id", self.other_id))?;
            let mut unrelated = checked_request(&other)?;
            unrelated.mark_waiter_gone();
            stage.stage_decided(&other, &unrelated, self.caller)?;
            let before = before.expect("checked named row");
            let mut next = checked_request(before)?;
            next.mark_waiter_gone();
            stage.stage_current(Some(before), &next, None)?;
            Ok(StagedServiceAnswer::waiter_gone())
        }
    }

    struct ServiceDomains;

    impl NestedSchemas for ServiceDomains {
        fn kind(&self, name: &str) -> Option<bool> {
            EmptyDomains.kind(name)
        }

        fn valid(&self, domain: DomainValue<'_>, value: &Value) -> bool {
            match domain {
                DomainValue::OperationDocument {
                    command: "gateway-withdraw",
                } => value.is_object(),
                DomainValue::OperationResult {
                    command: "gateway-withdraw",
                } => value.as_object().is_some_and(|result| {
                    result.contains_key("result") && result.contains_key("rows")
                }),
                _ => EmptyDomains.valid(domain, value),
            }
        }

        fn body(&self, kind: &str, body: &Value) -> bool {
            EmptyDomains.body(kind, body)
        }

        fn answer(&self, kind: &str, body: &Value, answer: &Value) -> bool {
            EmptyDomains.answer(kind, body, answer)
        }

        fn door_class(&self, kind: &str, body: &Value) -> Option<String> {
            EmptyDomains.door_class(kind, body)
        }
    }

    /// ´test:unit:service-stage-confines-the-named-row-and-engine-transition´
    #[test]
    fn service_stage_confines_the_named_row_and_engine_transition() {
        let (directory, review, ids) = populated_owner(0);
        let root = File::open(directory.path()).expect("registered descriptor");
        let store = request_core::serial::open(&root).expect("checked store");
        let registry = kinds();
        let domains = KindSchemas::new(&registry, &EmptyDomains);
        let id = &ids[1];
        let command = ValidatedServiceCommand::parse(
            ServiceAction::GatewayWithdraw,
            &json!({"schema":1,"id":id}),
        )
        .expect("closed withdrawal");
        let operation = "c".repeat(32);
        for probe in [
            StageProbe {
                other_id: Some(&ids[2]),
                omit_withdrawal: false,
                false_claim: false,
            },
            StageProbe {
                other_id: None,
                omit_withdrawal: true,
                false_claim: false,
            },
            StageProbe {
                other_id: None,
                omit_withdrawal: false,
                false_claim: true,
            },
        ] {
            let mut write = store
                .begin_mutation_until(
                    &domains,
                    Instant::now() + Duration::from_secs(30),
                    Duration::from_millis(10),
                )
                .expect("fixture mutation");
            let before = write.request(id).expect("checked row").expect("named row");
            let mut stage = OwnerStage::new(&mut write, &operation);
            assert_eq!(
                stage
                    .stage_service(&probe, &command, Some(&before))
                    .expect_err("wrong stage must refuse")
                    .class,
                "request-store-conflict"
            );
        }
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("fixture mutation");
        let before = write.request(id).expect("checked row").expect("named row");
        let mut stage = OwnerStage::new(&mut write, &operation);
        let answer = stage
            .stage_service(
                &StageProbe {
                    other_id: None,
                    omit_withdrawal: false,
                    false_claim: false,
                },
                &command,
                Some(&before),
            )
            .expect("engine transition accepted");
        assert!(stage.has_staged(id));
        assert!(!answer.newly_acquired);
        drop(stage);
        drop(write);
        assert_eq!(
            ask(&review, &json!({"schema":1,"query":"rows","ids":[id]}))
                .expect("uncommitted change absent")["rows"][0]["record"]["current"]["waiter_gone"],
            false
        );
    }

    /// ´test:unit:service-stage-refuses-a-suppressed-error-after-a-write´
    #[test]
    fn service_stage_refuses_a_suppressed_error_after_a_write() {
        let (directory, review, ids) = populated_owner(0);
        let root = File::open(directory.path()).expect("registered descriptor");
        let store = request_core::serial::open(&root).expect("checked store");
        let registry = kinds();
        let domains = KindSchemas::new(&registry, &EmptyDomains);
        let id = &ids[1];
        let command = ValidatedServiceCommand::parse(
            ServiceAction::GatewayWithdraw,
            &json!({"schema":1,"id":id}),
        )
        .expect("closed withdrawal");
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("fixture mutation");
        let before = write.request(id).expect("checked row").expect("named row");
        let operation = "d".repeat(32);
        let mut stage = OwnerStage::new(&mut write, &operation);
        assert_eq!(
            stage
                .stage_service(&SwallowedStageRefusal, &command, Some(&before))
                .expect_err("suppressed stage error must refuse")
                .class,
            "request-store-conflict"
        );
        drop(stage);
        drop(write);
        assert_eq!(
            ask(&review, &json!({"schema":1,"query":"rows","ids":[id]}))
                .expect("uncommitted change absent")["rows"][0]["record"]["current"]["waiter_gone"],
            false
        );
    }

    /// ´test:unit:service-stage-refuses-an-extra-decided-row´
    #[test]
    fn service_stage_refuses_an_extra_decided_row() {
        let (directory, review, ids) = populated_owner(0);
        let root = File::open(directory.path()).expect("registered descriptor");
        let store = request_core::serial::open(&root).expect("checked store");
        let registry = kinds();
        let domains = KindSchemas::new(&registry, &EmptyDomains);
        let command = ValidatedServiceCommand::parse(
            ServiceAction::GatewayWithdraw,
            &json!({"schema":1,"id":ids[1]}),
        )
        .expect("closed withdrawal");
        let caller = addressed_caller(directory.path());
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("fixture mutation");
        let before = write
            .request(&ids[1])
            .expect("checked row")
            .expect("named row");
        let operation = "c".repeat(32);
        let mut stage = OwnerStage::new(&mut write, &operation);
        let error = stage
            .stage_service(
                &ExtraDecidedRow {
                    other_id: &ids[2],
                    caller: &caller,
                },
                &command,
                Some(&before),
            )
            .expect_err("an additional decided row must refuse the service stage");
        assert_eq!(error.class, "request-store-conflict");
        drop(stage);
        drop(write);
        let answer = ask(
            &review,
            &json!({"schema":1,"query":"rows","ids":[ids[1],ids[2]]}),
        )
        .expect("uncommitted changes absent");
        assert_eq!(answer["rows"][0]["record"]["current"]["waiter_gone"], false);
        assert_eq!(answer["rows"][1]["record"]["current"]["waiter_gone"], false);
    }

    /// ´test:unit:service-stage-refuses-an-unnecessary-departed-row-rewrite´
    #[test]
    fn service_stage_refuses_an_unnecessary_departed_row_rewrite() {
        let (directory, _review, ids) = populated_owner(0);
        let root = File::open(directory.path()).expect("registered descriptor");
        let store = request_core::serial::open(&root).expect("checked store");
        let registry = kinds();
        let domains = KindSchemas::new(&registry, &EmptyDomains);
        let id = &ids[1];
        let command = ValidatedServiceCommand::parse(
            ServiceAction::GatewayWithdraw,
            &json!({"schema":1,"id":id}),
        )
        .expect("closed withdrawal");
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("departure mutation");
        let before = write
            .request(id)
            .expect("checked row")
            .expect("gateway row");
        let mut departed = checked_request(&before).expect("domain row");
        departed.mark_waiter_gone();
        stage_current_change(&mut write, Some(&before), &departed, &"b".repeat(32), None)
            .expect("stage departure");
        write.commit().expect("commit departure");

        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("retry mutation");
        let already_departed = write
            .request(id)
            .expect("checked row")
            .expect("gateway row");
        assert_eq!(already_departed.current["waiter_gone"], true);
        let operation = "c".repeat(32);
        let mut stage = OwnerStage::new(&mut write, &operation);
        let error = stage
            .stage_service(
                &StageProbe {
                    other_id: None,
                    omit_withdrawal: false,
                    false_claim: false,
                },
                &command,
                Some(&already_departed),
            )
            .expect_err("unchanged row must not be rewritten");
        assert_eq!(error.class, "request-store-conflict");
        assert!(!stage.has_staged(id));
    }

    /// ´test:unit:addressed-service-checks-gateway-binding-before-staging´
    #[test]
    fn addressed_service_checks_gateway_binding_before_staging() {
        let (directory, review, ids) = populated_owner(0);
        let entry = format!(
            "LOOP_NAME=another-loop\nLOOP_CWD=/workspace/project\nLOOP_SID=main\nLOOP_STATE_ROOT={}\n",
            directory.path().display()
        );
        let entries = BTreeMap::from([("another-loop.env".to_owned(), entry.into_bytes())]);
        let registry = crate::parse_registry(b"another-loop.env\n", &entries);
        let loop_entry = &registry.entries()[0];
        let caller = crate::role::resolve_role(
            Some(&registry),
            0,
            "main",
            "/workspace/project",
            None,
            false,
        );
        assert!(caller.entry().is_some());
        let id = &ids[1];
        let selected = ask(&review, &json!({"schema":1,"query":"rows","ids":[id]}))
            .expect("checked gateway row");
        let preimage = selected["rows"][0]["record"]["current"].clone();
        let preimages = BTreeMap::from([(id.clone(), preimage)]);
        let envelope = json!({"schema":1,"command":"gateway-claim",
            "operation_id":"2".repeat(32),"preimages":preimages,
            "document":{"schema":1,"id":id,"claim":"claim-one"}});
        let result = review.addressed_gateway_service(
            &caller,
            loop_entry,
            &EmptyDomains,
            &serde_json::to_vec(&envelope).expect("closed service envelope"),
            Instant::now() + Duration::from_secs(30),
            |_| Ok(()),
        );
        assert_eq!(
            result.expect_err("foreign gateway binding").class,
            "requests-authority"
        );
    }

    /// ´test:unit:addressed-service-refuses-an-unmatched-caller-before-replay´
    #[test]
    fn addressed_service_refuses_an_unmatched_caller_before_replay() {
        let (directory, review, ids) = populated_owner(0);
        let entry = format!(
            "LOOP_NAME=alpha\nLOOP_CWD=/workspace/project\nLOOP_SID=main\nLOOP_STATE_ROOT={}\n",
            directory.path().display()
        );
        let entries = BTreeMap::from([("alpha.env".to_owned(), entry.into_bytes())]);
        let registry = crate::parse_registry(b"alpha.env\n", &entries);
        let caller = crate::role::resolve_role(
            Some(&registry),
            0,
            "main",
            "/workspace/project",
            None,
            false,
        );
        let id = &ids[1];
        let selected = ask(&review, &json!({"schema":1,"query":"rows","ids":[id]}))
            .expect("checked gateway row");
        let preimage = selected["rows"][0]["record"]["current"].clone();
        let preimages = BTreeMap::from([(id.clone(), preimage)]);
        let envelope = json!({"schema":1,"command":"gateway-withdraw",
            "operation_id":"2".repeat(32),"preimages":preimages,
            "document":{"schema":1,"id":id}});
        let input = serde_json::to_vec(&envelope).expect("closed service envelope");
        let first = review
            .addressed_service(
                &caller,
                &registry.entries()[0],
                &ServiceDomains,
                &input,
                &StageProbe {
                    other_id: None,
                    omit_withdrawal: false,
                    false_claim: false,
                },
                Instant::now() + Duration::from_secs(30),
                |_| Ok(()),
            )
            .expect("registered caller commits the outcome");
        assert_eq!(first["replayed"], false);
        let error = review
            .addressed_service(
                &CallerRole::Unknown,
                &registry.entries()[0],
                &ServiceDomains,
                &input,
                &UnreachedService,
                Instant::now() + Duration::from_secs(30),
                |_| Ok(()),
            )
            .expect_err("unmatched caller must refuse before saved outcome replay");
        assert_eq!(error.class, "requests-authority");
    }

    fn permission_source() -> Value {
        json!({
            "schema":2,"event":"escalated","event_id":"event-one",
            "recorded_at":"2026-09-03T00:00:00.000000000Z","tool_use_id":"use-one",
            "request_digest":super::super::request_digest("Bash", "/workspace/project", "printf one"),"tool":"Bash","cwd":"/workspace/project",
            "command":"printf one","classification":"suspicious","reason":"fixture",
            "scope":"loop","mode":"enforce","would_be_decision":"deny",
            "emitted_decision":"deny","general_rubric_digest":"b".repeat(64),
            "owner_rubric_digest":null,"domain_rubric_digest":null,
            "role":"orchestrator","loop_name":"loop-one","stale_session":false,
            "model_status":"success","wall_ms":0,"model_wall_ms":0
        })
    }

    /// ´test:unit:permission-evidence-interprets-checked-journal-correlations´
    #[test]
    fn permission_evidence_interprets_checked_journal_correlations() {
        let domains = PermissionEvidence {
            nested: &EmptyDomains,
        };
        let source = permission_source();
        assert!(domains.valid(DomainValue::PermissionJournal, &source));
        let escalation = domains
            .permission_escalation(&source)
            .expect("checked escalation")
            .expect("escalation interpretation");
        assert_eq!(escalation.event_id, "event-one");
        assert_eq!(
            escalation.canonical_request_id,
            request_core::request_id(b"event-one")
        );

        let mut disposition = source.clone();
        disposition["event"] = json!("disposition");
        disposition["outcome"] = json!("adjudicated-approved");
        disposition["adjudicator_role"] = json!("orchestrator");
        disposition["adjudicator_loop_name"] = json!("loop-one");
        disposition["source_scope"] = json!("loop");
        assert!(domains.valid(DomainValue::PermissionJournal, &disposition));
        assert_eq!(
            domains
                .permission_followup(&disposition)
                .expect("checked disposition")
                .map(|followup| followup.kind),
            Some(PermissionFollowupKind::Disposition { eligible: true })
        );
        assert!(
            domains
                .permission_correlates(&source, &disposition, None)
                .is_ok()
        );

        let mut consumption = source.clone();
        consumption["event"] = json!("approval-consumed");
        consumption["classification"] = json!("routine-superloop");
        consumption["model_status"] = json!("journal-approval");
        consumption["source_scope"] = json!("loop");
        assert!(domains.valid(DomainValue::PermissionJournal, &consumption));
        assert_eq!(
            domains
                .permission_followup(&consumption)
                .expect("checked consumption")
                .map(|followup| followup.kind),
            Some(PermissionFollowupKind::Consumption)
        );
        assert!(
            domains
                .permission_correlates(&source, &disposition, Some(&consumption))
                .is_ok()
        );
        disposition["tool"] = json!("another-tool");
        assert!(
            domains
                .permission_correlates(&source, &disposition, None)
                .is_err()
        );
    }

    /// ´test:unit:permission-evidence-commits-a-canonical-initial-source´
    #[test]
    fn permission_evidence_commits_a_canonical_initial_source() {
        let (directory, review) = empty_owner();
        let root = File::open(directory.path()).expect("registered descriptor");
        let source = permission_source();
        let id = request_core::request_id(b"event-one");
        let filed_ns = request_core::parse_utc_time("2026-09-03T00:00:00.000000000Z")
            .expect("canonical fixture time");
        let request = Request::filed(
            id.clone(),
            "permission-case".to_owned(),
            source.clone(),
            "orchestrator".to_owned(),
            "event-one".to_owned(),
            filed_ns,
        );
        assert_eq!(
            review.addressed_change(
                &addressed_caller(directory.path()),
                &ChangeDomains,
                AddressedChange::File(&request),
                &BTreeMap::new(),
                &"c".repeat(32),
                Instant::now() + Duration::from_secs(30),
                |_| Ok(()),
            ),
            Ok(json!({"filed":1}))
        );
        let read = request_core::serial::open_read_only(&root).expect("checked reader");
        let saved = read
            .request(
                &id,
                &kinds(),
                &ChangeDomains,
                Instant::now() + Duration::from_secs(5),
            )
            .expect("checked source")
            .expect("filed source");
        assert_eq!(saved.body, source);
        assert_eq!(saved.current["run"], "event-one");
    }

    /// ´test:unit:addressed-owner-requires-a-registered-orchestrator´
    #[test]
    fn addressed_owner_requires_a_registered_orchestrator() {
        let (directory, review) = empty_owner();
        let door = Request::filed(
            "a".repeat(64),
            "door-after-effect".to_owned(),
            json!({"source_id":"R:1","record":{"id":"R:1"}}),
            "worker".to_owned(),
            "R".to_owned(),
            1,
        );
        let due = Instant::now() + Duration::from_secs(30);
        let refusal = review
            .addressed_change(
                &CallerRole::Unknown,
                &ChangeDomains,
                AddressedChange::File(&door),
                &BTreeMap::new(),
                &"7".repeat(32),
                due,
                |_| Ok(()),
            )
            .expect_err("the direct owner command requires an orchestrator even for a door row");
        assert_eq!(refusal.class, "requests-permission");
        let source = permission_source();
        let permission = Request::filed(
            request_core::request_id(b"event-one"),
            "permission-case".to_owned(),
            source,
            "orchestrator".to_owned(),
            "event-one".to_owned(),
            request_core::parse_utc_time("2026-09-03T00:00:00.000000000Z").expect("source time"),
        );
        let refusal = review
            .addressed_change(
                &CallerRole::Unknown,
                &ChangeDomains,
                AddressedChange::File(&permission),
                &BTreeMap::new(),
                &"8".repeat(32),
                due,
                |_| Ok(()),
            )
            .expect_err("permission filing also needs the registered orchestrator");
        assert_eq!(refusal.class, "requests-permission");
        let root = File::open(directory.path()).expect("registered descriptor");
        assert_eq!(
            request_core::serial::open(&root)
                .expect("store")
                .generation(),
            Ok(0)
        );
    }

    fn approved_owner() -> (FixtureRoot, super::super::ReviewJournal, CallerRole, String) {
        let (directory, review) = empty_owner();
        let caller = addressed_caller(directory.path());
        let source = permission_source();
        let id = request_core::request_id(b"event-one");
        let filed = Request::filed(
            id.clone(),
            "permission-case".to_owned(),
            source.clone(),
            "orchestrator".to_owned(),
            "event-one".to_owned(),
            request_core::parse_utc_time("2026-09-03T00:00:00.000000000Z").expect("source time"),
        );
        let due = || Instant::now() + Duration::from_secs(30);
        review
            .addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::File(&filed),
                &BTreeMap::new(),
                &"d".repeat(32),
                due(),
                |_| Ok(()),
            )
            .expect("canonical source filing");
        let root = File::open(directory.path()).expect("registered descriptor");
        let current = request_core::serial::open_read_only(&root)
            .expect("checked reader")
            .request(&id, &kinds(), &ChangeDomains, due())
            .expect("checked source")
            .expect("source row")
            .current;
        let triage = json!({"schema":1,"items":[{"id":id,"decision":{
            "answer":{"outcome":"adjudicated-approved",
                "request_digest":source["request_digest"]},"reason":"approved"}}]});
        review
            .addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::Triage(&triage),
                &BTreeMap::from([(id.clone(), current)]),
                &"e".repeat(32),
                due(),
                |_| Ok(()),
            )
            .expect("decision and approval member");
        (directory, review, caller, id)
    }

    fn approval_prefix() -> KeyPrefix {
        KeyPrefix::new(
            Table::Approvals,
            vec![
                Field::String("loop".to_owned()),
                Field::String("loop-one".to_owned()),
                Field::String("orchestrator".to_owned()),
                Field::String("Bash".to_owned()),
                Field::String("/workspace/project".to_owned()),
                Field::String(super::super::request_digest(
                    "Bash",
                    "/workspace/project",
                    "printf one",
                )),
                Field::String("b".repeat(64)),
                Field::OptionalString(None),
                Field::OptionalString(None),
            ],
        )
        .expect("complete approval prefix")
    }

    /// ´test:unit:addressed-permission-decision-binds-the-approval-member´
    #[test]
    #[allow(clippy::too_many_lines)] // The fixture files, decides and consumes one canonical source.
    fn addressed_permission_decision_binds_the_approval_member() {
        let (directory, review) = empty_owner();
        let caller = addressed_caller(directory.path());
        let root = File::open(directory.path()).expect("registered descriptor");
        let source = permission_source();
        let id = request_core::request_id(b"event-one");
        let filed = Request::filed(
            id.clone(),
            "permission-case".to_owned(),
            source.clone(),
            "orchestrator".to_owned(),
            "event-one".to_owned(),
            request_core::parse_utc_time("2026-09-03T00:00:00.000000000Z").expect("source time"),
        );
        let due = || Instant::now() + Duration::from_secs(30);
        review
            .addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::File(&filed),
                &BTreeMap::new(),
                &"d".repeat(32),
                due(),
                |_| Ok(()),
            )
            .expect("canonical source filing");
        let reader = request_core::serial::open_read_only(&root).expect("checked reader");
        let current = reader
            .request(&id, &kinds(), &ChangeDomains, due())
            .expect("checked source")
            .expect("source row")
            .current;
        let expected = BTreeMap::from([(id.clone(), current)]);
        let triage = json!({"schema":1,"items":[{"id":id,"decision":{
            "answer":{"outcome":"adjudicated-approved",
                "request_digest":source["request_digest"]},"reason":"approved"}}]});
        review
            .addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::Triage(&triage),
                &expected,
                &"e".repeat(32),
                due(),
                |_| Ok(()),
            )
            .expect("decision and approval member");
        let store = request_core::serial::open(&root).expect("checked store");
        let evidence = PermissionEvidence {
            nested: &ChangeDomains,
        };
        let registry = kinds();
        let domains = KindSchemas::new(&registry, &evidence);
        let mut write = store
            .begin_mutation_until(&domains, due(), Duration::from_millis(10))
            .expect("checked approval selection");
        let prefix = approval_prefix();
        let selected = write
            .select_approval(&prefix, |_| Ok(request_core::serial::ApprovalStep::Select))
            .expect("checked selection")
            .expect("approval member");
        assert_eq!(selected.source()["journal"]["event_id"], "event-one");
        assert_eq!(
            selected.disposition()["journal"]["outcome"],
            "adjudicated-approved"
        );
        assert_eq!(
            selected.current()["decision"]["answer"]["outcome"],
            "adjudicated-approved"
        );
        drop(write);
        let verdict = crate::hook::addressed_approval_verdict_fixture();
        let approval = crate::hook::addressed_approval_request_fixture(&caller, &verdict);
        let operation_id = "f".repeat(32);
        assert_eq!(
            review.addressed_consume_approval(
                &approval,
                &ChangeDomains,
                &operation_id,
                due(),
                |_| Ok(())
            ),
            Ok(Some("event-one".to_owned()))
        );
        assert_eq!(
            review.addressed_consume_approval(
                &approval,
                &ChangeDomains,
                &operation_id,
                due(),
                |_| Ok(())
            ),
            Ok(Some("event-one".to_owned())),
            "a lost reply reads the saved result"
        );
        let changed_digest =
            super::super::request_digest("Bash", "/workspace/project", "printf changed");
        let changed_input = crate::hook::addressed_approval_request_with_command_fixture(
            &caller,
            &verdict,
            "printf changed",
            &changed_digest,
        );
        let stale = review
            .addressed_consume_approval(
                &changed_input,
                &ChangeDomains,
                &operation_id,
                due(),
                |_| Ok(()),
            )
            .expect_err("the saved operation identity cannot accept a changed request");
        assert_eq!(stale.class, "request-store-conflict");
        assert_eq!(
            review.addressed_consume_approval(
                &approval,
                &ChangeDomains,
                &"9".repeat(32),
                due(),
                |_| Ok(())
            ),
            Ok(None),
            "another operation cannot consume the mark twice"
        );
        let read = request_core::serial::open_read_only(&root).expect("checked reader");
        let saved = read
            .request(&id, &kinds(), &ChangeDomains, due())
            .expect("checked source")
            .expect("source row");
        assert_eq!(saved.current["history_tip"], 3);
        let mut write = store
            .begin_mutation_until(&domains, due(), Duration::from_millis(10))
            .expect("checked approval selection");
        assert_eq!(
            write
                .select_approval(&prefix, |_| Ok(ApprovalStep::Select))
                .expect("post-consumption lookup")
                .map(|visit| visit.key().clone()),
            None
        );
    }

    /// ´test:unit:addressed-approval-checks-digest-before-saved-replay´
    #[test]
    fn addressed_approval_checks_digest_before_saved_replay() {
        let (_directory, review, caller, _id) = approved_owner();
        let verdict = crate::hook::addressed_approval_verdict_fixture();
        let approval = crate::hook::addressed_approval_request_fixture(&caller, &verdict);
        let operation_id = "7".repeat(32);
        let due = || Instant::now() + Duration::from_secs(30);
        assert_eq!(
            review.addressed_consume_approval(
                &approval,
                &ChangeDomains,
                &operation_id,
                due(),
                |_| Ok(()),
            ),
            Ok(Some("event-one".to_owned()))
        );
        let wrong_digest = "0".repeat(64);
        let invalid = crate::hook::addressed_approval_request_with_command_fixture(
            &caller,
            &verdict,
            "printf other",
            &wrong_digest,
        );
        let error = review
            .addressed_consume_approval(&invalid, &ChangeDomains, &operation_id, due(), |_| Ok(()))
            .expect_err("a bad digest refuses before the saved operation is read");
        assert_eq!(error.class, "requests-permission");
    }

    /// ´test:unit:addressed-approval-retries-an-empty-selection-under-the-same-identity´
    #[test]
    fn addressed_approval_retries_an_empty_selection_under_the_same_identity() {
        let (directory, review) = empty_owner();
        let caller = addressed_caller(directory.path());
        let verdict = crate::hook::addressed_approval_verdict_fixture();
        let approval = crate::hook::addressed_approval_request_fixture(&caller, &verdict);
        let operation_id = "7".repeat(32);
        let due = || Instant::now() + Duration::from_secs(30);
        assert_eq!(
            review.addressed_consume_approval(
                &approval,
                &ChangeDomains,
                &operation_id,
                due(),
                |_| Ok(()),
            ),
            Ok(None)
        );

        let source = permission_source();
        let id = request_core::request_id(b"event-one");
        let filed = Request::filed(
            id.clone(),
            "permission-case".to_owned(),
            source.clone(),
            "orchestrator".to_owned(),
            "event-one".to_owned(),
            request_core::parse_utc_time("2026-09-03T00:00:00.000000000Z").expect("source time"),
        );
        review
            .addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::File(&filed),
                &BTreeMap::new(),
                &"d".repeat(32),
                due(),
                |_| Ok(()),
            )
            .expect("canonical source filing");
        let root = File::open(directory.path()).expect("registered descriptor");
        let current = request_core::serial::open_read_only(&root)
            .expect("checked reader")
            .request(&id, &kinds(), &ChangeDomains, due())
            .expect("checked source")
            .expect("source row")
            .current;
        let triage = json!({"schema":1,"items":[{"id":id,"decision":{
            "answer":{"outcome":"adjudicated-approved",
                "request_digest":source["request_digest"]},"reason":"approved"}}]});
        review
            .addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::Triage(&triage),
                &BTreeMap::from([(id, current)]),
                &"e".repeat(32),
                due(),
                |_| Ok(()),
            )
            .expect("decision and approval member");
        assert_eq!(
            review.addressed_consume_approval(
                &approval,
                &ChangeDomains,
                &operation_id,
                due(),
                |_| Ok(()),
            ),
            Ok(Some("event-one".to_owned())),
            "the earlier empty selection did not bind the operation identity"
        );
    }

    /// ´test:unit:addressed-approval-refuses-bad-digest-and-leaves-nonmatching-source´
    #[test]
    fn addressed_approval_refuses_bad_digest_and_leaves_nonmatching_source() {
        let (_directory, review, caller, _id) = approved_owner();
        let verdict = crate::hook::addressed_approval_verdict_fixture();
        let invalid = crate::hook::addressed_approval_request_with_command_fixture(
            &caller,
            &verdict,
            "printf other",
            "41b8f04f4d70cfab1e54fc6c272b814e886ff043f1e4f877be1365c9f9ea7994",
        );
        let due = || Instant::now() + Duration::from_secs(30);
        assert_eq!(
            review
                .addressed_consume_approval(
                    &invalid,
                    &ChangeDomains,
                    &"1".repeat(32),
                    due(),
                    |_| Ok(()),
                )
                .expect_err("receiving owner checks the request digest before selection")
                .class,
            "requests-permission"
        );
        let changed_digest =
            super::super::request_digest("Bash", "/workspace/project", "printf other");
        let changed = crate::hook::addressed_approval_request_with_command_fixture(
            &caller,
            &verdict,
            "printf other",
            &changed_digest,
        );
        assert_eq!(
            review.addressed_consume_approval(
                &changed,
                &ChangeDomains,
                &"1".repeat(32),
                due(),
                |_| Ok(()),
            ),
            Ok(None),
            "a changed digest selects no member and grants no approval"
        );
        let unchanged = crate::hook::addressed_approval_request_fixture(&caller, &verdict);
        assert_eq!(
            review.addressed_consume_approval(
                &unchanged,
                &ChangeDomains,
                &"2".repeat(32),
                due(),
                |_| Ok(()),
            ),
            Ok(Some("event-one".to_owned())),
            "the unmatched request did not consume the approval"
        );
    }

    /// ´test:unit:addressed-approval-has-one-consumer-under-contention´
    #[test]
    fn addressed_approval_has_one_consumer_under_contention() {
        let (_directory, review, caller, _id) = approved_owner();
        let barrier = std::sync::Barrier::new(3);
        let results = std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                let verdict = crate::hook::addressed_approval_verdict_fixture();
                let approval = crate::hook::addressed_approval_request_fixture(&caller, &verdict);
                barrier.wait();
                review.addressed_consume_approval(
                    &approval,
                    &ChangeDomains,
                    &"3".repeat(32),
                    Instant::now() + Duration::from_secs(30),
                    |_| Ok(()),
                )
            });
            let second = scope.spawn(|| {
                let verdict = crate::hook::addressed_approval_verdict_fixture();
                let approval = crate::hook::addressed_approval_request_fixture(&caller, &verdict);
                barrier.wait();
                review.addressed_consume_approval(
                    &approval,
                    &ChangeDomains,
                    &"4".repeat(32),
                    Instant::now() + Duration::from_secs(30),
                    |_| Ok(()),
                )
            });
            barrier.wait();
            [
                first.join().expect("first caller"),
                second.join().expect("second caller"),
            ]
        });
        assert_eq!(
            results
                .iter()
                .filter(|result| matches!(result, Ok(Some(_))))
                .count(),
            1
        );
        assert_eq!(
            results
                .iter()
                .filter(|result| matches!(result, Ok(None)))
                .count(),
            1
        );
    }

    struct RejectSelectedAnswer;

    impl NestedSchemas for RejectSelectedAnswer {
        fn kind(&self, name: &str) -> Option<bool> {
            ChangeDomains.kind(name)
        }

        fn valid(&self, domain: DomainValue<'_>, value: &Value) -> bool {
            if matches!(domain, DomainValue::DecisionAnswer { .. }) {
                false
            } else {
                ChangeDomains.valid(domain, value)
            }
        }

        fn body(&self, kind: &str, body: &Value) -> bool {
            ChangeDomains.body(kind, body)
        }

        fn answer(&self, kind: &str, body: &Value, answer: &Value) -> bool {
            ChangeDomains.answer(kind, body, answer)
        }

        fn door_class(&self, kind: &str, body: &Value) -> Option<String> {
            ChangeDomains.door_class(kind, body)
        }
    }

    /// ´test:unit:addressed-approval-refuses-a-reached-invalid-answer´
    #[test]
    fn addressed_approval_refuses_a_reached_invalid_answer() {
        let (_directory, review, caller, _id) = approved_owner();
        let verdict = crate::hook::addressed_approval_verdict_fixture();
        let approval = crate::hook::addressed_approval_request_fixture(&caller, &verdict);
        let due = || Instant::now() + Duration::from_secs(30);
        let error = review
            .addressed_consume_approval(
                &approval,
                &RejectSelectedAnswer,
                &"5".repeat(32),
                due(),
                |_| Ok(()),
            )
            .expect_err("reached candidate answer fails owner validation");
        assert_eq!(error.class, "request-store-integrity");
        assert_eq!(
            review.addressed_consume_approval(
                &approval,
                &ChangeDomains,
                &"6".repeat(32),
                due(),
                |_| Ok(()),
            ),
            Ok(Some("event-one".to_owned())),
            "a refused read has not consumed the member"
        );
    }

    /// ´test:unit:addressed-approval-refuses-decision-disposition-divergence´
    #[test]
    fn addressed_approval_refuses_decision_disposition_divergence() {
        let (directory, review, caller, id) = approved_owner();
        let root = File::open(directory.path()).expect("registered descriptor");
        let store = request_core::serial::open(&root).expect("checked store");
        let registry = kinds();
        let evidence = PermissionEvidence {
            nested: &ChangeDomains,
        };
        let domains = KindSchemas::new(&registry, &evidence);
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("fixture mutation");
        let before = write
            .request(&id)
            .expect("checked row")
            .expect("current row");
        let mut changed = checked_request(&before).expect("complete request");
        changed.decision.as_mut().expect("decision").answer =
            json!({"outcome":"adjudicated-rejected"});
        stage_current_change(&mut write, Some(&before), &changed, &"7".repeat(32), None)
            .expect("later current decision");
        write.commit().expect("fixture divergence");
        let verdict = crate::hook::addressed_approval_verdict_fixture();
        let approval = crate::hook::addressed_approval_request_fixture(&caller, &verdict);
        let refusal = review
            .addressed_consume_approval(
                &approval,
                &ChangeDomains,
                &"8".repeat(32),
                Instant::now() + Duration::from_secs(30),
                |_| Ok(()),
            )
            .expect_err("selected disposition and current decision differ");
        assert_eq!(refusal.class, "request-store-integrity");
    }

    /// ´test:unit:addressed-approval-refuses-duplicate-disposition´
    #[test]
    fn addressed_approval_refuses_duplicate_disposition() {
        let (directory, review, caller, id) = approved_owner();
        let root = File::open(directory.path()).expect("registered descriptor");
        let store = request_core::serial::open(&root).expect("checked store");
        let registry = kinds();
        let evidence = PermissionEvidence {
            nested: &ChangeDomains,
        };
        let domains = KindSchemas::new(&registry, &evidence);
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("fixture mutation");
        let before = write
            .request(&id)
            .expect("checked row")
            .expect("current row");
        let current = checked_request(&before).expect("complete request");
        let duplicate = disposition(&current, &caller).expect("disposition");
        stage_current_change(
            &mut write,
            Some(&before),
            &current,
            &"a".repeat(32),
            Some(&duplicate),
        )
        .expect("stage duplicate disposition");
        let refusal = write.commit().expect_err("one disposition per source");
        assert_eq!(refusal.class, "request-store-conflict");
        let verdict = crate::hook::addressed_approval_verdict_fixture();
        let approval = crate::hook::addressed_approval_request_fixture(&caller, &verdict);
        assert_eq!(
            review.addressed_consume_approval(
                &approval,
                &ChangeDomains,
                &"b".repeat(32),
                Instant::now() + Duration::from_secs(30),
                |_| Ok(()),
            ),
            Ok(Some("event-one".to_owned())),
            "the refused batch left the existing approval live"
        );
    }

    /// ´test:unit:addressed-approval-refuses-wrong-request-event´
    #[test]
    fn addressed_approval_refuses_wrong_request_event() {
        let (directory, _review) = empty_owner();
        let root = File::open(directory.path()).expect("registered descriptor");
        let store = request_core::serial::open(&root).expect("checked store");
        let registry = kinds();
        let evidence = PermissionEvidence {
            nested: &ChangeDomains,
        };
        let domains = KindSchemas::new(&registry, &evidence);
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("fixture mutation");
        let filed = Request::filed(
            request_core::request_id(b"another-event"),
            "permission-case".to_owned(),
            permission_source(),
            "orchestrator".to_owned(),
            "event-one".to_owned(),
            request_core::parse_utc_time("2026-09-03T00:00:00.000000000Z").expect("source time"),
        );
        stage_current_change(
            &mut write,
            None,
            &filed,
            &"c".repeat(32),
            Some(&permission_source()),
        )
        .expect("stage mismatched filing");
        let refusal = write
            .commit()
            .expect_err("event belongs to its canonical request");
        assert_eq!(refusal.class, "request-store-conflict");
        assert_eq!(store.generation(), Ok(0));
    }

    /// ´test:unit:addressed-approval-refuses-duplicate-consumption´
    #[test]
    fn addressed_approval_refuses_duplicate_consumption() {
        let (directory, review, caller, id) = approved_owner();
        let verdict = crate::hook::addressed_approval_verdict_fixture();
        let approval = crate::hook::addressed_approval_request_fixture(&caller, &verdict);
        let due = || Instant::now() + Duration::from_secs(30);
        assert_eq!(
            review.addressed_consume_approval(
                &approval,
                &ChangeDomains,
                &"1".repeat(32),
                due(),
                |_| Ok(())
            ),
            Ok(Some("event-one".to_owned()))
        );
        let source = permission_source();
        let duplicate = approval_consumed_value(source.as_object().expect("source"), &approval)
            .expect("consumption event");
        let root = File::open(directory.path()).expect("registered descriptor");
        let store = request_core::serial::open(&root).expect("checked store");
        let registry = kinds();
        let evidence = PermissionEvidence {
            nested: &ChangeDomains,
        };
        let domains = KindSchemas::new(&registry, &evidence);
        let mut write = store
            .begin_mutation_until(&domains, due(), Duration::from_millis(10))
            .expect("fixture mutation");
        let before = write
            .request(&id)
            .expect("checked row")
            .expect("current row");
        let current = checked_request(&before).expect("complete request");
        stage_current_change(
            &mut write,
            Some(&before),
            &current,
            &"2".repeat(32),
            Some(&duplicate),
        )
        .expect("stage duplicate consumption");
        let refusal = write.commit().expect_err("one consumption per approval");
        assert_eq!(refusal.class, "request-store-conflict");
    }

    /// ´test:unit:addressed-approval-does-not-recreate-consumed-membership´
    #[test]
    fn addressed_approval_does_not_recreate_consumed_membership() {
        let (directory, review, caller, _id) = approved_owner();
        let root = File::open(directory.path()).expect("registered descriptor");
        let store = request_core::serial::open(&root).expect("checked store");
        let registry = kinds();
        let evidence = PermissionEvidence {
            nested: &ChangeDomains,
        };
        let domains = KindSchemas::new(&registry, &evidence);
        let due = || Instant::now() + Duration::from_secs(30);
        let mut read = store
            .begin_mutation_until(&domains, due(), Duration::from_millis(10))
            .expect("checked selection");
        let selected = read
            .select_approval(&approval_prefix(), |_| Ok(ApprovalStep::Select))
            .expect("checked approval")
            .expect("approval member");
        let key = selected.key().clone();
        let value = selected.value().clone();
        drop(read);
        let verdict = crate::hook::addressed_approval_verdict_fixture();
        let approval = crate::hook::addressed_approval_request_fixture(&caller, &verdict);
        assert_eq!(
            review.addressed_consume_approval(
                &approval,
                &ChangeDomains,
                &"f".repeat(32),
                due(),
                |_| Ok(())
            ),
            Ok(Some("event-one".to_owned()))
        );
        let mut write = store
            .begin_mutation_until(&domains, due(), Duration::from_millis(10))
            .expect("fixture mutation");
        write
            .change_approval(&key, None, Some(&value))
            .expect("stage reinsert");
        let refusal = write
            .commit()
            .expect_err("consumed membership cannot be recreated");
        assert_eq!(refusal.class, "request-store-conflict");
        let mut check = store
            .begin_mutation_until(&domains, due(), Duration::from_millis(10))
            .expect("checked lookup");
        assert!(
            check
                .select_approval(&approval_prefix(), |_| Ok(ApprovalStep::Select))
                .expect("post-refusal lookup")
                .is_none()
        );
    }

    struct ChangeDomains;

    impl NestedSchemas for ChangeDomains {
        fn kind(&self, name: &str) -> Option<bool> {
            EmptyDomains.kind(name)
        }

        fn valid(&self, domain: DomainValue<'_>, value: &Value) -> bool {
            match domain {
                DomainValue::OperationDocument {
                    command: "file" | "triage" | "review" | "adjudicate" | "consume-approval",
                } => value.is_object(),
                DomainValue::OperationResult {
                    command: "file" | "triage" | "review" | "adjudicate",
                } => value.is_object() || value.is_null(),
                DomainValue::OperationResult {
                    command: "consume-approval",
                } => value.is_string(),
                _ => EmptyDomains.valid(domain, value),
            }
        }

        fn body(&self, kind: &str, body: &Value) -> bool {
            EmptyDomains.body(kind, body)
        }

        fn answer(&self, kind: &str, body: &Value, answer: &Value) -> bool {
            EmptyDomains.answer(kind, body, answer)
        }

        fn door_class(&self, kind: &str, body: &Value) -> Option<String> {
            EmptyDomains.door_class(kind, body)
        }
    }

    fn addressed_caller(root: &Path) -> CallerRole {
        let entry = format!(
            "LOOP_NAME=loop-one\nLOOP_CWD=/workspace/project\nLOOP_SID=main\nLOOP_STATE_ROOT={}\n",
            root.display()
        );
        let entries = BTreeMap::from([("loop-one.env".to_owned(), entry.into_bytes())]);
        let registry = crate::parse_registry(b"loop-one.env\n", &entries);
        let role = crate::resolve_role(
            Some(&registry),
            4_000_000_000,
            "main",
            "/workspace/project",
            None,
            false,
        );
        assert!(role.is_orchestrator());
        role
    }

    /// ´test:unit:addressed-replay-checks-permission-scope-before-outcome´
    #[test]
    fn addressed_replay_checks_permission_scope_before_outcome() {
        let (directory, _) = empty_owner();
        let caller = addressed_caller(directory.path());
        let mut row = Request::filed(
            "a".repeat(64),
            "permission-case".to_owned(),
            json!({"loop_name":"loop-one","scope":"loop"}),
            "worker".to_owned(),
            "R".to_owned(),
            1,
        );
        assert!(checked_receiving_binding(&caller, &row).is_ok());
        row.body["scope"] = json!("estate");
        assert_eq!(
            checked_receiving_binding(&caller, &row)
                .expect_err("estate scope cannot replay under loop authority")
                .class,
            "requests-authority"
        );
        row.body["scope"] = json!("loop");
        row.body["loop_name"] = json!("another-loop");
        assert_eq!(
            checked_receiving_binding(&caller, &row)
                .expect_err("another loop cannot replay")
                .class,
            "requests-authority"
        );
    }

    /// ´test:unit:addressed-owner-current-state-and-outcome-replay´
    #[allow(clippy::too_many_lines)] // Keep the command sequence and its replay evidence together.
    #[test]
    fn addressed_owner_current_state_and_outcome_replay() {
        let (directory, review) = empty_owner();
        let caller = addressed_caller(directory.path());
        let root = File::open(directory.path()).expect("registered descriptor");
        let reader = request_core::serial::open_read_only(&root).expect("checked reader");
        let id = "a".repeat(64);
        let filed = Request::filed(
            id.clone(),
            "door-after-effect".to_owned(),
            json!({"source_id":"R:1","record":{"id":"R:1"}}),
            "worker".to_owned(),
            "R".to_owned(),
            1,
        );
        let due = || Instant::now() + Duration::from_secs(30);
        let first = "1".repeat(32);
        let admission = review
            .addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::File(&filed),
                &BTreeMap::new(),
                &first,
                due(),
                |totals| {
                    assert!(totals.requests.contains_key(&id));
                    assert!(totals.runs.contains_key("R"));
                    Err(Error::new("requests-limit", "fixture admission refusal"))
                },
            )
            .expect_err("domain admission aborts the batch");
        assert_eq!(admission.class, "requests-limit");
        assert_eq!(
            reader.request(&id, &kinds(), &ChangeDomains, due()),
            Ok(None)
        );
        assert_eq!(
            review.addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::File(&filed),
                &BTreeMap::new(),
                &first,
                due(),
                |_| Ok(()),
            ),
            Ok(json!({"filed":1}))
        );
        let inspection = review
            .addressed_query(
                &ChangeDomains,
                &serde_json::to_vec(&json!({"schema":1,"query":"operation","operation_id":first}))
                    .expect("operation question"),
                due(),
            )
            .expect("checked operation outcome");
        assert_eq!(inspection["outcome"]["result"], json!({"filed":1}));
        assert_eq!(inspection["outcome"]["input"]["command"], "file");
        assert_eq!(
            review.addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::File(&filed),
                &BTreeMap::new(),
                &first,
                due(),
                |_| Ok(()),
            ),
            Ok(json!({"filed":1})),
            "a lost filing reply replays its committed outcome"
        );
        let reused = review
            .addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::Review {
                    id: &id,
                    now_ns: 1_800_000_000_000_000_000,
                },
                &BTreeMap::new(),
                &first,
                due(),
                |_| Ok(()),
            )
            .expect_err("changed input under committed operation identity");
        assert_eq!(reused.class, "request-store-conflict");
        let saved = reader
            .request(&id, &kinds(), &ChangeDomains, due())
            .expect("checked filing")
            .expect("filed row");
        let expected = BTreeMap::from([(id.clone(), saved.current)]);
        let triage = json!({"schema":1,"items":[{"id":id,"mark_for_review":true}]});
        assert_eq!(
            review
                .addressed_change(
                    &caller,
                    &ChangeDomains,
                    AddressedChange::Triage(&triage),
                    &expected,
                    &"2".repeat(32),
                    due(),
                    |_| Ok(()),
                )
                .expect("mark under current preimage")["marked"],
            1
        );
        let error = review
            .addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::Triage(&triage),
                &expected,
                &"3".repeat(32),
                due(),
                |_| Ok(()),
            )
            .expect_err("stale current preimage");
        assert_eq!(error.class, "request-store-conflict");
        let marked = reader
            .request(&id, &kinds(), &ChangeDomains, due())
            .expect("checked marking")
            .expect("marked row");
        let expected = BTreeMap::from([(id.clone(), marked.current)]);
        let reviewed = review
            .addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::Review {
                    id: &id,
                    now_ns: 1_800_000_000_000_000_000,
                },
                &expected,
                &"4".repeat(32),
                due(),
                |_| Ok(()),
            )
            .expect("indexed review");
        assert_eq!(reviewed["review_history"].as_array().map(Vec::len), Some(1));
        let saved = reader
            .request(&id, &kinds(), &ChangeDomains, due())
            .expect("checked review")
            .expect("reviewed row");
        let expected = BTreeMap::from([(id.clone(), saved.current)]);
        let reviewed_again = review
            .addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::Review {
                    id: &id,
                    now_ns: 1_800_000_000_000_000_010,
                },
                &expected,
                &"a".repeat(32),
                due(),
                |_| Ok(()),
            )
            .expect("another indexed review");
        assert_eq!(
            reviewed_again["review_history"].as_array().map(Vec::len),
            Some(2)
        );
        let review_id = reviewed_again["review"]["review_id"]
            .as_str()
            .expect("current review identity");
        let saved = reader
            .request(&id, &kinds(), &ChangeDomains, due())
            .expect("checked later review")
            .expect("later reviewed row");
        let expected = BTreeMap::from([(id.clone(), saved.current)]);
        let adjudication = json!({"schema":1,"id":id,"review_id":review_id,
            "decision":{"answer":{"outcome":"allow"},"reason":"approved"}});
        let mut stale = adjudication.clone();
        stale["review_id"] = reviewed["review"]["review_id"].clone();
        let refusal = review
            .addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::Adjudicate(&stale),
                &expected,
                &"5".repeat(32),
                due(),
                |_| Ok(()),
            )
            .expect_err("stale review cannot decide");
        assert_eq!(refusal.class, "requests-review-id");
        let decided = review
            .addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::Adjudicate(&adjudication),
                &expected,
                &"6".repeat(32),
                due(),
                |_| Ok(()),
            )
            .expect("current adjudication");
        assert_eq!(decided["state"], "adjudicated");
        assert_eq!(decided["review_history"].as_array().map(Vec::len), Some(2));
    }

    /// ´test:unit:addressed-owner-refuses-a-late-bad-member-atomically´
    #[test]
    fn addressed_owner_refuses_a_late_bad_member_atomically() {
        let (directory, review) = empty_owner();
        let caller = addressed_caller(directory.path());
        let root = File::open(directory.path()).expect("registered descriptor");
        let due = || Instant::now() + Duration::from_secs(30);
        let ids = ["a".repeat(64), "b".repeat(64)];
        for (index, id) in ids.iter().enumerate() {
            let source = format!("R:{index}");
            let filed = Request::filed(
                id.clone(),
                "door-after-effect".to_owned(),
                json!({"source_id":source,"record":{"id":source}}),
                "worker".to_owned(),
                "R".to_owned(),
                1,
            );
            review
                .addressed_change(
                    &caller,
                    &ChangeDomains,
                    AddressedChange::File(&filed),
                    &BTreeMap::new(),
                    &format!("{index:032x}"),
                    due(),
                    |_| Ok(()),
                )
                .expect("filing");
        }
        let reader = request_core::serial::open_read_only(&root).expect("checked reader");
        let mut expected = BTreeMap::new();
        for id in &ids {
            let row = reader
                .request(id, &kinds(), &ChangeDomains, due())
                .expect("checked row")
                .expect("filed row");
            expected.insert(id.clone(), row.current);
        }
        let triage = json!({"schema":1,"items":[
            {"id":ids[0],"mark_for_review":true},
            {"id":ids[1],"decision":{"answer":{"outcome":"invalid"},"reason":"bad"}}
        ]});
        let failure = review
            .addressed_change(
                &caller,
                &ChangeDomains,
                AddressedChange::Triage(&triage),
                &expected,
                &"f".repeat(32),
                due(),
                |_| Ok(()),
            )
            .expect_err("bad final member refuses batch");
        assert_eq!(failure.class, "requests-answer");
        for id in &ids {
            let row = reader
                .request(id, &kinds(), &ChangeDomains, due())
                .expect("checked row")
                .expect("unchanged row");
            assert_eq!(row.current, expected[id]);
        }
        assert_eq!(
            request_core::serial::open(&root)
                .expect("checked store")
                .generation(),
            Ok(2)
        );
    }
    use std::time::Duration;

    static NEXT_ROOT: AtomicU64 = AtomicU64::new(0);

    struct FixtureRoot(PathBuf);

    impl FixtureRoot {
        fn new() -> Self {
            let sequence = NEXT_ROOT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "permission-addressed-owner-{}-{sequence}",
                std::process::id()
            ));
            std::fs::create_dir(&path).expect("unique fixture root");
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
                .expect("private fixture root");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for FixtureRoot {
        fn drop(&mut self) {
            let _cleanup = std::fs::remove_dir_all(&self.0);
        }
    }

    struct EmptyDomains;

    impl NestedSchemas for EmptyDomains {
        fn kind(&self, name: &str) -> Option<bool> {
            kinds()
                .iter()
                .find(|kind| kind.name == name)
                .map(|kind| kind.service)
        }

        fn valid(&self, domain: request_core::serial::DomainValue<'_>, value: &Value) -> bool {
            match domain {
                request_core::serial::DomainValue::ModeSettings => {
                    value.as_array().is_some_and(Vec::is_empty)
                }
                request_core::serial::DomainValue::Payload { .. }
                | request_core::serial::DomainValue::DecisionAnswer { .. } => value.is_object(),
                _ => false,
            }
        }

        fn body(&self, kind: &str, body: &Value) -> bool {
            kinds()
                .iter()
                .find(|registered| registered.name == kind)
                .is_some_and(|registered| (registered.body)(body))
        }

        fn answer(&self, kind: &str, body: &Value, answer: &Value) -> bool {
            kinds()
                .iter()
                .find(|registered| registered.name == kind)
                .is_some_and(|registered| (registered.answer)(body, answer))
        }

        fn door_class(&self, _: &str, _: &Value) -> Option<String> {
            None
        }
    }

    fn empty_owner() -> (FixtureRoot, super::super::ReviewJournal) {
        let directory = FixtureRoot::new();
        let journal = Journal::from_registered_root(directory.path(), Scope::Loop)
            .expect("registered fixture root");
        let root = journal.root_descriptor().expect("registered descriptor");
        let registry = kinds();
        let names: Vec<_> = registry.iter().map(|kind| kind.name).collect();
        let opened = request_core::serial::initialize_empty(&root, &names, &EmptyDomains)
            .expect("checked empty store");
        drop(opened);
        let review =
            Journal::from_registered_descriptor_for_review(root, directory.path(), Scope::Loop);
        (directory, review)
    }

    fn ask(review: &super::super::ReviewJournal, query: &Value) -> Result<Value, Error> {
        review.addressed_query(
            &EmptyDomains,
            &serde_json::to_vec(&query).expect("closed question"),
            Instant::now() + Duration::from_secs(5),
        )
    }

    fn at<'a>(answer: &'a Value, path: &str) -> &'a Value {
        answer.pointer(path).expect("closed answer path")
    }

    fn populated_owner(
        extra_doors: usize,
    ) -> (FixtureRoot, super::super::ReviewJournal, Vec<String>) {
        let (directory, review) = empty_owner();
        let root = File::open(directory.path()).expect("registered fixture descriptor");
        let store = request_core::serial::open(&root).expect("checked fixture store");
        let registry = kinds();
        let domains = KindSchemas::new(&registry, &EmptyDomains);
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(120),
                Duration::from_millis(10),
            )
            .expect("fixture mutation");
        let mut ids = Vec::new();
        let mut rows = vec![
            (1, "door-after-effect", "shared-run", "", ""),
            (2, "gateway-proposal", "shared-run", "alpha", "a"),
            (3, "gateway-proposal", "zz-run", "alpha", "b"),
            (4, "gateway-proposal", "zz-run", "beta", "a"),
        ];
        rows.extend(
            (0..extra_doors).map(|offset| (offset + 5, "door-after-effect", "shared-run", "", "")),
        );
        for (number, kind, run, loop_name, gateway) in rows {
            let id = format!("{number:064x}");
            let body = if kind == "door-after-effect" {
                json!({"source_id":"door:one","record":{"id":"door:one"}})
            } else {
                json!({"schema":1,"loop_name":loop_name,"gateway_id":gateway.repeat(64),
                    "registration_digest":"a".repeat(64),"proposal":{
                        "schema":1,"lane":"worker","seq":number,"argv":["true"],
                        "reason":"fixture","queued_unix_ms":1,"timeout_seconds":1}})
            };
            let current = json!({"id":id,"kind":kind,"worker":"actor","run":run,
                "filed_ns":1,"state":"filed","waiter_gone":false,"body":"body/0",
                "decision":null,"decision_state":null,"review":null,
                "service_claim":null,"service_result":null,"history_tip":0,
                "logical_bytes":0});
            let event = json!({"operation_id":"1".repeat(32),"previous":null,
                "current":current,"journal":null});
            write.add_payload(&id, "body/0", &body).expect("body");
            write.set_current(&id, None, &current).expect("current");
            write.append_history(&id, 0, &event).expect("initial event");
            if kind == "gateway-proposal" {
                write
                    .set_gateway_member(loop_name, &gateway.repeat(64), "filed", 1, &id, true)
                    .expect("gateway membership");
            }
            write
                .set_pending(kind, "filed", 1, &id, true)
                .expect("pending");
            write.add_run_member(run, &id).expect("run membership");
            write
                .adjust_kind_count(kind, "filed", 1)
                .expect("kind count");
            ids.push(id);
        }
        write
            .set_run(
                "shared-run",
                None,
                &json!({"state":"live","custody":".launch-shared-run",
                "live":2 + extra_doors,"pending":2 + extra_doors,
                "corrections":0,"unpublished":0,"logical_bytes":0}),
            )
            .expect("shared run");
        write
            .set_run(
                "zz-run",
                None,
                &json!({"state":"live","custody":".launch-zz-run",
                "live":2,"pending":2,"corrections":0,"unpublished":0,"logical_bytes":0}),
            )
            .expect("other run");
        write
            .adjust_live_count(4 + i64::try_from(extra_doors).expect("bounded fixture count"))
            .expect("live count");
        write.commit().expect("populated fixture commit");
        (directory, review, ids)
    }

    fn selected_gateway_ids(
        root: &File,
        loop_name: &str,
        gateway: &str,
        state: &str,
    ) -> Vec<String> {
        let reader = request_core::serial::open_read_only(root).expect("checked reader");
        let prefix = KeyPrefix::new(
            Table::GatewayMembers,
            vec![
                Field::String(loop_name.to_owned()),
                Field::String(gateway.to_owned()),
                Field::String(state.to_owned()),
            ],
        )
        .expect("gateway selection");
        let page = reader
            .index_page(
                &prefix,
                None,
                &kinds(),
                &EmptyDomains,
                Instant::now() + Duration::from_secs(30),
            )
            .expect("checked gateway page");
        assert!(page.continuation.is_none());
        page.members
            .into_iter()
            .map(|member| {
                member.request.current["id"]
                    .as_str()
                    .expect("member identity")
                    .to_owned()
            })
            .collect()
    }

    /// ´test:unit:gateway-owner-membership-follows-filing-and-service-states´
    #[test]
    #[allow(clippy::too_many_lines)] // One proposal follows the owner path through each service state.
    fn gateway_owner_membership_follows_filing_and_service_states() {
        let (directory, _review, ids) = populated_owner(0);
        let root = File::open(directory.path()).expect("registered descriptor");
        let store = request_core::serial::open(&root).expect("checked store");
        let registry = kinds();
        let domains = KindSchemas::new(&registry, &EmptyDomains);
        let gateway_a = "a".repeat(64);
        let gateway_b = "b".repeat(64);
        assert_eq!(
            selected_gateway_ids(&root, "alpha", &gateway_a, "filed"),
            vec![ids[1].clone()]
        );
        assert_eq!(
            selected_gateway_ids(&root, "alpha", &gateway_b, "filed"),
            vec![ids[2].clone()]
        );
        assert_eq!(
            selected_gateway_ids(&root, "beta", &gateway_a, "filed"),
            vec![ids[3].clone()]
        );

        let new_id = "f".repeat(64);
        let new = Request::filed(
            new_id.clone(),
            "gateway-proposal".to_owned(),
            json!({"schema":1,"loop_name":"alpha","gateway_id":gateway_a,
                "registration_digest":"a".repeat(64),"proposal":{
                    "schema":1,"lane":"worker","seq":5,"argv":["true"],
                    "reason":"fixture","queued_unix_ms":1,"timeout_seconds":1}}),
            "actor".to_owned(),
            "shared-run".to_owned(),
            2,
        );
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("filing mutation");
        stage_current_change(&mut write, None, &new, &"5".repeat(32), None)
            .expect("gateway filing");
        write.commit().expect("filed gateway batch");
        assert_eq!(
            selected_gateway_ids(&root, "alpha", &gateway_a, "filed"),
            vec![ids[1].clone(), new_id]
        );

        let id = &ids[1];
        for (number, state) in ["marked", "service-pending", "completed"]
            .iter()
            .enumerate()
        {
            let mut write = store
                .begin_mutation_until(
                    &domains,
                    Instant::now() + Duration::from_secs(30),
                    Duration::from_millis(10),
                )
                .expect("state mutation");
            let prior = write
                .request(id)
                .expect("checked current")
                .expect("gateway row");
            let old_state = prior.current["state"].as_str().expect("state").to_owned();
            let mut next = checked_request(&prior).expect("domain row");
            match *state {
                "marked" => next.mark_for_review().expect("mark"),
                "service-pending" => next
                    .triage_decision(
                        request_core::Decision {
                            answer: json!({"outcome":"approve"}),
                            reason: "fixture".to_owned(),
                        },
                        &registry,
                    )
                    .expect("triage"),
                "completed" => {
                    next.claim_service("claim-one").expect("claim");
                    next.complete_service("claim-one", json!({"outcome":"completed"}))
                        .expect("complete");
                }
                _ => unreachable!("closed fixture states"),
            }
            stage_current_change(
                &mut write,
                Some(&prior),
                &next,
                &format!("{:032x}", number + 6),
                None,
            )
            .expect("gateway transition");
            write.commit().expect("transition batch");
            assert!(!selected_gateway_ids(&root, "alpha", &gateway_a, &old_state).contains(id));
            assert!(selected_gateway_ids(&root, "alpha", &gateway_a, state).contains(id));
        }

        let unchanged = &ids[3];
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("same-state mutation");
        let prior = write
            .request(unchanged)
            .expect("checked current")
            .expect("gateway row");
        let mut next = checked_request(&prior).expect("domain row");
        next.mark_waiter_gone();
        stage_current_change(&mut write, Some(&prior), &next, &"b".repeat(32), None)
            .expect("same-state transition");
        write.commit().expect("unchanged membership not rewritten");
        assert_eq!(
            selected_gateway_ids(&root, "beta", &gateway_a, "filed"),
            vec![unchanged.clone()]
        );

        let withdrawn = &ids[2];
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("withdrawal mutation");
        let prior = write
            .request(withdrawn)
            .expect("checked current")
            .expect("gateway row");
        let mut next = checked_request(&prior).expect("domain row");
        next.mark_waiter_gone();
        next.triage_decision(
            request_core::Decision {
                answer: json!({"outcome":"abandon"}),
                reason: "fixture".to_owned(),
            },
            &registry,
        )
        .expect("withdrawal decision");
        assert!(!next.claim_service("withdraw-one").expect("departed claim"));
        stage_current_change(&mut write, Some(&prior), &next, &"9".repeat(32), None)
            .expect("withdrawn transition");
        write.commit().expect("withdrawn batch");
        assert_eq!(
            selected_gateway_ids(&root, "alpha", &gateway_b, "filed"),
            Vec::<String>::new()
        );
        assert_eq!(
            selected_gateway_ids(&root, "alpha", &gateway_b, "completed"),
            vec![withdrawn.clone()]
        );
    }

    /// ´test:unit:gateway-owner-missing-final-member-refuses-batch´
    #[test]
    fn gateway_owner_missing_final_member_refuses_batch() {
        let (directory, _review, ids) = populated_owner(0);
        let root = File::open(directory.path()).expect("registered descriptor");
        let store = request_core::serial::open(&root).expect("checked store");
        let registry = kinds();
        let domains = KindSchemas::new(&registry, &EmptyDomains);
        let id = &ids[1];
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("mutation");
        let prior = write
            .request(id)
            .expect("checked current")
            .expect("gateway row");
        let mut next = checked_request(&prior).expect("domain row");
        next.mark_for_review().expect("mark");
        stage_current_change(&mut write, Some(&prior), &next, &"a".repeat(32), None)
            .expect("stage marked row and member");
        write
            .set_gateway_member("alpha", &"a".repeat(64), "marked", 1, id, false)
            .expect("remove final member");
        let error = write
            .commit()
            .expect_err("missing final member refuses batch");
        assert_eq!(error.class, "request-store-conflict");
        let after = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("read after refusal")
            .request(id)
            .expect("checked row")
            .expect("unchanged row");
        assert_eq!(after.current, prior.current);
        assert_eq!(
            selected_gateway_ids(&root, "alpha", &"a".repeat(64), "filed"),
            vec![id.clone()]
        );
    }

    /// ´test:unit:addressed-populated-owner-selects-checked-rows´
    #[test]
    fn addressed_populated_owner_selects_checked_rows() {
        let (_directory, review, ids) = populated_owner(0);
        let door = ids.first().expect("door identity");
        let gateway = ids.get(1).expect("gateway identity");
        let other_gateway = ids.get(2).expect("other gateway identity");
        let named = ask(
            &review,
            &json!({"schema":1,"query":"rows","ids":[door,other_gateway]}),
        )
        .expect("named rows");
        assert_eq!(
            at(&named, "/rows/0/record/current/kind"),
            "door-after-effect"
        );
        assert_eq!(at(&named, "/rows/1/record/body/loop_name"), "alpha");
        let run = ask(
            &review,
            &json!({"schema":1,"query":"run-rows",
            "run":"shared-run","cursor":null}),
        )
        .expect("selected run");
        assert_eq!(at(&run, "/rows").as_array().expect("rows").len(), 2);
        assert_eq!(at(&run, "/rows/0/current/id").as_str(), Some(door.as_str()));
        assert_eq!(
            at(&run, "/rows/1/current/id").as_str(),
            Some(gateway.as_str())
        );
        assert_eq!(at(&run, "/cursor"), &Value::Null);
        let pending = ask(
            &review,
            &json!({"schema":1,"query":"pending","cursor":null}),
        )
        .expect("pending members");
        assert_eq!(at(&pending, "/rows").as_array().expect("rows").len(), 4);
        let history = ask(
            &review,
            &json!({"schema":1,"query":"history",
            "id":door,"cursor":null}),
        )
        .expect("selected history");
        assert_eq!(at(&history, "/events").as_array().expect("events").len(), 1);
        assert_eq!(
            at(&history, "/events/0/current/id").as_str(),
            Some(door.as_str())
        );
    }

    /// ´test:unit:addressed-populated-run-pages-keep-their-selection´
    #[test]
    fn addressed_populated_run_pages_keep_their_selection() {
        let (_directory, review, ids) = populated_owner(256);
        let door = ids.first().expect("door identity");
        let gateway = ids.get(1).expect("gateway identity");
        let other_gateway = ids.get(2).expect("other gateway identity");
        let foreign_gateway = ids.get(3).expect("foreign gateway identity");
        let mut cursor: Option<String> = None;
        let mut selected = Vec::new();
        let mut pages = 0;
        loop {
            let page = ask(
                &review,
                &json!({"schema":1,"query":"run-rows",
                "run":"shared-run","cursor":cursor.as_deref()}),
            )
            .expect("selected page");
            let rows = at(&page, "/rows").as_array().expect("rows");
            rows.first().expect("selected page is nonempty");
            assert!(rows.len() <= 256);
            selected.extend(rows.iter().map(|row| {
                at(row, "/current/id")
                    .as_str()
                    .expect("selected id")
                    .to_owned()
            }));
            assert!(selected.len() <= 258);
            pages += 1;
            if at(&page, "/complete") == &Value::Bool(true) {
                assert_eq!(at(&page, "/cursor"), &Value::Null);
                break;
            }
            cursor = Some(
                at(&page, "/cursor")
                    .as_str()
                    .expect("exclusive last key")
                    .to_owned(),
            );
        }
        assert!(pages >= 2);
        assert_eq!(selected.len(), 258);
        let distinct: std::collections::BTreeSet<_> = selected.iter().collect();
        assert_eq!(distinct.len(), selected.len());
        assert!(selected.contains(door));
        assert!(selected.contains(gateway));
        assert!(!selected.contains(other_gateway));
        assert!(!selected.contains(foreign_gateway));
    }

    /// ´test:unit:addressed-named-writes-stage-filing-and-current-transitions´
    #[test]
    fn addressed_named_writes_stage_filing_and_current_transitions() {
        let (directory, _review, ids) = populated_owner(0);
        let root = File::open(directory.path()).expect("registered descriptor");
        let store = request_core::serial::open(&root).expect("checked store");
        let registry = kinds();
        let domains = KindSchemas::new(&registry, &EmptyDomains);
        let new_id = "f".repeat(64);
        let new = Request::filed(
            new_id.clone(),
            "door-after-effect".to_owned(),
            json!({"source_id":"door:new","record":{"id":"door:new"}}),
            "actor".to_owned(),
            "shared-run".to_owned(),
            2,
        );
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("filing mutation");
        assert_eq!(
            stage_current_change(&mut write, None, &new, &"5".repeat(32), None),
            Ok(0)
        );
        write.commit().expect("filed batch");
        let id = ids.first().expect("selected identity");
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("triage mutation");
        let filed = write.request(&new_id).expect("checked filed row");
        assert_eq!(filed.as_ref().map(|row| &row.body), Some(&new.body));
        let prior = write
            .request(id)
            .expect("checked current")
            .expect("selected row");
        let mut decided = checked_request(&prior).expect("domain row");
        decided
            .triage_decision(
                request_core::Decision {
                    answer: json!({"outcome":"allow"}),
                    reason: "owner triage".to_owned(),
                },
                &registry,
            )
            .expect("valid triage");
        assert_eq!(
            stage_current_change(&mut write, Some(&prior), &decided, &"6".repeat(32), None),
            Ok(1)
        );
        write.commit().expect("triage batch");
        let write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("decision read");
        let after = write
            .request(id)
            .expect("checked decision")
            .expect("decided row");
        assert_eq!(
            after.current.get("state"),
            Some(&Value::from("triage-decided"))
        );
        assert_eq!(after.current.get("history_tip"), Some(&Value::from(1)));
    }

    /// ´test:unit:addressed-review-binds-its-indexed-identity-in-one-batch´
    #[test]
    fn addressed_review_binds_its_indexed_identity_in_one_batch() {
        let (directory, _review, ids) = populated_owner(0);
        let root = File::open(directory.path()).expect("registered descriptor");
        let store = request_core::serial::open(&root).expect("checked store");
        let registry = kinds();
        let domains = KindSchemas::new(&registry, &EmptyDomains);
        let id = ids.first().expect("door identity");
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("mark mutation");
        let filed = write.request(id).expect("checked row").expect("filed row");
        let mut marked = checked_request(&filed).expect("domain row");
        marked.mark_for_review().expect("mark filed row");
        stage_current_change(&mut write, Some(&filed), &marked, &"7".repeat(32), None)
            .expect("marked transition");
        write.commit().expect("marked batch");

        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("review mutation");
        let prior = write
            .request(id)
            .expect("checked mark")
            .expect("marked row");
        let mut reviewed = checked_request(&prior).expect("domain row");
        reviewed
            .review_at_with_index(100, |candidate| {
                let key = Key::new(
                    Table::ReviewIds,
                    vec![
                        Field::String(id.clone()),
                        Field::String(candidate.to_owned()),
                    ],
                )?;
                Ok(write.checked_row(&key)?.is_some())
            })
            .expect("fresh indexed review");
        let review_id = reviewed.review.as_ref().expect("review").review_id.clone();
        stage_current_change(&mut write, Some(&prior), &reviewed, &"8".repeat(32), None)
            .expect("review transition");
        write.commit().expect("review and binding batch");

        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("adjudication mutation");
        let prior = write
            .request(id)
            .expect("checked review")
            .expect("reviewed row");
        let mut decided = checked_request(&prior).expect("domain row");
        let decision = request_core::Decision {
            answer: json!({"outcome":"refuse"}),
            reason: "owner adjudication".to_owned(),
        };
        assert_eq!(
            decided
                .adjudicate_review("stale", decision.clone(), &registry)
                .expect_err("stale review")
                .class,
            "requests-review-id"
        );
        decided
            .adjudicate_review(&review_id, decision, &registry)
            .expect("current review");
        stage_current_change(&mut write, Some(&prior), &decided, &"9".repeat(32), None)
            .expect("adjudicated transition");
        write.commit().expect("adjudication batch");
    }

    /// ´test:unit:addressed-transition-refuses-a-stale-current-preimage´
    #[test]
    fn addressed_transition_refuses_a_stale_current_preimage() {
        let (directory, _review, ids) = populated_owner(0);
        let root = File::open(directory.path()).expect("registered descriptor");
        let store = request_core::serial::open(&root).expect("checked store");
        let registry = kinds();
        let domains = KindSchemas::new(&registry, &EmptyDomains);
        let id = ids.first().expect("door identity");
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("first mutation");
        let filed = write.request(id).expect("checked row").expect("filed row");
        let mut marked = checked_request(&filed).expect("domain row");
        marked.mark_for_review().expect("mark row");
        stage_current_change(&mut write, Some(&filed), &marked, &"a".repeat(32), None)
            .expect("first transition");
        write.commit().expect("first batch");
        let generation = store.generation().expect("generation");

        let mut stale = checked_request(&filed).expect("old domain row");
        stale
            .triage_decision(
                request_core::Decision {
                    answer: json!({"outcome":"allow"}),
                    reason: "stale triage".to_owned(),
                },
                &registry,
            )
            .expect("old row transition");
        let mut write = store
            .begin_mutation_until(
                &domains,
                Instant::now() + Duration::from_secs(30),
                Duration::from_millis(10),
            )
            .expect("second mutation");
        let error = stage_current_change(&mut write, Some(&filed), &stale, &"b".repeat(32), None)
            .expect_err("stale preimage");
        assert_eq!(error.class, "request-store-conflict");
        drop(write);
        assert_eq!(store.generation(), Ok(generation));
    }

    #[derive(Debug, Deserialize, PartialEq)]
    #[serde(tag = "query", rename_all = "kebab-case", deny_unknown_fields)]
    enum DecodedAnswer {
        Rows {
            schema: u8,
            rows: Vec<DecodedRow>,
        },
        Pending {
            schema: u8,
            rows: Vec<Value>,
            complete: bool,
            #[serde(deserialize_with = "required_nullable")]
            cursor: Option<String>,
        },
        RunRows {
            schema: u8,
            rows: Vec<Value>,
            complete: bool,
            #[serde(deserialize_with = "required_nullable")]
            cursor: Option<String>,
        },
        History {
            schema: u8,
            id: String,
            events: Vec<Value>,
            complete: bool,
            #[serde(deserialize_with = "required_nullable")]
            cursor: Option<String>,
        },
    }

    #[derive(Debug, Deserialize, PartialEq)]
    #[serde(deny_unknown_fields)]
    struct DecodedRow {
        id: String,
        #[serde(deserialize_with = "required_nullable")]
        record: Option<Value>,
    }

    /// ´test:unit:addressed-answers-decode-as-closed-client-shapes´
    #[test]
    fn addressed_answers_decode_as_closed_client_shapes() {
        let (_directory, review) = empty_owner();
        let id = "a".repeat(64);
        let cases = [
            (
                json!({"schema":1,"query":"rows","ids":[id]}),
                DecodedAnswer::Rows {
                    schema: 1,
                    rows: vec![DecodedRow {
                        id: id.clone(),
                        record: None,
                    }],
                },
            ),
            (
                json!({"schema":1,"query":"pending","cursor":null}),
                DecodedAnswer::Pending {
                    schema: 1,
                    rows: Vec::new(),
                    complete: true,
                    cursor: None,
                },
            ),
            (
                json!({"schema":1,"query":"run-rows","run":"run","cursor":null}),
                DecodedAnswer::RunRows {
                    schema: 1,
                    rows: Vec::new(),
                    complete: true,
                    cursor: None,
                },
            ),
            (
                json!({"schema":1,"query":"history","id":id,"cursor":null}),
                DecodedAnswer::History {
                    schema: 1,
                    id,
                    events: Vec::new(),
                    complete: true,
                    cursor: None,
                },
            ),
        ];
        for (question, expected) in cases {
            let is_rows = question.get("query").and_then(Value::as_str) == Some("rows");
            let answer = ask(&review, &question).expect("checked owner answer");
            let decoded = serde_json::from_value::<DecodedAnswer>(answer.clone())
                .expect("closed client answer shape");
            assert_eq!(decoded, expected);
            let mut omitted = answer;
            if is_rows {
                let rows = omitted
                    .get_mut("rows")
                    .and_then(Value::as_array_mut)
                    .expect("rows array");
                rows.first_mut()
                    .and_then(Value::as_object_mut)
                    .expect("row object")
                    .remove("record");
            } else {
                omitted
                    .as_object_mut()
                    .expect("answer object")
                    .remove("cursor");
            }
            assert!(
                serde_json::from_value::<DecodedAnswer>(omitted).is_err(),
                "present nullable field required"
            );
        }
    }

    /// ´test:unit:addressed-continuation-is-opaque-and-bound-to-its-table´
    #[test]
    fn addressed_continuation_is_opaque_and_bound_to_its_table() {
        let key = Key::new(
            Table::History,
            vec![Field::String("a".repeat(64)), Field::Unsigned(3)],
        )
        .expect("history key");
        let token = addressed_cursor(&key).expect("continuation");
        let history = KeyPrefix::new(Table::History, vec![Field::String("a".repeat(64))])
            .expect("history selection");
        assert_eq!(
            addressed_after(Some(token.clone()), &history),
            Ok(Some(key))
        );
        let pending = KeyPrefix::new(Table::Pending, vec![]).expect("pending selection");
        assert_eq!(
            addressed_after(Some(token), &pending)
                .expect_err("other selection")
                .class,
            "requests-permission"
        );
        assert_eq!(
            addressed_after(Some("00".into()), &history)
                .expect_err("undecodable key")
                .class,
            "requests-permission"
        );
        let other_run = Key::new(
            Table::RunMembers,
            vec![Field::String("first".into()), Field::String("a".repeat(64))],
        )
        .expect("other run key");
        let selected = KeyPrefix::new(Table::RunMembers, vec![Field::String("second".into())])
            .expect("selected run");
        assert_eq!(
            addressed_after(
                Some(addressed_cursor(&other_run).expect("cursor")),
                &selected
            )
            .expect_err("other run")
            .class,
            "requests-permission"
        );
    }

    /// ´test:unit:addressed-history-absent-continuation-is-malformed´
    #[test]
    fn addressed_history_absent_continuation_is_malformed() {
        let (_directory, review) = empty_owner();
        let id = "a".repeat(64);
        let missing = Key::new(
            Table::History,
            vec![Field::String(id.clone()), Field::Unsigned(0)],
        )
        .expect("history key");
        let result = ask(
            &review,
            &json!({"schema":1,"query":"history","id":id,
                "cursor":addressed_cursor(&missing).expect("cursor")}),
        );
        assert_eq!(
            result
                .expect_err("absent event is a bad continuation")
                .class,
            "requests-permission"
        );
    }

    /// ´test:unit:addressed-empty-owner-answers-five-private-questions´
    #[test]
    fn addressed_empty_owner_answers_five_private_questions() {
        let (_directory, review) = empty_owner();
        let id = "a".repeat(64);
        assert_eq!(
            ask(&review, &json!({"schema":1,"query":"rows","ids":[id]})).expect("named absence"),
            json!({"schema":1,"query":"rows","rows":[{"id":id,"record":null}]})
        );
        assert_eq!(
            ask(
                &review,
                &json!({"schema":1,"query":"pending","cursor":null})
            )
            .expect("empty pending selection"),
            json!({"schema":1,"query":"pending","rows":[],"complete":true,"cursor":null})
        );
        assert_eq!(
            ask(
                &review,
                &json!({"schema":1,"query":"run-rows","run":"run","cursor":null})
            )
            .expect("empty filing selection"),
            json!({"schema":1,"query":"run-rows","rows":[],"complete":true,"cursor":null})
        );
        assert_eq!(
            ask(
                &review,
                &json!({"schema":1,"query":"history","id":id,"cursor":null})
            )
            .expect("empty history selection"),
            json!({"schema":1,"query":"history","id":id,"events":[],"complete":true,"cursor":null})
        );
        let operation_id = "b".repeat(32);
        assert_eq!(
            ask(
                &review,
                &json!({"schema":1,"query":"operation","operation_id":operation_id})
            )
            .expect("absent operation outcome"),
            json!({"schema":1,"query":"operation","operation_id":operation_id,"outcome":null})
        );
    }

    /// ´test:unit:addressed-unsafe-root-refuses-before-answering´
    #[test]
    fn addressed_unsafe_root_refuses_before_answering() {
        let (directory, review) = empty_owner();
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o770))
            .expect("unsafe fixture root");
        let result = ask(
            &review,
            &json!({"schema":1,"query":"run-rows","run":"plausible","cursor":null}),
        )
        .expect_err("unsafe root refused");
        assert_eq!(result.class, "request-store-unavailable");
        assert_eq!(result.detail, "registered root custody");
    }

    /// ´test:unit:addressed-custody-refuses-a-foreign-effective-identity´
    #[test]
    #[ignore = "requires podman unshare mapped UIDs 41001 and 41002 with dac_override"]
    fn addressed_custody_refuses_a_foreign_effective_identity() {
        use nix::fcntl::{FcntlArg, FdFlag, fcntl};
        use nix::unistd::{Uid, chown};
        use std::os::fd::AsRawFd;
        use std::process::Command;

        assert!(Uid::effective().is_root(), "mapped root required");
        let root = FixtureRoot::new();
        chown(root.path(), Some(Uid::from_raw(41001)), None).expect("fixture owner");
        let binary = std::fs::File::open(std::env::current_exe().expect("test binary"))
            .expect("opened test binary");
        fcntl(&binary, FcntlArg::F_SETFD(FdFlag::empty())).expect("inherit test binary descriptor");
        for (uid, expected) in [(41001, "accepted"), (41002, "refused")] {
            let output = Command::new("/usr/bin/setpriv")
                .args([
                    format!("--reuid={uid}"),
                    format!("--regid={uid}"),
                    "--clear-groups".into(),
                    "--inh-caps=-all,+dac_override".into(),
                    "--ambient-caps=-all,+dac_override".into(),
                ])
                .arg(format!("/proc/self/fd/{}", binary.as_raw_fd()))
                .args([
                    "--ignored",
                    "--exact",
                    "journal::owner::addressed_tests::addressed_custody_child",
                    "--nocapture",
                ])
                .env_clear()
                .env("PERMISSION_ADDRESSED_ROOT", root.path())
                .env("PERMISSION_ADDRESSED_EXPECTED", expected)
                .output()
                .expect("fixture child");
            assert!(
                output.status.success(),
                "{uid}: stdout: {} stderr: {}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }

    /// ´test:unit:addressed-custody-child´
    #[test]
    #[ignore = "invoked only by the mapped-identity custody fixture"]
    fn addressed_custody_child() {
        let root = PathBuf::from(std::env::var("PERMISSION_ADDRESSED_ROOT").expect("fixture root"));
        let expected = std::env::var("PERMISSION_ADDRESSED_EXPECTED").expect("fixture verdict");
        let directory = std::fs::File::open(&root).expect("inherited custody descriptor");
        if expected == "accepted" {
            let registry = kinds();
            let names: Vec<_> = registry.iter().map(|kind| kind.name).collect();
            let opened = request_core::serial::initialize_empty(&directory, &names, &EmptyDomains)
                .expect("checked empty store");
            drop(opened);
        }
        let review = Journal::from_registered_descriptor_for_review(directory, &root, Scope::Loop);
        let question = json!({"schema":1,"query":"run-rows","run":"plausible","cursor":null});
        let result = ask(&review, &question);
        if expected == "accepted" {
            assert_eq!(
                result.expect("custody owner admitted").get("rows"),
                Some(&json!([]))
            );
        } else {
            let refusal = result.expect_err("foreign owner refused");
            assert_eq!(refusal.class, "requests-permission");
            assert_eq!(refusal.detail, "request root owner differs");
        }
    }
}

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
