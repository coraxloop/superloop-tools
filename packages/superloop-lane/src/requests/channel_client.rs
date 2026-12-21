use std::io::{Read as _, Write as _};
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::error::LaneError;

use request_core::OWNER_INPUT_CAP as CAP;

// This stops an owner read that never returns; it is not a limit on an ordinary
// field-sized read. Commit calls have different, potentially published effects.
const OWNER_READ_DEADLINE: Duration = Duration::from_secs(120);
const READER_STOP_GRACE: Duration = Duration::from_secs(5);

#[cfg(test)]
thread_local! { static READ_DEADLINE_OVERRIDE: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) }; }
#[cfg(test)]
thread_local! { static CALL_PHASES: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) }; }

#[cfg(test)]
pub(super) fn start_call_count() {
    CALL_PHASES.with(|phases| phases.replace(Some(Vec::new())));
}

#[cfg(test)]
pub(super) fn take_call_phases() -> Vec<String> {
    CALL_PHASES.with(|phases| phases.borrow_mut().take().unwrap_or_default())
}

#[cfg(test)]
fn record_call_phase(phase: &str) {
    CALL_PHASES.with(|phases| {
        if let Some(phases) = phases.borrow_mut().as_mut() {
            phases.push(phase.to_owned());
        }
    });
}

#[cfg(not(test))]
const fn read_deadline() -> Duration {
    OWNER_READ_DEADLINE
}

#[cfg(test)]
fn read_deadline() -> Duration {
    if let Some(value) = READ_DEADLINE_OVERRIDE.with(std::cell::Cell::get) {
        return value;
    }
    OWNER_READ_DEADLINE
}

fn failure(detail: impl Into<String>) -> LaneError {
    LaneError::input("requests-helper-refusal", detail)
}

fn helper_failure(diagnostic: &[u8]) -> LaneError {
    let parsed = serde_json::from_slice::<Value>(diagnostic).ok();
    let class = parsed.as_ref().and_then(|value| value["class"].as_str());
    let detail = parsed
        .as_ref()
        .and_then(|value| value["detail"].as_str())
        .map_or_else(
            || String::from_utf8_lossy(diagnostic).into_owned(),
            str::to_owned,
        );
    match class {
        Some("requests-conflict") => LaneError::input("requests-conflict", detail),
        Some("requests-commit-uncertain") => {
            LaneError::operation("requests-commit-uncertain", detail)
        }
        _ => failure(detail),
    }
}

#[derive(Clone)]
pub(super) struct Client {
    pub(super) helper: PathBuf,
    pub(super) registry: PathBuf,
}

impl Client {
    pub(super) fn configured() -> Result<Self, LaneError> {
        #[cfg(test)]
        if let Some(client) = TEST_CLIENT.with(|value| value.borrow().clone()) {
            return Ok(client);
        }
        let helper = std::env::var_os("SUPERLOOP_LANE_REQUESTS_HELPER")
            .map(PathBuf::from)
            .or_else(|| option_env!("SUPERLOOP_LANE_REQUESTS_HELPER").map(PathBuf::from))
            .ok_or_else(|| failure("SUPERLOOP_LANE_REQUESTS_HELPER is unset"))?;
        let registry = std::env::var_os("PERMISSION_TRIAGE_LOOP_REGISTRY")
            .map(PathBuf::from)
            .ok_or_else(|| failure("PERMISSION_TRIAGE_LOOP_REGISTRY is unset"))?;
        Self::paths(helper, registry)
    }

    pub(super) fn for_registry(registry: &std::path::Path) -> Result<Self, LaneError> {
        #[cfg(test)]
        let helper = super::store::test_helper::binary().to_path_buf();
        #[cfg(not(test))]
        let helper = std::env::var_os("SUPERLOOP_LANE_REQUESTS_HELPER")
            .map(PathBuf::from)
            .or_else(|| option_env!("SUPERLOOP_LANE_REQUESTS_HELPER").map(PathBuf::from))
            .ok_or_else(|| failure("SUPERLOOP_LANE_REQUESTS_HELPER is unset"))?;
        Self::paths(helper, registry.to_path_buf())
    }

