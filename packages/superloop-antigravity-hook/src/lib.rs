#![doc = include_str!("../README.md")]

mod observations;

use std::ffi::OsString;
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use session_core::heartbeat::{self, FailureClass, State, StopFields, StopInput, Timing};
use session_core::pre_tool::{self, ScheduleDecision};

const INPUT_LIMIT: u64 = 1024 * 1024;
const PROMPT: &str = "HEARTBEAT GUARD: no schedule wakeup is armed. Use schedule with DurationSeconds now, or run `superloop heartbeat off --harness antigravity` if this turn is blocked on the user.";
const VIOLATION: &str = "HEARTBEAT GUARD EXCEPTION: schedule was armed before Stop hook feedback. Arm only after this guard prompts.";
const LAPSE: &str =
    "HEARTBEAT GUARD EXCEPTION: the guard prompted three times and no wakeup remains armed.";
const CAP: &str =
    "HEARTBEAT GUARD: the 16 MiB transcript search limit was reached; no wakeup was confirmed.";
const REFUSAL_REASON: &str = "HEARTBEAT GUARD: unprompted schedule arming is refused. Arm only after Stop hook feedback, or run `superloop heartbeat off --harness antigravity` when blocked on the user.";

/// Dispatch one Antigravity hook event and publish one protojson response.
///
/// # Panics
/// Only a debug build with the explicit panic fixture switch can request a test panic; the outer boundary catches it.
#[must_use]
pub fn execute(arguments: &[OsString]) -> u8 {
    let event = match arguments {
        [arg] if arg == "stop" => "Stop",
        [arg] if arg == "pre-tool-use" => "PreToolUse",
        _ => {
            let _written =
                io::stderr().write_all(b"usage: superloop-antigravity-hook stop|pre-tool-use\n");
            return 2;
        }
    };
    let mut input = Vec::new();
    let result = io::stdin()
        .lock()
        .take(INPUT_LIMIT + 1)
        .read_to_end(&mut input);
    let value = if result.is_ok() && input.len() as u64 <= INPUT_LIMIT {
        serde_json::from_slice::<Value>(&input).ok()
    } else {
        None
    };
    let response = std::panic::catch_unwind(|| {
        #[cfg(debug_assertions)]
        if std::env::var_os("SUPERLOOP_ANTIGRAVITY_HOOK_TEST_PANIC")
            .is_some_and(|value| !value.is_empty())
        {
            panic!("synthetic adapter failure");
        }
        let Some(payload) = value.as_ref().and_then(Value::as_object) else {
            return allow(event);
        };
        if payload.get("hookEventName").and_then(Value::as_str) != Some(event) {
            return allow(event);
        }
        let Some(session) = payload
            .get("conversationId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        else {
            return allow(event);
        };
        if payload.get("rootConversationId").and_then(Value::as_str) != Some(session) {
            return allow(event);
        }
        let Some(path) = payload.get("transcriptPath").and_then(Value::as_str) else {
            return allow(event);
        };
        if Path::new(path).components().any(|part| {
            matches!(
                part.as_os_str().to_str(),
                Some("antigravity-cli" | "subagents")
            )
        }) {
            return allow(event);
        }
        if std::env::var_os("SUPERLOOP_HEADLESS_LANE")
            .is_some_and(|s| !s.is_empty() && s.to_str() != Some("0"))
        {
            return allow(event);
        }
        if event == "Stop" {
            stop(payload, session, path)
        } else {
            pre_tool(payload, session)
        }
    });
    let response = response.unwrap_or_else(|_| allow(event));
    u8::from(io::stdout().lock().write_all(response.as_bytes()).is_err())
}

fn allow(event: &str) -> String {
    if event == "Stop" {
        "{}\n".into()
    } else {
        "{\"decision\":\"allow\"}\n".into()
    }
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}

