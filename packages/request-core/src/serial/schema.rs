//! Exact schema-1 row shapes. Domain callbacks remain with their current owners.

use serde_json::Value;

use super::{Field, Key, Table};
use crate::{Error, Kind, State, exact, hex, parse_utc_time};

/// A nested value whose meaning belongs to an existing domain owner.
#[derive(Clone, Copy, Debug)]
pub enum DomainValue<'a> {
    DecisionAnswer { kind: &'a str, request_id: &'a str },
    Payload { request_id: &'a str, role: &'a str },
    PermissionJournal,
    LearnedGroup,
    LearnedHistory,
    ModeSettings,
    ModeSetting,
    OperationDocument { command: &'a str },
    OperationResult { command: &'a str },
}

/// A permission owner's interpretation of an already validated escalation journal object.
/// The engine checks both identities against its keyed rows; this is not a uniqueness claim.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PermissionEscalation {
    pub event_id: String,
    pub canonical_request_id: String,
}

/// A permission owner's interpretation of a validated journal event.
///
/// The owner decides whether a disposition is eligible for an approval
/// membership; the engine checks its keyed agreement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PermissionFollowupKind {
    Disposition { eligible: bool },
    Consumption,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PermissionFollowup {
    pub event_id: String,
    pub canonical_request_id: String,
    pub kind: PermissionFollowupKind,
}

/// A caller-owned domain validator. It must refuse an unknown kind or an
/// unsupported nested value; structural validation does not grant authority.
pub trait NestedSchemas {
    /// Return whether a registered kind requires a service result.
    fn kind(&self, name: &str) -> Option<bool>;
    fn valid(&self, domain: DomainValue<'_>, value: &Value) -> bool;
    fn body(&self, kind: &str, body: &Value) -> bool;
    fn answer(&self, kind: &str, body: &Value, answer: &Value) -> bool;
    /// Return the class named by a validated door record, if it has one.
    /// The domain owner extracts it; the store does not parse the record again.
    fn door_class(&self, kind: &str, body: &Value) -> Option<String>;
    /// Interpret a checked permission journal object after `valid` accepted it.
    /// `None` means the validated object is not an escalation. An owner without
    /// this interpretation refuses rather than silently treating every object
    /// as unrelated evidence. Return `request-store-schema` when the object's
    /// meaning cannot be established; the engine passes that class through.
    /// It classes any other refusal by whether the interpreted object was
    /// proposed in this batch or was already committed.
    ///
    /// # Errors
    /// Refuses an object whose permission meaning cannot be established.
    fn permission_escalation(&self, _: &Value) -> Result<Option<PermissionEscalation>, Error> {
        Err(Error::new(
            "request-store-schema",
            "permission journal interpretation unavailable",
        ))
    }

    /// Interpret a validated disposition or consumption. `None` means it is
    /// neither; an unavailable interpretation refuses rather than skipping it.
    /// Return `request-store-schema` when meaning cannot be established; the
    /// engine passes that class through and classes other refusals from the
    /// interpreted object's proposed or committed provenance.
    ///
    /// # Errors
    /// Refuses an object whose permission meaning cannot be established.
    fn permission_followup(&self, _: &Value) -> Result<Option<PermissionFollowup>, Error> {
        Err(Error::new(
            "request-store-schema",
            "permission journal followup interpretation unavailable",
        ))
    }

    /// Check the owner's source and disposition correlations, optionally
    /// including the consumption. All arguments are checked journal objects.
    /// Return `request-store-schema` when their meaning cannot be established;
    /// the engine passes that class through. Any other refusal is a correlation
    /// verdict, which the engine classes from the compared operands' provenance.
    ///
    /// # Errors
    /// Refuses a missing or contradictory domain correlation.
    fn permission_correlates(&self, _: &Value, _: &Value, _: Option<&Value>) -> Result<(), Error> {
        Err(Error::new(
            "request-store-schema",
            "permission journal correlation unavailable",
        ))
    }
}

/// Bind the existing kind registry to contextual body and answer checks.
pub struct KindSchemas<'a, 'k> {
    kinds: &'a [Kind<'k>],
    nested: &'a dyn NestedSchemas,
}

impl<'a, 'k> KindSchemas<'a, 'k> {
    #[must_use]
    pub const fn new(kinds: &'a [Kind<'k>], nested: &'a dyn NestedSchemas) -> Self {
        Self { kinds, nested }
    }

    fn registered(&self, name: &str) -> Option<&Kind<'k>> {
        self.kinds.iter().find(|kind| kind.name == name)
    }
}

