//! The versioned publication selection, shared by the cut and repository check.

use serde::{Deserialize, Serialize};

/// Read Git's complete tracked set, without treating ignored paths as exclusions.
///
/// # Errors
/// Returns a diagnostic if Git fails or a tracked filename is not UTF-8.
pub fn tracked_paths(root: &std::path::Path) -> Result<Vec<String>, String> {
    let output = std::process::Command::new("git")
        .args(["ls-files", "-z", "--cached"])
        .current_dir(root)
        .output()
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err("cannot enumerate tracked public-set paths".into());
    }
    let mut paths = output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| {
            String::from_utf8(part.to_vec()).map_err(|_| "non-UTF-8 tracked path".to_owned())
        })
        .collect::<Result<Vec<_>, _>>()?;
    paths.sort();
    paths.dedup();
    Ok(paths)
}

/// One strict publication declaration.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    namespace: String,
    version: [u64; 3],
    #[serde(default)]
    scope: Option<Scope>,
    #[serde(default)]
    relocations: Vec<Relocation>,
    include: Rows,
    exclude: Rows,
    #[serde(default)]
    reserved: Rows,
    pub public: Public,
}

/// Source paths to classify for a publication drawn from part of the tree.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    /// Exact package roots below `packages/`.
    pub packages: Vec<String>,
    /// Exact paths to additional source files, relative to the source root.
    pub inputs: Vec<String>,
}

/// An explicit move of one selected source file in the projected tree.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Relocation {
    pub source: String,
    pub destination: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Rows {
    rows: Vec<Row>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    pattern: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    reserved: bool,
}

/// Public repository name and source-relative tree entry points.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Public {
    pub name: String,
    pub version: Option<String>,
    pub readme: String,
    pub licence_code: String,
    pub licence_docs: String,
    /// Generated unpublished-label register destination, when publication needs one.
    pub unpublished: Option<String>,
}

/// Measured classification of the complete tracked set.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Selection {
    pub tracked: usize,
    pub included: Vec<String>,
    pub excluded: usize,
    pub issues: Vec<String>,
}

impl Manifest {
    /// The exact source scope, if this is a scoped publication.
    #[must_use]
    pub const fn scope(&self) -> Option<&Scope> {
        self.scope.as_ref()
    }

    /// Declared source-to-destination moves of named inputs.
    #[must_use]
    pub fn relocations(&self) -> &[Relocation] {
        &self.relocations
    }

    /// The source-side exclusion selector classifying a path, if there is one.
    #[must_use]
    pub fn excluded_class(&self, path: &str) -> Option<&str> {
        if self
            .scope
            .as_ref()
            .is_some_and(|scope| !scope.contains(path))
        {
            return None;
        }
        self.rows().find_map(|(row, excluded, _)| {
            (excluded && matches_path(&row.pattern, path)).then_some(row.pattern.as_str())
        })
    }
    /// Decode a whole-tree declaration without accepting a scoped projection.
    ///
    /// # Errors
    /// Returns the parse or schema defect, including an unexpected scope.
    pub fn parse(text: &str) -> Result<Self, String> {
        let manifest = Self::decode(text)?;
        if manifest.scope.is_some() {
            return Err("scoped public-set requires the scoped reader".into());
        }
        Ok(manifest)
    }

    /// Decode a scoped declaration without accepting whole-tree manifests.
    ///
    /// # Errors
    /// Returns the parse or schema defect, including a missing scope.
    pub fn parse_scoped(text: &str) -> Result<Self, String> {
        let manifest = Self::decode(text)?;
        if manifest.scope.is_none() {
            return Err("scoped public-set requires a scope".into());
        }
        Ok(manifest)
    }

