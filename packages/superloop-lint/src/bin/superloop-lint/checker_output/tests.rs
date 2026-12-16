//! # Test index
//!
//! | Test | Area | Claim |
//! |------|------|-------|
//! | [`touch_stamp_creates_empty_and_redates_an_empty_stamp`] | checkeroutput | — |
//! | [`touch_stamp_refuses_a_nonempty_stamp_without_destroying_it`] | checkeroutput | — |
//! | [`build_mode_writes_report_then_touches_stamp`] | checkeroutput | — |
//! | [`build_mode_leaves_an_unchanged_report_untouched_on_rerun`] | checkeroutput | — |
//! | [`build_mode_publishes_a_publicly_readable_report`] | checkeroutput | — |
//! | [`a_half_specified_output_mode_is_invalid`] | checkeroutput | — |
//! | [`a_failed_report_write_leaves_the_stamp_untouched`] | checkeroutput | — |
//! | [`build_mode_rejects_aliased_report_and_stamp`] | checkeroutput | — |
//! | [`an_absent_report_is_published_publicly_readable`] | checkeroutput | — |
//! | [`a_current_report_with_a_correct_mode_is_untouched`] | checkeroutput | — |
//! | [`a_stale_report_is_rewritten`] | checkeroutput | — |
//! | [`an_owner_only_current_report_is_mode_repaired_without_rewriting`] | checkeroutput | — |
//! | [`missing_working_directory_is_an_io_error`] | checkeroutput | — |

/// ´claim:checkeroutput:touch-stamp-creates-empty-and-redates-an-empty-stamp´
/// ´test:unit:touch-stamp-creates-empty-and-redates-an-empty-stamp´
#[test]
fn touch_stamp_creates_empty_and_redates_an_empty_stamp() {
    let dir = tempfile::tempdir().expect("tempdir");
    let stamp = dir.path().join("suite.ok");

    super::touch_stamp(&stamp).expect("first touch creates");
    let created = std::fs::metadata(&stamp).expect("stamp exists");
    assert_eq!(created.len(), 0, "a stamp is empty by contract");

    let before = created.modified().expect("mtime");
    std::thread::sleep(std::time::Duration::from_millis(20));

    super::touch_stamp(&stamp).expect("second touch re-dates an empty stamp");
    let metadata = std::fs::metadata(&stamp).expect("metadata");
    assert_eq!(metadata.len(), 0);
    assert!(metadata.modified().expect("mtime") > before);
}

/// ´claim:checkeroutput:touch-stamp-refuses-a-nonempty-stamp-without-destroying-it´
/// ´test:unit:touch-stamp-refuses-a-nonempty-stamp-without-destroying-it´
#[test]
fn touch_stamp_refuses_a_nonempty_stamp_without_destroying_it() {
    // F3-010: bytes in a stamp mean something other than a first-party
    // command wrote it. The touch refuses (no fresh success fact, the
    // target stays dirty) and preserves the foreign bytes for
    // inspection rather than truncating them.
    let dir = tempfile::tempdir().expect("tempdir");
    let stamp = dir.path().join("suite.ok");
    std::fs::write(&stamp, b"foreign").expect("seed stamp");
    let before = std::fs::metadata(&stamp)
        .expect("metadata")
        .modified()
        .expect("mtime");

    let error = super::touch_stamp(&stamp).expect_err("a nonempty stamp is refused");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert!(error.to_string().contains("empty by contract"), "{error}");
    assert_eq!(std::fs::read(&stamp).expect("read"), b"foreign");
    assert_eq!(
        std::fs::metadata(&stamp)
            .expect("metadata")
            .modified()
            .expect("mtime"),
        before,
    );
}

/// ´claim:checkeroutput:build-mode-writes-report-then-touches-stamp´
/// ´test:unit:build-mode-writes-report-then-touches-stamp´
#[test]
fn build_mode_writes_report_then_touches_stamp() {
    let dir = tempfile::tempdir().expect("tempdir");
    let report = dir.path().join("out/report.json");
    let stamp = dir.path().join("suite.ok");
    let output = super::CheckOutputArgs {
        report: Some(report.clone()),
        stamp: Some(stamp.clone()),
    };

    super::finish_check_command("demo", &output, &serde_json::json!({"valid": true}))
        .expect("build-mode publish");

    assert_eq!(
        std::fs::read(&report).expect("report exists"),
        b"{\"valid\":true}\n",
    );
    assert!(stamp.exists(), "the success stamp is touched");
}

