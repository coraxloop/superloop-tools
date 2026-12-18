use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read as _, Seek as _, SeekFrom};
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use nix::fcntl::{FcntlArg, OFlag, fcntl};
use serde_json::Value;
use session_core::heartbeat::{
    self, Entry, FailureClass, Observations, Timer, heartbeat_armed_window, last_user_turn_index,
};
use session_core::letters::Listing;

const LIMIT: u64 = 16 * 1024 * 1024;
const CHUNK: usize = 64 * 1024;
const TASK_PREFIX: &str = "Tool is running as a background task with task id: ";

pub struct AntigravityObservations;

impl Observations for AntigravityObservations {
    fn load(&self, path: &Path, now: f64) -> Result<Vec<Entry>, FailureClass> {
        let mut file = File::open(path).map_err(|_| FailureClass::TranscriptRead)?;
        let mut start = file
            .seek(SeekFrom::End(0))
            .map_err(|_| FailureClass::TranscriptRead)?;
        let mut bytes = Vec::new();
        while start > 0 {
            let take = start
                .min(CHUNK as u64)
                .min(LIMIT.saturating_sub(bytes.len() as u64));
            if take == 0 {
                break;
            }
            start -= take;
            file.seek(SeekFrom::Start(start))
                .map_err(|_| FailureClass::TranscriptRead)?;
            let take = usize::try_from(take).map_err(|_| FailureClass::TranscriptLimit)?;
            let mut chunk = vec![0; take];
            file.read_exact(&mut chunk)
                .map_err(|_| FailureClass::TranscriptRead)?;
            chunk.extend_from_slice(&bytes);
            bytes = chunk;
            let skip = if start == 0 {
                0
            } else {
                bytes
                    .iter()
                    .position(|byte| *byte == b'\n')
                    .map_or(bytes.len(), |index| index + 1)
            };
            let text =
                std::str::from_utf8(&bytes[skip..]).map_err(|_| FailureClass::TranscriptRead)?;
            let base_offset = start
                .checked_add(u64::try_from(skip).map_err(|_| FailureClass::TranscriptLimit)?)
                .ok_or(FailureClass::TranscriptLimit)?;
            let entries = decode(text, base_offset);
            if start == 0
                || (last_user_turn_index(&entries)?.is_some()
                    && heartbeat_armed_window(&entries, now, false)?.is_some())
            {
                return Ok(entries);
            }
        }
        if start == 0 {
            Ok(decode(
                std::str::from_utf8(&bytes).map_err(|_| FailureClass::TranscriptRead)?,
                0,
            ))
        } else {
            Err(FailureClass::TranscriptLimit)
        }
    }

    fn letters(&self, cwd: &str, home: &Path) -> Listing {
        inspect_letters(cwd, home)
    }
}

const fn blank(stamp: Option<f64>) -> Entry {
    Entry {
        offset: None,
        sidechain: false,
        timestamp: stamp,
        user: false,
        assistant: false,
        real_user: Ok(false),
        feedback: Ok(false),
        results: Ok(Vec::new()),
        timers: Ok(Vec::new()),
    }
}

fn stamp(value: &Value) -> Option<f64> {
    value
        .get("created_at")
        .or_else(|| value.get("timestamp"))
        .and_then(Value::as_str)
        .and_then(heartbeat::parse_timestamp)
}

fn args(value: &Value) -> Option<Value> {
    match value {
        Value::Object(_) => Some(value.clone()),
        Value::String(text) => serde_json::from_str::<Value>(text)
            .ok()
            .filter(Value::is_object),
        _ => None,
    }
}

fn string(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::String(text) => {
            if text.starts_with('"') {
                serde_json::from_str::<String>(text).ok()
            } else {
                Some(text.clone())
            }
        }
        _ => None,
    }
}

fn duration(value: Option<&Value>) -> Option<f64> {
    match value? {
        Value::Number(number) => number.as_f64().filter(|number| number.is_finite()),
        Value::String(text) => text.parse::<f64>().ok().filter(|number| number.is_finite()),
        _ => None,
    }
}

