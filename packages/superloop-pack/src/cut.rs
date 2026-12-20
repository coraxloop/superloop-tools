//! Fresh-history publication from a fixed, clean source tag.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use nix::fcntl::{FcntlArg, OFlag, fcntl};
use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;

use crate::{resolve_tag, run_git, validate_checkout, validate_repository, write_terminal_report};
use superloop_publication_profile::{Manifest, safe_path};

const SHARED_PROJECTION_DEFINITION: &str = "superloop-pack/shared-projection/1";

#[derive(Serialize)]
struct SharedProvenance<'a> {
    tools_tag: &'a str,
    source_commit: &'a str, // Full Git object digest.
    source_tree: &'a str,   // Full Git object digest.
    source_manifest_path: &'a str,
    source_manifest_blob: &'a str, // Full Git object digest.
    projection_definition: &'a str,
}

/// Inputs to one unsigned public commit.
#[derive(Clone, Copy, Debug)]
pub struct CutRequest<'a> {
    pub repository_root: &'a Path,
    pub tag: &'a str,
    pub manifest: &'a Path,
    pub out: &'a Path,
    pub previous: Option<&'a Path>,
    pub author: &'a str,
    /// RFC 3339 publication date; absent means the source commit time.
    pub date: Option<&'a str>,
    /// Optional annotated, unsigned tag on the public commit.
    pub public_tag: Option<&'a str>,
    /// Whole commit message override, with one trailing newline normalized.
    pub message: Option<&'a str>,
    /// Whole annotated tag message override, bypassing changelog extraction.
    pub tag_message: Option<&'a str>,
    /// Private audit input, never copied into the public tree.
    pub burn_register: Option<&'a Path>,
    /// Built linter executable providing the citation-sites protocol.
    pub linter: Option<&'a Path>,
}

/// Evidence naming both the private source and the independent public commit.
#[derive(Debug)]
pub struct CutReport {
    pub files: usize,
    pub bytes: u64,
    pub commit: String, // Full Git object digest.
    pub date: String,
    pub public_tag: Option<String>,
    pub message_override: bool,
    pub tag_message_override: bool,
    pub tree: String, // Full Git object digest.
    pub tag: String,
    pub source_commit: String, // Full Git object digest.
}

/// A cut refusal; failed publication never claims a successful commit.
#[derive(Debug, thiserror::Error)]
#[error("cut refused: {0}")]
pub struct CutError(String);

impl From<io::Error> for CutError {
    fn from(error: io::Error) -> Self {
        Self(error.to_string())
    }
}

fn refuse(reason: &str) -> CutError {
    CutError(reason.to_owned())
}

fn git(root: &Path, args: &[&str]) -> Result<Vec<u8>, CutError> {
    let args: Vec<OsString> = ["-c", "core.hooksPath=/dev/null"]
        .iter()
        .chain(args)
        .map(OsString::from)
        .collect();
    let output = run_git(root, &args)?;
    if !output.status.success() {
        return Err(refuse("git operation failed"));
    }
    Ok(output.stdout)
}

fn line(root: &Path, args: &[&str]) -> Result<String, CutError> {
    let output = git(root, args)?;
    crate::one_line(&output).ok_or_else(|| refuse("invalid git response"))
}

pub fn author(text: &str) -> Result<(&str, &str), CutError> {
    let (name, address) = text
        .rsplit_once(" <")
        .ok_or_else(|| refuse("author requires Name <addr>"))?;
    let address = address
        .strip_suffix('>')
        .ok_or_else(|| refuse("author requires Name <addr>"))?;
    if name.trim().is_empty()
        || !address.contains('@')
        || address.chars().any(char::is_whitespace)
        || text.contains(['\n', '\r', '\0'])
        || name.contains(['<', '>'])
        || address.contains(['<', '>'])
    {
        return Err(refuse("invalid author identity"));
    }
    Ok((name.trim(), address))
}

pub fn publication_date(text: &str) -> Result<String, CutError> {
    let invalid = || refuse("date requires RFC 3339 with an explicit offset or Z");
    let bytes = text.as_bytes();
    if bytes.len() < 20
        || !text.is_ascii()
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || !matches!(bytes[10], b'T' | b't')
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return Err(invalid());
    }
    let number = |part: &str| -> Result<u32, CutError> {
        if !part.bytes().all(|byte| byte.is_ascii_digit()) {
            return Err(invalid());
        }
        part.parse().map_err(|_| invalid())
    };
    let year = number(&text[..4])?;
    let month = number(&text[5..7])?;
    let day = number(&text[8..10])?;
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        _ => return Err(invalid()),
    };
    if day == 0
        || day > days
        || number(&text[11..13])? > 23
        || number(&text[14..16])? > 59
        || number(&text[17..19])? > 60
    {
        return Err(invalid());
    }
    let mut zone = &text[19..];
    if let Some(fraction) = zone.strip_prefix('.') {
        let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return Err(invalid());
        }
        zone = &fraction[digits..];
    }
    if zone.eq_ignore_ascii_case("Z") {
        zone = "+00:00";
    } else if zone.len() != 6
        || !matches!(zone.as_bytes()[0], b'+' | b'-')
        || zone.as_bytes()[3] != b':'
        || number(&zone[1..3])? > 23
        || number(&zone[4..6])? > 59
    {
        return Err(invalid());
    }
    // Git stores whole seconds; normalize RFC 3339's optional fractional part.
    Ok(format!("{}T{}{zone}", &text[..10], &text[11..19]))
}

