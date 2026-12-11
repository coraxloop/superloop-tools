// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Torrust project contributors

//! Python test docstrings, parsed without importing or executing corpus code.
//!
//! The bounded carrier is an owned test file under `ci` or `tests`. Python's
//! isolated standard-library AST reader recognizes real docstrings, including
//! decorators, async functions and methods, while excluding assigned strings,
//! f-strings and executable examples. A reader failure refuses the command;
//! invalid corpus syntax is a named source-parse failure.

//! # Test index
//!
//! | Test | Area | Claim |
//! |------|------|-------|
//! | [`python_planner_maps_standard_place_decisions_to_exact_bytes`] | fix | The private planner keeps exact source spans and authored text for its four standard-place decisions. |
//! | [`python_repair_keeps_correct_sites_with_endings_and_collisions`] | fix | Correct sites stay correct when another site cannot be safely edited. |
//! | [`python_candidate_verifier_rolls_back_per_site_decisions`] | fix | Candidate rejection refuses only tentative edits and preserves correct and locally refused sites when a file rolls back. |
//! | [`python_rollback_names_each_site_for_verifier_and_overlap`] | fix | Verifier and overlap rollback report the file cause with each tentative site's own expected label. |

use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

use serde::Deserialize;

use crate::census::{DocComment, TestFunction};
use crate::finding::Location;

const fn reader() -> &'static str {
    r"
import ast
import json
import re
import sys
import traceback

source = sys.stdin.buffer.read().decode('utf-8')
repair = len(sys.argv) > 1 and sys.argv[1] == 'repair'
if repair:
    import copy
    import io
    import tokenize
version = sys.implementation.version
runtime = dict(implementation=sys.implementation.name,
               version=f'{version.major}.{version.minor}.{version.micro}-{version.releaselevel}{version.serial}')
try:
    tree = ast.parse(source)
except SyntaxError:
    print(json.dumps(dict(documents=[], tests=[], runtime=runtime,
                          error=traceback.format_exc())))
    sys.exit(0)
source_bytes = source.encode('utf-8')
starts = [0]
for ending in re.finditer(b'\r\n|\r|\n', source_bytes):
    starts.append(ending.end())
documents = []
tests = []

def visit(node, nested_function=False):
    function = isinstance(node, (ast.FunctionDef, ast.AsyncFunctionDef))
    container = isinstance(node, (ast.Module, ast.ClassDef)) or function
    if not container:
        for child in ast.iter_child_nodes(node):
            visit(child, nested_function)
        return
    doc = None
    if node.body and isinstance(node.body[0], ast.Expr):
        value = node.body[0].value
        if isinstance(value, ast.Constant) and isinstance(value.value, str):
            literal_start = starts[value.lineno - 1] + value.col_offset
            literal_end = starts[value.end_lineno - 1] + value.end_col_offset
            single_literal = False
            if repair:
                raw = source_bytes[literal_start:literal_end].decode('utf-8')
                try:
                    tokens = [token for token in tokenize.generate_tokens(io.StringIO(raw).readline)
                              if token.type not in (tokenize.ENDMARKER, tokenize.NL,
                                                    tokenize.NEWLINE)]
                    single_literal = (len(tokens) == 1 and tokens[0].type == tokenize.STRING
                                      and tokens[0].string == raw)
                except (IndentationError, tokenize.TokenError):
                    pass
            lines = re.split(r'\r\n|\r|\n', value.value)
            while lines and not lines[-1].strip():
                lines.pop()
            first = value.lineno
            while lines and not lines[0].strip():
                lines.pop(0)
                first += 1
            doc = dict(lines=[line.strip() for line in lines], first_line=first,
                       last_line=value.end_lineno,
                       offset=starts[value.lineno - 1] + value.col_offset,
                       literal_start=literal_start, literal_end=literal_end,
                       single_literal=single_literal,
                       value=value.value)
            documents.append(doc)
    if function and not nested_function and node.name.startswith('test_'):
        first_body = node.body[0]
        indent = source_bytes[starts[first_body.lineno - 1]:
                              starts[first_body.lineno - 1] + first_body.col_offset].decode('utf-8')
        tests.append(dict(name=node.name, line=node.lineno,
                          offset=starts[node.lineno - 1] + node.col_offset,
                          body_line=first_body.lineno,
                          body_start=starts[first_body.lineno - 1], indent=indent,
                          doc=doc))
    for child in node.body:
        visit(child, nested_function or function)

