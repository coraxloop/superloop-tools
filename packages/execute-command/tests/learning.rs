use execute_command::learning::{
    CheckedContributionRows, CheckedLabelRecording, CheckedLearnedRows, DoorContributionError,
    DoorContributionView, DoorEffect, DoorLearnedHistoryRow, DoorRequestView, Feedback,
    LearnedCapacityOutcome, LearnedCapacityReason, LearnedCapacityView,
    LearnedEvidenceContribution, LearnedEvidenceTarget, ShapeCounts, ShapeRowTarget,
    calculate_door_contributions, calculate_door_record_contributions, derive_learned_capacity,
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

/// ´test:integration:door-learned-capacity-counts-escaped-utf8-key´
#[test]
fn door_learned_capacity_counts_escaped_utf8_key() {
    let group = serde_json::json!({"allow":0,"refuse":0,"history":[],"citations":[]});
    // The compact index has 24 envelope bytes, 36 encoded key bytes,
    // one separator byte and 50 group bytes. The key contains UTF-8,
    // a quote, a backslash and a newline.
    assert_eq!(
        derive_learned_capacity(LearnedCapacityView {
            available: true,
            group_count: Some(0),
            index_bytes: Some(24),
            class: "c",
            operation: "read",
            shape_key: "é\"\\\n",
            prior_group: None,
            proposed_group: Some(&group),
        }),
        Ok(LearnedCapacityOutcome::Updated {
            group_count: 1,
            index_bytes: 111,
        }),
    );
}

/// ´test:integration:door-learned-capacity-prefers-group-count-over-index-bytes´
#[test]
fn door_learned_capacity_prefers_group_count_over_index_bytes() {
    let group = serde_json::json!({"allow":0,"refuse":0,"citations":[],"history":[]});
    // A new group breaches both index limits. The selected reason is stable.
    assert_eq!(
        derive_learned_capacity(LearnedCapacityView {
            available: true,
            group_count: Some(512),
            index_bytes: Some(4_194_304),
            class: "c",
            operation: "read",
            shape_key: "s",
            prior_group: None,
            proposed_group: Some(&group),
        }),
        Ok(LearnedCapacityOutcome::Unavailable(
            LearnedCapacityReason::ShapeIndexCapacity,
        )),
    );
}

/// ´test:integration:door-learned-first-and-later-label-keep-one-credit-and-source´
#[test]
fn door_learned_first_and_later_label_keep_one_credit_and_source() {
    // L1, L1a and L2 in tab:superlooplane:door-contribution-reference-cases.
    let prediction = serde_json::json!({"decision":"undecided","reason":"initial"});
    let none = serde_json::Value::Null;
    let label = serde_json::json!({"treatment":"allow","reason":"first",
        "adjudicator":"owner","at":"20","request_id":"run:a","shape_key":"s",
        "would_do":{"decision":"undecided","reason":"initial"},"review_id":null});
    let unlabelled = DoorRequestView {
        id: "run:a",
        class: "c",
        operation: "read",
        shape_key: "s",
        feedback: Feedback {
            would_do: None,
            ..door_record().feedback
        },
        ..door_record()
    };
    let labelled = DoorRequestView {
        feedback: Feedback {
            adjudicated: true,
            treatment: Some(Judgement::Allow),
            labelled_at: Some(20),
            ..unlabelled.feedback
        },
        ..unlabelled
    };
    let prior = serde_json::json!({"allow":0,"refuse":0,"history":[],"citations":[]});
    let before = DoorLearnedHistoryRow {
        filed_at: "10",
        would_do: &prediction,
        label: &none,
        source_ordinal: 0,
    };
    let after = DoorLearnedHistoryRow {
        label: &label,
        source_ordinal: 1,
        ..before
    };
    let result = calculate_door_contributions(
        DoorContributionView {
            before: Some(unlabelled),
            after: labelled,
        },
        checked_mode(),
        CheckedLearnedRows {
            before: Some(before),
            after,
            label_recording: CheckedLabelRecording::NewlyRecordedLabel {
                request_id: "run:a",
                history_ordinal: 1,
            },
            prior_group: Some(&prior),
            available: true,
            group_count: Some(1),
            index_bytes: Some(260),
            retirement: false,
        },
    )
    .expect("first label");
    assert_eq!(
        result.record.old_shape.expect("old shape").counts,
        ShapeCounts {
            requests: 1,
            would_undecided: 1,
            effect_pending: 1,
            ..ShapeCounts::default()
        }
    );
    assert_eq!(
        result.record.new_shape.counts,
        ShapeCounts {
            requests: 1,
            would_undecided: 1,
            labels_allow: 1,
            labels_after_undecided: 1,
            effect_pending: 1,
            ..ShapeCounts::default()
        }
    );
    assert_eq!(result.learned.old_evidence, None);
    let evidence = result.learned.new_evidence.expect("new evidence");
    assert_first_label_evidence(&evidence);
    assert_first_label_group(result.learned.group.as_ref().expect("first group"));

    let (completed, group) = check_intervening_completion(
        labelled,
        after,
        result.learned.group.as_ref().expect("first group"),
    );
    check_later_label(completed, after, &group);
}

/// Keep L1's evidence target and label source independent of the group assertion.
fn assert_first_label_evidence(evidence: &LearnedEvidenceContribution) {
    assert_eq!(evidence.target.label_class, "allow");
    assert_eq!(evidence.target.request_id, "run:a");
    assert_eq!(
        (
            evidence.target.shape.class.as_str(),
            evidence.target.shape.operation.as_str(),
            evidence.target.shape.shape_key.as_str()
        ),
        ("c", "read", "s")
    );
    assert_eq!(evidence.source_request_id, "run:a");
    assert_eq!(evidence.source_ordinal, 1);
}

/// Keep L1's whole learned group and its compact encoding independent of the update.
/// # Panics
/// Panics only if the isolated checked result differs from the literal reference row.
fn assert_first_label_group(group: &serde_json::Value) {
    assert_eq!(
        group,
        &serde_json::json!({
            "allow":1,"refuse":0,
            "history":[{"id":"run:a","filed_at":"10",
                "would_do":{"decision":"undecided","reason":"initial"},
                "label":{"treatment":"allow","reason":"first",
                    "adjudicator":"owner","at":"20","request_id":"run:a","shape_key":"s",
                    "would_do":{"decision":"undecided","reason":"initial"},"review_id":null}}],
            "citations":["run:a"]
        })
    );
    assert_eq!(
        serde_json::to_string(group).expect("compact group"),
        r#"{"allow":1,"citations":["run:a"],"history":[{"filed_at":"10","id":"run:a","label":{"adjudicator":"owner","at":"20","reason":"first","request_id":"run:a","review_id":null,"shape_key":"s","treatment":"allow","would_do":{"decision":"undecided","reason":"initial"}},"would_do":{"decision":"undecided","reason":"initial"}}],"refuse":0}"#
    );
}

/// Check L1a's effect completion without advancing the owner-label source.
/// # Panics
/// Panics only if the isolated checked transition changes its learned evidence.
fn check_intervening_completion<'a>(
    labelled: DoorRequestView<'a>,
    history: DoorLearnedHistoryRow<'a>,
    prior: &serde_json::Value,
) -> (DoorRequestView<'a>, serde_json::Value) {
    let completed = DoorRequestView {
        effect: DoorEffect::Completed,
        ..labelled
    };
    let result = calculate_door_contributions(
        DoorContributionView {
            before: Some(labelled),
            after: completed,
        },
        checked_mode(),
        CheckedLearnedRows {
            before: Some(history),
            after: history,
            label_recording: CheckedLabelRecording::NoNewLabel,
            prior_group: Some(prior),
            available: true,
            group_count: Some(1),
            index_bytes: Some(400),
            retirement: false,
        },
    )
    .expect("intervening completion");
    assert_eq!(result.learned.group, Some(prior.clone()));
    assert_eq!(result.learned.old_evidence, result.learned.new_evidence);
    assert_eq!(
        result.learned.new_evidence.expect("source").source_ordinal,
        1
    );
    assert_eq!(
        calculate_door_contributions(
            DoorContributionView {
                before: Some(labelled),
                after: completed,
            },
            checked_mode(),
            CheckedLearnedRows {
                before: Some(history),
                after: DoorLearnedHistoryRow {
                    source_ordinal: 2,
                    ..history
                },
                label_recording: CheckedLabelRecording::NoNewLabel,
                prior_group: Some(prior),
                available: true,
                group_count: Some(1),
                index_bytes: Some(400),
                retirement: false,
            },
        ),
        Err(DoorContributionError::ProposedValueConflict)
    );
    (completed, prior.clone())
}

