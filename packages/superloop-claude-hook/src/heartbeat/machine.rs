use serde_json::{Map, Value, json};
pub use session_core::heartbeat::{
    Effect, Guard, State, Timing, Transition, heartbeat_graph, parse_timestamp,
    record_letters_listing_failure, record_panic, record_payload_failure,
};
use session_core::heartbeat::{
    Entry, FailureClass, Observations, StopFields, StopInput, Timer, heartbeat_armed_window,
    last_user_turn_index,
};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
const FEEDBACK_PREFIX: &str = "Stop hook feedback:";
/// Bound the stop's transcript search to 16 MiB: on 2026-12-03 a busy session
/// measured about 4 MiB per hour, and the wakeup search spans 62 minutes.
/// Exhaustion allows the stop with a person-visible notice because the turn or wakeup is unknown
/// (´[TOOLS-prin:publictools:ceilings-have-a-stated-purpose]´).
const TRANSCRIPT_LIMIT_BYTES: u64 = 16 * 1024 * 1024;
const READ_CHUNK_BYTES: u64 = 64 * 1024;
const BLOCK_REASON: &str = "HEARTBEAT GUARD: no wakeup is currently armed and the heartbeat toggle is ON. did you use ListAgents, are all your watchers happy? Please set the ScheduleWakeup now (the turn then ends naturally on its result), or - if this turn genuinely ends blocked on the user with nothing in flight - run `superloop heartbeat off --harness claude` first, then end the turn.";

const UNPROMPTED_MESSAGE: &str = "HEARTBEAT GUARD EXCEPTION (unprompted arm): ScheduleWakeup was armed UNPROMPTED this turn (before any guard block). Protocol: never arm unprompted - work, reply in text, and arm only when this hook prompts (or run `superloop heartbeat off --harness claude` when genuinely blocked on the user).";

const LAPSE_MESSAGE: &str = "HEARTBEAT GUARD EXCEPTION (lapse): the guard prompted 3 times this turn and the agent took neither legal exit (re-arm ScheduleWakeup / stop the heartbeat). The stop is allowed and the heartbeat has LAPSED - no wakeup is armed.";
const CAP_MESSAGE: &str = "HEARTBEAT GUARD: this stop is allowed because the guard could not establish the current user turn or wakeup state within its 16 MiB transcript search bound. No wakeup was confirmed: if this session should keep working, make sure it has one armed, or continue in a fresh session, where the search fits its bound.";

/// Captured semantic and process result for one evaluation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HookResult {
    /// Harness process status: zero for allow and two for block.
    pub status: u8,
    /// Hook-protocol response bytes for a visible allow.
    pub stdout: Vec<u8>,
    /// Agent-directed reason bytes for an intentional block.
    pub stderr: Vec<u8>,
    /// Reached composed terminal verdict node.
    pub state: State,
    /// Complete direct-graph path, including semantic nodes.
    pub path: Vec<State>,
    /// Number of controlled flush-race retries.
    pub retry_count: u8,
}

struct ClaudeObservations;
impl Observations for ClaudeObservations {
    fn load(&self, path: &Path, now: f64) -> Result<Vec<Entry>, FailureClass> {
        load_entries(path, now)
    }
    fn letters(&self, cwd: &str, home: &Path) -> super::letters::Listing {
        super::letters::inspect(cwd, home).1
    }
}

fn decode_entry(entry: &Map<String, Value>, offset: Option<u64>) -> Entry {
    let results = message_content(entry).map(|blocks| {
        blocks
            .iter()
            .filter_map(|block| {
                let block = block.as_object()?;
                (block.get("type").and_then(Value::as_str) == Some("tool_result")).then(|| {
                    (
                        required_identifier(block.get("tool_use_id")),
                        !json_truthy(block.get("is_error")),
                    )
                })
            })
            .collect()
    });
    let timers = message_content(entry).map(|blocks| {
        blocks
            .iter()
            .filter_map(|block| {
                let block = block.as_object()?;
                (block.get("type").and_then(Value::as_str) == Some("tool_use")
                    && block.get("name").and_then(Value::as_str) == Some("ScheduleWakeup"))
                .then(|| Timer {
                    id: required_identifier(block.get("id")),
                    parameters: object_or_empty(block.get("input")).map(|params| {
                        (
                            json_truthy(params.get("stop")),
                            params.get("delaySeconds").and_then(Value::as_f64),
                        )
                    }),
                })
            })
            .collect()
    });
    Entry {
        offset,
        sidechain: json_truthy(entry.get("isSidechain")),
        timestamp: entry_timestamp(entry),
        user: entry.get("type").and_then(Value::as_str) == Some("user"),
        assistant: entry.get("type").and_then(Value::as_str) == Some("assistant"),
        real_user: is_real_user_turn(entry),
        feedback: is_guard_feedback(entry),
        results,
        timers,
    }
}

