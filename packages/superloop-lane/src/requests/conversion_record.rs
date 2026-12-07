//! Read-only, versioned conversion progress under a deployment-owned directory.
//! Source evidence is referenced here; its owners still check its meaning.

use std::os::fd::OwnedFd;

use nix::sys::stat::{SFlag, fstat};
use serde::{Deserialize, Serialize};

use super::store;

pub const RECORD_NAME: &str = "conversion-v1.json";
/// A phase record carries references and progress, not source journals or payloads.
pub const RECORD_MAX_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ForwardPhase {
    WindowStarted,
    Drained,
    BaselineRecorded,
    DispatchEstablished,
    PreviewAccepted,
    CandidateVerified,
    StoreAndPolicyPublished,
    ActivationIntentRecorded,
    CandidateSelectionPublished,
    ConversionComplete,
    SelectionActive,
    ParticipantsReopened,
}

impl ForwardPhase {
    const fn ordinal(self) -> u8 {
        match self {
            Self::WindowStarted => 0,
            Self::Drained => 1,
            Self::BaselineRecorded => 2,
            Self::DispatchEstablished => 3,
            Self::PreviewAccepted => 4,
            Self::CandidateVerified => 5,
            Self::StoreAndPolicyPublished => 6,
            Self::ActivationIntentRecorded => 7,
            Self::CandidateSelectionPublished => 8,
            Self::ConversionComplete => 9,
            Self::SelectionActive => 10,
            Self::ParticipantsReopened => 11,
        }
    }

