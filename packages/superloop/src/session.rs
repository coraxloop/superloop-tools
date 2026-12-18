use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use session_core::Harness;
use session_core::heartbeat::{
    self, Entry, FailureClass, Observations, StopFields, StopInput, Timer,
};
use session_core::letters::Listing;

pub fn dispatch(args: &[OsString]) -> Option<u8> {
    let subject = args.first()?.to_str()?;
    if !matches!(subject, "heartbeat" | "orchestrator") {
        return None;
    }
    let result = run(subject, &args[1..]);
    Some(match result {
        Ok(bytes) => u8::from(std::io::stdout().lock().write_all(&bytes).is_err()),
        Err(reason) => {
            let _written = writeln!(std::io::stderr().lock(), "superloop {subject}: {reason}");
            2
        }
    })
}

fn run(subject: &str, args: &[OsString]) -> Result<Vec<u8>, String> {
    if args.first().and_then(|a| a.to_str()) == Some("decide") {
        let [_, file] = args else {
            return Err("decide requires one neutral observation file".into());
        };
        return if subject == "heartbeat" {
            heartbeat_decision(Path::new(file))
        } else {
            orchestrator_decision(Path::new(file))
        };
    }
    let mut action = None;
    let mut global = false;
    let mut all = false;
    let mut explicit = None;
    let mut tail = args.iter();
    while let Some(word) = tail.next() {
        match word.to_str() {
            Some(value @ ("on" | "off" | "status")) if action.is_none() => action = Some(value),
            Some("--global") if subject == "orchestrator" && !global => global = true,
            Some("--all") if !all => all = true,
            Some("--harness") if explicit.is_none() => {
                explicit = Some(match tail.next().and_then(|value| value.to_str()) {
                    Some("auto") => None,
                    Some("claude") => Some(Harness::Claude),
                    Some("antigravity") => Some(Harness::Antigravity),
                    _ => return Err("--harness requires auto, claude or antigravity".into()),
                });
            }
            _ => return Err("expected on|off|status [--harness auto|claude|antigravity] [--global] [--all] or decide FILE".into()),
        }
    }
    let action = action.unwrap_or("status");
    if all && (action != "status" || explicit.is_some()) {
        return Err("--all requires status without --harness".into());
    }
    let selected = if all {
        None
    } else {
        explicit.flatten().or_else(|| detected_harness(subject))
    };
    if selected.is_none() && action != "status" {
        return Err("ambiguous harness; pass --harness claude or --harness antigravity".into());
    }
    let harnesses: Vec<_> = selected.map_or_else(
        || vec![Harness::Claude, Harness::Antigravity],
        |one| vec![one],
    );
    let mut output = Vec::new();
    for (index, harness) in harnesses.into_iter().enumerate() {
        if index != 0 && subject == "orchestrator" {
            output.push(b'\n');
        }
        let result = run_toggle(subject, action, global, harness)?;
        output.extend(result);
    }
    Ok(output)
}

fn detected_harness(subject: &str) -> Option<Harness> {
    let antigravity = ["ANTIGRAVITY_AGENT", "ANTIGRAVITY_LS_VERSION"]
        .into_iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
    let claude = std::env::var_os("CLAUDECODE").is_some_and(|value| !value.is_empty());
    match (antigravity, claude) {
        (true, false) => Some(Harness::Antigravity),
        (false, true) => Some(Harness::Claude),
        (false, false)
            if subject == "orchestrator"
                && std::env::var_os("ORCHESTRATOR_STATE_DIR")
                    .is_some_and(|value| !value.is_empty()) =>
        {
            Some(Harness::Claude)
        }
        _ => None,
    }
}

fn run_toggle(
    subject: &str,
    action: &str,
    global: bool,
    harness: Harness,
) -> Result<Vec<u8>, String> {
    let result = if subject == "heartbeat" {
        use session_core::heartbeat_toggle::{ToggleCommand, execute};
        let command = match action {
            "on" => ToggleCommand::On,
            "off" => ToggleCommand::Off,
            "status" => ToggleCommand::Status,
            _ => return Err("expected on|off|status or decide FILE".into()),
        };
        execute(command, &state_dir(harness)?, harness)
    } else {
        use session_core::orchestrator_toggle::{ToggleCommand, execute};
        let command = match action {
            "on" => ToggleCommand::On,
            "off" => ToggleCommand::Off,
            "status" => ToggleCommand::Status,
            _ => return Err("expected on|off|status [--global] or decide FILE".into()),
        };
        execute(command, global, harness, &orchestrator_state_dir(harness)?)
    };
    result.map_err(|_| "cannot access the selected session state".into())
}

fn state_dir(harness: Harness) -> Result<PathBuf, String> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(|home| harness.state_dir(Path::new(&home)))
        .ok_or_else(|| "HOME is required".into())
}

