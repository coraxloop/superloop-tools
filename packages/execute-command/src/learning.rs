//! Outcome/rationale grouping and evidence for reviewed policy changes.
//!
//! Callers retain journals and authorized policy publication; historical effects
//! are never replayed and a successful exit is not authority.

use serde_json::{Value, json};

use crate::record::{EffectPublication, publication_pending};
use crate::request::Judgement;

const LEARNED_HISTORY_MAX_BYTES: u64 = 65_536;

/// Label evidence already authenticated and decoded by the custody owner.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Feedback {
    pub adjudicated: bool,
    pub enforced: bool,
    pub would_do: Option<Judgement>,
    pub treatment: Option<Judgement>,
    pub labelled_at: Option<u128>,
}

impl Feedback {
    /// A correction needs a decided prediction and an opposing reviewed label.
    #[must_use]
    pub fn is_correction(self) -> bool {
        self.adjudicated
            && matches!(self.would_do, Some(Judgement::Allow | Judgement::Refuse))
            && matches!(self.treatment, Some(Judgement::Allow | Judgement::Refuse))
            && self.would_do != self.treatment
    }

    /// Preserve audit until a setting resolves a newer enforced correction.
    #[must_use]
    pub fn correction_pending(self, setting: Option<(bool, Option<u128>)>) -> bool {
        self.enforced
            && self.is_correction()
            && setting.is_none_or(|(audit, set_at)| {
                !audit
                    && self
                        .labelled_at
                        .zip(set_at)
                        .is_none_or(|(label, set)| label >= set)
            })
    }

    /// Group reviewed evidence without treating an undecided prediction as wrong.
    #[must_use]
    pub const fn comparison_group(self) -> Option<&'static str> {
        match (self.would_do, self.treatment) {
            (_, None | Some(Judgement::Refer)) => None,
            (None, _) => Some("labels_after_undecided"),
            (Some(Judgement::Refer), _) => Some("labels_after_refer"),
            (Some(Judgement::Allow), Some(Judgement::Allow))
            | (Some(Judgement::Refuse), Some(Judgement::Refuse)) => Some("agreements"),
            _ => Some("corrections"),
        }
    }
}

/// A policy-change report is evidence for review, never an installed rule.
#[must_use]
pub const fn correction_action() -> &'static str {
    "rubric-row-needed"
}

/// The door's recorded effect bucket; pending is not evidence of an effect.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DoorEffect {
    Pending,
    Completed,
    Refused,
    Interrupted,
    NotStarted,
    Incomplete,
    Unknown,
}

impl DoorEffect {
    #[must_use]
    const fn publication(self) -> EffectPublication {
        if matches!(self, Self::Pending) {
            EffectPublication::Pending
        } else {
            EffectPublication::Recorded
        }
    }
}

/// Domain-validated fields of one checked door record, without storage custody.
#[derive(Clone, Copy, Debug)]
pub struct DoorRequestView<'a> {
    pub id: &'a str,
    pub run: &'a str,
    pub class: &'a str,
    pub operation: &'a str,
    pub shape_key: &'a str,
    pub feedback: Feedback,
    pub effect: DoorEffect,
    pub owner_state: Option<&'a str>,
}

/// Old and proposed record views; a filing has no old record.
#[derive(Clone, Copy, Debug)]
pub struct DoorContributionView<'a> {
    pub before: Option<DoorRequestView<'a>>,
    pub after: DoorRequestView<'a>,
}

/// The checked mode row needed for the unresolved-correction predicate.
#[derive(Clone, Copy, Debug)]
pub struct CheckedContributionRows {
    pub before_mode_setting: Option<(bool, Option<u128>)>,
    pub after_mode_setting: Option<(bool, Option<u128>)>,
}

/// A checked row key, including operation even when the legacy summary merges it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShapeRowTarget {
    pub class: String,
    pub operation: String,
    pub shape_key: String,
}

/// The membership row changed by one request contribution.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShapeMemberTarget {
    pub shape: ShapeRowTarget,
    pub request_id: String,
}