impl NestedSchemas for KindSchemas<'_, '_> {
    fn kind(&self, name: &str) -> Option<bool> {
        self.registered(name).map(|kind| kind.service)
    }

    fn valid(&self, domain: DomainValue<'_>, value: &Value) -> bool {
        self.nested.valid(domain, value)
    }

    fn body(&self, kind: &str, body: &Value) -> bool {
        self.registered(kind)
            .is_some_and(|registered| (registered.body)(body))
    }

    fn answer(&self, kind: &str, body: &Value, answer: &Value) -> bool {
        self.registered(kind)
            .is_some_and(|registered| (registered.answer)(body, answer))
    }

    fn door_class(&self, kind: &str, body: &Value) -> Option<String> {
        self.nested.door_class(kind, body)
    }

    fn permission_escalation(
        &self,
        journal: &Value,
    ) -> Result<Option<PermissionEscalation>, Error> {
        self.nested.permission_escalation(journal)
    }

    fn permission_followup(&self, journal: &Value) -> Result<Option<PermissionFollowup>, Error> {
        self.nested.permission_followup(journal)
    }

    fn permission_correlates(
        &self,
        source: &Value,
        disposition: &Value,
        consumption: Option<&Value>,
    ) -> Result<(), Error> {
        self.nested
            .permission_correlates(source, disposition, consumption)
    }
}

pub(super) fn request_context(
    current: &Value,
    body: &Value,
    domains: &dyn NestedSchemas,
) -> Result<(), Error> {
    let kind = current["kind"]
        .as_str()
        .ok_or_else(|| failure("current kind"))?;
    if !domains.body(kind, body) {
        return Err(failure("current body does not match registered kind"));
    }
    if !current["decision"].is_null() && !domains.answer(kind, body, &current["decision"]["answer"])
    {
        return Err(failure(
            "decision answer does not match registered kind and body",
        ));
    }
    Ok(())
}

fn failure(detail: impl Into<String>) -> Error {
    Error::new("request-store-schema", detail)
}

fn string(value: &Value) -> bool {
    value.as_str().is_some()
}

fn nonempty(value: &Value) -> bool {
    value.as_str().is_some_and(|text| !text.is_empty())
}

fn nonblank(value: &Value) -> bool {
    value.as_str().is_some_and(|text| !text.trim().is_empty())
}

fn unsigned(value: &Value) -> bool {
    value.as_u64().is_some()
}

fn boolean(value: &Value) -> bool {
    value.as_bool().is_some()
}

fn optional(value: &Value, check: fn(&Value) -> bool) -> bool {
    value.is_null() || check(value)
}

fn request_id(value: &Value) -> bool {
    value.as_str().is_some_and(|text| hex(text, 64))
}

fn review(value: &Value) -> bool {
    exact(value, &["review_id", "at", "at_ns"])
        && value["review_id"].as_str().is_some_and(|id| hex(id, 8))
        && value["at_ns"].as_u64().is_some_and(|at_ns| {
            value["at"]
                .as_str()
                .is_some_and(|at| parse_utc_time(at) == Some(at_ns))
        })
}

fn review_for(request_id: &str, value: &Value) -> bool {
    review(value)
        && serde_json::from_value::<crate::Review>(value.clone())
            .is_ok_and(|review| crate::review::valid(request_id, &[review]))
}

fn reference(value: &Value) -> bool {
    exact(value, &["request_id", "ordinal"])
        && request_id(&value["request_id"])
        && unsigned(&value["ordinal"])
}

