//! # `superloop-cli-common` — integration tests
//!
//! These tests exercise the crate's **public** surface
//! (`emit`, `BaseArgs`) the same way a downstream helper
//! binary does: through `pub` items only, with no
//! `pub(crate)` peeking. The unit tests under
//! `src/tests/mod.rs` cover the same functions plus a few
//! private branches; this file pins the externally-visible
//! contract that helper binaries rely on.
//!
//! | Test                                  | What it covers                                    |
//! |---------------------------------------|---------------------------------------------------|
//! | `emit_real_stdout_through_public_api` | `emit` is callable through the crate's public API |
//! | `base_args_flattens_into_clap_parser` | `BaseArgs` composes via `#[command(flatten)]`     |
//! | `base_args_long_flag_toggles_debug`   | The `--debug` long flag flips the field           |
//! | `base_args_rejects_unknown_short_flag` | clap rejects an unrelated flag at parse time     |
//! | `parse_args_from_wraps_help_as_json_control_record` | shared parser returns JSON help metadata |

use clap::Parser;
use serde::Serialize;
use superloop_cli_common::{
    BaseArgs, CommandExit, ControlPlaneFields, ControlPlaneRecordKind, emit, parse_args_from,
};

/// Minimal helper-binary-shaped CLI: every helper composes
/// `BaseArgs` via `#[command(flatten)]`, so this fixture
/// mirrors the real call sites in the workspace helper
/// binaries (`superloop-execwrap`, `flatten-latex-main`, `latex-lint`).
#[derive(Parser)]
#[command(name = "fixture-helper")]
struct FixtureCli {
    #[command(flatten)]
    base: BaseArgs,
}

#[derive(Parser)]
#[command(name = "fixture-helper", version = "1.2.3", about = "Fixture helper")]
#[allow(dead_code)]
struct FixtureHelpCli {
    #[command(flatten)]
    base: BaseArgs,
}

/// ´test:integration:emit-real-stdout-through-public-api´
#[test]
fn emit_real_stdout_through_public_api() {
    // Under `cargo test`, stdout is captured by the harness,
    // so this is a happy-path smoke test — the documented
    // contract is "writes one JSON object + trailing newline".
    #[derive(Serialize)]
    struct Payload<'a> {
        schema: u32,
        name: &'a str,
    }

    emit(&Payload {
        schema: 1,
        name: "ok",
    })
    .expect("emit must succeed under captured stdout");
}

/// ´test:integration:base-args-flattens-into-clap-parser´
#[test]
fn base_args_flattens_into_clap_parser() {
    let cli = FixtureCli::try_parse_from(["fixture-helper"]).expect("no args is valid");
    assert!(!cli.base.debug, "default must be debug=false");
}

/// ´test:integration:base-args-long-flag-toggles-debug´
#[test]
fn base_args_long_flag_toggles_debug() {
    let cli = FixtureCli::try_parse_from(["fixture-helper", "--debug"]).expect("--debug is valid");
    assert!(cli.base.debug);
}

/// ´test:integration:base-args-rejects-unknown-short-flag´
#[test]
fn base_args_rejects_unknown_short_flag() {
    // Pins clap's contract that unknown flags surface as a
    // parse error rather than being silently dropped — every
    // helper binary depends on this for the `unknown-flag →
    // exit 2` mapping documented in ADR-010.
    let Err(err) = FixtureCli::try_parse_from(["fixture-helper", "--no-such-flag"]) else {
        panic!("unknown flag must be rejected by clap");
    };
    assert_eq!(err.exit_code(), 2, "clap argv-parse failure exit code is 2");
}

/// ´test:integration:parse-args-from-wraps-help-as-json-control-record´
#[test]
fn parse_args_from_wraps_help_as_json_control_record() {
    let Err(exit) = parse_args_from::<FixtureHelpCli, _, _>(["fixture-helper", "--help"]) else {
        panic!("help should return a control-plane exit record");
    };

    assert_eq!(exit.exit, CommandExit::Success);
    assert_eq!(exit.record.kind, ControlPlaneRecordKind::Help);

    let Some(ControlPlaneFields::Help { text }) = exit.record.fields else {
        panic!("help record should expose clap help text");
    };
    assert!(text.contains("Fixture helper"));
}