/// The run and class policy rows that hold door-specific summary predicates.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DoorSummaryTargets {
    pub run: String,
    pub class_policy_family: &'static str,
    pub class_policy_name: String,
    pub class_policy_detail: &'static str,
}

/// Exact one-request counters in the serial shape summary.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ShapeCounts {
    pub requests: u64,
    pub would_allow: u64,
    pub would_refuse: u64,
    pub would_undecided: u64,
    pub would_refer: u64,
    pub labels_allow: u64,
    pub labels_refuse: u64,
    pub agreements: u64,
    pub corrections: u64,
    pub labels_after_undecided: u64,
    pub labels_after_refer: u64,
    pub effect_completed: u64,
    pub effect_refused: u64,
    pub effect_interrupted: u64,
    pub effect_not_started: u64,
    pub effect_incomplete: u64,
    pub effect_unknown: u64,
    pub effect_pending: u64,
}

/// The target follows the validated record; the caller does not choose it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TargetedShapeContribution {
    pub shape: ShapeRowTarget,
    pub member: ShapeMemberTarget,
    pub counts: ShapeCounts,
}

/// The class and run summary predicates of one checked record.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DoorSummaryContribution {
    pub targets: DoorSummaryTargets,
    pub unresolved_correction: bool,
    pub unpublished: bool,
}

/// The record portion of the shared calculation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DoorRecordContribution {
    pub old_shape: Option<TargetedShapeContribution>,
    pub new_shape: TargetedShapeContribution,
    pub old_summary: Option<DoorSummaryContribution>,
    pub new_summary: DoorSummaryContribution,
}

/// A domain interpretation fault, not a worker-facing persistence refusal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DoorContributionError {
    InvalidCommittedState,
    ProposedValueConflict,
    UnavailableInterpretation,
    Arithmetic(ContributionSide),
}

/// Identifies which side supplied an invalid arithmetic operand.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContributionSide {
    Committed,
    Proposed,
}

/// Checked learned-index totals and the one affected group encoding.
#[derive(Clone, Copy, Debug)]
pub struct LearnedCapacityView<'a> {
    pub available: bool,
    pub group_count: Option<u64>,
    pub index_bytes: Option<u64>,
    pub class: &'a str,
    pub operation: &'a str,
    pub shape_key: &'a str,
    pub prior_group: Option<&'a Value>,
    pub proposed_group: Option<&'a Value>,
}

/// The learning-maintenance outcome, never a request-transition refusal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LearnedCapacityOutcome {
    NoGroupUpdate,
    Updated { group_count: u64, index_bytes: u64 },
    Unavailable(LearnedCapacityReason),
}

/// Capacity reasons retained by the bounded learned projection.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LearnedCapacityReason {
    ShapeIndexCapacity,
    IndexByteCapacity,
    GroupHistoryByteCapacity,
}

/// One checked door history element, retaining its exact validated JSON fields.
#[derive(Clone, Copy, Debug)]
pub struct DoorLearnedHistoryRow<'a> {
    pub filed_at: &'a str,
    pub would_do: &'a Value,
    pub label: &'a Value,
    pub source_ordinal: u64,
}

/// Whether the owner validated a newly appended label history entry.
/// Equal label values, including their time, do not erase a recording event.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CheckedLabelRecording<'a> {
    NoNewLabel,
    NewlyRecordedLabel {
        request_id: &'a str,
        history_ordinal: u64,
    },
}

/// The checked affected learned row and the domain values of its transition.
#[derive(Clone, Copy, Debug)]
pub struct CheckedLearnedRows<'a> {
    pub before: Option<DoorLearnedHistoryRow<'a>>,
    pub after: DoorLearnedHistoryRow<'a>,
    pub label_recording: CheckedLabelRecording<'a>,
    pub prior_group: Option<&'a Value>,
    pub available: bool,
    pub group_count: Option<u64>,
    pub index_bytes: Option<u64>,
    /// Retirement retains learned evidence without rewriting the bounded group.
    pub retirement: bool,
}

/// The row key is derived from the checked request and its current label.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LearnedEvidenceTarget {
    pub shape: ShapeRowTarget,
    pub label_class: &'static str,
    pub request_id: String,
}

