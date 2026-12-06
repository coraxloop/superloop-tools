use execute_command::learning::{
    CheckedContributionRows, DoorContributionError, DoorContributionView, DoorEffect,
    DoorRequestView, Feedback, LearnedCapacityOutcome, LearnedCapacityReason, LearnedCapacityView,
    ShapeCounts, calculate_door_record_contributions, derive_learned_capacity,
};
use execute_command::record::{
    CompletionDisposition, EffectPublication, HookRecordFailure, ReviewState,
    completion_disposition, current_review, hook_emission, hook_record_failure,
};
use execute_command::request::Judgement;

/// ´test:integration:corrections-preserve-audit-until-current-setting-resolves-them´
#[test]
fn corrections_preserve_audit_until_current_setting_resolves_them() {
    let correction = Feedback {
        adjudicated: true,
        enforced: true,
        would_do: Some(Judgement::Allow),
        treatment: Some(Judgement::Refuse),
        labelled_at: Some(20),
    };
    assert!(correction.is_correction());
    assert!(correction.correction_pending(None));
    assert!(correction.correction_pending(Some((false, Some(20)))));
    assert!(correction.correction_pending(Some((false, None))));
    assert!(!correction.correction_pending(Some((false, Some(21)))));
    assert!(!correction.correction_pending(Some((true, Some(1)))));
    for would_do in [None, Some(Judgement::Refer), Some(Judgement::Refuse)] {
        assert!(
            !Feedback {
                would_do,
                ..correction
            }
            .is_correction()
        );
    }
    assert!(
        !Feedback {
            adjudicated: false,
            ..correction
        }
        .is_correction()
    );
    assert!(
        !Feedback {
            enforced: false,
            ..correction
        }
        .correction_pending(None)
    );
}

/// ´test:integration:learning-groups-distinguish-agreement-correction-and-missing-prediction´
#[test]
fn learning_groups_distinguish_agreement_correction_and_missing_prediction() {
    for (would_do, treatment, expected) in [
        (None, Some(Judgement::Allow), Some("labels_after_undecided")),
        (
            Some(Judgement::Refer),
            Some(Judgement::Refuse),
            Some("labels_after_refer"),
        ),
        (
            Some(Judgement::Allow),
            Some(Judgement::Allow),
            Some("agreements"),
        ),
        (
            Some(Judgement::Allow),
            Some(Judgement::Refuse),
            Some("corrections"),
        ),
        (Some(Judgement::Refuse), None, None),
    ] {
        let feedback = Feedback {
            adjudicated: true,
            enforced: false,
            would_do,
            treatment,
            labelled_at: None,
        };
        assert_eq!(feedback.comparison_group(), expected);
    }
    assert_eq!(
        execute_command::learning::correction_action(),
        "rubric-row-needed"
    );
}

/// ´test:integration:review-state-and-current-review-preconditions-retain-no-partial-answer´
#[test]
fn review_state_and_current_review_preconditions_retain_no_partial_answer() {
    let waiting = ReviewState {
        state: Some("waiting"),
        effect: EffectPublication::Pending,
        review: false,
        label: false,
        mark: false,
    };
    assert!(waiting.valid());
    assert!(
        !ReviewState {
            label: true,
            ..waiting
        }
        .valid()
    );
    assert!(
        !ReviewState {
            state: Some("observed"),
            ..waiting
        }
        .valid()
    );
    assert!(
        ReviewState {
            state: Some("observed"),
            effect: EffectPublication::Recorded,
            ..waiting
        }
        .valid()
    );
    assert!(
        !ReviewState {
            state: Some("marked"),
            ..waiting
        }
        .valid()
    );
    assert!(
        ReviewState {
            state: Some("marked"),
            mark: true,
            ..waiting
        }
        .valid()
    );
    assert_eq!(
        current_review(true, Some("new"), "old")
            .expect_err("stale")
            .0,
        "requests-review-id-refusal"
    );
    assert!(current_review(true, Some("current"), "current").is_ok());
    assert!(current_review(false, Some("current"), "current").is_err());
}

