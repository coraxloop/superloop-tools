//! The public cut's history, selection, reproducibility and refusal contract.

use std::fs;
use std::os::unix::fs::{PermissionsExt as _, symlink};
use std::path::Path;
use std::process::{Command, Output};

fn git(root: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .env("GIT_AUTHOR_DATE", "946684700 +0000")
        .env("GIT_COMMITTER_DATE", "946684800 +0000")
        .current_dir(root)
        .output()
        .expect("git");
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("git text")
        .trim_end()
        .to_owned()
}

const MANIFEST: &str = r#"namespace = "org.superloop-tools.public-set"
version = [1, 0, 0]
[include]
rows = [{ pattern = "public-set.toml" }, { pattern = "CHANGELOG.md", reserved = true }, { pattern = "LICENSE-CODE", reserved = true }, { pattern = "LICENSE-DOCS", reserved = true }, { pattern = "docs/" }, { pattern = "public/" }]
[exclude]
rows = [{ pattern = "private.txt", reason = "Private fixture." }]
[reserved]
rows = [{ pattern = "future-private/", reason = "Reserved private fixture." }]
[public]
name = "fixture-repository"
readme = "docs/readme.txt"
licence_code = "LICENSE-CODE"
licence_docs = "LICENSE-DOCS"
"#;

fn fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("fixture");
    fs::create_dir(root.path().join("source")).expect("source");
    let source = root.path().join("source");
    fs::create_dir(source.join("docs")).expect("docs");
    fs::create_dir(source.join("public")).expect("public");
    for (path, content) in [
        ("public-set.toml", MANIFEST),
        (
            "CHANGELOG.md",
            "# Changelog\n\n## [Unreleased]\n\n## [0.1.1] - 2026-10-13\n\n### Fixed\n\n- Later fixture.\n\n## [0.1.0] - 2026-10-12\n\n### Added\n\n- First fixture.\n\n[Unreleased]: https://example.com/compare/v0.1.0...HEAD\n[0.1.0]: https://example.com/releases/v0.1.0\n\n",
        ),
        ("LICENSE-CODE", "fixture code licence\n"),
        ("LICENSE-DOCS", "fixture documents licence\n"),
        ("docs/readme.txt", "public readme\n"),
        ("public/tool", "#!/bin/sh\nexit 0\n"),
        ("private.txt", "PRIVATE CONTENT\n"),
    ] {
        fs::write(source.join(path), content).expect("fixture bytes");
    }
    fs::set_permissions(
        source.join("public/tool"),
        fs::Permissions::from_mode(0o755),
    )
    .expect("executable");
    symlink("tool", source.join("public/link")).expect("link");
    git(&source, &["init", "-q", "--initial-branch=main"]);
    git(&source, &["config", "user.name", "Source Fixture"]);
    git(&source, &["config", "user.email", "source@example.com"]);
    git(&source, &["config", "tag.gpgsign", "false"]);
    git(&source, &["add", "."]);
    git(
        &source,
        &[
            "commit",
            "-q",
            "--no-gpg-sign",
            "-m",
            "Private source history",
        ],
    );
    git(&source, &["tag", "source-v1"]);
    root
}

fn cut(source: &Path, out: &Path, previous: Option<&Path>, with_author: bool) -> Output {
    cut_with_date(source, out, previous, with_author, None)
}

fn cut_with_date(
    source: &Path,
    out: &Path,
    previous: Option<&Path>,
    with_author: bool,
    date: Option<&str>,
) -> Output {
    cut_with_public_tag(source, out, previous, with_author, date, None)
}

fn cut_with_public_tag(
    source: &Path,
    out: &Path,
    previous: Option<&Path>,
    with_author: bool,
    date: Option<&str>,
    public_tag: Option<&str>,
) -> Output {
    cut_command(source, out, previous, with_author, date, public_tag)
        .output()
        .expect("cut binary")
}

fn cut_command(
    source: &Path,
    out: &Path,
    previous: Option<&Path>,
    with_author: bool,
    date: Option<&str>,
    public_tag: Option<&str>,
) -> Command {
    cut_command_for_manifest(
        source,
        out,
        previous,
        with_author,
        date,
        public_tag,
        ("public-set.toml", "source-v1"),
    )
}

fn cut_command_for_manifest(
    source: &Path,
    out: &Path,
    previous: Option<&Path>,
    with_author: bool,
    date: Option<&str>,
    public_tag: Option<&str>,
    manifest_and_tag: (&str, &str),
) -> Command {
    let (manifest, tag) = manifest_and_tag;
    let mut command = Command::new(env!("CARGO_BIN_EXE_superloop-pack"));
    command
        .current_dir(source)
        .args(["cut", "--tag", tag, "--manifest", manifest, "--out"])
        .arg(out);
    if with_author {
        command.args(["--author", "Fixture Author <fixture@example.com>"]);
    }
    if let Some(previous) = previous {
        command.arg("--previous").arg(previous);
    }
    if let Some(date) = date {
        command.args(["--date", date]);
    }
    if let Some(tag) = public_tag {
        command.args(["--public-tag", tag]);
    }
    command
}

const SHARED_MANIFEST: &str = r#"namespace = "org.superloop-tools.public-set"
version = [1, 0, 0]
[scope]
packages = ["packages/alpha", "packages/beta"]
inputs = ["public-set.shared.toml", "docs/shared.md", "LICENSE-CODE", "LICENSE-DOCS", ".linter/owners.toml", ".linter/environments.toml", ".linter/policies.toml", ".linter/lists.toml", ".linter/shape.toml"]
[[relocations]]
source = "public-set.shared.toml"
destination = "public-set.toml"
[[relocations]]
source = "docs/shared.md"
destination = "README.md"
[[include.rows]]
pattern = "packages/alpha/Cargo.toml"
[[include.rows]]
pattern = "packages/alpha/src/"
[[include.rows]]
pattern = "packages/alpha/build.rs"
[[include.rows]]
pattern = "packages/alpha/README.md"
[[include.rows]]
pattern = "packages/beta/Cargo.toml"
[[include.rows]]
pattern = "packages/beta/src/"
[[exclude.rows]]
pattern = "packages/alpha/meson.build"
reason = "Cargo publication excludes Meson"
[[exclude.rows]]
pattern = "packages/beta/meson.build"
reason = "Cargo publication excludes Meson"
[public]
name = "shared-fixture"
readme = "README.md"
licence_code = "LICENSE-CODE"
licence_docs = "LICENSE-DOCS"
"#;

const SHARED_ROOT_CARGO: &str = r#"[workspace]
members = ["packages/alpha", "packages/beta", "packages/unrelated"]
resolver = "3"

[workspace.package]
# This comment and the following values must be copied verbatim.
version = "0.18.0"
edition = "2024"
publish = false
license-file = "LICENSE-CODE"

[workspace.dependencies]
# Keep tracing.
tracing = "0.1"
# Keep tempfile.
tempfile = { version = "3" }
# Omit this reason too.
unused = { path = "packages/unrelated" }

# Keep beta.
beta_workspace = { path = "packages/beta", package = "beta", features = [
] }
# Omit this trailer.

[workspace.lints.rust]
warnings = "deny"

[profile.release]
opt-level = 3
"#;

const SHARED_ALPHA_CARGO: &str = r#"[package]
name = "alpha"
version.workspace = true
readme = "README.md"
build = "build.rs"

[[bin]]
name = "alpha"
path = "src/main.rs"

[dependencies]
tracing = { workspace = true }
beta_alias = { package = "beta", path = "../beta", optional = true }

[build-dependencies]
tracing = { workspace = true }

[dev-dependencies]
beta_dev = { package = "beta", path = "../beta" }

[target.'cfg(unix)'.dev-dependencies]
tempfile = { workspace = true }
beta_workspace = { workspace = true }

[target.'cfg(windows)'.dependencies]
beta_win = { package = "beta", path = "../beta" }