/// The immutable history reference stored in the learned-evidence row.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LearnedEvidenceContribution {
    pub target: LearnedEvidenceTarget,
    pub source_request_id: String,
    pub source_ordinal: u64,
}

/// The candidate bounded group is present only when learning remains available.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DoorLearnedContribution {
    pub target: ShapeRowTarget,
    pub old_evidence: Option<LearnedEvidenceContribution>,
    pub new_evidence: Option<LearnedEvidenceContribution>,
    pub group: Option<Value>,
    pub capacity: LearnedCapacityOutcome,
}

/// Every door-specific contribution for one checked request transition.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DoorContribution {
    pub record: DoorRecordContribution,
    pub learned: DoorLearnedContribution,
}

fn checked_group_bytes(
    value: &Value,
    side: ContributionSide,
) -> Result<u64, DoorContributionError> {
    if !value.is_object() {
        return Err(match side {
            ContributionSide::Committed => DoorContributionError::InvalidCommittedState,
            ContributionSide::Proposed => DoorContributionError::ProposedValueConflict,
        });
    }
    let bytes = serde_json::to_vec(value).map_err(|_| match side {
        ContributionSide::Committed => DoorContributionError::InvalidCommittedState,
        ContributionSide::Proposed => DoorContributionError::ProposedValueConflict,
    })?;
    u64::try_from(bytes.len()).map_err(|_| DoorContributionError::Arithmetic(side))
}

fn checked_history_bytes(
    value: &Value,
    side: ContributionSide,
) -> Result<u64, DoorContributionError> {
    let rows = value
        .get("history")
        .and_then(Value::as_array)
        .ok_or(match side {
            ContributionSide::Committed => DoorContributionError::InvalidCommittedState,
            ContributionSide::Proposed => DoorContributionError::ProposedValueConflict,
        })?;
    let bytes = serde_json::to_vec(rows).map_err(|_| match side {
        ContributionSide::Committed => DoorContributionError::InvalidCommittedState,
        ContributionSide::Proposed => DoorContributionError::ProposedValueConflict,
    })?;
    u64::try_from(bytes.len()).map_err(|_| DoorContributionError::Arithmetic(side))
}

fn capacity_after_change(
    count: u64,
    bytes: u64,
    key_bytes: u64,
    old: Option<u64>,
    new: Option<u64>,
) -> Result<(u64, u64), DoorContributionError> {
    match (old, new) {
        (None, None) => Ok((count, bytes)),
        (Some(old), Some(new)) => Ok((
            count,
            bytes
                .checked_sub(old)
                .ok_or(DoorContributionError::Arithmetic(
                    ContributionSide::Committed,
                ))?
                .checked_add(new)
                .ok_or(DoorContributionError::Arithmetic(
                    ContributionSide::Proposed,
                ))?,
        )),
        (None, Some(new)) => {
            let member = key_bytes
                .checked_add(1)
                .and_then(|size| size.checked_add(new))
                .and_then(|size| size.checked_add(u64::from(count > 0)))
                .ok_or(DoorContributionError::Arithmetic(
                    ContributionSide::Proposed,
                ))?;
            Ok((
                count
                    .checked_add(1)
                    .ok_or(DoorContributionError::Arithmetic(
                        ContributionSide::Proposed,
                    ))?,
                bytes
                    .checked_add(member)
                    .ok_or(DoorContributionError::Arithmetic(
                        ContributionSide::Proposed,
                    ))?,
            ))
        }
        (Some(old), None) => {
            let member = key_bytes
                .checked_add(1)
                .and_then(|size| size.checked_add(old))
                .and_then(|size| size.checked_add(u64::from(count > 1)))
                .ok_or(DoorContributionError::Arithmetic(
                    ContributionSide::Committed,
                ))?;
            Ok((
                count - 1,
                bytes
                    .checked_sub(member)
                    .ok_or(DoorContributionError::Arithmetic(
                        ContributionSide::Committed,
                    ))?,
            ))
        }
    }
}