visit(tree)
code_signature = None
if repair:
    stripped = copy.deepcopy(tree)
    for current in ast.walk(stripped):
        if isinstance(current, (ast.Module, ast.ClassDef, ast.FunctionDef, ast.AsyncFunctionDef)):
            if current.body and isinstance(current.body[0], ast.Expr):
                value = current.body[0].value
                if isinstance(value, ast.Constant) and isinstance(value.value, str):
                    current.body = current.body[1:]
    code_signature = ast.dump(stripped, include_attributes=False)
print(json.dumps(dict(documents=documents, tests=tests, runtime=runtime,
                      code_signature=code_signature, error=None)))
"
}

#[derive(Debug, Deserialize)]
pub struct Document {
    pub lines: Vec<String>,
    pub first_line: usize,
    pub last_line: usize,
    pub offset: usize,
    pub literal_start: usize,
    pub literal_end: usize,
    pub value: String,
    pub single_literal: bool,
}

#[derive(Deserialize)]
pub struct Test {
    pub name: String,
    line: usize,
    pub offset: usize,
    pub body_line: usize,
    pub body_start: usize,
    pub indent: String,
    pub doc: Option<Document>,
}

#[derive(Deserialize)]
pub struct Scan {
    pub documents: Vec<Document>,
    pub tests: Vec<Test>,
    runtime: superloop_cli_common::PythonRuntime,
    pub code_signature: Option<String>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct Capabilities {
    ok: bool,
    runtime: superloop_cli_common::PythonRuntime,
}

const CAPABILITY_PROBE: &str = r#"
import ast
import json
import sys
version = sys.implementation.version
runtime = dict(implementation=sys.implementation.name,
               version='%s.%s.%s-%s%s' % (version.major, version.minor, version.micro,
                                         version.releaselevel, version.serial))
tree = ast.parse('def test_probe():\n    """example"""\n    pass\n')
node = tree.body[0].body[0].value
constant = getattr(ast, 'Constant', None)
ok = (getattr(sys.flags, 'isolated', 0) == 1 and constant is not None
      and isinstance(node, constant) and isinstance(node.value, str)
      and getattr(node, 'end_lineno', None) is not None)
print(json.dumps(dict(ok=ok, runtime=runtime)))
"#;

pub fn is_python(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "py")
}

/// The path convention is applied only after the corpus partition owns a file.
pub fn is_test_path(path: &Path) -> bool {
    is_python(path)
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("test_"))
        && ["ci", "tests"]
            .iter()
            .any(|directory| path.starts_with(directory))
}

