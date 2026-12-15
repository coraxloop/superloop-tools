//! The loop registry: one `*.env` file per loop naming the loop and the
//! working directory its sessions are recorded under.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

/// Reads every `*.env` file of a registry directory, in name order, and maps
/// each `LOOP_NAME` to its `LOOP_CWD`; a file without both is skipped and a
/// later file wins a repeated name.
///
/// # Errors
///
/// Returns the error of a directory or file that cannot be read.
pub fn read_registry(directory: &Path) -> io::Result<BTreeMap<String, String>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.extension().is_some_and(|extension| extension == "env") && path.is_file() {
            files.push(path);
        }
    }
    files.sort();
    let mut loops = BTreeMap::new();
    for path in files {
        let text = fs::read_to_string(&path)?;
        let values = parse_env(&text);
        if let (Some(name), Some(cwd)) = (values.get("LOOP_NAME"), values.get("LOOP_CWD"))
            && !name.is_empty()
            && !cwd.is_empty()
        {
            loops.insert(name.clone(), cwd.clone());
        }
    }
    Ok(loops)
}

/// Parses `KEY=VALUE` lines, skipping comments and lines without `=`, and
/// trims whitespace and surrounding quote characters from each value.
#[must_use]
pub fn parse_env(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| {
            (
                key.trim().to_owned(),
                value.trim().trim_matches(['"', '\'']).to_owned(),
            )
        })
        .collect()
}

/// The harness's project directory name for a working directory: every
/// character other than an ASCII letter or digit becomes `-`.
#[must_use]
pub fn project_slug(cwd: &str) -> String {
    cwd.chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character
            } else {
                '-'
            }
        })
        .collect()
}

/// The loop's own project folder followed by its worktree folders in name
/// order.
///
/// A worktree folder has the loop slug, the harness marker and a nonempty
/// remainder. The longest matching registered slug owns a folder.
///
/// # Errors
///
/// Returns the error of a projects directory that cannot be listed.
pub fn project_folders(
    projects: &Path,
    slug: &str,
    registered: &[String],
) -> io::Result<Vec<String>> {
    let marker = format!("{slug}--claude-worktrees-");
    let mut worktrees = Vec::new();
    for entry in fs::read_dir(projects)? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let belongs = name == slug
            || name
                .strip_prefix(&marker)
                .is_some_and(|rest| !rest.is_empty());
        if !belongs {
            continue;
        }
        let longest = registered
            .iter()
            .filter(|candidate| {
                name == candidate.as_str()
                    || name
                        .strip_prefix(&format!("{candidate}--claude-worktrees-"))
                        .is_some_and(|rest| !rest.is_empty())
            })
            .map(String::len)
            .max();
        if longest == Some(slug.len()) && name != slug {
            worktrees.push(name.to_owned());
        }
    }
    worktrees.sort();
    let mut folders = Vec::with_capacity(worktrees.len() + 1);
    folders.push(slug.to_owned());
    folders.extend(worktrees);
    Ok(folders)
}