/// Check a second label's source and unchanged credit against literal rows.
/// # Panics
/// Panics only if the checked relabel differs from the retained group.
fn check_later_label(
    labelled: DoorRequestView<'_>,
    before: DoorLearnedHistoryRow<'_>,
    prior: &serde_json::Value,
) {
    let later_label = serde_json::json!({"treatment":"allow","reason":"recheck",
        "adjudicator":"owner","at":"30","request_id":"run:a","shape_key":"s",
        "would_do":{"decision":"undecided","reason":"initial"},"review_id":null});
    let later_record = DoorRequestView {
        feedback: Feedback {
            labelled_at: Some(30),
            ..labelled.feedback
        },
        ..labelled
    };
    let later = calculate_door_contributions(
        DoorContributionView {
            before: Some(labelled),
            after: later_record,
        },
        checked_mode(),
        CheckedLearnedRows {
            before: Some(before),
            after: DoorLearnedHistoryRow {
                label: &later_label,
                source_ordinal: 3,
                ..before
            },
            label_recording: CheckedLabelRecording::NewlyRecordedLabel {
                request_id: "run:a",
                history_ordinal: 3,
            },
            prior_group: Some(prior),
            available: true,
            group_count: Some(1),
            index_bytes: Some(400),
            retirement: false,
        },
    )
    .expect("later label");
    let group = later.learned.group.expect("bounded group");
    assert_eq!(
        group,
        serde_json::json!({
            "allow":1,"refuse":0,"citations":["run:a"],
            "history":[{"id":"run:a","filed_at":"10",
                "would_do":{"decision":"undecided","reason":"initial"},
                "label":{"treatment":"allow","reason":"recheck",
                    "adjudicator":"owner","at":"30","request_id":"run:a","shape_key":"s",
                    "would_do":{"decision":"undecided","reason":"initial"},"review_id":null}}]
        })
    );
    assert_eq!(later.learned.old_evidence.expect("old").source_ordinal, 1);
    assert_eq!(later.learned.new_evidence.expect("new").source_ordinal, 3);
    assert_eq!(
        calculate_door_contributions(
            DoorContributionView {
                before: Some(labelled),
                after: later_record,
            },
            checked_mode(),
            CheckedLearnedRows {
                before: Some(before),
                after: DoorLearnedHistoryRow {
                    label: &later_label,
                    source_ordinal: 1,
                    ..before
                },
                label_recording: CheckedLabelRecording::NewlyRecordedLabel {
                    request_id: "run:a",
                    history_ordinal: 3,
                },
                prior_group: Some(prior),
                available: true,
                group_count: Some(1),
                index_bytes: Some(400),
                retirement: false,
            },
        ),
        Err(DoorContributionError::ProposedValueConflict)
    );
    assert_eq!(
        calculate_door_contributions(
            DoorContributionView {
                before: Some(labelled),
                after: later_record,
            },
            checked_mode(),
            CheckedLearnedRows {
                before: Some(before),
                after: DoorLearnedHistoryRow {
                    label: &later_label,
                    source_ordinal: 1,
                    ..before
                },
                label_recording: CheckedLabelRecording::NoNewLabel,
                prior_group: Some(prior),
                available: true,
                group_count: Some(1),
                index_bytes: Some(400),
                retirement: false,
            },
        ),
        Err(DoorContributionError::ProposedValueConflict)
    );
}

