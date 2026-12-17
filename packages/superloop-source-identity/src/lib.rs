#![doc = include_str!("../README.md")]

use std::path::{Path, PathBuf};
use std::process::Command;

/// A checked source state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceState {
    Candidate,
    Release,
    Dirty,
    Unknown,
}

impl std::fmt::Display for SourceState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Candidate => "candidate",
            Self::Release => "release",
            Self::Dirty => "dirty",
            Self::Unknown => "unknown",
        })
    }
}

/// Source observation or release verification refusal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentityError {
    Git(String),
    InvalidPath(String),
    InvalidCommit,
    MissingCommit,
    InvalidTag(String),
    ForbiddenPublicPath(String),
    OverlayChange {
        path: String,
        change: OverlayChangeKind,
    },
    ReleaseMismatch,
    InvalidUtf8,
}

/// Kind of an undeclared overlay change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayChangeKind {
    Added,
    Modified,
    Deleted,
    TypeChanged,
    Other,
}

impl std::fmt::Display for OverlayChangeKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
            Self::TypeChanged => "type-changed",
            Self::Other => "other",
        })
    }
}

impl std::fmt::Display for IdentityError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Git(message) => f.write_str(message),
            Self::InvalidPath(path) => write!(
                f,
                "overlay path is not a literal root-relative file: {path}"
            ),
            Self::InvalidCommit => f.write_str("public source commit must be a full Git object ID"),
            Self::MissingCommit => f.write_str("release commit must be explicit"),
            Self::InvalidTag(tag) => write!(f, "release tag is not an exact tag ref: {tag}"),
            Self::ForbiddenPublicPath(path) => write!(
                f,
                "public source commit contains forbidden added path: {path}"
            ),
            Self::OverlayChange { path, change } => {
                write!(f, "checkout overlay has undeclared {change} path: {path}")
            }
            Self::ReleaseMismatch => f.write_str("release tag must name the clean checkout HEAD"),
            Self::InvalidUtf8 => f.write_str("build source identity is not UTF-8"),
        }
    }
}

impl std::error::Error for IdentityError {}

/// Source evidence compiled into a program, never read from a runtime sidecar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceIdentity {
    /// Explicitly checked public commit, or the public checkout's HEAD.
    pub commit: Option<String>,
    /// Tree of the checked public commit, independent of its history.
    pub tree: Option<String>,
    /// Release, candidate, dirty, or unknown.
    pub state: SourceState,
    /// Explicit tag resolving to the clean, unoverlaid checkout HEAD.
    pub release_tag: Option<String>,
}

/// Paths admitted in a local overlay and excluded from a public commit.
#[derive(Debug, Clone, Copy)]
pub struct OverlayPolicy<'a> {
    /// Paths that the overlay may add.
    added: &'a [&'a str],
    /// Paths that the overlay may modify.
    modified: &'a [&'a str],
}

impl<'a> OverlayPolicy<'a> {
    /// Accept only literal root-relative file paths. Every added path is forbidden in a public commit.
    ///
    /// # Errors
    /// Refuses absolute paths, traversal, directory syntax and Git pathspec metacharacters.
    pub fn new(added: &'a [&'a str], modified: &'a [&'a str]) -> Result<Self, IdentityError> {
        for path in added.iter().chain(modified.iter()) {
            let parts: Vec<_> = path.split('/').collect();
            if path.is_empty()
                || path.starts_with('/')
                || path.ends_with('/')
                || parts
                    .iter()
                    .any(|part| part.is_empty() || *part == "." || *part == "..")
                || path
                    .bytes()
                    .any(|byte| matches!(byte, b'*' | b'?' | b'[' | b']' | b'\\' | b':' | 0))
            {
                return Err(IdentityError::InvalidPath((*path).to_owned()));
            }
        }
        Ok(Self { added, modified })
    }
}

fn git_process(
    root: Option<&Path>,
    arguments: &[&str],
    local_vars: &[String],
) -> Result<std::process::Output, IdentityError> {
    let mut command = Command::new("git");
    for name in local_vars {
        // Git configuration may be supplied by the caller; repository selectors may not.
        if !name.starts_with("GIT_CONFIG") {
            command.env_remove(name);
        }
    }
    if let Some(root) = root {
        command.arg("-C").arg(root);
    }
    command
        .args(arguments)
        .output()
        .map_err(|error| IdentityError::Git(format!("cannot inspect build source: {error}")))
}

