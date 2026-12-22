//! Prepare the owner's registered Claude home without opening its credential.

use super::{Result, claude_fs::Directory};
use crate::routes::{self, Row};
use nix::fcntl::{RenameFlags, renameat2};
use nix::sys::stat::{Mode, mkdirat};
use nix::unistd::{UnlinkatFlags, unlinkat};
use serde_json::{Value, json};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) struct Options {
    pub owner: PathBuf,
    pub name: String,
    pub home: PathBuf,
    pub charter: PathBuf,
    pub dry_run: bool,
    pub digest: Option<String>,
    pub reconcile: bool,
    pub nodes: Option<Vec<String>>,
    pub move_from: Option<PathBuf>,
}

fn options(args: &[String], check: bool) -> Result<Options> {
    if check {
        return Err("claude-home-arguments: use prepare-signin-home --dry-run".into());
    }
    let mut values = BTreeMap::new();
    let mut flags = BTreeSet::new();
    let mut name = None;
    let mut words = args.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--reconcile" | "--dry-run" => {
                if !flags.insert(word.as_str()) {
                    return Err("claude-home-arguments: duplicate flag".into());
                }
            }
            "--backend" | "--nodes" | "--expect-digest" | "--move-from" | "--charter" => {
                let value = words.next().ok_or("claude-home-arguments: missing value")?;
                if values.insert(word.as_str(), value.clone()).is_some() {
                    return Err("claude-home-arguments: duplicate option".into());
                }
            }
            _ if !word.starts_with('-') && name.is_none() => name = Some(word.clone()),
            _ => return Err("claude-home-arguments: unexpected argument".into()),
        }
    }
    if values.get("--backend").map(String::as_str) != Some("claude") {
        return Err("claude-home-arguments: backend".into());
    }
    if values.contains_key("--charter") {
        return Err("claude-home-arguments: --charter is only for the Codex backend".into());
    }
    let name = name.ok_or("claude-home-arguments: loop required")?;
    loop_home::validate_name(&name).map_err(|error| error.message().to_owned())?;
    let dry_run = flags.contains("--dry-run");
    let digest = values.remove("--expect-digest");
    if dry_run == digest.is_some()
        || digest.as_ref().is_some_and(|value| {
            value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    {
        return Err(
            "claude-home-arguments: exactly one of --dry-run or --expect-digest HEX required"
                .into(),
        );
    }
    let nodes = values
        .remove("--nodes")
        .map(|value| value.split(',').map(str::to_owned).collect::<Vec<_>>());
    if nodes.as_ref().is_some_and(|nodes| {
        nodes.iter().any(|node| !super::name_valid(node))
            || nodes.iter().collect::<BTreeSet<_>>().len() != nodes.len()
    }) {
        return Err("registry-node: expected distinct node names".into());
    }
    let owner = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or("claude-home-arguments: absolute HOME required")?;
    let move_from = values.remove("--move-from").map(PathBuf::from);
    if move_from.is_some() && (nodes.is_some() || flags.contains("--reconcile")) {
        return Err("claude-home-arguments: move excludes reconcile and nodes".into());
    }
    let charter = super::charter(&owner, None)?;
    super::validate_claude_charter(&charter).map_err(|_| format!(
        "claude-charter-source: instance publication unavailable at {}; install the instance publication",
        charter.display()
    ))?;
    Ok(Options {
        charter,
        home: super::claude_home(&owner, &name),
        owner,
        name,
        dry_run,
        digest,
        reconcile: flags.contains("--reconcile"),
        nodes,
        move_from,
    })
}

pub(super) fn digest(bytes: &[u8]) -> String {
    let mut result = String::new();
    for byte in Sha256::digest(bytes) {
        let _written = write!(result, "{byte:02x}");
    }
    result
}

fn selected(options: &Options) -> Result<(Vec<Row>, Vec<Row>)> {
    let source = fs::read_to_string(
        options
            .owner
            .join(".local/share/orchestration-instance/servers.md"),
    )
    .map_err(|_| "registry-read: inspection failed")?;
    let active = routes::registry(&source, &options.name)?;
    let retired = routes::registry_rows(&source, &options.name, true)?
        .into_iter()
        .filter(|row| row["status"] == "retired")
        .collect();
    if let Some(nodes) = &options.nodes {
        for node in nodes {
            if !active.iter().any(|row| row["node"] == *node) {
                return Err(format!("registry-node: {node}: no active row"));
            }
        }
    }
    Ok((active, retired))
}

pub(super) fn rewrite_block(block: &[String], desired: &str) -> Result<String> {
    let desired_lines = desired
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>();
    let mut options = BTreeMap::new();
    for line in desired_lines.iter().skip(1) {
        let words = super::reconcile::words(line)?;
        options.insert(words[0].to_ascii_lowercase(), *line);
    }
    let mut result = block[0].clone();
    let mut seen = BTreeSet::new();
    for line in &block[1..] {
        let words = super::reconcile::words(line)?;
        let key = words
            .first()
            .map(|word| word.to_ascii_lowercase())
            .unwrap_or_default();
        if let Some(desired) = options.get(&key) {
            if words.len() != 2 || !seen.insert(key) {
                return Err("claude-home-ssh: duplicate or malformed option".into());
            }
            writeln!(result, "{desired}").map_err(|error| error.to_string())?;
        } else {
            result.push_str(line);
        }
    }
    for (key, line) in options {
        if !seen.contains(&key) {
            if !result.ends_with('\n') {
                result.push('\n');
            }
            writeln!(result, "{line}").map_err(|error| error.to_string())?;
        }
    }
    Ok(result)
}

fn ssh(before: Option<&[u8]>, rendered: &str, active: &[Row], retired: &[Row]) -> Result<String> {
    let Some(before) = before else {
        return Ok(rendered.to_owned());
    };
    let before = std::str::from_utf8(before).map_err(|_| "claude-home-ssh: not UTF-8")?;
    let blocks = super::reconcile::blocks(before)?;
    let desired = super::reconcile::blocks(rendered)?;
    let mut result = blocks[0].concat();
    let mut seen = BTreeSet::new();
    for block in blocks.iter().skip(1) {
        let names = super::reconcile::words(&block[0])?;
        let selected = active.iter().chain(retired).find(|row| {
            names
                .iter()
                .skip(1)
                .any(|name| name == &row["worker_alias"])
        });
        let Some(row) = selected else {
            result.push_str(&block.concat());
            continue;
        };
        if names.len() != 2 || names[1] != row["worker_alias"] || !seen.insert(row["node"].clone())
        {
            return Err(format!("claude-home-ssh: ambiguous {} stanza", row["node"]));
        }
        if row["status"] == "retired" {
            continue;
        }
        let index = active
            .iter()
            .position(|candidate| candidate["node"] == row["node"])
            .ok_or("claude-home-ssh: selection")?;
        result.push_str(&rewrite_block(block, &desired[index + 1].concat())?);
    }
    for (index, row) in active.iter().enumerate() {
        if !seen.contains(&row["node"]) {
            if !result.is_empty() && !result.ends_with('\n') {
                result.push('\n');
            }
            result.push_str(&desired[index + 1].concat());
        }
    }
    Ok(result)
}

fn findings(
    home: Option<&Directory>,
    settings: Option<&[u8]>,
    expected: &str,
    rows: &[Row],
    charter: &Path,
    home_path: &Path,
) -> Result<Value> {
    let mut findings = Vec::new();
    let current = settings
        .map(serde_json::from_slice::<Value>)
        .transpose()
        .map_err(|_| "claude-home-settings: invalid JSON")?;
    let expected: Value = serde_json::from_str(expected).map_err(|error| error.to_string())?;
    if current.is_none() {
        findings.push(json!({"name":"owner-settings-absent"}));
    }
    for row in rows.iter().take(1) {
        for pointer in ["/permissions/allow", "/sandbox/excludedCommands"] {
            let rule = &expected
                .pointer(pointer)
                .ok_or("claude-home-settings: rendered field")?[0];
            if !current
                .as_ref()
                .and_then(|value| value.pointer(pointer))
                .and_then(Value::as_array)
                .is_some_and(|values| values.contains(rule))
            {
                findings.push(
                    json!({"name":"owner-settings-drift","node":row["node"],"field":pointer,"expected":rule}),
                );
            }
        }
    }
    if current
        .as_ref()
        .and_then(|value| value.pointer("/sandbox/enabled"))
        != Some(&json!(true))
    {
        findings
            .push(json!({"name":"sandbox-disabled","field":"/sandbox/enabled","expected":true}));
    }
    if current
        .as_ref()
        .and_then(|value| value.pointer("/sandbox/failIfUnavailable"))
        != Some(&json!(true))
    {
        findings.push(json!({"name":"sandbox-fallback-enabled","field":"/sandbox/failIfUnavailable","expected":true}));
    }
    for pointer in [
        "/sandbox/filesystem/denyRead",
        "/sandbox/filesystem/allowRead",
    ] {
        let required = expected
            .pointer(pointer)
            .and_then(Value::as_array)
            .ok_or("claude-home-settings: rendered field")?;
        let present = current
            .as_ref()
            .and_then(|value| value.pointer(pointer))
            .and_then(Value::as_array);
        for entry in required {
            if !present.is_some_and(|values| values.contains(entry)) {
                findings
                    .push(json!({"name":"owner-settings-drift","field":pointer,"expected":entry}));
            }
        }
    }
    let metadata = |name| {
        home.map(|home| home.metadata(name))
            .transpose()
            .map(Option::flatten)
    };
    let sign_in = metadata(".credentials.json")?;
    let keys = metadata("keys")?;
    if let Some(matches) = home
        .map(|home| home.charter_copy_matches(charter))
        .transpose()?
        .flatten()
    {
        findings.push(json!({"name":"charter-not-a-link","path":home_path.join("CLAUDE.md"),"matches_publication":matches,"safe":home.ok_or("claude-home-absent")?.charter_copy_safe(charter)?}));
    }
    if keys
        .as_ref()
        .is_some_and(|value| value["kind"].as_u64() != Some(u64::from(libc::S_IFLNK)))
    {
        findings.push(json!({"name":"keys-not-a-link"}));
    }
    Ok(
        json!({"sign_in":if sign_in.is_some() {"present"} else {"absent"},"credential_metadata":sign_in,"charter_present":metadata("CLAUDE.md")?.is_some(),"keys":keys,"findings":findings,"created_settings_fragment_only":true}),
    )
}

fn create(
    options: &Options,
    files: &BTreeMap<&str, Vec<u8>>,
    parent: Option<&Directory>,
) -> Result<()> {
    let parent_path = options
        .home
        .parent()
        .ok_or("claude-home-path: missing parent")?;
    let created_parent;
    let parent = if let Some(parent) = parent {
        parent
    } else {
        created_parent = Directory::open(&options.owner, parent_path, true)?;
        &created_parent
    };
    let stage = format!(".claude.new.{}", std::process::id());
    mkdirat(&*parent.file, stage.as_str(), Mode::S_IRWXU).map_err(|error| error.to_string())?;
    let staged = parent.child(&stage)?;
    let mut published = false;
    let result = (|| {
        for (name, bytes) in files {
            staged.replace(name, bytes)?;
        }
        renameat2(
            &*parent.file,
            stage.as_str(),
            &*parent.file,
            "claude",
            RenameFlags::RENAME_NOREPLACE,
        )
        .map_err(|error| format!("claude-home-publication: {error}"))?;
        published = true;
        parent.file.sync_all().map_err(|error| error.to_string())
    })();
    if result.is_err() && !published {
        for name in files.keys() {
            let _removed = unlinkat(&*staged.file, *name, UnlinkatFlags::NoRemoveDir);
        }
        let _removed = unlinkat(&*parent.file, stage.as_str(), UnlinkatFlags::RemoveDir);
    }
    result
}

fn existing_parent(options: &Options) -> Result<Option<Directory>> {
    let path = options
        .home
        .parent()
        .ok_or("claude-home-path: missing parent")?;
    match fs::symlink_metadata(path) {
        Ok(_) => Directory::open(&options.owner, path, false).map(Some),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

fn file_previews(
    home: &Path,
    files: &BTreeMap<&str, Vec<u8>>,
    before: &BTreeMap<&str, Option<Vec<u8>>>,
) -> Result<Vec<Value>> {
    files
        .iter()
        .filter(|(name, bytes)| before[*name].as_ref() != Some(*bytes))
        .map(|(name, bytes)| {
            let old = before[name]
                .as_deref()
                .map(std::str::from_utf8)
                .transpose()
                .map_err(|error| error.to_string())?;
            let after = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
            Ok(json!({
                "path":home.join(name), "mode":0o600,
                "before":old, "after":after,
                "action":if old.is_none() { "write" } else { "replace" }
            }))
        })
        .collect()
}

fn observed_plan_digest(plan: &mut serde_json::Value, rows: &[Row]) -> String {
    if rows.is_empty() {
        plan["observations"] = json!(["no-active-routes"]);
    }
    // Bind route observations and the charter alongside digest-only files.
    digest(plan.to_string().as_bytes())
}

// The JSON is validated by serde_json before these offsets are used. Locate only
// the members we own, so all owner text outside inserted entries stays byte exact.
fn json_value_end(bytes: &[u8], start: usize) -> Result<usize> {
    let mut at = start;
    let mut depth = 0usize;
    let mut quoted = false;
    let mut escaped = false;
    while at < bytes.len() {
        let byte = bytes[at];
        if quoted {
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                quoted = false;
                if depth == 0 {
                    return Ok(at + 1);
                }
            }
        } else {
            match byte {
                b'"' => quoted = true,
                b'{' | b'[' => depth += 1,
                b'}' | b']' if depth > 0 => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(at + 1);
                    }
                }
                b',' | b'}' | b']' if depth == 0 => return Ok(at),
                _ => {}
            }
        }
        at += 1;
    }
    if depth == 0 && !quoted {
        Ok(at)
    } else {
        Err("claude-home-settings: invalid JSON span".into())
    }
}