fn orchestrator_state_dir(harness: Harness) -> Result<PathBuf, String> {
    if harness == Harness::Claude
        && let Some(path) =
            std::env::var_os("ORCHESTRATOR_STATE_DIR").filter(|value| !value.is_empty())
    {
        let selected = PathBuf::from(path);
        if let Some(rest) = selected.to_str().and_then(|text| text.strip_prefix("~/"))
            && let Some(home) = std::env::var_os("HOME")
        {
            return Ok(PathBuf::from(home).join(rest));
        }
        return Ok(selected);
    }
    state_dir(harness)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HeartbeatInput {
    schema: u64,
    cwd: String,
    session: String,
    observations: PathBuf,
    retry: bool,
    letters: Letters,
}

#[derive(Clone, Deserialize)]
#[serde(
    tag = "kind",
    content = "text",
    rename_all = "snake_case",
    deny_unknown_fields
)]
enum Letters {
    Empty,
    Notice,
    Failed(String),
}

impl Letters {
    fn listing(&self) -> Listing {
        match self {
            Self::Empty => Listing::Empty,
            Self::Notice => Listing::Notice,
            Self::Failed(text) => Listing::Failed(text.clone()),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Observation {
    sidechain: bool,
    timestamp: Option<f64>,
    role: Role,
    real_user: bool,
    feedback: bool,
    results: Vec<(String, bool)>,
    timers: Vec<(String, bool, Option<f64>)>,
}

struct NeutralObservations(Letters);

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Role {
    User,
    Assistant,
    Other,
}

impl Observations for NeutralObservations {
    fn load(&self, path: &Path, _now: f64) -> Result<Vec<Entry>, FailureClass> {
        let bytes = std::fs::read_to_string(path).map_err(|_| FailureClass::TranscriptRead)?;
        bytes
            .lines()
            .filter(|line| !line.is_empty())
            .map(|line| {
                let item: Observation =
                    serde_json::from_str(line).map_err(|_| FailureClass::TranscriptStructure)?;
                Ok(Entry {
                    offset: None,
                    sidechain: item.sidechain,
                    timestamp: item.timestamp,
                    user: matches!(item.role, Role::User),
                    assistant: matches!(item.role, Role::Assistant),
                    real_user: Ok(item.real_user),
                    feedback: Ok(item.feedback),
                    results: Ok(item
                        .results
                        .into_iter()
                        .map(|(id, success)| (Ok(id), success))
                        .collect()),
                    timers: Ok(item
                        .timers
                        .into_iter()
                        .map(|(id, stop, delay)| Timer {
                            id: Ok(id),
                            parameters: Ok((stop, delay)),
                        })
                        .collect()),
                })
            })
            .collect()
    }

    fn letters(&self, _cwd: &str, _home: &Path) -> Listing {
        self.0.listing()
    }
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("observation file: {e}"))?;
    serde_json::from_slice(&bytes).map_err(|e| format!("neutral observation record: {e}"))
}

fn heartbeat_decision(path: &Path) -> Result<Vec<u8>, String> {
    let input: HeartbeatInput = read(path)?;
    if input.schema != 1 || input.session.is_empty() {
        return Err("schema must be 1 and session must be nonempty".into());
    }
    let observations = NeutralObservations(input.letters);
    let input = StopInput {
        cwd: Some(input.cwd),
        fields: Ok(StopFields {
            transcript_path: input.observations,
            session: Some(input.session),
            retry: input.retry,
        }),
    };
    let result = heartbeat::run(
        &input,
        &state_dir(Harness::Claude)?,
        heartbeat::Timing::system(),
        &observations,
        observations.0.listing(),
    );
    serde_json::to_vec(&serde_json::json!({"schema":1,"terminal":format!("{:?}", result.state),"path":result.path.iter().map(|state| format!("{state:?}")).collect::<Vec<_>>(),"retry_count":result.retry_count,"feedback":result.feedback})).map_err(|e| e.to_string())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionInput {
    schema: u64,
    kind: String,
    class: String,
    session: String,
    cwd: String,
    source: String,
    prompt: Option<String>,
    witnessed_digests: Option<String>,
}

fn orchestrator_decision(path: &Path) -> Result<Vec<u8>, String> {
    use session_core::orchestrator::{self, EventClass, SessionKind};
    let input: SessionInput = read(path)?;
    if input.schema != 1 || input.session.is_empty() {
        return Err("schema must be 1 and session must be nonempty".into());
    }
    let kind = match input.kind.as_str() {
        "start" => SessionKind::Start,
        "prompt" => SessionKind::Prompt,
        _ => return Err("kind must be start or prompt".into()),
    };
    let event_class = match input.class.as_str() {
        "fresh" => EventClass::Fresh,
        "resumed" => EventClass::Resumed,
        "tracked" => EventClass::Tracked,
        _ => return Err("class must be fresh, resumed or tracked".into()),
    };
    let input = orchestrator::SessionInput {
        kind,
        event_class,
        event: input.kind,
        session_id: input.session,
        cwd: input.cwd,
        source: input.source,
        prompt_id: input.prompt,
        transcript_path: input.witnessed_digests,
        refused_audience: false,
    };
    let injection = orchestrator::run(&input, witnessed_digest);
    serde_json::to_vec(&serde_json::json!({"schema":1,"injection":injection}))
        .map_err(|e| e.to_string())
}

fn witnessed_digest(path: &str, digest: &str) -> bool {
    read::<Vec<String>>(Path::new(path))
        .is_ok_and(|digests| digests.iter().any(|entry| entry == digest))
}