fn destination(request: &CutRequest<'_>) -> Result<PathBuf, CutError> {
    let source = fs::canonicalize(request.repository_root)?;
    let out = if let Some(previous) = request.previous {
        let previous = fs::canonicalize(previous)?;
        let out = fs::canonicalize(request.out)?;
        if previous != out {
            return Err(refuse("previous must name the same directory as out"));
        }
        validate_repository(&out).map_err(|_| refuse("previous must be a repository root"))?;
        if !git(
            &out,
            &[
                "status",
                "--porcelain=v1",
                "--untracked-files=all",
                "--ignored",
            ],
        )?
        .is_empty()
        {
            return Err(refuse(
                "previous repository must be clean, including ignored files",
            ));
        }
        out
    } else {
        match request.out.symlink_metadata() {
            Ok(metadata) if metadata.is_dir() && fs::read_dir(request.out)?.next().is_none() => {
                fs::canonicalize(request.out)?
            }
            Ok(_) => {
                return Err(refuse(
                    "out must be absent or an empty directory for an initial cut",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let parent = fs::canonicalize(crate::usable_parent(request.out))?;
                parent.join(
                    request
                        .out
                        .file_name()
                        .ok_or_else(|| refuse("invalid output directory"))?,
                )
            }
            Err(error) => return Err(error.into()),
        }
    };
    if out.starts_with(&source) || source.starts_with(&out) {
        return Err(refuse("source and output directories must not overlap"));
    }
    Ok(out)
}

/// Cut an unsigned commit without importing any source-repository ancestry.
///
/// # Errors
/// Refuses an unclean source, invalid manifest, missing licence, invalid identity,
/// unsafe output, unsupported Git entry, moved tag, or failed publication.
pub fn cut(request: CutRequest<'_>) -> Result<CutReport, CutError> {
    let (name, email) = author(request.author)?;
    let message = publication_message(request.public_tag, request.message)?;
    if request.tag_message.is_some() && request.public_tag.is_none() {
        return Err(refuse("tag-message requires public-tag"));
    }
    let date = request.date.map(publication_date).transpose()?;
    validate_repository(request.repository_root).map_err(|_| refuse("source repository"))?;
    if let Some(tag) = request.public_tag {
        git(
            request.repository_root,
            &["check-ref-format", &format!("refs/tags/{tag}")],
        )
        .map_err(|_| refuse("invalid public tag name"))?;
    }
    let identity =
        resolve_tag(request.repository_root, request.tag).map_err(|_| refuse("source tag"))?;
    validate_checkout(request.repository_root, &identity.commit)
        .map_err(|_| refuse("clean checkout of tag required"))?;
    let (manifest, selection) = select_source(&request, &identity)?;
    check_scoped_tagging(&request, &manifest)?;
    let out = destination(&request)?;
    if let Some(tag) = request.public_tag
        && request.previous.is_some()
        && !git(&out, &["tag", "--list", tag])?.is_empty()
    {
        return Err(refuse("public tag already exists"));
    }
    let parent = if request.previous.is_some() {
        Some(line(&out, &["rev-parse", "HEAD"])?)
    } else {
        None
    };
    let temporary = tempfile::tempdir_in(crate::usable_parent(&out))?;
    let stage = temporary.path().join("repository");
    fs::create_dir(&stage)?;
    git(
        &stage,
        &["init", "-q", "--template=", "--initial-branch=main"],
    )?;
    if let Some(parent) = &parent {
        git(
            &stage,
            &[
                "fetch",
                "--no-tags",
                "--",
                out.to_str().ok_or_else(|| refuse("non-UTF-8 output"))?,
                parent,
            ],
        )?;
    }
    let (files, bytes) = stage_tree(
        &request,
        &stage,
        &identity.commit,
        &manifest,
        selection.included,
    )?;
    let tree = line(&stage, &["write-tree"])?;
    let commit = create_commit(
        &stage,
        &tree,
        parent.as_deref(),
        &message,
        &identity,
        (name, email),
        date.as_deref(),
    )?;
    let date = line(&stage, &["show", "-s", "--format=%aI", &commit])?;
    if let Some(tag) = request.public_tag {
        let tag_message = publication_tag_message(
            &stage,
            &manifest.public.name,
            tag,
            request.tag_message,
            None,
        )?;
        create_public_tag(&stage, tag, &commit, (name, email), &date, &tag_message)?;
    }
    let rechecked =
        resolve_tag(request.repository_root, request.tag).map_err(|_| refuse("tag moved"))?;
    if rechecked != identity {
        return Err(refuse("tag moved"));
    }
    publish_commit(&stage, &out, parent.as_deref(), &commit, request.public_tag)?;
    Ok(CutReport {
        files,
        bytes,
        commit,
        date,
        public_tag: request.public_tag.map(str::to_owned),
        message_override: request.message.is_some(),
        tag_message_override: request.tag_message.is_some(),
        tree,
        tag: request.tag.to_owned(),
        source_commit: identity.commit,
    })
}

fn check_scoped_tagging(request: &CutRequest<'_>, manifest: &Manifest) -> Result<(), CutError> {
    if manifest.scope().is_some() && request.public_tag.is_some() {
        return Err(CutError(format!(
            "manifest {} field public_tag: scoped cut cannot create an unsigned public tag",
            request.manifest.display()
        )));
    }
    Ok(())
}

fn publish_commit(
    stage: &Path,
    out: &Path,
    parent: Option<&str>,
    commit: &str,
    public_tag: Option<&str>,
) -> Result<(), CutError> {
    if let Some(parent) = parent {
        if line(out, &["rev-parse", "HEAD"])? != parent
            || !git(
                out,
                &[
                    "status",
                    "--porcelain=v1",
                    "--untracked-files=all",
                    "--ignored",
                ],
            )?
            .is_empty()
        {
            return Err(refuse("previous repository changed during cut"));
        }
        git(
            out,
            &[
                "fetch",
                "--no-tags",
                "--",
                stage
                    .to_str()
                    .ok_or_else(|| refuse("non-UTF-8 staging path"))?,
                commit,
            ],
        )?;
        git(
            out,
            &["-c", "core.hooksPath=/dev/null", "reset", "--hard", commit],
        )?;
        if let Some(tag) = public_tag {
            git(
                out,
                &[
                    "fetch",
                    "--no-tags",
                    "--",
                    stage
                        .to_str()
                        .ok_or_else(|| refuse("non-UTF-8 staging path"))?,
                    &format!("refs/tags/{tag}:refs/tags/{tag}"),
                ],
            )?;
        }
    } else {
        fs::rename(stage, out)?;
    }
    Ok(())
}

pub fn publication_tag_message(
    stage: &Path,
    name: &str,
    tag: &str,
    message: Option<&str>,
    content: Option<&str>,
) -> Result<String, CutError> {
    if let Some(message) = message {
        if message.trim().is_empty() || message.contains('\0') {
            return Err(refuse("tag-message must be non-empty and contain no NUL"));
        }
        return Ok(message.to_owned());
    }
    let version = tag.strip_prefix('v').unwrap_or(tag);
    let heading = format!("## [{version}] - ");
    let selected_heading = format!("## [{version}] (optionally - DATE)");
    let missing = || {
        if content.is_some() {
            refuse(&format!(
                "selected changelog requires heading {selected_heading}"
            ))
        } else {
            refuse(&format!("CHANGELOG.md requires heading {heading}DATE"))
        }
    };
    let changelog = match content {
        Some(text) => text.to_owned(),
        None => String::from_utf8(git(stage, &["show", ":CHANGELOG.md"]).map_err(|_| missing())?)
            .map_err(|_| missing())?,
    };
    let mut lines = changelog.split_inclusive('\n');
    lines
        .find(|line| {
            (content.is_some() && line.trim_end() == format!("## [{version}]"))
                || line.trim_end().strip_prefix(&heading).is_some_and(|date| {
                    date.len() == 10 && publication_date(&format!("{date}T00:00:00Z")).is_ok()
                })
        })
        .ok_or_else(missing)?;
    let mut body: Vec<_> = lines
        .take_while(|line| !line.starts_with("## "))
        .filter(|line| {
            !line.trim_start().strip_prefix('[').is_some_and(|rest| {
                rest.split_once("]:")
                    .is_some_and(|(label, url)| !label.is_empty() && !url.trim().is_empty())
            })
        })
        .skip_while(|line| line.trim().is_empty())
        .collect();
    while body.last().is_some_and(|line| line.trim().is_empty()) {
        body.pop();
    }
    if body.is_empty() {
        if content.is_some() {
            return Err(refuse(&format!(
                "selected changelog requires non-empty body for heading {selected_heading}"
            )));
        }
        return Err(refuse(&format!(
            "CHANGELOG.md requires non-empty body for heading {heading}DATE"
        )));
    }
    Ok(format!("{name} {tag}\n\n{}", body.concat()))
}

fn create_public_tag(
    stage: &Path,
    tag: &str,
    commit: &str,
    author: (&str, &str),
    date: &str,
    message: &str,
) -> Result<(), CutError> {
    let output = crate::git_command(stage)
        .args([
            "-c",
            "tag.gpgsign=false",
            "tag",
            "--no-sign",
            "--annotate",
            "--cleanup=verbatim",
            "--message",
            message,
            "--",
            tag,
            commit,
        ])
        .env("GIT_COMMITTER_NAME", author.0)
        .env("GIT_COMMITTER_EMAIL", author.1)
        .env("GIT_COMMITTER_DATE", date)
        .output()?;
    if !output.status.success() {
        return Err(refuse("unsigned public tag creation failed"));
    }
    Ok(())
}

fn publication_message(
    public_tag: Option<&str>,
    message: Option<&str>,
) -> Result<String, CutError> {
    if let Some(message) = message {
        if message.trim().is_empty() || message.contains('\0') {
            return Err(refuse("message must be non-empty and contain no NUL"));
        }
        return Ok(format!("{}\n", message.trim_end_matches('\n')));
    }
    Ok(public_tag.map_or_else(
        || "feat(release): publish the source set\n".to_owned(),
        |name| format!("feat(release): publish {name}\n"),
    ))
}

fn create_commit(
    stage: &Path,
    tree: &str,
    parent: Option<&str>,
    message: &str,
    identity: &crate::SourceIdentity,
    author: (&str, &str),
    date: Option<&str>,
) -> Result<String, CutError> {
    let (name, email) = author;
    let mut command = crate::git_command(stage);
    command.args([
        "-c",
        "commit.gpgsign=false",
        "commit-tree",
        tree,
        "-m",
        message,
    ]);
    if let Some(parent) = parent {
        command.args(["-p", parent]);
    }
    for key in ["GIT_AUTHOR_NAME", "GIT_COMMITTER_NAME"] {
        command.env(key, name);
    }
    for key in ["GIT_AUTHOR_EMAIL", "GIT_COMMITTER_EMAIL"] {
        command.env(key, email);
    }
    for key in ["GIT_AUTHOR_DATE", "GIT_COMMITTER_DATE"] {
        command.env(
            key,
            date.map_or_else(|| format!("@{} +0000", identity.commit_time), str::to_owned),
        );
    }
    let output = command.output()?;
    if !output.status.success() {
        return Err(refuse("unsigned commit creation failed"));
    }
    let commit =
        crate::one_line(&output.stdout).ok_or_else(|| refuse("invalid commit identity"))?;
    git(stage, &["update-ref", "HEAD", &commit])?;
    Ok(commit)
}

pub fn select_source(
    request: &CutRequest<'_>,
    identity: &crate::SourceIdentity,
) -> Result<(Manifest, superloop_publication_profile::Selection), CutError> {
    let manifest_path = request
        .manifest
        .to_str()
        .filter(|path| safe_path(path))
        .ok_or_else(|| refuse("manifest must be source-relative"))?;
    let paths: Vec<_> = tree_entries(request.repository_root, &identity.commit)?
        .into_keys()
        .collect();
    if !paths.iter().any(|path| path == manifest_path) {
        return Err(refuse("manifest must be tracked at the tag"));
    }
    let manifest_bytes = git(
        request.repository_root,
        &["show", &format!("{}:{manifest_path}", identity.commit)],
    )?;
    let text =
        std::str::from_utf8(&manifest_bytes).map_err(|_| refuse("manifest must be UTF-8"))?;
    let manifest_value: toml::Value = toml::from_str(text)
        .map_err(|error| CutError(format!("manifest {manifest_path}: {error}")))?;
    let scoped = manifest_value.get("scope").is_some();
    let manifest = if scoped {
        Manifest::parse_scoped(text)
    } else {
        Manifest::parse(text)
    }
    .map_err(|error| {
        if scoped {
            CutError(format!(
                "manifest {manifest_path} field declaration path {manifest_path}: {error}"
            ))
        } else {
            CutError(format!("manifest {manifest_path}: {error}"))
        }
    })?;
    let selection = manifest.select(&paths);
    if !selection.issues.is_empty() {
        if scoped {
            return Err(CutError(
                selection
                    .issues
                    .iter()
                    .map(|issue| scoped_selection_issue(manifest_path, issue))
                    .collect::<Vec<_>>()
                    .join("; "),
            ));
        }
        return Err(CutError(selection.issues.join("; ")));
    }
    for (kind, path) in [
        ("code", &manifest.public.licence_code),
        ("documents", &manifest.public.licence_docs),
    ] {
        if !selection.included.contains(path) {
            if scoped {
                let field = if kind == "code" {
                    "public.licence_code"
                } else {
                    "public.licence_docs"
                };
                return Err(CutError(format!(
                    "manifest {manifest_path} field {field} path {path}: absent from selected publication"
                )));
            }
            return Err(CutError(format!(
                "{kind} licence {path} is absent from the public set; both licence files must be included before cutting"
            )));
        }
    }
    if !scoped && !selection.included.contains(&manifest.public.readme) {
        return Err(refuse("public README source is absent from the public set"));
    }
    if !scoped
        && (manifest.public.readme == manifest.public.licence_code
            || manifest.public.readme == manifest.public.licence_docs
            || manifest.public.readme == manifest_path)
    {
        return Err(refuse(
            "public README source must differ from manifest and licence paths",
        ));
    }
    Ok((manifest, selection))
}

fn scoped_selection_issue(manifest_path: &str, issue: &str) -> String {
    let field = if issue.starts_with("missing scope input:") {
        "scope.inputs"
    } else if issue.starts_with("missing scope package manifest:") {
        "scope.packages"
    } else if issue.starts_with("relocation ") {
        "relocations"
    } else if issue.starts_with("dead manifest row:") {
        "include/exclude.rows"
    } else {
        "selection"
    };
    let path = issue
        .split_once(": ")
        .map_or(manifest_path, |(_, path)| path);
    format!("manifest {manifest_path} field {field} path {path}: {issue}")
}

fn stage_tree(
    request: &CutRequest<'_>,
    stage: &Path,
    commit: &str,
    manifest: &Manifest,
    included: Vec<String>,
) -> Result<(usize, u64), CutError> {
    let projected = project_tree(request, commit, manifest, included)?;
    write_projection(stage, &projected)
}

pub type Projection = BTreeMap<String, (String, Vec<u8>)>;

pub fn project_tree(
    request: &CutRequest<'_>,
    commit: &str,
    manifest: &Manifest,
    included: Vec<String>,
) -> Result<Projection, CutError> {
    project_tree_with_policy(request, commit, manifest, included, None)
}

pub fn project_tree_with_policy(
    request: &CutRequest<'_>,
    commit: &str,
    manifest: &Manifest,
    included: Vec<String>,
    policy_bytes: Option<&[u8]>,
) -> Result<Projection, CutError> {
    if manifest.scope().is_some() {
        return project_shared_tree(request, commit, manifest, included);
    }
    let root = request.repository_root;
    let manifest_path = request.manifest;
    let burn_register = request.burn_register;
    let linter = request.linter;
    let entries = tree_entries(root, commit)?;
    let mut selected = BTreeMap::new();
    for path in included {
        let entry = entries
            .get(&path)
            .ok_or_else(|| refuse("tracked path missing from tag tree"))?;
        if !matches!(entry.0.as_str(), "100644" | "100755" | "120000") {
            return Err(refuse("unsupported public tree entry"));
        }
        selected.insert(path, entry.clone());
    }
    let readme_source = manifest.public.readme.as_str();
    for required in [
        manifest.public.licence_code.as_str(),
        manifest.public.licence_docs.as_str(),
        readme_source,
    ] {
        if !selected
            .get(required)
            .is_some_and(|(mode, _)| mode == "100644" || mode == "100755")
        {
            return Err(refuse(
                "both licence files and public README must be regular files",
            ));
        }
    }
    let readme = selected
        .get(readme_source)
        .cloned()
        .ok_or_else(|| refuse("missing public README"))?;
    if readme_source != "README.md" {
        selected.remove(readme_source);
        selected.insert("README.md".to_owned(), readme);
    }
    if manifest
        .public
        .unpublished
        .as_deref()
        .is_some_and(|path| Path::new(path) == manifest_path)
    {
        return Err(refuse("public.unpublished cannot replace the manifest"));
    }
    if manifest.public.unpublished.as_ref().is_some_and(|path| {
        selected
            .get(path)
            .is_some_and(|(mode, _)| !matches!(mode.as_str(), "100644" | "100755"))
    }) {
        return Err(refuse(
            "public.unpublished must replace a regular register file",
        ));
    }
    let generated = unpublished_register(
        root,
        commit,
        manifest,
        readme_source,
        selected.keys(),
        burn_register,
        linter,
    )?;
    for path in generated.keys() {
        selected
            .entry(path.clone())
            .or_insert_with(|| ("100644".into(), String::new()));
    }
    let contents = blobs(
        root,
        selected
            .iter()
            .filter(|(path, _)| !generated.contains_key(*path))
            .map(|(_, (_, object))| object),
        false,
    )?;
    let mut projected = BTreeMap::new();
    for (path, (mode, object)) in &selected {
        let content = match generated.get(path) {
            Some(content) => content.clone(),
            None => contents
                .get(object)
                .ok_or_else(|| refuse("missing selected blob"))?
                .clone(),
        };
        let content = if Path::new(path) == manifest_path {
            public_manifest(policy_bytes.unwrap_or(&content), selected.keys())?
        } else {
            content
        };
        projected.insert(path.clone(), (mode.clone(), content));
    }
    Ok(projected)
}

fn project_shared_tree(
    request: &CutRequest<'_>,
    commit: &str,
    manifest: &Manifest,
    included: Vec<String>,
) -> Result<Projection, CutError> {
    let manifest_path = request
        .manifest
        .to_str()
        .ok_or_else(|| refuse("manifest must be UTF-8"))?;
    let entries = tree_entries(request.repository_root, commit)?;
    let mut selected = BTreeMap::new();
    for source in included {
        let destination = manifest
            .relocations()
            .iter()
            .find(|row| row.source == source)
            .map_or(source.as_str(), |row| row.destination.as_str());
        if destination == "Cargo.toml" {
            return Err(CutError(format!(
                "manifest {manifest_path} field relocations path {destination}: generated root Cargo.toml must not be replaced"
            )));
        }
        let (mode, object) = entries.get(&source).ok_or_else(|| {
            CutError(format!(
                "manifest {manifest_path} field include path {source}: missing Git entry"
            ))
        })?;
        if mode == "120000" {
            return Err(CutError(format!(
                "manifest {manifest_path} field scope path {source}: symlink input is unsupported"
            )));
        }
        if !matches!(mode.as_str(), "100644" | "100755") {
            return Err(CutError(format!(
                "manifest {manifest_path} field include path {source}: unsupported Git mode {mode}"
            )));
        }
        if selected
            .insert(
                destination.to_owned(),
                (source.clone(), mode.clone(), object.clone()),
            )
            .is_some()
        {
            return Err(CutError(format!(
                "manifest {manifest_path} field relocations path {destination}: destination collision"
            )));
        }
    }
    check_shared_inputs(manifest_path, manifest, &selected)?;
    let contents = blobs(
        request.repository_root,
        selected.values().map(|(_, _, object)| object),
        false,
    )?;
    let mut projected = Projection::new();
    for (destination, (_, mode, object)) in selected {
        let bytes = contents
            .get(&object)
            .ok_or_else(|| refuse("missing selected blob"))?
            .clone();
        projected.insert(destination, (mode, bytes));
    }
    let source_root = git(
        request.repository_root,
        &["show", &format!("{commit}:Cargo.toml")],
    )
    .map_err(|_| {
        refuse("manifest Cargo.toml field workspace path Cargo.toml: source root is missing")
    })?;
    let root_text = std::str::from_utf8(&source_root).map_err(|_| {
        CutError(
            "manifest Cargo.toml field workspace path Cargo.toml: source root is not UTF-8".into(),
        )
    })?;
    let generated = shared_cargo_manifest(root_text, manifest, &projected)?;
    validate_shared_tag(manifest_path, request.tag, root_text)?;
    projected.insert(
        "Cargo.toml".into(),
        ("100644".into(), generated.into_bytes()),
    );
    projected.insert(
        "docs/shared-library-provenance.toml".into(),
        (
            "100644".into(),
            shared_provenance_bytes(request, commit, manifest_path, &entries)?,
        ),
    );
    let source_manifest = projected
        .get("public-set.toml")
        .ok_or_else(|| refuse("missing projected public-set.toml"))?
        .1
        .clone();
    let snapshot = public_manifest(&source_manifest, projected.keys())?;
    projected.insert("public-set.toml".into(), ("100644".into(), snapshot));
    Ok(projected)
}

fn shared_provenance_bytes(
    request: &CutRequest<'_>,
    commit: &str,
    manifest_path: &str,
    entries: &BTreeMap<String, (String, String)>,
) -> Result<Vec<u8>, CutError> {
    let source_tree = line(
        request.repository_root,
        &["rev-parse", &format!("{commit}^{{tree}}")],
    )?;
    let source_manifest_blob = entries
        .get(manifest_path)
        .ok_or_else(|| refuse("source manifest has no Git entry"))?
        .1
        .as_str();
    let provenance = SharedProvenance {
        tools_tag: request.tag,
        source_commit: commit,
        source_tree: &source_tree,
        source_manifest_path: manifest_path,
        source_manifest_blob,
        projection_definition: SHARED_PROJECTION_DEFINITION,
    };
    let fields = toml::to_string(&provenance)
        .map_err(|error| CutError(format!("shared provenance serialization failed: {error}")))?;
    let mut member = String::from(
        "# This records the source of this tree; it is not a signature. Verify that the signed tools tag named by `tools_tag` resolves to `source_commit`.\n",
    );
    member.push_str(&fields);
    Ok(member.into_bytes())
}

fn validate_shared_tag(manifest_path: &str, tag: &str, root_text: &str) -> Result<(), CutError> {
    let root: toml::Value = toml::from_str(root_text).map_err(|error| {
        CutError(format!(
            "manifest Cargo.toml field workspace.package.version path Cargo.toml: invalid source root: {error}"
        ))
    })?;
    let version = root
        .get("workspace")
        .and_then(|workspace| workspace.get("package"))
        .and_then(|package| package.get("version"))
        .and_then(toml::Value::as_str)
        .ok_or_else(|| {
            refuse("manifest Cargo.toml field workspace.package.version path Cargo.toml: missing version")
        })?;
    let parts: Vec<_> = version.split('.').collect();
    let canonical = parts.len() == 3
        && parts.iter().all(|part| {
            !part.is_empty()
                && part.bytes().all(|byte| byte.is_ascii_digit())
                && (part.len() == 1 || !part.starts_with('0'))
        });
    if !canonical || tag != format!("v{version}") {
        return Err(CutError(format!(
            "manifest {manifest_path} field tools_tag path Cargo.toml: scoped source tag {tag} must be vX.Y.Z matching workspace.package.version {version}"
        )));
    }
    Ok(())
}

fn check_shared_inputs(
    manifest_path: &str,
    manifest: &Manifest,
    selected: &BTreeMap<String, (String, String, String)>,
) -> Result<(), CutError> {
    for (field, source, destination) in [
        (
            "public.readme",
            manifest
                .relocations()
                .iter()
                .find(|row| row.destination == "README.md")
                .map_or("", |row| row.source.as_str()),
            "README.md",
        ),
        ("manifest", manifest_path, "public-set.toml"),
        (
            "public.licence_code",
            manifest.public.licence_code.as_str(),
            manifest.public.licence_code.as_str(),
        ),
        (
            "public.licence_docs",
            manifest.public.licence_docs.as_str(),
            manifest.public.licence_docs.as_str(),
        ),
    ] {
        if !selected
            .get(destination)
            .is_some_and(|(path, mode, _)| path == source && mode != "120000")
        {
            return Err(CutError(format!(
                "manifest {manifest_path} field {field} path {source}: must be selected as regular file and emitted at {destination}"
            )));
        }
    }
    if manifest.public.unpublished.is_some() {
        return Err(CutError(format!(
            "manifest {manifest_path} field public.unpublished path {}: unsupported for scoped projection",
            manifest.public.unpublished.as_deref().unwrap_or_default()
        )));
    }
    Ok(())
}

fn shared_cargo_manifest(
    source: &str,
    manifest: &Manifest,
    projected: &Projection,
) -> Result<String, CutError> {
    let root: toml::Value = toml::from_str(source).map_err(|error| {
        CutError(format!(
            "manifest Cargo.toml field workspace path Cargo.toml: {error}"
        ))
    })?;
    let workspace = checked_source_workspace(&root)?;
    let workspace_package = workspace.get("package").and_then(toml::Value::as_table);
    let dependencies = workspace
        .get("dependencies")
        .and_then(toml::Value::as_table);
    let scope = manifest
        .scope()
        .ok_or_else(|| refuse("missing scoped manifest"))?;
    let mut members = scope.packages.clone();
    members.sort();
    let mut inherited = BTreeSet::new();
    for member in &members {
        let path = format!("{member}/Cargo.toml");
        let bytes = projected.get(&path).ok_or_else(|| {
            CutError(format!(
                "manifest {path} field package path {path}: selected member manifest is missing"
            ))
        })?;
        if bytes.0 != "100644" && bytes.0 != "100755" {
            return Err(CutError(format!(
                "manifest {path} field package path {path}: member manifest must be regular"
            )));
        }
        let text = std::str::from_utf8(&bytes.1).map_err(|_| {
            CutError(format!(
                "manifest {path} field package path {path}: not UTF-8"
            ))
        })?;
        let member_manifest: toml::Value = toml::from_str(text).map_err(|error| {
            CutError(format!(
                "manifest {path} field package path {path}: {error}"
            ))
        })?;
        check_member_manifest(
            &path,
            &member_manifest,
            workspace_package,
            workspace.get("lints").is_some(),
            projected,
            &members,
            &mut inherited,
        )?;
    }
    check_projected_manifests(&members, projected)?;
    for field in ["readme", "license-file"] {
        if let Some(value) = workspace_package.and_then(|table| table.get(field)) {
            let path = value.as_str().ok_or_else(|| {
                CutError(format!("manifest Cargo.toml field workspace.package.{field} path Cargo.toml: unsupported value"))
            })?;
            check_projected_file(
                "Cargo.toml",
                &format!("workspace.package.{field}"),
                "",
                path,
                projected,
            )?;
        }
    }
    let mut retained = BTreeMap::new();
    for name in inherited {
        let field = format!("workspace.dependencies.{name}");
        let declaration = dependencies
            .and_then(|table| table.get(&name))
            .ok_or_else(|| {
                CutError(format!(
                    "manifest Cargo.toml field {field} dependency {name}: missing inherited value"
                ))
            })?;
        check_dependency(
            "Cargo.toml",
            &field,
            declaration,
            "",
            projected,
            &members,
            None,
        )?;
        retained.insert(name, declaration);
    }
    let generated = render_shared_cargo(source, workspace, members, &retained)?;
    toml::from_str::<toml::Value>(&generated).map_err(|error| {
        CutError(format!(
            "manifest Cargo.toml field workspace path Cargo.toml: generated manifest is invalid: {error}"
        ))
    })?;
    Ok(generated)
}

fn check_projected_manifests(members: &[String], projected: &Projection) -> Result<(), CutError> {
    let member_manifests: BTreeSet<_> = members
        .iter()
        .map(|member| format!("{member}/Cargo.toml"))
        .collect();
    for path in projected.keys() {
        if path.rsplit('/').next() == Some("Cargo.toml") && !member_manifests.contains(path) {
            return Err(CutError(format!(
                "manifest {path} field workspace.members path {path}: projected manifest is outside selected members"
            )));
        }
    }
    Ok(())
}

fn checked_source_workspace(
    root: &toml::Value,
) -> Result<&toml::map::Map<String, toml::Value>, CutError> {
    for field in ["patch", "replace"] {
        if root.get(field).is_some() {
            return Err(CutError(format!(
                "manifest Cargo.toml field {field} path Cargo.toml: unsupported resolution-affecting table"
            )));
        }
    }
    let workspace = root
        .get("workspace")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| {
            refuse("manifest Cargo.toml field workspace path Cargo.toml: missing table")
        })?;
    for field in ["exclude", "default-members"] {
        if workspace.contains_key(field) {
            return Err(CutError(format!(
                "manifest Cargo.toml field workspace.{field} path Cargo.toml: unsupported resolution-affecting form"
            )));
        }
    }
    Ok(workspace)
}

fn render_shared_cargo(
    source: &str,
    workspace: &toml::map::Map<String, toml::Value>,
    members: Vec<String>,
    retained: &BTreeMap<String, &toml::Value>,
) -> Result<String, CutError> {
    let resolver = workspace
        .get("resolver")
        .and_then(toml::Value::as_str)
        .ok_or_else(|| {
            refuse("manifest Cargo.toml field workspace.resolver path Cargo.toml: missing string")
        })?;
    let package_text = raw_cargo_sections(source, "workspace.package");
    let workspace_package = workspace.get("package").and_then(toml::Value::as_table);
    if workspace_package.is_some() && package_text.is_empty() {
        return Err(refuse(
            "manifest Cargo.toml field workspace.package path Cargo.toml: unsupported table form",
        ));
    }
    let lints_text = raw_cargo_sections(source, "workspace.lints");
    if workspace.get("lints").is_some() && lints_text.is_empty() {
        return Err(refuse(
            "manifest Cargo.toml field workspace.lints path Cargo.toml: unsupported table form",
        ));
    }
    let mut generated =
        String::from("# Generated from the selected tools workspace.\n[workspace]\nmembers = [\n");
    for member in members {
        writeln!(&mut generated, "    {member:?},").expect("writing to String cannot fail");
    }
    write!(&mut generated, "]\nresolver = {resolver:?}\n\n")
        .expect("writing to String cannot fail");
    generated.push_str(&package_text);
    if !package_text.ends_with('\n') && !package_text.is_empty() {
        generated.push('\n');
    }
    if !retained.is_empty() {
        generated.push_str("\n[workspace.dependencies]\n");
        generated.push_str(&raw_inherited_dependencies(source, retained)?);
    }
    generated.push('\n');
    generated.push_str(&lints_text);
    Ok(generated)
}

fn raw_inherited_dependencies(
    source: &str,
    retained: &BTreeMap<String, &toml::Value>,
) -> Result<String, CutError> {
    let section = raw_cargo_sections(source, "workspace.dependencies");
    let mut declarations = BTreeMap::new();
    let mut current = None;
    let mut bytes = String::new();
    for line in section.split_inclusive('\n').skip(1) {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            return Err(refuse(
                "manifest Cargo.toml field workspace.dependencies path Cargo.toml: unsupported table-form dependency",
            ));
        }
        if !line.starts_with(char::is_whitespace)
            && !trimmed.starts_with('#')
            && let Some((key, _)) = line.split_once('=')
        {
            if let Some(name) = current.take() {
                declarations.insert(name, std::mem::take(&mut bytes));
            }
            current = Some(key.trim().trim_matches('"').to_owned());
        }
        if current.is_some() {
            bytes.push_str(line);
        }
    }
    if let Some(name) = current {
        declarations.insert(name, bytes);
    }
    let mut result = String::new();
    for name in retained.keys() {
        let declaration = declarations.get(name).ok_or_else(|| {
            CutError(format!("manifest Cargo.toml field workspace.dependencies.{name} dependency {name}: unsupported declaration form"))
        })?;
        result.push_str(declaration.trim_end_matches('\n'));
        result.push('\n');
    }
    Ok(result)
}