/// Equal label bytes can still be a new owner-recorded event.
/// # Panics
/// Panics only if the isolated checked rows lose the later source or add credit.
/// ´test:integration:door-equal-label-event-moves-source-without-credit´
#[test]
fn door_equal_label_event_moves_source_without_credit() {
    let prediction = serde_json::json!({"decision":"allow","reason":"look"});
    let label = serde_json::json!({"treatment":"allow","reason":"first",
        "adjudicator":"owner","at":"20","request_id":"request-1","shape_key":"shape-a",
        "would_do":{"decision":"allow","reason":"look"},"review_id":null});
    let request = DoorRequestView {
        feedback: Feedback {
            adjudicated: true,
            treatment: Some(Judgement::Allow),
            labelled_at: Some(20),
            ..door_record().feedback
        },
        ..door_record()
    };
    let prior = serde_json::json!({"allow":1,"refuse":0,"citations":["request-1"],
        "history":[{"id":"request-1","filed_at":"10","would_do":prediction,"label":label}]});
    let old = DoorLearnedHistoryRow {
        filed_at: "10",
        would_do: &prediction,
        label: &label,
        source_ordinal: 1,
    };
    let result = calculate_door_contributions(
        DoorContributionView {
            before: Some(request),
            after: request,
        },
        checked_mode(),
        CheckedLearnedRows {
            before: Some(old),
            after: DoorLearnedHistoryRow {
                source_ordinal: 2,
                ..old
            },
            label_recording: CheckedLabelRecording::NewlyRecordedLabel {
                request_id: "request-1",
                history_ordinal: 2,
            },
            prior_group: Some(&prior),
            available: true,
            group_count: Some(1),
            index_bytes: Some(500),
            retirement: false,
        },
    )
    .expect("equal label recorded again");
    assert_eq!(result.learned.old_evidence.expect("old").source_ordinal, 1);
    assert_eq!(result.learned.new_evidence.expect("new").source_ordinal, 2);
    let group = result.learned.group.expect("bounded group");
    assert_eq!(group["allow"], 1);
    assert_eq!(group["refuse"], 0);
    assert_eq!(group["citations"], serde_json::json!(["request-1"]));
    assert_eq!(group["history"], prior["history"]);
}

/// Exercise a checked recording against otherwise identical request and history views.
/// # Errors
/// Returns the calculation's typed fault for an inconsistent recording.
fn checked_recording_case<'a>(
    before: Option<DoorLearnedHistoryRow<'a>>,
    after: DoorLearnedHistoryRow<'a>,
    recording: CheckedLabelRecording<'a>,
    labelled: bool,
) -> Result<(), DoorContributionError> {
    let request = DoorRequestView {
        feedback: Feedback {
            adjudicated: labelled,
            treatment: labelled.then_some(Judgement::Allow),
            labelled_at: labelled.then_some(20),
            ..door_record().feedback
        },
        ..door_record()
    };
    calculate_door_contributions(
        DoorContributionView {
            before: before.map(|_| request),
            after: request,
        },
        checked_mode(),
        CheckedLearnedRows {
            before,
            after,
            label_recording: recording,
            prior_group: None,
            available: false,
            group_count: None,
            index_bytes: None,
            retirement: false,
        },
    )
    .map(|_| ())
}

/// ´test:integration:door-label-recording-refuses-nonadvancing-ordinal´
#[test]
fn door_label_recording_refuses_nonadvancing_ordinal() {
    let prediction = serde_json::json!({"decision":"allow","reason":"look"});
    let label = serde_json::json!({"treatment":"allow"});
    let row = DoorLearnedHistoryRow {
        filed_at: "10",
        would_do: &prediction,
        label: &label,
        source_ordinal: 1,
    };
    assert_eq!(
        checked_recording_case(Some(row), row, CheckedLabelRecording::NoNewLabel, true),
        Ok(())
    );
    assert_eq!(
        checked_recording_case(
            Some(row),
            row,
            CheckedLabelRecording::NewlyRecordedLabel {
                request_id: "request-1",
                history_ordinal: 1,
            },
            true,
        ),
        Err(DoorContributionError::ProposedValueConflict)
    );
}

