//! Pure classification of supplied paths for publication.

use std::collections::{BTreeMap, BTreeSet};

/// A checked repository-relative path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RelPath(String);

impl RelPath {
    /// Validate a relative path.
    ///
    /// # Errors
    /// Returns an unsafe-path issue for a path that could escape or ambiguously name a file.
    pub fn new(path: impl Into<String>) -> Result<Self, Issue> {
        let path = path.into();
        if !safe_path(&path) {
            return Err(Issue::new(IssueKind::UnsafePath, path));
        }
        Ok(Self(path))
    }

    /// The original path spelling.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A component-glob rule or literal directory prefix.
#[derive(Debug, Clone)]
pub struct Rule {
    pub pattern: String,
    pub class: Class,
    pub reserved: bool,
}

impl Rule {
    /// Whether this rule matches one already checked path.
    #[must_use]
    pub fn matches(&self, path: &RelPath) -> bool {
        matches_path(&self.pattern, path.as_str())
    }
}

/// Whether one rule selects or excludes its matched path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Include,
    Exclude,
}

/// A subset of the supplied paths. Roots include all descendants; inputs are exact.
#[derive(Debug, Clone, Default)]
pub struct Scope {
    pub roots: Vec<RelPath>,
    pub inputs: Vec<RelPath>,
}

/// One selected source moved to a different destination.
#[derive(Debug, Clone)]
pub struct Relocation {
    pub source: RelPath,
    pub destination: RelPath,
}

/// A caller-generated destination, optionally replacing one selected source.
#[derive(Debug, Clone)]
pub struct Generated {
    pub destination: RelPath,
    pub replaces: Option<RelPath>,
}

/// All caller-supplied selection policy.
#[derive(Debug, Clone, Default)]
pub struct Spec {
    pub scope: Option<Scope>,
    pub rules: Vec<Rule>,
    pub must_exist: Vec<RelPath>,
    pub relocations: Vec<Relocation>,
    pub generated: Vec<Generated>,
}

/// A declaration checked for pattern and mapping errors.
#[derive(Debug, Clone)]
pub struct Plan(Spec);

/// One source and its effective destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapping {
    pub source: RelPath,
    pub destination: RelPath,
}

/// Complete valid selection and its counts.
#[derive(Debug, Clone)]
pub struct Selection {
    pub mappings: Vec<Mapping>,
    pub tracked: usize,
    pub excluded: usize,
}

/// A reason a declaration or supplied path set cannot produce a publication.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum IssueKind {
    UnsafePath,
    InvalidRule,
    DuplicateDeclaration,
    MustExistMissing,
    Unclassified,
    MultiplyClassified,
    RedundantInputRule,
    DeadRule,
    UnselectedRelocation,
    DestinationCollision,
}

/// One typed defect. `path` is the primary subject; `other` identifies a collision peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    pub kind: IssueKind,
    pub path: String,
    pub other: Option<String>,
}

impl Issue {
    fn new(kind: IssueKind, path: impl Into<String>) -> Self {
        Self {
            kind,
            path: path.into(),
            other: None,
        }
    }

    fn collision(path: &str, other: &str) -> Self {
        Self {
            kind: IssueKind::DestinationCollision,
            path: path.into(),
            other: Some(other.into()),
        }
    }
}

impl Plan {
    /// Validate and retain a specification.
    ///
    /// # Errors
    /// Returns all detected declaration defects in deterministic order.
    pub fn new(spec: Spec) -> Result<Self, Vec<Issue>> {
        let mut issues = Vec::new();
        let mut seen = BTreeSet::new();
        if let Some(scope) = &spec.scope {
            for path in scope.roots.iter().chain(&scope.inputs) {
                if !seen.insert(path.as_str()) {
                    issues.push(Issue::new(IssueKind::DuplicateDeclaration, path.as_str()));
                }
            }
        }
        seen.clear();
        for rule in &spec.rules {
            let stem = rule.pattern.strip_suffix('/').unwrap_or(&rule.pattern);
            if !safe_path(stem)
                || rule.pattern.contains("**")
                || rule.pattern.contains(['[', ']', '\\'])
            {
                issues.push(Issue::new(IssueKind::InvalidRule, &rule.pattern));
            }
        }
        for path in &spec.must_exist {
            if !seen.insert(path.as_str()) {
                issues.push(Issue::new(IssueKind::DuplicateDeclaration, path.as_str()));
            }
        }
        seen.clear();
        let mut destinations = BTreeSet::new();
        for row in &spec.relocations {
            if row.source == row.destination
                || !seen.insert(row.source.as_str())
                || !destinations.insert(row.destination.as_str())
            {
                issues.push(Issue::new(
                    IssueKind::DuplicateDeclaration,
                    row.source.as_str(),
                ));
            }
        }
        for generated in &spec.generated {
            if !destinations.insert(generated.destination.as_str())
                && !spec.relocations.iter().any(|row| {
                    row.destination == generated.destination
                        && generated.replaces.as_ref() == Some(&row.source)
                })
            {
                issues.push(Issue::new(
                    IssueKind::DuplicateDeclaration,
                    generated.destination.as_str(),
                ));
            }
        }
        sort_issues(&mut issues);
        if issues.is_empty() {
            Ok(Self(spec))
        } else {
            Err(issues)
        }
    }

