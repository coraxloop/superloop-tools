//! Pure, versioned conversion reports. Source adapters remain responsible for evidence.

use serde::{Deserialize, Serialize};

/// The second report schema adds explicit record absence and early entry failure.
pub const SCHEMA: u32 = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Complete,
    RefusedUnchanged,
    StoppedHeld,
    EntryFailed,
}

impl Outcome {
    #[must_use]
    pub const fn exit_status(self) -> i32 {
        match self {
            Self::Complete => 0,
            Self::RefusedUnchanged => 1,
            Self::StoppedHeld => 3,
            Self::EntryFailed => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportKind {
    Readiness,
    Begin,
    Preview,
    Apply,
    Resume,
    Return,
    Status,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServingState {
    HeldParticipantsStopped,
    OriginalRoutesServing,
    PreviousSetServing,
    NewSetServing,
    NotObserved,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ParticipantsMayWork {
    Yes,
    No,
    Unknown,
}

/// A selection observation alone supplies no serving observation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SelectionObservation {
    NotTaken,
    Observed { value: String },
    Unavailable { reason: String },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RecordState {
    NotRead,
    Present,
    NoConversion,
    Unreadable,
}

/// Evidence provenance is checked by the future owner adapter, not by this value.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ServingObservation {
    NotObserved,
    Observed {
        state: ServingState,
        participants_may_work: ParticipantsMayWork,
        evidence: String,
    },
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ActV1 {
    SuppressionStarted,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CompletedAct {
    pub act: ActV1,
    pub instant_utc: String,
    pub wall_seconds: f64,
    pub actor: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ObservedExpected {
    pub scope: String,
    pub observed: String,
    pub expected: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Action {
    pub act: ActV1,
    pub role: String,
    pub registered_party: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct PermittedChoice {
    #[serde(flatten)]
    pub action: Action,
    pub leaves_serving_state: ServingState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AttestationState {
    Verified,
    Missing,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Attestation {
    pub route: String,
    pub act: ActV1,
    pub holder: String,
    pub instant_utc: Option<String>,
    pub receipt: Option<String>,
    pub state: AttestationState,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ReportError {
    MissingIdentity,
    MissingParty,
    MissingServingEvidence,
    InvalidDigest,
    InvalidAttestation,
    InvalidInstant,
    InvalidReadiness,
    InvalidWall,
    InconsistentObservation,
    InvalidRecordState,
    MissingEntryFailureReason,
}

/// The caller supplies a typed phase; this boundary does not decide phase values.
#[derive(Clone, Debug)]
pub struct ReportInput<Phase> {
    pub report_kind: ReportKind,
    pub registered_store: String,
    pub maintenance_id: Option<String>,
    pub recorded_phase: Option<Phase>,
    pub record_state: RecordState,
    pub record_read_at_utc: Option<String>,
    pub last_completed_phase_at_utc: Option<String>,
    pub selection_observation: SelectionObservation,
    pub selection_observed_at_utc: Option<String>,
    pub serving_observation: ServingObservation,
    pub serving_observed_at_utc: Option<String>,
    pub observations_conclusive: bool,
    pub observed_expected: Vec<ObservedExpected>,
    pub completed_acts: Vec<CompletedAct>,
    pub next_action: Option<Action>,
    pub permitted_choices: Vec<PermittedChoice>,
    pub attestations: Vec<Attestation>,
    pub preview_sha256: Option<String>,
    pub outcome: Outcome,
    pub entry_failure_reason: Option<String>,
    pub wall_seconds: f64,
}

/// One captured result is the input to both renderings.
#[derive(Clone, Debug, Serialize)]
pub struct Report<Phase> {
    schema: u32,
    #[serde(rename = "report_kind")]
    kind: ReportKind,
    registered_store: String,
    maintenance_id: Option<String>,
    recorded_phase: Option<Phase>,
    record_state: RecordState,
    record_read_at_utc: Option<String>,
    last_completed_phase_at_utc: Option<String>,
    selection_observation: SelectionObservation,
    selection_observed_at_utc: Option<String>,
    serving_state: ServingState,
    serving_observed_at_utc: Option<String>,
    participants_may_work: ParticipantsMayWork,
    observations_conclusive: bool,
    observed_expected: Vec<ObservedExpected>,
    completed_acts: Vec<CompletedAct>,
    next_action: Option<Action>,
    permitted_choices: Vec<PermittedChoice>,
    attestations: Vec<Attestation>,
    preview_sha256: Option<String>,
    outcome: Outcome,
    entry_failure_reason: Option<String>,
    wall_seconds: f64,
}

fn token<T: Serialize>(value: &T) -> Result<String, serde_json::Error> {
    Ok(serde_json::to_string(value)?.trim_matches('"').to_owned())
}

fn valid_utc_instant(value: &str) -> bool {
    value.ends_with('Z') && lane_lifecycle::parse_utc_instant(value).is_some()
}

fn validate_acts(acts: &[CompletedAct]) -> Result<(), ReportError> {
    if acts.iter().any(|act| !valid_utc_instant(&act.instant_utc)) {
        return Err(ReportError::InvalidInstant);
    }
    if acts.iter().any(|act| act.actor.trim().is_empty()) {
        return Err(ReportError::MissingParty);
    }
    if acts
        .iter()
        .any(|act| !act.wall_seconds.is_finite() || act.wall_seconds < 0.0)
    {
        return Err(ReportError::InvalidWall);
    }
    Ok(())
}

fn validate_observations<Phase>(input: &ReportInput<Phase>) -> Result<(), ReportError> {
    if input
        .record_read_at_utc
        .as_deref()
        .is_some_and(|value| !valid_utc_instant(value))
        || input
            .last_completed_phase_at_utc
            .as_deref()
            .is_some_and(|value| !valid_utc_instant(value))
        || input
            .selection_observed_at_utc
            .as_deref()
            .is_some_and(|value| !valid_utc_instant(value))
        || input
            .serving_observed_at_utc
            .as_deref()
            .is_some_and(|value| !valid_utc_instant(value))
    {
        return Err(ReportError::InvalidInstant);
    }
    if matches!(&input.selection_observation, SelectionObservation::NotTaken)
        != input.selection_observed_at_utc.is_none()
        || matches!(
            &input.serving_observation,
            ServingObservation::Observed { .. }
        ) && input.serving_observed_at_utc.is_none()
    {
        return Err(ReportError::InvalidInstant);
    }
    if input.outcome != Outcome::EntryFailed
        && input.record_state != RecordState::NoConversion
        && (input.selection_observed_at_utc.is_none() || input.serving_observed_at_utc.is_none())
    {
        return Err(ReportError::InvalidInstant);
    }
    if input.attestations.iter().any(|a| match a.state {
        AttestationState::Verified => {
            a.receipt.as_ref().is_none_or(|r| r.trim().is_empty())
                || a.instant_utc.as_ref().is_none_or(|s| !valid_utc_instant(s))
        }
        AttestationState::Missing => a.receipt.is_some() || a.instant_utc.is_some(),
    }) {
        return Err(ReportError::InvalidAttestation);
    }
    if input.observations_conclusive
        && (matches!(
            &input.selection_observation,
            SelectionObservation::Unavailable { .. } | SelectionObservation::NotTaken
        ) || matches!(&input.serving_observation, ServingObservation::NotObserved)
            || input
                .attestations
                .iter()
                .any(|a| a.state == AttestationState::Missing))
    {
        return Err(ReportError::InconsistentObservation);
    }
    Ok(())
}

fn validate_record_shape<Phase>(input: &ReportInput<Phase>) -> Result<(), ReportError> {
    if input.outcome == Outcome::EntryFailed {
        if input
            .entry_failure_reason
            .as_deref()
            .is_none_or(|value| value.trim().is_empty())
        {
            return Err(ReportError::MissingEntryFailureReason);
        }
    } else if input.entry_failure_reason.is_some() {
        return Err(ReportError::InvalidRecordState);
    }
    match input.record_state {
        RecordState::NotRead => {
            if input.report_kind != ReportKind::Readiness && input.outcome != Outcome::EntryFailed
                || input.recorded_phase.is_some()
                || input.record_read_at_utc.is_some()
                || input.last_completed_phase_at_utc.is_some()
            {
                return Err(ReportError::InvalidRecordState);
            }
        }
        RecordState::Present => {
            if input.maintenance_id.is_none()
                || input.recorded_phase.is_none()
                || input.report_kind == ReportKind::Status
                    && (input.record_read_at_utc.is_none()
                        || input.last_completed_phase_at_utc.is_none())
            {
                return Err(ReportError::InvalidRecordState);
            }
        }
        RecordState::NoConversion => {
            if input.report_kind != ReportKind::Status
                || input.outcome != Outcome::Complete
                || input.maintenance_id.is_some()
                || input.recorded_phase.is_some()
                || input.record_read_at_utc.is_none()
                || input.last_completed_phase_at_utc.is_some()
            {
                return Err(ReportError::InvalidRecordState);
            }
        }
        RecordState::Unreadable => {
            if input.outcome != Outcome::EntryFailed
                || input.recorded_phase.is_some()
                || input.last_completed_phase_at_utc.is_some()
            {
                return Err(ReportError::InvalidRecordState);
            }
        }
    }
    Ok(())
}

impl<Phase: Serialize> Report<Phase> {
    /// Validates caller-supplied fields and captures one report for both renderings.
    ///
    /// # Errors
    ///
    /// Returns a typed error when an identity, party, serving observation, digest,
    /// instant, attestation, or wall is missing or invalid for the report kind.
    pub fn capture(input: ReportInput<Phase>) -> Result<Self, ReportError> {
        if input.registered_store.trim().is_empty()
            || input
                .maintenance_id
                .as_ref()
                .is_some_and(|s| s.trim().is_empty())
        {
            return Err(ReportError::MissingIdentity);
        }
        if input.report_kind == ReportKind::Readiness {
            if input.maintenance_id.is_some()
                || input.recorded_phase.is_some()
                || input.preview_sha256.is_some()
                || input.record_state != RecordState::NotRead
            {
                return Err(ReportError::InvalidReadiness);
            }
        } else if input.report_kind != ReportKind::Status
            && input.outcome != Outcome::EntryFailed
            && input.maintenance_id.is_none()
        {
            return Err(ReportError::MissingIdentity);
        }
        validate_record_shape(&input)?;
        if input
            .next_action
            .as_ref()
            .is_some_and(|a| a.registered_party.trim().is_empty())
            || input
                .permitted_choices
                .iter()
                .any(|c| c.action.registered_party.trim().is_empty())
        {
            return Err(ReportError::MissingParty);
        }
        if input.report_kind != ReportKind::Preview && input.preview_sha256.is_some() {
            return Err(ReportError::InvalidDigest);
        }
        if input
            .preview_sha256
            .as_deref()
            .is_some_and(|digest| parse_acceptance_digest(digest).is_err())
        {
            return Err(ReportError::InvalidDigest);
        }
        if input.report_kind == ReportKind::Preview
            && input.outcome == Outcome::Complete
            && input.preview_sha256.is_none()
        {
            return Err(ReportError::InvalidDigest);
        }
        validate_acts(&input.completed_acts)?;
        validate_observations(&input)?;
        if !input.wall_seconds.is_finite() || input.wall_seconds < 0.0 {
            return Err(ReportError::InvalidWall);
        }
        let (serving_state, participants_may_work) = match input.serving_observation {
            ServingObservation::NotObserved => {
                (ServingState::NotObserved, ParticipantsMayWork::Unknown)
            }
            ServingObservation::Observed {
                state,
                participants_may_work,
                evidence,
            } => {
                if evidence.trim().is_empty() || state == ServingState::NotObserved {
                    return Err(ReportError::MissingServingEvidence);
                }
                if state == ServingState::HeldParticipantsStopped
                    && participants_may_work == ParticipantsMayWork::Yes
                {
                    return Err(ReportError::InconsistentObservation);
                }
                (state, participants_may_work)
            }
        };
        Ok(Self {
            schema: SCHEMA,
            kind: input.report_kind,
            registered_store: input.registered_store,
            maintenance_id: input.maintenance_id,
            recorded_phase: input.recorded_phase,
            record_state: input.record_state,
            record_read_at_utc: input.record_read_at_utc,
            last_completed_phase_at_utc: input.last_completed_phase_at_utc,
            selection_observation: input.selection_observation,
            selection_observed_at_utc: input.selection_observed_at_utc,
            serving_state,
            serving_observed_at_utc: input.serving_observed_at_utc,
            participants_may_work,
            observations_conclusive: input.observations_conclusive,
            observed_expected: input.observed_expected,
            completed_acts: input.completed_acts,
            next_action: input.next_action,
            permitted_choices: input.permitted_choices,
            attestations: input.attestations,
            preview_sha256: input.preview_sha256,
            outcome: input.outcome,
            entry_failure_reason: input.entry_failure_reason,
            wall_seconds: input.wall_seconds,
        })
    }

    /// Serializes the captured report with its schema-one field names.
    ///
    /// # Errors
    ///
    /// Returns a serialization error if the supplied phase cannot be encoded.
    pub fn machine_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(self)
    }

    /// Text and machine form are drawn from one capture, never another observation.
    ///
    /// # Errors
    ///
    /// Returns a serialization error if the supplied phase cannot be encoded.
    pub fn human_text(&self) -> Result<String, serde_json::Error> {
        let mut lines = vec![
            format!("schema: {}", self.schema),
            format!("report: {}", token(&self.kind)?),
            format!("store: {}", self.registered_store),
            format!(
                "outcome: {} (exit {})",
                token(&self.outcome)?,
                self.outcome.exit_status()
            ),
            format!(
                "serving: {}; participants may work: {}",
                token(&self.serving_state)?,
                token(&self.participants_may_work)?
            ),
            format!(
                "recorded phase: {}",
                serde_json::to_string(&self.recorded_phase)?
            ),
            format!("record: {}", token(&self.record_state)?),
            format!(
                "selection: {}",
                serde_json::to_string(&self.selection_observation)?
            ),
            format!("observations conclusive: {}", self.observations_conclusive),
        ];
        if let Some(instant) = &self.record_read_at_utc {
            lines.push(format!("record read at: {instant}"));
        }
        if let Some(instant) = &self.last_completed_phase_at_utc {
            lines.push(format!("last completed phase at: {instant}"));
        }
        if let Some(instant) = &self.selection_observed_at_utc {
            lines.push(format!("selection observed at: {instant}"));
        }
        if let Some(instant) = &self.serving_observed_at_utc {
            lines.push(format!("serving observed at: {instant}"));
        }
        if self.record_read_at_utc.is_some() && self.selection_observed_at_utc.is_some() {
            lines.push("record and selection reads: separate, not one snapshot".into());
        }
        if let Some(reason) = &self.entry_failure_reason {
            lines.push(format!("entry failure: {reason}"));
        }
        if let Some(id) = &self.maintenance_id {
            lines.push(format!("maintenance: {id}"));
        }
        for item in &self.observed_expected {
            lines.push(format!(
                "{}: observed {}; expected {}",
                item.scope, item.observed, item.expected
            ));
        }
        for act in &self.completed_acts {
            lines.push(format!(
                "{}: {} ({} s) by {}",
                token(&act.act)?,
                act.instant_utc,
                act.wall_seconds,
                act.actor
            ));
        }
        if let Some(action) = &self.next_action {
            lines.push(format!(
                "next: {} by {} ({})",
                token(&action.act)?,
                action.role,
                action.registered_party
            ));
        }
        for choice in &self.permitted_choices {
            lines.push(format!("choice: {}", serde_json::to_string(choice)?));
        }
        for attestation in &self.attestations {
            lines.push(format!(
                "attestation: {}",
                serde_json::to_string(attestation)?
            ));
        }
        if let Some(digest) = &self.preview_sha256 {
            lines.push(digest.clone());
        }
        lines.push(format!("wall: {} s", self.wall_seconds));
        Ok(lines.join("\n") + "\n")
    }

    #[must_use]
    pub const fn exit_status(&self) -> i32 {
        self.outcome.exit_status()
    }
}

/// The acceptance token is exactly a full lowercase SHA-256 digest.
///
/// # Errors
///
/// Returns `InvalidDigest` when the token is not 64 lowercase hexadecimal bytes.
pub fn parse_acceptance_digest(value: &str) -> Result<&str, ReportError> {
    if value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(value)
    } else {
        Err(ReportError::InvalidDigest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input() -> ReportInput<&'static str> {
        ReportInput {
            report_kind: ReportKind::Status,
            registered_store: "store-a".into(),
            maintenance_id: Some("window-a".into()),
            recorded_phase: Some("drained"),
            record_state: RecordState::Present,
            record_read_at_utc: Some("2026-12-06T00:00:00Z".into()),
            last_completed_phase_at_utc: Some("2026-12-06T00:00:00Z".into()),
            selection_observation: SelectionObservation::Unavailable {
                reason: "busy".into(),
            },
            selection_observed_at_utc: Some("2026-12-06T00:00:00Z".into()),
            serving_observation: ServingObservation::NotObserved,
            serving_observed_at_utc: Some("2026-12-06T00:00:01Z".into()),
            observations_conclusive: false,
            observed_expected: vec![],
            completed_acts: vec![],
            next_action: None,
            permitted_choices: vec![],
            attestations: vec![],
            preview_sha256: None,
            outcome: Outcome::StoppedHeld,
            entry_failure_reason: None,
            wall_seconds: 1.0,
        }
    }

    /// ´test:unit:unavailable-selection-cannot-infer-serving-or-permission´
    #[test]
    fn unavailable_selection_cannot_infer_serving_or_permission() {
        let report = Report::capture(input()).unwrap();
        let json = report.machine_json().unwrap();
        assert!(json.contains("\"serving_state\":\"not_observed\""));
        assert!(json.contains("\"participants_may_work\":\"unknown\""));
        assert!(report.human_text().unwrap().contains("store-a"));
    }

    /// ´test:unit:observed-serving-requires-separate-evidence´
    #[test]
    fn observed_serving_requires_separate_evidence() {
        let mut candidate = input();
        candidate.serving_observation = ServingObservation::Observed {
            state: ServingState::OriginalRoutesServing,
            participants_may_work: ParticipantsMayWork::Yes,
            evidence: String::new(),
        };
        assert!(matches!(
            Report::capture(candidate),
            Err(ReportError::MissingServingEvidence)
        ));
    }

    /// ´test:unit:every-action-needs-registered-party´
    #[test]
    fn every_action_needs_registered_party() {
        let mut candidate = input();
        candidate.next_action = Some(Action {
            act: ActV1::SuppressionStarted,
            role: "owner".into(),
            registered_party: String::new(),
        });
        assert!(matches!(
            Report::capture(candidate),
            Err(ReportError::MissingParty)
        ));
    }

    /// ´test:unit:digest-is-exact-and-readiness-has-no-acceptance-token´
    #[test]
    fn digest_is_exact_and_readiness_has_no_acceptance_token() {
        let digest = "a".repeat(64);
        assert_eq!(parse_acceptance_digest(&digest), Ok(digest.as_str()));
        assert!(parse_acceptance_digest(&digest.to_uppercase()).is_err());
        assert!(parse_acceptance_digest(&digest[..63]).is_err());
        let mut candidate = input();
        candidate.report_kind = ReportKind::Readiness;
        candidate.maintenance_id = None;
        candidate.recorded_phase = None;
        candidate.record_state = RecordState::NotRead;
        candidate.record_read_at_utc = None;
        candidate.last_completed_phase_at_utc = None;
        candidate.preview_sha256 = Some(digest);
        assert!(matches!(
            Report::capture(candidate),
            Err(ReportError::InvalidReadiness)
        ));
    }

    /// ´test:unit:act-vocabulary-is-closed-and-both-forms-use-one-capture´
    #[test]
    fn act_vocabulary_is_closed_and_both_forms_use_one_capture() {
        assert!(serde_json::from_str::<ActV1>("\"another_act\"").is_err());
        let mut candidate = input();
        candidate.completed_acts.push(CompletedAct {
            act: ActV1::SuppressionStarted,
            instant_utc: "2026-12-06T00:00:00Z".into(),
            wall_seconds: 2.0,
            actor: "holder-a".into(),
        });
        let report = Report::capture(candidate).unwrap();
        assert!(
            report
                .machine_json()
                .unwrap()
                .contains("suppression_started")
        );
        assert!(report.human_text().unwrap().contains("suppression_started"));
        assert!(report.human_text().unwrap().contains("by holder-a"));
        assert!(
            report
                .human_text()
                .unwrap()
                .contains("2026-12-06T00:00:00Z")
        );
        assert_eq!(report.exit_status(), 3);
    }

    /// ´test:unit:conversion-outcomes-and-attestations-stay-distinct´
    #[test]
    fn conversion_outcomes_and_attestations_stay_distinct() {
        assert_eq!(Outcome::Complete.exit_status(), 0);
        assert_eq!(Outcome::RefusedUnchanged.exit_status(), 1);
        assert_eq!(Outcome::StoppedHeld.exit_status(), 3);
        assert_eq!(Outcome::EntryFailed.exit_status(), 4);
        let mut candidate = input();
        candidate.attestations.push(Attestation {
            route: "route-a".into(),
            act: ActV1::SuppressionStarted,
            holder: "holder-a".into(),
            instant_utc: None,
            receipt: None,
            state: AttestationState::Missing,
        });
        let report = Report::capture(candidate.clone()).unwrap();
        assert!(
            report
                .machine_json()
                .unwrap()
                .contains("\"state\":\"missing\"")
        );
        candidate.attestations[0].state = AttestationState::Verified;
        assert!(matches!(
            Report::capture(candidate),
            Err(ReportError::InvalidAttestation)
        ));
    }

    /// ´test:unit:verified-attestation-requires-instant´
    #[test]
    fn verified_attestation_requires_instant() {
        let mut candidate = input();
        candidate.attestations.push(Attestation {
            route: "route-a".into(),
            act: ActV1::SuppressionStarted,
            holder: "holder-a".into(),
            instant_utc: None,
            receipt: Some("receipt-a".into()),
            state: AttestationState::Verified,
        });
        assert!(matches!(
            Report::capture(candidate),
            Err(ReportError::InvalidAttestation)
        ));
    }

    /// ´test:unit:conversion-report-wall-closes-text´
    #[test]
    fn conversion_report_wall_closes_text() {
        let mut candidate = input();
        candidate.report_kind = ReportKind::Preview;
        candidate.outcome = Outcome::Complete;
        let digest = "a".repeat(64);
        candidate.preview_sha256 = Some(digest.clone());
        let text = Report::capture(candidate).unwrap().human_text().unwrap();
        assert!(text.contains(&digest));
        assert_eq!(text.lines().last(), Some("wall: 1 s"));
    }

    /// ´test:unit:conversion-report-refuses-unmeasured-wall´
    #[test]
    fn conversion_report_refuses_unmeasured_wall() {
        let mut candidate = input();
        candidate.wall_seconds = f64::NAN;
        assert!(matches!(
            Report::capture(candidate),
            Err(ReportError::InvalidWall)
        ));
    }

    /// ´test:unit:conversion-observation-instants-are-calendar-valid-utc´
    #[test]
    fn conversion_observation_instants_are_calendar_valid_utc() {
        let mut candidate = input();
        candidate.selection_observed_at_utc = Some("Z".into());
        assert!(matches!(
            Report::capture(candidate.clone()),
            Err(ReportError::InvalidInstant)
        ));
        candidate.selection_observed_at_utc = Some("2026-02-29T00:00:00Z".into());
        assert!(matches!(
            Report::capture(candidate.clone()),
            Err(ReportError::InvalidInstant)
        ));
        candidate.selection_observed_at_utc = Some("2026-12-06T00:00:00.125Z".into());
        candidate.serving_observed_at_utc = Some("2026-12-06T00:00:01+00:00".into());
        assert!(matches!(
            Report::capture(candidate.clone()),
            Err(ReportError::InvalidInstant)
        ));
        candidate.serving_observed_at_utc = Some("2026-12-06T00:00:01Z".into());
        let report = Report::capture(candidate).unwrap();
        assert!(report.machine_json().unwrap().contains("00:00:00.125Z"));
    }

    /// ´test:unit:conversion-report-cannot-claim-inconclusive-observations-complete´
    #[test]
    fn conversion_report_cannot_claim_inconclusive_observations_complete() {
        let mut candidate = input();
        candidate.observations_conclusive = true;
        assert!(matches!(
            Report::capture(candidate.clone()),
            Err(ReportError::InconsistentObservation)
        ));
        candidate.selection_observation = SelectionObservation::Observed {
            value: "excluded".into(),
        };
        candidate.serving_observation = ServingObservation::Observed {
            state: ServingState::HeldParticipantsStopped,
            participants_may_work: ParticipantsMayWork::No,
            evidence: "drained".into(),
        };
        let report = Report::capture(candidate).unwrap();
        assert!(
            report
                .machine_json()
                .unwrap()
                .contains("\"observations_conclusive\":true")
        );
    }

    /// ´test:unit:conversion-report-refuses-contradictory-claims´
    #[test]
    fn conversion_report_refuses_contradictory_claims() {
        let mut candidate = input();
        candidate.serving_observation = ServingObservation::Observed {
            state: ServingState::HeldParticipantsStopped,
            participants_may_work: ParticipantsMayWork::Yes,
            evidence: "drained".into(),
        };
        assert!(matches!(
            Report::capture(candidate.clone()),
            Err(ReportError::InconsistentObservation)
        ));
        candidate.serving_observation = ServingObservation::NotObserved;
        candidate.attestations.push(Attestation {
            route: "route-a".into(),
            act: ActV1::SuppressionStarted,
            holder: "holder-a".into(),
            instant_utc: Some("2026-12-06T00:00:00Z".into()),
            receipt: None,
            state: AttestationState::Missing,
        });
        assert!(matches!(
            Report::capture(candidate.clone()),
            Err(ReportError::InvalidAttestation)
        ));
        candidate.attestations.clear();
        candidate.report_kind = ReportKind::Preview;
        candidate.outcome = Outcome::Complete;
        assert!(matches!(
            Report::capture(candidate),
            Err(ReportError::InvalidDigest)
        ));
    }

    /// ´test:unit:conversion-status-distinguishes-absent-record´
    #[test]
    fn conversion_status_distinguishes_absent_record() {
        let mut candidate = input();
        candidate.record_state = RecordState::NoConversion;
        candidate.maintenance_id = None;
        candidate.recorded_phase = None;
        candidate.last_completed_phase_at_utc = None;
        candidate.selection_observation = SelectionObservation::NotTaken;
        candidate.selection_observed_at_utc = None;
        candidate.serving_observed_at_utc = None;
        candidate.outcome = Outcome::Complete;
        let report = Report::capture(candidate).unwrap();
        assert_eq!(report.exit_status(), 0);
        let machine = report.machine_json().unwrap();
        assert!(machine.contains("\"record_state\":\"no_conversion\""));
        assert!(machine.contains("\"participants_may_work\":\"unknown\""));
        assert!(
            report
                .human_text()
                .unwrap()
                .contains("record: no_conversion")
        );
    }

    /// ´test:unit:conversion-early-entry-failure-has-no-invented-instant´
    #[test]
    fn conversion_early_entry_failure_has_no_invented_instant() {
        let mut candidate = input();
        candidate.record_state = RecordState::Unreadable;
        candidate.maintenance_id = None;
        candidate.recorded_phase = None;
        candidate.last_completed_phase_at_utc = None;
        candidate.selection_observation = SelectionObservation::NotTaken;
        candidate.selection_observed_at_utc = None;
        candidate.serving_observed_at_utc = None;
        candidate.outcome = Outcome::EntryFailed;
        candidate.entry_failure_reason = Some("record refused: damaged bytes".into());
        let report = Report::capture(candidate.clone()).unwrap();
        assert_eq!(report.exit_status(), 4);
        let machine = report.machine_json().unwrap();
        assert!(machine.contains("\"selection_observed_at_utc\":null"));
        assert!(machine.contains("\"serving_observed_at_utc\":null"));
        let text = report.human_text().unwrap();
        assert!(text.contains("entry failure: record refused: damaged bytes"));
        assert!(!text.contains("selection observed at:"));
        assert_eq!(text.lines().last(), Some("wall: 1 s"));
        candidate.entry_failure_reason = Some(" ".into());
        assert!(matches!(
            Report::capture(candidate),
            Err(ReportError::MissingEntryFailureReason)
        ));
    }
}