fn raw_cargo_sections(source: &str, name: &str) -> String {
    let mut selected = false;
    let mut result = String::new();
    for line in source.split_inclusive('\n') {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            let heading = trimmed.trim_start_matches('[').trim_end_matches(']');
            selected = heading == name
                || heading
                    .strip_prefix(name)
                    .is_some_and(|suffix| suffix.starts_with('.'));
        }
        if selected {
            result.push_str(line);
        }
    }
    result
}

fn check_member_manifest(
    path: &str,
    value: &toml::Value,
    workspace_package: Option<&toml::map::Map<String, toml::Value>>,
    has_workspace_lints: bool,
    projected: &Projection,
    members: &[String],
    inherited: &mut BTreeSet<String>,
) -> Result<(), CutError> {
    for field in ["patch", "replace", "workspace", "profile"] {
        if value.get(field).is_some() {
            return Err(CutError(format!(
                "manifest {path} field {field} path {path}: unsupported resolution-affecting form"
            )));
        }
    }
    let base = path
        .strip_suffix("/Cargo.toml")
        .ok_or_else(|| refuse("invalid member path"))?;
    let package = value
        .get("package")
        .and_then(toml::Value::as_table)
        .ok_or_else(|| {
            CutError(format!(
                "manifest {path} field package path {path}: missing table"
            ))
        })?;
    if package.contains_key("workspace") {
        return Err(CutError(format!(
            "manifest {path} field package.workspace path {path}: unsupported workspace override"
        )));
    }
    for (field, declaration) in package {
        if let Some(inherit) = declaration.get("workspace") {
            if inherit.as_bool() != Some(true) {
                return Err(CutError(format!(
                    "manifest {path} field package.{field}.workspace path {field}: unsupported inheritance value"
                )));
            }
            if workspace_package
                .and_then(|table| table.get(field))
                .is_none()
            {
                return Err(CutError(format!(
                    "manifest {path} field package.{field} path {field}: missing inherited value"
                )));
            }
        }
    }
    if let Some(inherit) = value.get("lints").and_then(|lints| lints.get("workspace"))
        && (inherit.as_bool() != Some(true) || !has_workspace_lints)
    {
        return Err(CutError(format!(
            "manifest {path} field lints.workspace path {path}: unsupported or missing inherited value"
        )));
    }
    check_member_files(path, value, package, workspace_package, base, projected)?;
    check_dependency_group(path, value, "", base, projected, members, inherited)?;
    if let Some(targets) = value.get("target") {
        let targets = targets.as_table().ok_or_else(|| {
            CutError(format!(
                "manifest {path} field target path {path}: unsupported target form"
            ))
        })?;
        for (target, declaration) in targets {
            check_dependency_group(
                path,
                declaration,
                &format!("target.{target}."),
                base,
                projected,
                members,
                inherited,
            )?;
        }
    }
    Ok(())
}

