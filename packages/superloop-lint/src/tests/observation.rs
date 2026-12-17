// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Torrust project contributors

//! # Test index
//!
//! | Test | Area | Claim |
//! |------|------|-------|
//! | [`captures_order_counts_and_inclusive_intervals`] | observation | Ordered scopes retain actual counters and inclusive elapsed time. |
//! | [`limits_preserve_coarse_stages_and_account_for_loss`] | observation | Detail loss keeps coarse stages and records what was omitted. |
//! | [`nested_and_threaded_captures_are_isolated`] | observation | Nested and parallel callers own separate capture contexts. |
//! | [`errors_and_unwinds_preserve_values_and_restore_context`] | observation | Capture leaves values and errors intact and restores context after unwind. Witnesses (´[TOOLS-inv:output:observation-never-judges]´). |

use crate::observation::*;

/// Ordered scopes retain actual counters and inclusive elapsed time.
///
/// # Panics
/// Panics only if the fixed capture violates its stage contract.
/// ´claim:observation:capture-retains-order-counts-and-time´
/// ´test:crate:captures-order-counts-and-inclusive-intervals´
#[test]
fn captures_order_counts_and_inclusive_intervals() {
    let captured = record_operation(Entry::LibraryRoot, |_| {
        within_stage(StageId::InventoryTests, Attribution::default(), |_| 7);
        within_stage(StageId::InventoryTests, Attribution::clear(), |_| 9)
    });
    assert_eq!(captured.value, 9);
    let rows = &captured.observation.stages;
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1].name, "inventory.tests");
    assert_eq!(rows[2].name, "inventory.tests");
    assert_eq!(rows[1].counts[&WorkCounter::ChecksRun], 1);
    assert!(rows[0].elapsed_ns >= rows[1].elapsed_ns + rows[2].elapsed_ns);
}

/// Detail loss keeps coarse stages and records what was omitted.
///
/// # Panics
/// Panics only if the fixed capture violates its loss contract.
/// ´claim:observation:loss-preserves-coarse-stages´
/// ´test:crate:limits-preserve-coarse-stages-and-account-for-loss´
#[test]
fn limits_preserve_coarse_stages_and_account_for_loss() {
    let captured = record_operation(Entry::LibraryRoot, |_| {
        within_stage(
            StageId::InventoryTests,
            Attribution {
                policy: Dimension::Name("invalid dimension!"),
                owner: Dimension::Inherit,
            },
            |_| {
                add_work(WorkCounter::ReadAttempts, u64::MAX);
                add_work(WorkCounter::ReadAttempts, 1);
            },
        );
        for _ in 0..300 {
            within_stage(StageId::InventoryTests, Attribution::default(), |_| {
                add_work(WorkCounter::ReadAttempts, 1);
            });
        }
        within_stage(StageId::InventoryTodos, Attribution::default(), |_| {});
    });
    let observed = captured.observation;
    assert!(observed.stages.len() <= 1_024);
    assert!(
        observed
            .stages
            .iter()
            .any(|row| row.name == "inventory.tests")
    );
    assert!(
        observed
            .stages
            .iter()
            .any(|row| row.name == "inventory.todos")
    );
    let checks_run: u64 = observed
        .stages
        .iter()
        .map(|row| {
            row.counts
                .get(&WorkCounter::ChecksRun)
                .copied()
                .unwrap_or(0)
        })
        .sum();
    assert_eq!(checks_run, 302);
    assert!(observed.loss.stages > 0);
    assert_eq!(observed.loss.dimensions, 1);
    assert!(!observed.detail_complete);
    assert!(observed.stages[1].saturated);
    assert!(observed.stages[0].saturated);
    assert!(observed.stages[0].counts_collapsed);

    let mut maximal = StageObservation::root(&"x".repeat(64));
    maximal.policy = Some("P".repeat(64));
    maximal.owner = Some("O".repeat(64));
    maximal.elapsed_ns = u64::MAX;
    maximal.invocations = u64::MAX;
    maximal.outcome = StageOutcome::Refused;
    maximal.failure_class = Some(FailureClass::Publication);
    maximal.saturated = true;
    maximal.lost_outcomes = Some(u64::MAX);
    maximal.counts_collapsed = true;
    for counter in [
        WorkCounter::ArtifactReadAttempts,
        WorkCounter::ArtifactBytesRead,
        WorkCounter::ReadAttempts,
        WorkCounter::FilesRead,
        WorkCounter::BytesRead,
        WorkCounter::ReadFailures,
        WorkCounter::ChecksRun,
    ]
    .into_iter()
    .chain(WorkCounter::UNMEASURED)
    {
        maximal.counts.insert(counter, u64::MAX);
    }
    assert!(
        serde_json::to_vec(&maximal).expect("maximal row").len()
            <= super::super::observation::OBSERVATION_ROW_RESERVATION
    );
}

/// Nested and parallel callers own separate capture contexts.
///
/// # Panics
/// Panics only if the fixed captures fail to remain isolated.
/// ´claim:observation:capture-contexts-are-isolated´
/// ´test:crate:nested-and-threaded-captures-are-isolated´
#[test]
fn nested_and_threaded_captures_are_isolated() {
    let outer = record_operation(Entry::LibraryRoot, |_| {
        let inner = record_operation(Entry::LibraryPlan, |_| {
            within_stage(StageId::PlanCompile, Attribution::default(), |_| 3)
        });
        assert_eq!(inner.value, 3);
        assert_eq!(inner.observation.stages.len(), 2);
        within_stage(StageId::InventoryClaims, Attribution::default(), |_| 5)
    });
    assert_eq!(outer.value, 5);
    assert_eq!(outer.observation.stages.len(), 2);
    let threads: Vec<_> = (0..2)
        .map(|_| {
            std::thread::spawn(|| {
                record_operation(Entry::LibraryRoot, |_| {
                    within_stage(StageId::InventoryConstants, Attribution::default(), |_| 1)
                })
                .observation
                .stages
                .len()
            })
        })
        .collect();
    for thread in threads {
        assert_eq!(thread.join().expect("capture thread"), 2);
    }
}

/// Capture leaves values and errors intact and restores context after unwind.
/// Witnesses (´[TOOLS-inv:output:observation-never-judges]´).
///
/// # Panics
/// Panics only if the fixed capture changes a value or error.
/// ´claim:observation:errors-and-unwinds-leave-values-intact´
/// ´test:crate:errors-and-unwinds-preserve-values-and-restore-context´
#[test]
fn errors_and_unwinds_preserve_values_and_restore_context() {
    struct Error;
    let captured = record_operation(Entry::LibraryRoot, |_| {
        let error = within_result(
            StageId::PlanCompile,
            Attribution::default(),
            FailureClass::Plan,
            || Err::<(), _>(Error),
        );
        assert!(error.is_err());
        drop(std::panic::catch_unwind(|| {
            within_stage(StageId::LabelsAnalyze, Attribution::default(), |_| {
                panic!("child")
            });
        }));
        within_stage(StageId::ResultConstruct, Attribution::default(), |_| 11)
    });
    assert_eq!(captured.value, 11);
    assert_eq!(
        captured.observation.stages[1].outcome,
        StageOutcome::Refused
    );
    assert_eq!(
        captured.observation.stages[2].outcome,
        StageOutcome::Unwound
    );
    assert_eq!(
        captured.observation.stages[3].outcome,
        StageOutcome::Completed
    );
}
