//! Outcome/rationale grouping and evidence for reviewed policy changes.
//!
//! Callers retain journals and authorized policy publication; historical effects
//! are never replayed and a successful exit is not authority.

use serde_json::Value;

use crate::record::{EffectPublication, publication_pending};
use crate::request::Judgement;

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
/// A later learned update will add its affected checked group to this view.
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

/// The record portion of the shared calculation; learned updates follow separately.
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
/// The complete learned update will calculate the proposed group itself.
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

/// The two retained capacity reasons of the legacy learned index.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LearnedCapacityReason {
    ShapeIndexCapacity,
    IndexByteCapacity,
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
///
/// This is the capacity portion only: it does not validate or construct a learned
/// group. The complete learned calculation will supply its proposed group.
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
    let new = view
        .proposed_group
        .map(|value| checked_group_bytes(value, ContributionSide::Proposed))
        .transpose()?;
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
