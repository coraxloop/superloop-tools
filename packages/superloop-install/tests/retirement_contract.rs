use std::fs;
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use std::time::Duration;
use superloop_install::retirement::{
    InventoryArgs, RetainedInvocation, RetainedSetArgs, inventory, stage_retained_set,
};

struct Fixture {
    root: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        let fixture = Self {
            root: tempfile::tempdir().expect("fixture root"),
        };
        fs::set_permissions(fixture.root.path(), fs::Permissions::from_mode(0o700))
            .expect("private fixture root");
        for stage in ["old", "new", "live"] {
            fs::create_dir_all(fixture.path(&format!("{stage}/opt/tools/bin"))).expect("stage");
            for suffix in ["", "/opt", "/opt/tools", "/opt/tools/bin"] {
                fs::set_permissions(
                    fixture.path(&format!("{stage}{suffix}")),
                    fs::Permissions::from_mode(0o700),
                )
                .expect("private stage directory");
            }
            fixture.write(&format!("{stage}/opt/tools/bin/keep"), b"retained");
        }
        for stage in ["old", "live"] {
            fixture.write(&format!("{stage}/opt/tools/bin/retired"), b"old executable");
            fixture.write(
                &format!("{stage}/opt/tools/bin/retired.provenance"),
                b"old provenance",
            );
        }
        fixture.inventory("old", &"a".repeat(40));
        fixture.inventory("new", &"b".repeat(40));
        fixture
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.path().join(relative)
    }

    fn write(&self, relative: &str, bytes: &[u8]) {
        let path = self.path(relative);
        fs::write(&path, bytes).expect("fixture bytes");
        fs::set_permissions(path, fs::Permissions::from_mode(0o600)).expect("fixture mode");
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_superloop-install"));
        command.current_dir(self.root.path());
        command
    }

    fn inventory(&self, stage: &str, commit: &str) {
        let output = self
            .command()
            .arg("inventory")
            .arg("--stage")
            .arg(self.path(stage))
            .args([
                "--prefix",
                "/opt/tools",
                "--repository",
                "fixture",
                "--source-commit",
                commit,
            ])
            .arg("--report")
            .arg(self.path(&format!("{stage}.json")))
            .output()
            .expect("inventory binary");
        success(&output);
    }

    fn retire(&self, destinations: &[&str]) -> Output {
        let mut command = self.command();
        command
            .arg("retire")
            .arg("--old-inventory")
            .arg(self.path("old.json"))
            .arg("--new-inventory")
            .arg(self.path("new.json"))
            .args(["--prefix", "/opt/tools"])
            .arg("--destdir")
            .arg(self.path("live"))
            .arg("--recovery")
            .arg(self.path("recovery"))
            .arg("--report")
            .arg(self.path("report.json"));
        for destination in destinations {
            command.args(["--destination", destination]);
        }
        command.output().expect("retirement binary")
    }

    fn report(&self) -> Value {
        serde_json::from_slice(&fs::read(self.path("report.json")).expect("report bytes"))
            .expect("report JSON")
    }
}