fn check_member_files(
    path: &str,
    value: &toml::Value,
    package: &toml::map::Map<String, toml::Value>,
    workspace_package: Option<&toml::map::Map<String, toml::Value>>,
    base: &str,
    projected: &Projection,
) -> Result<(), CutError> {
    for field in ["readme", "license-file", "build"] {
        if let Some(declaration) = package.get(field) {
            if let Some(local) = declaration.as_str() {
                check_projected_file(path, &format!("package.{field}"), base, local, projected)?;
            } else if declaration.as_bool() == Some(false) && field != "license-file" {
                // Cargo disables the default README or build script with false.
            } else if declaration.get("workspace").and_then(toml::Value::as_bool) == Some(true)
                && field != "build"
            {
                if workspace_package
                    .and_then(|table| table.get(field))
                    .is_none()
                {
                    return Err(CutError(format!(
                        "manifest {path} field package.{field} path {field}: missing inherited value"
                    )));
                }
            } else {
                return Err(CutError(format!(
                    "manifest {path} field package.{field} path {field}: unsupported value"
                )));
            }
        }
    }
    for field in ["lib", "bin", "example", "test", "bench"] {
        if let Some(targets) = value.get(field) {
            let entries: Vec<_> = if let Some(table) = targets.as_table() {
                vec![table]
            } else if let Some(array) = targets.as_array() {
                if array.iter().any(|entry| !entry.is_table()) {
                    return Err(CutError(format!(
                        "manifest {path} field {field} path {path}: unsupported target form"
                    )));
                }
                array.iter().filter_map(toml::Value::as_table).collect()
            } else {
                Vec::new()
            };
            if entries.is_empty() {
                return Err(CutError(format!(
                    "manifest {path} field {field} path {path}: unsupported target form"
                )));
            }
            for entry in entries {
                if let Some(target_path) = entry.get("path") {
                    let local = target_path.as_str().ok_or_else(|| {
                        CutError(format!(
                            "manifest {path} field {field}.path path {path}: expected string"
                        ))
                    })?;
                    check_projected_file(path, &format!("{field}.path"), base, local, projected)?;
                }
            }
        }
    }
    Ok(())
}