/// ´test:integration:completion-retry-and-hook-publication-do-not-infer-execution´
#[test]
fn completion_retry_and_hook_publication_do_not_infer_execution() {
    use execute_command::record::{Outcome, execution_outcome};
    assert_eq!(execution_outcome(None, false), Outcome::OutcomeUnknown);
    assert_eq!(execution_outcome(None, true), Outcome::RefusedBeforeEffect);
    assert_eq!(execution_outcome(Some(true), false), Outcome::Completed);
    assert_eq!(execution_outcome(Some(false), false), Outcome::Failed);
    assert_eq!(
        completion_disposition(false, false),
        CompletionDisposition::Publish
    );
    assert_eq!(
        completion_disposition(true, true),
        CompletionDisposition::IdenticalRetry
    );
    assert_eq!(
        completion_disposition(true, false),
        CompletionDisposition::Conflict
    );
    assert_eq!(
        hook_record_failure(true, false),
        HookRecordFailure::LostAuditEvent
    );
    assert_eq!(
        hook_record_failure(true, true),
        HookRecordFailure::LostAuditEvent
    );
    assert_eq!(hook_record_failure(false, false), HookRecordFailure::Refuse);
    assert_eq!(
        hook_record_failure(false, true),
        HookRecordFailure::RetainStateRootRefusal
    );
    assert_eq!(hook_emission(true, false), None);
    assert_eq!(hook_emission(true, true), None);
    assert_eq!(hook_emission(false, false), Some(Judgement::Allow));
    assert_eq!(hook_emission(false, true), Some(Judgement::Refuse));
}

const fn door_record() -> DoorRequestView<'static> {
    DoorRequestView {
        id: "request-1",
        run: "run-1",
        class: "compute",
        operation: "compute",
        shape_key: "shape-a",
        feedback: Feedback {
            adjudicated: false,
            enforced: true,
            would_do: Some(Judgement::Allow),
            treatment: None,
            labelled_at: None,
        },
        effect: DoorEffect::Pending,
        owner_state: None,
    }
}

const fn checked_mode() -> CheckedContributionRows {
    CheckedContributionRows {
        before_mode_setting: None,
        after_mode_setting: None,
    }
}

/// ´test:integration:door-record-contribution-buckets-match-retained-shapes´
#[test]
fn door_record_contribution_buckets_match_retained_shapes() {
    let expected_effects = [
        (DoorEffect::Pending, 0, 0, 0, 0, 0, 0, 1),
        (DoorEffect::Completed, 1, 0, 0, 0, 0, 0, 0),
        (DoorEffect::Refused, 0, 1, 0, 0, 0, 0, 0),
        (DoorEffect::Interrupted, 0, 0, 1, 0, 0, 0, 0),
        (DoorEffect::NotStarted, 0, 0, 0, 1, 0, 0, 0),
        (DoorEffect::Incomplete, 0, 0, 0, 0, 1, 0, 0),
        (DoorEffect::Unknown, 0, 0, 0, 0, 0, 1, 0),
    ];
    for (effect, completed, refused, interrupted, not_started, incomplete, unknown, pending) in
        expected_effects
    {
        let output = calculate_door_record_contributions(
            DoorContributionView {
                before: None,
                after: DoorRequestView {
                    effect,
                    ..door_record()
                },
            },
            checked_mode(),
        )
        .expect("checked door record");
        assert_eq!(
            output.new_shape.counts,
            ShapeCounts {
                requests: 1,
                would_allow: 1,
                effect_completed: completed,
                effect_refused: refused,
                effect_interrupted: interrupted,
                effect_not_started: not_started,
                effect_incomplete: incomplete,
                effect_unknown: unknown,
                effect_pending: pending,
                ..ShapeCounts::default()
            }
        );
    }
}