/// ´claim:checkeroutput:build-mode-leaves-an-unchanged-report-untouched-on-rerun´
/// ´test:unit:build-mode-leaves-an-unchanged-report-untouched-on-rerun´
#[test]
fn build_mode_leaves_an_unchanged_report_untouched_on_rerun() {
    let dir = tempfile::tempdir().expect("tempdir");
    let report = dir.path().join("report.json");
    let output = super::CheckOutputArgs {
        report: Some(report.clone()),
        stamp: Some(dir.path().join("suite.ok")),
    };
    let value = serde_json::json!({"valid": true});

    super::finish_check_command("demo", &output, &value).expect("first publish");

    let old = std::time::SystemTime::UNIX_EPOCH;
    std::fs::File::options()
        .write(true)
        .open(&report)
        .expect("open report")
        .set_times(std::fs::FileTimes::new().set_modified(old))
        .expect("pin mtime");

    super::finish_check_command("demo", &output, &value).expect("second publish");

    let mtime = std::fs::metadata(&report)
        .expect("metadata")
        .modified()
        .expect("mtime");
    assert_eq!(mtime, old, "an unchanged report must not be rewritten");
}

// SR3-04: the staged report is owner-only until publication sets the
// intended mode, so a check report must arrive publicly readable and
// stay that way across an unchanged rerun.
/// ´claim:checkeroutput:build-mode-publishes-a-publicly-readable-report´
/// ´test:unit:build-mode-publishes-a-publicly-readable-report´
#[cfg(unix)]
#[test]
fn build_mode_publishes_a_publicly_readable_report() {
    use std::os::unix::fs::PermissionsExt as _;

    let dir = tempfile::tempdir().expect("tempdir");
    let report = dir.path().join("report.json");
    let output = super::CheckOutputArgs {
        report: Some(report.clone()),
        stamp: Some(dir.path().join("suite.ok")),
    };
    let mode = |path: &std::path::Path| {
        std::fs::metadata(path)
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777
    };

    super::finish_check_command("demo", &output, &serde_json::json!({"valid": true}))
        .expect("absent destination");
    assert_eq!(mode(&report), 0o644, "a new report must be public");

    super::finish_check_command("demo", &output, &serde_json::json!({"valid": false}))
        .expect("changed destination");
    assert_eq!(mode(&report), 0o644, "a rewritten report stays public");

    super::finish_check_command("demo", &output, &serde_json::json!({"valid": false}))
        .expect("unchanged destination");
    assert_eq!(mode(&report), 0o644, "an unchanged report stays public");
}

/// ´claim:checkeroutput:a-half-specified-output-mode-is-invalid´
/// ´test:unit:a-half-specified-output-mode-is-invalid´
#[test]
fn a_half_specified_output_mode_is_invalid() {
    let dir = tempfile::tempdir().expect("tempdir");
    let output = super::CheckOutputArgs {
        report: Some(dir.path().join("report.json")),
        stamp: None,
    };
    assert!(matches!(
        super::finish_check_command("demo", &output, &serde_json::json!({})),
        Err(super::CheckResultError::InvalidMode),
    ));
}

/// ´claim:checkeroutput:a-failed-report-write-leaves-the-stamp-untouched´
/// ´test:unit:a-failed-report-write-leaves-the-stamp-untouched´
#[test]
fn a_failed_report_write_leaves_the_stamp_untouched() {
    // Point the report at a path whose parent is a regular file, so
    // directory creation fails and the report is never published. The
    // stamp must not appear: it is the success fact.
    let dir = tempfile::tempdir().expect("tempdir");
    let blocker = dir.path().join("blocker");
    std::fs::write(&blocker, b"not a directory").expect("seed blocker");
    let report = blocker.join("nested/report.json");
    let stamp = dir.path().join("suite.ok");
    let output = super::CheckOutputArgs {
        report: Some(report),
        stamp: Some(stamp.clone()),
    };

    assert!(matches!(
        super::finish_check_command("demo", &output, &serde_json::json!({})),
        Err(super::CheckResultError::Io(_)),
    ));
    assert!(
        !stamp.exists(),
        "a failed report write leaves no success stamp"
    );
}