fn one_shot(args: &Value) -> Option<f64> {
    let cron = args.get("CronExpression");
    if cron.is_some_and(|value| !value.is_null() && string(Some(value)).as_deref() != Some("")) {
        return None;
    }
    duration(args.get("DurationSeconds"))
}

fn recurring(args: &Value) -> bool {
    args.get("CronExpression")
        .and_then(Value::as_str)
        .is_some_and(|cron| !cron.is_empty())
}

fn content(value: &Value) -> &str {
    value
        .get("content")
        .or_else(|| value.get("text"))
        .or_else(|| value.get("result"))
        .and_then(Value::as_str)
        .unwrap_or("")
}

fn system_headers(message: &str) -> Vec<&str> {
    let mut blocks = message.split("<SYSTEM_MESSAGE>\n");
    let first = blocks.next().unwrap_or("");
    let headers: Vec<_> = blocks
        .map(|block| block.lines().next().map_or("", str::trim))
        .collect();
    if headers.is_empty() {
        vec![first.lines().next().map_or("", str::trim)]
    } else {
        headers
    }
}

fn is_feedback_header(header: &str) -> bool {
    header.starts_with("Stop hook feedback:")
        || header.starts_with("Stop hook blocked termination: Stop hook feedback:")
}

fn is_restart_header(header: &str) -> bool {
    const NOTICE: &str =
        "[Notice] All your background tasks have been stopped due to server restart";
    header.starts_with(NOTICE)
        || (reactive_sender(header) == Some("system")
            && message_content(header).is_some_and(|content| content.starts_with(NOTICE)))
}

fn message_content(header: &str) -> Option<&str> {
    let rest = header.strip_prefix("[Message] ")?;
    rest.strip_prefix("content=")
        .or_else(|| rest.split_once(" content=").map(|(_, content)| content))
}

fn reactive_sender(header: &str) -> Option<&str> {
    if let Some(rest) = header.strip_prefix("sender=") {
        return rest
            .split_whitespace()
            .next()
            .filter(|sender| !sender.is_empty());
    }
    let rest = header.strip_prefix("[Message] ")?;
    let meta = if rest.starts_with("content=") {
        ""
    } else {
        rest.split_once(" content=")
            .map_or(rest, |(before, _)| before)
    };
    meta.split_whitespace().find_map(|token| {
        token
            .strip_prefix("sender=")
            .filter(|sender| !sender.is_empty())
    })
}

fn task_id(text: &str) -> Option<String> {
    text.split_once(TASK_PREFIX)
        .and_then(|(_, tail)| tail.split_whitespace().next())
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
}

fn invalidation(ids: impl IntoIterator<Item = String>, stamp: Option<f64>, offset: u64) -> Entry {
    let mut entry = blank(stamp);
    entry.offset = Some(offset);
    entry.user = true;
    entry.results = Ok(ids.into_iter().map(|id| (Ok(id), false)).collect());
    entry
}