fn current(value: &Value, domains: &dyn NestedSchemas) -> bool {
    if !exact(
        value,
        &[
            "id",
            "kind",
            "worker",
            "run",
            "filed_ns",
            "state",
            "waiter_gone",
            "body",
            "decision",
            "decision_state",
            "review",
            "service_claim",
            "service_result",
            "history_tip",
            "logical_bytes",
        ],
    ) {
        return false;
    }
    let Some(kind) = value["kind"].as_str() else {
        return false;
    };
    let Some(service) = domains.kind(kind) else {
        return false;
    };
    let Ok(state) = serde_json::from_value::<State>(value["state"].clone()) else {
        return false;
    };
    let Ok(decision_state) =
        serde_json::from_value::<Option<State>>(value["decision_state"].clone())
    else {
        return false;
    };
    let decision = &value["decision"];
    request_id(&value["id"])
        && value["worker"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty())
        && value["run"]
            .as_str()
            .is_some_and(|text| !text.trim().is_empty())
        && unsigned(&value["filed_ns"])
        && boolean(&value["waiter_gone"])
        && role(&value["body"], "body/")
        && (decision.is_null()
            || (exact(decision, &["answer", "reason"])
                && nonblank(&decision["reason"])
                && decision["answer"].is_object()
                && value["id"].as_str().is_some_and(|request_id| {
                    domains.valid(
                        DomainValue::DecisionAnswer { kind, request_id },
                        &decision["answer"],
                    )
                })))
        && optional(&value["decision_state"], |value| {
            serde_json::from_value::<State>(value.clone())
                .is_ok_and(|state| matches!(state, State::TriageDecided | State::Adjudicated))
        })
        && (value["review"].is_null()
            || value["id"]
                .as_str()
                .is_some_and(|id| review_for(id, &value["review"])))
        && optional(&value["service_claim"], nonblank)
        && optional(&value["service_result"], |value| {
            role(value, "service-result/")
        })
        && unsigned(&value["history_tip"])
        && role_within(&value["body"], "body/", &value["history_tip"])
        && (value["service_result"].is_null()
            || role_within(
                &value["service_result"],
                "service-result/",
                &value["history_tip"],
            ))
        && unsigned(&value["logical_bytes"])
        && (decision.is_null() == value["decision_state"].is_null())
        && decision.is_null() == matches!(state, State::Filed | State::Marked)
        && (state != State::Filed || value["review"].is_null())
        && state.valid_for_kind(service, decision_state)
        && (value["service_claim"].is_null()
            || matches!(state, State::ServicePending | State::Completed))
        && (state == State::Completed) != value["service_result"].is_null()
        && (state != State::Completed || !value["service_claim"].is_null())
        && (value["decision_state"] != "adjudicated" || !value["review"].is_null())
        && (service || value["decision_state"] == value["state"] || decision.is_null())
}

fn role(value: &Value, prefix: &str) -> bool {
    value.as_str().is_some_and(|value| {
        value.strip_prefix(prefix).is_some_and(|number| {
            !number.is_empty()
                && (number == "0" || !number.starts_with('0'))
                && number.parse::<u64>().is_ok()
        })
    })
}

fn role_within(value: &Value, prefix: &str, tip: &Value) -> bool {
    value
        .as_str()
        .and_then(|role| role.strip_prefix(prefix))
        .and_then(|number| number.parse::<u64>().ok())
        .zip(tip.as_u64())
        .is_some_and(|(number, tip)| number <= tip)
}

fn counters(value: &Value) -> bool {
    const FIELDS: &[&str] = &[
        "requests",
        "would_allow",
        "would_refuse",
        "would_undecided",
        "would_refer",
        "labels_allow",
        "labels_refuse",
        "agreements",
        "corrections",
        "labels_after_undecided",
        "labels_after_refer",
        "effect_completed",
        "effect_refused",
        "effect_interrupted",
        "effect_not_started",
        "effect_incomplete",
        "effect_unknown",
        "effect_pending",
    ];
    exact(value, FIELDS) && FIELDS.iter().all(|field| unsigned(&value[*field]))
}

fn learned(value: &Value, domains: &dyn NestedSchemas) -> bool {
    if value.is_null() {
        return true;
    }
    exact(value, &["allow", "refuse", "history", "citations"])
        && unsigned(&value["allow"])
        && unsigned(&value["refuse"])
        && value["history"].as_array().is_some_and(|history| {
            history
                .iter()
                .all(|row| domains.valid(DomainValue::LearnedHistory, row))
        })
        && value["citations"]
            .as_array()
            .is_some_and(|citations| citations.iter().all(string))
        && domains.valid(DomainValue::LearnedGroup, value)
}

fn history(value: &Value, domains: &dyn NestedSchemas) -> bool {
    exact(value, &["operation_id", "previous", "current", "journal"])
        && value["operation_id"].as_str().is_some_and(|id| hex(id, 32))
        && optional(&value["previous"], unsigned)
        && current(&value["current"], domains)
        && (value["journal"].is_null()
            || domains.valid(DomainValue::PermissionJournal, &value["journal"]))
}