[target.'cfg(unix)'.build-dependencies]
beta_build = { package = "beta", path = "../beta", optional = true }
"#;

const SHARED_BETA_CARGO: &str = r#"[package]
name = "beta"
version.workspace = true

[dependencies]
tracing.workspace = true
"#;

const SHARED_POLICIES: &str = r#"namespace = "org.example.linter.policies"
version = [1, 0, 0]
policies = [
  { owner = "PROJECTA", policy = "labels.mints-well-formed" },
  { owner = "PROJECTA", policy = "labels.mints-kind-conform" },
  { owner = "PROJECTA", policy = "labels.mints-unique" },
  { owner = "PROJECTA", policy = "labels.citations-local-resolve" },
  { owner = "PROJECTA", policy = "labels.citations-import-form" },
  { owner = "PROJECTA", policy = "labels.citations-imported-resolve" },
  { owner = "PROJECTA", policy = "labels.citations-layer-conform" },
  { owner = "PROJECTA", policy = "labels.generated-regions-conform" },
  { owner = "PROJECTA", policy = "owners.reach-conform" },
]
"#;

const SHARED_LISTS: &str = r#"namespace = "class.linter.lists"
version = [1, 0, 0]
[PROJECTA."labels.mints-well-formed"]
allowances = []
[PROJECTA."labels.mints-kind-conform"]
allowances = []
[PROJECTA."labels.mints-unique"]
allowances = []
[PROJECTA."labels.citations-local-resolve"]
allowances = []
[PROJECTA."labels.citations-import-form"]
allowances = []
[PROJECTA."labels.citations-imported-resolve"]
allowances = []
[PROJECTA."labels.citations-layer-conform"]
allowances = []
[PROJECTA."labels.generated-regions-conform"]
allowances = []
[PROJECTA."owners.reach-conform"]
allowances = []
"#;

fn shared_fixture() -> tempfile::TempDir {
    let root = tempfile::tempdir().expect("shared fixture");
    let source = root.path().join("source");
    for directory in [
        "docs",
        ".linter",
        "packages/alpha/src",
        "packages/beta/src",
        "packages/unrelated",
    ] {
        fs::create_dir_all(source.join(directory)).expect("fixture directory");
    }
    for (path, content) in [
        ("public-set.shared.toml", SHARED_MANIFEST),
        ("Cargo.toml", SHARED_ROOT_CARGO),
        ("packages/alpha/Cargo.toml", SHARED_ALPHA_CARGO),
        ("packages/alpha/README.md", "Alpha contract\n"),
        ("packages/alpha/build.rs", "fn main() {}\n"),
        ("packages/alpha/src/lib.rs", "pub fn alpha() {}\n"),
        ("packages/alpha/src/main.rs", "fn main() {}\n"),
        ("packages/alpha/meson.build", "private meson\n"),
        ("packages/beta/Cargo.toml", SHARED_BETA_CARGO),
        ("packages/beta/src/lib.rs", "pub fn beta() {}\n"),
        ("packages/beta/meson.build", "private meson\n"),
        (
            "packages/unrelated/Cargo.toml",
            "[package]\nname = \"unrelated\"\nversion = \"0.1.0\"\n",
        ),
        ("docs/shared.md", "# Shared fixture\n"),
        ("LICENSE-CODE", "fixture code licence\n"),
        ("LICENSE-DOCS", "fixture docs licence\n"),
        ("Cargo.lock", "private lock input\n"),
        (
            ".linter/owners.toml",
            "namespace = \"org.example.linter.owners\"\nversion = [1, 0, 0]\nowners = [\"PROJECTA\"]\npartitions = [{ name = \"fictional-root\", owner = \"PROJECTA\", pattern = \"*VCHAR\" }]\nmay_cite = []\nroot_owner = \"PROJECTA\"\n",
        ),
        (
            ".linter/environments.toml",
            "namespace = \"org.example.linter.environments\"\nversion = [1, 0, 0]\nenvironments = []\n",
        ),
        (".linter/policies.toml", SHARED_POLICIES),
        (".linter/lists.toml", SHARED_LISTS),
        (
            ".linter/shape.toml",
            "namespace = \"org.example.linter.shape\"\nversion = [1, 0, 0]\nuniverse = \"git-tracked\"\nignore = []\n",
        ),
    ] {
        fs::write(source.join(path), content).expect("fixture content");
    }
    fs::set_permissions(
        source.join("packages/alpha/build.rs"),
        fs::Permissions::from_mode(0o755),
    )
    .expect("executable build script");
    git(&source, &["init", "-q", "--initial-branch=main"]);
    git(&source, &["config", "user.name", "Source Fixture"]);
    git(&source, &["config", "user.email", "source@example.com"]);
    git(&source, &["config", "tag.gpgsign", "false"]);
    git(&source, &["add", "."]);
    git(
        &source,
        &[
            "commit",
            "-q",
            "--no-gpg-sign",
            "-m",
            "Shared source fixture",
        ],
    );
    git(&source, &["tag", "v0.18.0"]);
    root
}

fn shared_cut(source: &Path, out: &Path, previous: Option<&Path>) -> Output {
    cut_command_for_manifest(
        source,
        out,
        previous,
        true,
        None,
        None,
        ("public-set.shared.toml", "v0.18.0"),
    )
    .output()
    .expect("shared cut")
}

fn shared_retag(source: &Path, path: &str, from: &str, to: &str) {
    let file = source.join(path);
    let content = fs::read_to_string(&file).expect("source text");
    assert!(content.contains(from), "fixture mutation must match {from}");
    fs::write(&file, content.replacen(from, to, 1)).expect("fixture mutation");
    git(source, &["add", path]);
    git(source, &["commit", "-qm", "Mutated shared source"]);
    git(source, &["tag", "-f", "v0.18.0"]);
}

/// A scoped cut keeps selected package blobs, generates only the root Cargo manifest,
/// and yields the same tree for identical source inputs.
///
/// # Panics
/// Panics only if the fixture or cut violates its projection contract.
/// ´test:integration:shared-cut-preserves-package-entries-and-repeatable-tree´
#[test]
fn shared_cut_preserves_package_entries_and_repeatable_tree() {
    let root = shared_fixture();
    let source = root.path().join("source");
    let first = root.path().join("first");
    let second = root.path().join("second");
    for out in [&first, &second] {
        let output = shared_cut(&source, out, None);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
    }
    assert_eq!(
        git(&first, &["rev-parse", "HEAD^{tree}"]),
        git(&second, &["rev-parse", "HEAD^{tree}"])
    );
    assert_shared_provenance(&source, &first, &second);
    for path in [
        "packages/alpha/Cargo.toml",
        "packages/alpha/README.md",
        "packages/alpha/build.rs",
        "packages/alpha/src/lib.rs",
        "packages/alpha/src/main.rs",
        "packages/beta/Cargo.toml",
        "packages/beta/src/lib.rs",
    ] {
        assert_eq!(
            fs::read(source.join(path)).expect("source bytes"),
            fs::read(first.join(path)).expect("projected bytes"),
            "{path}"
        );
        assert_eq!(
            git(&source, &["ls-tree", "HEAD", "--", path]),
            git(&first, &["ls-tree", "HEAD", "--", path]),
            "{path} mode and blob"
        );
    }
    for path in [
        "packages/alpha/meson.build",
        "packages/beta/meson.build",
        "packages/unrelated/Cargo.toml",
        "Cargo.lock",
        "docs/shared.md",
        "public-set.shared.toml",
    ] {
        assert!(!first.join(path).exists(), "{path} must be absent");
    }
    assert_eq!(
        fs::read(first.join("README.md")).expect("readme"),
        b"# Shared fixture\n"
    );
    assert_shared_cargo(&first);
    let published = fs::read_to_string(first.join("public-set.toml")).expect("manifest snapshot");
    assert!(!published.contains("[scope]"));
    assert!(!published.contains("[[relocations]]"));
    assert!(published.contains("readme = \"README.md\""));
    let public = superloop_publication_profile::Manifest::parse(&published)
        .expect("emitted whole-tree manifest");
    let emitted_paths: Vec<_> = git(&first, &["ls-tree", "-r", "--name-only", "HEAD"])
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(public.select(&emitted_paths).issues, Vec::<String>::new());
    let linter = std::env::var_os("PUBLIC_PACK_TEST_LINTER").expect("registered linter executable");
    let lint = Command::new(linter)
        .args(["check", "--root"])
        .arg(&first)
        .output()
        .expect("emitted tree linter check");
    assert!(
        lint.status.success(),
        "emitted tree linter: {} {}",
        String::from_utf8_lossy(&lint.stdout),
        String::from_utf8_lossy(&lint.stderr)
    );
}