fn git(root: &Path, arguments: &[&str]) -> Result<Vec<u8>, IdentityError> {
    static LOCAL_VARS: std::sync::OnceLock<Result<Vec<String>, IdentityError>> =
        std::sync::OnceLock::new();
    let names = LOCAL_VARS
        .get_or_init(|| {
            let output = git_process(None, &["rev-parse", "--local-env-vars"], &[])?;
            if !output.status.success() {
                return Err(IdentityError::Git(
                    "cannot list local Git variables".to_owned(),
                ));
            }
            String::from_utf8(output.stdout)
                .map(|value| value.lines().map(str::to_owned).collect())
                .map_err(|_| IdentityError::InvalidUtf8)
        })
        .as_ref()
        .map_err(Clone::clone)?;
    let output = git_process(Some(root), arguments, names)?;
    if !output.status.success() {
        return Err(IdentityError::Git(
            "cannot inspect build source with Git".to_owned(),
        ));
    }
    Ok(output.stdout)
}

fn text(root: &Path, arguments: &[&str]) -> Result<String, IdentityError> {
    String::from_utf8(git(root, arguments)?)
        .map(|value| value.trim().to_owned())
        .map_err(|_| IdentityError::InvalidUtf8)
}

/// Verify that an exact tag resolves to the requested commit and clean checkout HEAD.
///
/// # Errors
/// Refuses absent, mismatched or dirty release identity.
pub fn verify_release(root: &Path, tag: &str, commit: &str) -> Result<(), IdentityError> {
    if commit.is_empty() {
        return Err(IdentityError::MissingCommit);
    }
    if tag.is_empty() {
        return Err(IdentityError::InvalidTag(tag.to_owned()));
    }
    let refname = format!("refs/tags/{tag}");
    if tag
        .chars()
        .any(|ch| matches!(ch, '~' | '^' | ':' | '?' | '*' | '[' | ' ' | '\\'))
        || tag.starts_with('-')
        || text(root, &["show-ref", "--verify", "--hash", &refname]).is_err()
    {
        return Err(IdentityError::InvalidTag(tag.to_owned()));
    }
    let head = text(root, &["rev-parse", "HEAD"])?;
    let tagged = text(
        root,
        &["rev-parse", "--verify", &format!("{refname}^{{commit}}")],
    )?;
    let dirty = git(root, &["status", "--porcelain", "--untracked-files=all"])?;
    if head != commit || tagged != commit || !dirty.is_empty() {
        return Err(IdentityError::ReleaseMismatch);
    }
    Ok(())
}

/// Git metadata that invalidates compiled source observations, including worktrees.
///
/// Watch indexed and existing nonignored inputs, not generated directories.
/// A newly created untracked file is observed at the next build-script run;
/// it does not change the identity of an already-built executable.
/// Missing Git history leaves only the source directory to watch.
#[must_use]
pub fn watch_paths(root: &Path) -> Vec<PathBuf> {
    let mut paths = git(
        root,
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ],
    )
    .ok()
    .and_then(|bytes| String::from_utf8(bytes).ok())
    .map_or_else(
        || vec![root.to_owned()],
        |files| {
            files
                .split('\0')
                .filter(|path| !path.is_empty())
                .map(|path| root.join(path))
                .collect::<Vec<_>>()
        },
    );
    for name in ["HEAD", "index", "refs", "packed-refs"] {
        if let Ok(path) = text(root, &["rev-parse", "--git-path", name]) {
            let path = PathBuf::from(path);
            let path = if path.is_absolute() {
                path
            } else {
                root.join(path)
            };
            if path.exists() {
                paths.push(path);
            }
        }
    }
    paths.sort();
    paths.dedup();
    paths
}