/// Derive capacity from the checked total and the affected group's canonical encoding.
/// The candidate history is measured after ordering and eight-entry truncation.
///
/// # Errors
/// Refuses inconsistent checked totals, malformed group values or arithmetic overflow.
pub fn derive_learned_capacity(
    view: LearnedCapacityView<'_>,
) -> Result<LearnedCapacityOutcome, DoorContributionError> {
    if !view.available {
        return if view.group_count.is_none()
            && view.index_bytes.is_none()
            && view.proposed_group.is_none()
        {
            Ok(LearnedCapacityOutcome::NoGroupUpdate)
        } else if view.proposed_group.is_some() {
            Err(DoorContributionError::ProposedValueConflict)
        } else {
            Err(DoorContributionError::InvalidCommittedState)
        };
    }
    let (Some(count), Some(bytes)) = (view.group_count, view.index_bytes) else {
        return Err(DoorContributionError::InvalidCommittedState);
    };
    if count > 512 || !(24..=4_194_304).contains(&bytes) || (count == 0) != (bytes == 24) {
        return Err(DoorContributionError::InvalidCommittedState);
    }
    if view.prior_group.is_some() && count == 0 {
        return Err(DoorContributionError::InvalidCommittedState);
    }
    if [view.class, view.operation, view.shape_key]
        .iter()
        .any(|part| part.is_empty())
    {
        return Err(DoorContributionError::ProposedValueConflict);
    }
    let key = serde_json::to_string(&[view.class, view.operation, view.shape_key])
        .map_err(|_| DoorContributionError::ProposedValueConflict)?;
    let encoded_key =
        serde_json::to_string(&key).map_err(|_| DoorContributionError::ProposedValueConflict)?;
    let key_bytes = u64::try_from(encoded_key.len())
        .map_err(|_| DoorContributionError::Arithmetic(ContributionSide::Proposed))?;
    let old = view
        .prior_group
        .map(|value| checked_group_bytes(value, ContributionSide::Committed))
        .transpose()?;
    if let Some(group) = view.prior_group
        && checked_history_bytes(group, ContributionSide::Committed)? > LEARNED_HISTORY_MAX_BYTES
    {
        return Err(DoorContributionError::InvalidCommittedState);
    }
    let new = view
        .proposed_group
        .map(|value| checked_group_bytes(value, ContributionSide::Proposed))
        .transpose()?;
    if let Some(group) = view.proposed_group
        && checked_history_bytes(group, ContributionSide::Proposed)? > LEARNED_HISTORY_MAX_BYTES
    {
        return Ok(LearnedCapacityOutcome::Unavailable(
            LearnedCapacityReason::GroupHistoryByteCapacity,
        ));
    }
    let (next_count, next_bytes) = capacity_after_change(count, bytes, key_bytes, old, new)?;
    if next_count > 512 {
        Ok(LearnedCapacityOutcome::Unavailable(
            LearnedCapacityReason::ShapeIndexCapacity,
        ))
    } else if next_bytes > 4_194_304 {
        Ok(LearnedCapacityOutcome::Unavailable(
            LearnedCapacityReason::IndexByteCapacity,
        ))
    } else {
        Ok(LearnedCapacityOutcome::Updated {
            group_count: next_count,
            index_bytes: next_bytes,
        })
    }
}

