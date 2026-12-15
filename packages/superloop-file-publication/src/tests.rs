/// ´test:unit:identical-output-paths-are-aliased´
#[test]
fn identical_output_paths_are_aliased() {
    let dir = tempfile::tempdir().expect("tempdir");
    let out = dir.path().join("out");

    let error = crate::ensure_distinct_outputs(&[("first", &out), ("second", &out)])
        .expect_err("identical destinations");
    let crate::OutputValidationError::AliasedOutputs(error) = error else {
        panic!("expected alias");
    };
    assert_eq!(error.first, "first");
    assert_eq!(error.second, "second");
}

/// ´test:unit:lexical-alias-spellings-are-aliased´
#[test]
fn lexical_alias_spellings_are_aliased() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(dir.path().join("sub")).expect("mkdir");
    let plain = dir.path().join("out");
    let dotted = dir.path().join("sub/../out");

    let error = crate::ensure_distinct_outputs(&[("first", &plain), ("second", &dotted)])
        .expect_err("lexical alias");
    let crate::OutputValidationError::AliasedOutputs(error) = error else {
        panic!("expected alias");
    };
    assert_eq!(
        (error.first.as_str(), error.second.as_str()),
        ("first", "second")
    );
}

/// ´test:unit:relative-and-absolute-spellings-of-one-destination-are-aliased´
#[test]
fn relative_and_absolute_spellings_of_one_destination_are_aliased() {
    // A relative role path resolves against the process working
    // directory, its documented base, so the two spellings collide.
    let cwd = std::env::current_dir().expect("working directory");
    let relative = std::path::Path::new("./out");

    crate::ensure_distinct_outputs(&[("first", relative), ("second", &cwd.join("out"))])
        .expect_err("one destination named two ways");
}

// ADR-017: role uniqueness is lexical. Host-level aliasing is not
// detected, because detecting some aliases while a host may replace or
// remount a path at any moment establishes no boundary. These two
// cases record that as the decided behaviour rather than an oversight.

/// ´test:unit:hard-linked-destinations-are-not-treated-as-one-role´
#[cfg(unix)]
#[test]
fn hard_linked_destinations_are_not_treated_as_one_role() {
    let dir = tempfile::tempdir().expect("tempdir");
    let first = dir.path().join("first-name");
    std::fs::write(&first, b"content").expect("write");
    let second = dir.path().join("second-name");
    std::fs::hard_link(&first, &second).expect("hard link");

    // A hard link is not semantic identity; callers must not alias
    // distinct roles this way.
    crate::ensure_distinct_outputs(&[("first", &first), ("second", &second)])
        .expect("lexically distinct paths pass; the caller owns hard-link aliasing");
}

/// ´test:unit:symlinked-parent-directories-are-not-resolved´
#[cfg(unix)]
#[test]
fn symlinked_parent_directories_are_not_resolved() {
    let dir = tempfile::tempdir().expect("tempdir");
    let real = dir.path().join("real");
    std::fs::create_dir(&real).expect("mkdir");
    let linked = dir.path().join("linked");
    std::os::unix::fs::symlink(&real, &linked).expect("symlink");

    crate::ensure_distinct_outputs(&[
        ("first", &real.join("out")),
        ("second", &linked.join("out")),
    ])
    .expect("no symlink resolution; the host owns what these paths resolve to");
}

/// ´test:unit:distinct-destinations-validate´
#[test]
fn distinct_destinations_validate() {
    let dir = tempfile::tempdir().expect("tempdir");

    crate::ensure_distinct_outputs(&[
        ("first", &dir.path().join("one")),
        ("second", &dir.path().join("two")),
    ])
    .expect("distinct destinations are valid");
}

// --- T3: batch-staged publication ---

mod publication {
    use std::path::Path;

    use crate::{BatchPublicationError, PublicationAsset, PublicationMode};