/// ´test:integration:door-label-recording-refuses-another-request´
#[test]
fn door_label_recording_refuses_another_request() {
    let prediction = serde_json::json!({"decision":"allow","reason":"look"});
    let label = serde_json::json!({"treatment":"allow"});
    let old = DoorLearnedHistoryRow {
        filed_at: "10",
        would_do: &prediction,
        label: &label,
        source_ordinal: 1,
    };
    let next = DoorLearnedHistoryRow {
        source_ordinal: 2,
        ..old
    };
    for (request_id, expected) in [
        ("request-1", Ok(())),
        (
            "request-2",
            Err(DoorContributionError::ProposedValueConflict),
        ),
    ] {
        assert_eq!(
            checked_recording_case(
                Some(old),
                next,
                CheckedLabelRecording::NewlyRecordedLabel {
                    request_id,
                    history_ordinal: 2,
                },
                true,
            ),
            expected
        );
    }
}

/// ´test:integration:door-label-recording-refuses-null-new-label´
#[test]
fn door_label_recording_refuses_null_new_label() {
    let prediction = serde_json::json!({"decision":"allow","reason":"look"});
    let null = serde_json::Value::Null;
    let row = DoorLearnedHistoryRow {
        filed_at: "10",
        would_do: &prediction,
        label: &null,
        source_ordinal: 0,
    };
    assert_eq!(
        checked_recording_case(None, row, CheckedLabelRecording::NoNewLabel, false),
        Ok(())
    );
    assert_eq!(
        checked_recording_case(
            None,
            row,
            CheckedLabelRecording::NewlyRecordedLabel {
                request_id: "request-1",
                history_ordinal: 0,
            },
            false,
        ),
        Err(DoorContributionError::ProposedValueConflict)
    );
}

/// ´test:integration:door-first-label-requires-recorded-event´
#[test]
fn door_first_label_requires_recorded_event() {
    let prediction = serde_json::json!({"decision":"allow","reason":"look"});
    let label = serde_json::json!({"treatment":"allow"});
    let row = DoorLearnedHistoryRow {
        filed_at: "10",
        would_do: &prediction,
        label: &label,
        source_ordinal: 1,
    };
    assert_eq!(
        checked_recording_case(
            None,
            row,
            CheckedLabelRecording::NewlyRecordedLabel {
                request_id: "request-1",
                history_ordinal: 1,
            },
            true,
        ),
        Ok(())
    );
    assert_eq!(
        checked_recording_case(
            None,
            DoorLearnedHistoryRow {
                source_ordinal: 0,
                ..row
            },
            CheckedLabelRecording::NoNewLabel,
            true,
        ),
        Err(DoorContributionError::ProposedValueConflict)
    );
}

/// A later effect observation retains the history entry that recorded the label.
/// # Panics
/// Panics only if the isolated checked rows no longer preserve their source.
/// ´claim:learning:non-labelling-transition-retains-label-source´
/// ´test:integration:door-learned-non-label-transition-keeps-source´
#[test]
fn door_learned_non_label_transition_keeps_source() {
    let prediction = serde_json::json!({"decision":"undecided","reason":"look"});
    let label = serde_json::json!({"treatment":"allow","reason":"reviewed"});
    let prior = serde_json::json!({
        "allow":1,"refuse":0,"citations":["run:a"],
        "history":[{"id":"run:a","filed_at":"10","would_do":prediction,"label":label}]
    });
    let before = DoorRequestView {
        id: "run:a",
        class: "c",
        operation: "read",
        shape_key: "s",
        feedback: Feedback {
            adjudicated: true,
            would_do: None,
            treatment: Some(Judgement::Allow),
            labelled_at: Some(20),
            ..door_record().feedback
        },
        effect: DoorEffect::Pending,
        ..door_record()
    };
    let history = DoorLearnedHistoryRow {
        filed_at: "10",
        would_do: &prediction,
        label: &label,
        source_ordinal: 7,
    };
    let result = calculate_door_contributions(
        DoorContributionView {
            before: Some(before),
            after: DoorRequestView {
                effect: DoorEffect::Completed,
                ..before
            },
        },
        checked_mode(),
        CheckedLearnedRows {
            before: Some(history),
            after: history,
            label_recording: CheckedLabelRecording::NoNewLabel,
            prior_group: Some(&prior),
            available: true,
            group_count: Some(1),
            index_bytes: Some(400),
            retirement: false,
        },
    )
    .expect("non-labelling effect");
    let expected = LearnedEvidenceContribution {
        target: LearnedEvidenceTarget {
            shape: ShapeRowTarget {
                class: "c".into(),
                operation: "read".into(),
                shape_key: "s".into(),
            },
            label_class: "allow",
            request_id: "run:a".into(),
        },
        source_request_id: "run:a".into(),
        source_ordinal: 7,
    };
    assert_eq!(result.learned.old_evidence, Some(expected.clone()));
    assert_eq!(result.learned.new_evidence, Some(expected));
    assert_eq!(result.learned.group, Some(prior));
}