fn policy(key: &Key, value: &Value, domains: &dyn NestedSchemas) -> bool {
    let (Field::String(family), Field::String(name), Field::String(detail)) =
        (&key.fields[0], &key.fields[1], &key.fields[2])
    else {
        return false;
    };
    match family.as_str() {
        "mode" => {
            (name == "loop" && detail.is_empty() || name == "class" && !detail.is_empty())
                && exact(value, &["settings"])
                && value["settings"].as_array().is_some_and(|settings| {
                    settings
                        .iter()
                        .all(|setting| domains.valid(DomainValue::ModeSetting, setting))
                })
                && domains.valid(DomainValue::ModeSettings, &value["settings"])
        }
        "counts" => {
            domains.kind(name).is_some()
                && serde_json::from_value::<State>(Value::String(detail.to_owned())).is_ok()
                && unsigned(value)
        }
        "class" => {
            !name.is_empty()
                && detail.is_empty()
                && exact(
                    value,
                    &["live", "corrections", "unpublished", "logical_bytes"],
                )
                && ["live", "corrections", "unpublished", "logical_bytes"]
                    .iter()
                    .all(|name| unsigned(&value[*name]))
        }
        "capacity" => {
            name.is_empty()
                && detail.is_empty()
                && exact(value, &["live", "logical_bytes"])
                && unsigned(&value["live"])
                && unsigned(&value["logical_bytes"])
        }
        "learned" => {
            name.is_empty()
                && detail.is_empty()
                && exact(
                    value,
                    &["available", "reason", "group_count", "index_bytes"],
                )
                && boolean(&value["available"])
                && optional(&value["reason"], string)
                && match value["available"].as_bool() {
                    Some(true) => {
                        value["reason"].is_null()
                            && matches!(
                                (value["group_count"].as_u64(), value["index_bytes"].as_u64()),
                                (Some(count), Some(bytes))
                                    if count <= 512
                                        && (24..=4_194_304).contains(&bytes)
                                        && (count == 0) == (bytes == 24)
                            )
                    }
                    Some(false) => {
                        matches!(
                            value["reason"].as_str(),
                            Some(
                                "shape index capacity"
                                    | "index byte capacity"
                                    | "group history byte capacity"
                            )
                        ) && value["group_count"].is_null()
                            && value["index_bytes"].is_null()
                    }
                    None => false,
                }
        }
        "publication" => {
            name.is_empty()
                && detail.is_empty()
                && exact(value, &["generation", "pending"])
                && unsigned(&value["generation"])
                && boolean(&value["pending"])
        }
        "attempt" => detail.is_empty() && attempt(name, value),
        _ => false,
    }
}

fn attempt(phase: &str, value: &Value) -> bool {
    if !matches!(
        phase,
        "withdrawn" | "withdrawal-failed" | "repaired" | "incomplete"
    ) {
        return false;
    }
    if value.is_null() {
        return true;
    }
    if !exact(value, &["phase", "run", "reason", "rollback", "at_unix_ns"])
        || value["phase"] != phase
        || !value["reason"]
            .as_str()
            .is_some_and(|reason| !reason.is_empty() && reason.len() <= 256)
        || !unsigned(&value["at_unix_ns"])
    {
        return false;
    }
    if phase == "repaired" {
        value["run"].is_null() && value["rollback"].is_null()
    } else {
        value["run"]
            .as_str()
            .is_some_and(|run| !run.is_empty() && run.len() <= 64)
            && if phase == "incomplete" {
                value["rollback"] == "not-required"
            } else {
                value["rollback"] == "completed" || value["rollback"] == "failed"
            }
    }
}