fn verify_overlay(
    root: &Path,
    commit: &str,
    head: &str,
    policy: OverlayPolicy<'_>,
) -> Result<(), IdentityError> {
    let overlay = git(
        root,
        &[
            "diff",
            "--name-status",
            "-z",
            "--no-renames",
            commit,
            head,
            "--",
        ],
    )?;
    let entries: Vec<_> = overlay
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .collect();
    if !entries.len().is_multiple_of(2) {
        return Err(IdentityError::Git(
            "malformed Git name-status output".to_owned(),
        ));
    }
    for entry in entries.as_chunks::<2>().0 {
        let [status, path] = *entry;
        let allowed = match status {
            b"A" => policy.added,
            b"M" => policy.modified,
            _ => &[],
        };
        if !allowed.iter().any(|item| item.as_bytes() == path) {
            return Err(IdentityError::OverlayChange {
                path: String::from_utf8_lossy(path).into_owned(),
                change: match status {
                    b"A" => OverlayChangeKind::Added,
                    b"M" => OverlayChangeKind::Modified,
                    b"D" => OverlayChangeKind::Deleted,
                    b"T" => OverlayChangeKind::TypeChanged,
                    _ => OverlayChangeKind::Other,
                },
            });
        }
    }
    Ok(())
}

/// Observe source state and check an explicitly handed-over public commit.
///
/// The caller declares added and modified overlay paths. Every added path is
/// forbidden in a public commit. Parent position is never evidence of public identity.
/// An overlay that only modifies files needs a handed-over public commit to be detected.
///
/// # Errors
/// In a source checkout, refuses an invalid explicit source, a private source
/// guess, an extra overlay path, or a mismatched release request. Archives without
/// that history remain unknown; supplied metadata cannot lend them a source name.
pub fn observe(
    root: &Path,
    public_commit: Option<&str>,
    release_tag: Option<&str>,
    policy: OverlayPolicy<'_>,
) -> Result<SourceIdentity, IdentityError> {
    let unknown = || SourceIdentity {
        commit: None,
        tree: None,
        state: SourceState::Unknown,
        release_tag: None,
    };
    let top = text(root, &["rev-parse", "--show-toplevel"]);
    if !matches!((top.as_ref().ok().and_then(|value| std::fs::canonicalize(value).ok()), std::fs::canonicalize(root).ok()), (Some(top), Some(root)) if top == root)
    {
        return Ok(unknown());
    }
    let Ok(head) = text(root, &["rev-parse", "HEAD"]) else {
        let dirty = git(root, &["status", "--porcelain", "--untracked-files=all"])
            .is_ok_and(|status| !status.is_empty());
        return Ok(SourceIdentity {
            state: if dirty {
                SourceState::Dirty
            } else {
                SourceState::Unknown
            },
            ..unknown()
        });
    };
    let selected = public_commit.unwrap_or(&head);
    if !matches!(selected.len(), 40 | 64) || !selected.bytes().all(|byte| byte.is_ascii_hexdigit())
    {
        return Err(IdentityError::InvalidCommit);
    }
    let commit = text(
        root,
        &["rev-parse", "--verify", &format!("{selected}^{{commit}}")],
    )?;
    let dirty = !git(root, &["status", "--porcelain", "--untracked-files=all"])?.is_empty();
    if let Some(release) = release_tag {
        verify_release(root, release, &head)?;
    }
    for path in policy.added {
        if !git(root, &["ls-tree", "--name-only", &commit, "--", path])?.is_empty() {
            return if public_commit.is_some() {
                Err(IdentityError::ForbiddenPublicPath((*path).to_owned()))
            } else {
                Ok(SourceIdentity {
                    state: if dirty {
                        SourceState::Dirty
                    } else {
                        SourceState::Unknown
                    },
                    ..unknown()
                })
            };
        }
    }
    verify_overlay(root, &commit, &head, policy)?;
    let mut state = if dirty {
        SourceState::Dirty
    } else {
        SourceState::Candidate
    };
    let tag = if let Some(release) = release_tag
        && commit == head
    {
        state = SourceState::Release;
        Some(release.to_owned())
    } else {
        None
    };
    Ok(SourceIdentity {
        tree: Some(text(
            root,
            &["rev-parse", "--verify", &format!("{commit}^{{tree}}")],
        )?),
        commit: Some(commit),
        state,
        release_tag: tag,
    })
}