/// Verify that the generated root retains only the selected Cargo workspace contract.
///
/// # Panics
/// Panics only if the generated root differs from the fixture's workspace.
fn assert_shared_cargo(first: &Path) {
    let cargo = fs::read_to_string(first.join("Cargo.toml")).expect("generated Cargo");
    assert!(cargo.contains("[workspace.package]\n# This comment and the following values must be copied verbatim.\nversion = \"0.18.0\"\nedition = \"2024\"\npublish = false\nlicense-file = \"LICENSE-CODE\"\n"));
    assert!(cargo.contains("[workspace.lints.rust]\nwarnings = \"deny\"\n"));
    assert!(!cargo.contains("[profile.release]"));
    assert!(!cargo.contains("repository ="));
    let parsed: toml::Value = toml::from_str(&cargo).expect("valid projected Cargo");
    assert_eq!(parsed["workspace"]["resolver"].as_str(), Some("3"));
    assert_eq!(
        parsed["workspace"]["members"]
            .as_array()
            .expect("members")
            .len(),
        2
    );
    let dependencies = parsed["workspace"]["dependencies"]
        .as_table()
        .expect("retained dependencies");
    assert_eq!(dependencies.len(), 3);
    assert!(cargo.contains("\n\n# Keep beta.\nbeta_workspace = { path = \"packages/beta\", package = \"beta\", features = [\n] }\n"));
    assert!(!cargo.contains("# Omit this trailer."));
    assert!(cargo.contains("# Keep tempfile.\ntempfile = { version = \"3\" }\n"));
    assert!(cargo.contains("# Keep tracing.\ntracing = \"0.1\"\n"));
    assert!(!cargo.contains("# Omit this reason too."));
    for name in ["tracing", "tempfile", "beta_workspace"] {
        assert!(dependencies.contains_key(name), "missing {name}");
    }
    assert_eq!(
        dependencies["beta_workspace"]["path"].as_str(),
        Some("packages/beta")
    );
}

/// Compare the complete generated member against Git source identities and a repeat cut.
///
/// # Panics
/// Panics only if the generated member differs from the fixture's source objects.
fn assert_shared_provenance(source: &Path, first: &Path, second: &Path) {
    let provenance = fs::read_to_string(first.join("docs/shared-library-provenance.toml"))
        .expect("generated provenance");
    let expected = format!(
        "# This records the source of this tree; it is not a signature. Verify that the signed tools tag named by `tools_tag` resolves to `source_commit`.\ntools_tag = \"v0.18.0\"\nsource_commit = \"{}\"\nsource_tree = \"{}\"\nsource_manifest_path = \"public-set.shared.toml\"\nsource_manifest_blob = \"{}\"\nprojection_definition = \"superloop-pack/shared-projection/2\"\n",
        git(source, &["rev-parse", "HEAD"]),
        git(source, &["rev-parse", "HEAD^{tree}"]),
        git(source, &["rev-parse", "HEAD:public-set.shared.toml"]),
    );
    assert_eq!(provenance, expected);
    assert_eq!(
        provenance.as_bytes(),
        fs::read(second.join("docs/shared-library-provenance.toml"))
            .expect("repeat provenance bytes")
    );
}

/// A scoped projection cannot publish an extra Cargo workspace manifest.
///
/// # Panics
/// Panics only if the fixture or cut accepts a manifest outside selected members.
/// ´test:integration:shared-cut-refuses-extra-manifests´
#[test]
fn shared_cut_refuses_extra_manifests() {
    for (path, manifest_change, dependency, expected_field) in [
        (
            "packages/alpha/fixture/Cargo.toml",
            "[[include.rows]]\npattern = \"packages/alpha/fixture/\"\n",
            false,
            "workspace.members",
        ),
        (
            "fixtures/Cargo.toml",
            "inputs = [\"fixtures/Cargo.toml\", ",
            false,
            "workspace.members",
        ),
        (
            "packages/alpha/fixture/Cargo.toml",
            "[[include.rows]]\npattern = \"packages/alpha/fixture/\"\n",
            true,
            "dependencies.beta_alias.path",
        ),
    ] {
        let root = shared_fixture();
        let source = root.path().join("source");
        let out = root.path().join("published");
        let initial = shared_cut(&source, &out, None);
        assert!(
            initial.status.success(),
            "{}",
            String::from_utf8_lossy(&initial.stdout)
        );
        let before = git(&out, &["rev-parse", "HEAD"]);
        fs::create_dir_all(source.join(path).parent().expect("manifest parent"))
            .expect("fixture crate directory");
        fs::write(
            source.join(path),
            "[package]\nname = \"fixture\"\nversion = \"0.18.0\"\n",
        )
        .expect("fixture manifest");
        let manifest_path = source.join("public-set.shared.toml");
        let declaration = fs::read_to_string(&manifest_path).expect("source manifest");
        let changed = if path.starts_with("packages/") {
            declaration.replacen(
                "[[exclude.rows]]",
                &format!("{manifest_change}[[exclude.rows]]"),
                1,
            )
        } else {
            declaration.replacen("inputs = [", manifest_change, 1)
        };
        fs::write(&manifest_path, changed).expect("changed manifest");
        if dependency {
            let alpha_path = source.join("packages/alpha/Cargo.toml");
            let alpha = fs::read_to_string(&alpha_path).expect("alpha manifest");
            fs::write(
                &alpha_path,
                alpha.replacen(
                    "path = \"../beta\", optional = true",
                    "path = \"fixture\", optional = true",
                    1,
                ),
            )
            .expect("changed dependency");
        }
        git(&source, &["add", "."]);
        git(&source, &["commit", "-qm", "Extra manifest fixture"]);
        git(&source, &["tag", "-f", "v0.18.0"]);
        let refused = shared_cut(&source, &out, Some(&out));
        let output = String::from_utf8_lossy(&refused.stdout);
        assert_eq!(refused.status.code(), Some(3), "{path}: {output}");
        assert!(output.contains(path), "{path}: {output}");
        assert!(output.contains(expected_field), "{path}: {output}");
        assert_eq!(git(&out, &["rev-parse", "HEAD"]), before);
    }
}

/// A scoped declaration must put its own manifest, not another input, at the snapshot path.
///
/// # Panics
/// Panics only if invalid manifest relocation changes a published ref.
/// ´test:integration:shared-cut-refuses-wrong-manifest-relocation´
#[test]
fn shared_cut_refuses_wrong_manifest_relocation() {
    for (from, to) in [
        (
            "source = \"public-set.shared.toml\"",
            "source = \".linter/owners.toml\"",
        ),
        (
            "destination = \"public-set.toml\"",
            "destination = \"docs/manifest.toml\"",
        ),
    ] {
        assert_shared_refusal(
            "public-set.shared.toml",
            from,
            to,
            "manifest",
            "public-set.toml",
        );
    }
}