fn json_member(
    bytes: &[u8],
    object: std::ops::Range<usize>,
    name: &str,
) -> Result<Option<std::ops::Range<usize>>> {
    if bytes[object.start] != b'{' {
        return Err("claude-home-settings: object required".into());
    }
    let mut at = object.start + 1;
    let mut found = None;
    while at < object.end - 1 {
        while bytes[at].is_ascii_whitespace() || bytes[at] == b',' {
            at += 1;
        }
        if bytes[at] == b'}' {
            break;
        }
        let end = json_value_end(bytes, at)?;
        let key: String = serde_json::from_slice(&bytes[at..end])
            .map_err(|_| "claude-home-settings: invalid member")?;
        at = end;
        while bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        if bytes[at] != b':' {
            return Err("claude-home-settings: invalid member".into());
        }
        at += 1;
        while bytes[at].is_ascii_whitespace() {
            at += 1;
        }
        let end = json_value_end(bytes, at)?;
        if key == name {
            found = Some(at..end);
        }
        at = end;
    }
    Ok(found)
}

fn append_json_member(
    bytes: &mut Vec<u8>,
    object: std::ops::Range<usize>,
    name: &str,
    value: &Value,
) {
    let mut at = object.end - 1;
    while bytes[at - 1].is_ascii_whitespace() {
        at -= 1;
    }
    let populated = bytes[object.start + 1..at]
        .iter()
        .any(|byte| !byte.is_ascii_whitespace());
    let entry = format!("{}\"{name}\":{}", if populated { "," } else { "" }, value);
    bytes.splice(at..at, entry.bytes());
}