#[allow(clippy::too_many_lines)]
fn decode(text: &str, base_offset: u64) -> Vec<Entry> {
    type PendingCall = (String, Value, Option<f64>, Option<String>, u64);
    let mut entries = Vec::new();
    let mut pending: Vec<PendingCall> = Vec::new();
    let mut live = HashSet::<String>::new();
    let mut offset = base_offset;
    for line in text.split_inclusive('\n') {
        let line_offset = offset;
        offset = offset.saturating_add(u64::try_from(line.len()).unwrap_or(u64::MAX));
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(source) = value.get("source").and_then(Value::as_str) else {
            continue;
        };
        let Some(kind) = value.get("type").and_then(Value::as_str) else {
            continue;
        };
        let time = stamp(&value);
        if source == "MODEL" && kind == "PLANNER_RESPONSE" {
            if !pending.is_empty() {
                for (name, arguments, scheduled, direct, scheduled_offset) in
                    std::mem::take(&mut pending)
                {
                    if name == "schedule" && !recurring(&arguments) {
                        let mut entry = blank(scheduled);
                        entry.offset = Some(scheduled_offset);
                        entry.assistant = true;
                        entry.timers = Ok(vec![Timer {
                            id: Ok(
                                direct.unwrap_or_else(|| format!("unresolved-{}", entries.len()))
                            ),
                            parameters: Ok((false, one_shot(&arguments))),
                        }]);
                        entries.push(entry);
                    }
                }
            }
            if let Some(calls) = value.get("tool_calls").and_then(Value::as_array) {
                for call in calls {
                    let name = call
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    let direct = call
                        .get("taskId")
                        .or_else(|| call.get("id"))
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    pending.push((
                        name,
                        call.get("args").and_then(args).unwrap_or(Value::Null),
                        time,
                        direct,
                        line_offset,
                    ));
                }
            }
            continue;
        }
        if source == "MODEL" && kind == "GENERIC" && !pending.is_empty() {
            let results = value
                .get("tool_results")
                .and_then(Value::as_array)
                .map_or_else(|| vec![&value], |items| items.iter().collect());
            let mut paired = Vec::new();
            let mut cancelled = Vec::new();
            let mut completions = Vec::new();
            let pair_count = pending.len().min(results.len());
            for ((name, arguments, scheduled, direct, scheduled_offset), result) in
                pending.drain(..pair_count).zip(results)
            {
                let message = content(result);
                let id = task_id(message)
                    .or_else(|| {
                        result
                            .get("taskId")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    })
                    .or_else(|| {
                        result
                            .get("TaskId")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                    })
                    .or(direct);
                let success = !message.contains("Encountered error in tool execution:")
                    && result.get("error").is_none_or(Value::is_null);
                if name == "schedule" {
                    let mut entry = blank(scheduled);
                    entry.offset = Some(scheduled_offset);
                    entry.assistant = true;
                    let timer_id = id
                        .clone()
                        .unwrap_or_else(|| format!("unresolved-{}", entries.len() + paired.len()));
                    if !recurring(&arguments) {
                        entry.timers = Ok(vec![Timer {
                            id: Ok(timer_id.clone()),
                            parameters: Ok((false, one_shot(&arguments))),
                        }]);
                        paired.push(entry);
                    }
                    if success && one_shot(&arguments).is_some() && id.is_some() {
                        live.insert(timer_id.clone());
                    }
                    if id.is_some() {
                        completions.push((Ok(timer_id), success));
                    }
                } else if name == "manage_task" {
                    let action = string(arguments.get("Action"));
                    let target = string(arguments.get("TaskId"));
                    if success
                        && action.as_deref() == Some("kill")
                        && message.contains("cancelled.")
                        && let Some(target) = target.filter(|id| live.remove(id))
                    {
                        cancelled.push(target);
                    }
                }
            }
            entries.extend(paired);
            if !completions.is_empty() {
                let mut entry = blank(time);
                entry.offset = Some(line_offset);
                entry.user = true;
                entry.results = Ok(completions);
                entries.push(entry);
            }
            if !cancelled.is_empty() {
                entries.push(invalidation(cancelled, time, line_offset));
            }
            continue;
        }
        if matches!(source, "USER_EXPLICIT" | "USER") && kind == "USER_INPUT" {
            let mut entry = blank(time);
            entry.offset = Some(line_offset);
            entry.user = true;
            entry.real_user = Ok(true);
            entries.push(entry);
        } else if source == "SYSTEM" && kind == "SYSTEM_MESSAGE" {
            for header in system_headers(content(&value)) {
                if is_feedback_header(header) {
                    let mut entry = blank(time);
                    entry.offset = Some(line_offset);
                    entry.feedback = Ok(true);
                    entries.push(entry);
                }
                if is_restart_header(header) {
                    let mut entry = invalidation(live.drain(), time, line_offset);
                    entry.real_user = Ok(true);
                    entries.push(entry);
                } else if let Some(target) = reactive_sender(header) {
                    live.remove(target);
                    let mut entry = invalidation([target.to_owned()], time, line_offset);
                    entry.real_user = Ok(true);
                    entries.push(entry);
                }
            }
        }
    }
    entries
}