    /// Classify a complete supplied path set and validate its destinations.
    ///
    /// # Errors
    /// Returns typed defects; an invalid selection is never returned as publishable.
    pub fn select(&self, paths: &[RelPath]) -> Result<Selection, Vec<Issue>> {
        let spec = &self.0;
        let mut issues = Vec::new();
        let mut hits = vec![0_usize; spec.rules.len()];
        let scoped: Vec<_> = paths
            .iter()
            .filter(|path| spec.scope.as_ref().is_none_or(|scope| scope.contains(path)))
            .collect();
        let present: BTreeSet<_> = scoped.iter().map(|path| path.as_str()).collect();
        let mut included = Vec::new();
        let mut excluded = 0;
        for path in &spec.must_exist {
            if !present.contains(path.as_str()) {
                issues.push(Issue::new(IssueKind::MustExistMissing, path.as_str()));
            }
        }
        for path in &scoped {
            let matched: Vec<_> = spec
                .rules
                .iter()
                .enumerate()
                .filter_map(|(index, rule)| {
                    if matches_path(&rule.pattern, path.as_str()) {
                        hits[index] += 1;
                        Some(rule.class)
                    } else {
                        None
                    }
                })
                .collect();
            if spec
                .scope
                .as_ref()
                .is_some_and(|scope| scope.inputs.contains(path))
            {
                if !matched.is_empty() {
                    issues.push(Issue::new(IssueKind::RedundantInputRule, path.as_str()));
                }
                included.push((*path).clone());
                continue;
            }
            match matched.as_slice() {
                [Class::Include] => included.push((*path).clone()),
                [Class::Exclude] => excluded += 1,
                [] => issues.push(Issue::new(IssueKind::Unclassified, path.as_str())),
                _ => issues.push(Issue::new(IssueKind::MultiplyClassified, path.as_str())),
            }
        }
        for (rule, count) in spec.rules.iter().zip(hits) {
            if count == 0 && !rule.reserved {
                issues.push(Issue::new(IssueKind::DeadRule, &rule.pattern));
            }
        }
        included.sort();
        let moves: BTreeMap<_, _> = spec
            .relocations
            .iter()
            .map(|row| (row.source.as_str(), &row.destination))
            .collect();
        for row in &spec.relocations {
            if included.binary_search(&row.source).is_err() {
                issues.push(Issue::new(
                    IssueKind::UnselectedRelocation,
                    row.source.as_str(),
                ));
            }
        }
        let mappings = included
            .into_iter()
            .map(|source| {
                let destination = moves
                    .get(source.as_str())
                    .copied()
                    .cloned()
                    .unwrap_or_else(|| source.clone());
                Mapping {
                    source,
                    destination,
                }
            })
            .collect();
        self.finish(scoped.len(), excluded, mappings, issues)
    }

    fn finish(
        &self,
        tracked: usize,
        excluded: usize,
        mappings: Vec<Mapping>,
        mut issues: Vec<Issue>,
    ) -> Result<Selection, Vec<Issue>> {
        let mut generated = BTreeMap::new();
        for row in &self.0.generated {
            generated.insert(
                row.destination.as_str(),
                row.replaces.as_ref().map(RelPath::as_str),
            );
        }
        let mut selected_destinations = BTreeMap::new();
        for mapping in &mappings {
            if let Some(replaces) = generated.get(mapping.destination.as_str())
                && *replaces != Some(mapping.source.as_str())
            {
                issues.push(Issue::collision(
                    mapping.destination.as_str(),
                    mapping.source.as_str(),
                ));
            }
            if let Some(previous) =
                selected_destinations.insert(mapping.destination.as_str(), mapping.source.as_str())
            {
                let peer = if previous == mapping.destination.as_str() {
                    mapping.source.as_str()
                } else {
                    previous
                };
                issues.push(Issue::collision(mapping.destination.as_str(), peer));
            }
        }
        let all: BTreeSet<_> = generated
            .keys()
            .copied()
            .chain(selected_destinations.keys().copied())
            .collect();
        for destination in &all {
            for (index, _) in destination.match_indices('/') {
                let prefix = &destination[..index];
                if all.contains(prefix) {
                    issues.push(Issue::collision(destination, prefix));
                }
            }
        }
        sort_issues(&mut issues);
        if issues.is_empty() {
            Ok(Selection {
                mappings,
                tracked,
                excluded,
            })
        } else {
            Err(issues)
        }
    }
}