fn success(output: &Output) {
    assert!(
        output.status.success(),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// ´test:integration:retained-read-only-commands-report-staged-verified-and-damaged-evidence´
#[test]
fn retained_read_only_commands_report_staged_verified_and_damaged_evidence() {
    let fixture = tempfile::tempdir().expect("fixture");
    let runner = Fixture::new();
    let source = fixture.path().join("source");
    let sets = fixture.path().join("sets");
    let program = source.join("opt/tools/bin/hook");
    fs::create_dir_all(program.parent().expect("parent")).expect("stage");
    fs::create_dir(&sets).expect("sets");
    for path in [
        &source,
        &source.join("opt"),
        &source.join("opt/tools"),
        &source.join("opt/tools/bin"),
        &sets,
    ] {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).expect("custody");
    }
    fs::write(&program, b"program").expect("program");
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).expect("executable");
    let reviewed = fixture.path().join("reviewed.json");
    inventory(&InventoryArgs {
        stage: source.clone(),
        prefix: PathBuf::from("/opt/tools"),
        repository: "fixture".into(),
        source_commit: "a".repeat(40),
        report: reviewed.clone(),
    })
    .expect("inventory");
    let staged = stage_retained_set(&RetainedSetArgs {
        inventory: &reviewed,
        stage: &source,
        retained_root: &sets,
        report: &fixture.path().join("report.json"),
        build_identity: "fixture-build",
        invocations: &[RetainedInvocation {
            program: PathBuf::from("bin/hook"),
            arguments: vec!["--fixture".into()],
        }],
        store_format: "serial_v1",
        protocol: "fixture-v1",
        runtime_prerequisites: &["system libc".into()],
        lock_timeout: Duration::from_secs(1),
    })
    .expect("stage set");
    let without_prerequisites = stage_without_prerequisites(&fixture, &reviewed, &source, &sets);
    let staging_bytes = fs::read(
        without_prerequisites
            .retained_directory
            .join("staging-report.json"),
    )
    .expect("immutable staging report");
    fs::remove_dir_all(&source).expect("remove source");
    check_installation_command(
        &runner,
        &sets,
        &staged,
        &without_prerequisites,
        &staging_bytes,
    );
    let listed = runner
        .command()
        .arg("retained-list")
        .arg("--retained-root")
        .arg(&sets)
        .output()
        .expect("list command");
    success(&listed);
    let text = String::from_utf8_lossy(&listed.stdout);
    assert!(text.contains("status=published-staged"));
    assert!(text.contains("proves no fresh payload"));
    assert!(text.contains("RUN-REPORT exit=0"));
    let verified = runner
        .command()
        .arg("retained-verify")
        .arg("--retained-root")
        .arg(&sets)
        .arg("--set")
        .arg(&staged.set_identity)
        .output()
        .expect("verify command");
    success(&verified);
    let text = String::from_utf8_lossy(&verified.stdout);
    assert!(text.contains("byte_verification=verified"));
    assert!(text.contains("runtime_prerequisites=unverified"));
    assert!(text.contains("RUN-REPORT exit=0"));

    check_damaged_retained_candidate(
        &runner,
        &sets,
        &staged.set_identity,
        &staged.retained_directory,
    );
}

/// # Panics
/// Panics only if the disposable reviewed fixture cannot stage a second descriptor.
fn stage_without_prerequisites(
    fixture: &tempfile::TempDir,
    reviewed: &Path,
    source: &Path,
    sets: &Path,
) -> superloop_install::retirement::RetainedSetReport {
    stage_retained_set(&RetainedSetArgs {
        inventory: reviewed,
        stage: source,
        retained_root: sets,
        report: &fixture.path().join("empty-report.json"),
        build_identity: "fixture-build-empty",
        invocations: &[RetainedInvocation {
            program: PathBuf::from("bin/hook"),
            arguments: vec!["--fixture".into()],
        }],
        store_format: "serial_v1",
        protocol: "fixture-v1",
        runtime_prerequisites: &[],
        lock_timeout: Duration::from_secs(1),
    })
    .expect("stage set with no declared prerequisites")
}

