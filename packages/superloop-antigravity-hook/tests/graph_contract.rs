use std::collections::{HashMap, HashSet};

use petgraph::algo::has_path_connecting;
use session_core::heartbeat::{Effect, Guard, State, heartbeat_graph};
use superloop_antigravity_hook::fixture_encode_verdict;

/// Every shared heartbeat verdict is reachable and terminal for the Antigravity adapter.
/// ´claim:superloopantigravityhook:every-verdict-has-protojson-encoding´
/// ´test:integration:antigravity-graph-verdicts-reachable´
#[test]
fn antigravity_graph_verdicts_reachable() {
    let graph = heartbeat_graph();
    let indexes = graph
        .node_indices()
        .map(|index| (graph[index], index))
        .collect::<HashMap<_, _>>();
    assert_eq!(graph.node_count(), State::ALL.len());
    assert_eq!(indexes.len(), State::ALL.len());
    assert_eq!(State::VERDICTS.len(), 18);
    for state in State::ALL {
        assert!(has_path_connecting(
            &graph,
            indexes[&State::Entry],
            indexes[&state],
            None
        ));
    }
    for verdict in State::VERDICTS {
        assert!(verdict.is_terminal());
        assert_eq!(graph.edges(indexes[&verdict]).count(), 0);
        let response = fixture_encode_verdict(verdict, "You've got mail.");
        assert!(response.ends_with('\n'));
        let protojson: serde_json::Value = serde_json::from_str(&response).expect("protojson");
        let blocked = matches!(
            verdict,
            State::BlockPrompt
                | State::BlockPromptFeedback
                | State::BlockViolation
                | State::BlockViolationFeedback
                | State::BlockViolationAndPrompt
                | State::BlockViolationAndPromptFeedback
                | State::BlockLetters
                | State::BlockLettersAndPrompt
                | State::BlockLettersAndViolation
                | State::BlockLettersAndViolationAndPrompt
        );
        if blocked {
            assert_eq!(protojson["decision"], "continue");
            assert!(
                protojson["reason"]
                    .as_str()
                    .is_some_and(|reason| reason.starts_with("Stop hook feedback:"))
            );
        } else if verdict == State::AllowSilent {
            assert_eq!(protojson, serde_json::json!({}));
        } else {
            assert_eq!(protojson["decision"], "stop");
        }
    }
    assert_eq!(
        State::ALL
            .into_iter()
            .filter(|state| state.is_terminal())
            .collect::<HashSet<_>>(),
        State::VERDICTS.into_iter().collect()
    );
}

/// Prompt and lapse transitions retain the shared graph's state effects.
/// ´claim:superloopantigravityhook:every-verdict-has-protojson-encoding´
/// ´test:integration:antigravity-graph-prompt-effects´
#[test]
fn antigravity_graph_prompt_effects() {
    let graph = heartbeat_graph();
    let indexes = graph
        .node_indices()
        .map(|index| (graph[index], index))
        .collect::<HashMap<_, _>>();
    for state in [State::ComposePrompt, State::ComposeViolationAndPrompt] {
        for edge in graph.edges_directed(indexes[&state], petgraph::Direction::Incoming) {
            assert!(edge.weight().effects.contains(&Effect::RecordPromptMarker));
        }
    }
    for state in [State::ComposeLapse, State::ComposeLapseAndViolation] {
        assert!(
            graph
                .edges(indexes[&state])
                .all(|edge| edge.weight().guard != Guard::LettersMayBlock)
        );
    }
}
