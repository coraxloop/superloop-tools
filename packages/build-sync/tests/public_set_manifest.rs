// SPDX-License-Identifier: GPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Torrust project contributors

use std::{fs, path::Path};

/// The tools manifest admits the generated provenance member without requiring
/// it in the source checkout, and does not admit neighboring undeclared files.
///
/// # Panics
/// Panics only when the repository manifest cannot be read or its classification differs.
/// ´claim:integration:tools-pack-provenance-is-an-optional-exact-member´
/// ´test:integration:tools-manifest-classifies-generated-provenance´
#[test]
fn tools_manifest_classifies_generated_provenance() {
    use superloop_publication_profile::{Manifest, tracked_paths};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest =
        Manifest::parse(&fs::read_to_string(root.join("public-set.toml")).expect("tools manifest"))
            .expect("valid tools manifest");
    let mut paths = tracked_paths(&root).expect("tracked tools files");
    paths.push("Cargo.lock".to_owned());
    let source = manifest.select(&paths);
    assert!(source.issues.is_empty(), "{:?}", source.issues);
    let provenance = "docs/public-pack-provenance.toml";
    assert!(!paths.iter().any(|path| path == provenance));
    paths.push(provenance.to_owned());
    let packed = manifest.select(&paths);
    assert!(packed.issues.is_empty(), "{:?}", packed.issues);
    assert!(packed.included.iter().any(|path| path == provenance));
    paths.push("docs/public-pack-provenance-extra.toml".to_owned());
    let unrelated = manifest.select(&paths);
    assert_eq!(
        unrelated.issues,
        ["unclassified tracked file: docs/public-pack-provenance-extra.toml"]
    );
}