/// # Panics
/// Panics only if the disposable command fixture does not produce its expected report.
fn check_installation_command(
    runner: &Fixture,
    sets: &Path,
    staged: &superloop_install::retirement::RetainedSetReport,
    without_prerequisites: &superloop_install::retirement::RetainedSetReport,
    staging_bytes: &[u8],
) {
    let installed = runner
        .command()
        .arg("retained-install-verify")
        .arg("--retained-root")
        .arg(sets)
        .arg("--set")
        .arg(&without_prerequisites.set_identity)
        .arg("--inventory-sha256")
        .arg(&without_prerequisites.inventory_sha256)
        .output()
        .expect("installation verification command");
    success(&installed);
    let text = String::from_utf8_lossy(&installed.stdout);
    assert!(text.contains("\"outcome\":\"verified\""));
    assert!(text.contains("\"declared_prerequisite_count\":0"));
    assert!(text.contains("\"prerequisite_verification\":\"verified\""));
    assert!(text.contains("RUN-REPORT exit=0"));
    assert_eq!(
        fs::read(
            without_prerequisites
                .retained_directory
                .join("staging-report.json")
        )
        .expect("staging report after verification"),
        staging_bytes
    );
    let child = runner
        .command()
        .arg("retained-install-verify")
        .arg("--retained-root")
        .arg(sets)
        .arg("--set")
        .arg(&staged.set_identity)
        .arg("--inventory-sha256")
        .arg(&staged.inventory_sha256)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("unsupported production check");
    let child_id = child.id();
    let unsupported = child.wait_with_output().expect("unsupported result");
    assert!(!unsupported.status.success());
    let text = String::from_utf8_lossy(&unsupported.stdout);
    assert!(text.contains("\"status\":\"unsupported\""));
    assert!(text.contains("\"outcome\":\"failed\""));
    assert!(text.contains("RUN-REPORT exit=1"));
    let report: Value = serde_json::from_str(text.lines().next().expect("JSON report line"))
        .expect("structured installation report");
    assert_eq!(
        report["prerequisite_results"][0]["context"]["effective_user_id"],
        nix::unistd::Uid::effective().as_raw()
    );
    assert_eq!(
        report["prerequisite_results"][0]["context"]["process_id"].as_u64(),
        Some(u64::from(child_id))
    );
    let wrong_reference = runner
        .command()
        .arg("retained-install-verify")
        .arg("--retained-root")
        .arg(sets)
        .arg("--set")
        .arg(&staged.set_identity)
        .arg("--inventory-sha256")
        .arg("f".repeat(64))
        .output()
        .expect("wrong expected digest");
    assert_eq!(wrong_reference.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&wrong_reference.stdout).contains("\"failed_phase\":\"reference\"")
    );
    let malformed = runner
        .command()
        .arg("retained-install-verify")
        .arg("--retained-root")
        .arg(sets)
        .arg("--set")
        .arg(&staged.set_identity)
        .output()
        .expect("missing digest flag");
    assert_eq!(malformed.status.code(), Some(2));
}

/// # Panics
/// Panics only if the disposable wrapper cannot be damaged or its refusal is incomplete.
fn check_damaged_retained_candidate(runner: &Fixture, sets: &Path, identity: &str, wrapper: &Path) {
    fs::write(wrapper.join("set.json"), b"broken").expect("damage descriptor");
    let damaged_list = runner
        .command()
        .arg("retained-list")
        .arg("--retained-root")
        .arg(sets)
        .output()
        .expect("list damaged candidate");
    success(&damaged_list);
    let text = String::from_utf8_lossy(&damaged_list.stdout);
    assert!(text.contains("status=damaged failed_check="));
    assert!(text.contains(&format!("candidate name=\"{identity}\" status=damaged")));
    assert!(text.contains("read retained set descriptor"));
    assert!(text.contains("retained-list published=1 incomplete=0 damaged=1"));
    assert!(text.contains("RUN-REPORT exit=0"));

    let damaged_verify = runner
        .command()
        .arg("retained-verify")
        .arg("--retained-root")
        .arg(sets)
        .arg("--set")
        .arg(identity)
        .output()
        .expect("verify damaged candidate");
    assert!(!damaged_verify.status.success());
    let text = String::from_utf8_lossy(&damaged_verify.stdout);
    assert!(text.contains("retained_verify_refused"));
    assert!(text.contains(&wrapper.display().to_string()));
    assert!(text.contains("failed check: read retained set descriptor"));
    assert!(text.contains("ask the deployment owner to inspect it under maintenance"));
    assert!(text.contains("RUN-REPORT exit=1"));
}