/// ´test:integration:door-record-contribution-prediction-buckets-are-literal´
#[test]
fn door_record_contribution_prediction_buckets_are_literal() {
    for (prediction, expected) in [
        (Some(Judgement::Allow), (1, 0, 0, 0)),
        (Some(Judgement::Refuse), (0, 1, 0, 0)),
        (Some(Judgement::Refer), (0, 0, 0, 1)),
        (None, (0, 0, 1, 0)),
    ] {
        let mut after = door_record();
        after.feedback.would_do = prediction;
        let output = calculate_door_record_contributions(
            DoorContributionView {
                before: None,
                after,
            },
            checked_mode(),
        )
        .expect("prediction bucket");
        let counts = output.new_shape.counts;
        assert_eq!(
            (
                counts.would_allow,
                counts.would_refuse,
                counts.would_undecided,
                counts.would_refer
            ),
            expected
        );
    }
}

/// ´test:integration:door-record-contribution-labels-and-targets-are-derived´
#[test]
fn door_record_contribution_labels_and_targets_are_derived() {
    let before = door_record();
    let after = DoorRequestView {
        class: "workspace",
        operation: "compute-workspace",
        shape_key: "shape-b",
        feedback: Feedback {
            adjudicated: true,
            enforced: true,
            would_do: Some(Judgement::Allow),
            treatment: Some(Judgement::Refuse),
            labelled_at: Some(20),
        },
        effect: DoorEffect::Completed,
        owner_state: Some("adjudicated"),
        ..before
    };
    let output = calculate_door_record_contributions(
        DoorContributionView {
            before: Some(before),
            after,
        },
        checked_mode(),
    )
    .expect("changed shape target");
    let old = output.old_shape.expect("old shape");
    assert_eq!(old.member.request_id, "request-1");
    assert_eq!(
        (
            old.shape.class.as_str(),
            old.shape.operation.as_str(),
            old.shape.shape_key.as_str()
        ),
        ("compute", "compute", "shape-a")
    );
    assert_eq!(old.member.shape, old.shape);
    assert_eq!(
        old.counts,
        ShapeCounts {
            requests: 1,
            would_allow: 1,
            effect_pending: 1,
            ..ShapeCounts::default()
        }
    );
    let new = output.new_shape;
    assert_eq!(new.member.request_id, "request-1");
    assert_eq!(
        (
            new.shape.class.as_str(),
            new.shape.operation.as_str(),
            new.shape.shape_key.as_str()
        ),
        ("workspace", "compute-workspace", "shape-b")
    );
    assert_eq!(new.member.shape, new.shape);
    assert_eq!(
        new.counts,
        ShapeCounts {
            requests: 1,
            would_allow: 1,
            labels_refuse: 1,
            corrections: 1,
            effect_completed: 1,
            ..ShapeCounts::default()
        }
    );
    let old_summary = output.old_summary.expect("old summary");
    assert_eq!(old_summary.targets.run, "run-1");
    assert_eq!(old_summary.targets.class_policy_name, "compute");
    assert_eq!(old_summary.targets.class_policy_family, "class");
    assert_eq!(old_summary.targets.class_policy_detail, "");
    assert!(!old_summary.unresolved_correction);
    assert_eq!(output.new_summary.targets.class_policy_name, "workspace");
    assert!(output.new_summary.unresolved_correction);
    assert!(!output.new_summary.unpublished);
}

/// ´test:integration:door-record-contribution-label-groups-are-literal´
#[test]
fn door_record_contribution_label_groups_are_literal() {
    let mut after = door_record();
    after.feedback.adjudicated = true;
    after.feedback.treatment = Some(Judgement::Refuse);
    after.feedback.labelled_at = Some(20);
    after.effect = DoorEffect::Completed;
    for (prediction, expected) in [
        (Some(Judgement::Refuse), (1, 0, 0)),
        (None, (0, 1, 0)),
        (Some(Judgement::Refer), (0, 0, 1)),
    ] {
        let mut labelled = after;
        labelled.feedback.would_do = prediction;
        let counts = calculate_door_record_contributions(
            DoorContributionView {
                before: None,
                after: labelled,
            },
            checked_mode(),
        )
        .expect("label group")
        .new_shape
        .counts;
        assert_eq!(
            (
                counts.agreements,
                counts.labels_after_undecided,
                counts.labels_after_refer
            ),
            expected
        );
    }
}

