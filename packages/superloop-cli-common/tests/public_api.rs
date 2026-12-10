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
[[include.rows]]
pattern = "packages/sample/Cargo.toml"
[[include.rows]]
pattern = "packages/sample/src/"
[[include.rows]]
pattern = "docs/shared.md"
[[include.rows]]
pattern = "LICENSE-CODE"
[[include.rows]]
pattern = "LICENSE-DOCS"
[[include.rows]]
pattern = "public-set.shared.toml"
[[exclude.rows]]
pattern = "packages/sample/meson.build"
reason = "the published workspace uses Cargo"
[public]
name = "sample-shared"
readme = "docs/shared.md"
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
    assert!(
        issues.contains("dead manifest row: LICENSE-DOCS"),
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
    for (from, to) in [
        ("packages/sample", "packages/../sample"),
        ("packages/sample", "packages/*"),
        (
            "packages = [\"packages/sample\"]",
            "packages = [\"packages/sample\", \"packages/sample\"]",
        ),
        ("docs/shared.md", "docs/../shared.md"),
        ("docs/shared.md", "docs/*.md"),
        (
            "destination = \"README.md\"",
            "destination = \"../README.md\"",
        ),
        (
            "destination = \"README.md\"",
            "destination = \"docs/shared.md\"",
        ),
    ] {
        assert!(
            Manifest::parse_scoped(&source.replace(from, to)).is_err(),
            "{to}"
        );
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
    let colliding = colliding.replace(
        "pattern = \"public-set.shared.toml\"",
        "pattern = \"public-set.shared.toml\"\n[[include.rows]]\npattern = \"README.md\"",
    );
    let selection = Manifest::parse_scoped(&colliding)
        .expect("colliding declaration parses")
        .select(&paths);
    assert!(
        selection
            .issues
            .iter()
            .any(|issue| issue.contains("relocation destination is already included: README.md")),
        "{:?}",
        selection.issues
    );

    let excluded_source = source.replace(
        "[[include.rows]]\npattern = \"docs/shared.md\"",
        "[[exclude.rows]]\npattern = \"docs/shared.md\"\nreason = \"fixture exclusion\"",
    );
    let issues = Manifest::parse_scoped(&excluded_source)
        .expect("excluded source parses")
        .select(&scoped_public_set_paths())
        .issues;
    assert!(
        issues
            .iter()
            .any(|issue| issue.contains("relocation source is not included: docs/shared.md")),
        "{issues:?}"
    );
}