/// Validate exactly one row's application shape and its nested domain values.
/// Cross-row reference checks belong to the later transaction accessor.
///
/// # Errors
/// Refuses any missing, extra or wrongly typed field, invalid key/value relation,
/// or nested value refused by its existing domain owner.
pub fn validate_value(key: &Key, value: &Value, domains: &dyn NestedSchemas) -> Result<(), Error> {
    let valid = match key.table {
        Table::Requests => current(value, domains) && value["id"] == key_string(key, 0),
        Table::IdentityAliases => exact(value, &["request_id"]) && request_id(&value["request_id"]),
        Table::History => {
            history(value, domains)
                && value["current"]["id"] == key_string(key, 0)
                && value["current"]["history_tip"].as_u64() == key_unsigned(key, 1)
                && (key_unsigned(key, 1) == Some(0)) == value["previous"].is_null()
                && (key_unsigned(key, 1) == Some(0)
                    || value["previous"].as_u64()
                        == key_unsigned(key, 1).and_then(|n| n.checked_sub(1)))
        }
        Table::ReviewIds => exact(value, &["ordinal"]) && unsigned(&value["ordinal"]),
        Table::Pending => value.is_null() && domains.kind(key_string(key, 0)).is_some(),
        Table::GatewayMembers | Table::RunMembers | Table::ShapeMembers => value.is_null(),
        Table::Runs => {
            exact(
                value,
                &[
                    "state",
                    "custody",
                    "live",
                    "pending",
                    "corrections",
                    "unpublished",
                    "logical_bytes",
                ],
            ) && matches!(
                value["state"].as_str(),
                Some("live" | "closing" | "retired")
            ) && value["custody"].as_str().is_some_and(|name| {
                !name.is_empty()
                    && name != "."
                    && name != ".."
                    && !name.contains('/')
                    && !name.contains('\0')
                    && (if value["state"] == "retired" {
                        name.starts_with(".retired-") && name.len() > ".retired-".len()
                    } else {
                        name == format!(".launch-{}", key_string(key, 0))
                    })
            }) && [
                "live",
                "pending",
                "corrections",
                "unpublished",
                "logical_bytes",
            ]
            .iter()
            .all(|name| unsigned(&value[*name]))
        }
        Table::Approvals => {
            exact(value, &["source", "disposition"])
                && reference(&value["source"])
                && reference(&value["disposition"])
        }
        Table::Unresolved => {
            exact(value, &["claim", "effect", "reply", "publication"])
                && ["claim", "effect", "reply", "publication"]
                    .iter()
                    .all(|name| boolean(&value[*name]))
                && ["claim", "effect", "reply", "publication"]
                    .iter()
                    .any(|name| value[*name].as_bool() == Some(true))
        }
        Table::Shapes => {
            exact(value, &["counts", "learned"])
                && counters(&value["counts"])
                && learned(&value["learned"], domains)
        }
        Table::LearnedEvidence => exact(value, &["source"]) && reference(&value["source"]),
        Table::Policy => policy(key, value, domains),
        Table::Operations => operation(value, domains),
        Table::Payloads => {
            value.is_object()
                && domains.valid(
                    DomainValue::Payload {
                        request_id: key_string(key, 0),
                        role: key_string(key, 1),
                    },
                    value,
                )
        }
        Table::Metadata => metadata(key, value),
    };
    if valid {
        Ok(())
    } else {
        Err(failure(format!("{} value", key.table.name())))
    }
}

fn operation(value: &Value, domains: &dyn NestedSchemas) -> bool {
    exact(value, &["input", "generation", "outcomes", "result"])
        && exact(&value["input"], &["command", "document"])
        && nonempty(&value["input"]["command"])
        && value["input"]["command"].as_str().is_some_and(|command| {
            domains.valid(
                DomainValue::OperationDocument { command },
                &value["input"]["document"],
            ) && domains.valid(DomainValue::OperationResult { command }, &value["result"])
        })
        && unsigned(&value["generation"])
        && value["outcomes"].as_array().is_some_and(|rows| {
            let mut seen = std::collections::BTreeSet::new();
            rows.iter().all(|row| {
                reference(row) && row["request_id"].as_str().is_some_and(|id| seen.insert(id))
            })
        })
}

fn metadata(key: &Key, value: &Value) -> bool {
    match key_string(key, 0) {
        "identity" => {
            exact(value, &["schema", "store"])
                && value["schema"] == 1
                && value["store"].as_str().is_some_and(|store| hex(store, 32))
        }
        "generation" | "approval-order" => unsigned(value),
        "policy-manifest" => optional(value, |value| {
            value.as_str().is_some_and(|digest| hex(digest, 64))
        }),
        _ => false,
    }
}

fn key_string(key: &Key, index: usize) -> &str {
    match &key.fields[index] {
        Field::String(value) => value,
        _ => unreachable!("checked key schema"),
    }
}