fn stop(payload: &serde_json::Map<String, Value>, session: &str, path: &str) -> String {
    if payload.get("terminationReason").and_then(Value::as_str) != Some("NO_TOOL_CALL") {
        return allow("Stop");
    }
    let Some(cwd) = payload.get("cwd").and_then(Value::as_str) else {
        return allow("Stop");
    };
    let Some(home) = home() else {
        return allow("Stop");
    };
    let Some(retry) = payload.get("continuationActive").and_then(Value::as_bool) else {
        return allow("Stop");
    };
    let state = session_core::Harness::Antigravity.state_dir(&home);
    let input = StopInput {
        cwd: Some(cwd.to_owned()),
        fields: Ok(StopFields {
            transcript_path: PathBuf::from(path),
            session: Some(session.to_owned()),
            retry,
        }),
    };
    let observations = observations::AntigravityObservations;
    #[cfg(debug_assertions)]
    let timing = std::env::var("SUPERLOOP_ANTIGRAVITY_HOOK_TEST_NOW")
        .ok()
        .map_or_else(Timing::system, |now| {
            let retry = std::env::var("SUPERLOOP_ANTIGRAVITY_HOOK_TEST_RETRY_NOW")
                .unwrap_or_else(|_| now.clone());
            Timing::fixed(&now, &retry)
        });
    #[cfg(not(debug_assertions))]
    let timing = Timing::system();
    let letters = heartbeat::run(
        &input,
        &state,
        timing,
        &observations,
        session_core::letters::Listing::Empty,
    );
    render(letters.state, &letters.feedback)
}