fn decode(input: &[u8]) -> StopInput {
    let parsed = serde_json::from_slice::<Value>(input).ok();
    let payload = parsed.and_then(|value| value.as_object().cloned());
    let cwd = payload.as_ref().and_then(|object| {
        let event_valid = match object.get("hook_event_name") {
            None => true,
            Some(Value::String(event)) => event == "Stop",
            Some(_) => false,
        };
        if !event_valid {
            return None;
        }
        match object.get("cwd") {
            None | Some(Value::Null) => Some(String::new()),
            Some(Value::String(value)) => Some(value.clone()),
            Some(_) => None,
        }
    });
    let fields = (|| {
        let payload = payload.as_ref().ok_or(FailureClass::Payload)?;
        let transcript_path = match payload.get("transcript_path") {
            None | Some(Value::Null) => PathBuf::new(),
            Some(Value::String(value)) => PathBuf::from(value),
            Some(_) => return Err(FailureClass::Payload),
        };
        let session = match payload.get("session_id") {
            None | Some(Value::Null) => None,
            Some(Value::String(value)) if value.is_empty() => None,
            Some(Value::String(value)) => Some(value.clone()),
            Some(_) => return Err(FailureClass::Payload),
        };
        let retry = match payload.get("stop_hook_active") {
            None | Some(Value::Null | Value::Bool(false)) => false,
            Some(Value::Bool(true)) => true,
            Some(_) => return Err(FailureClass::Payload),
        };
        Ok(StopFields {
            transcript_path,
            session,
            retry,
        })
    })();
    StopInput { cwd, fields }
}

#[must_use]
pub fn run(input: &[u8], state_dir: &Path, timing: Timing) -> HookResult {
    run_with_listing(input, state_dir, timing, super::letters::Listing::Empty)
}

#[must_use]
pub fn run_with_listing(
    input: &[u8],
    state_dir: &Path,
    timing: Timing,
    listing: super::letters::Listing,
) -> HookResult {
    let result = session_core::heartbeat::run(
        &decode(input),
        state_dir,
        timing,
        &ClaudeObservations,
        listing,
    );
    terminal_result(
        result.state,
        result.path,
        result.retry_count,
        &result.feedback,
    )
}

fn terminal_result(state: State, path: Vec<State>, retry_count: u8, feedback: &str) -> HookResult {
    match state {
        State::AllowSilent => silent_result(state, path, retry_count),
        State::BlockPrompt => block_result(state, BLOCK_REASON, path, retry_count),
        State::BlockViolation => block_result(state, UNPROMPTED_MESSAGE, path, retry_count),
        State::BlockViolationAndPrompt => block_result(
            state,
            &format!("{UNPROMPTED_MESSAGE}\n\n{BLOCK_REASON}"),
            path,
            retry_count,
        ),
        State::AllowLapseAlarm => response_result(state, LAPSE_MESSAGE, path, retry_count),
        State::AllowLapseAndViolationAlarm => response_result(
            state,
            &format!("{LAPSE_MESSAGE}\n{UNPROMPTED_MESSAGE}"),
            path,
            retry_count,
        ),
        State::AllowCapNotice => response_result(state, CAP_MESSAGE, path, retry_count),
        State::BlockLetters => block_result(state, feedback, path, retry_count),
        State::BlockLettersAndPrompt => block_result(
            state,
            &letters_reason(feedback, BLOCK_REASON),
            path,
            retry_count,
        ),
        State::BlockLettersAndViolation => block_result(
            state,
            &letters_reason(feedback, UNPROMPTED_MESSAGE),
            path,
            retry_count,
        ),
        State::BlockLettersAndViolationAndPrompt => block_result(
            state,
            &letters_reason(feedback, &format!("{UNPROMPTED_MESSAGE}\n{BLOCK_REASON}")),
            path,
            retry_count,
        ),
        State::AllowLettersFeedback => response_result(state, feedback, path, retry_count),
        State::AllowLettersLapse => response_result(
            state,
            &format!("{LAPSE_MESSAGE}\n{feedback}"),
            path,
            retry_count,
        ),
        State::AllowLettersLapseAndViolation => response_result(
            state,
            &format!("{LAPSE_MESSAGE}\n{UNPROMPTED_MESSAGE}\n{feedback}"),
            path,
            retry_count,
        ),
        State::AllowLettersCap => response_result(
            state,
            &format!("{CAP_MESSAGE}\n{feedback}"),
            path,
            retry_count,
        ),
        State::BlockPromptFeedback => {
            json_block_result(state, BLOCK_REASON, feedback, path, retry_count)
        }
        State::BlockViolationFeedback => {
            json_block_result(state, UNPROMPTED_MESSAGE, feedback, path, retry_count)
        }
        State::BlockViolationAndPromptFeedback => json_block_result(
            state,
            &format!("{UNPROMPTED_MESSAGE}\n{BLOCK_REASON}"),
            feedback,
            path,
            retry_count,
        ),
        _ => silent_result(State::AllowSilent, path, retry_count),
    }
}