fn assert_shared_refusal(path: &str, from: &str, to: &str, field: &str, subject: &str) {
    let root = shared_fixture();
    let source = root.path().join("source");
    let out = root.path().join("published");
    let initial = shared_cut(&source, &out, None);
    assert!(
        initial.status.success(),
        "{}",
        String::from_utf8_lossy(&initial.stdout)
    );
    let before_head = git(&out, &["rev-parse", "HEAD"]);
    let before_refs = git(&out, &["show-ref", "--heads"]);
    shared_retag(&source, path, from, to);
    let refused = shared_cut(&source, &out, Some(&out));
    let output = String::from_utf8_lossy(&refused.stdout);
    assert_eq!(refused.status.code(), Some(3), "{output}");
    assert!(output.contains(path), "manifest path missing: {output}");
    assert!(output.contains(field), "field missing: {output}");
    assert!(
        output.contains(subject),
        "dependency or path missing: {output}"
    );
    assert_eq!(git(&out, &["rev-parse", "HEAD"]), before_head);
    assert_eq!(git(&out, &["show-ref", "--heads"]), before_refs);
    assert_eq!(git(&out, &["status", "--porcelain"]), "");
}

/// Local and inherited dependencies in ordinary, development, build and target tables
/// cannot refer outside the projected tree, and refusal preserves the published ref.
///
/// # Panics
/// Panics only if a fixture mutation fails or a cut accepts a broken closure.
/// ´test:integration:shared-cut-refuses-dependency-paths-without-moving-refs´
#[test]
fn shared_cut_refuses_dependency_paths_without_moving_refs() {
    for (path, from, to, field, subject) in [
        (
            "packages/alpha/Cargo.toml",
            "path = \"../beta\", optional = true",
            "path = \"../unrelated\", optional = true",
            "dependencies.beta_alias.path",
            "../unrelated",
        ),
        (
            "packages/alpha/Cargo.toml",
            "path = \"../beta\", optional = true",
            "path = \"../../../outside\", optional = true",
            "dependencies.beta_alias.path",
            "../../../outside",
        ),
        (
            "packages/alpha/Cargo.toml",
            "path = \"../beta\", optional = true",
            "path = \"../missing\", optional = true",
            "dependencies.beta_alias.path",
            "../missing",
        ),
        (
            "packages/alpha/Cargo.toml",
            "beta_win = { package = \"beta\", path = \"../beta\" }",
            "beta_win = { package = \"beta\", path = \"../missing\" }",
            "target.cfg(windows).dependencies.beta_win.path",
            "../missing",
        ),
        (
            "packages/alpha/Cargo.toml",
            "beta_build = { package = \"beta\", path = \"../beta\", optional = true }",
            "beta_build = { package = \"beta\", path = \"../missing\", optional = true }",
            "target.cfg(unix).build-dependencies.beta_build.path",
            "../missing",
        ),
        (
            "packages/alpha/Cargo.toml",
            "beta_dev = { package = \"beta\", path = \"../beta\" }",
            "beta_dev = { package = \"beta\", path = \"../missing\" }",
            "dev-dependencies.beta_dev.path",
            "../missing",
        ),
        (
            "Cargo.toml",
            "path = \"packages/beta\"",
            "path = \"packages/unrelated\"",
            "workspace.dependencies.beta_workspace.path",
            "packages/unrelated",
        ),
        (
            "Cargo.toml",
            "tracing = \"0.1\"",
            "other = \"0.1\"",
            "workspace.dependencies.tracing",
            "tracing",
        ),
        (
            "Cargo.toml",
            "tempfile = { version = \"3\" }",
            "other = { version = \"3\" }",
            "workspace.dependencies.tempfile",
            "tempfile",
        ),
    ] {
        assert_shared_refusal(path, from, to, field, subject);
    }
}

/// Declared file references and unsupported resolution forms refuse before publication.
///
/// # Panics
/// Panics only if a fixture mutation fails or a cut accepts invalid declarations.
/// ´test:integration:shared-cut-refuses-missing-files-and-unsupported-resolution´
#[test]
fn shared_cut_refuses_missing_files_and_unsupported_resolution() {
    for (path, from, to, field, subject) in [
        (
            "packages/alpha/Cargo.toml",
            "readme = \"README.md\"",
            "readme = \"missing.md\"",
            "package.readme",
            "missing.md",
        ),
        (
            "packages/alpha/Cargo.toml",
            "build = \"build.rs\"",
            "build = \"missing.rs\"",
            "package.build",
            "missing.rs",
        ),
        (
            "packages/alpha/Cargo.toml",
            "path = \"src/main.rs\"",
            "path = \"src/missing.rs\"",
            "bin.path",
            "src/missing.rs",
        ),
        (
            "Cargo.toml",
            "license-file = \"LICENSE-CODE\"",
            "license-file = \"missing.txt\"",
            "workspace.package.license-file",
            "missing.txt",
        ),
        (
            "Cargo.toml",
            "version = \"0.18.0\"",
            "release = \"0.18.0\"",
            "package.version",
            "version",
        ),
        (
            "Cargo.toml",
            "opt-level = 3",
            "opt-level = 3\n[patch.crates-io]\nalpha = { path = \"packages/alpha\" }",
            "patch",
            "Cargo.toml",
        ),
        (
            "Cargo.toml",
            "opt-level = 3",
            "opt-level = 3\n[replace]\n\"alpha:0.18.0\" = { path = \"packages/alpha\" }",
            "replace",
            "Cargo.toml",
        ),
        (
            "packages/alpha/Cargo.toml",
            "optional = true }",
            "artifact = true }",
            "dependencies.beta_alias.artifact",
            "beta_alias",
        ),
        (
            "packages/alpha/Cargo.toml",
            "optional = true }",
            "optional = \"yes\" }",
            "dependencies.beta_alias.optional",
            "beta_alias",
        ),
        (
            "packages/alpha/Cargo.toml",
            "version.workspace = true",
            "version.workspace = false",
            "package.version.workspace",
            "version",
        ),
        (
            "public-set.shared.toml",
            "\"LICENSE-DOCS\", \".linter/owners.toml\"",
            "\"MISSING-DOCS\", \".linter/owners.toml\"",
            "public.licence_docs",
            "LICENSE-DOCS",
        ),
    ] {
        assert_shared_refusal(path, from, to, field, subject);
    }
}

/// Scoped cuts reject links in both package roots and named inputs before changing refs.
///
/// # Panics
/// Panics only if a source fixture cannot be prepared or a link is published.
/// ´test:integration:shared-cut-refuses-symlink-inputs-without-moving-refs´
#[test]
fn shared_cut_refuses_symlink_inputs_without_moving_refs() {
    for path in ["docs/shared.md", "packages/alpha/src/lib.rs"] {
        let root = shared_fixture();
        let source = root.path().join("source");
        let out = root.path().join("published");
        let initial = shared_cut(&source, &out, None);
        assert!(
            initial.status.success(),
            "{}",
            String::from_utf8_lossy(&initial.stdout)
        );
        let before_head = git(&out, &["rev-parse", "HEAD"]);
        let before_refs = git(&out, &["show-ref", "--heads"]);
        fs::remove_file(source.join(path)).expect("remove regular fixture input");
        symlink("missing", source.join(path)).expect("source symlink");
        git(&source, &["add", path]);
        git(&source, &["commit", "-qm", "Linked shared source"]);
        git(&source, &["tag", "-f", "v0.18.0"]);
        let refused = shared_cut(&source, &out, Some(&out));
        let output = String::from_utf8_lossy(&refused.stdout);
        assert_eq!(refused.status.code(), Some(3), "{output}");
        assert!(output.contains(path), "{output}");
        assert!(output.contains("symlink input"), "{output}");
        assert_eq!(git(&out, &["rev-parse", "HEAD"]), before_head);
        assert_eq!(git(&out, &["show-ref", "--heads"]), before_refs);
    }
}