fn inspect_letters(cwd: &str, home: &Path) -> Listing {
    let path = loop_home::registry_path(std::env::var_os("ENTER_LOOP_REGISTRY").as_deref(), home);
    let Ok(registry) = loop_home::load_registry(&path) else {
        return Listing::Empty;
    };
    let root = session_core::project_root::project_root(Path::new(cwd), Some(home));
    let rows = registry.rows(home);
    let mut matching = rows
        .iter()
        .filter(|row| session_core::project_root::project_root(&row.launch, Some(home)) == root);
    let Some(row) = matching.next() else {
        return Listing::Empty;
    };
    if matching.next().is_some() {
        return listing_failure("ambiguous project");
    }
    let inbox = row.home.join("mail/inbox");
    let Ok(mut child) = Command::new(entry(home))
        .args(["enter", &row.name, "--", "/bin/sh", "-c", "[ -d \"$1\" ] && [ -r \"$1\" ] && [ -x \"$1\" ] || { printf 'unavailable\\n'; exit; }; for entry in \"$1\"/* \"$1\"/.[!.]* \"$1\"/..?*; do if [ -e \"$entry\" ] || [ -L \"$entry\" ]; then printf '1\\n'; exit; fi; done", "mail-notice"])
        .arg(&inbox).process_group(0).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() else {
            return listing_failure("entry unavailable");
        };
    let start = Instant::now();
    let result = collect(&mut child, start);
    if result.is_err() {
        let _killed = nix::sys::signal::killpg(
            nix::unistd::Pid::from_raw(child.id().cast_signed()),
            nix::sys::signal::Signal::SIGKILL,
        );
        let _reaped = child.wait();
    }
    let Ok(output) = result else {
        return listing_failure("listing timeout or pipe failure");
    };
    if !output.status.success() {
        return listing_failure("entry failed");
    }
    match output.stdout.as_slice() {
        b"1\n" => Listing::Notice,
        b"" => Listing::Empty,
        b"unavailable\n" => listing_failure("mail inbox unavailable"),
        _ => listing_failure("unexpected presence result"),
    }
}