fn letters_reason(feedback: &str, heartbeat: &str) -> String {
    let (header, entries) = feedback.split_once('\n').unwrap_or((feedback, ""));
    format!("{header}\n{heartbeat}\n{entries}")
}

const fn silent_result(state: State, path: Vec<State>, retry_count: u8) -> HookResult {
    HookResult {
        status: 0,
        stdout: Vec::new(),
        stderr: Vec::new(),
        state,
        path,
        retry_count,
    }
}

fn block_result(state: State, reason: &str, path: Vec<State>, retry_count: u8) -> HookResult {
    HookResult {
        status: 2,
        stdout: Vec::new(),
        stderr: reason.as_bytes().to_vec(),
        state,
        path,
        retry_count,
    }
}

fn response_result(state: State, message: &str, path: Vec<State>, retry_count: u8) -> HookResult {
    let stdout = serde_json::to_vec(&json!({"systemMessage": message})).unwrap_or_default();
    HookResult {
        status: 0,
        stdout,
        stderr: Vec::new(),
        state,
        path,
        retry_count,
    }
}

fn json_block_result(
    state: State,
    reason: &str,
    feedback: &str,
    path: Vec<State>,
    retry_count: u8,
) -> HookResult {
    let mut result = silent_result(state, path, retry_count);
    result.stdout = serde_json::to_vec(
        &json!({"decision": "block", "reason": reason, "systemMessage": feedback}),
    )
    .unwrap_or_default();
    result
}

fn load_entries(path: &Path, now: f64) -> Result<Vec<Entry>, FailureClass> {
    let mut file = fs::File::open(path).map_err(|_| FailureClass::TranscriptRead)?;
    read_entries_backwards(&mut file, now, TRANSCRIPT_LIMIT_BYTES)?
        .ok_or(FailureClass::TranscriptLimit)
}

/// Read complete records from the end. An unresolved turn or timer search at the cap is unusable.
fn read_entries_backwards<R: Read + Seek>(
    file: &mut R,
    now: f64,
    limit: u64,
) -> Result<Option<Vec<Entry>>, FailureClass> {
    let size = file
        .seek(SeekFrom::End(0))
        .map_err(|_| FailureClass::TranscriptRead)?;
    let mut start = size;
    let mut bytes = Vec::new();
    while start > 0 {
        let take = READ_CHUNK_BYTES
            .max(size - start)
            .min(start)
            .min(limit.saturating_sub(size - start));
        if take == 0 {
            break;
        }
        start -= take;
        file.seek(SeekFrom::Start(start))
            .map_err(|_| FailureClass::TranscriptRead)?;
        let length = usize::try_from(take).map_err(|_| FailureClass::TranscriptRead)?;
        let mut chunk = vec![0; length];
        file.read_exact(&mut chunk)
            .map_err(|_| FailureClass::TranscriptRead)?;
        chunk.extend_from_slice(&bytes);
        bytes = chunk;
        let entries = parse_complete_entries(&bytes, start, start == 0)?;
        let turn = last_user_turn_index(&entries)?;
        let timer = heartbeat_armed_window(&entries, now, start == 0)?;
        if (turn.is_some() || start == 0) && timer.is_some() {
            return Ok(Some(entries));
        }
    }
    if start == 0 {
        return Ok(Some(parse_complete_entries(&bytes, 0, true)?));
    }
    Ok(None)
}