fn validate_merged_settings(bytes: &[u8], narrowing: &Value) -> Result<()> {
    let merged: Value =
        serde_json::from_slice(bytes).map_err(|_| "claude-home-settings: merged JSON invalid")?;
    if merged["sandbox"]["enabled"] != true || merged["sandbox"]["failIfUnavailable"] != true {
        return Err("claude-home-settings: sandbox must be enabled and fail if unavailable".into());
    }
    for field in ["denyRead", "allowRead"] {
        let present = merged["sandbox"]["filesystem"][field]
            .as_array()
            .ok_or("claude-home-settings: merged entries invalid")?;
        if !narrowing[field]
            .as_array()
            .ok_or("claude-home-settings: rendered entries")?
            .iter()
            .all(|entry| present.contains(entry))
        {
            return Err("claude-home-settings: merged entries absent".into());
        }
    }
    Ok(())
}

#[allow(clippy::too_many_lines)]
fn narrowed_settings(before: Option<&[u8]>, rendered: &str) -> Result<Option<Vec<u8>>> {
    let expected: Value = serde_json::from_str(rendered).map_err(|error| error.to_string())?;
    let Some(before) = before else {
        return Ok(Some(rendered.as_bytes().to_vec()));
    };
    let mut bytes = before.to_vec();
    let mut current: Value =
        serde_json::from_slice(&bytes).map_err(|_| "claude-home-settings: invalid JSON")?;
    if !current.is_object() {
        return Err("claude-home-settings: object required".into());
    }
    let narrowing = &expected["sandbox"]["filesystem"];
    if current.get("sandbox").is_none() {
        let start = bytes
            .iter()
            .position(|byte| !byte.is_ascii_whitespace())
            .ok_or("claude-home-settings: empty")?;
        let end = json_value_end(&bytes, start)?;
        append_json_member(&mut bytes, start..end, "sandbox", &expected["sandbox"]);
        return Ok(Some(bytes));
    }
    if !current["sandbox"].is_object() {
        return Err("claude-home-settings: sandbox object required".into());
    }
    for field in ["enabled", "failIfUnavailable"] {
        if let Some(value) = current["sandbox"].get(field) {
            if value != &Value::Bool(true) {
                return Err(format!(
                    "claude-home-settings: sandbox.{field} must be true"
                ));
            }
        } else {
            let root_start = bytes
                .iter()
                .position(|byte| !byte.is_ascii_whitespace())
                .ok_or("claude-home-settings: empty")?;
            let root = root_start..json_value_end(&bytes, root_start)?;
            let sandbox = json_member(&bytes, root, "sandbox")?
                .ok_or("claude-home-settings: sandbox absent")?;
            append_json_member(&mut bytes, sandbox, field, &Value::Bool(true));
        }
    }
    for field in ["denyRead", "allowRead"] {
        current =
            serde_json::from_slice(&bytes).map_err(|_| "claude-home-settings: invalid JSON")?;
        let root_start = bytes
            .iter()
            .position(|byte| !byte.is_ascii_whitespace())
            .ok_or("claude-home-settings: empty")?;
        let root = root_start..json_value_end(&bytes, root_start)?;
        let sandbox =
            json_member(&bytes, root, "sandbox")?.ok_or("claude-home-settings: sandbox absent")?;
        let filesystem = json_member(&bytes, sandbox.clone(), "filesystem")?;
        let Some(filesystem) = filesystem else {
            append_json_member(&mut bytes, sandbox, "filesystem", narrowing);
            return Ok(Some(bytes));
        };
        if !current["sandbox"]["filesystem"].is_object() {
            return Err("claude-home-settings: filesystem object required".into());
        }
        let required = narrowing[field]
            .as_array()
            .ok_or("claude-home-settings: rendered entries")?;
        let present = current["sandbox"]["filesystem"].get(field);
        if let Some(present) = present {
            let present = present
                .as_array()
                .ok_or("claude-home-settings: filesystem entries must be arrays")?;
            let missing = required
                .iter()
                .filter(|entry| !present.contains(entry))
                .collect::<Vec<_>>();
            if missing.is_empty() {
                continue;
            }
            let array = json_member(&bytes, filesystem, field)?
                .ok_or("claude-home-settings: field absent")?;
            let mut at = array.end - 1;
            while bytes[at - 1].is_ascii_whitespace() {
                at -= 1;
            }
            let populated = bytes[array.start + 1..at]
                .iter()
                .any(|byte| !byte.is_ascii_whitespace());
            let mut additions = String::new();
            for (index, entry) in missing.iter().enumerate() {
                if populated || index > 0 {
                    additions.push(',');
                }
                write!(additions, "{entry}").map_err(|error| error.to_string())?;
            }
            bytes.splice(at..at, additions.bytes());
        } else {
            append_json_member(&mut bytes, filesystem, field, &narrowing[field]);
        }
    }
    if bytes == before {
        Ok(None)
    } else {
        validate_merged_settings(&bytes, narrowing)?;
        Ok(Some(bytes))
    }
}