/// Public register destinations are optional, explicit, relative and distinct from required inputs.
///
/// # Panics
/// Panics only if the manifest parser violates these fixture expectations.
/// ´test:integration:public-register-paths-are-explicit-and-safe´
#[test]
fn public_register_paths_are_explicit_and_safe() {
    use superloop_cli_common::public_set::Manifest;
    let source = "namespace = \"org.superloop-tools.public-set\"\nversion = [1, 0, 0]\n[include]\nrows = []\n[exclude]\nrows = []\n[public]\nname = \"fixture\"\nreadme = \"docs/readme.md\"\nlicence_code = \"LICENSE-CODE\"\nlicence_docs = \"LICENSE-DOCS\"\n";
    assert!(
        Manifest::parse(source)
            .expect("optional path")
            .public
            .unpublished
            .is_none()
    );
    let declared = format!("{source}unpublished = \"docs/labels.toml\"\n");
    assert_eq!(
        Manifest::parse(&declared)
            .expect("safe path")
            .public
            .unpublished
            .as_deref(),
        Some("docs/labels.toml")
    );
    for path in [
        "",
        "/absolute",
        "../labels",
        "docs/../labels",
        ".git/labels",
        "docs//labels",
        "docs/",
        "docs/*.toml",
        "docs/?.toml",
        "docs/[x].toml",
        "README.md",
        "docs/readme.md",
        "LICENSE-CODE",
        "LICENSE-DOCS",
        ".linter/owners.toml",
    ] {
        let declared = format!("{source}unpublished = {path:?}\n");
        assert!(Manifest::parse(&declared).is_err(), "{path}");
    }
    assert!(Manifest::parse(&format!("{source}unpublished = 1\n")).is_err());
}

const fn scoped_public_set_fixture() -> &'static str {
    r#"namespace = "org.superloop-tools.public-set"
version = [1, 0, 0]
[scope]
packages = ["packages/sample"]
inputs = ["docs/shared.md", "LICENSE-CODE", "LICENSE-DOCS", "public-set.shared.toml"]
[[relocations]]
source = "docs/shared.md"
destination = "README.md"
[[relocations]]
source = "public-set.shared.toml"
destination = "public-set.toml"
[[include.rows]]
pattern = "packages/sample/Cargo.toml"
[[include.rows]]
pattern = "packages/sample/src/"
[[exclude.rows]]
pattern = "packages/sample/meson.build"
reason = "the published workspace uses Cargo"
[public]
name = "sample-shared"
readme = "README.md"
licence_code = "LICENSE-CODE"
licence_docs = "LICENSE-DOCS"
"#
}