fn parse_complete_entries(
    bytes: &[u8],
    start: u64,
    reached_start: bool,
) -> Result<Vec<Entry>, FailureClass> {
    let skip = if reached_start {
        0
    } else {
        bytes
            .iter()
            .position(|byte| *byte == b'\n')
            .map_or(bytes.len(), |i| i + 1)
    };
    let mut entries = Vec::new();
    let mut offset = start + skip as u64;
    for line in bytes[skip..].split_inclusive(|byte| *byte == b'\n') {
        let text = std::str::from_utf8(line).map_err(|_| FailureClass::TranscriptRead)?;
        if let Ok(Value::Object(entry)) = serde_json::from_str::<Value>(text.trim()) {
            entries.push(decode_entry(&entry, Some(offset)));
        }
        offset += line.len() as u64;
    }
    Ok(entries)
}

fn is_real_user_turn(entry: &Map<String, Value>) -> Result<bool, FailureClass> {
    if entry.get("type").and_then(Value::as_str) != Some("user")
        || json_truthy(entry.get("isSidechain"))
    {
        return Ok(false);
    }
    if is_guard_feedback(entry)? {
        return Ok(false);
    }
    let Some(message) = message_object(entry)? else {
        return Ok(false);
    };
    match message.get("content") {
        Some(Value::Array(content)) => Ok(!content.iter().any(|block| {
            block.as_object().is_some_and(|object| {
                object.get("type").and_then(Value::as_str) == Some("tool_result")
            })
        })),
        Some(Value::String(_)) => Ok(true),
        _ => Ok(false),
    }
}

fn is_guard_feedback(entry: &Map<String, Value>) -> Result<bool, FailureClass> {
    if entry.get("type").and_then(Value::as_str) != Some("user")
        || json_truthy(entry.get("isSidechain"))
    {
        return Ok(false);
    }
    let Some(message) = message_object(entry)? else {
        return Ok(false);
    };
    Ok(match message.get("content") {
        Some(Value::String(content)) => content.starts_with(FEEDBACK_PREFIX),
        Some(Value::Array(content)) => content.iter().any(|block| {
            block.as_object().is_some_and(|object| {
                object.get("type").and_then(Value::as_str) == Some("text")
                    && object
                        .get("text")
                        .and_then(Value::as_str)
                        .is_some_and(|text| text.starts_with(FEEDBACK_PREFIX))
            })
        }),
        _ => false,
    })
}

fn message_content(entry: &Map<String, Value>) -> Result<&[Value], FailureClass> {
    let Some(message) = message_object(entry)? else {
        return Ok(&[]);
    };
    Ok(message
        .get("content")
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice))
}

fn message_object(entry: &Map<String, Value>) -> Result<Option<&Map<String, Value>>, FailureClass> {
    match entry.get("message") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(message)) => Ok(Some(message)),
        Some(value) if !json_truthy(Some(value)) => Ok(None),
        Some(_) => Err(FailureClass::TranscriptStructure),
    }
}

fn object_or_empty(value: Option<&Value>) -> Result<&Map<String, Value>, FailureClass> {
    static EMPTY: std::sync::LazyLock<Map<String, Value>> = std::sync::LazyLock::new(Map::new);
    match value {
        None | Some(Value::Null) => Ok(&EMPTY),
        Some(Value::Object(object)) => Ok(object),
        Some(candidate) if !json_truthy(Some(candidate)) => Ok(&EMPTY),
        Some(_) => Err(FailureClass::TranscriptStructure),
    }
}

fn required_identifier(value: Option<&Value>) -> Result<String, FailureClass> {
    value
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or(FailureClass::TranscriptStructure)
}

fn entry_timestamp(entry: &Map<String, Value>) -> Option<f64> {
    entry
        .get("timestamp")
        .and_then(Value::as_str)
        .and_then(parse_timestamp)
}

fn json_truthy(value: Option<&Value>) -> bool {
    match value {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(value)) => value.as_f64().is_none_or(|number| number != 0.0),
        Some(Value::String(value)) => !value.is_empty(),
        Some(Value::Array(value)) => !value.is_empty(),
        Some(Value::Object(value)) => !value.is_empty(),
    }
}

