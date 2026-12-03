//! Exact-path transport to the calling loop's private request journal.

use crate::GatewayError;
use request_core::Request;
use serde_json::{Value, json};
use std::io::{Read as _, Write as _};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use request_core::OWNER_INPUT_CAP as CAP;
fn failure(detail: impl Into<String>) -> GatewayError {
    GatewayError::RequestChannel(detail.into())
}

fn is_commit_conflict(error: &GatewayError) -> bool {
    let GatewayError::RequestChannel(detail) = error else {
        return false;
    };
    let Ok(value) = serde_json::from_str::<Value>(detail) else {
        return false;
    };
    matches!(
        value["class"].as_str(),
        Some("requests-conflict" | "requests-commit-uncertain")
    )
}

/// An explicit executable and registry binding, never an estate-wide journal.
#[derive(Clone, Debug)]
pub struct RequestChannel {
    helper: PathBuf,
    registry: PathBuf,
    loop_name: String,
}

impl RequestChannel {
    /// Bind the helper and registry by absolute path.
    ///
    /// # Errors
    /// Refuses a relative path or an empty loop name before executing anything.
    pub fn new(
        helper: PathBuf,
        registry: PathBuf,
        loop_name: String,
    ) -> Result<Self, GatewayError> {
        if !helper.is_absolute() || !registry.is_absolute() || loop_name.is_empty() {
            return Err(failure(
                "absolute helper, absolute registry and loop name required",
            ));
        }
        Ok(Self {
            helper,
            registry,
            loop_name,
        })
    }

    pub(crate) fn configured() -> Result<Self, GatewayError> {
        let helper = std::env::var_os("SUPERLOOP_GATEWAY_REQUESTS_HELPER")
            .or_else(|| option_env!("SUPERLOOP_GATEWAY_REQUESTS_HELPER").map(Into::into))
            .ok_or_else(|| failure("SUPERLOOP_GATEWAY_REQUESTS_HELPER is unset"))?;
        let registry = std::env::var_os("PERMISSION_TRIAGE_LOOP_REGISTRY")
            .ok_or_else(|| failure("PERMISSION_TRIAGE_LOOP_REGISTRY is unset"))?;
        let loop_name = std::env::var("SUPERLOOP_GATEWAY_LOOP")
            .map_err(|_| failure("SUPERLOOP_GATEWAY_LOOP is unset"))?;
        Self::new(helper.into(), registry.into(), loop_name)
    }

    pub(crate) fn loop_name(&self) -> &str {
        &self.loop_name
    }

    pub(crate) fn gateway_rows(
        &self,
        gateway_id: &str,
        pending_only: bool,
    ) -> Result<Vec<Request>, GatewayError> {
        let reply = self.call(
            if pending_only {
                "--owner-gateway-pending"
            } else {
                "--owner-gateway-rows"
            },
            "",
            &self.loop_name,
            Some(&json!({"schema":1,"gateway_id":gateway_id})),
        )?;
        serde_json::from_value(reply["rows"].clone())
            .map_err(|error| failure(format!("gateway rows: {error}")))
    }

    pub(crate) fn change(
        &self,
        action: &str,
        records: &[Request],
        document: Option<Value>,
    ) -> Result<Value, GatewayError> {
        let document = document.unwrap_or(Value::Null);
        let ids = if action == "file" {
            records.iter().map(|row| row.id.clone()).collect::<Vec<_>>()
        } else {
            vec![
                document["id"]
                    .as_str()
                    .ok_or_else(|| failure("gateway change identity absent"))?
                    .to_owned(),
            ]
        };
        let preimages = ids
            .iter()
            .map(|id| json!({"id":id,"token":null}))
            .collect::<Vec<_>>();
        let mut input = json!({"schema":1,"scope":{"kinds":["gateway-proposal"],"operations":[action]},
            "preimages":preimages,"records":records,"document":document,"id":null,
            "pending":false,"now_ns":request_core::now_ns().map_err(|error| failure(error.to_string()))?,
            "publication":null});
        let preview = self.call(
            "--owner-scoped-preview",
            action,
            &self.loop_name,
            Some(&input),
        )?;
        input["preimages"] = preview["before_tokens"].clone();
        match self.call(
            "--owner-scoped-commit",
            action,
            &self.loop_name,
            Some(&input),
        ) {
            Ok(reply) => Ok(reply),
            Err(error) if is_commit_conflict(&error) => {
                let observed = self.call(
                    "--owner-rows",
                    "",
                    &self.loop_name,
                    Some(&json!({"schema":1,"ids":ids})),
                );
                let Ok(observed) = observed else {
                    return Err(error);
                };
                let row = &observed["rows"][0]["record"];
                let applied = match action {
                    "file" => records.first().is_some_and(|record| {
                        serde_json::to_value(record).is_ok_and(|value| row == &value)
                    }),
                    "claim" => row["service_claim"] == input["document"]["claim"],
                    "complete" => {
                        row["service_claim"] == input["document"]["claim"]
                            && row["service_result"] == input["document"]["result"]
                    }
                    "withdraw" => row["waiter_gone"] == true,
                    _ => false,
                };
                if applied {
                    return Ok(json!({"schema":1,"rows":observed["rows"],"result":null}));
                }
                Err(error)
            }
            Err(error) => Err(error),
        }
    }
    pub(super) fn call(
        &self,
        phase: &str,
        action: &str,
        loop_name: &str,
        input: Option<&Value>,
    ) -> Result<Value, GatewayError> {
        let mut command = Command::new(&self.helper);
        command.arg(phase);
        if matches!(phase, "--owner-scoped-preview" | "--owner-scoped-commit") {
            command.arg(action);
        }
        command
            .args(["--loop", loop_name])
            .env("PERMISSION_TRIAGE_LOOP_REGISTRY", &self.registry)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let bytes = input
            .map(serde_json::to_vec)
            .transpose()
            .map_err(|error| failure(error.to_string()))?
            .unwrap_or_default();
        if bytes.len() as u64 > CAP {
            return Err(failure(format!(
                "owner input bytes={} exceeds cap={CAP}",
                bytes.len()
            )));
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
        read.map_err(|error| failure(error.to_string()))?;
        if !status?.success() {
            return Err(failure(String::from_utf8_lossy(&diagnostic).into_owned()));
        }
        written.map_err(|error| failure(error.to_string()))?;
        if output.len() as u64 > CAP || diagnostic.len() > 65_536 {
            return Err(failure("helper output exceeds cap"));
        }
        serde_json::from_slice(&output)
            .map_err(|error| failure(format!("invalid helper reply: {error}")))
    }
}