/// # Panics
/// Panics only if the disposable fixture cannot be prepared or the refusal is incomplete.
/// ´test:integration:retained-verify-names-present-unusable-wrapper´
#[test]
fn retained_verify_names_present_unusable_wrapper() {
    let fixture = Fixture::new();
    let sets = fixture.path("sets");
    fs::create_dir(&sets).expect("retained root");
    fs::set_permissions(&sets, fs::Permissions::from_mode(0o700)).expect("private retained root");
    let set = "a".repeat(64);
    let wrapper = sets.join(&set);
    for kind in ["regular file", "symlink", "unsafe directory"] {
        if kind == "regular file" {
            fs::write(&wrapper, b"not a wrapper").expect("regular candidate");
        } else if kind == "symlink" {
            symlink(fixture.path("old"), &wrapper).expect("linked candidate");
        } else {
            fs::create_dir(&wrapper).expect("directory candidate");
            fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o775))
                .expect("unsafe directory mode");
        }
        let output = fixture
            .command()
            .arg("retained-verify")
            .arg("--retained-root")
            .arg(&sets)
            .arg("--set")
            .arg(&set)
            .output()
            .expect("verify unusable candidate");
        assert!(!output.status.success(), "{kind}");
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(
            text.contains(&wrapper.display().to_string()),
            "{kind}: {text}"
        );
        assert!(
            text.contains(if kind == "unsafe directory" {
                "failed check: directory must be caller-owned"
            } else {
                "failed check: open retained directory"
            }),
            "{kind}: {text}"
        );
        assert!(
            text.contains("ask the deployment owner to inspect it under maintenance"),
            "{kind}: {text}"
        );
        assert!(text.contains("RUN-REPORT exit=1"), "{kind}: {text}");
        if kind == "unsafe directory" {
            fs::remove_dir(&wrapper).expect("remove unsafe candidate");
        } else {
            fs::remove_file(&wrapper).expect("remove unusable candidate");
        }
    }
}

/// # Panics
/// Panics only if the disposable fixture cannot be prepared or establishment differs from its report.
/// ´test:integration:selection-root-establish-uses-entry-home-and-reports-custody´
#[test]
fn selection_root_establish_uses_entry_home_and_reports_custody() {
    let fixture = Fixture::new();
    let home = fixture.path("owner-home");
    fs::create_dir(&home).expect("owner home");
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).expect("private home");
    let target = home.join(".config/loops/program-selections.d");
    let validated = loop_home::app::caller_home(Some(home.as_os_str())).expect("entry HOME");
    assert_eq!(validated, home);
    assert_eq!(
        loop_home::program_selection::selection_root_path(&validated),
        target
    );

    let first = fixture
        .command()
        .arg("selection-root-establish")
        .env("HOME", &home)
        .output()
        .expect("establish command");
    success(&first);
    let text = String::from_utf8_lossy(&first.stdout);
    let printed_path = serde_json::to_string(&target).expect("report path encoding");
    assert!(
        text.contains(&format!("path={printed_path}")),
        "stdout={text}"
    );
    assert!(
        text.contains(&format!("owner={}", nix::unistd::Uid::effective().as_raw())),
        "stdout={text}"
    );
    assert!(text.contains("mode=0755 outcome=created"), "stdout={text}");
    assert!(text.contains(
        "no store selection, lock file or participant registration was created or changed"
    ));
    let before = fs::metadata(&target).expect("selection directory");
    for path in [home.join(".config"), home.join(".config/loops")] {
        assert_eq!(
            fs::metadata(path).expect("private ancestor").mode() & 0o777,
            0o700
        );
    }
    let second = fixture
        .command()
        .arg("selection-root-establish")
        .env("HOME", &home)
        .output()
        .expect("repeat command");
    success(&second);
    let text = String::from_utf8_lossy(&second.stdout);
    assert!(
        text.contains("mode=0755 outcome=already-valid"),
        "stdout={text}"
    );
    let after = fs::metadata(&target).expect("same directory");
    assert_eq!(
        (before.dev(), before.ino(), before.mode()),
        (after.dev(), after.ino(), after.mode())
    );

    fs::set_permissions(&target, fs::Permissions::from_mode(0o700)).expect("unsafe mode");
    let unsafe_root = fixture
        .command()
        .arg("selection-root-establish")
        .env("HOME", &home)
        .output()
        .expect("unsafe command");
    assert!(!unsafe_root.status.success());
    let text = String::from_utf8_lossy(&unsafe_root.stdout);
    assert!(
        text.contains("must be owner-owned at mode 0755"),
        "stdout={text}"
    );
    assert!(
        text.contains("deployment owner to examine and correct custody"),
        "stdout={text}"
    );
    assert!(text.contains("RUN-REPORT exit=1"), "stdout={text}");
    assert_eq!(
        fs::metadata(&target).expect("unchanged root").mode() & 0o777,
        0o700
    );

    let override_attempt = fixture
        .command()
        .args(["selection-root-establish", "--root", "/tmp/elsewhere"])
        .env("HOME", &home)
        .output()
        .expect("override command");
    assert_eq!(override_attempt.status.code(), Some(2));
}

