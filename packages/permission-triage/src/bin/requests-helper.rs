use std::io::{self, Read as _, Write as _};
use std::path::Path;
use std::process::ExitCode;

use permission_triage::{CallerRole, Journal};
use request_core::Error;
use serde_json::{Value, json};

use request_core::OWNER_INPUT_CAP as CAP;

fn failure(error: impl std::fmt::Display) -> Error {
    Error::new("requests-helper", error.to_string())
}

fn read(mut input: impl io::Read) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    input
        .by_ref()
        .take(CAP + 1)
        .read_to_end(&mut bytes)
        .map_err(failure)?;
    if bytes.len() as u64 > CAP {
        return Err(failure(format!(
            "input bytes={} exceeds cap={CAP}",
            bytes.len()
        )));
    }
    Ok(bytes)
}

fn execute(arguments: &[String]) -> Result<Value, Error> {
    if let [flag, mode] = arguments
        && flag == "--registry-validate"
    {
        return registry_snapshot(mode, &read(io::stdin().lock())?);
    }
    if let [flag, action] = arguments
        && flag == "--snapshot"
    {
        return permission_triage::requests::snapshot(action, &read(io::stdin().lock())?);
    }
    if arguments
        .first()
        .is_some_and(|flag| flag.starts_with("--owner-"))
    {
        return owner(arguments);
    }
    let [action, flag, loop_name, rest @ ..] = arguments else {
        return Err(failure("expected COMMAND --loop NAME"));
    };
    if flag != "--loop" {
        return Err(failure("expected --loop NAME"));
    }
    let (id, pending) = match (action.as_str(), rest) {
        ("status" | "list" | "triage" | "adjudicate", []) => (None, false),
        ("status" | "list", [flag]) if flag == "--pending" => (None, true),
        ("review", [id]) => (Some(id.as_str()), false),
        _ => {
            return Err(failure(
                "status|list [--pending], triage, review ID, adjudicate",
            ));
        }
    };
    let reading = matches!(action.as_str(), "status" | "list");
    let (registry, directory, root) = configured(loop_name, reading)?;
    let scope = permission_triage::request::Scope::Loop;
    if reading {
        return Journal::from_registered_descriptor_for_review(directory, &root, scope)
            .requests(action, pending);
    }
    let journal = Journal::from_registered_descriptor(
        directory,
        &root,
        scope,
        permission_triage::journal::RootShape::Private,
    )
    .map_err(failure)?;
    let caller = caller(&registry)?;
    let document = if matches!(action.as_str(), "triage" | "adjudicate") {
        Some(serde_json::from_slice(&read(io::stdin().lock())?).map_err(failure)?)
    } else {
        None
    };
    journal.requests(&caller, action, document.as_ref(), id, pending)
}

// Validate the caller's descriptor-pinned snapshot without opening any pathname.
fn registry_snapshot(mode: &str, input: &[u8]) -> Result<Value, Error> {
    if !matches!(mode, "parse" | "deployment") {
        return Err(failure("registry validation mode"));
    }
    let texts: std::collections::BTreeMap<String, Vec<u8>> =
        serde_json::from_slice(input).map_err(failure)?;
    if texts.len() > 1024 || texts.values().any(|bytes| bytes.len() > 65_536) {
        return Err(failure("registry snapshot exceeds reader limits"));
    }
    let mut listing = String::new();
    for name in texts.keys() {
        listing.push_str(name);
        listing.push('\n');
    }
    if listing.len() > 65_536 || texts.keys().any(|name| name.contains(['\n', '\r'])) {
        return Err(failure("registry listing exceeds reader limits"));
    }
    let parsed = permission_triage::parse_registry(listing.as_bytes(), &texts);
    if parsed.entries().len() != texts.len() {
        return Err(failure(
            "incomplete registry entry under the helper's parser",
        ));
    }
    if mode == "deployment" {
        parsed
            .validate_deployment_structure(Some(
                permission_triage::role::effective_uid().map_err(failure)?,
            ))
            .map_err(failure)?;
    }
    Ok(
        json!({"schema":1,"entries":parsed.entries().iter().map(|entry| json!({
        "name":entry.name(),"state_root":entry.state_root(),"home":entry.home()
    })).collect::<Vec<_>>()}),
    )
}