fn apply_plan(
    options: &Options,
    home: Option<&Directory>,
    parent: Option<&Directory>,
    files: &BTreeMap<&str, Vec<u8>>,
    before: &BTreeMap<&str, Option<Vec<u8>>>,
    preview_digest: &str,
) -> Result<()> {
    if options
        .digest
        .as_ref()
        .map(|value| value.to_ascii_lowercase())
        .as_deref()
        != Some(preview_digest)
    {
        return Err("claude-home-digest: repeat --dry-run".into());
    }
    if let Some(home) = home {
        for (name, bytes) in before {
            if home.read(name)? != *bytes {
                return Err(format!("claude-home-input-changed: {name}"));
            }
        }
        for (name, bytes) in files {
            if before[name].as_ref() != Some(bytes) {
                home.replace(name, bytes)?;
            }
        }
        home.ensure_charter_link(&options.charter, true)?;
    } else {
        create(options, files, parent)?;
        let prepared = Directory::open(&options.owner, &options.home, false)?;
        prepared.ensure_charter_link(&options.charter, true)?;
    }
    Ok(())
}

fn refuse_mismatched_copy(home: Option<&Directory>, charter: &Path) -> Result<()> {
    if home
        .map(|home| home.charter_copy_safe(charter))
        .transpose()?
        .flatten()
        == Some(false)
    {
        Err(
            "claude-charter-link: regular file differs from or is unsafe for the publication"
                .into(),
        )
    } else {
        Ok(())
    }
}