    fn paths(helper: PathBuf, registry: PathBuf) -> Result<Self, LaneError> {
        if !helper.is_absolute() || !registry.is_absolute() {
            return Err(failure("helper and registry paths must be absolute"));
        }
        Ok(Self { helper, registry })
    }

    pub(super) fn decode(value: &Value, loop_name: &str) -> Result<Self, LaneError> {
        if value.as_object().is_none_or(|object| object.len() != 4)
            || value["schema"] != 1
            || value["loop"] != loop_name
        {
            return Err(failure("channel binding fields differ"));
        }
        Self::paths(
            PathBuf::from(
                value["helper"]
                    .as_str()
                    .ok_or_else(|| failure("helper path absent"))?,
            ),
            PathBuf::from(
                value["registry"]
                    .as_str()
                    .ok_or_else(|| failure("registry path absent"))?,
            ),
        )
    }

    pub(super) fn value(&self, loop_name: &str) -> Value {
        json!({"schema":1,"loop":loop_name,"helper":self.helper,"registry":self.registry})
    }

    pub(super) fn call(
        &self,
        phase: &str,
        action: &str,
        loop_name: &str,
        input: Option<&Value>,
    ) -> Result<Value, LaneError> {
        let bytes = input
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|error| failure(error.to_string()))?
            .unwrap_or_default();
        self.call_bytes(phase, action, loop_name, bytes)
    }

    pub(super) fn call_bytes(
        &self,
        phase: &str,
        action: &str,
        loop_name: &str,
        bytes: Vec<u8>,
    ) -> Result<Value, LaneError> {
        let _observation = super::store::hold::phase(match phase {
            "--owner-rows"
            | "--owner-pending"
            | "--owner-door-rows"
            | "--owner-rewrite-rows"
            | "--owner-run-rows"
            | "--owner-query" => super::store::hold::Phase::HelperRead,
            "--owner-scoped-preview" | "--owner-bulk-preview" => {
                super::store::hold::Phase::HelperPreview
            }
            "--owner-scoped-commit" | "--owner-bulk-commit" => {
                super::store::hold::Phase::HelperCommit
            }
            _ => super::store::hold::Phase::HelperOther,
        });
        let mut command = Command::new(&self.helper);
        command.arg(phase);
        if !matches!(
            phase,
            "--owner-rows"
                | "--owner-pending"
                | "--owner-door-rows"
                | "--owner-rewrite-rows"
                | "--owner-run-rows"
        ) {
            command.arg(action);
        }
        if phase != "--registry-validate" {
            command.args(["--loop", loop_name]);
        }
        command
            .env("PERMISSION_TRIAGE_LOOP_REGISTRY", &self.registry)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if bytes.len() as u64 > CAP {
            return Err(failure(format!(
                "owner input bytes={} exceeds cap={CAP}",
                bytes.len()
            )));
        }
        #[cfg(test)]
        record_call_phase(phase);
        if matches!(
            phase,
            "--owner-rows"
                | "--owner-pending"
                | "--owner-door-rows"
                | "--owner-query"
                | "--owner-rewrite-rows"
                | "--owner-run-rows"
        ) {
            return bounded_owner_read(command, bytes);
        }
        let mut child = command
            .spawn()
            .map_err(|error| failure(format!("{}: {error}", self.helper.display())))?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| failure("helper stdin absent"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| failure("helper stderr absent"))?;
        let writer = std::thread::spawn(move || stdin.write_all(&bytes));
        let errors = std::thread::spawn(move || {
            let mut bytes = Vec::new();
            stderr.take(65_537).read_to_end(&mut bytes).map(|_| bytes)
        });
        let mut output = Vec::new();
        let read = child
            .stdout
            .take()
            .ok_or_else(|| failure("helper stdout absent"))?
            .take(CAP + 1)
            .read_to_end(&mut output);
        if read.is_err() || output.len() as u64 > CAP {
            let _killed = child.kill();
        }
        let status = child.wait().map_err(|error| failure(error.to_string()));
        let written = writer
            .join()
            .map_err(|_| failure("helper input thread failed"))?;
        let diagnostic = errors
            .join()
            .map_err(|_| failure("helper error thread failed"))?
            .map_err(|error| failure(error.to_string()))?;
        super::store::hold::read_bytes(output.len());
        super::store::hold::read_bytes(diagnostic.len());
        read.map_err(|error| failure(error.to_string()))?;
        if !status?.success() {
            return Err(helper_failure(&diagnostic));
        }
        written.map_err(|error| failure(error.to_string()))?;
        if output.len() as u64 > CAP || diagnostic.len() > 65_536 {
            return Err(failure("helper output exceeds cap"));
        }
        serde_json::from_slice(&output)
            .map_err(|error| failure(format!("invalid helper reply: {error}")))
    }
}