/// ´claim:checkeroutput:build-mode-rejects-aliased-report-and-stamp´
/// ´test:unit:build-mode-rejects-aliased-report-and-stamp´
#[test]
fn build_mode_rejects_aliased_report_and_stamp() {
    let dir = tempfile::tempdir().expect("tempdir");
    let shared = dir.path().join("shared");
    let output = super::CheckOutputArgs {
        report: Some(shared.clone()),
        stamp: Some(dir.path().join("sub/../shared")),
    };
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");

    let error = super::finish_check_command("demo", &output, &serde_json::json!({"valid": true}))
        .expect_err("aliased report/stamp");

    // The failure precedes publication: no report bytes, no stamp.
    assert!(matches!(error, super::CheckResultError::AliasedOutputs(_)));
    assert!(
        !shared.exists(),
        "nothing may be published on alias failure"
    );
}

// --- R2-N04: the JSON checker report shares the freshness rule ---

#[cfg(unix)]
mod report {
    use std::os::unix::fs::PermissionsExt as _;

    fn mode_of(path: &std::path::Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }
    use super::super::write_json_report_if_changed;

    fn value() -> serde_json::Value {
        serde_json::json!({"ok": true})
    }

    /// ´claim:checkeroutput:an-absent-report-is-published-publicly-readable´
    /// ´test:unit:an-absent-report-is-published-publicly-readable´
    #[test]
    fn an_absent_report_is_published_publicly_readable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.json");

        let change = write_json_report_if_changed(&path, &value()).unwrap();

        assert!(change.bytes_changed);
        assert!(!change.mode_changed);
        assert_eq!(mode_of(&path), 0o644);
    }

    /// ´claim:checkeroutput:a-current-report-with-a-correct-mode-is-untouched´
    /// ´test:unit:a-current-report-with-a-correct-mode-is-untouched´
    #[test]
    fn a_current_report_with_a_correct_mode_is_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.json");
        write_json_report_if_changed(&path, &value()).unwrap();
        let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();

        let change = write_json_report_if_changed(&path, &value()).unwrap();

        assert!(change.unchanged());
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), mtime);
    }

    /// ´claim:checkeroutput:a-stale-report-is-rewritten´
    /// ´test:unit:a-stale-report-is-rewritten´
    #[test]
    fn a_stale_report_is_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.json");
        std::fs::write(&path, b"{\"ok\":false}\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

        let change = write_json_report_if_changed(&path, &value()).unwrap();

        assert!(change.bytes_changed);
        assert!(!change.mode_changed);
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"ok\":true}\n");
    }

    /// ´claim:checkeroutput:an-owner-only-current-report-is-mode-repaired-without-rewriting´
    /// ´test:unit:an-owner-only-current-report-is-mode-repaired-without-rewriting´
    #[test]
    fn an_owner_only_current_report_is_mode_repaired_without_rewriting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.json");
        write_json_report_if_changed(&path, &value()).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();

        let change = write_json_report_if_changed(&path, &value()).unwrap();

        assert!(!change.bytes_changed);
        assert!(change.mode_changed);
        assert_eq!(mode_of(&path), 0o644);
        assert_eq!(std::fs::read(&path).unwrap(), b"{\"ok\":true}\n");
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            mtime,
            "a mode-only report repair must not rewrite the report"
        );

        let again = write_json_report_if_changed(&path, &value()).unwrap();
        assert!(again.unchanged(), "the run after a repair is a no-op");
    }
}
/// ´claim:checkeroutput:missing-working-directory-is-an-io-error´
/// ´test:unit:missing-working-directory-is-an-io-error´
#[cfg(unix)]
#[test]
fn missing_working_directory_is_an_io_error() {
    const MARKER: &str = "SUPERLOOP_TEST_MISSING_CWD";
    if std::env::var_os(MARKER).is_some() {
        let error = super::validate_outputs(
            std::path::Path::new("report"),
            std::path::Path::new("stamp"),
        )
        .expect_err("removed working directory");
        assert!(matches!(error, super::CheckResultError::Io(_)));
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let removed = dir.path().join("removed");
    std::fs::create_dir(&removed).expect("working directory");
    let output = std::process::Command::new("sh")
        .arg("-c")
        .arg("cd \"$1\" && rmdir \"$1\" && exec \"$2\" --exact checker_output::tests::missing_working_directory_is_an_io_error --nocapture")
        .arg("sh")
        .arg(&removed)
        .arg(std::env::current_exe().expect("test executable"))
        .env(MARKER, "1")
        .output()
        .expect("child test");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("running 1 test"));
}