fn fixture_input(input: &[u8]) -> StopInput {
    let value = serde_json::from_slice::<Value>(input).ok();
    let cwd = value
        .as_ref()
        .and_then(|value| value.get("cwd"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let fields = value
        .as_ref()
        .and_then(|value| {
            Some(StopFields {
                transcript_path: PathBuf::from(value.get("transcriptPath")?.as_str()?),
                session: value.get("conversationId")?.as_str().map(str::to_owned),
                retry: value.get("continuationActive")?.as_bool()?,
            })
        })
        .ok_or(FailureClass::Payload);
    StopInput { cwd, fields }
}

/// Evaluate a synthetic Stop event at fixed initial and retry times.
#[doc(hidden)]
#[must_use]
pub fn fixture_evaluate(
    input: &[u8],
    state_dir: &Path,
    initial_now: &str,
    retry_now: &str,
) -> heartbeat::Evaluation {
    heartbeat::run(
        &fixture_input(input),
        state_dir,
        Timing::fixed(initial_now, retry_now),
        &observations::AntigravityObservations,
        session_core::letters::Listing::Empty,
    )
}

/// Evaluate a synthetic Stop event with a fixed inbox listing.
#[doc(hidden)]
#[must_use]
pub fn fixture_evaluate_with_letters(
    input: &[u8],
    state_dir: &Path,
    now: &str,
    listing: &[u8],
) -> heartbeat::Evaluation {
    let listing = match listing {
        b"1\n" => session_core::letters::Listing::Notice,
        b"" => session_core::letters::Listing::Empty,
        _ => session_core::letters::Listing::Failed("synthetic listing failure".to_owned()),
    };
    heartbeat::run(
        &fixture_input(input),
        state_dir,
        Timing::fixed(now, now),
        &observations::AntigravityObservations,
        listing,
    )
}

/// Evaluate a synthetic Stop event while replacing its transcript at retry.
#[doc(hidden)]
#[must_use]
pub fn fixture_evaluate_with_reload(
    input: &[u8],
    state_dir: &Path,
    initial_now: &str,
    retry_now: &str,
    replacement_transcript: &[u8],
) -> heartbeat::Evaluation {
    heartbeat::run(
        &fixture_input(input),
        state_dir,
        Timing::fixed_with_reload(initial_now, retry_now, replacement_transcript),
        &observations::AntigravityObservations,
        session_core::letters::Listing::Empty,
    )
}

fn render(state: State, feedback: &str) -> String {
    let reason = match state {
        State::BlockPrompt => Some(PROMPT.to_owned()),
        State::BlockPromptFeedback => Some(format!("{PROMPT}\n{feedback}")),
        State::BlockViolation => Some(VIOLATION.to_owned()),
        State::BlockViolationFeedback => Some(format!("{VIOLATION}\n{feedback}")),
        State::BlockViolationAndPrompt => Some(format!("{VIOLATION}\n{PROMPT}")),
        State::BlockViolationAndPromptFeedback => {
            Some(format!("{VIOLATION}\n{PROMPT}\n{feedback}"))
        }
        State::BlockLetters => Some(feedback.to_owned()),
        State::BlockLettersAndPrompt => Some(format!("{feedback}\n{PROMPT}")),
        State::BlockLettersAndViolation => Some(format!("{feedback}\n{VIOLATION}")),
        State::BlockLettersAndViolationAndPrompt => {
            Some(format!("{feedback}\n{VIOLATION}\n{PROMPT}"))
        }
        _ => None,
    };
    if let Some(reason) = reason {
        return format!(
            "{}\n",
            json!({"decision":"continue", "reason":format!("Stop hook feedback: {reason}")})
        );
    }
    let visible = match state {
        State::AllowLapseAlarm => Some(LAPSE.to_owned()),
        State::AllowLapseAndViolationAlarm => Some(format!("{LAPSE}\n{VIOLATION}")),
        State::AllowCapNotice => Some(CAP.to_owned()),
        State::AllowLettersFeedback => Some(feedback.to_owned()),
        State::AllowLettersLapse => Some(format!("{LAPSE}\n{feedback}")),
        State::AllowLettersLapseAndViolation => Some(format!("{LAPSE}\n{VIOLATION}\n{feedback}")),
        State::AllowLettersCap => Some(format!("{CAP}\n{feedback}")),
        _ => None,
    };
    visible.map_or_else(
        || allow("Stop"),
        |reason| format!("{}\n", json!({"decision":"stop", "reason":reason})),
    )
}

/// Encode a shared terminal verdict for graph contract fixtures.
#[doc(hidden)]
#[must_use]
pub fn fixture_encode_verdict(state: State, feedback: &str) -> String {
    render(state, feedback)
}

fn pre_tool(payload: &serde_json::Map<String, Value>, session: &str) -> String {
    if payload
        .get("toolCall")
        .and_then(Value::as_object)
        .and_then(|call| call.get("name"))
        .and_then(Value::as_str)
        != Some("schedule")
    {
        return allow("PreToolUse");
    }
    let Some(cwd) = payload.get("cwd").and_then(Value::as_str) else {
        return allow("PreToolUse");
    };
    let Some(home) = home() else {
        return allow("PreToolUse");
    };
    let state = session_core::Harness::Antigravity.state_dir(&home);
    if pre_tool::schedule_wakeup(&state, session, cwd, Some(&home)) == ScheduleDecision::Refuse {
        format!("{}\n", json!({"decision":"deny", "reason":REFUSAL_REASON}))
    } else {
        allow("PreToolUse")
    }
}

#[cfg(test)]
mod tests {
    use super::{State, render};

    /// Every shared graph verdict has one valid Antigravity Stop encoding.
    /// ´claim:superloopantigravityhook:every-verdict-has-protojson-encoding´
    /// ´test:unit:antigravity-every-verdict-has-protojson-encoding´
    #[test]
    fn antigravity_every_verdict_has_protojson_encoding() {
        for state in State::VERDICTS {
            let response = render(state, "You've got mail.");
            assert!(response.ends_with('\n'));
            let value: serde_json::Value = serde_json::from_str(&response).expect("protojson");
            let blocked = matches!(
                state,
                State::BlockPrompt
                    | State::BlockViolation
                    | State::BlockViolationAndPrompt
                    | State::BlockLetters
                    | State::BlockLettersAndPrompt
                    | State::BlockLettersAndViolation
                    | State::BlockLettersAndViolationAndPrompt
                    | State::BlockPromptFeedback
                    | State::BlockViolationFeedback
                    | State::BlockViolationAndPromptFeedback
            );
            if blocked {
                assert_eq!(value["decision"], "continue", "{state:?}");
                assert!(
                    value["reason"]
                        .as_str()
                        .is_some_and(|reason| reason.starts_with("Stop hook feedback:"))
                );
            } else if state == State::AllowSilent {
                assert_eq!(value, serde_json::json!({}));
            } else {
                assert_eq!(value["decision"], "stop", "{state:?}");
            }
        }
    }
}