/// Scoped cuts require a release-form tag matching the source workspace version.
///
/// # Panics
/// Panics only if a mismatched release tag publishes or moves a destination ref.
/// ´test:integration:shared-cut-refuses-nonrelease-or-mismatched-tags´
#[test]
fn shared_cut_refuses_nonrelease_or_mismatched_tags() {
    let root = shared_fixture();
    let source = root.path().join("source");
    git(&source, &["tag", "source-v1"]);
    let out = root.path().join("published");
    let nonrelease = cut_command_for_manifest(
        &source,
        &out,
        None,
        true,
        None,
        None,
        ("public-set.shared.toml", "source-v1"),
    )
    .output()
    .expect("nonrelease cut");
    let output = String::from_utf8_lossy(&nonrelease.stdout);
    assert_eq!(nonrelease.status.code(), Some(3), "{output}");
    assert!(
        output.contains("vX.Y.Z matching workspace.package.version"),
        "{output}"
    );
    assert!(!out.exists());

    let initial = shared_cut(&source, &out, None);
    assert!(
        initial.status.success(),
        "{}",
        String::from_utf8_lossy(&initial.stdout)
    );
    let before_head = git(&out, &["rev-parse", "HEAD"]);
    shared_retag(
        &source,
        "Cargo.toml",
        "version = \"0.18.0\"",
        "version = \"0.19.0\"",
    );
    let mismatch = shared_cut(&source, &out, Some(&out));
    let output = String::from_utf8_lossy(&mismatch.stdout);
    assert_eq!(mismatch.status.code(), Some(3), "{output}");
    assert!(
        output.contains("vX.Y.Z matching workspace.package.version"),
        "{output}"
    );
    assert_eq!(git(&out, &["rev-parse", "HEAD"]), before_head);
}

/// Scoped cuts cannot mint an unsigned public tag, including on an existing destination.
///
/// # Panics
/// Panics only if a scoped public tag changes a destination ref.
/// ´test:integration:shared-cut-refuses-unsigned-public-tag´
#[test]
fn shared_cut_refuses_unsigned_public_tag() {
    let root = shared_fixture();
    let source = root.path().join("source");
    let out = root.path().join("published");
    let initial = shared_cut(&source, &out, None);
    assert!(
        initial.status.success(),
        "{}",
        String::from_utf8_lossy(&initial.stdout)
    );
    let before_head = git(&out, &["rev-parse", "HEAD"]);
    let before_refs = git(&out, &["show-ref", "--heads"]);
    let refused = cut_command_for_manifest(
        &source,
        &out,
        Some(&out),
        true,
        None,
        Some("v0.18.0"),
        ("public-set.shared.toml", "v0.18.0"),
    )
    .output()
    .expect("tagged scoped cut");
    let output = String::from_utf8_lossy(&refused.stdout);
    assert_eq!(refused.status.code(), Some(3), "{output}");
    assert!(output.contains("public_tag"), "{output}");
    assert!(output.contains("unsigned public tag"), "{output}");
    assert_eq!(git(&out, &["rev-parse", "HEAD"]), before_head);
    assert_eq!(git(&out, &["show-ref", "--heads"]), before_refs);
    assert_eq!(git(&out, &["tag", "--list"]), "");
}

/// Batched projection preserves binary bytes, unusual paths, symlinks and executable modes.
///
/// # Panics
/// Panics only if fixture IO fails, projection changes bytes or Git runs per file.
/// ´test:integration:projection-batches-blobs-and-index-entries´
#[test]
fn projection_batches_blobs_and_index_entries() {
    let root = fixture();
    let source = root.path().join("source");
    let mut files = Vec::new();
    for index in 0..128 {
        let path = format!("public/blob {index:03}");
        let content = vec![0, b'\n', index, 255, b'\t'];
        fs::write(source.join(&path), &content).expect("binary source");
        files.push((path, content));
    }
    for (path, content) in [
        ("public/empty", Vec::new()),
        (
            "public/large.bin",
            (0..=255).cycle().take(131_072).collect(),
        ),
    ] {
        fs::write(source.join(path), &content).expect("sized source blob");
        files.push((path.into(), content));
    }
    for path in ["public/quote\"name", "public/tab\tname", "public/café"] {
        fs::write(source.join(path), b"unusual\0bytes\n").expect("unusual source path");
        files.push((path.into(), b"unusual\0bytes\n".to_vec()));
    }
    git(&source, &["add", "."]);
    git(&source, &["commit", "-qm", "Binary projection fixture"]);
    git(&source, &["tag", "-f", "source-v1"]);
    let out = root.path().join("batched");
    let trace = root.path().join("git-trace.json");
    let output = cut_command(&source, &out, None, true, None, None)
        .env("GIT_TRACE2_EVENT", &trace)
        .output()
        .expect("traced cut");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stdout)
    );
    for (path, content) in files {
        assert_eq!(fs::read(out.join(path)).expect("projected bytes"), content);
    }
    assert_eq!(
        fs::read_link(out.join("public/link")).expect("link"),
        Path::new("tool")
    );
    assert_eq!(
        fs::metadata(out.join("public/tool"))
            .expect("mode")
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    assert_eq!(
        git(&out, &["ls-tree", "-r", "-z", "HEAD", "--", "public"]),
        git(&source, &["ls-tree", "-r", "-z", "HEAD", "--", "public"])
    );
    let starts: Vec<Vec<String>> = fs::read_to_string(trace)
        .expect("trace")
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("trace JSON"))
        .filter(|row| row["event"] == "start")
        .map(|row| {
            row["argv"]
                .as_array()
                .expect("argv")
                .iter()
                .map(|v| v.as_str().expect("argument").to_owned())
                .collect()
        })
        .collect();
    let count = |op: &str| {
        starts
            .iter()
            .filter(|args| args.iter().any(|arg| arg == op))
            .count()
    };
    assert_eq!(count("hash-object"), 1);
    assert_eq!(count("update-index"), 1);
    assert_eq!(
        starts
            .iter()
            .filter(|args| args.windows(2).any(|pair| pair == ["cat-file", "blob"]))
            .count(),
        0
    );
    assert_eq!(
        starts
            .iter()
            .filter(|args| args.windows(2).any(|pair| pair == ["cat-file", "--batch"]))
            .count(),
        1
    );
}

/// Public messages preserve overrides and reproduce commit and tag objects.
///
/// # Panics
/// Panics only if fixture IO fails or a publication message violates its contract.
/// ´claim:integration:publication-messages-are-verbatim-and-reproducible´
/// ´test:integration:publication-messages-are-verbatim-and-reproducible´
#[test]
fn publication_messages_are_verbatim_and_reproducible() {
    let root = fixture();
    let source = root.path().join("source");
    for (index, (public_tag, message, expected)) in [
        (None, None, "feat(release): publish the source set\n"),
        (Some("v0.1.0"), None, "feat(release): publish v0.1.0\n"),
        (
            None,
            Some(" custom subject \n\nbody  \n\n"),
            " custom subject \n\nbody  \n",
        ),
        (
            Some("v0.1.0"),
            Some(" custom subject \n\nbody  \n\n"),
            " custom subject \n\nbody  \n",
        ),
    ]
    .iter()
    .enumerate()
    {
        let first = root.path().join(format!("message-{index}"));
        let recut = root.path().join(format!("message-recut-{index}"));
        for out in [&first, &recut] {
            let mut command = cut_command(&source, out, None, true, None, *public_tag);
            if let Some(message) = message {
                command.args(["--message", message]);
            }
            let report = success(command.output().expect("cut binary"));
            assert!(report.contains(if message.is_some() {
                " message_override=yes"
            } else {
                " message_override=no"
            }));
            let object = Command::new("git")
                .current_dir(out)
                .args(["cat-file", "commit", "HEAD"])
                .output()
                .expect("commit object");
            assert!(object.status.success());
            let object = String::from_utf8(object.stdout).expect("commit text");
            assert_eq!(object.split_once("\n\n").expect("message").1, *expected);
        }
        assert_eq!(
            git(&first, &["rev-parse", "HEAD"]),
            git(&recut, &["rev-parse", "HEAD"])
        );
        if let Some(tag) = public_tag {
            assert_eq!(
                git(&first, &["rev-parse", tag]),
                git(&recut, &["rev-parse", tag])
            );
        }
    }
    for message in ["", "\n\n", " \t\n"] {
        let out = root.path().join("empty-message");
        let output = cut_command(&source, &out, None, true, None, None)
            .args(["--message", message])
            .output()
            .expect("cut binary");
        assert!(!output.status.success());
        assert!(!out.exists());
    }
}