fn one_record(
    value: DoorRequestView<'_>,
    setting: Option<(bool, Option<u128>)>,
    side: ContributionSide,
) -> Result<(TargetedShapeContribution, DoorSummaryContribution), DoorContributionError> {
    if [
        value.id,
        value.run,
        value.class,
        value.operation,
        value.shape_key,
    ]
    .iter()
    .any(|part| part.is_empty())
        || value.feedback.treatment == Some(Judgement::Refer)
    {
        return Err(match side {
            ContributionSide::Committed => DoorContributionError::InvalidCommittedState,
            ContributionSide::Proposed => DoorContributionError::ProposedValueConflict,
        });
    }
    let mut counts = ShapeCounts {
        requests: 1,
        ..ShapeCounts::default()
    };
    match value.feedback.would_do {
        Some(Judgement::Allow) => counts.would_allow = 1,
        Some(Judgement::Refuse) => counts.would_refuse = 1,
        Some(Judgement::Refer) => counts.would_refer = 1,
        None => counts.would_undecided = 1,
    }
    match value.feedback.treatment {
        Some(Judgement::Allow) => counts.labels_allow = 1,
        Some(Judgement::Refuse) => counts.labels_refuse = 1,
        Some(Judgement::Refer) => {
            return Err(match side {
                ContributionSide::Committed => DoorContributionError::InvalidCommittedState,
                ContributionSide::Proposed => DoorContributionError::ProposedValueConflict,
            });
        }
        None => {}
    }
    if value.feedback.treatment.is_some() {
        match value.feedback.comparison_group() {
            Some("agreements") => counts.agreements = 1,
            Some("corrections") => counts.corrections = 1,
            Some("labels_after_undecided") => counts.labels_after_undecided = 1,
            Some("labels_after_refer") => counts.labels_after_refer = 1,
            _ => return Err(DoorContributionError::UnavailableInterpretation),
        }
    }
    match value.effect {
        DoorEffect::Pending => counts.effect_pending = 1,
        DoorEffect::Completed => counts.effect_completed = 1,
        DoorEffect::Refused => counts.effect_refused = 1,
        DoorEffect::Interrupted => counts.effect_interrupted = 1,
        DoorEffect::NotStarted => counts.effect_not_started = 1,
        DoorEffect::Incomplete => counts.effect_incomplete = 1,
        DoorEffect::Unknown => counts.effect_unknown = 1,
    }
    let shape_key = ShapeRowTarget {
        class: value.class.to_owned(),
        operation: value.operation.to_owned(),
        shape_key: value.shape_key.to_owned(),
    };
    let shape = TargetedShapeContribution {
        member: ShapeMemberTarget {
            shape: shape_key.clone(),
            request_id: value.id.to_owned(),
        },
        shape: shape_key,
        counts,
    };
    let summary = DoorSummaryContribution {
        targets: DoorSummaryTargets {
            run: value.run.to_owned(),
            class_policy_family: "class",
            class_policy_name: value.class.to_owned(),
            class_policy_detail: "",
        },
        unresolved_correction: value.feedback.correction_pending(setting),
        unpublished: publication_pending(value.owner_state, value.effect.publication()),
    };
    Ok((shape, summary))
}

/// Derive old and new record contributions without reading or changing storage.
///
/// The receiving owner compares these target keys and values with the proposed
/// contribution inside its live mutation. This function does not yet update a
/// learned group and must not be used as the complete door contribution check.
///
/// # Errors
/// Refuses inconsistent request identity or invalid checked domain fields.
pub fn calculate_door_record_contributions(
    view: DoorContributionView<'_>,
    checked: CheckedContributionRows,
) -> Result<DoorRecordContribution, DoorContributionError> {
    if view
        .before
        .is_some_and(|before| before.id != view.after.id || before.run != view.after.run)
    {
        return Err(DoorContributionError::ProposedValueConflict);
    }
    let old = view
        .before
        .map(|before| {
            one_record(
                before,
                checked.before_mode_setting,
                ContributionSide::Committed,
            )
        })
        .transpose()?;
    let (new_shape, new_summary) = one_record(
        view.after,
        checked.after_mode_setting,
        ContributionSide::Proposed,
    )?;
    Ok(DoorRecordContribution {
        old_shape: old.as_ref().map(|(shape, _)| shape.clone()),
        new_shape,
        old_summary: old.map(|(_, summary)| summary),
        new_summary,
    })
}

fn learned_evidence(
    request: DoorRequestView<'_>,
    source_ordinal: u64,
) -> Option<LearnedEvidenceContribution> {
    let label_class = match request.feedback.treatment {
        Some(Judgement::Allow) => "allow",
        Some(Judgement::Refuse) => "refuse",
        None | Some(Judgement::Refer) => return None,
    };
    Some(LearnedEvidenceContribution {
        target: LearnedEvidenceTarget {
            shape: ShapeRowTarget {
                class: request.class.to_owned(),
                operation: request.operation.to_owned(),
                shape_key: request.shape_key.to_owned(),
            },
            label_class,
            request_id: request.id.to_owned(),
        },
        source_request_id: request.id.to_owned(),
        source_ordinal,
    })
}