/// Stored learned credit requires at least one retained citation.
/// # Panics
/// Panics only if a malformed committed group is accepted by the calculation.
/// ´claim:learning:credited-prior-group-requires-citation´
/// ´test:integration:door-learned-credited-prior-group-requires-citation´
#[test]
fn door_learned_credited_prior_group_requires_citation() {
    let prediction = serde_json::json!({"decision":"undecided","reason":"look"});
    let null = serde_json::Value::Null;
    let after = DoorRequestView {
        id: "run:a",
        class: "c",
        operation: "read",
        shape_key: "s",
        feedback: Feedback {
            would_do: None,
            ..door_record().feedback
        },
        ..door_record()
    };
    for (allow, refuse, citations, valid) in [
        (1, 0, serde_json::json!([]), false),
        (0, 1, serde_json::json!([]), false),
        (1, 0, serde_json::json!(["run:a"]), true),
    ] {
        let prior = serde_json::json!({
            "allow":allow,"refuse":refuse,"history":[],"citations":citations
        });
        let result = calculate_door_contributions(
            DoorContributionView {
                before: None,
                after,
            },
            checked_mode(),
            CheckedLearnedRows {
                before: None,
                after: DoorLearnedHistoryRow {
                    filed_at: "10",
                    would_do: &prediction,
                    label: &null,
                    source_ordinal: 0,
                },
                label_recording: CheckedLabelRecording::NoNewLabel,
                prior_group: Some(&prior),
                available: true,
                group_count: Some(1),
                index_bytes: Some(400),
                retirement: false,
            },
        );
        if valid {
            assert!(result.is_ok(), "a credited group with a citation is valid");
        } else {
            assert_eq!(result, Err(DoorContributionError::InvalidCommittedState));
        }
    }
}

/// ´test:integration:door-learned-first-request-materializes-one-checked-group´
#[test]
fn door_learned_first_request_materializes_one_checked_group() {
    // S1 in tab:superlooplane:door-contribution-reference-cases.
    let prediction = serde_json::json!({"decision":"undecided","reason":"look"});
    let null = serde_json::Value::Null;
    let after = DoorRequestView {
        id: "run:a",
        class: "c",
        operation: "read",
        shape_key: "s",
        feedback: Feedback {
            adjudicated: false,
            enforced: false,
            would_do: None,
            treatment: None,
            labelled_at: None,
        },
        ..door_record()
    };
    let result = calculate_door_contributions(
        DoorContributionView {
            before: None,
            after,
        },
        checked_mode(),
        CheckedLearnedRows {
            before: None,
            after: DoorLearnedHistoryRow {
                filed_at: "10",
                would_do: &prediction,
                label: &null,
                source_ordinal: 0,
            },
            label_recording: CheckedLabelRecording::NoNewLabel,
            prior_group: None,
            available: true,
            group_count: Some(0),
            index_bytes: Some(24),
            retirement: false,
        },
    )
    .expect("first group");
    assert_eq!(result.record.new_shape.shape.class, "c");
    assert_eq!(result.record.new_shape.shape.operation, "read");
    assert_eq!(result.record.new_shape.shape.shape_key, "s");
    assert_eq!(
        result.record.new_shape.member.shape,
        result.record.new_shape.shape
    );
    assert_eq!(result.record.new_shape.member.request_id, "run:a");
    assert_eq!(
        result.record.new_shape.counts,
        ShapeCounts {
            requests: 1,
            would_undecided: 1,
            effect_pending: 1,
            ..ShapeCounts::default()
        }
    );
    assert_eq!(result.learned.new_evidence, None);
    assert_eq!(
        result.learned.capacity,
        LearnedCapacityOutcome::Updated {
            group_count: 1,
            index_bytes: 194,
        }
    );
    assert_eq!(
        result.learned.group,
        Some(serde_json::json!({
            "allow":0,"refuse":0,"citations":[],
            "history":[{"id":"run:a","filed_at":"10",
                "would_do":{"decision":"undecided","reason":"look"},"label":null}]
        }))
    );
}

/// ´test:integration:door-learned-history-orders-truncates-and-retains-retirement´
#[test]
fn door_learned_history_orders_truncates_and_retains_retirement() {
    // legacy door updater:index_judgement:2913-2933; table L4-L6.
    let prediction = serde_json::json!({"decision":"allow","reason":"look"});
    let null = serde_json::Value::Null;
    let prior = serde_json::json!({"allow":0,"refuse":0,"citations":[],"history":[
        {"id":"a","filed_at":"10","would_do":prediction,"label":null},
        {"id":"b","filed_at":"20","would_do":prediction,"label":null},
        {"id":"c","filed_at":"20","would_do":prediction,"label":null},
        {"id":"d","filed_at":"x","would_do":prediction,"label":null}
    ]});
    let after = DoorRequestView {
        id: "e",
        ..door_record()
    };
    let row = DoorLearnedHistoryRow {
        filed_at: "30",
        would_do: &prediction,
        label: &null,
        source_ordinal: 0,
    };
    let result = calculate_door_contributions(
        DoorContributionView {
            before: None,
            after,
        },
        checked_mode(),
        CheckedLearnedRows {
            before: None,
            after: row,
            label_recording: CheckedLabelRecording::NoNewLabel,
            prior_group: Some(&prior),
            available: true,
            group_count: Some(1),
            index_bytes: Some(1000),
            retirement: false,
        },
    )
    .expect("ordered group");
    let group = result.learned.group.expect("group");
    let ids: Vec<_> = group["history"]
        .as_array()
        .expect("history")
        .iter()
        .map(|entry| entry["id"].as_str().expect("id"))
        .collect();
    assert_eq!(ids, ["e", "c", "b", "a", "d"]);
    let retired = calculate_door_contributions(
        DoorContributionView {
            before: Some(after),
            after,
        },
        checked_mode(),
        CheckedLearnedRows {
            before: Some(row),
            after: row,
            label_recording: CheckedLabelRecording::NoNewLabel,
            prior_group: Some(&group),
            available: true,
            group_count: Some(1),
            index_bytes: Some(1000),
            retirement: true,
        },
    )
    .expect("retirement");
    assert_eq!(retired.learned.group, None);
    assert_eq!(
        retired.learned.capacity,
        LearnedCapacityOutcome::NoGroupUpdate
    );
}