/// Public tags bind the publishing identity and date reproducibly to each commit.
///
/// # Panics
/// Panics only if fixture IO fails or a public tag violates its contract.
/// ´claim:integration:public-tags-bind-reproducible-public-commits´
/// ´test:integration:public-tags-bind-reproducible-public-commits´
#[test]
fn public_tags_bind_reproducible_public_commits() {
    let root = fixture();
    let source = root.path().join("source");
    for (index, date) in [None, Some("2026-10-12T16:11:22Z")].iter().enumerate() {
        let first = root.path().join(format!("tagged-{index}"));
        let recut = root.path().join(format!("recut-{index}"));
        for out in [&first, &recut] {
            let report = success(cut_with_public_tag(
                &source,
                out,
                None,
                true,
                *date,
                Some("v0.1.0"),
            ));
            assert!(report.contains(" public_tag=v0.1.0"));
            assert_eq!(
                git(out, &["rev-parse", "v0.1.0^{}"]),
                git(out, &["rev-parse", "HEAD"])
            );
            let tag = git(out, &["cat-file", "-p", "v0.1.0"]);
            assert!(tag.contains("tagger Fixture Author <fixture@example.com>"));
            assert!(tag.ends_with("fixture-repository v0.1.0\n\n### Added\n\n- First fixture."));
            assert!(!tag.contains("BEGIN PGP SIGNATURE"));
            assert_eq!(
                git(out, &["tag", "-l", "--format=%(taggerdate:raw)", "v0.1.0"]),
                git(out, &["show", "-s", "--date=raw", "--format=%cd", "HEAD"])
            );
            assert_eq!(
                git(out, &["tag", "-l", "--format=%(taggerdate:unix)", "v0.1.0"])
                    .parse::<i64>()
                    .expect("tag epoch"),
                git(out, &["show", "-s", "--format=%ct", "HEAD"])
                    .parse::<i64>()
                    .expect("commit epoch")
            );
        }
        assert_eq!(
            git(&first, &["rev-parse", "v0.1.0"]),
            git(&recut, &["rev-parse", "v0.1.0"])
        );
        success(cut_with_public_tag(
            &source,
            &first,
            Some(&first),
            true,
            *date,
            Some("v0.1.1"),
        ));
        assert_eq!(
            git(&first, &["rev-parse", "v0.1.1^{}"]),
            git(&first, &["rev-parse", "HEAD"])
        );
        assert!(
            !cut_with_public_tag(&source, &first, Some(&first), true, *date, Some("v0.1.1"))
                .status
                .success()
        );
    }
    for tag in ["", "bad..name", "bad name", "bad.lock", "bad/name/"] {
        let out = root.path().join("invalid-tag");
        assert!(
            !cut_with_public_tag(&source, &out, None, true, None, Some(tag))
                .status
                .success()
        );
        assert!(!out.exists());
    }
}

/// Tag notes select one released section and overrides preserve their exact bytes.
///
/// # Panics
/// Panics only if fixture IO fails or tag notes violate their contract.
/// ´test:integration:tag-notes-select-release-sections-and-preserve-overrides´
#[test]
fn tag_notes_select_release_sections_and_preserve_overrides() {
    let root = fixture();
    let source = root.path().join("source");
    let first = root.path().join("notes");
    success(cut_with_public_tag(
        &source,
        &first,
        None,
        true,
        None,
        Some("0.1.1"),
    ));
    assert_eq!(
        git(&first, &["tag", "-l", "--format=%(contents)", "0.1.1"]),
        "fixture-repository 0.1.1\n\n### Fixed\n\n- Later fixture."
    );
    let footer = root.path().join("footer-notes");
    success(cut_with_public_tag(
        &source,
        &footer,
        None,
        true,
        None,
        Some("v0.1.0"),
    ));
    let object = Command::new("git")
        .current_dir(&footer)
        .args(["cat-file", "tag", "v0.1.0"])
        .output()
        .expect("tag object");
    assert!(object.status.success());
    let object = String::from_utf8(object.stdout).expect("tag text");
    assert_eq!(
        object.split_once("\n\n").expect("tag message").1,
        "fixture-repository v0.1.0\n\n### Added\n\n- First fixture.\n"
    );
    let absent = root.path().join("absent");
    let output = cut_with_public_tag(&source, &absent, None, true, None, Some("v9.0.0"));
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stdout)
            .contains("CHANGELOG.md requires heading ## [9.0.0] - DATE")
    );
    assert!(!absent.exists());
    git(&source, &["rm", "CHANGELOG.md"]);
    git(
        &source,
        &["commit", "--no-gpg-sign", "-m", "Remove fixture notes"],
    );
    git(&source, &["tag", "-f", "source-v1"]);
    let output = cut_with_public_tag(&source, &absent, None, true, None, Some("v0.1.0"));
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stdout)
            .contains("CHANGELOG.md requires heading ## [0.1.0] - DATE")
    );
    assert!(!absent.exists());
    let recut = root.path().join("override-recut");
    let message = " custom tag subject \n\n# preserved comment\nbody  \n\n";
    for out in [&absent, &recut] {
        let output = cut_command(&source, out, None, true, None, Some("v0.1.0"))
            .args(["--tag-message", message])
            .output()
            .expect("cut binary");
        assert!(success(output).contains(" tag_message_override=yes"));
        let object = Command::new("git")
            .current_dir(out)
            .args(["cat-file", "tag", "v0.1.0"])
            .output()
            .expect("tag object");
        assert!(object.status.success());
        let object = String::from_utf8(object.stdout).expect("tag text");
        assert_eq!(object.split_once("\n\n").expect("tag message").1, message);
    }
    assert_eq!(
        git(&absent, &["rev-parse", "v0.1.0"]),
        git(&recut, &["rev-parse", "v0.1.0"])
    );
}

/// Empty release sections and blank tag overrides refuse publication.
///
/// # Panics
/// Panics only if fixture IO fails or invalid release notes are accepted.
/// ´test:integration:empty-release-notes-refuse-publication´
#[test]
fn empty_release_notes_refuse_publication() {
    let root = fixture();
    let source = root.path().join("source");
    let absent = root.path().join("absent");
    for body in ["", " \t\n", "\n[0.1.0]: https://example.com/release\n"] {
        fs::write(
            source.join("CHANGELOG.md"),
            format!("# Changelog\n\n## [0.1.0] - 2026-10-12\n{body}\n## [Older]\n"),
        )
        .expect("empty notes");
        git(&source, &["add", "CHANGELOG.md"]);
        git(
            &source,
            &["commit", "--no-gpg-sign", "-m", "Empty fixture notes"],
        );
        git(&source, &["tag", "-f", "source-v1"]);
        let output = cut_with_public_tag(&source, &absent, None, true, None, Some("v0.1.0"));
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .contains("CHANGELOG.md requires non-empty body for heading ## [0.1.0] - DATE")
        );
        assert!(!absent.exists());
    }
    for message in ["", " \t\n"] {
        let output = cut_command(&source, &absent, None, true, None, Some("v0.1.0"))
            .args(["--tag-message", message])
            .output()
            .expect("cut binary");
        assert!(!output.status.success());
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .contains("tag-message must be non-empty and contain no NUL")
        );
        assert!(!absent.exists());
    }
}