    fn publish_batch(
        assets: &[PublicationAsset<'_>],
    ) -> Result<Vec<crate::PublicationResult>, BatchPublicationError> {
        crate::publish_batch(assets, PublicationMode::Public)
    }

    fn asset<'a>(role: &'a str, path: &'a Path, bytes: &'a [u8]) -> PublicationAsset<'a> {
        PublicationAsset { role, path, bytes }
    }

    /// Write a destination already carrying the public publication
    /// mode, so a byte-equality test is not perturbed by the umask
    /// (freshness is bytes and mode together).
    fn write_public(path: &Path, bytes: &[u8]) {
        std::fs::write(path, bytes).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
    }

    fn staged_leftovers(directory: &Path) -> Vec<String> {
        std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".publication-staged-"))
            .collect()
    }

    /// ´test:unit:single-file-publication-covers-absent-current-stale-and-mode-only´
    #[cfg(unix)]
    #[test]
    fn single_file_publication_covers_absent_current_stale_and_mode_only() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("single");
        let publish = |bytes| crate::publish_file(&path, bytes, PublicationMode::Public).unwrap();

        assert!(publish(b"one").bytes_changed);
        assert_eq!(std::fs::read(&path).unwrap(), b"one");
        assert_eq!(mode_of(&path), 0o644);
        let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();

        assert!(publish(b"one").unchanged());
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), mtime);

        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o4755)).unwrap();
        let repaired = publish(b"one");
        assert!(!repaired.bytes_changed);
        assert!(repaired.mode_changed);
        assert_eq!(mode_of(&path), 0o644);
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), mtime);

        let changed = publish(b"two");
        assert!(changed.bytes_changed);
        assert!(!changed.mode_changed);
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        assert_eq!(mode_of(&path), 0o644);
    }

    /// ´test:unit:aliased-outputs-fail-before-any-write´
    #[test]
    fn aliased_outputs_fail_before_any_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("out.txt");

        let error = publish_batch(&[asset("first", &path, b"a"), asset("second", &path, b"b")])
            .unwrap_err();

        assert!(matches!(error, BatchPublicationError::AliasedOutputs(_)));
        assert!(!path.exists());
        assert_eq!(staged_leftovers(dir.path()), [] as [std::string::String; 0]);
    }

    /// ´test:unit:unchanged-destinations-keep-bytes-and-mtimes´
    #[test]
    fn unchanged_destinations_keep_bytes_and_mtimes() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.txt");
        let second = dir.path().join("second.txt");
        write_public(&first, b"one");
        write_public(&second, b"two");
        let first_mtime = std::fs::metadata(&first).unwrap().modified().unwrap();
        let second_mtime = std::fs::metadata(&second).unwrap().modified().unwrap();

        let results = publish_batch(&[
            asset("first", &first, b"one"),
            asset("second", &second, b"two"),
        ])
        .unwrap();

        assert!(results.iter().all(|result| result.change.unchanged()));
        assert_eq!(
            std::fs::metadata(&first).unwrap().modified().unwrap(),
            first_mtime
        );
        assert_eq!(
            std::fs::metadata(&second).unwrap().modified().unwrap(),
            second_mtime
        );
    }

    /// ´test:unit:only-the-changed-member-is-rewritten´
    #[test]
    fn only_the_changed_member_is_rewritten() {
        let dir = tempfile::tempdir().unwrap();
        let current = dir.path().join("current.txt");
        let stale = dir.path().join("stale.txt");
        write_public(&current, b"kept");
        write_public(&stale, b"old");
        let kept_mtime = std::fs::metadata(&current).unwrap().modified().unwrap();

        let results = publish_batch(&[
            asset("current", &current, b"kept"),
            asset("stale", &stale, b"new"),
        ])
        .unwrap();

        assert_eq!(
            results
                .iter()
                .map(|result| result.change.bytes_changed)
                .collect::<Vec<_>>(),
            [false, true]
        );
        assert_eq!(std::fs::read(&stale).unwrap(), b"new");
        assert_eq!(
            std::fs::metadata(&current).unwrap().modified().unwrap(),
            kept_mtime
        );
    }

    /// ´test:unit:a-staging-failure-changes-no-final-destination´
    #[test]
    fn a_staging_failure_changes_no_final_destination() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.txt");
        write_public(&first, b"old");
        // The second output's parent is a regular file, so directory
        // creation (and therefore staging) must fail.
        let blocker = dir.path().join("blocker");
        std::fs::write(&blocker, b"file").unwrap();
        let second = blocker.join("second.txt");

        let error = publish_batch(&[
            asset("first", &first, b"new"),
            asset("second", &second, b"payload"),
        ])
        .unwrap_err();

        assert!(matches!(
            error,
            BatchPublicationError::Stage { ref role, .. } if role == "second"
        ));
        assert_eq!(std::fs::read(&first).unwrap(), b"old");
        assert_eq!(staged_leftovers(dir.path()), [] as [std::string::String; 0]);
    }

    /// ´test:unit:a-late-publish-failure-is-reported-and-repairable´
    #[test]
    fn a_late_publish_failure_is_reported_and_repairable() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.txt");
        // A directory occupying the second destination defeats the
        // final rename only — staging succeeds, so the first member is
        // already published: exactly the documented residual window.
        let second = dir.path().join("second.txt");
        std::fs::create_dir(&second).unwrap();

        let error = publish_batch(&[
            asset("first", &first, b"one"),
            asset("second", &second, b"two"),
        ])
        .unwrap_err();

        assert!(matches!(
            error,
            BatchPublicationError::Publish { ref role, .. } if role == "second"
        ));
        assert_eq!(std::fs::read(&first).unwrap(), b"one");

        // A subsequent successful run repairs the complete set.
        std::fs::remove_dir(&second).unwrap();
        let results = publish_batch(&[
            asset("first", &first, b"one"),
            asset("second", &second, b"two"),
        ])
        .unwrap();

        assert_eq!(
            results
                .iter()
                .map(|result| result.change.bytes_changed)
                .collect::<Vec<_>>(),
            [false, true]
        );
        assert_eq!(std::fs::read(&second).unwrap(), b"two");
        assert_eq!(staged_leftovers(dir.path()), [] as [std::string::String; 0]);
    }

    /// ´test:unit:a-prior-mixed-generation-is-repaired´
    #[test]
    fn a_prior_mixed_generation_is_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let fresh = dir.path().join("fresh.txt");
        let stale = dir.path().join("stale.txt");
        write_public(&fresh, b"generation-2");
        write_public(&stale, b"generation-1");

        let results = publish_batch(&[
            asset("fresh", &fresh, b"generation-2"),
            asset("stale", &stale, b"generation-2"),
        ])
        .unwrap();

        assert_eq!(
            results
                .iter()
                .map(|result| result.change.bytes_changed)
                .collect::<Vec<_>>(),
            [false, true]
        );
        assert_eq!(std::fs::read(&stale).unwrap(), b"generation-2");
    }

    // Published files carry the intended mode.
    //
    // Staging creates an owner-only temporary, so without an explicit
    // mode the renamed publication would become 0o600. Git records only
    // the executable bit, so nothing downstream would notice.

    #[cfg(unix)]
    fn mode_of(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o7777
    }

    /// ´test:unit:publication-modes-name-their-octal-contract´
    #[cfg(unix)]
    #[test]
    fn publication_modes_name_their_octal_contract() {
        use crate::PublicationMode;

        assert_eq!(PublicationMode::Public.octal(), 0o644);
        assert_eq!(PublicationMode::Executable.octal(), 0o755);
    }

    /// ´test:unit:an-absent-destination-is-published-publicly-readable´
    #[cfg(unix)]
    #[test]
    fn an_absent_destination_is_published_publicly_readable() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out.txt");

        let results = publish_batch(&[asset("out", &out, b"data")]).unwrap();

        assert!(results[0].change.bytes_changed);
        assert_eq!(mode_of(&out), 0o644, "a new publication must be public");
    }

    /// ´test:unit:a-changed-public-destination-stays-publicly-readable´
    #[cfg(unix)]
    #[test]
    fn a_changed_public_destination_stays_publicly_readable() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out.txt");
        std::fs::write(&out, b"old").unwrap();
        std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o644)).unwrap();

        let results = publish_batch(&[asset("out", &out, b"new")]).unwrap();

        assert!(results[0].change.bytes_changed);
        assert_eq!(std::fs::read(&out).unwrap(), b"new");
        assert_eq!(
            mode_of(&out),
            0o644,
            "republishing must not narrow an existing public destination"
        );
    }

    /// ´test:unit:an-unchanged-public-destination-keeps-its-mode´
    #[cfg(unix)]
    #[test]
    fn an_unchanged_public_destination_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out.txt");
        std::fs::write(&out, b"same").unwrap();
        std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o644)).unwrap();

        let results = publish_batch(&[asset("out", &out, b"same")]).unwrap();

        assert!(results[0].change.unchanged());
        assert_eq!(mode_of(&out), 0o644);
    }

    /// ´test:unit:an-executable-publication-mode-is-applied-to-a-staged-file´
    #[cfg(unix)]
    #[test]
    fn an_executable_publication_mode_is_applied_to_a_staged_file() {
        use crate::{PublicationMode, set_publication_mode};

        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("tool");
        let file = std::fs::File::create(&staged).unwrap();

        set_publication_mode(&file, PublicationMode::Executable).unwrap();
        drop(file);

        assert_eq!(mode_of(&staged), 0o755);
    }

    /// ´test:unit:batch-publishes-with-the-callers-executable-mode´
    #[cfg(unix)]
    #[test]
    fn batch_publishes_with_the_callers_executable_mode() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("tool");
        let result = crate::publish_batch(
            &[asset("tool", &path, b"binary")],
            crate::PublicationMode::Executable,
        )
        .unwrap();
        assert!(result[0].change.bytes_changed);
        assert_eq!(mode_of(&path), 0o755);
    }

    /// ´test:unit:missing-destinations-and-parents-are-created´
    #[test]
    fn missing_destinations_and_parents_are_created() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("deep").join("out.txt");

        let results = publish_batch(&[asset("out", &nested, b"data")]).unwrap();

        assert!(results[0].change.bytes_changed);
        assert_eq!(std::fs::read(&nested).unwrap(), b"data");
    }

    // Publication mode is part of compare-if-changed freshness.
    //
    // Byte equality alone left a destination stuck at a wrong mode
    // forever: every run saw equal bytes and skipped the repair. The
    // rows below exercise that freshness rule.

    /// ´test:unit:an-owner-only-destination-with-current-bytes-is-mode-repaired´
    #[cfg(unix)]
    #[test]
    fn an_owner_only_destination_with_current_bytes_is_mode_repaired() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out.txt");
        std::fs::write(&out, b"same").unwrap();
        std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o600)).unwrap();
        let mtime = std::fs::metadata(&out).unwrap().modified().unwrap();

        let results = publish_batch(&[asset("out", &out, b"same")]).unwrap();

        assert!(
            !results[0].change.bytes_changed,
            "a mode repair must not rewrite content"
        );
        assert!(results[0].change.mode_changed, "the repair must be visible");
        assert_eq!(mode_of(&out), 0o644);
        assert_eq!(std::fs::read(&out).unwrap(), b"same");
        assert_eq!(
            std::fs::metadata(&out).unwrap().modified().unwrap(),
            mtime,
            "a mode-only repair must leave the bytes' mtime alone"
        );
    }

    /// ´test:unit:a-run-after-a-mode-repair-is-a-no-op´
    #[cfg(unix)]
    #[test]
    fn a_run_after_a_mode_repair_is_a_no_op() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out.txt");
        std::fs::write(&out, b"same").unwrap();
        std::fs::set_permissions(&out, std::fs::Permissions::from_mode(0o600)).unwrap();

        let repaired = publish_batch(&[asset("out", &out, b"same")]).unwrap();
        assert!(repaired[0].change.mode_changed);

        let again = publish_batch(&[asset("out", &out, b"same")]).unwrap();

        assert!(
            again[0].change.unchanged(),
            "a repaired destination is current in both components"
        );
        assert_eq!(mode_of(&out), 0o644);
        assert_eq!(staged_leftovers(dir.path()), [] as [std::string::String; 0]);
    }

    /// ´test:unit:stale-bytes-are-republished-rather-than-mode-repaired´
    #[cfg(unix)]
    #[test]
    fn stale_bytes_are_republished_rather_than_mode_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("out.txt");
        write_public(&out, b"old");

        let results = publish_batch(&[asset("out", &out, b"new")]).unwrap();

        assert!(results[0].change.bytes_changed);
        assert!(
            !results[0].change.mode_changed,
            "a republished member carries its mode from staging, not from a repair"
        );
        assert_eq!(mode_of(&out), 0o644);
    }

    /// ´test:unit:an-executable-destination-missing-its-x-bit-is-not-current´
    #[cfg(unix)]
    #[test]
    fn an_executable_destination_missing_its_x_bit_is_not_current() {
        use std::os::unix::fs::PermissionsExt as _;

        use crate::PublicationMode;
        use crate::{DestinationState, inspect_destination, repair_publication_mode};

        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("tool");
        std::fs::write(&tool, b"binary").unwrap();
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o644)).unwrap();

        assert_eq!(
            inspect_destination(&tool, b"binary", PublicationMode::Executable),
            DestinationState::ModeOnly,
            "equal bytes without the executable bit are not a current publication"
        );

        repair_publication_mode(&tool, PublicationMode::Executable).unwrap();

        assert_eq!(mode_of(&tool), 0o755);
        assert_eq!(std::fs::read(&tool).unwrap(), b"binary");
        assert_eq!(
            inspect_destination(&tool, b"binary", PublicationMode::Executable),
            DestinationState::Current
        );
    }

    /// ´test:unit:an-absent-destination-is-stale-in-every-publication-class´
    #[cfg(unix)]
    #[test]
    fn an_absent_destination_is_stale_in_every_publication_class() {
        use crate::PublicationMode;
        use crate::{DestinationState, inspect_destination};

        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("missing");

        for mode in [PublicationMode::Public, PublicationMode::Executable] {
            assert_eq!(
                inspect_destination(&missing, b"bytes", mode),
                DestinationState::StaleBytes
            );
        }
    }
}