#[allow(clippy::too_many_lines)]
pub(super) fn run(args: &[String], check: bool) -> Result<String> {
    let options = options(args, check)?;
    if let Some(source) = &options.move_from {
        return super::claude_move::run(&options, source);
    }
    let old = options.owner.join(format!(".claude-{}", options.name));
    if fs::symlink_metadata(&old).is_ok() {
        return Err("claude-home-previous-layout: move the previous home first".into());
    }
    let exists = match fs::symlink_metadata(&options.home) {
        Ok(_) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.to_string()),
    };
    if options.reconcile && !exists {
        return Err("claude-home-absent".into());
    }
    let parent = existing_parent(&options)?;
    let home = exists
        .then(|| Directory::open(&options.owner, &options.home, false))
        .transpose()?;
    if let Some(home) = &home {
        home.check_home()?;
        home.charter_link_matches(&options.charter)?;
    }
    let (mut rows, retired) = selected(&options)?;
    let all_routes = routes::render(&rows, &options.owner, &options.name);
    let known_hosts = all_routes["claude.known_hosts"].as_bytes().to_vec();
    if let Some(nodes) = &options.nodes {
        rows.retain(|row| nodes.contains(&row["node"]));
    }
    let rendered = routes::render(&rows, &options.owner, &options.name);
    let read = |name| {
        home.as_ref()
            .map(|home| home.read(name))
            .transpose()
            .map(Option::flatten)
    };
    let before_ssh = read("ssh_config")?;
    let before_known = read("known_hosts.routes")?;
    let before_wrapper = read("node-ssh")?;
    let settings = read("settings.json")?;
    let mut files = BTreeMap::from([
        (
            "ssh_config",
            ssh(
                before_ssh.as_deref(),
                &rendered["claude.ssh_config"],
                &rows,
                &retired,
            )?
            .into_bytes(),
        ),
        ("known_hosts.routes", known_hosts),
        ("node-ssh", rendered["claude.node-ssh"].as_bytes().to_vec()),
    ]);
    let mut before = BTreeMap::from([
        ("ssh_config", before_ssh),
        ("known_hosts.routes", before_known),
        ("node-ssh", before_wrapper),
    ]);
    if let Some(after) =
        narrowed_settings(settings.as_deref(), &rendered["claude.owner-settings.json"])?
    {
        files.insert("settings.json", after);
        before.insert("settings.json", settings.clone());
    }
    let changes = files.iter().filter(|(name, bytes)| before[*name].as_ref() != Some(*bytes)).map(|(name, bytes)| json!({"path":name,"before":before[name].as_ref().map(|bytes| digest(bytes)),"after":digest(bytes)})).collect::<Vec<_>>();
    let charter_link_change = !home
        .as_ref()
        .map(|home| home.charter_link_matches(&options.charter))
        .transpose()?
        .unwrap_or(false);
    let charter_kind = home
        .as_ref()
        .map(|home| home.metadata("CLAUDE.md"))
        .transpose()?
        .flatten()
        .map(|meta| meta["kind"].clone());
    let mut plan = json!({"charter":options.charter,"charter_link_change":charter_link_change,"charter_kind":charter_kind,"loop":options.name,"home":options.home,"identity":home.as_ref().map(Directory::identity).transpose()?,"create":!exists,"files":changes,"settings_digest":settings.as_ref().map(|bytes| digest(bytes))});
    let preview_digest = observed_plan_digest(&mut plan, &rows);
    plan["file_digests"] = json!(changes);
    plan["files"] = json!(file_previews(&options.home, &files, &before)?);
    let report = findings(
        home.as_ref(),
        settings.as_deref(),
        &rendered["claude.owner-settings.json"],
        &rows,
        &options.charter,
        &options.home,
    )?;
    if !options.dry_run {
        refuse_mismatched_copy(home.as_ref(), &options.charter)?;
        apply_plan(
            &options,
            home.as_ref(),
            parent.as_ref(),
            &files,
            &before,
            &preview_digest,
        )?;
    }
    Ok(json!({"charter":options.charter,"plan":plan,"digest":preview_digest,"changed":changes.len() + usize::from(!exists) + usize::from(charter_link_change),"report":report,"outcome":if options.dry_run {"preview"} else {"applied"}}).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// # Panics
    /// Panics only if the worker alias selection or ambiguity contract fails.
    /// ´test:unit:claude-ssh-selects-only-exact-worker-alias´
    #[test]
    fn claude_ssh_selects_only_exact_worker_alias() {
        let rows = vec![Row::from([
            ("node".into(), "node-a".into()),
            ("worker_alias".into(), "node-a-worker".into()),
            ("status".into(), "active".into()),
        ])];
        let desired = "Host node-a-worker\n  HostName new.example\n";
        let unrelated = "Host node-a-loop-b\n\tHostName session.example # retained\n\nHost node-a-other\n  User owner";
        let before = format!("Host node-a-worker\n  HostName old.example\n{unrelated}");
        assert_eq!(
            ssh(Some(before.as_bytes()), desired, &rows, &[]).expect("reconciled"),
            format!("{desired}{unrelated}")
        );
        for ambiguous in [
            "Host node-a-loop-b node-a-worker\n  HostName old.example\n",
            "Host node-a-worker\nHost node-a-worker\n",
        ] {
            assert_eq!(
                ssh(Some(ambiguous.as_bytes()), desired, &rows, &[]).expect_err("ambiguous"),
                "claude-home-ssh: ambiguous node-a stanza"
            );
        }
    }
}