/// # Panics
/// Panics only if an invalid fixture HOME is accepted or its refusal is incomplete.
/// ´test:integration:selection-root-establish-shares-entry-home-refusals´
#[test]
fn selection_root_establish_shares_entry_home_refusals() {
    let fixture = Fixture::new();
    for home in [
        None,
        Some(std::ffi::OsString::from("")),
        Some(std::ffi::OsString::from_vec(vec![0xff])),
    ] {
        assert!(loop_home::app::caller_home(home.as_deref()).is_err());
        let mut command = fixture.command();
        command.arg("selection-root-establish");
        if let Some(value) = &home {
            command.env("HOME", value);
        } else {
            command.env_remove("HOME");
        }
        let output = command.output().expect("invalid HOME command");
        assert!(!output.status.success());
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(
            text.contains("HOME must be a nonempty UTF-8 path"),
            "stdout={text}"
        );
        assert!(
            text.contains("correct HOME before trying again"),
            "stdout={text}"
        );
        assert!(!text.contains("correct custody"), "stdout={text}");
        assert!(text.contains("RUN-REPORT exit=1"), "stdout={text}");
    }

    let relative = std::ffi::OsString::from("relative-home");
    assert!(loop_home::app::caller_home(Some(&relative)).is_ok());
    let output = fixture
        .command()
        .arg("selection-root-establish")
        .env("HOME", &relative)
        .output()
        .expect("relative HOME command");
    assert!(!output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        text.contains("path must be absolute and normalized"),
        "stdout={text}"
    );
    assert!(
        text.contains("correct HOME before trying again"),
        "stdout={text}"
    );
    assert!(!text.contains("correct custody"), "stdout={text}");
    assert!(text.contains("RUN-REPORT exit=1"), "stdout={text}");

    let absent_home = fixture.path("absent-home");
    let output = fixture
        .command()
        .arg("selection-root-establish")
        .env("HOME", &absent_home)
        .output()
        .expect("absent HOME command");
    assert!(!output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(
        text.contains("owner home ancestor is absent"),
        "stdout={text}"
    );
    assert!(
        text.contains("correct HOME before trying again"),
        "stdout={text}"
    );
    assert!(!text.contains("correct custody"), "stdout={text}");
    assert!(!absent_home.exists());
}

/// ´test:integration:retained-verify-names-invalid-and-absent-set-references´
#[test]
fn retained_verify_names_invalid_and_absent_set_references() {
    let fixture = Fixture::new();
    let sets = fixture.path("sets");
    fs::create_dir(&sets).expect("retained root");
    fs::set_permissions(&sets, fs::Permissions::from_mode(0o700)).expect("private retained root");
    for (set, cause) in [
        ("not-a-set".to_string(), "not a full lowercase identity"),
        ("f".repeat(64), "absent from the retained root"),
    ] {
        let output = fixture
            .command()
            .arg("retained-verify")
            .arg("--retained-root")
            .arg(&sets)
            .arg("--set")
            .arg(set)
            .output()
            .expect("verify invalid reference");
        assert!(!output.status.success());
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(text.contains(cause), "stdout={text}");
        assert!(text.contains("run retained-list"), "stdout={text}");
        assert!(
            !text.contains("restore it from reviewed evidence"),
            "stdout={text}"
        );
        assert!(text.contains("RUN-REPORT exit=1"), "stdout={text}");
    }
}

/// ´test:integration:staged-retirement-preserves-identity-and-second-invocation-changes-nothing´
#[test]
fn staged_retirement_preserves_identity_and_second_invocation_changes_nothing() {
    let fixture = Fixture::new();
    let old = fs::metadata(fixture.path("live/opt/tools/bin/retired")).expect("old identity");
    success(&fixture.retire(&[]));
    assert!(!fixture.path("live/opt/tools/bin/retired").exists());
    assert_eq!(
        fs::read(fixture.path("live/opt/tools/bin/keep")).expect("retained"),
        b"retained"
    );
    let report = fixture.report();
    assert_eq!(report["changes"].as_array().expect("changes").len(), 2);
    assert_eq!(report["planned"].as_array().expect("plan").len(), 2);
    let recovered = Path::new(
        report["changes"][0]["recovery"]
            .as_str()
            .expect("recovery name"),
    );
    assert_eq!(
        fs::metadata(recovered).expect("recovered identity").ino(),
        old.ino()
    );
    assert_eq!(
        fs::metadata(fixture.path("recovery"))
            .expect("recovery mode")
            .mode()
            & 0o777,
        0o700
    );
    let second = fixture.retire(&[]);
    success(&second);
    assert!(String::from_utf8_lossy(&second.stdout).contains("destinations=0"));
    assert_eq!(fixture.report()["changes"], serde_json::json!([]));
    assert_eq!(
        fixture.report()["already_retired"]
            .as_array()
            .expect("prior retirements")
            .len(),
        2
    );
    assert!(
        fixture.report()["already_retired"]
            .as_array()
            .expect("changes")
            .iter()
            .all(|row| row["outcome"] == "already-retired")
    );
}

/// ´test:integration:changed-bytes-refuse-before-any-retirement´
#[test]
fn changed_bytes_refuse_before_any_retirement() {
    let fixture = Fixture::new();
    fixture.write("live/opt/tools/bin/retired.provenance", b"unreviewed");
    let output = fixture.retire(&[]);
    assert!(!output.status.success());
    assert!(fixture.path("live/opt/tools/bin/retired").exists());
    assert!(
        fixture.report()["conflict"]
            .as_str()
            .expect("conflict")
            .contains("digest")
    );
}

/// ´test:integration:links-are-refused-and-new-release-destinations-cannot-be-selected´
#[test]
fn links_are_refused_and_new_release_destinations_cannot_be_selected() {
    for hard in [false, true] {
        let fixture = Fixture::new();
        let target = fixture.path("live/opt/tools/bin/retired");
        if hard {
            fs::hard_link(&target, fixture.path("alias")).expect("hard link");
        } else {
            fs::remove_file(&target).expect("remove target");
            symlink(fixture.path("old/opt/tools/bin/retired"), &target).expect("symlink");
        }
        assert!(!fixture.retire(&[]).status.success());
        assert!(target.symlink_metadata().is_ok());
    }
    let fixture = Fixture::new();
    assert!(!fixture.retire(&["bin/keep"]).status.success());
    assert!(fixture.path("live/opt/tools/bin/keep").exists());
}

/// ´test:integration:recovery-collision-and-unexplained-absence-refuse´
#[test]
fn recovery_collision_and_unexplained_absence_refuse() {
    let fixture = Fixture::new();
    success(&fixture.retire(&["bin/retired"]));
    fixture.write("live/opt/tools/bin/retired", b"old executable");
    assert!(!fixture.retire(&["bin/retired"]).status.success());
    assert!(
        fixture.report()["conflict"]
            .as_str()
            .expect("collision")
            .contains("already exists")
    );
    fs::remove_file(fixture.path("live/opt/tools/bin/retired.provenance"))
        .expect("remove unexplained");
    assert!(!fixture.retire(&["bin/retired.provenance"]).status.success());
    assert!(
        fixture.report()["conflict"]
            .as_str()
            .expect("absence")
            .contains("both absent")
    );
}

/// ´test:integration:inventory-identity-and-relative-destinations-are-checked´
#[test]
fn inventory_identity_and_relative_destinations_are_checked() {
    let fixture = Fixture::new();
    for destination in ["../escape", "/absolute", "bin/unknown"] {
        assert!(!fixture.retire(&[destination]).status.success());
    }
    let path = fixture.path("new.json");
    let mut value: Value =
        serde_json::from_slice(&fs::read(&path).expect("inventory")).expect("JSON");
    value["repository"] = "other".into();
    fs::write(path, serde_json::to_vec(&value).expect("JSON")).expect("changed identity");
    assert!(!fixture.retire(&[]).status.success());
    assert!(fixture.path("live/opt/tools/bin/retired").exists());
}

/// # Panics
/// Panics only if fixture setup or the asserted two-deploy contract fails.
///
/// ´test:integration:first-staged-install-inventory-governs-the-following-retirement´
#[test]
fn first_staged_install_inventory_governs_the_following_retirement() {
    let fixture = Fixture {
        root: tempfile::tempdir().expect("two-deploy fixture"),
    };
    fs::set_permissions(fixture.root.path(), fs::Permissions::from_mode(0o700))
        .expect("private root");
    for stage in ["old", "new", "live"] {
        for suffix in ["", "/opt", "/opt/tools", "/opt/tools/bin"] {
            let directory = fixture.path(&format!("{stage}{suffix}"));
            fs::create_dir_all(&directory).expect("stage directory");
            fs::set_permissions(directory, fs::Permissions::from_mode(0o700))
                .expect("private staging ancestors");
        }
    }
    fixture.write("keep", b"first retained payload");
    fixture.write("retired", b"first retired payload");
    let first_map = r#"root = "/opt/tools"
[[targets]]
kind = "copy"
source = "keep"
destination = "bin/keep"
mode = "0600"
[[targets]]
kind = "copy"
source = "retired"
destination = "bin/retired"
mode = "0600"
"#;
    let second_map = first_map
        .split("[[targets]]")
        .take(2)
        .collect::<Vec<_>>()
        .join("[[targets]]");
    fixture.write("first.toml", first_map.as_bytes());
    fixture.write("second.toml", second_map.as_bytes());
    let install = |map: &str, stage: &str| {
        let output = fixture
            .command()
            .arg("--map")
            .arg(fixture.path(map))
            .arg("--destdir")
            .arg(fixture.path(stage))
            .output()
            .expect("staged installer");
        success(&output);
        fixture.write(&format!("{stage}-{map}.report"), &output.stdout);
    };
    install("first.toml", "old");
    install("first.toml", "live");
    fixture.inventory("old", &"a".repeat(40));
    let retained_inventory = fs::read(fixture.path("old.json")).expect("bootstrap inventory");
    fixture.write("keep", b"second retained payload");
    install("second.toml", "new");
    install("second.toml", "live");
    fixture.inventory("new", &"b".repeat(40));
    success(&fixture.retire(&[]));
    assert!(!fixture.path("live/opt/tools/bin/retired").exists());
    assert_eq!(
        fs::read(fixture.path("live/opt/tools/bin/keep")).expect("successor"),
        b"second retained payload"
    );
    let report = fixture.report();
    let changes = report["changes"].as_array().expect("changes");
    assert_eq!(changes.len(), 1);
    assert_eq!(
        fs::read(changes[0]["recovery"].as_str().expect("recovery path")).expect("archive"),
        b"first retired payload"
    );
    assert_eq!(
        fs::read(fixture.path("old.json")).expect("unchanged inventory"),
        retained_inventory
    );
    success(&fixture.retire(&[]));
    assert_eq!(fixture.report()["changes"], serde_json::json!([]));
}