/// ´test:integration:door-record-contribution-keeps-mode-and-publication-distinct´
#[test]
fn door_record_contribution_keeps_mode_and_publication_distinct() {
    let mut after = door_record();
    after.feedback.adjudicated = true;
    after.feedback.treatment = Some(Judgement::Refuse);
    after.feedback.labelled_at = Some(20);
    after.effect = DoorEffect::Completed;
    let output = calculate_door_record_contributions(
        DoorContributionView {
            before: Some(after),
            after,
        },
        CheckedContributionRows {
            before_mode_setting: None,
            after_mode_setting: Some((false, Some(21))),
        },
    )
    .expect("setting resolves correction");
    assert!(
        output
            .old_summary
            .expect("old summary")
            .unresolved_correction
    );
    assert!(!output.new_summary.unresolved_correction);
    assert!(output.new_summary.unpublished);
    let published = calculate_door_record_contributions(
        DoorContributionView {
            before: Some(after),
            after: DoorRequestView {
                owner_state: Some("waiting"),
                ..after
            },
        },
        checked_mode(),
    )
    .expect("publication transition");
    assert!(published.old_summary.expect("old summary").unpublished);
    assert!(!published.new_summary.unpublished);
    assert!(
        !calculate_door_record_contributions(
            DoorContributionView {
                before: None,
                after: door_record()
            },
            checked_mode()
        )
        .expect("pending effect")
        .new_summary
        .unpublished
    );
    assert_eq!(
        calculate_door_record_contributions(
            DoorContributionView {
                before: Some(after),
                after: DoorRequestView {
                    id: "another",
                    ..after
                }
            },
            checked_mode(),
        )
        .expect_err("changed request identity"),
        DoorContributionError::ProposedValueConflict
    );
}

/// ´test:integration:door-record-contribution-keeps-operation-targets-distinct´
#[test]
fn door_record_contribution_keeps_operation_targets_distinct() {
    let before = door_record();
    let after = DoorRequestView {
        operation: "compute-workspace",
        ..before
    };
    let result = calculate_door_record_contributions(
        DoorContributionView {
            before: Some(before),
            after,
        },
        checked_mode(),
    )
    .expect("distinct serial targets");
    let old = result.old_shape.expect("old target");
    assert_eq!(old.shape.operation, "compute");
    assert_eq!(old.member.shape.operation, "compute");
    assert_eq!(result.new_shape.shape.operation, "compute-workspace");
    assert_eq!(result.new_shape.member.shape.operation, "compute-workspace");
    assert_eq!(result.new_summary.targets.run, "run-1");
    assert_eq!(result.new_summary.targets.class_policy_name, "compute");
}

/// ´test:integration:door-record-contribution-separates-committed-and-proposed-faults´
#[test]
fn door_record_contribution_separates_committed_and_proposed_faults() {
    let valid = door_record();
    let invalid = DoorRequestView { class: "", ..valid };
    assert_eq!(
        calculate_door_record_contributions(
            DoorContributionView {
                before: Some(invalid),
                after: valid,
            },
            checked_mode(),
        ),
        Err(DoorContributionError::InvalidCommittedState),
    );
    assert_eq!(
        calculate_door_record_contributions(
            DoorContributionView {
                before: Some(valid),
                after: invalid,
            },
            checked_mode(),
        ),
        Err(DoorContributionError::ProposedValueConflict),
    );
}