fn configured(
    loop_name: &str,
    reading: bool,
) -> Result<
    (
        permission_triage::Registry,
        std::fs::File,
        std::path::PathBuf,
    ),
    Error,
> {
    let registry = permission_triage::load_registry(std::env::var_os(
        permission_triage::role::LOOP_REGISTRY_VARIABLE,
    ))
    .map_err(failure)?
    .ok_or_else(|| failure("registered collection requires loop registry"))?;
    if reading {
        registry.validate_deployment_for_review()
    } else {
        registry.validate_deployment()
    }
    .map_err(failure)?;
    let mut entries = registry
        .entries()
        .iter()
        .filter(|entry| entry.name() == loop_name);
    let entry = entries
        .next()
        .filter(|_| entries.next().is_none())
        .ok_or_else(|| failure("select exactly one registered loop"))?;
    let directory = if reading {
        entry.validated_state_root_for_review()
    } else {
        entry.validated_state_root()
    }
    .map_err(failure)?;
    let root = entry
        .state_root()
        .ok_or_else(|| failure("registered root absent"))?
        .to_path_buf();
    Ok((registry, directory, root))
}

fn owner(arguments: &[String]) -> Result<Value, Error> {
    if let [phase, action, flag, loop_name] = arguments
        && phase == "--owner-query"
        && matches!(action.as_str(), "status" | "list")
        && flag == "--loop"
    {
        return owner_query(action, loop_name);
    }
    if let [phase, action, flag, loop_name] = arguments
        && matches!(
            phase.as_str(),
            "--owner-scoped-preview"
                | "--owner-scoped-commit"
                | "--owner-bulk-preview"
                | "--owner-bulk-commit"
        )
        && flag == "--loop"
    {
        return owner_scoped(phase, action, loop_name);
    }
    if let [phase, flag, loop_name] = arguments
        && flag == "--loop"
        && matches!(
            phase.as_str(),
            "--owner-rows"
                | "--owner-pending"
                | "--owner-door-rows"
                | "--owner-rewrite-rows"
                | "--owner-run-rows"
                | "--owner-gateway-rows"
                | "--owner-gateway-pending"
        )
    {
        return owner_rows(phase, loop_name);
    }
    Err(failure("owner protocol arguments"))
}

fn owner_rows(phase: &str, loop_name: &str) -> Result<Value, Error> {
    let (_, directory, root) = configured(loop_name, true)?;
    let journal = Journal::from_registered_descriptor_for_review(
        directory,
        &root,
        permission_triage::request::Scope::Loop,
    );
    if phase == "--owner-pending" {
        return journal.owner_pending();
    }
    if phase == "--owner-rewrite-rows" {
        return journal.owner_rewrite_rows();
    }
    let value: Value = serde_json::from_slice(&read(io::stdin().lock())?).map_err(failure)?;
    let fields = match phase {
        "--owner-door-rows" => ["schema", "runs"],
        "--owner-run-rows" => ["schema", "run"],
        "--owner-gateway-rows" | "--owner-gateway-pending" => ["schema", "gateway_id"],
        _ => ["schema", "ids"],
    };
    if value["schema"] != 1
        || !value.as_object().is_some_and(|object| {
            object.len() == fields.len() && fields.iter().all(|field| object.contains_key(*field))
        })
    {
        return Err(failure("named request query fields"));
    }
    if phase == "--owner-door-rows" {
        let runs: Vec<String> = serde_json::from_value(value["runs"].clone()).map_err(failure)?;
        return journal.owner_door_rows(&runs);
    }
    if phase == "--owner-run-rows" {
        return journal.owner_run_rows(
            value["run"]
                .as_str()
                .ok_or_else(|| failure("run selector"))?,
        );
    }
    if matches!(phase, "--owner-gateway-rows" | "--owner-gateway-pending") {
        return journal.owner_gateway_rows(
            value["gateway_id"]
                .as_str()
                .ok_or_else(|| failure("gateway selector"))?,
            loop_name,
            phase == "--owner-gateway-pending",
        );
    }
    let ids: Vec<String> = serde_json::from_value(value["ids"].clone()).map_err(failure)?;
    journal.owner_rows(&ids)
}