fn check_dependency_group(
    manifest: &str,
    value: &toml::Value,
    prefix: &str,
    base: &str,
    projected: &Projection,
    members: &[String],
    inherited: &mut BTreeSet<String>,
) -> Result<(), CutError> {
    for table_name in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(dependencies) = value.get(table_name) {
            let table = dependencies.as_table().ok_or_else(|| {
                CutError(format!("manifest {manifest} field {prefix}{table_name} path {manifest}: unsupported dependency table"))
            })?;
            for (name, declaration) in table {
                let field = format!("{prefix}{table_name}.{name}");
                check_dependency(
                    manifest,
                    &field,
                    declaration,
                    base,
                    projected,
                    members,
                    Some(&mut *inherited),
                )?;
            }
        }
    }
    Ok(())
}

fn check_dependency(
    manifest: &str,
    field: &str,
    declaration: &toml::Value,
    base: &str,
    projected: &Projection,
    members: &[String],
    inherited: Option<&mut BTreeSet<String>>,
) -> Result<(), CutError> {
    let name = field.rsplit('.').next().unwrap_or(field);
    if declaration.as_str().is_some() {
        return Ok(());
    }
    let table = declaration.as_table().ok_or_else(|| {
        CutError(format!(
            "manifest {manifest} field {field} dependency {name}: unsupported declaration"
        ))
    })?;
    check_dependency_shape(manifest, field, name, table)?;
    if table.get("workspace").and_then(toml::Value::as_bool) == Some(true) {
        if ["path", "git", "registry", "version", "branch", "tag", "rev"]
            .iter()
            .any(|key| table.contains_key(*key))
        {
            return Err(CutError(format!(
                "manifest {manifest} field {field} dependency {name}: unsupported workspace source override"
            )));
        }
        let set = inherited.ok_or_else(|| {
            CutError(format!("manifest {manifest} field {field} dependency {name}: recursive workspace inheritance"))
        })?;
        set.insert(name.to_owned());
    } else if table.contains_key("workspace") {
        return Err(CutError(format!(
            "manifest {manifest} field {field} dependency {name}: unsupported workspace value"
        )));
    }
    if let Some(path) = table.get("path") {
        let local = path.as_str().ok_or_else(|| {
            CutError(format!(
                "manifest {manifest} field {field}.path dependency {name}: expected string"
            ))
        })?;
        let directory = resolved_local_path(manifest, &format!("{field}.path"), base, local)?;
        let target = format!("{directory}/Cargo.toml");
        if !members.iter().any(|member| member == &directory)
            || !projected
                .get(&target)
                .is_some_and(|(mode, _)| mode == "100644" || mode == "100755")
        {
            let reason = if directory.starts_with("packages/") {
                "unselected in-tree package"
            } else {
                "missing local package"
            };
            return Err(CutError(format!(
                "manifest {manifest} field {field}.path dependency {name} path {local}: {reason} at {target}"
            )));
        }
    }
    Ok(())
}

fn check_dependency_shape(
    manifest: &str,
    field: &str,
    name: &str,
    table: &toml::map::Map<String, toml::Value>,
) -> Result<(), CutError> {
    for (key, value) in table {
        if ![
            "version",
            "path",
            "git",
            "branch",
            "tag",
            "rev",
            "features",
            "optional",
            "default-features",
            "package",
            "registry",
            "workspace",
        ]
        .contains(&key.as_str())
        {
            return Err(CutError(format!(
                "manifest {manifest} field {field}.{key} dependency {name}: unsupported resolution-affecting form"
            )));
        }
        let valid = match key.as_str() {
            "features" => value
                .as_array()
                .is_some_and(|items| items.iter().all(|item| item.as_str().is_some())),
            "optional" | "default-features" | "workspace" => value.as_bool().is_some(),
            _ => value.as_str().is_some(),
        };
        if !valid {
            return Err(CutError(format!(
                "manifest {manifest} field {field}.{key} dependency {name}: unsupported value"
            )));
        }
    }
    let source_count = ["path", "git", "registry"]
        .iter()
        .filter(|key| table.contains_key(**key))
        .count();
    if source_count > 1 {
        return Err(CutError(format!(
            "manifest {manifest} field {field} dependency {name}: conflicting dependency sources"
        )));
    }
    if source_count == 0 && !table.contains_key("version") && !table.contains_key("workspace") {
        return Err(CutError(format!(
            "manifest {manifest} field {field} dependency {name}: missing dependency source"
        )));
    }
    if ["branch", "tag", "rev"]
        .iter()
        .any(|key| table.contains_key(*key))
        && !table.contains_key("git")
    {
        return Err(CutError(format!(
            "manifest {manifest} field {field} dependency {name}: Git selector without git source"
        )));
    }
    Ok(())
}

fn check_projected_file(
    manifest: &str,
    field: &str,
    base: &str,
    local: &str,
    projected: &Projection,
) -> Result<(), CutError> {
    let path = resolved_local_path(manifest, field, base, local)?;
    if !projected
        .get(&path)
        .is_some_and(|(mode, _)| mode == "100644" || mode == "100755")
    {
        return Err(CutError(format!(
            "manifest {manifest} field {field} path {local}: missing regular file at {path}"
        )));
    }
    Ok(())
}

fn resolved_local_path(
    manifest: &str,
    field: &str,
    base: &str,
    local: &str,
) -> Result<String, CutError> {
    if local.is_empty() || local.starts_with('/') || local.contains(['\\', '\0', '\n', '\r']) {
        return Err(CutError(format!(
            "manifest {manifest} field {field} path {local}: unsafe local path"
        )));
    }
    let mut parts: Vec<_> = base.split('/').filter(|part| !part.is_empty()).collect();
    for part in local.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() {
                    return Err(CutError(format!(
                        "manifest {manifest} field {field} path {local}: escapes projected root"
                    )));
                }
            }
            name if name.eq_ignore_ascii_case(".git") => {
                return Err(CutError(format!(
                    "manifest {manifest} field {field} path {local}: enters Git metadata"
                )));
            }
            name => parts.push(name),
        }
    }
    if parts.is_empty() {
        return Err(CutError(format!(
            "manifest {manifest} field {field} path {local}: resolves to projected root"
        )));
    }
    Ok(parts.join("/"))
}

// A regular-file input avoids a pipe deadlock when Git emits output while reading
// a large request. Command::output drains both output streams concurrently.
fn batch_git(root: &Path, args: &[&str], input: &[u8]) -> Result<Vec<u8>, CutError> {
    batch_git_command(crate::git_command(root), args, input)
}

fn batch_git_command(
    mut command: Command,
    args: &[&str],
    input: &[u8],
) -> Result<Vec<u8>, CutError> {
    use std::io::{Seek as _, Write as _};
    let mut request = tempfile::tempfile()?;
    request.write_all(input)?;
    request.rewind()?;
    let output = command
        .args(["-c", "core.hooksPath=/dev/null"])
        .args(args)
        .stdin(request)
        .output()?;
    if !output.status.success() {
        return Err(refuse("git operation failed"));
    }
    Ok(output.stdout)
}

pub fn blobs<'a>(
    root: &Path,
    objects: impl Iterator<Item = &'a String>,
    ignore_replacements: bool,
) -> Result<BTreeMap<String, Vec<u8>>, CutError> {
    let objects: std::collections::BTreeSet<_> = objects.collect();
    if objects.is_empty() {
        return Ok(BTreeMap::new());
    }
    let mut request = String::new();
    for object in &objects {
        request.push_str(object);
        request.push('\n');
    }
    let mut command = crate::git_command(root);
    if ignore_replacements {
        command
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_NO_REPLACE_OBJECTS", "1");
    }
    let output = batch_git_command(command, &["cat-file", "--batch"], request.as_bytes())?;
    let mut remaining = output.as_slice();
    let mut result = BTreeMap::new();
    for object in objects {
        let end = remaining
            .iter()
            .position(|byte| *byte == b'\n')
            .ok_or_else(|| refuse("missing batch blob header"))?;
        let header = std::str::from_utf8(&remaining[..end])
            .map_err(|_| refuse("invalid batch blob header"))?;
        let fields: Vec<_> = header.split(' ').collect();
        let [actual, "blob", size] = fields.as_slice() else {
            return Err(refuse("invalid batch blob type"));
        };
        if *actual != object {
            return Err(refuse("unexpected batch blob identity"));
        }
        let size: usize = size
            .parse()
            .map_err(|_| refuse("invalid batch blob size"))?;
        remaining = &remaining[end + 1..];
        if remaining.get(size) != Some(&b'\n') {
            return Err(refuse("truncated batch blob"));
        }
        result.insert(object.clone(), remaining[..size].to_vec());
        remaining = &remaining[size + 1..];
    }
    if !remaining.is_empty() {
        return Err(refuse("unexpected batch blob bytes"));
    }
    Ok(result)
}

fn quoted_git_path(path: &str) -> String {
    use std::fmt::Write as _;
    let mut quoted = String::from("\"");
    for byte in path.bytes() {
        match byte {
            b'"' => quoted.push_str("\\\""),
            b'\\' => quoted.push_str("\\\\"),
            32..=126 => quoted.push(char::from(byte)),
            _ => write!(quoted, "\\{byte:03o}").expect("writing to a string"),
        }
    }
    quoted.push('"');
    quoted
}