fn checked_label_source(
    request: DoorRequestView<'_>,
    before: Option<DoorLearnedHistoryRow<'_>>,
    after: DoorLearnedHistoryRow<'_>,
    recording: CheckedLabelRecording<'_>,
) -> Result<u64, DoorContributionError> {
    match recording {
        CheckedLabelRecording::NoNewLabel => {
            let source = if let Some(old) = before {
                if old.label != after.label {
                    return Err(DoorContributionError::ProposedValueConflict);
                }
                old.source_ordinal
            } else {
                if !after.label.is_null() {
                    return Err(DoorContributionError::ProposedValueConflict);
                }
                0
            };
            if after.source_ordinal != source {
                return Err(DoorContributionError::ProposedValueConflict);
            }
            Ok(source)
        }
        CheckedLabelRecording::NewlyRecordedLabel {
            request_id,
            history_ordinal,
        } => {
            if request_id != request.id
                || after.label.is_null()
                || after.source_ordinal != history_ordinal
                || before.is_some_and(|old| history_ordinal <= old.source_ordinal)
            {
                return Err(DoorContributionError::ProposedValueConflict);
            }
            Ok(history_ordinal)
        }
    }
}

fn validate_learned_history_row(
    request: DoorRequestView<'_>,
    row: DoorLearnedHistoryRow<'_>,
    side: ContributionSide,
) -> Result<(), DoorContributionError> {
    let fault = match side {
        ContributionSide::Committed => DoorContributionError::InvalidCommittedState,
        ContributionSide::Proposed => DoorContributionError::ProposedValueConflict,
    };
    if request.id.is_empty()
        || request.id.len() > 160
        || row.filed_at.is_empty()
        || !row.would_do.is_object()
    {
        return Err(fault);
    }
    let prediction = match request.feedback.would_do {
        Some(Judgement::Allow) => "allow",
        Some(Judgement::Refuse) => "refuse",
        Some(Judgement::Refer) => "refer",
        None => "undecided",
    };
    if row.would_do["decision"] != prediction {
        return Err(fault);
    }
    let treatment = match request.feedback.treatment {
        Some(Judgement::Allow) => Some("allow"),
        Some(Judgement::Refuse) => Some("refuse"),
        None => None,
        Some(Judgement::Refer) => return Err(fault),
    };
    if treatment.is_some_and(|value| row.label["treatment"] != value)
        || treatment.is_none() && !row.label.is_null()
    {
        return Err(fault);
    }
    Ok(())
}

fn checked_prior_group(value: &Value) -> Result<Value, DoorContributionError> {
    let Some(group) = value.as_object() else {
        return Err(DoorContributionError::InvalidCommittedState);
    };
    if group.len() != 4
        || !["allow", "refuse", "history", "citations"]
            .iter()
            .all(|field| group.contains_key(*field))
        || value["allow"].as_u64().is_none()
        || value["refuse"].as_u64().is_none()
        || value["history"]
            .as_array()
            .is_none_or(|rows| rows.len() > 8)
        || value["citations"]
            .as_array()
            .is_none_or(|rows| rows.len() > 8)
        || value["citations"].as_array().is_some_and(|rows| {
            rows.iter().any(|id| {
                id.as_str()
                    .is_none_or(|id| id.len() > 160 || id.trim().is_empty())
            })
        })
        || (value["allow"].as_u64().unwrap_or_default() > 0
            || value["refuse"].as_u64().unwrap_or_default() > 0)
            && value["citations"].as_array().is_some_and(Vec::is_empty)
        || checked_history_bytes(value, ContributionSide::Committed)? > LEARNED_HISTORY_MAX_BYTES
    {
        return Err(DoorContributionError::InvalidCommittedState);
    }
    Ok(value.clone())
}