/// Explicit dates set both identities' timestamps and preserve deterministic recuts.
///
/// # Panics
/// Panics only if fixture IO fails or publication violates its date contract.
/// ´claim:integration:publication-dates-apply-to-roots-and-later-commits´
/// ´test:integration:publication-dates-apply-to-roots-and-later-commits´
#[test]
fn publication_dates_apply_to_roots_and_later_commits() {
    let root = fixture();
    let source = root.path().join("source");
    let first = root.path().join("dated-first");
    let second = root.path().join("dated-second");
    let date = "2026-10-12T16:11:22Z";
    let report = success(cut_with_date(&source, &first, None, true, Some(date)));
    assert!(report.contains(&format!(
        " date={} ",
        git(&first, &["show", "-s", "--format=%aI"])
    )));
    assert_eq!(
        git(&first, &["show", "-s", "--date=raw", "--format=%ad|%cd"]),
        "1791821482 +0000|1791821482 +0000"
    );
    success(cut_with_date(&source, &second, None, true, Some(date)));
    for format in ["--format=%H", "--format=%T"] {
        assert_eq!(
            git(&first, &["show", "-s", format]),
            git(&second, &["show", "-s", format])
        );
    }
    assert_eq!(
        git(&first, &["show", "-s", "--format=%at %ct"])
            .split_whitespace()
            .map(|value| value.parse::<i64>().expect("epoch seconds"))
            .collect::<Vec<_>>(),
        [1_791_821_482; 2]
    );
    let parent = git(&first, &["rev-parse", "HEAD"]);
    let later = "2026-10-13T17:12:23.456+02:30";
    success(cut_with_date(
        &source,
        &first,
        Some(&first),
        true,
        Some(later),
    ));
    assert_eq!(git(&first, &["rev-parse", "HEAD^"]), parent);
    assert_eq!(
        git(&first, &["show", "-s", "--date=raw", "--format=%ad|%cd"]),
        "1791902543 +0230|1791902543 +0230"
    );
    assert_eq!(
        git(&first, &["show", "-s", "--format=%at %ct"])
            .split_whitespace()
            .map(|value| value.parse::<i64>().expect("epoch seconds"))
            .collect::<Vec<_>>(),
        [1_791_902_543; 2]
    );
}

/// Malformed dates refuse before publishing a destination.
///
/// # Panics
/// Panics only if fixture IO fails or an invalid date reaches publication.
/// ´claim:integration:invalid-publication-dates-refuse-before-creating-output´
/// ´test:integration:invalid-publication-dates-refuse-before-creating-output´
#[test]
fn invalid_publication_dates_refuse_before_creating_output() {
    let root = fixture();
    let source = root.path().join("source");
    let out = root.path().join("invalid-date");
    for date in [
        "",
        "yesterday",
        "2026-10-12T16:11:22",
        "2026-02-29T16:11:22Z",
        "2026-13-12T16:11:22Z",
        "2026-10-12T24:11:22Z",
        "2026-10-12T16:11:22+24:00",
        "2026-10-12T16:11:22+00:60",
        "2026-10-12T16:11:22.Z",
        "2026-10-12T16:11:22Zextra",
    ] {
        let output = cut_with_date(&source, &out, None, true, Some(date));
        assert_eq!(output.status.code(), Some(3));
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .contains("date requires RFC 3339 with an explicit offset or Z")
        );
        assert!(!out.exists());
    }
}

fn success(output: Output) -> String {
    let text = String::from_utf8(output.stdout).expect("cut text");
    assert!(
        output.status.success(),
        "{text}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(text.matches("RUN-REPORT").count(), 1);
    text
}

/// A cut has one public root, stable tree bytes and modes, and explicit publication identity.
///
/// # Panics
/// Panics only if fixture IO fails or the cut violates its tree or history contract.
/// ´claim:integration:cuts-reproduce-the-public-tree-and-append-only-public-history´
/// ´test:integration:cuts-reproduce-the-public-tree-and-append-only-public-history´
#[test]
fn cuts_reproduce_the_public_tree_and_append_only_public_history() {
    let root = fixture();
    let source = root.path().join("source");
    let first = root.path().join("first");
    let second = root.path().join("second");
    let report = success(cut(&source, &first, None, true));
    assert!(report.contains("cut files=7 "), "{report}");
    assert!(report.contains(&format!(
        "source_commit={}",
        git(&source, &["rev-parse", "HEAD"])
    )));
    assert_eq!(git(&first, &["rev-list", "--count", "HEAD"]), "1");
    let source_time = git(&source, &["show", "-s", "--format=%ct"]);
    assert_eq!(
        git(&first, &["show", "-s", "--format=%at|%ct"]),
        format!("{source_time}|{source_time}")
    );
    assert_eq!(
        git(&first, &["show", "-s", "--format=%an <%ae>|%cn <%ce>"]),
        "Fixture Author <fixture@example.com>|Fixture Author <fixture@example.com>"
    );
    assert_eq!(
        git(&first, &["ls-tree", "-r", "--name-only", "HEAD"]),
        "CHANGELOG.md\nLICENSE-CODE\nLICENSE-DOCS\nREADME.md\npublic-set.toml\npublic/link\npublic/tool"
    );
    assert!(!first.join("docs/shared-library-provenance.toml").exists());
    for path in ["LICENSE-CODE", "LICENSE-DOCS", "public/link", "public/tool"] {
        assert_eq!(
            git(&first, &["ls-tree", "HEAD", "--", path]),
            git(&source, &["ls-tree", "HEAD", "--", path])
        );
    }
    let public_manifest =
        fs::read_to_string(first.join("public-set.toml")).expect("public manifest");
    assert!(public_manifest.contains("Exclusion is a source-side matter"));
    assert!(public_manifest.contains("future-private/"));
    assert_eq!(
        fs::read_to_string(source.join("public-set.toml")).expect("source manifest"),
        MANIFEST
    );
    let manifest = superloop_publication_profile::Manifest::parse(&public_manifest)
        .expect("public manifest schema");
    let paths = git(&first, &["ls-files"])
        .lines()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let selection = manifest.select(&paths);
    assert!(selection.issues.is_empty(), "{:?}", selection.issues);
    assert_eq!(selection.excluded, 0);
    assert_eq!(selection.included, paths);
    assert_eq!(
        git(&first, &["rev-parse", "HEAD:README.md"]),
        git(&source, &["rev-parse", "HEAD:docs/readme.txt"])
    );
    let message = git(&first, &["show", "-s", "--format=%B"]);
    assert_eq!(message, "feat(release): publish the source set");
    assert_eq!(
        fs::read(first.join("README.md")).expect("readme"),
        b"public readme\n"
    );
    assert_eq!(
        fs::read_link(first.join("public/link")).expect("link"),
        Path::new("tool")
    );
    assert_eq!(
        fs::metadata(first.join("public/tool"))
            .expect("mode")
            .permissions()
            .mode()
            & 0o777,
        0o755
    );
    assert!(!first.join("private.txt").exists());
    assert!(!git(&first, &["cat-file", "commit", "HEAD"]).contains("gpgsig"));
    let tree = git(&first, &["show", "-s", "--format=%T"]);
    fs::create_dir(&second).expect("empty output directory");
    success(cut(&source, &second, None, true));
    assert_eq!(tree, git(&second, &["show", "-s", "--format=%T"]));
    assert_eq!(
        git(&first, &["ls-tree", "-r", "HEAD"]),
        git(&second, &["ls-tree", "-r", "HEAD"])
    );
    let previous = git(&first, &["rev-parse", "HEAD"]);
    success(cut(&source, &first, Some(&first), true));
    assert_eq!(git(&first, &["rev-list", "--count", "HEAD"]), "2");
    assert_eq!(git(&first, &["rev-parse", "HEAD^"]), previous);
    assert_eq!(git(&first, &["show", "-s", "--format=%T"]), tree);
    assert_eq!(git(&first, &["status", "--porcelain"]), "");
}

/// Missing identity, missing licence, mismatched output and dirty input refuse before publication.
///
/// # Panics
/// Panics only if fixture IO fails or a refusal changes the publication destination.
/// ´claim:integration:required-inputs-and-existing-publication-are-guarded´
/// ´test:integration:required-inputs-and-existing-publication-are-guarded´
#[test]
fn required_inputs_and_existing_publication_are_guarded() {
    for input in ["LICENSE-CODE", "LICENSE-DOCS", "public-set.toml"] {
        refuses_consumed_input(input);
    }
    let root = fixture();
    let source = root.path().join("source");
    let out = root.path().join("out");
    assert_eq!(cut(&source, &out, None, false).status.code(), Some(2));
    assert!(!out.exists());
    git(
        &source,
        &[
            "commit",
            "--allow-empty",
            "-q",
            "--no-gpg-sign",
            "-m",
            "After tag",
        ],
    );
    let output = cut(&source, &out, None, true);
    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stdout).contains("clean checkout of tag required"));
    assert!(!out.exists());
    git(&source, &["reset", "--hard", "source-v1"]);
    fs::create_dir(&out).expect("initial output");
    fs::write(out.join("retain.txt"), "retain me").expect("existing output bytes");
    let output = cut(&source, &out, None, true);
    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stdout).contains("empty"));
    assert_eq!(
        fs::read(out.join("retain.txt")).expect("retained"),
        b"retain me"
    );
    assert!(!out.join(".git").exists());
    fs::remove_file(out.join("retain.txt")).expect("remove fixture bytes");
    fs::remove_dir(&out).expect("remove fixture directory");
    fs::write(source.join("private.txt"), "dirty").expect("dirty source");
    assert_eq!(cut(&source, &out, None, true).status.code(), Some(3));
    assert!(!out.exists());
    git(&source, &["checkout", "--", "private.txt"]);
    success(cut(&source, &out, None, true));
    let before = git(&out, &["rev-parse", "HEAD"]);
    let other = root.path().join("other");
    fs::create_dir(&other).expect("other");
    let output = cut(&source, &other, Some(&out), true);
    assert_eq!(output.status.code(), Some(3));
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("previous must name the same directory")
    );
    assert_eq!(git(&out, &["rev-parse", "HEAD"]), before);
    fs::write(out.join("untracked"), "retain me").expect("dirty output");
    assert_eq!(cut(&source, &out, Some(&out), true).status.code(), Some(3));
    assert_eq!(
        fs::read(out.join("untracked")).expect("retained"),
        b"retain me"
    );
    for licence in ["LICENSE-CODE", "LICENSE-DOCS"] {
        let missing_root = fixture();
        let source = missing_root.path().join("source");
        git(&source, &["rm", licence]);
        git(
            &source,
            &["commit", "-q", "--no-gpg-sign", "-m", "Licence absent"],
        );
        git(&source, &["tag", "-f", "source-v1"]);
        let missing = missing_root.path().join("missing");
        let output = cut(&source, &missing, None, true);
        assert_eq!(output.status.code(), Some(3));
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .contains(&format!("{licence} is absent from the public set"))
        );
        assert!(!missing.exists());
    }
}