pub fn write_projection(stage: &Path, projected: &Projection) -> Result<(usize, u64), CutError> {
    use std::io::Write as _;
    if projected.is_empty() {
        return Ok((0, 0));
    }
    let mut bytes = 0;
    let mut paths = String::new();
    for (path, (_, content)) in projected {
        bytes += content.len() as u64;
        let target = stage.join(path);
        fs::create_dir_all(crate::usable_parent(&target))?;
        // Hash regular staging bytes without Git filters, then restore link/mode semantics.
        fs::write(&target, content)?;
        paths.push_str(&quoted_git_path(path));
        paths.push('\n');
    }
    let hashes = batch_git(
        stage,
        &["hash-object", "-w", "--no-filters", "--stdin-paths"],
        paths.as_bytes(),
    )?;
    let hashes = std::str::from_utf8(&hashes).map_err(|_| refuse("invalid git response"))?;
    let hashes: Vec<_> = hashes.lines().collect();
    if hashes.len() != projected.len()
        || hashes.iter().any(|hash| {
            !matches!(hash.len(), 40 | 64) || !hash.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
    {
        return Err(refuse("invalid git response"));
    }
    let mut index = Vec::new();
    for ((path, (mode, _)), object) in projected.iter().zip(hashes) {
        write!(index, "{mode} {object}\t{path}\0")?;
    }
    batch_git(stage, &["update-index", "-z", "--index-info"], &index)?;
    for (path, (mode, content)) in projected {
        let target = stage.join(path);
        if mode == "120000" {
            fs::remove_file(&target)?;
            symlink(std::ffi::OsStr::from_bytes(content), &target)?;
        } else {
            fs::set_permissions(
                &target,
                fs::Permissions::from_mode(if mode == "100755" { 0o755 } else { 0o644 }),
            )?;
        }
    }
    Ok((projected.len(), bytes))
}

#[derive(Serialize, PartialEq, Eq, PartialOrd, Ord)]
struct UnpublishedLabel {
    label: String,
    owner: String,
    path_class: String,
}

#[derive(Serialize)]
struct UnpublishedLabels {
    namespace: String,
    version: [u64; 3],
    labels: Vec<UnpublishedLabel>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CitationSites {
    // The current citation protocol requires identity. A null artifact digest
    // remains valid: this reader consumes citations, not an artifact pin.
    #[serde(rename = "identity")]
    _identity: CitationBuildIdentity,
    #[serde(rename = "runtime")]
    _runtime: Option<CitationRuntimeEvidence>,
    namespace: String,
    version: [u64; 3],
    sites: Vec<CitationSite>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)] // Deserializing all fields validates the existing wire shape.
struct CitationBuildIdentity {
    schema: u32,
    repository: String,
    version: String,
    source_commit: Option<String>,
    source_tree: Option<String>,
    source_state: String,
    release_tag: Option<String>,
    artifact_sha256: Option<String>,
    digest_absence: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)] // The reader validates the runtime evidence shape.
struct CitationRuntimeEvidence {
    python: CitationPythonRuntime,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)] // The reader validates the interpreter evidence shape.