fn update_bounded_group(
    request: DoorRequestView<'_>,
    before: Option<DoorRequestView<'_>>,
    row: DoorLearnedHistoryRow<'_>,
    prior: Option<&Value>,
) -> Result<Value, DoorContributionError> {
    let mut group = prior
        .map(checked_prior_group)
        .transpose()?
        .unwrap_or_else(|| json!({"allow":0,"refuse":0,"history":[],"citations":[]}));
    if let Some(treatment) = request.feedback.treatment
        && before.is_none_or(|old| old.feedback.treatment.is_none())
    {
        let key = match treatment {
            Judgement::Allow => "allow",
            Judgement::Refuse => "refuse",
            Judgement::Refer => return Err(DoorContributionError::ProposedValueConflict),
        };
        let credit = group[key]
            .as_u64()
            .and_then(|count| count.checked_add(1))
            .ok_or(DoorContributionError::Arithmetic(
                ContributionSide::Proposed,
            ))?;
        group[key] = json!(credit);
        let citations = group["citations"]
            .as_array_mut()
            .ok_or(DoorContributionError::InvalidCommittedState)?;
        citations.insert(0, json!(request.id));
        citations.truncate(8);
    }
    let history = group["history"]
        .as_array_mut()
        .ok_or(DoorContributionError::InvalidCommittedState)?;
    history.retain(|old| old["id"] != request.id);
    history.push(json!({"id":request.id,"filed_at":row.filed_at,
        "would_do":row.would_do,"label":row.label}));
    history.sort_by(|a, b| {
        let time = |value: &Value| {
            value["filed_at"]
                .as_str()
                .and_then(|text| text.parse::<u128>().ok())
                .unwrap_or(0)
        };
        time(b)
            .cmp(&time(a))
            .then_with(|| b["id"].as_str().cmp(&a["id"].as_str()))
    });
    history.truncate(8);
    Ok(group)
}

/// Calculate the record, learned evidence and bounded group from checked inputs.
/// This reads no storage. The owner compares the targets and values before staging.
///
/// # Errors
/// Refuses inconsistent checked evidence, invalid stored groups and arithmetic faults.
pub fn calculate_door_contributions(
    view: DoorContributionView<'_>,
    checked: CheckedContributionRows,
    learned: CheckedLearnedRows<'_>,
) -> Result<DoorContribution, DoorContributionError> {
    let record = calculate_door_record_contributions(view, checked)?;
    if learned.retirement
        && view.before.is_none_or(|before| {
            before.feedback != view.after.feedback
                || before.class != view.after.class
                || before.operation != view.after.operation
                || before.shape_key != view.after.shape_key
        })
    {
        return Err(DoorContributionError::ProposedValueConflict);
    }
    if let (Some(before), Some(history)) = (view.before, learned.before) {
        validate_learned_history_row(before, history, ContributionSide::Committed)?;
    } else if view.before.is_some() != learned.before.is_some() {
        return Err(DoorContributionError::ProposedValueConflict);
    }
    validate_learned_history_row(view.after, learned.after, ContributionSide::Proposed)?;
    let new_source = checked_label_source(
        view.after,
        learned.before,
        learned.after,
        learned.label_recording,
    )?;
    let old_evidence = view
        .before
        .zip(learned.before)
        .and_then(|(request, history)| learned_evidence(request, history.source_ordinal));
    let new_evidence = if learned.retirement {
        old_evidence.clone()
    } else {
        learned_evidence(view.after, new_source)
    };
    let target = record.new_shape.shape.clone();
    let (group, capacity) = if learned.retirement || !learned.available {
        if !learned.available && (learned.group_count.is_some() || learned.index_bytes.is_some()) {
            return Err(DoorContributionError::InvalidCommittedState);
        }
        (None, LearnedCapacityOutcome::NoGroupUpdate)
    } else {
        let candidate =
            update_bounded_group(view.after, view.before, learned.after, learned.prior_group)?;
        let outcome = derive_learned_capacity(LearnedCapacityView {
            available: learned.available,
            group_count: learned.group_count,
            index_bytes: learned.index_bytes,
            class: view.after.class,
            operation: view.after.operation,
            shape_key: view.after.shape_key,
            prior_group: learned.prior_group,
            proposed_group: Some(&candidate),
        })?;
        let group = matches!(outcome, LearnedCapacityOutcome::Updated { .. }).then_some(candidate);
        (group, outcome)
    };
    Ok(DoorContribution {
        record,
        learned: DoorLearnedContribution {
            target,
            old_evidence,
            new_evidence,
            group,
            capacity,
        },
    })
}