    fn decode(text: &str) -> Result<Self, String> {
        let manifest: Self = toml::from_str(text).map_err(|error| error.to_string())?;
        if manifest.namespace != "org.superloop-tools.public-set" || manifest.version != [1, 0, 0] {
            return Err("public-set requires namespace org.superloop-tools.public-set and version [1, 0, 0]".into());
        }
        if let Some(scope) = &manifest.scope {
            scope.validate()?;
        } else if !manifest.relocations.is_empty() {
            return Err("public-set relocations require a scope".into());
        }
        validate_relocations(&manifest)?;
        if manifest.public.name.trim().is_empty()
            || manifest.public.name.chars().any(char::is_control)
        {
            return Err("public-set requires a non-empty single-line public.name".into());
        }
        if let Some(version) = &manifest.public.version {
            let parts: Vec<_> = version.split('.').collect();
            if parts.len() != 3
                || parts.iter().any(|part| {
                    part.is_empty()
                        || !part.bytes().all(|byte| byte.is_ascii_digit())
                        || (part.len() > 1 && part.starts_with('0'))
                })
            {
                return Err("public-set public.version must be X.Y.Z".into());
            }
        }
        for (row, excluded, _) in manifest.rows() {
            if !safe_path(row.pattern.trim_end_matches('/'))
                || row.pattern.contains("**")
                || row.pattern.contains(['[', ']', '\\'])
                || (excluded && row.reason.trim().is_empty())
            {
                return Err(format!(
                    "invalid public-set row: {} (exclusions require a reason)",
                    row.pattern
                ));
            }
        }
        if !safe_path(&manifest.public.readme)
            || manifest.public.readme.contains(['*', '?'])
            || !safe_path(&manifest.public.licence_code)
            || manifest.public.licence_code.contains(['*', '?'])
            || !safe_path(&manifest.public.licence_docs)
            || manifest.public.licence_docs.contains(['*', '?'])
            || manifest.public.licence_code == manifest.public.licence_docs
        {
            return Err(
                "public-set requires a relative README source and distinct relative licence_code and licence_docs paths".into(),
            );
        }
        if let Some(path) = &manifest.public.unpublished
            && (!safe_path(path)
                || path.contains(['*', '?', '[', ']'])
                || path.chars().any(char::is_control)
                || [
                    "README.md",
                    ".linter/owners.toml",
                    manifest.public.readme.as_str(),
                    manifest.public.licence_code.as_str(),
                    manifest.public.licence_docs.as_str(),
                ]
                .contains(&path.as_str()))
        {
            return Err("public.unpublished requires a safe relative file path distinct from publication inputs".into());
        }
        if let Some(scope) = &manifest.scope {
            if manifest.public.readme != "README.md" {
                return Err(format!(
                    "public-set public.readme must be README.md in a scope; relocate a named scope input to README.md, not {}",
                    manifest.public.readme
                ));
            }
            for (field, path) in [
                ("public.licence_code", &manifest.public.licence_code),
                ("public.licence_docs", &manifest.public.licence_docs),
            ] {
                if !scope.inputs.contains(path) {
                    return Err(format!(
                        "public-set {field} path {path} must be a named scope input"
                    ));
                }
            }
            if !manifest
                .relocations
                .iter()
                .any(|row| row.destination == "README.md" && scope.inputs.contains(&row.source))
            {
                return Err("public-set public.readme README.md must be supplied by a relocation from a named scope input".into());
            }
        }
        Ok(manifest)
    }

    fn rows(&self) -> impl Iterator<Item = (&Row, bool, bool)> {
        self.include
            .rows
            .iter()
            .map(|row| (row, false, row.reserved))
            .chain(
                self.exclude
                    .rows
                    .iter()
                    .map(|row| (row, true, row.reserved)),
            )
            .chain(self.reserved.rows.iter().map(|row| (row, true, true)))
    }

    /// Classify every tracked path once, and account for every live row.
    #[must_use]
    pub fn select(&self, paths: &[String]) -> Selection {
        let rows: Vec<_> = self.rows().collect();
        let mut hits = vec![0_usize; rows.len()];
        let scoped_paths: Vec<_> = paths
            .iter()
            .filter(|path| self.scope.as_ref().is_none_or(|scope| scope.contains(path)))
            .collect();
        let mut selection = Selection {
            tracked: scoped_paths.len(),
            ..Selection::default()
        };
        if let Some(scope) = &self.scope {
            for package in &scope.packages {
                let manifest = format!("{package}/Cargo.toml");
                if !scoped_paths.contains(&&manifest) {
                    selection
                        .issues
                        .push(format!("missing scope package manifest: {manifest}"));
                }
            }
            for input in &scope.inputs {
                if !scoped_paths.contains(&input) {
                    selection
                        .issues
                        .push(format!("missing scope input: {input}"));
                }
            }
        }
        for path in scoped_paths {
            if !safe_path(path) {
                selection
                    .issues
                    .push(format!("unsafe tracked path: {path}"));
                continue;
            }
            let mut matched = Vec::new();
            for (index, (row, excluded, _)) in rows.iter().enumerate() {
                if matches_path(&row.pattern, path) {
                    hits[index] += 1;
                    matched.push(*excluded);
                }
            }
            if self
                .scope
                .as_ref()
                .is_some_and(|scope| scope.inputs.contains(path))
            {
                if !matched.is_empty() {
                    selection.issues.push(format!(
                        "scope input {path} is named already; matching include/exclude row is redundant"
                    ));
                }
                selection.included.push(path.clone());
                continue;
            }
            match matched.as_slice() {
                [false] => selection.included.push(path.clone()),
                [true] => selection.excluded += 1,
                [] => selection
                    .issues
                    .push(format!("unclassified tracked file: {path}")),
                _ => selection
                    .issues
                    .push(format!("multiply classified tracked file: {path}")),
            }
        }
        for ((row, _, reserved), count) in rows.iter().zip(hits) {
            if count == 0 && !reserved {
                selection
                    .issues
                    .push(format!("dead manifest row: {}", row.pattern));
            }
        }
        selection.included.sort();
        if let Some(scope) = &self.scope {
            for package in &scope.packages {
                let path = format!("{package}/Cargo.toml");
                if !selection.included.contains(&path) {
                    selection
                        .issues
                        .push(format!("scope package manifest is not included: {path}"));
                }
            }
        }
        if self.scope.is_some() {
            check_scoped_destinations(&self.relocations, &mut selection);
        }
        if self.public.readme != "README.md"
            && selection.included.iter().any(|path| path == "README.md")
        {
            for (row, excluded, _) in &rows {
                if !excluded && matches_path(&row.pattern, "README.md") {
                    selection.issues.push(format!(
                        "include selector {} selects root README.md, which public.readme {} would replace; change the row to an exclusion with a reason",
                        row.pattern, self.public.readme
                    ));
                }
            }
        }
        selection.issues.sort();
        selection
    }
}