/// ´test:integration:door-learned-retirement-retains-labelled-evidence´
#[test]
fn door_learned_retirement_retains_labelled_evidence() {
    // The legacy door updater retains first-label credit and citations on retirement.
    let prediction = serde_json::json!({"decision":"allow","reason":"look"});
    let label = serde_json::json!({"treatment":"allow","reason":"reviewed"});
    let request = DoorRequestView {
        feedback: Feedback {
            adjudicated: true,
            enforced: true,
            would_do: Some(Judgement::Allow),
            treatment: Some(Judgement::Allow),
            labelled_at: Some(20),
        },
        owner_state: Some("adjudicated"),
        ..door_record()
    };
    let row = DoorLearnedHistoryRow {
        filed_at: "10",
        would_do: &prediction,
        label: &label,
        source_ordinal: 1,
    };
    let prior = serde_json::json!({"allow":1,"refuse":0,
        "history":[{"id":"request-1","filed_at":"10",
            "would_do":{"decision":"allow","reason":"look"},
            "label":{"treatment":"allow","reason":"reviewed"}}],
        "citations":["request-1"]});
    let result = calculate_door_contributions(
        DoorContributionView {
            before: Some(request),
            after: request,
        },
        checked_mode(),
        CheckedLearnedRows {
            before: Some(row),
            after: row,
            label_recording: CheckedLabelRecording::NoNewLabel,
            prior_group: Some(&prior),
            available: true,
            group_count: Some(1),
            index_bytes: Some(300),
            retirement: true,
        },
    )
    .expect("retired evidence");
    assert_eq!(
        result.learned.capacity,
        LearnedCapacityOutcome::NoGroupUpdate
    );
    assert_eq!(result.learned.group, None);
    assert_eq!(result.learned.old_evidence, result.learned.new_evidence);
    let evidence = result.learned.new_evidence.expect("retained citation");
    assert_eq!(evidence.target.label_class, "allow");
    assert_eq!(evidence.source_ordinal, 1);
}

/// ´test:integration:door-learned-history-bound-is-measured-after-truncation´
#[test]
fn door_learned_history_bound_is_measured_after_truncation() {
    // Serial-policy-export history paragraph; legacy door updater:2842-2846 measures the same array.
    let group = |suffix: &str| {
        let history: Vec<_> = (1..=8)
            .map(|number| {
                let reason = if number == 1 {
                    format!("{}{suffix}", "\u{1}".repeat(1_358))
                } else {
                    "\u{1}".repeat(1_349)
                };
                serde_json::json!({
                    "id":format!("request-{number}"),"filed_at":number.to_string(),
                    "would_do":{"decision":"allow","reason":reason},"label":null
                })
            })
            .collect();
        serde_json::json!({"allow":0,"refuse":0,"citations":[],"history":history})
    };
    let at_bound = group("a");
    let over_bound = group("aa");
    assert_eq!(
        serde_json::to_vec(&at_bound["history"])
            .expect("bytes")
            .len(),
        65_536
    );
    assert_eq!(
        serde_json::to_vec(&over_bound["history"])
            .expect("bytes")
            .len(),
        65_537
    );
    let input = LearnedCapacityView {
        available: true,
        group_count: Some(0),
        index_bytes: Some(24),
        class: "c",
        operation: "read",
        shape_key: "s",
        prior_group: None,
        proposed_group: Some(&at_bound),
    };
    assert!(matches!(
        derive_learned_capacity(input),
        Ok(LearnedCapacityOutcome::Updated { .. })
    ));
    assert_eq!(
        derive_learned_capacity(LearnedCapacityView {
            proposed_group: Some(&over_bound),
            ..input
        }),
        Ok(LearnedCapacityOutcome::Unavailable(
            LearnedCapacityReason::GroupHistoryByteCapacity
        ))
    );
    assert_eq!(
        derive_learned_capacity(LearnedCapacityView {
            group_count: Some(1),
            index_bytes: Some(200_000),
            prior_group: Some(&over_bound),
            proposed_group: Some(&at_bound),
            ..input
        }),
        Err(DoorContributionError::InvalidCommittedState)
    );
}