#[cfg(test)]
mod transcript_reader_tests {
    use super::read_entries_backwards;
    use std::io::{self, Cursor, Read, Seek, SeekFrom};

    struct Counted(Cursor<Vec<u8>>, usize);

    impl Read for Counted {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let count = self.0.read(buf)?;
            self.1 += count;
            Ok(count)
        }
    }

    impl Seek for Counted {
        fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
            self.0.seek(pos)
        }
    }

    fn ending() -> Vec<u8> {
        let mut bytes = br#"{"type":"user","timestamp":"2026-12-03T10:00:00Z","message":{"content":"question"}}"#.to_vec();
        bytes.push(b'\n');
        bytes
    }

    /// A growing prefix does not increase bytes read for the same resolved ending.
    /// ´test:unit:long-prefix-does-not-increase-read´
    #[test]
    fn long_prefix_does_not_increase_read() {
        let suffix = ending();
        let mut short = Counted(
            Cursor::new([vec![b'\n'; 128 * 1024], suffix.clone()].concat()),
            0,
        );
        let first = read_entries_backwards(&mut short, 1_796_295_780.0, 1024 * 1024)
            .expect("read")
            .expect("resolved");
        let mut long = Counted(
            Cursor::new([vec![b'\n'; 8 * 1024 * 1024], suffix].concat()),
            0,
        );
        let second = read_entries_backwards(&mut long, 1_796_295_780.0, 1024 * 1024)
            .expect("read")
            .expect("resolved");
        assert_eq!(short.1, long.1);
        assert_eq!(first.len(), second.len());
        assert_ne!(
            first.last().and_then(|entry| entry.offset),
            second.last().and_then(|entry| entry.offset)
        );
    }

    /// ´test:unit:turn-before-first-chunk-keeps-its-marker-as-tail-grows´
    #[test]
    fn turn_before_first_chunk_keeps_its_marker_as_tail_grows() {
        let mut source = vec![b'\n'; 2 * 1024 * 1024];
        source.extend(ending());
        source.extend(vec![b'\n'; 128 * 1024]);
        let mut before = Cursor::new(source.clone());
        let first = read_entries_backwards(&mut before, 1_796_295_780.0, 512 * 1024)
            .expect("read")
            .expect("resolved");
        source.extend(vec![b'\n'; 64 * 1024]);
        let mut after = Cursor::new(source);
        let second = read_entries_backwards(&mut after, 1_796_295_780.0, 512 * 1024)
            .expect("read")
            .expect("resolved");
        assert_eq!(
            first.last().and_then(|entry| entry.offset),
            Some(2 * 1024 * 1024)
        );
        assert_eq!(
            first.last().and_then(|entry| entry.offset),
            second.last().and_then(|entry| entry.offset)
        );
    }

    /// ´test:unit:unresolved-turn-at-cap-is-unusable´
    #[test]
    fn unresolved_turn_at_cap_is_unusable() {
        let mut source = ending();
        source.extend(vec![b'\n'; 128 * 1024]);
        let mut file = Cursor::new(source);
        assert!(
            read_entries_backwards(&mut file, 1_796_295_780.0, 64 * 1024)
                .expect("read")
                .is_none()
        );
    }

    /// ´test:unit:complete-record-crossing-a-chunk-is-decoded´
    #[test]
    fn complete_record_crossing_a_chunk_is_decoded() {
        let mut source =
            br#"{"type":"user","timestamp":"2026-12-03T10:00:00Z","message":{"content":""#.to_vec();
        source.extend(vec![b'x'; 70 * 1024]);
        source.extend(b"\"}}\n");
        let mut file = Cursor::new(source);
        let entries = read_entries_backwards(&mut file, 1_796_295_780.0, 256 * 1024)
            .expect("read")
            .expect("resolved");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].offset, Some(0));
    }

    /// ´test:unit:invalid-utf8-in-loaded-middle-is-a-transcript-read-failure´
    #[test]
    fn invalid_utf8_in_loaded_middle_is_a_transcript_read_failure() {
        let mut source = vec![b'\n'; 128 * 1024];
        source.extend(ending());
        source.extend(b"bad\xff\n");
        source.extend(ending());
        let mut file = Cursor::new(source);
        assert!(matches!(
            read_entries_backwards(&mut file, 1_796_295_780.0, 256 * 1024),
            Err(super::FailureClass::TranscriptRead)
        ));
    }
}