fn check_scoped_destinations(relocations: &[Relocation], selection: &mut Selection) {
    let moves: std::collections::HashMap<_, _> = relocations
        .iter()
        .map(|row| (row.source.as_str(), row.destination.as_str()))
        .collect();
    for relocation in relocations {
        if selection
            .included
            .binary_search(&relocation.source)
            .is_err()
        {
            selection.issues.push(format!(
                "relocation source is not included: {}",
                relocation.source
            ));
        }
    }
    let generated = [
        "Cargo.toml",
        "public-set.toml",
        "docs/shared-library-provenance.toml",
    ];
    let mut destinations: std::collections::HashMap<&str, &str> =
        generated.into_iter().map(|path| (path, path)).collect();
    for source in &selection.included {
        let destination = moves
            .get(source.as_str())
            .copied()
            .unwrap_or(source.as_str());
        // The source manifest is intentionally replaced by the emitted snapshot.
        if let Some(previous) = destinations.insert(destination, source.as_str())
            && !(destination == "public-set.toml" && previous == "public-set.toml")
        {
            selection.issues.push(format!(
                "relocation destination collision: {previous} and {source} at {destination}"
            ));
        }
    }
    for destination in destinations.keys() {
        for (index, _) in destination.match_indices('/') {
            let prefix = &destination[..index];
            if destinations.contains_key(prefix) {
                selection.issues.push(format!(
                    "relocation destination collision: {prefix} and {destination}"
                ));
            }
        }
    }
}

impl Scope {
    fn validate(&self) -> Result<(), String> {
        if self.packages.is_empty() || self.inputs.is_empty() {
            return Err("public-set scope requires package roots and named inputs".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        for package in &self.packages {
            if !safe_literal_path(package)
                || package.split('/').count() != 2
                || !package.starts_with("packages/")
                || !seen.insert(package.as_str())
            {
                return Err(format!(
                    "invalid or repeated public-set scope package: {package}"
                ));
            }
        }
        for input in &self.inputs {
            if !safe_literal_path(input)
                || input.starts_with("packages/")
                || reserved_generated_path(input)
                || self
                    .packages
                    .iter()
                    .any(|package| input.starts_with(&format!("{package}/")))
                || !seen.insert(input.as_str())
            {
                return Err(format!(
                    "invalid or repeated public-set scope input: {input}"
                ));
            }
        }
        Ok(())
    }

    fn contains(&self, path: &str) -> bool {
        self.inputs.iter().any(|input| input == path)
            || self
                .packages
                .iter()
                .any(|package| path.starts_with(&format!("{package}/")))
    }
}

fn validate_relocations(manifest: &Manifest) -> Result<(), String> {
    let mut sources = std::collections::BTreeSet::new();
    let mut destinations = std::collections::BTreeSet::new();
    for relocation in &manifest.relocations {
        if !safe_literal_path(&relocation.source)
            || !safe_literal_path(&relocation.destination)
            || relocation.destination.starts_with("packages/")
            || (reserved_generated_path(&relocation.destination)
                && relocation.destination != "public-set.toml")
            || relocation.source == relocation.destination
            || !manifest
                .scope
                .as_ref()
                .is_some_and(|scope| scope.inputs.contains(&relocation.source))
            || !sources.insert(relocation.source.as_str())
            || !destinations.insert(relocation.destination.as_str())
        {
            return Err(format!(
                "invalid public-set relocation: {} -> {}",
                relocation.source, relocation.destination
            ));
        }
    }
    Ok(())
}

fn reserved_generated_path(path: &str) -> bool {
    matches!(
        path,
        "Cargo.toml" | "Cargo.lock" | "docs/shared-library-provenance.toml" | "public-set.toml"
    )
}

fn safe_literal_path(path: &str) -> bool {
    safe_path(path) && !path.contains(['*', '?', '[', ']']) && !path.chars().any(char::is_control)
}

/// Whether a tracked path stays below the repository and outside Git metadata.
#[must_use]
pub fn safe_path(path: &str) -> bool {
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
    pattern.split('/').all(|pattern| {
        parts
            .next()
            .is_some_and(|part| glob_component(pattern.as_bytes(), part.as_bytes()))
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