/// A publication must declare its repository name even with a tag-message override.
///
/// # Panics
/// Panics only if fixture IO fails or an unnamed publication is accepted.
/// ´test:integration:missing-public-name-refuses-publication´
#[test]
fn missing_public_name_refuses_publication() {
    let root = fixture();
    let source = root.path().join("source");
    fs::write(
        source.join("public-set.toml"),
        MANIFEST.replace("name = \"fixture-repository\"\n", ""),
    )
    .expect("unnamed manifest");
    git(&source, &["add", "public-set.toml"]);
    git(
        &source,
        &["commit", "-q", "--no-gpg-sign", "-m", "Missing name"],
    );
    git(&source, &["tag", "-f", "source-v1"]);
    let out = root.path().join("out");
    for override_message in [None, Some("Explicit notes")] {
        let mut command = cut_command(&source, &out, None, true, None, Some("v0.1.0"));
        if let Some(message) = override_message {
            command.args(["--tag-message", message]);
        }
        let output = command.output().expect("cut binary");
        assert_eq!(output.status.code(), Some(3));
        assert!(String::from_utf8_lossy(&output.stdout).contains("missing field `name`"));
        assert!(!out.exists());
    }
}

/// Blank names and control characters cannot become annotated tag subjects.
///
/// # Panics
/// Panics only if fixture IO fails or an invalid publication name is accepted.
/// ´test:integration:invalid-public-names-refuse-publication´
#[test]
fn invalid_public_names_refuse_publication() {
    for name in [
        "",
        "   ",
        "fixture\\nrepository",
        "fixture\\trepository",
        "fixture\\u007Frepository",
    ] {
        let root = fixture();
        let source = root.path().join("source");
        fs::write(
            source.join("public-set.toml"),
            MANIFEST.replace(
                "name = \"fixture-repository\"",
                &format!("name = \"{name}\""),
            ),
        )
        .expect("invalid name manifest");
        git(&source, &["add", "public-set.toml"]);
        git(
            &source,
            &["commit", "-q", "--no-gpg-sign", "-m", "Invalid name"],
        );
        git(&source, &["tag", "-f", "source-v1"]);
        let out = root.path().join("out");
        let output = cut_with_public_tag(&source, &out, None, true, None, Some("v0.1.0"));
        assert_eq!(output.status.code(), Some(3));
        assert!(
            String::from_utf8_lossy(&output.stdout)
                .contains("public-set requires a non-empty single-line public.name")
        );
        assert!(!out.exists());
    }
}

/// Root README replacement requires an explicit reasoned exclusion.
///
/// # Panics
/// Panics only if fixture IO fails or README selection violates its contract.
/// ´test:integration:root-readme-replacement-requires-exclusion´
#[test]
fn root_readme_replacement_requires_exclusion() {
    for selector in ["README.md", "README.*"] {
        let root = fixture();
        let source = root.path().join("source");
        let out = root.path().join("out");
        fs::write(source.join("README.md"), "private root README\n").expect("root README");
        for excluded in [false, true] {
            let manifest = if excluded {
                MANIFEST.replace(
                    "[exclude]\nrows = [",
                    &format!("[exclude]\nrows = [{{ pattern = \"{selector}\", reason = \"Public README replaces it.\" }}, "),
                )
            } else {
                MANIFEST.replace(
                    "[include]\nrows = [",
                    &format!("[include]\nrows = [{{ pattern = \"{selector}\" }}, "),
                )
            };
            fs::write(source.join("public-set.toml"), manifest).expect("README selection");
            git(&source, &["add", "."]);
            git(
                &source,
                &["commit", "-q", "--no-gpg-sign", "-m", "README selection"],
            );
            git(&source, &["tag", "-f", "source-v1"]);
            let output = cut(&source, &out, None, true);
            if excluded {
                success(output);
                assert_eq!(
                    fs::read(out.join("README.md")).expect("public README"),
                    b"public readme\n"
                );
            } else {
                assert_eq!(output.status.code(), Some(3));
                let report = String::from_utf8_lossy(&output.stdout);
                assert!(report.contains(&format!("include selector {selector}")));
                assert!(report.contains("change the row to an exclusion with a reason"));
                assert!(!out.exists());
            }
        }
    }
}

fn refuses_consumed_input(input: &str) {
    let root = fixture();
    let source = root.path().join("source");
    fs::write(
        source.join("public-set.toml"),
        MANIFEST.replace("docs/readme.txt", input),
    )
    .expect("conflicting README source");
    git(&source, &["add", "public-set.toml"]);
    git(
        &source,
        &["commit", "-q", "--no-gpg-sign", "-m", "Conflicting README"],
    );
    git(&source, &["tag", "-f", "source-v1"]);
    let out = root.path().join("out");
    let output = cut(&source, &out, None, true);
    assert_eq!(output.status.code(), Some(3));
    assert!(
        String::from_utf8_lossy(&output.stdout)
            .contains("public README source must differ from manifest and licence paths")
    );
    assert!(!out.exists());
}
