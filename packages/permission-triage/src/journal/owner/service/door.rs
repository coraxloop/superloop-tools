//! Closed door service documents; checked values remain with the live owner.

#![allow(dead_code)] // The door stager consumes these decoded values in its next boundary.

use execute_command::record::FinalWriteObservation;
use serde::{Deserialize, Deserializer, de::Error as _};
use serde_json::Value;

use super::{Error, ServiceAction, failure};

fn required_nullable<'de, D, T>(decoder: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(decoder)
}

fn final_write<'de, D>(decoder: D) -> Result<FinalWriteObservation, D::Error>
where
    D: Deserializer<'de>,
{
    let value = String::deserialize(decoder)?;
    FinalWriteObservation::parse(&value)
        .map_err(|_| D::Error::custom("door final-write observation"))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DoorClaimInput {
    schema: u32,
    id: String,
    claim: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effect {
    schema: u32,
    id: String,
    claim: String,
    result: Value,
    record: Record,
    shape_contribution: ShapeContribution,
    learning_contribution: LearningContribution,
    status_contribution: StatusContribution,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Withdraw {
    schema: u32,
    id: String,
    record: Record,
    shape_contribution: ShapeContribution,
    learning_contribution: LearningContribution,
    status_contribution: StatusContribution,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    schema: u32,
    id: String,
    #[serde(deserialize_with = "final_write")]
    final_write: FinalWriteObservation,
    record: Record,
    shape_contribution: ShapeContribution,
    learning_contribution: LearningContribution,
    status_contribution: StatusContribution,
}

#[derive(Debug)]
pub enum Document {
    Claim(DoorClaimInput),
    Effect(Effect),
    Withdraw(Withdraw),
    Reply(Reply),
}

impl Document {
    pub fn parse(action: ServiceAction, value: &Value) -> Result<Option<Self>, Error> {
        let decode = |error| failure(format!("door service document: {error}"));
        let document = match action {
            ServiceAction::DoorClaim => {
                Self::Claim(serde_json::from_value(value.clone()).map_err(decode)?)
            }
            ServiceAction::DoorEffect => {
                Self::Effect(serde_json::from_value(value.clone()).map_err(decode)?)
            }
            ServiceAction::DoorWithdraw => {
                Self::Withdraw(serde_json::from_value(value.clone()).map_err(decode)?)
            }
            ServiceAction::DoorReply => {
                Self::Reply(serde_json::from_value(value.clone()).map_err(decode)?)
            }
            _ => return Ok(None),
        };
        Ok(Some(document))
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Verdict {
    Allow,
    Refuse,
    Refer,
    Undecided,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Treatment {
    Allow,
    Refuse,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum EffectState {
    Pending,
    Completed,
    Refused,
    Interrupted,
    NotStarted,
    Incomplete,
    Unknown,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Prediction {
    decision: Verdict,
    reason: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Label {
    treatment: Treatment,
    reason: String,
    adjudicator: String,
    at: String,
    request_id: String,
    shape_key: String,
    would_do: Prediction,
    #[serde(deserialize_with = "required_nullable")]
    review_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Feedback {
    adjudicated: bool,
    enforced: bool,
    #[serde(deserialize_with = "required_nullable")]
    would_do: Option<Verdict>,
    #[serde(deserialize_with = "required_nullable")]
    treatment: Option<Treatment>,
    #[serde(deserialize_with = "required_nullable")]
    labelled_at: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RecordHistory {
    filed_at: String,
    would_do: Prediction,
    #[serde(deserialize_with = "required_nullable")]
    label: Option<Label>,
    source_ordinal: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    id: String,
    run: String,
    class: String,
    operation: String,
    shape_key: String,
    feedback: Feedback,
    effect: EffectState,
    #[serde(deserialize_with = "required_nullable")]
    owner_state: Option<String>,
    history: RecordHistory,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Target {
    class: String,
    operation: String,
    shape_key: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShapeMember {
    shape: Target,
    request_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Counts {
    requests: u64,
    would_allow: u64,
    would_refuse: u64,
    would_undecided: u64,
    would_refer: u64,
    labels_allow: u64,
    labels_refuse: u64,
    agreements: u64,
    corrections: u64,
    labels_after_undecided: u64,
    labels_after_refer: u64,
    effect_completed: u64,
    effect_refused: u64,
    effect_interrupted: u64,
    effect_not_started: u64,
    effect_incomplete: u64,
    effect_unknown: u64,
    effect_pending: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CountedShape {
    shape: Target,
    member: ShapeMember,
    counts: Counts,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShapeContribution {
    #[serde(deserialize_with = "required_nullable")]
    old_shape: Option<CountedShape>,
    new_shape: CountedShape,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SummaryTargets {
    run: String,
    class_policy_family: String,
    class_policy_name: String,
    class_policy_detail: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Summary {
    targets: SummaryTargets,
    unresolved_correction: bool,
    unpublished: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StatusContribution {
    #[serde(deserialize_with = "required_nullable")]
    old_summary: Option<Summary>,
    new_summary: Summary,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EvidenceTarget {
    shape: Target,
    label_class: Treatment,
    request_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Evidence {
    target: EvidenceTarget,
    source_request_id: String,
    source_ordinal: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LearnedHistory {
    id: String,
    filed_at: String,
    would_do: Prediction,
    #[serde(deserialize_with = "required_nullable")]
    label: Option<Label>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Group {
    allow: u64,
    refuse: u64,
    history: Vec<LearnedHistory>,
    citations: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Capacity {
    NoGroupUpdate(NoGroupUpdate),
    Updated(UpdatedCapacity),
    Unavailable(UnavailableCapacity),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum NoGroupUpdateKind {
    NoGroupUpdate,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum UpdatedKind {
    Updated,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum UnavailableKind {
    Unavailable,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NoGroupUpdate {
    kind: NoGroupUpdateKind,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UpdatedCapacity {
    kind: UpdatedKind,
    group_count: u64,
    index_bytes: u64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct UnavailableCapacity {
    kind: UnavailableKind,
    reason: CapacityReason,
}

#[derive(Debug, Deserialize)]
enum CapacityReason {
    #[serde(rename = "shape index capacity")]
    ShapeIndex,
    #[serde(rename = "index byte capacity")]
    IndexByte,
    #[serde(rename = "group history byte capacity")]
    GroupHistoryByte,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LearningContribution {
    target: Target,
    #[serde(deserialize_with = "required_nullable")]
    old_evidence: Option<Evidence>,
    #[serde(deserialize_with = "required_nullable")]
    new_evidence: Option<Evidence>,
    #[serde(deserialize_with = "required_nullable")]
    group: Option<Group>,
    capacity: Capacity,
}

#[cfg(test)]
pub mod tests {
    use serde_json::{Value, json};

    use super::{Document, ServiceAction};

    pub fn effect() -> Value {
        let shape = json!({"class":"class","operation":"operation","shape_key":"shape"});
        let counts = json!({"requests":1,"would_allow":0,"would_refuse":0,
            "would_undecided":1,"would_refer":0,"labels_allow":0,"labels_refuse":0,
            "agreements":0,"corrections":0,"labels_after_undecided":0,
            "labels_after_refer":0,"effect_completed":1,"effect_refused":0,
            "effect_interrupted":0,"effect_not_started":0,"effect_incomplete":0,
            "effect_unknown":0,"effect_pending":0});
        json!({"schema":1,"id":"a".repeat(64),"claim":"claim","result":{"outcome":"completed"},
            "record":{"id":"a".repeat(64),"run":"run","class":"class",
                "operation":"operation","shape_key":"shape",
                "feedback":{"adjudicated":false,"enforced":false,"would_do":null,
                    "treatment":null,"labelled_at":null},"effect":"completed",
                "owner_state":null,"history":{"filed_at":"1",
                    "would_do":{"decision":"undecided","reason":""},
                    "label":null,"source_ordinal":0}},
            "shape_contribution":{"old_shape":null,"new_shape":{"shape":shape,
                "member":{"shape":shape,"request_id":"a".repeat(64)},"counts":counts}},
            "learning_contribution":{"target":shape,"old_evidence":null,
                "new_evidence":null,"group":null,"capacity":{"kind":"no-group-update"}},
            "status_contribution":{"old_summary":null,"new_summary":{
                "targets":{"run":"run","class_policy_family":"class",
                    "class_policy_name":"class","class_policy_detail":""},
                "unresolved_correction":false,"unpublished":true}}})
    }

    /// ´test:unit:door-documents-require-every-nested-nullable-member-and-refuse-extras´
    #[test]
    fn door_documents_require_every_nested_nullable_member_and_refuse_extras() {
        let valid = effect();
        assert!(Document::parse(ServiceAction::DoorEffect, &valid).is_ok());

        let mut missing = valid.clone();
        missing
            .pointer_mut("/record/history")
            .expect("history")
            .as_object_mut()
            .expect("history object")
            .remove("label");
        assert!(Document::parse(ServiceAction::DoorEffect, &missing).is_err());

        let mut extra = valid;
        extra
            .pointer_mut("/learning_contribution/capacity")
            .and_then(Value::as_object_mut)
            .expect("capacity object")
            .insert("caller_target".to_owned(), json!("other"));
        assert!(Document::parse(ServiceAction::DoorEffect, &extra).is_err());
    }

    /// ´test:unit:door-reply-decodes-only-shared-local-final-write-values´
    #[test]
    fn door_reply_decodes_only_shared_local_final_write_values() {
        let mut reply = effect();
        reply
            .as_object_mut()
            .expect("effect document")
            .remove("claim");
        reply
            .as_object_mut()
            .expect("effect document")
            .remove("result");
        reply
            .as_object_mut()
            .expect("reply object")
            .insert("final_write".to_owned(), json!("succeeded-locally"));
        assert!(Document::parse(ServiceAction::DoorReply, &reply).is_ok());
        reply
            .as_object_mut()
            .expect("reply object")
            .insert("final_write".to_owned(), json!("received"));
        assert!(Document::parse(ServiceAction::DoorReply, &reply).is_err());
    }

    /// ´test:unit:door-claim-is-closed-without-a-contribution´
    #[test]
    fn door_claim_is_closed_without_a_contribution() {
        let claim = json!({"schema":1,"id":"a".repeat(64),"claim":"claim"});
        assert!(Document::parse(ServiceAction::DoorClaim, &claim).is_ok());
        let mut extra = claim;
        extra
            .as_object_mut()
            .expect("claim object")
            .insert("record".to_owned(), json!({}));
        assert!(Document::parse(ServiceAction::DoorClaim, &extra).is_err());
    }
}