    const fn next(self) -> Option<Phase> {
        match self {
            Self::WindowStarted => Some(Phase::Drained),
            Self::Drained => Some(Phase::BaselineRecorded),
            Self::BaselineRecorded => Some(Phase::DispatchEstablished),
            Self::DispatchEstablished => Some(Phase::PreviewAccepted),
            Self::PreviewAccepted => Some(Phase::CandidateVerified),
            Self::CandidateVerified => Some(Phase::StoreAndPolicyPublished),
            Self::StoreAndPolicyPublished => Some(Phase::ActivationIntentRecorded),
            Self::ActivationIntentRecorded => Some(Phase::CandidateSelectionPublished),
            Self::CandidateSelectionPublished => Some(Phase::ConversionComplete),
            Self::ConversionComplete => Some(Phase::SelectionActive),
            Self::SelectionActive => Some(Phase::ParticipantsReopened),
            Self::ParticipantsReopened => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Phase {
    WindowStarted,
    Drained,
    BaselineRecorded,
    DispatchEstablished,
    PreviewAccepted,
    CandidateVerified,
    StoreAndPolicyPublished,
    ActivationIntentRecorded,
    CandidateSelectionPublished,
    ConversionComplete,
    SelectionActive,
    ParticipantsReopened,
    RefusedHeld,
    RestoredBeforePublication,
    Returned,
}

impl From<ForwardPhase> for Phase {
    fn from(value: ForwardPhase) -> Self {
        match value {
            ForwardPhase::WindowStarted => Self::WindowStarted,
            ForwardPhase::Drained => Self::Drained,
            ForwardPhase::BaselineRecorded => Self::BaselineRecorded,
            ForwardPhase::DispatchEstablished => Self::DispatchEstablished,
            ForwardPhase::PreviewAccepted => Self::PreviewAccepted,
            ForwardPhase::CandidateVerified => Self::CandidateVerified,
            ForwardPhase::StoreAndPolicyPublished => Self::StoreAndPolicyPublished,
            ForwardPhase::ActivationIntentRecorded => Self::ActivationIntentRecorded,
            ForwardPhase::CandidateSelectionPublished => Self::CandidateSelectionPublished,
            ForwardPhase::ConversionComplete => Self::ConversionComplete,
            ForwardPhase::SelectionActive => Self::SelectionActive,
            ForwardPhase::ParticipantsReopened => Self::ParticipantsReopened,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EvidenceRef {
    pub owner: String,
    pub kind: String,
    pub sha256: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Predecessor {
    pub maintenance_id: String,
    pub record_sha256: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RouteBinding {
    pub route: String,
    pub holder: String,
    pub binding_sha256: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum SavedServing {
    OriginalRoutes {
        inventory_sha256: String,
        routes: Vec<RouteBinding>,
    },
    PriorSelection {
        revision: u64,
        format: String,
        root: String,
        set_identity: String,
        inventory_sha256: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedTarget {
    pub format: String,
    pub root: String,
    pub set_identity: String,
    pub inventory_sha256: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ActivationIntent {
    pub expected_selection_revision: u64,
    pub candidate_sha256: String,
}

/// An intent names an interrupted boundary without claiming its external act completed.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PendingTransition {
    pub from: ForwardPhase,
    pub to: Phase,
    pub intent_sha256: String,
    pub recorded_at_utc: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReturnEvent {
    Return,
    ReturnOriginal,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReturnStage {
    BeforePublication,
    AfterPublication,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ReturnEvidence {
    pub stage: ReturnStage,
    pub event: ReturnEvent,
    pub new_store_unchanged: EvidenceRef,
    pub direct_journal_and_effects: EvidenceRef,
    pub restored_routes: Vec<EvidenceRef>,
    pub selection_revision: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CompletedRecordAct {
    pub act: super::conversion_report::ActV1,
    pub instant_utc: String,
    pub wall_seconds: f64,
    pub actor: String,
}

/// The required keys are explicit even when their value is not yet available.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecordV1 {
    pub version: u8,
    pub maintenance_id: String,
    pub registered_store: String,
    pub predecessor: Option<Predecessor>,
    pub saved_serving_configuration: Option<SavedServing>,
    pub suppression_started_at: Option<String>,
    pub pre_establishment_manifest: Option<String>,
    pub accepted_manifest: Option<String>,
    pub prepared_target: Option<PreparedTarget>,
    pub activation_intent: Option<ActivationIntent>,
    pub source_evidence: Vec<EvidenceRef>,
    pub direct_journal_evidence: Vec<EvidenceRef>,
    pub return_evidence: Option<ReturnEvidence>,
    pub phase: Phase,
    pub last_completed_phase: ForwardPhase,
    pub last_completed_at_utc: String,
    pub hold_reason: Option<String>,
    pub pending_transition: Option<PendingTransition>,
    pub completed_acts: Vec<CompletedRecordAct>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RecordRead {
    NoConversion,
    Present(Box<RecordV1>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RecordReadError {
    UnsafeDirectory,
    LeafRead(String),
    InvalidJson(String),
    UnknownVersion(u8),
    WrongStore,
    InvalidState(&'static str),
}

fn digest(value: &str) -> bool {
    super::conversion_report::parse_acceptance_digest(value).is_ok()
}

fn instant(value: &str) -> bool {
    value.ends_with('Z') && lane_lifecycle::parse_utc_instant(value).is_some()
}

fn evidence(value: &EvidenceRef) -> bool {
    !value.owner.trim().is_empty() && !value.kind.trim().is_empty() && digest(&value.sha256)
}

impl RecordV1 {
    fn validate(&self, expected_store: &str) -> Result<(), RecordReadError> {
        if self.version != 1 {
            return Err(RecordReadError::UnknownVersion(self.version));
        }
        if self.registered_store != expected_store {
            return Err(RecordReadError::WrongStore);
        }
        self.validate_identity()?;
        self.validate_saved()?;
        self.validate_phase()?;
        self.validate_return()?;
        if self.completed_acts.iter().any(|act| {
            !instant(&act.instant_utc)
                || act.actor.trim().is_empty()
                || !act.wall_seconds.is_finite()
                || act.wall_seconds < 0.0
        }) {
            return Err(RecordReadError::InvalidState("completed act"));
        }
        Ok(())
    }

    fn validate_identity(&self) -> Result<(), RecordReadError> {
        if self.maintenance_id.trim().is_empty()
            || self.suppression_started_at.is_none()
            || !instant(&self.last_completed_at_utc)
            || self
                .suppression_started_at
                .as_deref()
                .is_some_and(|value| !instant(value))
        {
            return Err(RecordReadError::InvalidState("identity or instant"));
        }
        if self.predecessor.as_ref().is_some_and(|value| {
            value.maintenance_id.trim().is_empty()
                || value.maintenance_id == self.maintenance_id
                || !digest(&value.record_sha256)
        }) {
            return Err(RecordReadError::InvalidState("predecessor"));
        }
        Ok(())
    }

    fn validate_saved(&self) -> Result<(), RecordReadError> {
        if self
            .saved_serving_configuration
            .as_ref()
            .is_some_and(|saved| match saved {
                SavedServing::OriginalRoutes {
                    inventory_sha256,
                    routes,
                } => {
                    !digest(inventory_sha256)
                        || routes.iter().any(|route| {
                            route.route.trim().is_empty()
                                || route.holder.trim().is_empty()
                                || !digest(&route.binding_sha256)
                        })
                }
                SavedServing::PriorSelection {
                    format,
                    root,
                    set_identity,
                    inventory_sha256,
                    ..
                } => {
                    format.trim().is_empty()
                        || root.trim().is_empty()
                        || !digest(set_identity)
                        || !digest(inventory_sha256)
                }
            })
        {
            return Err(RecordReadError::InvalidState("saved serving"));
        }
        if self.source_evidence.iter().any(|value| !evidence(value))
            || self
                .direct_journal_evidence
                .iter()
                .any(|value| !evidence(value))
        {
            return Err(RecordReadError::InvalidState("evidence reference"));
        }
        Ok(())
    }

    fn validate_phase(&self) -> Result<(), RecordReadError> {
        if self.phase != Phase::RefusedHeld && self.hold_reason.is_some()
            || self.phase == Phase::RefusedHeld
                && self
                    .hold_reason
                    .as_ref()
                    .is_none_or(|value| value.trim().is_empty())
        {
            return Err(RecordReadError::InvalidState("hold reason"));
        }
        if let Some(pending) = &self.pending_transition {
            if pending.from != self.last_completed_phase
                || pending.from.next() != Some(pending.to)
                    && !matches!(
                        pending.to,
                        Phase::RestoredBeforePublication | Phase::Returned
                    )
                || !digest(&pending.intent_sha256)
                || !instant(&pending.recorded_at_utc)
                || self.phase != Phase::from(self.last_completed_phase)
            {
                return Err(RecordReadError::InvalidState("pending transition"));
            }
        } else if !matches!(
            self.phase,
            Phase::RefusedHeld | Phase::RestoredBeforePublication | Phase::Returned
        ) && self.phase != Phase::from(self.last_completed_phase)
        {
            return Err(RecordReadError::InvalidState("last completed phase"));
        }
        if self.last_completed_phase.ordinal() >= ForwardPhase::BaselineRecorded.ordinal()
            && (self.saved_serving_configuration.is_none()
                || self
                    .pre_establishment_manifest
                    .as_deref()
                    .is_none_or(|value| !digest(value)))
        {
            return Err(RecordReadError::InvalidState("drained baseline"));
        }
        if self.last_completed_phase.ordinal() >= ForwardPhase::PreviewAccepted.ordinal()
            && self
                .accepted_manifest
                .as_deref()
                .is_none_or(|value| !digest(value))
        {
            return Err(RecordReadError::InvalidState("accepted preview"));
        }
        if self.last_completed_phase.ordinal() >= ForwardPhase::CandidateVerified.ordinal()
            && self.prepared_target.as_ref().is_none_or(|target| {
                target.format.trim().is_empty()
                    || target.root.trim().is_empty()
                    || !digest(&target.set_identity)
                    || !digest(&target.inventory_sha256)
            })
        {
            return Err(RecordReadError::InvalidState("prepared target"));
        }
        if self.last_completed_phase.ordinal() >= ForwardPhase::ActivationIntentRecorded.ordinal()
            && self
                .activation_intent
                .as_ref()
                .is_none_or(|value| !digest(&value.candidate_sha256))
        {
            return Err(RecordReadError::InvalidState("activation intent"));
        }
        Ok(())
    }

    fn validate_return(&self) -> Result<(), RecordReadError> {
        match (&self.phase, &self.return_evidence) {
            (Phase::RestoredBeforePublication, Some(value))
                if value.stage == ReturnStage::BeforePublication => {}
            (Phase::Returned, Some(value)) if value.stage == ReturnStage::AfterPublication => {}
            (Phase::RestoredBeforePublication | Phase::Returned, _) => {
                return Err(RecordReadError::InvalidState("terminal return"));
            }
            (_, None) => {}
            (_, Some(_)) => return Err(RecordReadError::InvalidState("premature return")),
        }
        if let Some(value) = &self.return_evidence {
            let expected = match &self.saved_serving_configuration {
                Some(SavedServing::OriginalRoutes { .. }) => ReturnEvent::ReturnOriginal,
                Some(SavedServing::PriorSelection { .. }) => ReturnEvent::Return,
                None => return Err(RecordReadError::InvalidState("return without saved route")),
            };
            if value.event != expected
                || !evidence(&value.new_store_unchanged)
                || !evidence(&value.direct_journal_and_effects)
                || value.restored_routes.iter().any(|item| !evidence(item))
            {
                return Err(RecordReadError::InvalidState("return evidence"));
            }
        }
        Ok(())
    }
}

/// Read a complete record through the deployment owner's held directory.
///
/// Absence is distinct from an unreadable or invalid record. This reader does
/// not interpret referenced source evidence or authorize a phase change.
///
/// # Errors
///
/// Refuses unsafe directory or leaf custody, oversized or damaged bytes,
/// unknown schema, wrong registered store, or inconsistent record fields.
pub fn read_record(
    parent: &OwnedFd,
    expected_owner: u32,
    expected_store: &str,
) -> Result<RecordRead, RecordReadError> {
    let stat = fstat(parent).map_err(|_| RecordReadError::UnsafeDirectory)?;
    if SFlag::from_bits_truncate(stat.st_mode) & SFlag::S_IFMT != SFlag::S_IFDIR
        || stat.st_uid != expected_owner
        || stat.st_mode & 0o022 != 0
    {
        return Err(RecordReadError::UnsafeDirectory);
    }
    let Some(bytes) = store::read_leaf(parent, RECORD_NAME, expected_owner, RECORD_MAX_BYTES)
        .map_err(|error| RecordReadError::LeafRead(error.detail))?
    else {
        return Ok(RecordRead::NoConversion);
    };
    let record: RecordV1 = serde_json::from_slice(&bytes)
        .map_err(|error| RecordReadError::InvalidJson(error.to_string()))?;
    record.validate(expected_store)?;
    Ok(RecordRead::Present(Box::new(record)))
}

#[cfg(test)]
mod tests {
    use std::fs::{self, File, Permissions};
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    fn sample() -> RecordV1 {
        RecordV1 {
            version: 1,
            maintenance_id: "maintenance-a".into(),
            registered_store: "store-a".into(),
            predecessor: None,
            saved_serving_configuration: None,
            suppression_started_at: Some("2026-12-07T10:00:00Z".into()),
            pre_establishment_manifest: None,
            accepted_manifest: None,
            prepared_target: None,
            activation_intent: None,
            source_evidence: vec![],
            direct_journal_evidence: vec![],
            return_evidence: None,
            phase: Phase::WindowStarted,
            last_completed_phase: ForwardPhase::WindowStarted,
            last_completed_at_utc: "2026-12-07T10:00:00Z".into(),
            hold_reason: None,
            pending_transition: None,
            completed_acts: vec![CompletedRecordAct {
                act: super::super::conversion_report::ActV1::SuppressionStarted,
                instant_utc: "2026-12-07T10:00:00Z".into(),
                wall_seconds: 0.1,
                actor: "holder-a".into(),
            }],
        }
    }

    fn parent() -> (tempfile::TempDir, OwnedFd) {
        let directory = tempfile::tempdir().unwrap();
        let fd = File::open(directory.path()).unwrap().into();
        (directory, fd)
    }

    fn write(directory: &tempfile::TempDir, bytes: &[u8]) {
        let path = directory.path().join(RECORD_NAME);
        fs::write(&path, bytes).unwrap();
        fs::set_permissions(path, Permissions::from_mode(0o600)).unwrap();
    }

    fn read(fd: &OwnedFd) -> Result<RecordRead, RecordReadError> {
        read_record(fd, nix::unistd::Uid::effective().as_raw(), "store-a")
    }

    /// ´test:unit:conversion-record-valid-and-absent´
    #[test]
    fn conversion_record_valid_and_absent() {
        let (directory, fd) = parent();
        assert_eq!(read(&fd), Ok(RecordRead::NoConversion));
        let record = sample();
        write(&directory, &serde_json::to_vec(&record).unwrap());
        assert_eq!(read(&fd), Ok(RecordRead::Present(Box::new(record))));
    }

    /// ´test:unit:conversion-record-refuses-wrong-identity´
    #[test]
    fn conversion_record_refuses_wrong_identity() {
        let (directory, fd) = parent();
        let mut record = sample();
        record.registered_store = "another-store".into();
        write(&directory, &serde_json::to_vec(&record).unwrap());
        assert_eq!(read(&fd), Err(RecordReadError::WrongStore));
    }

    /// ´test:unit:conversion-record-refuses-damage-and-unknown-fields´
    #[test]
    fn conversion_record_refuses_damage_and_unknown_fields() {
        let (directory, fd) = parent();
        write(&directory, b"{damaged");
        assert!(matches!(read(&fd), Err(RecordReadError::InvalidJson(_))));
        let mut value = serde_json::to_value(sample()).unwrap();
        value["unknown_member"] = serde_json::json!(true);
        write(&directory, &serde_json::to_vec(&value).unwrap());
        assert!(matches!(read(&fd), Err(RecordReadError::InvalidJson(_))));
        value.as_object_mut().unwrap().remove("unknown_member");
        value["version"] = serde_json::json!(2);
        write(&directory, &serde_json::to_vec(&value).unwrap());
        assert_eq!(read(&fd), Err(RecordReadError::UnknownVersion(2)));
    }

    /// ´test:unit:conversion-record-keeps-interrupted-intent-below-next-phase´
    #[test]
    fn conversion_record_keeps_interrupted_intent_below_next_phase() {
        let (directory, fd) = parent();
        let mut record = sample();
        record.phase = Phase::BaselineRecorded;
        record.last_completed_phase = ForwardPhase::BaselineRecorded;
        record.saved_serving_configuration = Some(SavedServing::OriginalRoutes {
            inventory_sha256: "a".repeat(64),
            routes: vec![],
        });
        record.pre_establishment_manifest = Some("b".repeat(64));
        record.pending_transition = Some(PendingTransition {
            from: ForwardPhase::BaselineRecorded,
            to: Phase::DispatchEstablished,
            intent_sha256: "c".repeat(64),
            recorded_at_utc: "2026-12-07T10:01:00Z".into(),
        });
        write(&directory, &serde_json::to_vec(&record).unwrap());
        let RecordRead::Present(observed) = read(&fd).unwrap() else {
            panic!("expected a record");
        };
        assert_eq!(observed.phase, Phase::BaselineRecorded);
        assert_eq!(observed.pending_transition, record.pending_transition);
        record.phase = Phase::DispatchEstablished;
        write(&directory, &serde_json::to_vec(&record).unwrap());
        assert_eq!(
            read(&fd),
            Err(RecordReadError::InvalidState("pending transition"))
        );
    }

    fn proof() -> EvidenceRef {
        EvidenceRef {
            owner: "holder-a".into(),
            kind: "checked-result".into(),
            sha256: "d".repeat(64),
        }
    }

    /// ´test:unit:conversion-record-distinguishes-return-evidence´
    #[test]
    fn conversion_record_distinguishes_return_evidence() {
        let (directory, fd) = parent();
        let mut record = sample();
        record.phase = Phase::RestoredBeforePublication;
        record.last_completed_phase = ForwardPhase::PreviewAccepted;
        record.saved_serving_configuration = Some(SavedServing::OriginalRoutes {
            inventory_sha256: "a".repeat(64),
            routes: vec![],
        });
        record.pre_establishment_manifest = Some("b".repeat(64));
        record.accepted_manifest = Some("c".repeat(64));
        record.return_evidence = Some(ReturnEvidence {
            stage: ReturnStage::BeforePublication,
            event: ReturnEvent::ReturnOriginal,
            new_store_unchanged: proof(),
            direct_journal_and_effects: proof(),
            restored_routes: vec![proof()],
            selection_revision: 2,
        });
        write(&directory, &serde_json::to_vec(&record).unwrap());
        assert!(matches!(read(&fd), Ok(RecordRead::Present(_))));
        record.return_evidence.as_mut().unwrap().event = ReturnEvent::Return;
        write(&directory, &serde_json::to_vec(&record).unwrap());
        assert_eq!(
            read(&fd),
            Err(RecordReadError::InvalidState("return evidence"))
        );
        record.saved_serving_configuration = Some(SavedServing::PriorSelection {
            revision: 1,
            format: "unchanged".into(),
            root: "registered-root".into(),
            set_identity: "e".repeat(64),
            inventory_sha256: "f".repeat(64),
        });
        record.phase = Phase::Returned;
        record.return_evidence.as_mut().unwrap().stage = ReturnStage::AfterPublication;
        write(&directory, &serde_json::to_vec(&record).unwrap());
        assert!(matches!(read(&fd), Ok(RecordRead::Present(_))));
    }
}