/// ´test:integration:door-learned-unavailable-and-citation-bound-keep-evidence-separate´
#[test]
fn door_learned_unavailable_and_citation_bound_keep_evidence_separate() {
    // legacy door updater:2830-2850,2899-2911; serial auxiliary-state availability paragraph.
    let prediction = serde_json::json!({"decision":"allow","reason":"look"});
    let label = serde_json::json!({"treatment":"refuse","reason":"reviewed"});
    let row = DoorLearnedHistoryRow {
        filed_at: "20",
        would_do: &prediction,
        label: &label,
        source_ordinal: 3,
    };
    let after = DoorRequestView {
        feedback: Feedback {
            adjudicated: true,
            enforced: true,
            would_do: Some(Judgement::Allow),
            treatment: Some(Judgement::Refuse),
            labelled_at: Some(20),
        },
        ..door_record()
    };
    let unavailable = calculate_door_contributions(
        DoorContributionView {
            before: None,
            after,
        },
        checked_mode(),
        CheckedLearnedRows {
            before: None,
            after: row,
            label_recording: CheckedLabelRecording::NewlyRecordedLabel {
                request_id: after.id,
                history_ordinal: 3,
            },
            prior_group: None,
            available: false,
            group_count: None,
            index_bytes: None,
            retirement: false,
        },
    )
    .expect("canonical evidence remains");
    assert_eq!(unavailable.learned.group, None);
    assert_eq!(
        unavailable.learned.capacity,
        LearnedCapacityOutcome::NoGroupUpdate
    );
    assert_eq!(unavailable.record.new_shape.counts.corrections, 1);
    assert_eq!(
        unavailable
            .learned
            .new_evidence
            .expect("canonical label")
            .target
            .label_class,
        "refuse"
    );
    let valid_id = "a".repeat(160);
    let invalid_id = "a".repeat(161);
    for (id, accepted) in [(&valid_id, true), (&invalid_id, false)] {
        let candidate = calculate_door_contributions(
            DoorContributionView {
                before: None,
                after: DoorRequestView { id, ..after },
            },
            checked_mode(),
            CheckedLearnedRows {
                before: None,
                after: row,
                label_recording: CheckedLabelRecording::NewlyRecordedLabel {
                    request_id: id,
                    history_ordinal: 3,
                },
                prior_group: None,
                available: true,
                group_count: Some(0),
                index_bytes: Some(24),
                retirement: false,
            },
        );
        assert_eq!(candidate.is_ok(), accepted);
        if accepted {
            assert_eq!(
                candidate
                    .expect("valid citation")
                    .learned
                    .group
                    .expect("group")["citations"][0],
                id.as_str()
            );
        }
    }
}

/// ´test:integration:door-learned-candidate-capacity-does-not-install-oversized-history´
#[test]
fn door_learned_candidate_capacity_does_not_install_oversized_history() {
    // Record history-capacity paragraph; legacy door updater:2913-2929 orders then keeps eight.
    let escaped = "\u{1}".repeat(1_500);
    let prediction = serde_json::json!({"decision":"allow","reason":escaped});
    let null = serde_json::Value::Null;
    let history: Vec<_> = (1..=7)
        .map(|number| {
            serde_json::json!({
                "id":format!("request-{number}"),"filed_at":number.to_string(),
                "would_do":prediction,"label":null
            })
        })
        .collect();
    let prior = serde_json::json!({"allow":0,"refuse":0,"citations":[],"history":history});
    assert!(
        serde_json::to_vec(&prior["history"])
            .expect("prior bytes")
            .len()
            <= 65_536
    );
    let after = DoorRequestView {
        id: "request-8",
        ..door_record()
    };
    let row = DoorLearnedHistoryRow {
        filed_at: "8",
        would_do: &prediction,
        label: &null,
        source_ordinal: 0,
    };
    let result = calculate_door_contributions(
        DoorContributionView {
            before: None,
            after,
        },
        checked_mode(),
        CheckedLearnedRows {
            before: None,
            after: row,
            label_recording: CheckedLabelRecording::NoNewLabel,
            prior_group: Some(&prior),
            available: true,
            group_count: Some(1),
            index_bytes: Some(64_000),
            retirement: false,
        },
    )
    .expect("capacity outcome");
    assert_eq!(
        result.learned.capacity,
        LearnedCapacityOutcome::Unavailable(LearnedCapacityReason::GroupHistoryByteCapacity)
    );
    assert_eq!(result.learned.group, None);
    assert_eq!(result.record.new_shape.counts.requests, 1);
}

/// ´test:integration:door-learned-history-keeps-newest-eight´
#[test]
fn door_learned_history_keeps_newest_eight() {
    // legacy door updater:index_judgement:2918-2929; table L5.
    let prediction = serde_json::json!({"decision":"allow","reason":"look"});
    let prior_prediction = serde_json::json!({
        "decision":"allow","reason":"\u{1}".repeat(1_349)
    });
    let null = serde_json::Value::Null;
    let history: Vec<_> = (1..=8)
        .map(|number| {
            serde_json::json!({
                "id":format!("request-{number}"),"filed_at":number.to_string(),
                "would_do":prior_prediction,"label":null
            })
        })
        .collect();
    assert_eq!(
        serde_json::to_vec(&history).expect("eight bytes").len(),
        65_481
    );
    let mut untruncated = history.clone();
    untruncated.push(serde_json::json!({
        "id":"request-9","filed_at":"9","would_do":prediction,"label":null
    }));
    assert_eq!(
        serde_json::to_vec(&untruncated).expect("nine bytes").len(),
        65_576
    );
    let prior = serde_json::json!({"allow":0,"refuse":0,"citations":[],"history":history});
    let after = DoorRequestView {
        id: "request-9",
        ..door_record()
    };
    let row = DoorLearnedHistoryRow {
        filed_at: "9",
        would_do: &prediction,
        label: &null,
        source_ordinal: 0,
    };
    let result = calculate_door_contributions(
        DoorContributionView {
            before: None,
            after,
        },
        checked_mode(),
        CheckedLearnedRows {
            before: None,
            after: row,
            label_recording: CheckedLabelRecording::NoNewLabel,
            prior_group: Some(&prior),
            available: true,
            group_count: Some(1),
            index_bytes: Some(66_000),
            retirement: false,
        },
    )
    .expect("eight-entry history");
    let group = result.learned.group.expect("group");
    let ids: Vec<_> = group["history"]
        .as_array()
        .expect("history")
        .iter()
        .map(|entry| entry["id"].as_str().expect("id"))
        .collect();
    assert_eq!(
        ids,
        [
            "request-9",
            "request-8",
            "request-7",
            "request-6",
            "request-5",
            "request-4",
            "request-3",
            "request-2"
        ]
    );
    assert!(matches!(
        result.learned.capacity,
        LearnedCapacityOutcome::Updated { .. }
    ));
}