fn run_reader(source: &str, repair: bool) -> Result<Scan, String> {
    let mut child = Command::new("python3")
        .args([
            "-I",
            "-c",
            reader(),
            if repair { "repair" } else { "judge" },
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("python-docstrings: cannot start python3: {error}"))?;
    let written = child
        .stdin
        .take()
        .ok_or("python-docstrings: missing input pipe")?
        .write_all(source.as_bytes());
    let output = child
        .wait_with_output()
        .map_err(|error| format!("python-docstrings: cannot wait for reader: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "python-docstrings: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    written.map_err(|error| format!("python-docstrings: cannot send source: {error}"))?;
    let scan: Scan = serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("python-docstrings: invalid reader result: {error}"))?;
    superloop_cli_common::observe_python_runtime(scan.runtime.clone())?;
    Ok(scan)
}

pub fn scan(source: &str) -> Result<Scan, String> {
    let scan = run_reader(source, false)?;
    if let Some(error) = &scan.error {
        return Err(format!(
            "python-docstrings: {error}. Newer syntax may need a newer interpreter"
        ));
    }
    Ok(scan)
}

fn scan_for_repair(source: &str) -> Result<Scan, String> {
    let scan = run_reader(source, true)?;
    if let Some(error) = &scan.error {
        return Err(format!(
            "python-docstrings: {error}. Newer syntax may need a newer interpreter"
        ));
    }
    Ok(scan)
}

/// Refuse an unusable Python reader before any command publishes a result.
///
/// # Errors
///
/// Returns the first reader capability, launch or protocol refusal with the
/// selected source path and a recovery instruction.
pub fn check_reader_readiness(
    plan: &crate::plan::ExecutionPlan,
    sources: &[crate::plan::ProfileSource],
) -> Result<(), String> {
    let sources: Vec<_> = sources
        .iter()
        .filter(|source| is_python(source.path()))
        .collect();
    let Some(first) = sources.first() else {
        return Ok(());
    };
    let path = crate::pattern::display_path(first.path());
    let remedy = "selected Python files feed the label graph even without an active test profile; provide a working python3 on PATH with isolated mode, string AST constants, source end positions and the reader JSON protocol, or globally ignore those files to exclude them from every check; see sec:indexlinter:python-test-reading in packages/superloop-lint/README.md";
    let output = Command::new("python3")
        .args(["-I", "-c", CAPABILITY_PROBE])
        .output()
        .map_err(|error| format!("python3 cannot start for {path}: {error}; {remedy}"))?;
    if !output.status.success() {
        return Err(format!(
            "python3 capability probe failed for {path}: {}; {remedy}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    let capability: Capabilities = serde_json::from_slice(&output.stdout).map_err(|error| {
        format!(
            "python3 capability probe answered outside its protocol for {path}: {error}; {remedy}"
        )
    })?;
    if !capability.ok {
        return Err(format!(
            "python3 runtime {} {} lacks isolated mode, string AST constants or source end positions for {path}; {remedy}",
            capability.runtime.implementation, capability.runtime.version
        ));
    }
    for source in sources {
        let Ok(text) = std::fs::read_to_string(plan.root().join(source.path())) else {
            continue;
        };
        run_reader(&text, false).map_err(|error| {
            format!(
                "python3 reader failed for {} (runtime {} {}): {error}; {remedy}",
                crate::pattern::display_path(source.path()),
                capability.runtime.implementation,
                capability.runtime.version
            )
        })?;
    }
    Ok(())
}

/// The outcome for one Python test site in a conservative docstring sweep.
pub enum RepairStatus {
    Kept,
    Inserted,
    Replaced,
    Refused(String),
}

struct ByteEdit {
    start: usize,
    end: usize,
    replacement: String,
}

/// Plan and verify edits against the reader's source spans before returning bytes to write.
///
/// # Errors
///
/// Returns an original-source reader refusal; no bytes have been written.
/// Candidate verification returns the original bytes with per-site refusals.
pub fn repair_source(
    source: &str,
    targets: &[(usize, String, String, bool)],
) -> Result<(String, Vec<RepairStatus>), String> {
    repair_source_with_candidate_scan(source, targets, scan_for_repair)
}

fn repair_source_with_candidate_scan(
    source: &str,
    targets: &[(usize, String, String, bool)],
    candidate_scan: impl FnOnce(&str) -> Result<Scan, String>,
) -> Result<(String, Vec<RepairStatus>), String> {
    let before = scan_for_repair(source)?;
    let ending = uniform_line_ending(source);
    let mut edits = Vec::new();
    let mut statuses = Vec::new();
    for (offset, name, wanted, colliding) in targets {
        let Some(test) = before
            .tests
            .iter()
            .find(|test| test.offset == *offset && test.name == *name)
        else {
            statuses.push(RepairStatus::Refused(format!(
                "the Python test moved before its expected label {wanted} could be written"
            )));
            continue;
        };
        if test
            .doc
            .as_ref()
            .and_then(|doc| doc.lines.last())
            .is_some_and(|line| line == wanted)
        {
            statuses.push(RepairStatus::Kept);
            continue;
        }
        if *colliding {
            statuses.push(RepairStatus::Refused(format!(
                "its identifier collides in this owner; rename the test before placing {wanted}"
            )));
            continue;
        }
        let Some(ending) = ending else {
            statuses.push(RepairStatus::Refused(format!(
                "mixed line endings prevent a lossless Python docstring edit; put {wanted} alone on the final nonblank docstring line manually"
            )));
            continue;
        };
        match plan_repair(source, test, wanted, ending) {
            Ok((status, edit)) => {
                statuses.push(status);
                edits.push(edit);
            }
            Err(reason) => statuses.push(RepairStatus::Refused(format!(
                "{reason}; put {wanted} alone on the final nonblank docstring line manually"
            ))),
        }
    }
    edits.sort_by_key(|edit| edit.start);
    if edits.windows(2).any(|pair| pair[0].end > pair[1].start) {
        return Ok(rollback(
            source,
            targets,
            statuses,
            "overlapping Python docstring edits prevent a safe write",
        ));
    }
    let mut rewritten = source.to_owned();
    for edit in edits.iter().rev() {
        if rewritten.get(edit.start..edit.end).is_none() {
            return Ok(rollback(
                source,
                targets,
                statuses,
                "a Python source span changed before writing",
            ));
        }
        rewritten.replace_range(edit.start..edit.end, &edit.replacement);
    }
    if edits.is_empty() {
        return Ok((rewritten, statuses));
    }
    if let Err(reason) = verify_candidate(&before, &rewritten, targets, &statuses, candidate_scan) {
        return Ok(rollback(source, targets, statuses, &reason));
    }
    Ok((rewritten, statuses))
}

fn rollback(
    source: &str,
    targets: &[(usize, String, String, bool)],
    statuses: Vec<RepairStatus>,
    cause: &str,
) -> (String, Vec<RepairStatus>) {
    let statuses = statuses
        .into_iter()
        .zip(targets)
        .map(|(status, (_, _, wanted, _))| match status {
            RepairStatus::Inserted | RepairStatus::Replaced => {
                RepairStatus::Refused(format!("{cause}; expected {wanted}"))
            }
            other => other,
        })
        .collect();
    (source.to_owned(), statuses)
}

fn verify_candidate(
    before: &Scan,
    rewritten: &str,
    targets: &[(usize, String, String, bool)],
    statuses: &[RepairStatus],
    candidate_scan: impl FnOnce(&str) -> Result<Scan, String>,
) -> Result<(), String> {
    let after = candidate_scan(rewritten)
        .map_err(|error| format!("candidate Python docstring did not parse: {error}"))?;
    if before.code_signature != after.code_signature {
        return Err("candidate Python code changed outside docstrings".to_owned());
    }
    if before.tests.len() != after.tests.len()
        || before
            .tests
            .iter()
            .zip(&after.tests)
            .any(|(old, new)| old.name != new.name)
    {
        return Err("candidate Python test identity changed".to_owned());
    }
    for ((offset, name, wanted, _), status) in targets.iter().zip(statuses) {
        if matches!(status, RepairStatus::Inserted | RepairStatus::Replaced) {
            let Some(index) = before
                .tests
                .iter()
                .position(|test| test.offset == *offset && test.name == *name)
            else {
                return Err("candidate Python test identity changed".to_owned());
            };
            if after.tests[index]
                .doc
                .as_ref()
                .and_then(|doc| doc.lines.last())
                != Some(wanted)
            {
                return Err(
                    "candidate Python docstring did not carry its expected label".to_owned(),
                );
            }
        }
    }
    verify_docstrings(before, &after, targets, statuses)
}

fn verify_docstrings(
    before: &Scan,
    after: &Scan,
    targets: &[(usize, String, String, bool)],
    statuses: &[RepairStatus],
) -> Result<(), String> {
    let mut old_edited = Vec::new();
    let mut new_edited = Vec::new();
    for ((offset, name, wanted, _), status) in targets.iter().zip(statuses) {
        if !matches!(status, RepairStatus::Inserted | RepairStatus::Replaced) {
            continue;
        }
        let Some(index) = before
            .tests
            .iter()
            .position(|test| test.offset == *offset && test.name == *name)
        else {
            return Err("candidate Python test identity changed".to_owned());
        };
        let old = before.tests[index].doc.as_ref();
        let Some(new) = after.tests[index].doc.as_ref() else {
            return Err("candidate Python docstring disappeared".to_owned());
        };
        if let Some(old) = old {
            old_edited.push(old.offset);
        }
        new_edited.push(new.offset);
        verify_edited_docstring(old, new, wanted, status)?;
    }
    let old_other: Vec<_> = before
        .documents
        .iter()
        .filter(|doc| !old_edited.contains(&doc.offset))
        .map(|doc| &doc.value)
        .collect();
    let new_other: Vec<_> = after
        .documents
        .iter()
        .filter(|doc| !new_edited.contains(&doc.offset))
        .map(|doc| &doc.value)
        .collect();
    if old_other != new_other {
        return Err("candidate Python changed an unedited docstring".to_owned());
    }
    Ok(())
}

fn verify_edited_docstring(
    old: Option<&Document>,
    new: &Document,
    wanted: &str,
    status: &RepairStatus,
) -> Result<(), String> {
    let Some((new_label, prefix)) = new.lines.split_last() else {
        return Err("candidate Python docstring lost its label".to_owned());
    };
    if new_label != wanted {
        return Err("candidate Python docstring has the wrong label".to_owned());
    }
    match (old, status) {
        (None, RepairStatus::Inserted) if prefix.is_empty() => Ok(()),
        (Some(old), RepairStatus::Inserted) => {
            let authored = if prefix.last().is_some_and(String::is_empty) {
                &prefix[..prefix.len() - 1]
            } else {
                prefix
            };
            if authored == old.lines.as_slice() {
                Ok(())
            } else {
                Err("candidate Python changed authored docstring lines".to_owned())
            }
        }
        (Some(old), RepairStatus::Replaced)
            if old
                .lines
                .last()
                .is_some_and(|line| crate::profile::is_sole_test_attestation(line))
                && old.lines.len() == new.lines.len()
                && old.lines[..old.lines.len() - 1] == *prefix =>
        {
            Ok(())
        }
        _ => Err("candidate Python docstring edit did not preserve authored lines".to_owned()),
    }
}

fn uniform_line_ending(source: &str) -> Option<&'static str> {
    let bytes = source.as_bytes();
    let mut ending = None;
    let mut index = 0;
    while index < bytes.len() {
        let found = match bytes[index] {
            b'\r' if bytes.get(index + 1) == Some(&b'\n') => {
                index += 1;
                Some("\r\n")
            }
            b'\r' => Some("\r"),
            b'\n' => Some("\n"),
            _ => None,
        };
        if let Some(found) = found {
            if ending.is_some_and(|prior| prior != found) {
                return None;
            }
            ending = Some(found);
        }
        index += 1;
    }
    Some(ending.unwrap_or("\n"))
}

fn plan_repair(
    source: &str,
    test: &Test,
    wanted: &str,
    ending: &str,
) -> Result<(RepairStatus, ByteEdit), String> {
    let Some(doc) = &test.doc else {
        return plan_missing_doc(test, wanted, ending);
    };
    if !doc.single_literal {
        return Err("its docstring uses concatenated or nonliteral source".to_owned());
    }
    let Some(raw) = source.get(doc.literal_start..doc.literal_end) else {
        return Err("its docstring source span is not reliable".to_owned());
    };
    let delimiter = if raw.starts_with("\"\"\"") && raw.ends_with("\"\"\"") {
        "\"\"\""
    } else if raw.starts_with("'''") && raw.ends_with("'''") {
        "'''"
    } else {
        return Err("its docstring has a prefix or unsupported quote shape".to_owned());
    };
    if raw.len() < 2 * delimiter.len() || !raw.contains(ending) {
        return Err("its one-line docstring needs a manual multiline rewrite".to_owned());
    }
    let interior = &raw[delimiter.len()..raw.len() - delimiter.len()];
    if interior.contains('\\') || interior.replace("\r\n", "\n").replace('\r', "\n") != doc.value {
        return Err("escapes or line continuations prevent a lossless docstring map".to_owned());
    }
    let close_start = doc.literal_end - delimiter.len();
    let close_line_start = source[..close_start]
        .rfind(['\r', '\n'])
        .map_or(0, |at| at + 1);
    let Some(close_prefix) = source.get(close_line_start..close_start) else {
        return Err("the closing delimiter span is not reliable".to_owned());
    };
    if !close_prefix.chars().all(|ch| ch == ' ' || ch == '\t') {
        return Err("its closing delimiter shares a content line".to_owned());
    }
    let mut insert_at = close_line_start;
    let mut prior_start = close_line_start;
    while prior_start > doc.literal_start {
        let previous = &source[..prior_start.saturating_sub(ending.len())];
        let start = previous.rfind(['\r', '\n']).map_or(0, |at| at + 1);
        let line = &source[start..prior_start];
        if line.trim().is_empty() {
            insert_at = start;
            prior_start = start;
        } else {
            break;
        }
    }
    let previous = &source[..insert_at.saturating_sub(ending.len())];
    let content_start = previous.rfind(['\r', '\n']).map_or(0, |at| at + 1);
    let content_line = source[content_start..insert_at].trim();
    let final_line = doc.lines.last().map(String::as_str).unwrap_or_default();
    if !crate::profile::misplaced_labels_in_lines(&doc.lines).is_empty() {
        return Err("an earlier test label would remain misplaced".to_owned());
    }
    if crate::profile::is_sole_test_attestation(final_line) {
        if content_start <= doc.literal_start || content_line != final_line {
            return Err(
                "the wrong test label is not safely isolated on a physical line".to_owned(),
            );
        }
        let line_end = insert_at.saturating_sub(ending.len());
        let indent_len = source[content_start..line_end].len()
            - source[content_start..line_end].trim_start().len();
        return Ok((
            RepairStatus::Replaced,
            ByteEdit {
                start: content_start + indent_len,
                end: line_end,
                replacement: wanted.to_owned(),
            },
        ));
    }
    if final_line.contains('´') && !crate::profile::line_holds_claim(final_line) {
        return Err("its final line mixes a label with authored words".to_owned());
    }
    let separator = if doc.lines.is_empty() || crate::profile::line_holds_claim(final_line) {
        String::new()
    } else {
        ending.to_owned()
    };
    Ok((
        RepairStatus::Inserted,
        ByteEdit {
            start: insert_at,
            end: insert_at,
            replacement: format!("{separator}{close_prefix}{wanted}{ending}"),
        },
    ))
}

fn plan_missing_doc(
    test: &Test,
    wanted: &str,
    ending: &str,
) -> Result<(RepairStatus, ByteEdit), String> {
    if test.body_line == test.line {
        return Err("its one-line suite has no separate first-statement line".to_owned());
    }
    if test.indent.is_empty() || !test.indent.chars().all(|ch| ch == ' ' || ch == '\t') {
        return Err("its body indentation is ambiguous".to_owned());
    }
    Ok((
        RepairStatus::Inserted,
        ByteEdit {
            start: test.body_start,
            end: test.body_start,
            replacement: format!("{}\"\"\"{wanted}\"\"\"{ending}", test.indent),
        },
    ))
}

pub fn tests(package: &str, path: &Path, source: &str) -> Result<Vec<TestFunction>, String> {
    Ok(scan(source)?
        .tests
        .into_iter()
        .map(|test| {
            let doc = test
                .doc
                .map(|doc| DocComment::from_lines(doc.lines, doc.first_line, doc.last_line));
            TestFunction::from_documentation(
                package,
                path,
                &test.name,
                Location::new(path, source, test.offset),
                test.line,
                doc,
            )
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::{
        RepairStatus, plan_repair, repair_source, repair_source_with_candidate_scan,
        scan_for_repair,
    };

    /// The private planner keeps exact source spans and authored text for its
    /// four standard-place decisions.
    ///
    /// # Panics
    /// Panics only if a fixture scan or its planned edit differs from the expected bytes.
    ///
    /// ´claim:fix:python-planner-maps-standard-place-decisions-to-exact-bytes´
    /// ´test:unit:python-planner-maps-standard-place-decisions-to-exact-bytes´
    #[test]
    fn python_planner_maps_standard_place_decisions_to_exact_bytes() {
        let wanted = "´test:integration:test_case´";
        let cases = [
            (
                "def test_case():\n    pass\n",
                "    pass",
                "",
                format!("    \"\"\"{wanted}\"\"\"\n"),
                "inserted",
            ),
            (
                "def test_case():\n    \"\"\"Checks.\n\n    ´test:integration:old-name´\n    \"\"\"\n    pass\n",
                "´test:integration:old-name´",
                "´test:integration:old-name´",
                wanted.to_owned(),
                "replaced",
            ),
            (
                "def test_case():\n    \"\"\"Checks.\n\n    ´claim:carrier:does-work´\n    \"\"\"\n    pass\n",
                "    \"\"\"\n    pass",
                "",
                format!("    {wanted}\n"),
                "inserted",
            ),
            (
                "def test_case():\n    \"\"\"´test:integration:old-name´\n    Checks.\n    \"\"\"\n    pass\n",
                "",
                "",
                String::new(),
                "refused",
            ),
        ];
        for (source, marker, old, replacement, expected) in cases {
            let scan = scan_for_repair(source).expect("source scan");
            let test = &scan.tests[0];
            let result = plan_repair(source, test, wanted, "\n");
            if expected == "refused" {
                assert!(result.is_err_and(|reason| reason.contains("earlier test label")));
                continue;
            }
            let (status, edit) = result.unwrap_or_else(|reason| panic!("{reason}"));
            assert!(
                matches!(
                    (&status, expected),
                    (RepairStatus::Inserted, "inserted") | (RepairStatus::Replaced, "replaced")
                ),
                "{expected}"
            );
            let start = source.find(marker).expect("edit marker");
            assert_eq!(edit.start, start, "{expected}");
            assert_eq!(edit.end, start + old.len(), "{expected}");
            assert_eq!(edit.replacement, replacement, "{expected}");
        }
    }

    /// Correct sites stay correct when another site cannot be safely edited.
    ///
    /// # Panics
    /// Panics only if a fixture scan or per-site outcome differs from the expected result.
    ///
    /// ´claim:fix:python-repair-keeps-correct-sites-with-endings-and-collisions´
    /// ´test:unit:python-repair-keeps-correct-sites-with-endings-and-collisions´
    #[test]
    fn python_repair_keeps_correct_sites_with_endings_and_collisions() {
        let correct =
            "def test_correct():\n    \"\"\"´test:integration:test-correct´\"\"\"\n    pass\n";
        let missing_lf = "def test_missing():\n    pass\n";
        let missing_crlf = "def test_missing():\r\n    pass\r\n";
        let correct_target = (
            0,
            "test_correct".to_owned(),
            "´test:integration:test-correct´".to_owned(),
            false,
        );
        for (source, colliding, reason) in [
            (
                format!("{correct}{missing_crlf}"),
                false,
                "mixed line endings",
            ),
            (
                format!("{correct}{missing_lf}"),
                true,
                "collides in this owner",
            ),
        ] {
            let missing_target = (
                source.find("def test_missing").expect("second test"),
                "test_missing".to_owned(),
                "´test:integration:test-missing´".to_owned(),
                colliding,
            );
            let (rewritten, statuses) =
                repair_source(&source, &[correct_target.clone(), missing_target])
                    .expect("local refusal");
            assert_eq!(rewritten, source);
            assert!(matches!(statuses[0], RepairStatus::Kept));
            assert!(matches!(
                &statuses[1],
                RepairStatus::Refused(detail) if detail.contains(reason)
            ));
        }
    }

    /// Candidate rejection refuses only tentative edits and preserves
    /// correct and locally refused sites when a file rolls back.
    ///
    /// # Panics
    /// Panics only if a fixture scan or rollback outcome differs from the expected result.
    ///
    /// ´claim:fix:python-candidate-verifier-rolls-back-per-site-decisions´
    /// ´test:unit:python-candidate-verifier-rolls-back-per-site-decisions´
    #[test]
    fn python_candidate_verifier_rolls_back_per_site_decisions() {
        let source = "def test_correct():\n    \"\"\"´test:integration:test-correct´\"\"\"\n    pass\n\ndef test_repairable():\n    \"\"\"Explains.\n    \"\"\"\n    pass\n\ndef test_unsafe():\n    \"\"\"One line.\"\"\"\n    pass\n";
        let wanted = "´test:integration:test-repairable´";
        let targets = [
            (
                0,
                "test_correct".to_owned(),
                "´test:integration:test-correct´".to_owned(),
                false,
            ),
            (
                source.find("def test_repairable").expect("repairable"),
                "test_repairable".to_owned(),
                wanted.to_owned(),
                false,
            ),
            (
                source.find("def test_unsafe").expect("unsafe"),
                "test_unsafe".to_owned(),
                "´test:integration:test-unsafe´".to_owned(),
                false,
            ),
        ];
        for (defect, cause) in [
            ("code", "candidate Python code changed outside docstrings"),
            ("identity", "candidate Python test identity changed"),
            ("label", "candidate Python docstring did not carry"),
            (
                "authored",
                "candidate Python changed authored docstring lines",
            ),
            ("unedited", "candidate Python changed an unedited docstring"),
        ] {
            let (rewritten, statuses) =
                repair_source_with_candidate_scan(source, &targets, |candidate| {
                    let mut scan = scan_for_repair(candidate)?;
                    match defect {
                        "code" => scan.code_signature = Some("changed code".to_owned()),
                        "identity" => scan.tests[1].name = "test_changed".to_owned(),
                        "label" => {
                            *scan.tests[1]
                                .doc
                                .as_mut()
                                .expect("candidate doc")
                                .lines
                                .last_mut()
                                .expect("last line") = "wrong label".to_owned();
                        }
                        "authored" => {
                            scan.tests[1].doc.as_mut().expect("candidate doc").lines[0] =
                                "Changed words.".to_owned();
                        }
                        "unedited" => scan.documents[0].value = "Changed correct doc.".to_owned(),
                        _ => unreachable!("table defect"),
                    }
                    Ok(scan)
                })
                .expect("candidate refusal is per-site");
            assert_eq!(rewritten, source, "{defect}");
            assert!(matches!(statuses[0], RepairStatus::Kept), "{defect}");
            assert!(
                matches!(&statuses[1], RepairStatus::Refused(reason) if reason.contains(cause) && reason.contains(wanted)),
                "{defect}"
            );
            assert!(
                matches!(&statuses[2], RepairStatus::Refused(reason) if reason.contains("one-line docstring") && !reason.contains(cause)),
                "{defect}"
            );
        }
    }

    /// Verifier and overlap rollback report the file cause with each tentative
    /// site's own expected label.
    ///
    /// # Panics
    /// Panics only if a rejected candidate changes source or misreports a site.
    ///
    /// ´claim:fix:python-rollback-names-each-site-for-verifier-and-overlap´
    /// ´test:unit:python-rollback-names-each-site-for-verifier-and-overlap´
    #[test]
    fn python_rollback_names_each_site_for_verifier_and_overlap() {
        let source = "def test_first():\n    \"\"\"First explanation.\n    \"\"\"\n    pass\n\ndef test_second():\n    \"\"\"Second explanation.\n    \"\"\"\n    pass\n";
        let first = "´test:integration:test-first´";
        let second = "´test:integration:test-second´";
        let first_target = (0, "test_first".to_owned(), first.to_owned(), false);
        let targets = [
            first_target.clone(),
            (
                source.find("def test_second").expect("second test"),
                "test_second".to_owned(),
                second.to_owned(),
                false,
            ),
        ];
        let (rewritten, statuses) =
            repair_source_with_candidate_scan(source, &targets, |candidate| {
                let mut scan = scan_for_repair(candidate)?;
                *scan.tests[0]
                    .doc
                    .as_mut()
                    .expect("candidate doc")
                    .lines
                    .last_mut()
                    .expect("last line") = "wrong label".to_owned();
                Ok(scan)
            })
            .expect("two-site candidate refusal");
        assert_eq!(rewritten, source);
        let cause = "candidate Python docstring did not carry its expected label";
        for (status, wanted, other) in
            [(&statuses[0], first, second), (&statuses[1], second, first)]
        {
            assert!(
                matches!(status, RepairStatus::Refused(reason) if reason == &format!("{cause}; expected {wanted}") && !reason.contains(other)),
                "each tentative site names only its own expected label"
            );
        }

        let overlap_source = "def test_first():\n    \"\"\"First explanation.\n\n    ´test:unit:stale´\n    \"\"\"\n    pass\n";
        let (rewritten, statuses) =
            repair_source(overlap_source, &[first_target.clone(), first_target])
                .expect("overlapping targets refuse per site");
        assert_eq!(rewritten, overlap_source);
        assert!(statuses.iter().all(|status| matches!(
            status,
            RepairStatus::Refused(reason)
                if reason == &format!(
                    "overlapping Python docstring edits prevent a safe write; expected {first}"
                )
        )));
    }
}