fn key_unsigned(key: &Key, index: usize) -> Option<u64> {
    match &key.fields[index] {
        Field::Unsigned(value) => Some(*value),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct FixtureDomains;
    impl NestedSchemas for FixtureDomains {
        fn kind(&self, name: &str) -> Option<bool> {
            match name {
                "permission-case" | "door-after-effect" => Some(false),
                "door-before-effect" | "gateway-proposal" => Some(true),
                _ => None,
            }
        }

        fn valid(&self, domain: DomainValue<'_>, value: &Value) -> bool {
            match domain {
                DomainValue::ModeSettings => value.is_array(),
                _ => value.is_object(),
            }
        }
        fn body(&self, _: &str, body: &Value) -> bool {
            body.is_object()
        }
        fn answer(&self, _: &str, _: &Value, answer: &Value) -> bool {
            answer.is_object()
        }
        fn door_class(&self, _: &str, _: &Value) -> Option<String> {
            None
        }
    }

    struct RejectNested;
    impl NestedSchemas for RejectNested {
        fn kind(&self, name: &str) -> Option<bool> {
            (name == "permission-case").then_some(false)
        }

        fn valid(&self, _: DomainValue<'_>, _: &Value) -> bool {
            false
        }
        fn body(&self, _: &str, _: &Value) -> bool {
            false
        }
        fn answer(&self, _: &str, _: &Value, _: &Value) -> bool {
            false
        }
        fn door_class(&self, _: &str, _: &Value) -> Option<String> {
            None
        }
    }

    fn s(value: &str) -> Field {
        Field::String(value.to_owned())
    }
    fn u(value: u64) -> Field {
        Field::Unsigned(value)
    }

    /// ´test:unit:all-addressed-row-shapes-are-declared-once´
    #[test]
    #[allow(clippy::too_many_lines)] // One explicit case for each of the sixteen row formats.
    fn all_addressed_row_shapes_are_declared_once() {
        let id = "0".repeat(64);
        let digest = "1".repeat(64);
        let identity = "0".repeat(32);
        let operation = "2".repeat(32);
        let current = json!({
            "id":id,"kind":"permission-case","worker":"actor","run":"run",
            "filed_ns":1,"state":"filed","waiter_gone":false,"body":"body/0",
            "decision":null,"decision_state":null,"review":null,"service_claim":null,
            "service_result":null,"history_tip":0,"logical_bytes":0
        });
        let reference = json!({"request_id":id,"ordinal":0});
        let counts = json!({
            "requests":0,"would_allow":0,"would_refuse":0,"would_undecided":0,
            "would_refer":0,"labels_allow":0,"labels_refuse":0,"agreements":0,
            "corrections":0,"labels_after_undecided":0,"labels_after_refer":0,
            "effect_completed":0,"effect_refused":0,"effect_interrupted":0,
            "effect_not_started":0,"effect_incomplete":0,"effect_unknown":0,"effect_pending":0
        });
        let cases = vec![
            (Table::Requests, vec![s(&id)], current.clone()),
            (
                Table::IdentityAliases,
                vec![s("door"), s("run"), s("run:source")],
                json!({"request_id":id}),
            ),
            (
                Table::History,
                vec![s(&id), u(0)],
                json!({"operation_id":operation,"previous":null,"current":current,"journal":null}),
            ),
            (
                Table::ReviewIds,
                vec![s(&id), s("00000000")],
                json!({"ordinal":0}),
            ),
            (
                Table::Pending,
                vec![s("permission-case"), s("filed"), u(1), s(&id)],
                Value::Null,
            ),
            (
                Table::GatewayMembers,
                vec![s("loop"), s(&"a".repeat(64)), s("filed"), u(1), s(&id)],
                Value::Null,
            ),
            (Table::RunMembers, vec![s("run"), s(&id)], Value::Null),
            (
                Table::Runs,
                vec![s("run")],
                json!({"state":"live","custody":".launch-run","live":0,"pending":0,"corrections":0,"unpublished":0,"logical_bytes":0}),
            ),
            (
                Table::Approvals,
                vec![
                    s("scope"),
                    s("loop"),
                    s("role"),
                    s("tool"),
                    s("cwd"),
                    s(&digest),
                    s(&digest),
                    Field::OptionalString(None),
                    Field::OptionalString(None),
                    u(0),
                    s("event"),
                ],
                json!({"source":reference,"disposition":reference}),
            ),
            (
                Table::Unresolved,
                vec![s(&id)],
                json!({"claim":false,"effect":false,"reply":false,"publication":true}),
            ),
            (
                Table::ShapeMembers,
                vec![s("class"), s("operation"), s("shape"), s(&id)],
                Value::Null,
            ),
            (
                Table::Shapes,
                vec![s("class"), s("operation"), s("shape")],
                json!({"counts":counts,"learned":{"allow":0,"refuse":0,"history":[],"citations":[]}}),
            ),
            (
                Table::LearnedEvidence,
                vec![s("class"), s("operation"), s("shape"), s("allow"), s(&id)],
                json!({"source":reference}),
            ),
            (
                Table::Policy,
                vec![s("attempt"), s("incomplete"), s("")],
                Value::Null,
            ),
            (
                Table::Operations,
                vec![s(&operation)],
                json!({"input":{"command":"command","document":{}},"generation":0,"outcomes":[],"result":{}}),
            ),
            (Table::Payloads, vec![s(&id), s("body/0")], json!({})),
            (
                Table::Metadata,
                vec![s("identity")],
                json!({"schema":1,"store":identity}),
            ),
        ];
        assert_eq!(cases.len(), 17);
        for (table, fields, value) in cases {
            let key = Key::new(table, fields).expect("declared key shape");
            assert_eq!(Key::decode(table, &key.encode()), Ok(key.clone()));
            validate_value(&key, &value, &FixtureDomains)
                .unwrap_or_else(|_| panic!("{}", table.name()));
        }
        let current_key = Key::new(Table::Requests, vec![s(&id)]).expect("request key");
        let mut decided = current.clone();
        decided["state"] = json!("triage-decided");
        decided["decision"] = json!({"answer":{},"reason":"fixture"});
        decided["decision_state"] = json!("triage-decided");
        assert!(validate_value(&current_key, &decided, &FixtureDomains).is_ok());
        decided["kind"] = json!("door-before-effect");
        assert!(validate_value(&current_key, &decided, &FixtureDomains).is_err());
        decided["state"] = json!("adjudicated");
        decided["decision_state"] = json!("adjudicated");
        decided["review"] = json!({"review_id":"00000000","at":"1970-01-01T00:00:00Z","at_ns":0});
        assert!(validate_value(&current_key, &decided, &FixtureDomains).is_err());
        let mut future_body = current;
        future_body["body"] = json!("body/1");
        assert!(validate_value(&current_key, &future_body, &FixtureDomains).is_err());
        let run_key = Key::new(Table::Runs, vec![s("run")]).expect("run key");
        let retired_name_in_live_row = json!({"state":"live","custody":".retired-run","live":0,"pending":0,"corrections":0,"unpublished":0,"logical_bytes":0});
        assert!(validate_value(&run_key, &retired_name_in_live_row, &FixtureDomains).is_err());
        let unresolved_key = Key::new(Table::Unresolved, vec![s(&id)]).expect("unresolved key");
        let absent_membership =
            json!({"claim":false,"effect":false,"reply":false,"publication":false});
        assert!(validate_value(&unresolved_key, &absent_membership, &FixtureDomains).is_err());
    }

    /// ´test:unit:learned-policy-totals-and-nullable-shape-group-match-stored-forms´
    #[test]
    fn learned_policy_totals_and_nullable_shape_group_match_stored_forms() {
        let s = |value: &str| Field::String(value.to_owned());
        let policy_key =
            Key::new(Table::Policy, vec![s("learned"), s(""), s("")]).expect("learned policy key");
        let available = json!({
            "available":true,"reason":null,"group_count":0,"index_bytes":24
        });
        assert!(validate_value(&policy_key, &available, &FixtureDomains).is_ok());
        let mut empty_with_extra_bytes = available.clone();
        empty_with_extra_bytes["index_bytes"] = json!(100);
        assert!(validate_value(&policy_key, &empty_with_extra_bytes, &FixtureDomains).is_err());
        let mut nonempty_with_empty_bytes = available.clone();
        nonempty_with_empty_bytes["group_count"] = json!(3);
        assert!(validate_value(&policy_key, &nonempty_with_empty_bytes, &FixtureDomains).is_err());
        let mut nonempty = available.clone();
        nonempty["group_count"] = json!(1);
        nonempty["index_bytes"] = json!(100);
        assert!(validate_value(&policy_key, &nonempty, &FixtureDomains).is_ok());
        let mut max_groups = nonempty.clone();
        max_groups["group_count"] = json!(512);
        assert!(validate_value(&policy_key, &max_groups, &FixtureDomains).is_ok());
        let mut max_bytes = nonempty.clone();
        max_bytes["index_bytes"] = json!(4_194_304);
        assert!(validate_value(&policy_key, &max_bytes, &FixtureDomains).is_ok());
        let mut missing_total = available;
        missing_total
            .as_object_mut()
            .expect("policy object")
            .remove("index_bytes");
        assert!(validate_value(&policy_key, &missing_total, &FixtureDomains).is_err());
        let mut too_many_groups = max_groups;
        too_many_groups["group_count"] = json!(513);
        assert!(validate_value(&policy_key, &too_many_groups, &FixtureDomains).is_err());
        let mut too_many_bytes = max_bytes;
        too_many_bytes["index_bytes"] = json!(4_194_305);
        assert!(validate_value(&policy_key, &too_many_bytes, &FixtureDomains).is_err());
        let unavailable = json!({
            "available":false,"reason":"group history byte capacity",
            "group_count":null,"index_bytes":null
        });
        assert!(validate_value(&policy_key, &unavailable, &FixtureDomains).is_ok());
        let mut false_total = unavailable;
        false_total["group_count"] = json!(1);
        assert!(validate_value(&policy_key, &false_total, &FixtureDomains).is_err());

        let shape_key = Key::new(Table::Shapes, vec![s("class"), s("operation"), s("shape")])
            .expect("shape key");
        let counts = json!({
            "requests":0,"would_allow":0,"would_refuse":0,"would_undecided":0,
            "would_refer":0,"labels_allow":0,"labels_refuse":0,"agreements":0,
            "corrections":0,"labels_after_undecided":0,"labels_after_refer":0,
            "effect_completed":0,"effect_refused":0,"effect_interrupted":0,
            "effect_not_started":0,"effect_incomplete":0,"effect_unknown":0,
            "effect_pending":0
        });
        assert!(
            validate_value(
                &shape_key,
                &json!({"counts":counts,"learned":null}),
                &FixtureDomains
            )
            .is_ok()
        );
    }

    /// ´test:unit:nested-domain-refusal-governs-addressed-value´
    #[test]
    fn nested_domain_refusal_governs_addressed_value() {
        let id = "0".repeat(64);
        let key = Key::new(Table::Payloads, vec![s(&id), s("body/0")]).expect("payload key");
        let value = json!({});
        assert!(validate_value(&key, &value, &FixtureDomains).is_ok());
        assert!(validate_value(&key, &value, &RejectNested).is_err());
    }

    /// ´test:unit:current-state-rules-match-request-model´
    #[test]
    fn current_state_rules_match_request_model() {
        use crate::{Decision, Kind, Request};

        fn accepts(_: &Value) -> bool {
            true
        }
        fn answers(_: &Value, _: &Value) -> bool {
            true
        }

        let id = "0".repeat(64);
        let key = Key::new(Table::Requests, vec![s(&id)]).expect("request key");
        let kinds = [
            Kind {
                name: "permission-case",
                service: false,
                body: accepts,
                answer: answers,
            },
            Kind {
                name: "door-before-effect",
                service: true,
                body: accepts,
                answer: answers,
            },
        ];
        for kind in &kinds {
            for state in [
                State::Filed,
                State::Marked,
                State::TriageDecided,
                State::Adjudicated,
                State::ServicePending,
                State::Completed,
            ] {
                let mut request = Request::filed(
                    id.clone(),
                    kind.name.into(),
                    json!({}),
                    "actor".into(),
                    "run".into(),
                    1,
                );
                request.state = state;
                if !matches!(state, State::Filed | State::Marked) {
                    request.decision = Some(Decision {
                        answer: json!({}),
                        reason: "fixture".into(),
                    });
                    request.decision_state = Some(if state == State::Adjudicated {
                        State::Adjudicated
                    } else {
                        State::TriageDecided
                    });
                }
                if state == State::Adjudicated {
                    let review = crate::review::next(&id, 100, &[]).expect("review");
                    request.review_history.push(review.clone());
                    request.review = Some(review);
                }
                if state == State::Completed {
                    request.service_claim = Some("claim".into());
                    request.service_result = Some(json!({}));
                }
                let current = json!({
                    "id":id,"kind":kind.name,"worker":"actor","run":"run","filed_ns":1,
                    "state":state.as_str(),"waiter_gone":false,"body":"body/0",
                    "decision":request.decision.clone(),"decision_state":request.decision_state,
                    "review":request.review.clone(),"service_claim":request.service_claim.clone(),
                    "service_result": if state == State::Completed { json!("service-result/0") } else { Value::Null },
                    "history_tip":0,"logical_bytes":0,
                });
                assert_eq!(
                    validate_value(&key, &current, &FixtureDomains).is_ok(),
                    request.validate(&kinds).is_ok(),
                    "kind={} state={}",
                    kind.name,
                    state.as_str(),
                );
            }
        }
    }
}