/// ´test:integration:door-learned-evidence-moves-with-classification-and-label´
#[test]
fn door_learned_evidence_moves_with_classification_and_label() {
    // Serial learned_evidence key and the door updater's later-label credit rule.
    let prediction = serde_json::json!({"decision":"allow","reason":"look"});
    let allow = serde_json::json!({"treatment":"allow","reason":"first"});
    let refuse = serde_json::json!({"treatment":"refuse","reason":"later"});
    let before = DoorRequestView {
        feedback: Feedback {
            adjudicated: true,
            enforced: true,
            would_do: Some(Judgement::Allow),
            treatment: Some(Judgement::Allow),
            labelled_at: Some(10),
        },
        owner_state: Some("adjudicated"),
        ..door_record()
    };
    let after = DoorRequestView {
        class: "workspace",
        operation: "compute-workspace",
        shape_key: "shape-b",
        feedback: Feedback {
            treatment: Some(Judgement::Refuse),
            labelled_at: Some(20),
            ..before.feedback
        },
        ..before
    };
    let prior = serde_json::json!({"allow":0,"refuse":0,"history":[],"citations":[]});
    let result = calculate_door_contributions(
        DoorContributionView {
            before: Some(before),
            after,
        },
        checked_mode(),
        CheckedLearnedRows {
            before: Some(DoorLearnedHistoryRow {
                filed_at: "10",
                would_do: &prediction,
                label: &allow,
                source_ordinal: 1,
            }),
            after: DoorLearnedHistoryRow {
                filed_at: "10",
                would_do: &prediction,
                label: &refuse,
                source_ordinal: 2,
            },
            label_recording: CheckedLabelRecording::NewlyRecordedLabel {
                request_id: after.id,
                history_ordinal: 2,
            },
            prior_group: Some(&prior),
            available: true,
            group_count: Some(1),
            index_bytes: Some(100),
            retirement: false,
        },
    )
    .expect("changed classification");
    let old = result.learned.old_evidence.expect("old key");
    let new = result.learned.new_evidence.expect("new key");
    assert_eq!(
        (
            old.target.shape.class.as_str(),
            old.target.shape.operation.as_str(),
            old.target.shape.shape_key.as_str(),
            old.target.label_class,
            old.source_ordinal
        ),
        ("compute", "compute", "shape-a", "allow", 1)
    );
    assert_eq!(
        (
            new.target.shape.class.as_str(),
            new.target.shape.operation.as_str(),
            new.target.shape.shape_key.as_str(),
            new.target.label_class,
            new.source_ordinal
        ),
        ("workspace", "compute-workspace", "shape-b", "refuse", 2)
    );
    let group = result.learned.group.expect("candidate group");
    assert_eq!(
        (group["allow"].as_u64(), group["refuse"].as_u64()),
        (Some(0), Some(0))
    );
    assert_eq!(group["history"][0]["id"], "request-1");
    assert_eq!(group["history"][0]["label"]["treatment"], "refuse");
}

/// ´test:integration:door-learned-calculation-returns-both-index-capacity-reasons´
#[test]
fn door_learned_calculation_returns_both_index_capacity_reasons() {
    // Serial-policy-export capacity paragraph; the door table's L9 and L10.
    let prediction = serde_json::json!({"decision":"allow","reason":"look"});
    let null = serde_json::Value::Null;
    let after = door_record();
    let row = DoorLearnedHistoryRow {
        filed_at: "10",
        would_do: &prediction,
        label: &null,
        source_ordinal: 0,
    };
    for (count, bytes, reason) in [
        (512, 4_000_000, LearnedCapacityReason::ShapeIndexCapacity),
        (511, 4_194_303, LearnedCapacityReason::IndexByteCapacity),
    ] {
        let result = calculate_door_contributions(
            DoorContributionView {
                before: None,
                after,
            },
            checked_mode(),
            CheckedLearnedRows {
                before: None,
                after: row,
                label_recording: CheckedLabelRecording::NoNewLabel,
                prior_group: None,
                available: true,
                group_count: Some(count),
                index_bytes: Some(bytes),
                retirement: false,
            },
        )
        .expect("capacity outcome");
        assert_eq!(
            result.learned.capacity,
            LearnedCapacityOutcome::Unavailable(reason)
        );
        assert_eq!(result.learned.group, None);
        assert_eq!(result.record.new_shape.counts.requests, 1);
    }
}