fn owner_query(action: &str, loop_name: &str) -> Result<Value, Error> {
    let (_, directory, root) = configured(loop_name, true)?;
    let value: Value = serde_json::from_slice(&read(io::stdin().lock())?).map_err(failure)?;
    if !value.as_object().is_some_and(|object| {
        object.len() == 2 && object.contains_key("envelope") && object.contains_key("state")
    }) {
        return Err(failure("owner query fields"));
    }
    let state = value["state"].as_str();
    if !value["state"].is_null()
        && (action != "list"
            || !matches!(
                state,
                Some("waiting" | "observed" | "marked" | "adjudicated")
            ))
    {
        return Err(failure("owner query state"));
    }
    let bytes = serde_json::to_vec(&value["envelope"]).map_err(failure)?;
    let journal = Journal::from_registered_descriptor_for_review(
        directory,
        &root,
        permission_triage::request::Scope::Loop,
    );
    let mut result = journal.owner_preview(&CallerRole::Unknown, action, &bytes)?["result"].clone();
    if let Some(state) = state {
        let rows = result["requests"]
            .as_array_mut()
            .ok_or_else(|| failure("owner query rows"))?;
        rows.retain(|row| row["state"] == state);
    }
    Ok(result)
}

fn owner_scoped(phase: &str, action: &str, loop_name: &str) -> Result<Value, Error> {
    let commit = matches!(phase, "--owner-scoped-commit" | "--owner-bulk-commit");
    let bulk = matches!(phase, "--owner-bulk-preview" | "--owner-bulk-commit");
    let (registry, directory, root) = configured(loop_name, !commit)?;
    let scope = permission_triage::request::Scope::Loop;
    let caller = if std::env::var_os("PERMISSION_TRIAGE_REQUEST_CONTEXT").is_some() {
        caller(&registry)?
    } else {
        CallerRole::Unknown
    };
    let input = read(io::stdin().lock())?;
    let envelope: Value = serde_json::from_slice(&input).map_err(failure)?;
    if envelope["records"].as_array().is_some_and(|rows| {
        rows.iter()
            .any(|row| row["kind"] == "gateway-proposal" && row["body"]["loop_name"] != loop_name)
    }) {
        return Err(failure("gateway filing names another loop"));
    }
    if !commit {
        let journal = Journal::from_registered_descriptor_for_review(directory, &root, scope);
        return if bulk {
            journal.owner_bulk_preview(&caller, action, &input)
        } else {
            journal.owner_scoped_preview(&caller, action, &input)
        };
    }
    let journal = Journal::from_registered_descriptor(
        directory,
        &root,
        scope,
        permission_triage::journal::RootShape::Private,
    )
    .map_err(failure)?;
    if bulk {
        journal.owner_bulk_transaction(&caller, action, &input, true)
    } else {
        journal.owner_scoped_transaction(&caller, action, &input, true)
    }
}

fn caller(registry: &permission_triage::Registry) -> Result<CallerRole, Error> {
    let context = std::env::var_os("PERMISSION_TRIAGE_REQUEST_CONTEXT")
        .ok_or_else(|| failure("PERMISSION_TRIAGE_REQUEST_CONTEXT is unset"))?;
    if !Path::new(&context).is_absolute() {
        return Err(failure("caller context path must be absolute"));
    }
    let bytes = read(std::fs::File::open(context).map_err(failure)?)?;
    let permission_triage::DecodeResult::Decoded(request) =
        permission_triage::decode_request(&bytes)
    else {
        return Err(failure("invalid caller context"));
    };
    let uid = permission_triage::role::effective_uid().map_err(failure)?;
    Ok(permission_triage::resolve_role(
        Some(registry),
        uid,
        request.session_id(),
        request.cwd(),
        request.transcript_path(),
        request.agent_id_truthy(),
    ))
}

fn main() -> ExitCode {
    superloop_machine_output::version_or_exit("requests-helper", env!("CARGO_PKG_VERSION"), None);
    let result = execute(&std::env::args().skip(1).collect::<Vec<_>>());
    match result {
        Ok(value) => {
            if writeln!(io::stdout().lock(), "{value}").is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(1)
            }
        }
        Err(error) => {
            let _written = writeln!(
                io::stderr().lock(),
                "{}",
                json!({"class":error.class,"detail":error.detail})
            );
            ExitCode::from(2)
        }
    }
}