/// ´test:integration:door-learned-capacity-keeps-the-request-when-learning-fills´
#[test]
fn door_learned_capacity_keeps_the_request_when_learning_fills() {
    let group = serde_json::json!({"allow":1,"refuse":0,"history":[],"citations":[]});
    let input = LearnedCapacityView {
        available: true,
        group_count: Some(0),
        index_bytes: Some(24),
        class: "compute",
        operation: "compute",
        shape_key: "shape-a",
        prior_group: None,
        proposed_group: Some(&group),
    };
    let index = serde_json::json!({"schema":1,"groups":{
        "[\"compute\",\"compute\",\"shape-a\"]":group
    }});
    let expected_bytes = u64::try_from(serde_json::to_vec(&index).expect("index encoding").len())
        .expect("fixture length");
    assert_eq!(
        derive_learned_capacity(input),
        Ok(LearnedCapacityOutcome::Updated {
            group_count: 1,
            index_bytes: expected_bytes,
        }),
    );
    assert_eq!(
        derive_learned_capacity(LearnedCapacityView {
            group_count: Some(512),
            index_bytes: Some(4_000_000),
            ..input
        }),
        Ok(LearnedCapacityOutcome::Unavailable(
            LearnedCapacityReason::ShapeIndexCapacity,
        )),
    );
    assert_eq!(
        derive_learned_capacity(LearnedCapacityView {
            group_count: Some(511),
            index_bytes: Some(4_194_303),
            ..input
        }),
        Ok(LearnedCapacityOutcome::Unavailable(
            LearnedCapacityReason::IndexByteCapacity,
        )),
    );
    assert_eq!(
        derive_learned_capacity(LearnedCapacityView {
            available: false,
            group_count: None,
            index_bytes: None,
            proposed_group: None,
            ..input
        }),
        Ok(LearnedCapacityOutcome::NoGroupUpdate),
    );
    assert_eq!(
        derive_learned_capacity(LearnedCapacityView {
            available: false,
            group_count: None,
            index_bytes: None,
            ..input
        }),
        Err(DoorContributionError::ProposedValueConflict),
    );
}

/// ´test:integration:door-learned-capacity-counts-group-punctuation-and-replacement´
#[test]
fn door_learned_capacity_counts_group_punctuation_and_replacement() {
    let first = serde_json::json!({"allow":1,"refuse":0,"history":[],"citations":[]});
    let second = serde_json::json!({"allow":0,"refuse":1,"history":[],"citations":[]});
    let replacement = serde_json::json!({"allow":2,"refuse":0,"history":[],"citations":[]});
    let one = serde_json::json!({"schema":1,"groups":{
        "[\"compute\",\"compute\",\"shape-a\"]":first
    }});
    let two = serde_json::json!({"schema":1,"groups":{
        "[\"compute\",\"compute\",\"shape-a\"]":first,
        "[\"compute\",\"compute\",\"shape-b\"]":second
    }});
    let replaced = serde_json::json!({"schema":1,"groups":{
        "[\"compute\",\"compute\",\"shape-a\"]":replacement,
        "[\"compute\",\"compute\",\"shape-b\"]":second
    }});
    let encoded = |value: &serde_json::Value| {
        u64::try_from(serde_json::to_vec(value).expect("index encoding").len())
            .expect("fixture length")
    };
    let add = LearnedCapacityView {
        available: true,
        group_count: Some(1),
        index_bytes: Some(encoded(&one)),
        class: "compute",
        operation: "compute",
        shape_key: "shape-b",
        prior_group: None,
        proposed_group: Some(&second),
    };
    assert_eq!(
        derive_learned_capacity(add),
        Ok(LearnedCapacityOutcome::Updated {
            group_count: 2,
            index_bytes: encoded(&two),
        }),
    );
    assert_eq!(
        derive_learned_capacity(LearnedCapacityView {
            group_count: Some(2),
            index_bytes: Some(encoded(&two)),
            shape_key: "shape-a",
            prior_group: Some(&first),
            proposed_group: Some(&replacement),
            ..add
        }),
        Ok(LearnedCapacityOutcome::Updated {
            group_count: 2,
            index_bytes: encoded(&replaced),
        }),
    );
    assert_eq!(
        derive_learned_capacity(LearnedCapacityView {
            group_count: Some(2),
            index_bytes: Some(encoded(&two)),
            prior_group: Some(&second),
            proposed_group: None,
            ..add
        }),
        Ok(LearnedCapacityOutcome::Updated {
            group_count: 1,
            index_bytes: encoded(&one),
        }),
    );
}