struct CitationPythonRuntime {
    implementation: String,
    version: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CitationSite {
    citing_path: String,
    target_path: String,
    surface: CitationSurface,
    label: String,
    owner: String,
    path_class: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum CitationSurface {
    Document,
    Code,
    Imported,
    Unpublished,
}

#[derive(Debug)]
struct CitationFailure {
    reason: String,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

const CITATION_LINTER_TIMEOUT: Duration = Duration::from_secs(120);

fn citation_output(mut child: Child, bound: Duration) -> Result<Output, CitationFailure> {
    let started = Instant::now();
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let result = (|| {
        let mut out = child.stdout.take().ok_or("citation stdout unavailable")?;
        let mut err = child.stderr.take().ok_or("citation stderr unavailable")?;
        fcntl(&out, FcntlArg::F_SETFL(OFlag::O_NONBLOCK))
            .map_err(|_| "citation stdout could not be made nonblocking")?;
        fcntl(&err, FcntlArg::F_SETFL(OFlag::O_NONBLOCK))
            .map_err(|_| "citation stderr could not be made nonblocking")?;
        let mut out_done = false;
        let mut err_done = false;
        loop {
            if started.elapsed() >= bound {
                return Err(format!(
                    "citation-sites linter timed out after {} s",
                    bound.as_secs_f64()
                ));
            }
            let previous = stdout.len() + stderr.len();
            out_done |= citation_chunk(&mut out, &mut stdout)?;
            err_done |= citation_chunk(&mut err, &mut stderr)?;
            // Keep the leader unreaped until both streams close: its PID continues
            // to identify this process group if a descendant holds a pipe open.
            if out_done
                && err_done
                && let Some(status) = child.try_wait().map_err(|_| "citation wait failed")?
            {
                return Ok(status);
            }
            if previous == stdout.len() + stderr.len() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    })();
    match result {
        Ok(status) => Ok(Output {
            status,
            stdout,
            stderr,
        }),
        Err(reason) => {
            let _killed = killpg(Pid::from_raw(child.id().cast_signed()), Signal::SIGKILL);
            let _reaped = child.wait();
            Err(CitationFailure {
                reason,
                stdout,
                stderr,
            })
        }
    }
}

fn citation_chunk(reader: &mut impl io::Read, bytes: &mut Vec<u8>) -> Result<bool, String> {
    let mut chunk = [0; 8192];
    match reader.read(&mut chunk) {
        Ok(0) => Ok(true),
        Ok(count) => {
            bytes.extend_from_slice(&chunk[..count]);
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
        Err(_) => Err("citation stream read failed".into()),
    }
}

fn resolved_sites(
    root: &Path,
    commit: &str,
    linter: Option<&Path>,
    bound: Duration,
    #[cfg(test)] ready_marker: Option<&Path>,
) -> Result<CitationSites, CutError> {
    let linter = linter.ok_or_else(|| refuse("unpublished labels require --linter"))?;
    let linter =
        fs::canonicalize(linter).map_err(|_| refuse("unreadable citation-sites linter"))?;
    let scratch = historical_tree(root, commit)?;
    let child = Command::new(linter)
        .arg("citation-sites")
        .arg("--root")
        .arg(scratch.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|_| refuse("citation-sites linter could not run"))?;
    #[cfg(test)]
    let mut child = child;
    #[cfg(test)]
    if let Some(marker) = ready_marker {
        let started = Instant::now();
        while !marker.exists() {
            if started.elapsed() >= Duration::from_secs(120) {
                let _killed = killpg(Pid::from_raw(child.id().cast_signed()), Signal::SIGKILL);
                let _reaped = child.wait();
                return Err(refuse("citation fixture did not become ready"));
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    let output = match citation_output(child, bound) {
        Ok(output) if output.status.success() => output,
        result => {
            let (reason, stdout, stderr) = match result {
                Ok(output) => (
                    "citation-sites linter refused".to_owned(),
                    output.stdout,
                    output.stderr,
                ),
                Err(failure) => (failure.reason, failure.stdout, failure.stderr),
            };
            let retained = scratch.keep();
            fs::write(retained.join("citation-sites.stdout"), stdout)?;
            fs::write(retained.join("citation-sites.stderr"), stderr)?;
            return Err(refuse(&format!(
                "{reason}; diagnostic scratch={}",
                retained.display()
            )));
        }
    };
    let report: CitationSites = serde_json::from_slice(&output.stdout)
        .map_err(|_| refuse("invalid citation-sites JSON"))?;
    if report.namespace != "class.linter.citation-sites" || report.version != [1, 0, 0] {
        return Err(refuse("unknown citation-sites protocol"));
    }
    Ok(report)
}

fn unpublished_register<'a>(
    root: &Path,
    commit: &str,
    manifest: &Manifest,
    readme_source: &str,
    included: impl Iterator<Item = &'a String>,
    burn_register: Option<&Path>,
    linter: Option<&Path>,
) -> Result<BTreeMap<String, Vec<u8>>, CutError> {
    let mut included: std::collections::BTreeSet<_> = included.cloned().collect();
    // The root's public text is read from this source before it is consumed.
    included.remove("README.md");
    included.insert(readme_source.to_owned());
    let mut generated = BTreeMap::new();
    if !included.contains(".linter/owners.toml") {
        if manifest.public.unpublished.is_some() {
            return Err(refuse(
                "public.unpublished requires a selected owner snapshot",
            ));
        }
        return Ok(generated);
    }
    if manifest.public.unpublished.is_none() {
        let content = git(root, &["show", &format!("{commit}:.linter/owners.toml")])?;
        let owners: toml::Value = toml::from_str(
            std::str::from_utf8(&content).map_err(|_| refuse("owners must be UTF-8"))?,
        )
        .map_err(|error| CutError(error.to_string()))?;
        if owners.get("unpublished").is_some() {
            return Err(refuse(
                "owner snapshot unpublished field requires public.unpublished",
            ));
        }
    }
    let register_input = manifest
        .public
        .unpublished
        .as_deref()
        .map(|path| cut_burn_register(root, burn_register).map(|burn| (path, burn)))
        .transpose()?;
    let sites = resolved_sites(
        root,
        commit,
        linter,
        CITATION_LINTER_TIMEOUT,
        #[cfg(test)]
        None,
    )?;
    let mut labels = std::collections::BTreeSet::new();
    for site in sites.sites {
        if !included.contains(&site.citing_path) {
            continue;
        }
        let class = match site.surface {
            CitationSurface::Unpublished => Some(
                site.path_class
                    .ok_or_else(|| refuse("unpublished site has no path class"))?,
            ),
            CitationSurface::Document => manifest
                .excluded_class(&site.target_path)
                .map(str::to_owned),
            CitationSurface::Code | CitationSurface::Imported => None,
        };
        if let Some(path_class) = class {
            if !safe_path(path_class.trim_end_matches('/')) {
                return Err(refuse("invalid unpublished path class"));
            }
            labels.insert(UnpublishedLabel {
                label: site.label,
                owner: site.owner,
                path_class,
            });
        }
    }
    let Some((register, burn)) = register_input else {
        if !labels.is_empty() {
            return Err(refuse(
                "excluded-definition citations require public.unpublished",
            ));
        }
        return Ok(generated);
    };
    if included.iter().any(|path| {
        path.strip_prefix(register)
            .is_some_and(|suffix| suffix.starts_with('/'))
            || register
                .strip_prefix(path.as_str())
                .is_some_and(|suffix| suffix.starts_with('/'))
    }) {
        return Err(refuse("public.unpublished conflicts with a selected path"));
    }
    let owners = public_owners(root, commit, register, included.contains(register))?;
    let document = UnpublishedLabels {
        namespace: "class.linter.unpublished-labels".to_owned(),
        version: [1, 0, 0],
        labels: labels.into_iter().collect(),
    };
    let content = toml::to_string(&document).map_err(|error| CutError(error.to_string()))?;
    guard_unpublished(&document, &burn)?;
    generated.insert(register.to_owned(), content.into_bytes());
    generated.insert(".linter/owners.toml".to_owned(), owners);
    Ok(generated)
}

fn public_owners(
    root: &Path,
    commit: &str,
    register: &str,
    replaces_selected: bool,
) -> Result<Vec<u8>, CutError> {
    let content = git(root, &["show", &format!("{commit}:.linter/owners.toml")])?;
    let mut owners: toml::Value =
        toml::from_str(std::str::from_utf8(&content).map_err(|_| refuse("owners must be UTF-8"))?)
            .map_err(|error| CutError(error.to_string()))?;
    let table = owners
        .as_table_mut()
        .ok_or_else(|| refuse("owner snapshot must be a table"))?;
    if replaces_selected && table.get("unpublished").and_then(toml::Value::as_str) != Some(register)
    {
        return Err(refuse(
            "public.unpublished would overwrite a selected non-register file",
        ));
    }
    let mut envelope = BTreeMap::new();
    for key in ["namespace", "version"] {
        envelope.insert(
            key,
            table
                .remove(key)
                .ok_or_else(|| refuse("owner snapshot envelope missing"))?,
        );
    }
    table.insert(
        "unpublished".to_owned(),
        toml::Value::String(register.to_owned()),
    );
    let mut content = toml::to_string(&envelope).map_err(|error| CutError(error.to_string()))?;
    content.push_str(&toml::to_string(table).map_err(|error| CutError(error.to_string()))?);
    Ok(content.into_bytes())
}

pub fn cut_burn_register(
    root: &Path,
    path: Option<&Path>,
) -> Result<crate::BurnDocument, CutError> {
    let path = path.ok_or_else(|| refuse("unpublished labels require --burn-register"))?;
    let path =
        fs::canonicalize(path).map_err(|_| refuse("unreadable unpublished-label burn register"))?;
    if path.starts_with(fs::canonicalize(root)?) {
        return Err(refuse(
            "unpublished-label burn register must stay outside the source tree",
        ));
    }
    let text = fs::read_to_string(path)
        .map_err(|_| refuse("unreadable unpublished-label burn register"))?;
    let document: crate::BurnDocument =
        toml::from_str(&text).map_err(|_| refuse("invalid unpublished-label burn register"))?;
    if document.values.is_empty()
        || document
            .values
            .iter()
            .any(|row| row.value.trim().is_empty())
    {
        return Err(refuse(
            "unpublished-label burn register must contain non-empty values",
        ));
    }
    Ok(document)
}

/// Audit each entry field with the same literal matcher as the build census.
fn guard_unpublished(
    document: &UnpublishedLabels,
    burn: &crate::BurnDocument,
) -> Result<(), CutError> {
    use superloop_byte_match::find_offsets;

    for (position, entry) in document.labels.iter().enumerate() {
        for (field, content) in [
            ("label", &entry.label),
            ("owner", &entry.owner),
            ("path_class", &entry.path_class),
        ] {
            let content = content.to_lowercase();
            for value in &burn.values {
                let needle = value.value.to_lowercase();
                let identifier = matches!(value.mode, crate::BurnMatch::Identifier);
                if find_offsets(content.as_bytes(), needle.as_bytes(), identifier)
                    .next()
                    .is_some()
                {
                    // Even a non-matching fragment can disclose a private value in context.
                    let label = entry.label.to_lowercase();
                    let private_label = burn.values.iter().any(|value| {
                        find_offsets(
                            label.as_bytes(),
                            value.value.to_lowercase().as_bytes(),
                            false,
                        )
                        .next()
                        .is_some()
                    });
                    let entry_name = if private_label {
                        format!("{} of {}", position + 1, document.labels.len())
                    } else {
                        format!("{:?}", entry.label)
                    };
                    let kind = if identifier {
                        "identifier"
                    } else {
                        "substring"
                    };
                    return Err(refuse(&format!(
                        "unpublished register entry {entry_name} field {field} matches private audit kind {kind}"
                    )));
                }
            }
        }
    }
    Ok(())
}

pub fn public_manifest<'a>(
    content: &[u8],
    paths: impl Iterator<Item = &'a String>,
) -> Result<Vec<u8>, CutError> {
    let text = std::str::from_utf8(content).map_err(|_| refuse("manifest must be UTF-8"))?;
    let mut public: toml::Value =
        toml::from_str(text).map_err(|error| CutError(error.to_string()))?;
    let provenance_reserved = public["include"]["rows"].as_array().is_some_and(|rows| {
        rows.iter().any(|row| {
            row.get("reserved").and_then(toml::Value::as_bool) == Some(true)
                && row.get("pattern").and_then(toml::Value::as_str) == Some(crate::MANIFEST_PATH)
        })
    });
    public["exclude"]["rows"] = toml::Value::Array(Vec::new());
    if let Some(table) = public.as_table_mut() {
        table.remove("scope");
        table.remove("relocations");
    }
    public["public"]["readme"] = toml::Value::String("README.md".to_owned());
    let mut selected = paths.cloned().collect::<std::collections::BTreeSet<_>>();
    if provenance_reserved {
        selected.insert(crate::MANIFEST_PATH.to_owned());
    }
    public["include"]["rows"] = toml::Value::Array(
        selected
            .into_iter()
            .map(|path| {
                let mut row = toml::map::Map::new();
                row.insert("pattern".to_owned(), toml::Value::String(path.clone()));
                if provenance_reserved && path == crate::MANIFEST_PATH {
                    row.insert("reserved".to_owned(), toml::Value::Boolean(true));
                }
                toml::Value::Table(row)
            })
            .collect(),
    );
    let text = toml::to_string(&public).map_err(|error| CutError(error.to_string()))?;
    Ok(
        format!("# Exclusion is a source-side matter; the cut has consumed those rows.\n{text}")
            .into_bytes(),
    )
}

pub fn tree_entries(
    root: &Path,
    commit: &str,
) -> Result<BTreeMap<String, (String, String)>, CutError> {
    let output = git(root, &["ls-tree", "-r", "-z", commit])?;
    let mut entries = BTreeMap::new();
    for record in output
        .split(|byte| *byte == 0)
        .filter(|record| !record.is_empty())
    {
        let record = std::str::from_utf8(record).map_err(|_| refuse("non-UTF-8 tree path"))?;
        let (header, path) = record
            .split_once('\t')
            .ok_or_else(|| refuse("invalid tree entry"))?;
        if !safe_path(path)
            || path
                .split('/')
                .any(|part| part.eq_ignore_ascii_case(".git"))
        {
            return Err(refuse("unsafe tree path"));
        }
        let fields: Vec<_> = header.split(' ').collect();
        if let [mode, _, object] = fields.as_slice() {
            entries.insert(path.to_owned(), ((*mode).to_owned(), (*object).to_owned()));
        } else {
            return Err(refuse("invalid tree entry fields"));
        }
    }
    Ok(entries)
}

// A disposable input snapshot, never inside a publication destination. Blob writes
// bypass attributes, filters and hooks; the index supplies the linter's tracked set.
fn historical_tree(root: &Path, commit: &str) -> Result<tempfile::TempDir, CutError> {
    let scratch = tempfile::Builder::new()
        .prefix("pack-citations-")
        .tempdir()?;
    git(scratch.path(), &["init", "-q", "--template="])?;
    let entries = tree_entries(root, commit)?;
    if entries
        .values()
        .any(|(mode, _)| !matches!(mode.as_str(), "100644" | "100755" | "120000"))
    {
        return Err(refuse("unsupported historical tree entry"));
    }
    let contents = blobs(root, entries.values().map(|(_, object)| object), false)?;
    let mut projected = Projection::new();
    for (path, (mode, object)) in entries {
        projected.insert(
            path,
            (
                mode,
                contents
                    .get(&object)
                    .ok_or_else(|| refuse("missing historical blob"))?
                    .clone(),
            ),
        );
    }
    write_projection(scratch.path(), &projected)?;
    Ok(scratch)
}

/// Publish a cut's evidence using the pack command's terminal report convention.
///
/// # Errors
/// Returns an IO error if the report cannot be written.
pub fn write_cut_report<W: io::Write>(
    result: &Result<CutReport, CutError>,
    wall: Duration,
    output: &mut W,
) -> io::Result<()> {
    match result {
        Ok(report) => {
            writeln!(
                output,
                "cut files={} bytes={} commit={} date={} tree={} tag={} source_commit={} public_tag={} message_override={} tag_message_override={}",
                report.files,
                report.bytes,
                report.commit,
                report.date,
                report.tree,
                report.tag,
                report.source_commit,
                report.public_tag.as_deref().unwrap_or("-"),
                if report.message_override { "yes" } else { "no" },
                if report.tag_message_override {
                    "yes"
                } else {
                    "no"
                }
            )?;
            write_terminal_report(output, "cut", 0, wall, "ok")
        }
        Err(error) => {
            writeln!(
                output,
                "cut outcome=refused status=3 reason={}",
                error.0.replace(['\n', '\r'], " ")
            )?;
            write_terminal_report(output, "cut", 3, wall, "refused")
        }
    }
}

#[cfg(test)]
mod guard_tests {
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::process::CommandExt as _;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    /// ´test:unit:route-citation-timeout-is-pinned´
    #[test]
    fn route_citation_timeout_is_pinned() {
        assert_eq!(super::CITATION_LINTER_TIMEOUT, Duration::from_secs(120));
    }

    /// A short timeout through the route retains both streams and reaps the linter's group.
    ///
    /// # Panics
    /// Panics only if the fixture cannot be built or the timeout loses its refusal or evidence.
    /// ´test:unit:resolved-sites-timeout-retains-diagnostics-and-reaps-group´
    #[test]
    fn resolved_sites_timeout_retains_diagnostics_and_reaps_group() {
        let root = tempfile::tempdir().expect("repository fixture");
        super::git(root.path(), &["init", "-q", "--template="]).expect("initialize fixture");
        std::fs::write(root.path().join("README.md"), "fixture\n").expect("fixture source");
        super::git(root.path(), &["add", "README.md"]).expect("add fixture source");
        super::git(
            root.path(),
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@invalid",
                "commit",
                "-qm",
                "fixture",
            ],
        )
        .expect("commit fixture source");
        let commit = super::git(root.path(), &["rev-parse", "HEAD"]).expect("fixture commit");
        let commit = std::str::from_utf8(&commit)
            .expect("commit id is UTF-8")
            .trim();

        let linter = root.path().join("linter.sh");
        let pid_path = root.path().join("descendant.pid");
        let ready = root.path().join("ready");
        let script = format!(
            "#!/bin/sh\nprintf 'kept-out'\nprintf 'kept-err' >&2\n/bin/sleep 300 &\nprintf '%s' $! > '{}'\nprintf ready > '{}'\nwait\n",
            pid_path.display(),
            ready.display()
        );
        std::fs::write(&linter, script).expect("linter fixture");
        std::fs::set_permissions(&linter, std::fs::Permissions::from_mode(0o700))
            .expect("executable linter fixture");

        let Err(refusal) = super::resolved_sites(
            root.path(),
            commit,
            Some(&linter),
            Duration::from_millis(100),
            Some(&ready),
        ) else {
            panic!("hung linter must refuse");
        };
        let message = refusal.to_string();
        assert!(message.contains("citation-sites linter timed out after 0.1 s"));
        let diagnostic = message
            .split_once("diagnostic scratch=")
            .map(|(_, path)| Path::new(path).to_path_buf())
            .expect("retained scratch is named");
        assert_eq!(
            std::fs::read(diagnostic.join("citation-sites.stdout")).expect("kept stdout"),
            b"kept-out"
        );
        assert_eq!(
            std::fs::read(diagnostic.join("citation-sites.stderr")).expect("kept stderr"),
            b"kept-err"
        );
        let pid = std::fs::read_to_string(pid_path).expect("descendant pid");
        let process = Path::new("/proc").join(pid.trim());
        let started = Instant::now();
        while process.exists() {
            let state = std::fs::read_to_string(process.join("stat"));
            if state.as_ref().is_ok_and(|text| {
                text.rsplit_once(") ")
                    .is_some_and(|(_, fields)| fields.starts_with('Z'))
            }) {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(120),
                "linter descendant survived group termination: {state:?}"
            );
            std::thread::sleep(Duration::from_millis(2));
        }
        std::fs::remove_dir_all(diagnostic).expect("retained scratch cleanup");
    }

    fn citation_fixture(script: &str) -> (tempfile::TempDir, Child) {
        let root = tempfile::tempdir().expect("fixture");
        let child = Command::new("/bin/sh")
            .args(["-c", script])
            .env("READY", root.path().join("ready"))
            .env("PIDFILE", root.path().join("pid"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()
            .expect("fixture process");
        let started = Instant::now();
        while !root.path().join("ready").exists() {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "fixture did not arm"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
        (root, child)
    }

    /// Citation deadlines kill silent leaders and descendants retaining inherited pipes.
    ///
    /// # Panics
    /// Panics only if fixture IO fails or a timed-out process remains running.
    /// ´test:unit:citation-deadline-reaps-the-invocation-group´
    #[test]
    fn citation_deadline_reaps_the_invocation_group() {
        for script in [
            "printf out; printf err >&2; printf '%s' $$ > \"$PIDFILE\"; printf ready > \"$READY\"; exec /bin/sleep 30",
            "printf out; printf err >&2; /bin/sleep 30 & printf '%s' $! > \"$PIDFILE\"; printf ready > \"$READY\"; exit 0",
        ] {
            let (root, child) = citation_fixture(script);
            let pid = std::fs::read_to_string(root.path().join("pid")).expect("fixture pid");
            let started = Instant::now();
            let failure =
                super::citation_output(child, Duration::from_millis(100)).expect_err("deadline");
            assert_eq!(
                failure.reason,
                "citation-sites linter timed out after 0.1 s"
            );
            assert_eq!(failure.stdout, b"out");
            assert_eq!(failure.stderr, b"err");
            assert!(started.elapsed() < Duration::from_secs(10));
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let state = std::fs::read_to_string(format!("/proc/{pid}/stat"));
                if state
                    .as_ref()
                    .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
                    || state.as_ref().is_ok_and(|text| {
                        text.rsplit_once(") ")
                            .is_some_and(|(_, fields)| fields.starts_with('Z'))
                    })
                {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "fixture process still running: {state:?}"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    /// Both citation streams drain beyond pipe capacity before a successful exit is collected.
    ///
    /// # Panics
    /// Panics only if fixture IO fails or successful stream bytes change.
    /// ´test:unit:citation-collection-drains-both-streams´
    #[test]
    fn citation_collection_drains_both_streams() {
        let (root, child) = citation_fixture(
            "printf ready > \"$READY\"; i=0; while [ $i -lt 131072 ]; do printf x; printf y >&2; i=$((i+1)); done",
        );
        let output =
            super::citation_output(child, Duration::from_secs(10)).expect("successful capture");
        assert!(output.status.success());
        assert_eq!(output.stdout, vec![b'x'; 131_072]);
        assert_eq!(output.stderr, vec![b'y'; 131_072]);
        drop(root);
    }

    use super::{cut_burn_register, guard_unpublished};

    /// Message overrides refuse blank text and embedded NUL bytes.
    ///
    /// # Panics
    /// Panics only if a message override accepts invalid text.
    /// ´test:unit:publication-overrides-refuse-invalid-text´
    #[test]
    fn publication_overrides_refuse_invalid_text() {
        for message in ["", " \t\n", "notes\0body"] {
            assert!(super::publication_message(None, Some(message)).is_err());
            let error = super::publication_tag_message(
                std::path::Path::new("."),
                "fixture",
                "v0.1.0",
                Some(message),
                None,
            )
            .expect_err("invalid tag message");
            assert_eq!(
                error.to_string(),
                "cut refused: tag-message must be non-empty and contain no NUL"
            );
        }
    }

    /// A private value in an unpublished slug refuses, and audit inputs cannot be absent or empty.
    ///
    /// # Panics
    /// Panics only if fixture IO fails or the guard accepts a private slug or invalid audit input.
    /// ´claim:cutguard:private-values-refuse-unpublished-slugs´
    /// ´test:unit:private-values-refuse-unpublished-slugs´
    #[test]
    fn private_values_refuse_unpublished_slugs() {
        let fixture = tempfile::tempdir().expect("fixture");
        let root = fixture.path().join("source");
        std::fs::create_dir(&root).expect("source");
        let path = fixture.path().join("burn.toml");
        assert!(cut_burn_register(&root, None).is_err());
        std::fs::write(&path, "values = []\n").expect("empty input");
        assert!(cut_burn_register(&root, Some(&path)).is_err());
        std::fs::write(
            &path,
            "[[values]]\nvalue = \"PrIvAtE-NoDe\"\nmatch = \"substring\"\n",
        )
        .expect("private input");
        let burn = cut_burn_register(&root, Some(&path)).expect("outside input");
        let mut document = super::UnpublishedLabels {
            namespace: "class.linter.unpublished-labels".to_owned(),
            version: [1, 0, 0],
            labels: vec![super::UnpublishedLabel {
                label: "def:fixture:private-node".to_owned(),
                owner: "EXAMPLE".to_owned(),
                path_class: "private/".to_owned(),
            }],
        };
        let refusal = guard_unpublished(&document, &burn).expect_err("major reference");
        assert_eq!(
            refusal.to_string(),
            "cut refused: unpublished register entry 1 of 1 field label matches private audit kind substring"
        );
        document.labels[0].label = "def:fixture:ordinary".to_owned();
        document.labels[0].owner = "private-node".to_owned();
        assert!(guard_unpublished(&document, &burn).is_err());
        document.labels[0].owner = "EXAMPLE".to_owned();
        document.labels[0].path_class = "private-node/".to_owned();
        assert!(guard_unpublished(&document, &burn).is_err());
        std::fs::write(
            &path,
            "[[values]]\nvalue = \"unrelated-node\"\nmatch = \"identifier\"\n",
        )
        .expect("unrelated input");
        assert!(
            guard_unpublished(
                &document,
                &cut_burn_register(&root, Some(&path)).expect("input")
            )
            .is_ok()
        );
        let mut burn: crate::BurnDocument =
            toml::from_str("[[values]]\nvalue = \"Sagofink\"\nmatch = \"identifier\"\n")
                .expect("invented input");
        document.labels[0].label = "dec:fixture:xsagofinkable".to_owned();
        document.labels[0].path_class = "private/".to_owned();
        assert!(guard_unpublished(&document, &burn).is_ok());
        burn.values[0].mode = crate::BurnMatch::Substring;
        assert!(guard_unpublished(&document, &burn).is_err());
        burn.values[0].mode = crate::BurnMatch::Identifier;
        document.labels[0].label = "dec:fixture:ordinary".to_owned();
        for field in ["owner", "path_class", "label"] {
            let entry = &mut document.labels[0];
            entry.owner = "EXAMPLE".to_owned();
            entry.path_class = "private/".to_owned();
            match field {
                "owner" => entry.owner = "sagofink".to_owned(),
                "path_class" => entry.path_class = "private/sagofink/".to_owned(),
                _ => entry.label = "dec:fixture:sagofink".to_owned(),
            }
            let message = guard_unpublished(&document, &burn)
                .expect_err("whole identifier")
                .to_string();
            if field == "label" {
                assert!(message.contains("entry 1 of 1"));
            } else {
                assert!(message.contains("entry \"dec:fixture:ordinary\""));
            }
            assert!(message.contains(&format!("field {field}")));
            assert!(message.contains("kind identifier"));
            assert!(!message.contains("sagofink"));
        }
        document.labels[0].label = "dec:fixture:xsagofinkable".to_owned();
        document.labels[0].owner = "SAGOFINK".to_owned();
        document.labels.insert(
            0,
            super::UnpublishedLabel {
                label: "dec:fixture:ordinary".to_owned(),
                owner: "EXAMPLE".to_owned(),
                path_class: "private/".to_owned(),
            },
        );
        let message = guard_unpublished(&document, &burn)
            .expect_err("owner hit with non-matching label fragment")
            .to_string();
        assert_eq!(
            message,
            "cut refused: unpublished register entry 2 of 2 field owner matches private audit kind identifier"
        );
        assert!(!message.to_lowercase().contains("sagofink"));
        assert!(!message.contains(&document.labels[1].label));
        let inside = root.join("burn.toml");
        std::fs::copy(&path, &inside).expect("inside input");
        assert!(cut_burn_register(&root, Some(&inside)).is_err());
    }
}

/// Citation reports require identity even when the image digest is unavailable.
///
/// # Panics
/// Panics only if the reader accepts a pre-identity report.
///
/// ´claim:identity:citation-sites-require-the-current-envelope´
/// ´test:unit:citation-sites-require-the-current-envelope´
#[cfg(test)]
#[test]
fn citation_sites_require_the_current_envelope() {
    let old = r#"{"namespace":"class.linter.citation-sites","version":[1,0,0],"sites":[]}"#;
    assert!(serde_json::from_str::<CitationSites>(old).is_err());
    let mut record: serde_json::Value = serde_json::from_str(old).unwrap();
    record["identity"] = serde_json::Value::Null;
    assert!(serde_json::from_value::<CitationSites>(record.clone()).is_err());
    record["identity"] = serde_json::json!({
        "schema": 1, "repository": "superloop-tools", "version": "0.5.0",
        "source_commit": null, "source_tree": null, "source_state": "unknown",
        "release_tag": null, "artifact_sha256": null, "digest_absence": "unreadable",
    });
    assert!(serde_json::from_value::<CitationSites>(record).is_ok());
}