#[cfg(test)]
mod tests {
    use super::{OverlayPolicy, SourceState, git, observe, text, verify_release, watch_paths};
    fn policy() -> OverlayPolicy<'static> {
        OverlayPolicy::new(&["Cargo.lock"], &["public-set.toml"]).unwrap()
    }
    use std::path::Path;

    fn commit(root: &Path, message: &str) -> String {
        git(root, &["add", "."]).unwrap();
        git(
            root,
            &[
                "-c",
                "commit.gpgsign=false",
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "commit",
                "--allow-empty",
                "-m",
                message,
            ],
        )
        .unwrap();
        text(root, &["rev-parse", "HEAD"]).unwrap()
    }

    fn repository() -> (tempfile::TempDir, String) {
        let root = tempfile::tempdir().unwrap();
        git(root.path(), &["init", "-b", "public"]).unwrap();
        std::fs::write(root.path().join("README.md"), "Public source.\n").unwrap();
        std::fs::write(root.path().join("public-set.toml"), "public\n").unwrap();
        let head = commit(root.path(), "public source");
        (root, head)
    }

    /// Public trees distinguish source content from commit history and artifacts.
    ///
    /// # Panics
    /// Panics only if fixture Git operations fail or source evidence drifts.
    ///
    /// ´claim:identity:public-tree-compares-source-content´
    /// ´test:unit:public-tree-compares-source-content´
    #[test]
    fn public_tree_compares_source_content() {
        let (root, first) = repository();
        let a = observe(root.path(), None, None, policy()).unwrap();
        let second = commit(root.path(), "same tree, different history");
        let b = observe(root.path(), None, None, policy()).unwrap();
        assert_ne!(first, second);
        assert_eq!(a.tree, b.tree);
        assert_eq!(
            a.tree.as_deref(),
            Some(
                text(root.path(), &["rev-parse", "HEAD^{tree}"])
                    .unwrap()
                    .as_str()
            )
        );
        std::fs::write(root.path().join("README.md"), "Different public source.\n").unwrap();
        commit(root.path(), "different source");
        let c = observe(root.path(), None, None, policy()).unwrap();
        assert_ne!(a.tree, c.tree);
        std::fs::write(root.path().join("Cargo.lock"), "private lock\n").unwrap();
        commit(root.path(), "private overlay");
        let unknown = observe(root.path(), None, None, policy()).unwrap();
        assert_eq!(unknown.tree, None);
        let public = c.commit.unwrap();
        assert_eq!(
            observe(root.path(), Some(&public), None, policy())
                .unwrap()
                .tree,
            c.tree
        );
    }

    /// Ignored build output neither dirties source nor retriggers its observer.
    ///
    /// # Panics
    /// Panics only if fixture IO fails or generated output becomes a source input.
    ///
    /// ´claim:identity:generated-output-is-not-a-source-watch´
    /// ´test:unit:generated-output-is-not-a-source-watch´
    #[test]
    fn generated_output_is_not_a_source_watch() {
        let (root, _) = repository();
        std::fs::write(root.path().join(".gitignore"), "/build/\n").unwrap();
        commit(root.path(), "declared build directory");
        std::fs::create_dir(root.path().join("build")).unwrap();
        std::fs::write(root.path().join("build/build.ninja"), "generated\n").unwrap();
        let paths = watch_paths(root.path());
        assert!(!paths.contains(&root.path().to_owned()));
        assert!(
            !paths
                .iter()
                .any(|path| path.starts_with(root.path().join("build")))
        );
        assert!(paths.contains(&root.path().join("README.md")));
        assert_eq!(
            observe(root.path(), None, None, policy()).unwrap().state,
            SourceState::Candidate
        );
        std::fs::write(root.path().join("README.md"), "edited\n").unwrap();
        assert_eq!(
            observe(root.path(), None, None, policy()).unwrap().state,
            SourceState::Dirty
        );
        std::fs::write(root.path().join("new-source.rs"), "new source\n").unwrap();
        assert!(watch_paths(root.path()).contains(&root.path().join("new-source.rs")));
    }

    /// A release is an explicit tag at the clean checkout HEAD, never a build profile.
    ///
    /// # Panics
    /// Panics only when fixture Git operations fail or release qualification drifts.
    ///
    /// ´claim:identity:release-is-the-existing-clean-head-rule´
    /// ´test:unit:release-is-the-existing-clean-head-rule´
    #[test]
    fn release_is_the_existing_clean_head_rule() {
        let (root, head) = repository();
        assert_eq!(
            observe(root.path(), None, None, policy()).unwrap().state,
            SourceState::Candidate
        );
        git(root.path(), &["tag", "fixture-0.5.0"]).unwrap();
        assert!(verify_release(root.path(), "fixture-0.5.0~1", &head).is_err());
        let source = observe(root.path(), None, Some("fixture-0.5.0"), policy()).unwrap();
        assert_eq!(source.state, SourceState::Release);
        assert_eq!(source.release_tag.as_deref(), Some("fixture-0.5.0"));
        assert_eq!(source.commit.as_deref(), Some(head.as_str()));
        std::fs::write(root.path().join("README.md"), "Dirty source.\n").unwrap();
        assert!(verify_release(root.path(), "fixture-0.5.0", &head).is_err());
        let dirty = observe(root.path(), None, None, policy()).unwrap();
        assert_eq!(dirty.state, SourceState::Dirty);
        assert_eq!(dirty.commit.as_deref(), Some(head.as_str()));
        assert!(dirty.release_tag.is_none());
    }

    /// An explicitly named public commit survives a private merge while its
    /// lock-bearing first parent cannot be guessed as public provenance.
    ///
    /// # Panics
    /// Panics only when fixture Git operations fail or an unchecked parent qualifies.
    ///
    /// ´claim:identity:private-overlay-requires-the-explicit-public-source´
    /// ´test:unit:private-overlay-requires-the-explicit-public-source´
    #[test]
    fn private_overlay_requires_the_explicit_public_source() {
        let (root, base) = repository();
        git(root.path(), &["checkout", "-b", "private"]).unwrap();
        std::fs::write(root.path().join("Cargo.lock"), "private fixture lock\n").unwrap();
        std::fs::write(root.path().join("public-set.toml"), "private overlay\n").unwrap();
        let private = commit(root.path(), "private inputs");
        git(root.path(), &["checkout", "public"]).unwrap();
        let public = commit(root.path(), "public successor");
        assert_ne!(base, public);
        git(root.path(), &["checkout", "private"]).unwrap();
        git(
            root.path(),
            &[
                "-c",
                "commit.gpgsign=false",
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "merge",
                "--no-ff",
                "--no-edit",
                "public",
            ],
        )
        .unwrap();
        assert_eq!(
            text(root.path(), &["rev-parse", "HEAD^1"]).unwrap(),
            private
        );
        assert_eq!(text(root.path(), &["rev-parse", "HEAD^2"]).unwrap(), public);
        let source = observe(root.path(), Some(&public), None, policy()).unwrap();
        assert_eq!(source.commit.as_deref(), Some(public.as_str()));
        assert_eq!(source.state, SourceState::Candidate);
        assert!(source.release_tag.is_none());
        assert!(
            observe(root.path(), Some(&private), None, policy())
                .unwrap_err()
                .to_string()
                .contains("forbidden added path")
        );
        assert_eq!(
            observe(root.path(), None, None, policy()).unwrap().state,
            SourceState::Unknown
        );
        git(root.path(), &["tag", "estate-fixture"]).unwrap();
        let tagged = observe(root.path(), Some(&public), Some("estate-fixture"), policy()).unwrap();
        assert_eq!(tagged.state, SourceState::Candidate);
        assert!(tagged.release_tag.is_none());
        std::fs::write(
            root.path().join("unexpected.rs"),
            "additional committed source\n",
        )
        .unwrap();
        commit(root.path(), "extra overlay path");
        assert!(
            observe(root.path(), Some(&public), None, policy())
                .unwrap_err()
                .to_string()
                .contains("undeclared")
        );
    }

    /// Source archives do not borrow an enclosing repository's commit, and an
    /// unverifiable explicit source claim stays unknown rather than becoming fact.
    ///
    /// # Panics
    /// Panics only when fixture IO fails or an archive acquires unverified provenance.
    ///
    /// ´claim:identity:archives-do-not-borrow-an-enclosing-commit´
    /// ´test:unit:archives-do-not-borrow-an-enclosing-commit´
    #[test]
    fn archives_do_not_borrow_an_enclosing_commit() {
        let (root, head) = repository();
        let archive = root.path().join("archive");
        std::fs::create_dir(&archive).unwrap();
        let source = observe(&archive, None, None, policy()).unwrap();
        assert_eq!(source.state, SourceState::Unknown);
        assert!(source.commit.is_none());
        assert_eq!(
            observe(&archive, Some(&head), None, policy())
                .unwrap()
                .state,
            SourceState::Unknown
        );
        assert!(
            observe(&archive, Some(&head), None, policy())
                .unwrap()
                .commit
                .is_none()
        );
        assert!(observe(root.path(), Some("HEAD"), None, policy()).is_err());
        let unborn = tempfile::tempdir().unwrap();
        git(unborn.path(), &["init", "-b", "public"]).unwrap();
        std::fs::write(unborn.path().join("source.rs"), "uncommitted source\n").unwrap();
        let source = observe(unborn.path(), None, None, policy()).unwrap();
        assert_eq!(source.state, SourceState::Dirty);
        assert!(source.commit.is_none());
    }

    /// A caller can declare a distinct overlay without changing the observer.
    ///
    /// # Panics
    /// Panics only if fixture Git operations fail or the declared paths are ignored.
    /// ´test:unit:caller-declares-a-different-overlay´
    #[test]
    fn caller_declares_a_different_overlay() {
        let (root, public) = repository();
        let other_policy = OverlayPolicy::new(&["local.inputs"], &["README.md"]).unwrap();
        std::fs::write(root.path().join("local.inputs"), "local\n").unwrap();
        std::fs::write(root.path().join("README.md"), "overlay\n").unwrap();
        let private = commit(root.path(), "declared overlay");
        assert_eq!(
            observe(root.path(), None, None, other_policy)
                .unwrap()
                .state,
            SourceState::Unknown
        );
        assert!(observe(root.path(), Some(&private), None, other_policy).is_err());
        let observed = observe(root.path(), Some(&public), None, other_policy).unwrap();
        assert_eq!(observed.commit.as_deref(), Some(public.as_str()));
        assert_eq!(observed.state, SourceState::Candidate);
        assert!(observe(root.path(), Some(&public), None, policy()).is_err());
    }

    /// Path declarations must name literal files under the checkout root.
    ///
    /// # Panics
    /// Panics only if invalid declarations are admitted.
    /// ´test:unit:overlay-paths-are-literal-and-root-relative´
    #[test]
    fn overlay_paths_are_literal_and_root_relative() {
        for path in [
            "",
            "/absolute",
            "../parent",
            "sub/../parent",
            "sub/",
            "Cargo.*",
            ":(glob)x",
        ] {
            assert!(OverlayPolicy::new(&[path], &[]).is_err(), "{path}");
            assert!(OverlayPolicy::new(&[], &[path]).is_err(), "{path}");
        }
    }

    /// A caller's Git directory cannot lend another checkout its source identity.
    ///
    /// # Panics
    /// Panics only if the fixture subprocess or source observation fails.
    /// ´test:unit:inherited-git-dir-is-ignored´
    #[test]
    fn inherited_git_dir_is_ignored() {
        if let Ok(root) = std::env::var("SOURCE_IDENTITY_CHILD_ROOT") {
            let expected = std::env::var("SOURCE_IDENTITY_CHILD_COMMIT").unwrap();
            let observed = observe(Path::new(&root), None, None, policy()).unwrap();
            assert_eq!(observed.commit.as_deref(), Some(expected.as_str()));
            return;
        }
        let (root, expected) = repository();
        let (foreign, _) = repository();
        let current_exe = std::env::current_exe().unwrap();
        let status = std::process::Command::new(current_exe)
            .arg("tests::inherited_git_dir_is_ignored")
            .arg("--exact")
            .env("SOURCE_IDENTITY_CHILD_ROOT", root.path())
            .env("SOURCE_IDENTITY_CHILD_COMMIT", expected)
            .env("GIT_DIR", foreign.path().join(".git"))
            .env("GIT_WORK_TREE", foreign.path())
            .status()
            .unwrap();
        assert!(status.success());
    }
}
