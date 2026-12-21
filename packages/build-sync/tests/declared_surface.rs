// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Torrust project contributors

//! # Test index
//!
//! | Test | Area | Claim |
//! |------|------|-------|
//! | [`the_repository_snapshot_loads_as_one_exact_surface`] | declarations | The repository exposes exactly the fixed and parameter declaration documents, while the imports directory belongs to the registry loader; every envelope parses independently, and the atomic loader accepts their joined snapshot with 41 partitions, 86 may-cite rows and three list rows. The declared environment relation is also the exact relation the imported generic snapshot publishes, with the generic title genres held as extensions. |

//! Repository declaration-loading integration tests.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use superloop_lint::{KindRelation, Pair, Rows, configuration};

const DOCUMENTS: [(&str, &str); 9] = [
    (
        "environments.toml",
        "org.superloop-tools.linter.environments",
    ),
    ("lists.toml", "class.linter.lists"),
    ("owners.toml", "org.superloop-tools.linter.owners"),
    ("policies.toml", "org.superloop-tools.linter.policies"),
    ("policy-owner-names.toml", "class.linter.policy.owner.names"),
    (
        "policy-public-pack-tools.toml",
        "class.linter.policy.public-pack.values-absent",
    ),
    (
        "policy-references-path-linking.toml",
        "class.linter.policy.references.path-linking",
    ),
    ("policy-spdx.toml", "class.linter.policy.spdx"),
    ("shape.toml", "org.superloop-tools.linter.shape"),
];

/// The generic repository's owner, whose snapshot under the imports directory
/// publishes the kind relation this tree's own must equal.
const IMPORTED_OWNER: &str = "ORCHESTRATION";

fn repository_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The environment pairs of a kind relation's rows, either its adopted
/// environments or its local extensions.
fn relation_pairs(relation: &KindRelation, extensions: bool) -> BTreeSet<(String, String)> {
    let rows = if extensions {
        &relation.extensions
    } else {
        &relation.environments
    };

    rows.iter()
        .map(|row| (row.environment.clone(), row.kind.clone()))
        .collect()
}

/// The repository exposes exactly the fixed and parameter declaration documents,
/// while the imports directory belongs to the registry loader; every envelope
/// parses independently, and the atomic loader accepts their joined snapshot
/// with 41 partitions, 86 may-cite rows and three list rows.
/// The declared environment relation is also the exact relation the imported
/// generic snapshot publishes, with the generic title genres held as extensions.
///
/// # Panics
///
/// Panics only when this checkout cannot be read or parsed, or when its declared
/// surface differs from the repository facts asserted here.
///
/// ´claim:declarations:the-repository-snapshot-loads-as-one-exact-surface´
/// ´test:integration:the-repository-snapshot-loads-as-one-exact-surface´
#[test]
fn the_repository_snapshot_loads_as_one_exact_surface() {
    let root = repository_root();
    let expected: BTreeMap<String, String> = DOCUMENTS
        .into_iter()
        .map(|(file, namespace)| (file.to_owned(), namespace.to_owned()))
        .collect();
    assert_eq!(declared_documents(&root), expected);

    let loaded = configuration(&root);
    assert!(loaded.refusals().is_empty(), "{:?}", loaded.refusals());
    let snapshot = loaded.snapshot().expect("accepted declaration snapshot");

    let (_, unpublished) = snapshot.unpublished().expect("declared public register");
    assert!(
        unpublished.labels.is_empty(),
        "public contracts must resolve without private labels"
    );

    assert_eq!(
        snapshot.owners().len(),
        35 + snapshot.normalized_imports().len()
    );
    assert_eq!(snapshot.partitions().len(), 41);
    assert_eq!(snapshot.may_cite().len(), 87);
    assert_eq!(snapshot.environments().len(), 349);
    assert_eq!(snapshot.environment_extensions().len(), 9);
    let list_keys = snapshot.list_keys();
    let gateway_projections = [
        Pair::singleton("LANEGATEWAY", "projection.test-indexes-current"),
        Pair::singleton("LANEGATEWAY", "projection.test-matrices-current"),
    ];

    assert_eq!(snapshot.policies().len(), 368);
    assert_eq!(list_keys.len(), 368);
    for pair in gateway_projections {
        assert!(snapshot.policies().contains(&pair));
        assert!(list_keys.contains(&pair));
    }
    assert_eq!(snapshot.lists().values().map(Rows::len).sum::<usize>(), 3);

    let imported_registry = &snapshot
        .normalized_imports()
        .get(IMPORTED_OWNER)
        .expect("declared generic import")
        .registry;
    let imported_text =
        fs::read_to_string(root.join(imported_registry)).expect("imported generic registry");
    let imported_document: toml::Value = toml::from_str(&imported_text).expect("imported TOML");
    let imported_kinds: KindRelation = imported_document
        .get("kinds")
        .cloned()
        .expect("imported kind relation")
        .try_into()
        .expect("declared kind relation");
    let imported_rows = relation_pairs(&imported_kinds, false);
    let declared_rows: BTreeSet<(String, String)> = snapshot
        .environments()
        .iter()
        .map(|row| (row.environment.clone(), row.kind.clone()))
        .collect();
    let imported_reserved: BTreeSet<String> = imported_kinds.reserved.iter().cloned().collect();

    assert_eq!(declared_rows, imported_rows);
    assert_eq!(snapshot.reserved_kinds(), &imported_reserved);

    let extensions: BTreeSet<(String, String)> = snapshot
        .environment_extensions()
        .iter()
        .map(|row| (row.environment.clone(), row.kind.clone()))
        .collect();
    let expected_extensions = [
        ("Constant", "const"),
        ("Document", "guide"),
        ("Document", "plan"),
        ("Document", "proposal"),
        ("Document", "rec"),
        ("Document", "reg"),
        ("Document", "rep"),
        ("Document", "spec"),
        ("To-do", "todo"),
    ]
    .into_iter()
    .map(|(environment, kind)| (environment.to_owned(), kind.to_owned()))
    .collect();

    let imported_extensions = relation_pairs(&imported_kinds, true);

    assert_eq!(extensions, expected_extensions);
    assert_eq!(extensions, imported_extensions);
    assert_eq!(
        snapshot.reserved_extensions(),
        &BTreeSet::from(["const".to_owned(), "todo".to_owned()])
    );
}

fn declared_documents(root: &std::path::Path) -> BTreeMap<String, String> {
    let mut found = BTreeMap::new();
    for entry in fs::read_dir(root.join(".linter")).expect("read declaration directory") {
        let entry = entry.expect("read declaration entry");
        let file = entry
            .file_name()
            .into_string()
            .expect("declaration filename is text");
        if file == "imports" && entry.file_type().expect("declaration entry type").is_dir() {
            continue;
        }
        let text = fs::read_to_string(entry.path()).expect("read declaration");
        let envelope = toml::from_str::<toml::Table>(&text).expect("parse declaration");
        let namespace = envelope
            .get("namespace")
            .and_then(toml::Value::as_str)
            .expect("declaration namespace")
            .to_owned();
        let version: Vec<i64> = envelope
            .get("version")
            .and_then(toml::Value::as_array)
            .expect("declaration version")
            .iter()
            .map(|part| part.as_integer().expect("numeric version part"))
            .collect();

        assert_eq!(version, [1, 0, 0]);
        assert!(found.insert(file, namespace).is_none());
    }

    found
}