fn entry(home: &Path) -> PathBuf {
    let deployed = home.join(".local/bin/superloop");
    if !matches!(fs::metadata(&deployed), Err(error) if error.kind() == io::ErrorKind::NotFound) {
        return deployed;
    }
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .map(|directory| directory.join("superloop"))
        .find(|path| {
            fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
        .unwrap_or(deployed)
}

fn collect(child: &mut Child, started: Instant) -> Result<Output, String> {
    let mut stdout = child.stdout.take().ok_or("listing stdout unavailable")?;
    let mut stderr = child.stderr.take().ok_or("listing stderr unavailable")?;
    for result in [
        fcntl(&stdout, FcntlArg::F_SETFL(OFlag::O_NONBLOCK)),
        fcntl(&stderr, FcntlArg::F_SETFL(OFlag::O_NONBLOCK)),
    ] {
        result.map_err(|error| error.to_string())?;
    }
    let mut out = Vec::new();
    let mut err = Vec::new();
    let mut out_done = false;
    let mut err_done = false;
    loop {
        if started.elapsed() >= Duration::from_secs(5) {
            return Err("listing timeout".into());
        }
        let previous = out.len() + err.len();
        out_done |= read_chunk(&mut stdout, &mut out)?;
        err_done |= read_chunk(&mut stderr, &mut err)?;
        if out_done
            && err_done
            && let Some(status) = child.try_wait().map_err(|error| error.to_string())?
        {
            return Ok(Output {
                status,
                stdout: out,
                stderr: err,
            });
        }
        if previous == out.len() + err.len() {
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn read_chunk(reader: &mut impl io::Read, bytes: &mut Vec<u8>) -> Result<bool, String> {
    let mut buffer = [0; 8192];
    match reader.read(&mut buffer) {
        Ok(0) => Ok(true),
        Ok(size) => {
            if bytes.len() + size > 8192 {
                return Err("listing output exceeds bound".into());
            }
            bytes.extend_from_slice(&buffer[..size]);
            Ok(false)
        }
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
            ) =>
        {
            Ok(false)
        }
        Err(error) => Err(error.to_string()),
    }
}

fn listing_failure(reason: &str) -> Listing {
    Listing::Failed(format!("LETTERS listing failed reason=\"{reason}\""))
}

#[cfg(test)]
mod tests {
    use super::{decode, duration, one_shot};
    use serde_json::{Value, json};
    use session_core::heartbeat::{self, heartbeat_armed_window};

    /// Decode scalar scheduler values without interpreting nested JSON strings as numbers.
    /// ´claim:superloopantigravityhook:schedule-argument-decoding´
    /// ´test:unit:antigravity-schedule-argument-decoding´
    #[test]
    fn antigravity_schedule_argument_decoding() {
        assert_eq!(duration(Some(&json!(1200))), Some(1200.0));
        assert_eq!(duration(Some(&json!("1200"))), Some(1200.0));
        assert_eq!(duration(Some(&json!("\"1200\""))), None);
        assert_eq!(
            one_shot(&json!({"DurationSeconds":1200,"CronExpression":null})),
            Some(1200.0)
        );
        assert_eq!(
            one_shot(&json!({"DurationSeconds":1200,"CronExpression":""})),
            Some(1200.0)
        );
        assert_eq!(
            one_shot(&json!({"DurationSeconds":1200,"CronExpression":false})),
            None
        );
        assert_eq!(
            one_shot(&json!({"DurationSeconds":1200,"CronExpression":"* * * * *"})),
            None
        );
    }

    /// Positional results preserve task identity and a new planner response flushes unmatched calls.
    /// ´claim:superloopantigravityhook:schedule-argument-decoding´
    /// ´test:unit:antigravity-positional-results-and-pending-flush´
    #[test]
    fn antigravity_positional_results_and_pending_flush() {
        let rows = [
            json!({"source":"USER","type":"USER_INPUT","content":"task"}),
            json!({"source":"MODEL","type":"PLANNER_RESPONSE","tool_calls":[{"name":"schedule","args":{"DurationSeconds":30,"CronExpression":null}},{"name":"schedule","args":{"DurationSeconds":40}}]}),
            json!({"source":"MODEL","type":"GENERIC","tool_results":[{"content":"Tool is running as a background task with task id: first"},{"content":"Tool is running as a background task with task id: second"}]}),
            json!({"source":"MODEL","type":"PLANNER_RESPONSE","tool_calls":[{"name":"schedule","args":{"DurationSeconds":50}}]}),
            json!({"source":"MODEL","type":"PLANNER_RESPONSE","tool_calls":[]}),
        ];
        let text = rows
            .iter()
            .map(serde_json::Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let entries = decode(&text, 70_000);
        let ids = entries
            .iter()
            .flat_map(|entry| entry.timers.as_ref().expect("timers"))
            .map(|timer| timer.id.as_ref().expect("id").as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids[0..2], ["first", "second"]);
        assert_eq!(ids.len(), 3);
        assert!(ids[2].starts_with("unresolved-"));
        assert_eq!(entries[0].offset, Some(70_000));
        assert_eq!(
            entries[1].offset,
            Some(70_000 + u64::try_from(rows[0].to_string().len()).expect("row length") + 1)
        );
        let feedback = decode(
            r#"{"source":"SYSTEM","type":"SYSTEM_MESSAGE","content":"Stop hook feedback: request"}"#,
            80_000,
        );
        assert!(matches!(feedback[0].feedback, Ok(true)));
        assert_eq!(feedback[0].offset, Some(80_000));
    }

    /// Desktop timestamps and explicit user turns preserve separate result and timer identities.
    /// ´claim:superloopantigravityhook:desktop-created-at-explicit-turns´
    /// ´test:unit:antigravity-desktop-created-at-explicit-turns´
    #[test]
    fn antigravity_desktop_created_at_explicit_turns() {
        let rows = [
            json!({"source":"USER_EXPLICIT","type":"USER_INPUT","created_at":"2099-01-01T00:00:00Z","content":"invented task"}),
            json!({"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2099-01-01T00:00:01Z","tool_calls":[{"name":"schedule","args":{"DurationSeconds":1200}},{"name":"schedule","args":{"DurationSeconds":1800}}]}),
            json!({"source":"MODEL","type":"GENERIC","created_at":"2099-01-01T00:00:02Z","content":"Created At: 2099-01-01T01:00:01+01:00\nTool is running as a background task with task id: conv-1/task-2\n"}),
            json!({"source":"MODEL","type":"GENERIC","created_at":"2099-01-01T00:00:03Z","content":"Created At: 2099-01-01T01:00:02+01:00\nTool is running as a background task with task id: conv-1/task-3\n"}),
            json!({"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2099-01-01T00:00:04Z","tool_calls":[{"name":"manage_task","args":{"Action":"kill","TaskId":"conv-1/task-2"}}]}),
            json!({"source":"MODEL","type":"GENERIC","created_at":"2099-01-01T00:00:05Z","content":"Created At: 2099-01-01T01:00:04+01:00\nCompleted At: 2099-01-01T01:00:05+01:00\nTask \"conv-1/task-2\" cancelled."}),
            json!({"source":"SYSTEM","type":"SYSTEM_MESSAGE","created_at":"2099-01-01T00:00:06Z","content":"sender=conv-1/task-3 timer fired"}),
        ];
        let text = rows
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let entries = decode(&text, 70_000);
        assert!(matches!(entries[0].real_user, Ok(true)));
        assert_eq!(
            entries[0].timestamp,
            heartbeat::parse_timestamp("2099-01-01T00:00:00Z")
        );
        let ids = entries
            .iter()
            .flat_map(|entry| entry.timers.as_ref().expect("timers"))
            .map(|timer| timer.id.as_ref().expect("id").as_str())
            .collect::<Vec<_>>();
        assert_eq!(ids, ["conv-1/task-2", "conv-1/task-3"]);
        let now = heartbeat::parse_timestamp("2099-01-01T00:00:07Z").expect("now");
        assert!(matches!(
            heartbeat_armed_window(&entries, now, true),
            Ok(Some(false))
        ));
    }

    /// A killed task leaves another successful one-shot timer armed.
    /// ´claim:superloopantigravityhook:kill-retains-surviving-timer´
    /// ´test:unit:antigravity-kill-retains-surviving-timer´
    #[test]
    fn antigravity_kill_retains_surviving_timer() {
        let transcript = [
            json!({"source":"USER","type":"USER_INPUT","timestamp":"2026-01-01T00:00:00Z","content":"task"}),
            json!({"source":"MODEL","type":"PLANNER_RESPONSE","timestamp":"2026-01-01T00:00:01Z","tool_calls":[{"name":"schedule","args":{"DurationSeconds":1200}}]}),
            json!({"source":"MODEL","type":"GENERIC","timestamp":"2026-01-01T00:00:02Z","content":"Tool is running as a background task with task id: task-A"}),
            json!({"source":"MODEL","type":"PLANNER_RESPONSE","timestamp":"2026-01-01T00:00:03Z","tool_calls":[{"name":"schedule","args":"{\"DurationSeconds\":\"1200\"}"}]}),
            json!({"source":"MODEL","type":"GENERIC","timestamp":"2026-01-01T00:00:04Z","content":"Tool is running as a background task with task id: task-B"}),
            json!({"source":"MODEL","type":"PLANNER_RESPONSE","timestamp":"2026-01-01T00:00:05Z","tool_calls":[{"name":"manage_task","args":{"Action":"\"kill\"","TaskId":"task-A"}}]}),
            json!({"source":"MODEL","type":"GENERIC","timestamp":"2026-01-01T00:00:06Z","content":"cancelled."}),
        ];
        let text = transcript
            .iter()
            .map(serde_json::Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let entries = decode(&text, 0);
        let now = session_core::heartbeat::parse_timestamp("2026-01-01T00:00:10Z").expect("stamp");
        assert!(matches!(
            heartbeat_armed_window(&entries, now, true),
            Ok(Some(true))
        ));
    }

    /// A fired timer and a restart notice remove pending status without erasing its call history.
    /// ´claim:superloopantigravityhook:termination-notices-clear-live-timers´
    /// ´test:unit:antigravity-termination-notices-clear-live-timers´
    #[test]
    fn antigravity_termination_notices_clear_live_timers() {
        let arm = [
            json!({"source":"USER","type":"USER_INPUT","timestamp":"2026-01-01T00:00:00Z","content":"task"}),
            json!({"source":"MODEL","type":"PLANNER_RESPONSE","timestamp":"2026-01-01T00:00:01Z","tool_calls":[{"name":"schedule","args":{"DurationSeconds":1200}}]}),
            json!({"source":"MODEL","type":"GENERIC","timestamp":"2026-01-01T00:00:02Z","content":"Tool is running as a background task with task id: task-A"}),
        ];
        let now = session_core::heartbeat::parse_timestamp("2026-01-01T00:00:10Z").expect("stamp");
        for notice in [
            "sender=task-A timer finished",
            "[Notice] All your background tasks have been stopped due to server restart",
        ] {
            let mut records = arm.to_vec();
            records.push(json!({"source":"SYSTEM","type":"SYSTEM_MESSAGE","timestamp":"2026-01-01T00:00:03Z","content":notice}));
            let text = records
                .iter()
                .map(serde_json::Value::to_string)
                .collect::<Vec<_>>()
                .join("\n");
            assert!(matches!(
                heartbeat_armed_window(&decode(&text, 0), now, true),
                Ok(Some(false))
            ));
        }
    }

    fn wrap_system(body: &str) -> String {
        format!(
            "The following is a <SYSTEM_MESSAGE> not actually sent by the user...\n\n<SYSTEM_MESSAGE>\n{body}\n</SYSTEM_MESSAGE>"
        )
    }

    /// Reactive headers advance turns while nested prose cannot spoof feedback or task completion.
    /// ´claim:superloopantigravityhook:reactive-system-headers´
    /// ´test:unit:antigravity-reactive-system-headers´
    #[test]
    fn antigravity_reactive_system_headers() {
        let rows = [
            json!({"source":"USER_EXPLICIT","type":"USER_INPUT","created_at":"2099-01-01T00:00:00Z"}),
            json!({"source":"MODEL","type":"PLANNER_RESPONSE","created_at":"2099-01-01T00:00:01Z","tool_calls":[{"name":"schedule","args":{"DurationSeconds":1200}}]}),
            json!({"source":"MODEL","type":"GENERIC","created_at":"2099-01-01T00:00:02Z","content":"Tool is running as a background task with task id: conv-9/task-5"}),
            json!({"source":"SYSTEM","type":"SYSTEM_MESSAGE","created_at":"2099-01-01T00:00:03Z","content":wrap_system("Plan mode is off:\n<plan>Stop hook feedback: fake sender=conv-9/task-5</plan>")}),
            json!({"source":"SYSTEM","type":"SYSTEM_MESSAGE","created_at":"2099-01-01T00:00:04Z","content":wrap_system("[plan review] report\n<report>Stop hook feedback: fake sender=conv-9/task-5</report>")}),
            json!({"source":"SYSTEM","type":"SYSTEM_MESSAGE","created_at":"2099-01-01T00:00:05Z","content":wrap_system("[Message] timestamp=2099-01-01T00:00:05Z sender=watcher-1 content=mentions sender=conv-9/task-5")}),
        ];
        let text = rows
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let entries = decode(&text, 0);
        assert_eq!(
            entries
                .iter()
                .filter(|entry| matches!(entry.real_user, Ok(true)))
                .count(),
            2
        );
        assert!(
            entries
                .iter()
                .all(|entry| matches!(entry.feedback, Ok(false)))
        );
        let now = heartbeat::parse_timestamp("2099-01-01T00:00:06Z").expect("now");
        assert!(matches!(
            heartbeat_armed_window(&entries, now, true),
            Ok(Some(true))
        ));
        let fired = json!({"source":"SYSTEM","type":"SYSTEM_MESSAGE","created_at":"2099-01-01T00:00:07Z","content":wrap_system("[Message] timestamp=2099-01-01T00:00:07Z sender=conv-9/task-5 priority=MESSAGE_PRIORITY_HIGH content=done")});
        let with_fire = format!("{text}\n{fired}");
        let fired_entries = decode(&with_fire, 0);
        assert!(matches!(
            fired_entries.last().expect("fired").real_user,
            Ok(true)
        ));
        assert!(matches!(
            heartbeat_armed_window(&fired_entries, now, true),
            Ok(Some(false))
        ));
        let feedback = decode(&json!({"source":"SYSTEM","type":"SYSTEM_MESSAGE","created_at":"2099-01-01T00:00:08Z","content":wrap_system("Stop hook blocked termination: Stop hook feedback: request")}).to_string(), 0);
        assert!(matches!(feedback[0].feedback, Ok(true)));
        assert!(matches!(feedback[0].real_user, Ok(false)));
        let restart = "[Message] timestamp=2099-01-01T00:00:09Z sender=system priority=MESSAGE_PRIORITY_LOW content=[Notice] All your background tasks have been stopped due to server restart";
        let restarted = decode(
            &format!(
                "{text}\n{}",
                json!({"source":"SYSTEM","type":"SYSTEM_MESSAGE","created_at":"2099-01-01T00:00:09Z","content":wrap_system(restart)})
            ),
            0,
        );
        assert!(matches!(
            restarted.last().expect("restart").real_user,
            Ok(true)
        ));
        assert!(matches!(
            heartbeat_armed_window(&restarted, now, true),
            Ok(Some(false))
        ));
        for header in [
            "[Message] timestamp=2099-01-01T00:00:09Z sender=watcher-1 content=[Notice] All your background tasks have been stopped due to server restart",
            "[Message] content=sender=conv-9/task-5",
        ] {
            let records = decode(
                &format!(
                    "{text}\n{}",
                    json!({"source":"SYSTEM","type":"SYSTEM_MESSAGE","created_at":"2099-01-01T00:00:09Z","content":wrap_system(header)})
                ),
                0,
            );
            assert!(matches!(
                heartbeat_armed_window(&records, now, true),
                Ok(Some(true))
            ));
        }
        let coalesced = format!(
            "<SYSTEM_MESSAGE>\nStop hook feedback: request\n</SYSTEM_MESSAGE>\n\n<SYSTEM_MESSAGE>\n{restart}\n</SYSTEM_MESSAGE>"
        );
        let records = decode(
            &format!(
                "{text}\n{}",
                json!({"source":"SYSTEM","type":"SYSTEM_MESSAGE","created_at":"2099-01-01T00:00:09Z","content":coalesced})
            ),
            0,
        );
        assert!(matches!(records[records.len() - 2].feedback, Ok(true)));
        assert!(matches!(
            records.last().expect("coalesced restart").real_user,
            Ok(true)
        ));
        assert!(matches!(
            heartbeat_armed_window(&records, now, true),
            Ok(Some(false))
        ));
    }

    /// Recurring calls and encoded nonnumeric delays cannot establish a pending one-shot wakeup.
    /// ´claim:superloopantigravityhook:only-usable-one-shot-calls-arm´
    /// ´test:unit:antigravity-only-usable-one-shot-calls-arm´
    #[test]
    fn antigravity_only_usable_one_shot_calls_arm() {
        let now = session_core::heartbeat::parse_timestamp("2026-01-01T00:00:10Z").expect("stamp");
        for args in [
            json!({"DurationSeconds":1200,"CronExpression":"* * * * *"}),
            json!({"DurationSeconds":"\"1200\""}),
            json!({"DurationSeconds":"\"oops\""}),
        ] {
            let records = [
                json!({"source":"USER","type":"USER_INPUT","timestamp":"2026-01-01T00:00:00Z","content":"task"}),
                json!({"source":"MODEL","type":"PLANNER_RESPONSE","timestamp":"2026-01-01T00:00:01Z","tool_calls":[{"name":"schedule","args":args}]}),
                json!({"source":"MODEL","type":"GENERIC","timestamp":"2026-01-01T00:00:02Z","content":"Tool is running as a background task with task id: task-A"}),
            ];
            let text = records
                .iter()
                .map(serde_json::Value::to_string)
                .collect::<Vec<_>>()
                .join("\n");
            assert!(matches!(
                heartbeat_armed_window(&decode(&text, 0), now, true),
                Ok(Some(false))
            ));
        }
    }
}