fn stop_owner_read(child: &mut std::process::Child) {
    // The helper has its own process group, so descendants retaining an output
    // pipe are stopped along with it.
    if let Ok(pid) = i32::try_from(child.id()) {
        let _ignored = nix::sys::signal::killpg(
            nix::unistd::Pid::from_raw(pid),
            nix::sys::signal::Signal::SIGKILL,
        );
    }
    let _ignored = child.kill();
    let _reaped = child.wait();
}

fn finish_reader(
    reader: std::thread::JoinHandle<std::io::Result<Vec<u8>>>,
) -> Result<Vec<u8>, LaneError> {
    let deadline = Instant::now() + READER_STOP_GRACE;
    while !reader.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(20));
    }
    if !reader.is_finished() {
        return Err(failure(
            "owner read output worker did not end after helper stop",
        ));
    }
    reader
        .join()
        .map_err(|_| failure("owner read output worker panicked"))?
        .map_err(|error| failure(error.to_string()))
}

fn bounded_owner_read(mut command: Command, bytes: Vec<u8>) -> Result<Value, LaneError> {
    command
        .stdin(if bytes.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .process_group(0);
    let deadline = Instant::now() + read_deadline();
    let mut child = command.spawn().map_err(|error| {
        if error.raw_os_error() == Some(nix::libc::ETXTBSY) {
            failure("owner read helper executable is busy; inspect its installation")
        } else {
            failure(format!("owner read: {error}"))
        }
    })?;
    let input = child
        .stdin
        .take()
        .map(|mut stdin| std::thread::spawn(move || stdin.write_all(&bytes)));
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| failure("helper stdout absent"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| failure("helper stderr absent"))?;
    let output = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stdout.take(CAP + 1).read_to_end(&mut bytes).map(|_| bytes)
    });
    let diagnostic = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        stderr.take(65_537).read_to_end(&mut bytes).map(|_| bytes)
    });
    let mut status = None;
    let mut timed_out = false;
    loop {
        if Instant::now() >= deadline {
            timed_out = true;
            stop_owner_read(&mut child);
            break;
        }
        if status.is_none() {
            match child.try_wait() {
                Ok(result) => status = result,
                Err(error) => {
                    stop_owner_read(&mut child);
                    if let Some(input) = input {
                        let _input = input.join();
                    }
                    let _output = finish_reader(output);
                    let _diagnostic = finish_reader(diagnostic);
                    return Err(failure(format!("owner read wait: {error}")));
                }
            }
        }
        if status.is_some() && output.is_finished() && diagnostic.is_finished() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let written = input.map(std::thread::JoinHandle::join);
    let output = finish_reader(output)?;
    let diagnostic = finish_reader(diagnostic)?;
    super::store::hold::read_bytes(output.len());
    super::store::hold::read_bytes(diagnostic.len());
    if timed_out {
        return Err(failure(format!(
            "owner read did not complete within {} seconds; helper stopped; inspect the helper and request store size",
            OWNER_READ_DEADLINE.as_secs()
        )));
    }
    if !status.is_some_and(|value| value.success()) {
        return Err(failure(String::from_utf8_lossy(&diagnostic).into_owned()));
    }
    if let Some(written) = written {
        written
            .map_err(|_| failure("owner read input worker panicked"))?
            .map_err(|error| failure(format!("owner read input: {error}")))?;
    }
    if output.len() as u64 > CAP || diagnostic.len() > 65_536 {
        return Err(failure("helper output exceeds cap"));
    }
    serde_json::from_slice(&output)
        .map_err(|error| failure(format!("invalid helper reply: {error}")))
}

#[cfg(test)]
thread_local! { static TEST_CLIENT: std::cell::RefCell<Option<Client>> = const { std::cell::RefCell::new(None) }; }