fn scoped_public_set_paths() -> Vec<String> {
    [
        "packages/sample/Cargo.toml",
        "packages/sample/src/lib.rs",
        "packages/sample/meson.build",
        "docs/shared.md",
        "LICENSE-CODE",
        "LICENSE-DOCS",
        "public-set.shared.toml",
        "packages/unrelated/Cargo.toml",
        "tools/unrelated.rs",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// Scoped selection classifies only named inputs and package roots, while preserving
/// the whole-tree reader's existing behavior.
///
/// # Panics
/// Panics only if the parser or selector violates the fixture expectations.
/// ´test:integration:scoped-public-set-isolates-the-source-tree´
#[test]
fn scoped_public_set_isolates_the_source_tree() {
    use superloop_cli_common::public_set::Manifest;

    assert!(Manifest::parse(scoped_public_set_fixture()).is_err());
    let manifest = Manifest::parse_scoped(scoped_public_set_fixture()).expect("scoped fixture");
    let selection = manifest.select(&scoped_public_set_paths());
    assert!(selection.issues.is_empty(), "{:?}", selection.issues);
    assert_eq!(selection.tracked, 7);
    assert_eq!(selection.excluded, 1);
    assert_eq!(selection.included.len(), 6);
    assert_eq!(
        manifest.scope().expect("scope").packages,
        ["packages/sample"]
    );
    assert_eq!(manifest.relocations()[0].source, "docs/shared.md");
    assert_eq!(manifest.relocations()[0].destination, "README.md");
}

/// A scoped declaration refuses missing inputs, ambiguous classification and dead rows.
///
/// # Panics
/// Panics only if the selector omits an expected refusal.
/// ´test:integration:scoped-public-set-refuses-incomplete-or-ambiguous-selection´
#[test]
fn scoped_public_set_refuses_incomplete_or_ambiguous_selection() {
    use superloop_cli_common::public_set::Manifest;

    let manifest = Manifest::parse_scoped(scoped_public_set_fixture()).expect("scoped fixture");
    let mut paths = scoped_public_set_paths();
    paths.retain(|path| path != "LICENSE-DOCS");
    let issues = manifest.select(&paths).issues.join("; ");
    assert!(
        issues.contains("missing scope input: LICENSE-DOCS"),
        "{issues}"
    );

    let ambiguous = scoped_public_set_fixture().replace(
        "pattern = \"packages/sample/src/\"",
        "pattern = \"packages/sample/src/\"\n[[include.rows]]\npattern = \"packages/sample/src/lib.rs\"",
    );
    let issues = Manifest::parse_scoped(&ambiguous)
        .expect("ambiguous declaration parses")
        .select(&scoped_public_set_paths())
        .issues
        .join("; ");
    assert!(
        issues.contains("multiply classified tracked file: packages/sample/src/lib.rs"),
        "{issues}"
    );

    paths.retain(|path| path != "packages/sample/Cargo.toml");
    let issues = manifest.select(&paths).issues.join("; ");
    assert!(
        issues.contains("missing scope package manifest: packages/sample/Cargo.toml"),
        "{issues}"
    );
}

/// Scoped paths and relocations are literal, unique and cannot replace selected entries.
///
/// # Panics
/// Panics only if malformed declarations pass or a collision is missed.
/// ´test:integration:scoped-public-set-refuses-unsafe-paths-and-relocation-collisions´
#[test]
fn scoped_public_set_refuses_unsafe_paths_and_relocation_collisions() {
    use superloop_cli_common::public_set::Manifest;

    let source = scoped_public_set_fixture();
    for (from, to, cause) in [
        (
            "packages = [\"packages/sample\"]",
            "packages = [\"packages/../sample\"]",
            "scope package",
        ),
        (
            "packages = [\"packages/sample\"]",
            "packages = [\"packages/*\"]",
            "scope package",
        ),
        (
            "packages = [\"packages/sample\"]",
            "packages = [\"packages/sample\", \"packages/sample\"]",
            "scope package",
        ),
        (
            "inputs = [\"docs/shared.md\",",
            "inputs = [\"docs/../shared.md\",",
            "scope input",
        ),
        (
            "inputs = [\"docs/shared.md\",",
            "inputs = [\"docs/*.md\",",
            "scope input",
        ),
        (
            "destination = \"README.md\"",
            "destination = \"../README.md\"",
            "relocation",
        ),
        (
            "destination = \"README.md\"",
            "destination = \"docs/shared.md\"",
            "relocation",
        ),
    ] {
        let error = Manifest::parse_scoped(&source.replacen(from, to, 1))
            .expect_err("invalid scoped declaration");
        assert!(error.contains(cause), "{to}: {error}");
    }
    let mut paths = scoped_public_set_paths();
    paths.push("README.md".to_owned());
    let selection = Manifest::parse_scoped(source)
        .expect("scoped fixture")
        .select(&paths);
    assert!(selection.issues.is_empty(), "{:?}", selection.issues);
    let colliding = source.replace(
        "\"public-set.shared.toml\"]",
        "\"public-set.shared.toml\", \"README.md\"]",
    );
    let selection = Manifest::parse_scoped(&colliding)
        .expect("colliding declaration parses")
        .select(&paths);
    assert!(
        selection
            .issues
            .iter()
            .any(|issue| issue.contains("relocation destination collision: README.md")),
        "{:?}",
        selection.issues
    );

    let excluded_source = source.replace(
        "pattern = \"packages/sample/src/\"",
        "pattern = \"packages/sample/src/\"\n[[include.rows]]\npattern = \"docs/shared.md\"",
    );
    let issues = Manifest::parse_scoped(&excluded_source)
        .expect("excluded source parses")
        .select(&scoped_public_set_paths())
        .issues;
    assert!(
        issues
            .iter()
            .any(|issue| issue.contains("scope input docs/shared.md is named already")),
        "{issues:?}"
    );
}

/// Scoped declaration errors identify the field that cannot enter a publication.
///
/// # Panics
/// Panics only if an invalid fixture mutation is accepted or misdiagnosed.
/// ´test:integration:scoped-public-set-refuses-invalid-scope-and-relocations´
#[test]
fn scoped_public_set_refuses_invalid_scope_and_relocations() {
    use superloop_cli_common::public_set::Manifest;

    let source = scoped_public_set_fixture();
    for (from, to, cause) in [
        (
            "packages = [\"packages/sample\"]",
            "packages = []",
            "scope requires",
        ),
        (
            "inputs = [\"docs/shared.md\", \"LICENSE-CODE\", \"LICENSE-DOCS\", \"public-set.shared.toml\"]",
            "inputs = []",
            "scope requires",
        ),
        (
            "packages = [\"packages/sample\"]",
            "packages = [\"other/sample\"]",
            "scope package",
        ),
        (
            "packages = [\"packages/sample\"]",
            "packages = [\"packages/a/sample\"]",
            "scope package",
        ),
        (
            "inputs = [\"docs/shared.md\",",
            "inputs = [\"packages/other/file\",",
            "scope input",
        ),
        (
            "inputs = [\"docs/shared.md\",",
            "inputs = [\"packages/sample/src/lib.rs\",",
            "scope input",
        ),
        (
            "inputs = [\"docs/shared.md\",",
            "inputs = [\"docs/shared.md\", \"docs/shared.md\",",
            "scope input",
        ),
        (
            "inputs = [\"docs/shared.md\",",
            "inputs = [\"packages/sample\",",
            "scope input",
        ),
        (
            "source = \"docs/shared.md\"",
            "source = \"docs/not-an-input.md\"",
            "relocation",
        ),
        (
            "destination = \"README.md\"",
            "destination = \"packages/sample/NOTICE\"",
            "relocation",
        ),
    ] {
        let error = Manifest::parse_scoped(&source.replacen(from, to, 1))
            .expect_err("invalid scoped declaration");
        assert!(error.contains(cause), "{from} -> {to}: {error}");
    }
}

/// Reserved generated paths, public paths, and relocation uniqueness are checked at decode.
///
/// # Panics
/// Panics only if a forbidden declaration is accepted or misdiagnosed.
/// ´test:integration:scoped-public-set-refuses-reserved-and-public-paths´
#[test]
fn scoped_public_set_refuses_reserved_and_public_paths() {
    use superloop_cli_common::public_set::Manifest;

    let source = scoped_public_set_fixture();
    for (from, to, cause) in [
        (
            "inputs = [\"docs/shared.md\",",
            "inputs = [\"Cargo.toml\",",
            "scope input",
        ),
        (
            "inputs = [\"docs/shared.md\",",
            "inputs = [\"Cargo.lock\",",
            "scope input",
        ),
        (
            "inputs = [\"docs/shared.md\",",
            "inputs = [\"docs/shared-library-provenance.toml\",",
            "scope input",
        ),
        (
            "inputs = [\"docs/shared.md\",",
            "inputs = [\"public-set.toml\",",
            "scope input",
        ),
        (
            "destination = \"public-set.toml\"",
            "destination = \"Cargo.toml\"",
            "relocation",
        ),
        (
            "destination = \"public-set.toml\"",
            "destination = \"Cargo.lock\"",
            "relocation",
        ),
        (
            "destination = \"public-set.toml\"",
            "destination = \"docs/shared-library-provenance.toml\"",
            "relocation",
        ),
        (
            "readme = \"README.md\"",
            "readme = \"docs/shared.md\"",
            "public.readme must be README.md",
        ),
        (
            "licence_code = \"LICENSE-CODE\"",
            "licence_code = \"OTHER-CODE\"",
            "public.licence_code",
        ),
        (
            "licence_docs = \"LICENSE-DOCS\"",
            "licence_docs = \"OTHER-DOCS\"",
            "public.licence_docs",
        ),
    ] {
        let error = Manifest::parse_scoped(&source.replacen(from, to, 1))
            .expect_err("invalid scoped declaration");
        assert!(error.contains(cause), "{from} -> {to}: {error}");
    }
    let no_scope = source.replace("[scope]\npackages = [\"packages/sample\"]\ninputs = [\"docs/shared.md\", \"LICENSE-CODE\", \"LICENSE-DOCS\", \"public-set.shared.toml\"]\n", "");
    let error = Manifest::parse(&no_scope).expect_err("relocation without scope");
    assert!(error.contains("relocations require a scope"), "{error}");
    let duplicate = source.replace(
        "destination = \"README.md\"",
        "destination = \"README.md\"\n[[relocations]]\nsource = \"LICENSE-CODE\"\ndestination = \"README.md\"",
    );
    let error = Manifest::parse_scoped(&duplicate).expect_err("repeated destination");
    assert!(error.contains("relocation"), "{error}");
    let duplicate = source.replace(
        "destination = \"README.md\"",
        "destination = \"README.md\"\n[[relocations]]\nsource = \"docs/shared.md\"\ndestination = \"ANOTHER.md\"",
    );
    let error = Manifest::parse_scoped(&duplicate).expect_err("repeated source");
    assert!(error.contains("relocation"), "{error}");
}

/// Scoped rows cannot claim named inputs, omit member manifests, or classify outsiders.
///
/// # Panics
/// Panics only if the scoped selector breaks its selection contract.
/// ´test:integration:scoped-public-set-refuses-redundant-rows-and-missing-member-manifests´
#[test]
fn scoped_public_set_refuses_redundant_rows_and_missing_member_manifests() {
    use superloop_cli_common::public_set::Manifest;

    let source = scoped_public_set_fixture();
    let redundant = source.replace(
        "pattern = \"packages/sample/src/\"",
        "pattern = \"packages/sample/src/\"\n[[include.rows]]\npattern = \"LICENSE-CODE\"",
    );
    let issues = Manifest::parse_scoped(&redundant)
        .expect("valid declaration")
        .select(&scoped_public_set_paths())
        .issues
        .join("; ");
    assert!(
        issues.contains("scope input LICENSE-CODE is named already"),
        "{issues}"
    );

    let excluded = source.replace(
        "[[include.rows]]\npattern = \"packages/sample/Cargo.toml\"",
        "[[exclude.rows]]\npattern = \"packages/sample/Cargo.toml\"\nreason = \"fixture\"",
    );
    let issues = Manifest::parse_scoped(&excluded)
        .expect("valid declaration")
        .select(&scoped_public_set_paths())
        .issues
        .join("; ");
    assert!(
        issues.contains("scope package manifest is not included: packages/sample/Cargo.toml"),
        "{issues}"
    );

    let outside = source.replace(
        "pattern = \"packages/sample/src/\"",
        "pattern = \"packages/sample/src/\"\n[[exclude.rows]]\npattern = \"tools/unrelated.rs\"\nreason = \"fixture\"",
    );
    let manifest = Manifest::parse_scoped(&outside).expect("valid declaration");
    let issues = manifest
        .select(&scoped_public_set_paths())
        .issues
        .join("; ");
    assert!(
        issues.contains("dead manifest row: tools/unrelated.rs"),
        "{issues}"
    );
    assert_eq!(manifest.excluded_class("tools/unrelated.rs"), None);
}

/// A relocation cannot turn a file into a directory or a directory into a file.
///
/// # Panics
/// Panics only if the selector misses a destination collision.
/// ´test:integration:scoped-public-set-refuses-file-directory-collisions´
#[test]
fn scoped_public_set_refuses_file_directory_collisions() {
    use superloop_cli_common::public_set::Manifest;

    let source = scoped_public_set_fixture();
    for (from, to, added) in [
        (
            "destination = \"public-set.toml\"",
            "destination = \"LICENSE-CODE/child\"",
            None,
        ),
        (
            "destination = \"public-set.toml\"",
            "destination = \"LICENSE\"",
            Some("LICENSE/child"),
        ),
    ] {
        let changed = source.replacen(from, to, 1);
        let mut paths = scoped_public_set_paths();
        if let Some(path) = added {
            let changed = changed.replacen(
                "inputs = [\"docs/shared.md\",",
                &format!("inputs = [\"{path}\", \"docs/shared.md\","),
                1,
            );
            paths.push(path.to_owned());
            let issues = Manifest::parse_scoped(&changed)
                .expect("valid declaration")
                .select(&paths)
                .issues
                .join("; ");
            assert!(
                issues.contains("relocation destination collision"),
                "{issues}"
            );
        } else {
            let issues = Manifest::parse_scoped(&changed)
                .expect("valid declaration")
                .select(&paths)
                .issues
                .join("; ");
            assert!(
                issues.contains("relocation destination collision"),
                "{issues}"
            );
        }
    }
    for destination in ["docs", "Cargo.toml/child", "public-set.toml/child"] {
        let changed = source.replacen(
            "destination = \"public-set.toml\"",
            &format!("destination = \"{destination}\""),
            1,
        );
        let issues = Manifest::parse_scoped(&changed)
            .expect("valid declaration")
            .select(&scoped_public_set_paths())
            .issues
            .join("; ");
        assert!(
            issues.contains("relocation destination collision"),
            "{destination}: {issues}"
        );
    }
    let exact = source.replacen(
        "destination = \"public-set.toml\"",
        "destination = \"LICENSE-CODE\"",
        1,
    );
    let issues = Manifest::parse_scoped(&exact)
        .expect("valid declaration")
        .select(&scoped_public_set_paths())
        .issues
        .join("; ");
    assert!(
        issues.contains("relocation destination collision: LICENSE-CODE and public-set.shared.toml at LICENSE-CODE"),
        "{issues}"
    );
}