impl Scope {
    fn contains(&self, path: &RelPath) -> bool {
        self.inputs.contains(path)
            || self
                .roots
                .iter()
                .any(|root| path.as_str().starts_with(&format!("{}/", root.as_str())))
    }
}

fn sort_issues(issues: &mut Vec<Issue>) {
    issues.sort_by(|a, b| (&a.path, a.kind, &a.other).cmp(&(&b.path, b.kind, &b.other)));
    issues.dedup();
}

fn safe_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\0', '\n', '\r', '\\'])
        && path.split('/').all(|part| {
            !part.is_empty() && part != "." && part != ".." && !part.eq_ignore_ascii_case(".git")
        })
}

fn matches_path(pattern: &str, path: &str) -> bool {
    if pattern.ends_with('/') {
        return path.starts_with(pattern);
    }
    let mut parts = path.split('/');
    pattern.split('/').all(|part| {
        parts
            .next()
            .is_some_and(|value| glob_component(part.as_bytes(), value.as_bytes()))
    }) && parts.next().is_none()
}

fn glob_component(pattern: &[u8], text: &[u8]) -> bool {
    let mut previous = vec![false; text.len() + 1];
    previous[0] = true;
    for byte in pattern {
        let mut next = vec![false; text.len() + 1];
        if *byte == b'*' {
            next[0] = previous[0];
        }
        for (index, value) in text.iter().enumerate() {
            next[index + 1] = if *byte == b'*' {
                previous[index + 1] || next[index]
            } else {
                previous[index] && (*byte == b'?' || byte == value)
            };
        }
        previous = next;
    }
    previous[text.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(value: &str) -> RelPath {
        RelPath::new(value).expect("valid path")
    }

    /// # Panics
    /// Panics only if the independent selection contract changes unexpectedly.
    /// ´test:unit:consumer-selects-and-relocates-exactly-once´
    #[test]
    fn consumer_selects_and_relocates_exactly_once() {
        let plan = Plan::new(Spec {
            scope: Some(Scope {
                roots: vec![path("crate")],
                inputs: vec![path("README-source.md")],
            }),
            rules: vec![Rule {
                pattern: "crate/".into(),
                class: Class::Include,
                reserved: false,
            }],
            must_exist: vec![path("crate/Cargo.toml"), path("README-source.md")],
            relocations: vec![Relocation {
                source: path("README-source.md"),
                destination: path("README.md"),
            }],
            generated: vec![Generated {
                destination: path("Cargo.toml"),
                replaces: None,
            }],
        })
        .expect("valid plan");
        let selection = plan
            .select(&[
                path("crate/Cargo.toml"),
                path("crate/src/lib.rs"),
                path("README-source.md"),
                path("private.txt"),
            ])
            .expect("valid selection");
        assert_eq!(selection.tracked, 3);
        assert_eq!(selection.excluded, 0);
        assert_eq!(
            selection
                .mappings
                .iter()
                .map(|m| (m.source.as_str(), m.destination.as_str()))
                .collect::<Vec<_>>(),
            [
                ("README-source.md", "README.md"),
                ("crate/Cargo.toml", "crate/Cargo.toml"),
                ("crate/src/lib.rs", "crate/src/lib.rs")
            ]
        );
    }

    /// # Panics
    /// Panics only if collision or incomplete classification becomes publishable.
    /// ´test:unit:invalid-selection-has-only-issues´
    #[test]
    fn invalid_selection_has_only_issues() {
        let plan = Plan::new(Spec {
            rules: vec![Rule {
                pattern: "a*".into(),
                class: Class::Include,
                reserved: false,
            }],
            generated: vec![Generated {
                destination: path("a"),
                replaces: None,
            }],
            ..Spec::default()
        })
        .expect("valid plan");
        let issues = plan
            .select(&[path("a"), path("unknown")])
            .expect_err("must refuse");
        assert!(
            issues
                .iter()
                .any(|i| i.kind == IssueKind::DestinationCollision)
        );
        assert!(issues.iter().any(|i| i.kind == IssueKind::Unclassified));

        let plan = Plan::new(Spec {
            rules: vec![
                Rule {
                    pattern: "README.md".into(),
                    class: Class::Include,
                    reserved: false,
                },
                Rule {
                    pattern: "docs/".into(),
                    class: Class::Include,
                    reserved: false,
                },
            ],
            relocations: vec![Relocation {
                source: path("docs/shared.md"),
                destination: path("README.md"),
            }],
            ..Spec::default()
        })
        .expect("valid plan");
        let issues = plan
            .select(&[path("README.md"), path("docs/shared.md")])
            .expect_err("destination collision");
        assert!(
            issues
                .iter()
                .any(|issue| issue.kind == IssueKind::DestinationCollision
                    && issue.path == "README.md"
                    && issue.other.as_deref() == Some("docs/shared.md")),
            "{issues:?}"
        );
    }
}