#[cfg(test)]
pub(super) fn with_test_client<T>(
    helper: &std::path::Path,
    registry: &std::path::Path,
    call: impl FnOnce() -> T,
) -> T {
    struct Restore(Option<Client>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_CLIENT.with(|value| *value.borrow_mut() = self.0.take());
        }
    }
    let previous = TEST_CLIENT.with(|value| {
        value.replace(Some(Client {
            helper: helper.to_path_buf(),
            registry: registry.to_path_buf(),
        }))
    });
    let _restore = Restore(previous);
    call()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// ´test:unit:scoped-helper-preserves-conflict-and-uncertain-commit-classes´
    #[test]
    fn scoped_helper_preserves_conflict_and_uncertain_commit_classes() {
        let conflict = helper_failure(br#"{"class":"requests-conflict","detail":"changed row"}"#);
        assert_eq!(conflict.kind, "requests-conflict");
        let uncertain =
            helper_failure(br#"{"class":"requests-commit-uncertain","detail":"sync failed"}"#);
        assert_eq!(uncertain.kind, "requests-commit-uncertain");
        assert_eq!(uncertain.status, 1);
    }

    /// ´test:unit:owner-read-deadline-stops-helper-and-output-worker´
    #[test]
    fn owner_read_deadline_stops_helper_and_output_worker() {
        let temp = tempfile::tempdir().expect("fixture directory");
        let helper = temp.path().join("helper");
        let pid = temp.path().join("pid");
        crate::fixture_exec::write_executable(
            &helper,
            format!(
                "#!/bin/sh\nif [ \"$1\" = \"--fixture-ready\" ]; then exit 0; fi\nprintf '%s' \"$$\" > '{}'\nsleep 30 & wait\n",
                pid.display()
            )
            .as_bytes(),
        )
        .expect("fixture helper");
        let mut probe = Command::new(&helper);
        probe.arg("--fixture-ready");
        assert!(
            crate::fixture_exec::spawn_with_retry(&mut probe, Duration::from_secs(2), || {
                std::thread::sleep(Duration::from_millis(20));
            })
            .expect("fixture helper ready")
            .wait()
            .expect("fixture probe")
            .success()
        );
        let client = Client::paths(helper, temp.path().join("registry")).expect("client");
        for phase in ["--owner-pending", "--owner-run-rows"] {
            READ_DEADLINE_OVERRIDE.with(|value| value.set(Some(Duration::from_secs(2))));
            let result = client.call(phase, "", "alpha", None);
            READ_DEADLINE_OVERRIDE.with(|value| value.set(None));
            let error = result.expect_err("stalled owner read must end");
            assert_eq!(error.kind, "requests-helper-refusal", "{phase}");
            assert!(
                error.detail.contains("owner read did not complete"),
                "{phase}: {}",
                error.detail
            );
            let number = fs::read_to_string(&pid)
                .expect("helper recorded pid")
                .parse::<i32>()
                .expect("numeric pid");
            assert_eq!(
                nix::sys::signal::kill(nix::unistd::Pid::from_raw(number), None),
                Err(nix::errno::Errno::ESRCH),
                "{phase}: timed-out helper is reaped"
            );
        }
    }

    /// ´test:unit:owner-read-busy-helper-refuses-without-a-production-retry´
    #[test]
    fn owner_read_busy_helper_refuses_without_a_production_retry() {
        let temp = tempfile::tempdir().expect("fixture directory");
        let helper = temp.path().join("helper");
        crate::fixture_exec::write_executable(&helper, b"#!/bin/sh\nprintf '{}'\n")
            .expect("fixture helper");
        let _writer = fs::OpenOptions::new()
            .write(true)
            .open(&helper)
            .expect("hold helper open for writing");
        let client = Client::paths(helper, temp.path().join("registry")).expect("client");
        READ_DEADLINE_OVERRIDE.with(|value| value.set(Some(Duration::from_secs(2))));
        let result = client.call("--owner-pending", "", "alpha", None);
        READ_DEADLINE_OVERRIDE.with(|value| value.set(None));
        let error = result.expect_err("busy helper refuses");
        assert_eq!(error.kind, "requests-helper-refusal");
        assert!(
            error.detail.contains("helper executable is busy"),
            "{error:?}"
        );
    }
}
