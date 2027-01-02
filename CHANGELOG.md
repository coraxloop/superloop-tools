# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.38.2] - 2027-01-02

### Upgrading

**Compatibility.** If you use the installed tools from 0.38.1, you can skip this release. Installed programs behave as before, and the shared library stays at 0.38.1.

If you install 0.38.2, install the lane and entry programs together and repeat the door checks for each loop as described under 0.38.0. From 0.38.0 or earlier, follow the 0.38.1 instructions below with the 0.38.2 tools.

### Changed

Page checks took 6 to 18 seconds and a text and version check took 7 minutes on one busy build machine on 1 and 2 January 2027. On that machine whole checks took 48 to 87 minutes before these changes and 20 to 36 minutes with them. The load and the number of threads varied, so your saving may differ.

- To land eligible page edits without a release, run ``python3 packages/build-sync/gate.py RECORD --pages BASE``. Set `BASE` to the commit you will land on so the check sees the entire change.
- For text and version changes, including a release, run ``python3 packages/build-sync/gate.py RECORD --since WHOLE``. Set `WHOLE` to the record directory of a trusted GREEN whole check. With the same tools and dependencies, you keep the locked build and release checks and skip the workspace tests. For other changes, run ``python3 packages/build-sync/gate.py RECORD``.
- The permission tests run over 40 percent fewer trials. A trial that times out prints a `SKIP ` line. The test passes, but the whole check refuses the result.
- You can add source files and test fixtures without listing them in Meson. Give each new file a row in ``public-set.toml`` and add an owner in ``.linter/owners.toml`` only if no partition covers it. After adding, removing or renaming files, run ``meson setup --reconfigure BUILD`` in an existing build directory.
- Under the build directory, checker reports moved to ``tests/``, and configured kit scripts, units and their records to ``infra/``. If your installation maps or scripts select them, adjust the paths.
- If setup refuses a source tree, the message tells you how to fix it. Meson inspects the tree once. File names may contain colons but no line breaks. After you replace the checker at the same path or edit its pin, Meson repeats the identity check before building. If you point `SUPERLOOP_LINTER_BINARY` at another path, reconfigure.
- Three more owners declare the seven label checks that upcoming linter releases expect. `superloop-lint` writes the same bytes to a terminal and a pipe. The output contract now asks the formatter to name the reporting routes its build declares. If it refuses a document, share only the smallest non-private example that reproduces the refusal.

### Backlog

- Since 0.38.1, no items arrived. One closed when Meson began finding fixtures by path: “Where do I declare a JSON test fixture?” (``prob:build:data-fixtures-are-inventoried-or-the-guide-names-the-kinds-it-means``). The backlog holds 322 items. The 320 given for 0.38.1 was three too low.

## [0.38.1] - 2027-01-01

### Upgrading

**Compatibility.** Apart from the shared cut of `superloop-pack`, installed programs behave as in 0.38.0. From 0.37.0, follow the 0.38.0 steps below with the 0.38.1 release. From 0.38.0, repeat its installation and door steps. Use `superloop-lint` v0.46.0 wherever those steps name v0.44.0.

### Fixed

- `superloop-pack cut` used to keep a comment with the dependency above it, so the shared ``Cargo.toml`` could lose the reason for a requirement. Each leading comment now stays above the requirement it explains. Projection `superloop-pack/shared-projection/2` can therefore produce a different manifest from an older source. To reproduce a previous cut, use the projection recorded in its provenance.
- If you took `superloop-machine-output` from the 0.38.0 tools source, move to shared 0.38.1 and run `cargo check` without `--locked`. If Cargo reports a version conflict, run `cargo update` for the package it names, then repeat `cargo check`. The 0.38.0 note gave the wrong minimum. With `tracing-subscriber` 0.3.10 through 0.3.16 and a recent `regex` without Unicode support, `json_diagnostic_filter` can panic at startup. Shared 0.37.0 requires 0.3.23 and is unaffected.
- `tracing-subscriber` 0.3.20 fixes terminal escape handling. Since 0.3.17 it also enables the Unicode support that the diagnostic filter needs.
- `url` 2.5.9 bounds recursion on nested blob URLs. `serde_json` 1.0.157 fixes a stack overflow when parsing untrusted values and requires `serde` 1.0.220. The subscriber requires `tracing` 0.1.41. `clap` 4.4.6 allows `anstream` 0.6.8 or later, which fixes invalid UTF-8 when stripping escape sequences. If your lock still selects an older version, run `cargo update anstream`.

### Changed

- Nightly now audits and tests the shared crates at their direct dependency minimums. Meson builds need the signed `superloop-lint` v0.46.0 checker.

### Backlog

- Since 0.38.0, no items arrived or left. The backlog holds 320 items.

## [0.38.0] - 2027-01-01

### Upgrading from 0.37.0

**Compatibility.** This release changes how the tools are built and checked. Apart from `build-sync` and the Antigravity driver’s cleanup messages, we changed no behaviour of the installed programs. `superloop-pack` is now built with the `superloop-lint` v0.44.0 library. If you install for a loop, wait for an idle boundary and pause dispatch. Stage the verified release, then install `superloop-lane`, `superloop-runtime` and the matching `superloop` entry together. Review the built digests for each door loop and run `superloop-lane install-door LOOP --dry-run`. If the preview shows changes, stop the door service, run `superloop-lane install-door LOOP`, repeat the preview until it shows no changes, reload the user units, start the service and repin each retained run the installer listed before resuming dispatch.

### Building from source

- For Meson, use a clean checkout, a new build directory and Meson 1.10 or later. Set `SUPERLOOP_LINTER_BINARY` to the checker from the signed `superloop-lint` v0.44.0 release. The version beside the two `superloop-lint` repository requirements in ``Cargo.toml`` is only a comment. Meson checks the lock and the running checker against the pinned commit.
- A personal Cargo build needs neither Meson nor the checker. Remove the old lock, run `cargo generate-lockfile` with Cargo 1.100 or later, check the lock, then run `cargo build --locked`. Registry releases get seven days before selection. If your compiler is too old for a dependency, upgrade it or resolve with `CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback` before checking the lock.
- For a release or installation for others, install cargo-deny and run ``python3 packages/build-sync/workspace.py resolve .`` before `meson setup`. It checks sources and advisories and fetches the selected packages. Keep that lock and its checksum through installation. A refused lock moves out of the build path. For urgent fixes pass all affected package and version pairs together and review the entire diff.
- For the complete check, point `SUPERLOOP_LINTER_BINARY` at the pinned checker and run ``python3 packages/build-sync/gate.py RECORD`` with a new directory outside the checkout. Give it a clean checkout of its own because it replaces ``Cargo.lock``. The gate records the revision, limits the environment saved by Meson and reports missing coverage and unexpected failures. Use `--known FILE` only with a reviewed baseline.
- Program outputs and build records move to `programs/` under the build directory. If your installation maps select built files, adjust each `output` to match. The `release` suite compares a staged installation with ``programs/installed.txt`` in the source tree. After an intended change run `meson compile -C BUILD update-installed` in a build without `loop_registry` and review the diff. Staging preserves the installation log.
- If your repository runs the full `build-sync census`, it now reads only Cargo manifests and refuses `--ledger`. Give each direct external dependency a reason in `[workspace.metadata.admissions]` in the root ``Cargo.toml``. Put `tier` and `release-group` in each crate’s `[package.metadata.superloop]`. List allowed Git sources in ``deny.toml``. Tier 3 cannot depend on tier 2. Report schema 1 drops `programs`, `installations`, `calls`, `delegated_calls`, `meson_calls`, `payloads`, `data_edges`, `test_tools` and `pending_successors`.
- If you call `build-sync`, `--probe` is unchanged. `--record` still accepts `--ledger` until the last caller moves to `--owner`, `--release-group`, `--program-version` and `--installed-name`. For documents alone run `build-sync census --root ROOT --report REPORT --installations-only --ledger PATH`. Supply the ledger path explicitly.

### Shared crates

- Nightly and stable test the same audited resolution. Rust 1.90.0 gets a separate resolution with compiler fallback, the same seven-day delay and the same advisory check. Git consumers also resolve separately for the oldest compiler. The test discards the builds. The minimum for per-layer filtering in `superloop-machine-output` is `tracing-subscriber` 0.3.10.

### Fixed

- When the Antigravity driver cleans an old pure home, it writes one line per removed entry to standard error, beginning `agy-lane: pure cleanup removed`. For a directory tree it names only the top directory. It escapes names and omits contents. Investigate any listing of ``AGENTS.md``, ``GEMINI.md`` or ``CLAUDE.md``. Run reports stay the same.
- The Antigravity driver now prints a cleanup failure on one line with names escaped. Each cleanup reports only its first failure.
- Thanks for the two outside reports (#14 and #15). Some file checks assumed a 32-bit mode type and failed to compile where the native type is narrower. More such sites remain (``prob:build:file-modes-cross-the-native-boundary-once``). Redirect tests generate raw bytes in the C locale. A failed descriptor check now reaps the fixture writer. The executable fixture checks for trailing bytes after a shorter rewrite. Installed users need no action.
- The mail migration tests now detect an identical copy replacing the original and new mail left in the source. Home retirement tests check that refused evidence stays in place and the worker ID remains reserved after sealing.

### Backlog

- Since 0.37.0, six items arrived and four left. The backlog holds 320 items. The arrivals concern host options in boxes, store upgrades, scratch folders blocking mail, test claims, child cleanup and native file modes (``prob:lanes:client-offer-stays-with-host-launches``, ``prob:requeststore:engine-update-opens-existing-stores``, ``prob:homes:unknown-scratch-folder-blocks-loop-entry``, ``prob:gates:test-names-match-their-assertions``, ``prob:gates:failed-fixtures-reap-their-children``, ``prob:build:file-modes-cross-the-native-boundary-once``).
- “My tests are green and the release check refuses a program call” (``prob:docs:a-changed-meson-call-re-pins-its-ledger-and-runs-the-dependency-census``) and “The build ledger names the wrong owner for a call” (``prob:build:request-core-self-execution-row-names-its-owner``) concerned call rows that the census no longer needs.
- “One updated dependency reads like two faults” (``prob:gates:dependency-census-collapses-one-move``). The census no longer duplicates the versions in the lock.
- “The same commit passes in one account and fails in another” (``prob:gates:release-pack-offline-resolution-differs-between-runs``). The shared check fetches the selected crates before switching to offline builds.

## [0.37.0] - 2026-12-31

### Upgrading from 0.36.0

**Compatibility.** Pause dispatch at idle. Stage the verified release and set `STAGE` to the staged installation’s absolute path. Keep `superloop-lint` at 0.34.0 for building and checking this release. JSON plans and receipts containing U+007F–U+009F change in bytes. Decode the JSON to compare text. Preview repairs again before applying them.

1. **Survey Claude homes.** Run ``"$STAGE/bin/superloop-lane" check-signin-home --backend claude --all``. Stop on an incomplete list or exit 2. Exit 1 means that at least one row names a home that would refuse to launch. Resolve those rows before replacing the programs. Skip `claude-home-absent` for a loop that does not use host Claude. Existing homes can still launch with `owner-settings-drift`. The `missing=` count tells you how many recommended Read rules they lack, even at exit 0.

   For each existing home that needs rules, wait for `activity=idle`. Then run ``"$STAGE/bin/superloop-lane" prepare-signin-home --backend claude LOOP --reconcile --dry-run``. Review the additions, then replace `--dry-run` with `--expect-digest HEX` using the preview’s `digest` field.

2. **Check the shell socket.** Set the driver's `TMPDIR` to the loop's scratch root, `$HOME/.cache/loops/LOOP/tmp/lanes`. It must be writable, and its resolved path may take at most 68 bytes. Do not pass on a Claude session's `TMPDIR`: other workers can write there and could replace the run's directory. If reservation fails, read the driver’s warning and check the client’s `TMPDIR`. The home’s `env.TMPDIR` takes precedence over the caller’s path. Above 74 bytes the worker has no shell, though the report can still say `verdict=ok` and `waits` can show `ok`.

3. **Most operators can keep the new defaults.** If a lane needs the previous client defaults, mark it for step 5. Leave `driver_argv` alone for now. Version 0.36.0 refuses `--client-offer`.

4. Install `superloop-lane` and `superloop-runtime` together from the same release. Use the matching `superloop` entry. If you use the harness hooks, install `superloop-antigravity-hook`, `superloop-claude-hook` and `permission-triage-hook` from this release too. The heartbeat fix is in the first. For each door loop, review the artifact digests and run `superloop-lane install-door LOOP --dry-run`. If bytes or protected inputs differ, follow the lane guide’s door rollout, including repinning retained runs.

5. **Restore client defaults where needed.** For one lane, pass `--client-offer` on every start and resume. Client permissions still apply. Agy accepts the option and ignores it.

   To cover every host lane of a loop on both Claude and Codex, append `--client-offer` to `driver_argv` in that loop’s `workers.toml` only after finishing and retiring all boxed runs kept from before the edit. `superloop driver-host` reads it there. A direct `superloop-lane driver start` does not. Boxed launches receive the option too. Their tools stay the same, but the edit blocks the next step and repinning of retained boxed runs with `plan-read`. If you must keep those runs, use the per-lane option. Remove the option before returning to 0.36.0.

6. **Resume dispatch.** Repeat the Claude survey after registering another loop. After an ordinary host Claude run’s last step, read `env.TMPDIR` in its ``claude-session-settings.json`` and delete that directory. If the field is absent, there is nothing to delete.

### Added

- After returning, run `superloop-lane waits LOOP` to see which steps need attention. Both `waits LOOP` and `wait LOOP` show the first deadline beside completed steps and steps cut by a restart.
- Claude’s `session-load.json` records requested and observed inventories. The report says `offer=as-requested` or `offer=differs` after comparing the lists, `offer=unknown` when the start record lacks a usable list, and `offer=client` when you passed `--client-offer` and nothing is compared. Without a start record, a limited run has no `offer` field. New in the file are `offer`, `requested_tools`, `requested_skills`, `tools`, `agents`, `client_version` and `builtin_plugins`. Built-in plugins are excluded from report names and counts. A difference leaves the verdict intact.

### Changed

- Ordinary host Claude workers now start and resume with Read, Bash, Edit, Write and TaskStop. The driver disables slash commands and automatic memory and requests empty commit and pull request credit lines. Host Codex workers start and resume with apps switched off. Replacing the driver changes the next resume, including for older runs. If the previous step used `--client-offer` and the next one omits it, the driver prints a reminder and uses the new defaults.
- Control records, tracing events, hook replies, sign-in repair previews and most JSON reports write U+007F–U+009F as `\u007f`–`\u009f` to keep terminals from acting on them. Bulk and run replies count the escaped bytes and final line feed against the limit. Environment verification, registry, cache migration and topology reports still pass these characters through, as does JSON quoted inside installation, release and request reports. View those reports through `cat -v`.
- The shared library `superloop-machine-output` changed. The shared changelog explains what this means for its users.
- New Read rules deny Claude's file tools the configuration of other registered loops and this loop's key directory. Reconcile existing homes to add the rules.

### Fixed

- The Antigravity heartbeat guard now asks for another timer if a message could cancel the only one. When Stop asks for a wakeup, use `schedule` with numeric `DurationSeconds` and `TimerCondition="never"`. The client defaults to `"never"` when you omit the condition. The guard recognizes both plain and JSON-quoted conditions in transcripts. Put delayed retries in their own background tasks.
- When a route named a worker key through a symbolic link, Codex and Claude could undo each other’s SSH repairs. Preview and apply reconciliation for both homes in either order, then check that both previews show `changed` equal to zero. An explicit `--key` applies only to Codex.
- A long socket path could leave Claude without a shell. Ordinary host runs now give the shell and file tools one private temporary directory per run. Private, pure and boxed runs keep their own settings. If reservation fails, the driver warns and starts with inherited settings.

### Security

- The release build uses `serde_json` 1.0.157 (RUSTSEC-2026-0649, RUSTSEC-2026-0650, RUSTSEC-2026-0659) and `url` 2.5.9 (RUSTSEC-2026-0592). The public source ships without a lockfile. If you reuse a lockfile, run `cargo update -p serde_json -p url -p form_urlencoded -p serde -p serde_core -p serde_derive` before building. Check for at least those versions, `form_urlencoded` 1.2.3 and all three Serde crates at 1.0.230 or later.

### Backlog

- Since 0.36.0, four items arrived and one left. The backlog holds 321 items. The new work covers terminal controls in remaining reports (``prob:output:terminal-controls-in-remaining-reports``), cleanup after Claude runs (``prob:lanes:retire-claude-temporary-directories``), wakeup authorization across messages (``prob:hooks:wakeup-authorization-across-a-message``) and worker identities (``prob:homes:host-worker-key-migration``).
- “For every new loop I copy a private key by hand” (``prob:homes:worker-key-placement-tool``), including ``codex-repair-key: … is a link to …``, now goes to ``prob:homes:host-worker-key-migration``.

## [0.36.0] - 2026-12-29

### Upgrading from 0.35.0

**Compatibility.** Pause dispatch at idle. Stage the verified release and check each host backend you use before replacing the programs. Keep `superloop-lint` at 0.34.0 for building and checking this release.

1. **Host Codex.** Keep your present `backend_argv.codex` for normal starts and resumes. Set `STAGE` to the staged installation’s absolute path. Run ``"$STAGE/bin/superloop-lane" check-signin-home --backend codex LOOP`` for each loop that uses host Codex.

   Inspect `refused_roots`. For a file refusal, make `config.toml` a regular UTF-8 file in the home, readable by its owner, with one hard link and at most 4 MiB. Otherwise fix malformed TOML, or remove each refused entry from `writable_roots` under `[sandbox_workspace_write]` or replace it with an allowed physical path.

   Clear `missing` too: some entries end the check before it reads the roots. The lane guide explains the sign-in and location entries under **Sign-in source preparation**. Repeat the check until `ok` is true.

2. **Host Agy.** As the owner, follow **Before** in the new release’s Agy guide, ``packages/superloop-lane/src/driver/agy/README.md`` in the source, and run its Bubblewrap check.

   Set `backend_argv.agy` in `host-workers.toml` to one word: the absolute path of a file named `agy`, without symbolic links or a wrapper. Use a standalone clone for the checkout. A linked worktree’s shared Git store lies outside the view. Make sure the isolated home contains a regular OAuth token file.

   Do not resume pure runs. Keep their records. Ask the loop owner before starting an ordinary turn instead.

3. Install `superloop-lane` and `superloop-runtime` together from the same release. Use the matching `superloop` entry. For each door loop, review the artifact digests and run `superloop-lane install-door LOOP --dry-run`. If bytes or protected inputs differ, follow the lane guide’s door rollout, including repinning retained runs, before resuming dispatch.

Before downgrading, see **Going back** in the Agy and Codex guides under ``packages/superloop-lane/src/driver/`` in the new source.

### Added

- `superloop-install pages` builds a linked index of installed pages with source paths, release details and SHA-256 checksums. Open ``superloop-tools/docs/INDEX.md`` under the configured data directory. The installer guide shows how to add an index to another repository.
- A documents-only repository using Meson’s own install rules can replace the installation census and its ledger rows with a destination list. Reject duplicate destinations, stage into an empty directory and check for missing and extra files.

### Changed

- Host Agy now sees only its home, the checkout, scratch folders, its executable and charter, and read-only system files. Tools under the account home or `/opt` are absent. Put them under `/usr` or in the checkout.
- If the driver cannot verify the Agy view, the step refuses with `agy-view-unavailable`. Pure starts and resumes refuse with `agy-pure-view-unavailable`. Give Agy only trusted input because its tools can still read its own sign-in.
- Host Codex starts now refuse writable roots that cover the account, system paths, hidden or protected stores, the client home or another loop, and broken links. A refused start names the rule as `bound-roots-config-…` in `stderr.txt`, without a `refusal=` field.
- Host Codex reports `codex_route=legacy` for your normal `backend_argv.codex` command and `codex_route=view` for the staged trial. Use a disposable standalone clone and fictional credentials for the trial. See **Staged host view** in the Codex guide.
- With shared sign-in, each trial attempt sees a read-only copy of the admitted access file. The legacy route reads the live file. Check the protected source with ``superloop-lane prepare-signin-home --backend codex LOOP --owner-call status``.
- Codex home checks return null in `varied_lines[].actual` and may include advisory `cleanup_roots`. In repair previews, `before` and `after` are null for `config.toml`. Treat paths in `cleanup_roots` and `refused_roots` as private.
- Stops can now report `cause=driver-signal-SIGHUP` or `cause=driver-signal-SIGQUIT`. If the driver inherited an ignored `SIGINT`, send `SIGTERM` instead unless it too was ignored.
- Only rely on unchanged modification times for files that `superloop-install` places under a home directory when the bytes match. Meson may rewrite identical files it installs itself.

### Fixed

- A stop during preparation could be reported as a failed check. If a watched signal arrives during preparation, all three host drivers now stop when preparation returns without starting the turn. Drivers preserve inherited signal ignores. On Linux, abrupt driver death kills the direct client. Check separately for surviving helpers.
- `superloop-install` used to refuse an absolute map root with `invalid_root` when `HOME` was unset. Retry with the same map. A `~/` root or a registry still needs `HOME`.
- The Claude sign-in pool tests left directories that ordinary `rm` could not remove. They now clean up even on failure or if the fixture shell dies. If the whole run dies, remove any leftover `claude-pool-import…` or `claude-pool-rollback…` directory with `podman unshare rm -rf -- PATH`. To inspect a failure, set `SUPERLOOP_KEEP_FAILED_POOL=1` and follow the path in the failure message. Installed commands are unchanged.

### Backlog

- Since 0.35.0, three items arrived and none left. The backlog holds 318 items.

## [0.35.0] - 2026-12-28

**From 0.34.1.** Keep `superloop-lint` at 0.34.0. Stage the verified signed release. Pause dispatch at idle. Finish any interrupted harvest with the old programs and back up saved runs as in step 1 before installing the matching lane and entry together.

For each door at idle, review the artifact digests and run `install-door LOOP --dry-run`. If bytes or protected inputs differ, follow the lane guide’s door rollout before resuming.

If you have no saved runs and use individual sign-ins, resume here. Malformed settings now give a line and reason. Ordinary host Codex starts and resumes keep their sign-in path and report.

1. **Before replacing the programs**, finish or reconcile interrupted harvest with the installed pair. With no preserved directory, omit the directory argument and archive just the reservation. Use the account’s user namespace to back up each reservation with its matching preserved directory, including every numbered copy. Keep numeric owners and modes. In the account’s normal shell, enter the runs root. Set RUN to the run name and BACKUP to a new absolute archive path in an owner-private directory outside the runs root. Run ``(umask 077 && podman unshare tar --numeric-owner --create --preserve-permissions --file="$BACKUP" -- ".reservation-$RUN.json" "$RUN/preserved/")``. Check the exit status and verify the listing with ``podman unshare tar --numeric-owner --list --verbose --file="$BACKUP"``. Restore with the same account and UID and GID maps. The first successful changing `checkpoint`, `checkout`, `mark-imported` or `harvest` under 0.35.0 can make every checkpoint of that run unreadable to older programs. A backup of the reservation and checkpoints cannot restore a harvested home.
2. **Before sharing Codex access**, allow for a trial. Supervised live starts and resumes with shared access still need testing. Enrolment permanently deletes the old personal sign-in. Finish all boxed Codex runs before enrolling. Shared access is host only in 0.35.0. Boxes, door judgement and `superloop command judge` refuse throughout enrolment. Replace every lane and entry, including running doors. Follow the lane guide’s keeper trial. Hold dispatch for the keeper, exclude private Claude, prove credential exclusion and run the synthetic trials. Add the member keys for the keeper alone. Check all four refusals before the person signs in. Require a supervised host start and resume before releasing host dispatch.
3. **Before returning to an earlier version**, disable each timer with `systemctl --user disable --now superloop-codex-publish@NAME.timer`. Let active publication finish, then cancel any pending retry with `systemctl --user stop superloop-codex-publish@NAME.service` and wait for any notice to finish. Hold and drain each enrolled loop. Remove its grant. While its access still works, have the person sign in locally and test that sign-in as in the lane guide. If that fails, restore the grant and keep the hold. Only after success remove `codex_member`, `codex_routes` and the receipt at `~/.config/loops/LOOP/lanes/codex/auth.member.json` and verify a managed host start. Remove the keeper table after the last loop returns. Look for ``checkpoints`` rows with ``layout`` or ``history`` in the runs root’s ``.reservation-RUN.json`` files. The new reader accepts the original five-field inventory and ``evidence-v1``. Earlier programs refuse the whole affected run, including its older checkpoints. Finish the affected run with 0.35.0. Restore a pre-upgrade backup only if the original worker home is still intact and its state still matches that reservation. Keep all later evidence separately. Replace the programs last.

### Added

- A keeper can share Codex access with host loops. The person signs in once with `pool-login`. Operations runs `pool-publish`, checks each delivery and installs the daily timer and its failure notice. The notice service calls `pool-publish-notice`.

### Changed

- The shared libraries `superloop-file-publication` and `superloop-publication-selection` changed. The shared changelog says what that means for their users. Installed commands behave as before.

- Checkpoint saves the original bytes and refs. The first successful changing checkout, import mark or harvest checks saved history. Keep the worker home until verification succeeds. A change to Git, the lane version or a private index requires fresh verification. Checkout and harvest previews report advisory history. The mailbox waits for the entire changing checkout, including export and destination import.

- External review checkout writes symbolic links as regular files containing their recorded targets and lists them under ``links``. Text files retain the recorded bytes. Saved settings are available as ``config.evidence``.

- An assigned host loop checks its own access-only file before each managed Codex start and resume. Follow the keeper trial above to opt in.

### Fixed

- On a busy host, a finished sign-in renewal could be thrown away at its time limit. The vendor may already have replaced the renewal token, so the sign-in could be lost. A finished answer is now kept; a program still running at the limit is ended. An answer lost on the network can still end in `renewal-uncertain`: follow the advice in that report. If a loop's own Codex sign-in stopped working without another cause, sign in again.
- On image-based systems using composefs, launch checks could refuse a system program with `file-xattr` even when its extended attributes were unchanged. The file system could reserve more room for their names than it used. The check now reads only the bytes returned. Install the updated tools and retry the refused launch.
- The shared release test now compares every tracked file after cloning with `core.autocrlf=true`. The checkout repair shipped in 0.34.1. Installed commands need no adjustment for this test.

### Backlog

- Since 0.34.1, three questions arrived and none left. The backlog holds 315 items. See ``open:lanes:first-attribute-measurement`` and ``open:lanes:first-history-time-limit``.

## [0.34.1] - 2026-12-28

If you are upgrading from 0.31.0, follow the 0.34.0 procedure below with tools 0.34.1 and keep `superloop-lint` at 0.34.0.

**Compatibility.** From 0.34.0, install the matching lane and entry together. At idle, review the door artifact digests for each door loop and run `install-door LOOP --dry-run`. If the bytes or protected inputs differ, follow the door rollout in the lane guide before resuming.

### Changed

- The tools already include the non-Unix Clippy fix for `superloop-file-publication`. The shared changelog now explains how library users can take the fix. Installed commands behave as before.

### Backlog

- Since 0.34.0, one work item entered the backlog and none left. The ten chapters now hold 312 items.

## [0.34.0] - 2026-12-27

**Private Claude accounts.** If a loop already uses private Claude, stay on 0.31.0. Look for `lanes/.claude-private-active` in its entered home. This version cannot migrate that sign-in. Private dispatch would refuse `claude-pool-member-absent`. For all other loops, defer import even if the lane guide describes it. We still need to verify that renewal cannot block import completion or a repeated return. Keep the existing journals separate. Import requires host-held sources and an empty private source.

**Upgrade in this order.** Before building, install exactly `superloop-lint` 0.34.0, select it through `SUPERLOOP_LINTER_BINARY` and implement `Backend::model_source` in custom backends. Stage the verified signed release under `STAGE`. Use the registered name for `LOOP`. Survey with the old programs live. Install while dispatch is paused. After installation, update boxes and doors before resuming other work. See **Host launch and sign-in source** and **Entry composition** in the lane and loop-home guides. Hold affected starts on any unexpected answer.

1. **Before installation** the host account runs `STAGE/bin/superloop-lane check-signin-home --backend claude --all`. Match rows to the registry. Exit 0 confirms the required settings. Exit 1 lists exceptions. On exit 2 correct the invocation or registry. Confirm unused homes with the loop and skip them. At `activity=busy` wait for the client and helpers to finish and survey again. Follow the guide for locks, missing homes and disabled safeguards.
   - Before the new driver can start ordinary host Claude, reconcile each used home missing rules with `STAGE/bin/superloop-lane prepare-signin-home --backend claude LOOP --reconcile --dry-run`. Review grants in `plan.rules.lists`. A `would replace existing rules` refusal stops a removal. Review the files and replace `--dry-run` with `--expect-digest HEX` from `digest`. Expect `applied` then `exclusions-ready` on resurvey.
   - Each signing loop marked `signing=check` runs **Signing before custody** itself. Expect `signer present`. Skipping this risks losing signing access.
   - For `boxed-codex=yes` require `--effort present` from **Boxed Codex image check**. A missing option refuses dispatch. Hold rebuilt boxes through pilot installation.
   - For door loops finish steps 1–4 of the lane guide’s **Door record and behavior deployment wave** before replacement.
   - Before dispatch, teach readers to accept `RATE-LIMITED` at exit 1, trailing model fields and shorter Claude session details. Update readers of Claude’s revised diagnostic. Treat reset hints as display text. Check for partial work and keep the thread for resumption. Supply `-m MODEL` for new host Codex runs and the first resume of an older run without a saved selection.
2. **Install together.** Pause dispatch and stop watchers. Run `superloop-install --map MAP --build-root BUILD --release-tag TAG --release-commit COMMIT`. Require `RUN-REPORT exit=0` and equal hashes from `sha256sum STAGE/bin/superloop-lane "$(command -v superloop-lane)"`. Require a matched lane and entry before any launch or pool command. Restart persistent `superloop-lane driver follow RUN` and `superloop-lane driver status RUN` readers. An old reader can prompt duplicate dispatch. Let running host steps finish under their original driver.
   - For each box marked `box=yes` run `superloop-lane install --pilot LOOP --dry-run`. Refresh the proxy alone or install the full generation at idle as in the lane guide. Require an unblocked preview with `changed=0`. For every door run `superloop-lane install-door LOOP --dry-run` and complete steps 5–10 of the wave before resuming.
   - Before using named host steps (`--lane` with `--log`), run `superloop enter LOOP -- /bin/true` once for each loop on the host. Entry creates the `waits` directory. With no open steps, `superloop-lane waits LOOP` then prints `LOOP awaits nothing.` Keep watchers for steps launched without `--lane`. Keep the lane binary beside the entry for session checks.
   - When replacing permission hooks, drain synchronous classifier calls and switch at a session boundary. The installed hook keeps its journal. No conversion or activation is needed.
3. **After installation** each loop checks its Podman store at idle before the next reboot. After a reboot the guide requires a previously saved inventory of containers and images. In a fresh `superloop enter LOOP -- /bin/sh` follow **Existing Podman stores** in the loop-home guide. Require `runtime ready` before any move. After reboot a loop can meet exit 125. The boot-ID refusal preserves the store. Follow **If reboot came first**. Skip compute accounts.
4. **Any time later**, run `superloop-lane prepare-signin-home --backend codex LOOP --reconcile --dry-run` for the SSH keepalive. Review both homes, then replace `--dry-run` with `--expect-digest HEX` using `digest`. Preview again after each apply and expect `changed` to reach zero. Replace managed `Key=value` with `Key value` if refused. Run `ssh -G -F "$HOME/.config/loops/LOOP/BACKEND/ssh_config" NODE-worker` for each managed alias with `BACKEND` set to `claude` and `codex`. Expect `serveraliveinterval 30` and `serveralivecountmax 4`. Review earlier wildcard stanzas if either differs.

### Fixed

- Harvest could bind a later attempt to an old checkpoint after a refused comparison. It now saves agreement and the measured removal plan together. After a refusal, checkpoint changed files and repeat the gate only if no agreement exists. With an earlier agreement, preserve the home and records and follow the lane guide before any new checkpoint.

- Four contention tests could hang when setup failed before a worker reached the barrier. Each worker now reaches the barrier and reports its setup error. If one of these tests now fails, correct the setup fault it names and run it again.

- Git could convert text to CRLF and break byte comparisons. Fresh checkouts now use LF even with `core.autocrlf=true`. Use a fresh checkout for affected tests. Give each byte-exact fixture its own `-text` row.

- Outside Unix, Clippy could reject the file publisher’s inert mode operations. The stubs now state why they share a fallible interface with Unix. Rerun Clippy on the affected target.

- A slow hook run for a refused audience could write a `slow_run` log entry and create a session directory for it. It now leaves neither. No action is needed.

- The owner reconciliation test missed dependencies under `[target]` because `manifest_reach` read only unconditional tables. It now reads them all regardless of the build host. Rerun the test before changing a manifest to settle a mismatch.

- After a workspace action, `requests list`, `wait` and `status` now show the reply’s final write result and timing. Earlier `unknown` results can be permanent if another write already saved them. At idle, follow ``alg:superlooplane:door-rollout-sequence`` in the lane guide. Stop the door service, run `install-door LOOP --dry-run` and `install-door LOOP`, require a second preview with no changes, restart the service and repin each listed run before resumption.

- The private directory stdin test now resolves ``/bin/sh`` so it can check descriptor inheritance on systems without dash. Closes ``prob:gates:fixtures-find-the-posix-shell-instead-of-assuming-dash``.

- The private Claude entry also excludes the registered signing and forge directories from shell and file-tool reads.

- Loop entries put XDG_RUNTIME_DIR on boot-cleared storage. Existing Podman databases can keep both previous paths.

- A signer inside the entry can still use the default GnuPG home. Entries before custody now set `GNUPGHOME` to the registered loop path even when it is absent. (``prob:homes:pre-custody-entry-always-selects-registered-gpg-home``)

- A forgotten lane home keeps a worker sign-in unseen. Census now reports unrecorded lane homes, apparent bytes and projected sign-in markers even for small directories. It follows no links and leaves the homes in place. (``prob:lanes:census-lists-lane-homes-without-reservations``)

- A retired home can keep a worker's sign-in unseen. A hidden projection used to read as `not-visible-to-caller`. Retirement measures worker sign-in entries by metadata through the container namespace when the owner cannot see them. Preview and application identify any retained projection. (``prob:lanes:retirement-sees-a-sign-in-projection-a-killed-helper-left``)

- A watcher that previously gave `usage_error` and `invalid command-line arguments` for a vanished run directory now reports `run_missing` with exit 1. Invalid arguments and ordinary files still give usage errors. (``prob:watchers:worker-monitor-usage-error-after-a-finished-round``)

- A dead driver can read as alive. Driver status, follow, resume and retirement check recorded process start ticks to distinguish a reused PID from a running step. Older locks retain PID-only evidence. (``prob:watchers:driver-follow-review-residuals``)

- The installer contract now exercises a separate shape root on both passes of a staged map installation.

- Codex dispatch now passes `--effort`. After a stop signal the driver keeps warnings in `stderr.txt` and reports the observed exit instead of treating a warning as the cause.

- Missing forge or signing home exclusions now refuse ordinary host Claude dispatch. The check establishes the presence of the rendered entries. Review owner exceptions and project overrides separately. The file tool still lacks an explicit denial for sibling loop homes. Keep access to those paths withheld.

- `superloop-install --destdir /` replaces live files without asking for a release. `superloop-install` refuses `--destdir /` and equivalent `DESTDIR` values with `live_destdir` before writing. Use a separate staging directory for a rehearsal. (``prob:build:install-primitive-follow-ups``)

- For host Claude, the driver ends programs a step leaves in its process group, even after ordinary exit. If permission is denied or reaping reaches its three-second limit, the result stands and the report adds `cleanup=incomplete visible_pids=N`. Before harvest or redispatch the host account checks `ps -e -o pgid,pid,user,stat,comm` for the group in `stderr.txt`. Require a successful listing with full host visibility and no matching PGID. Hold on doubt even at zero visible PIDs. Private entries have two seconds to forward termination. Helpers in the private client’s group can survive ordinary exit. Detached helpers and programs started in another container can survive.

- Worker SSH connections now detect a silent server after about two minutes. (``prob:homes:provisioned-node-stanza-carries-a-keepalive``)

- A door effect with output or input bytes, or with a child's exit status other than the door's refusal status 125, is no longer treated as an unperformed withdrawal when the lane imports it or publishes its effect.

- The Codex driver guide attributed the shared pool writer to the wrong backend. Claude supplies the structured pool state. For host Codex account windows use `pool-state --backend codex LOOP`. Closes ``prob:docs:codex-driver-readme-names-pool-writer``.

### Changed

- Once migration and renewal are safe, a reviewed one-time import moves each Claude member's renewable source into loop-private custody, where selection and per-member usage readings govern dispatch. Keep the hold above. Host Claude and Codex loops that skip import retain their sign-ins. The first private dispatch changes the host `lane-pool.json` to schema 2 with `members` and `legacy`. A private capped-member refusal follows run-directory allocation, names that directory and carries `cause=pool-reading` so the loop can distinguish the prior reading from a tooling fault. A completed first-loop return moves the pool back to its registered host home.

- Codex now prints `RATE-LIMITED` instead of `FAILED` for a terminal usage stop (`spec:output:codex-lane-report`). The report keeps its field order. Compatibility: accept the new verdict at exit 1, check for partial work and keep the thread for resumption. Either boxed client can settle a limited round without a reply. Update readers of Claude’s revised diagnostic. Treat the quoted reset hint in `rate-limit.txt` as display text. A single recognized full window can supply a measured reset.

- Host runs now reuse the recorded model. For a new Codex run or the first resume of an older one, supply `-m MODEL`. Older Claude and Agy runs adopt the last observed model. Use `-m change:MODEL` to replace a selection or repair a damaged record. Drivers refuse a failed step-policy write before spawning. Report readers should allow the trailing model fields and shorter Claude session details. Custom backends now supply `Backend::model_source`.

### Added

- With `--lane` and `--log`, `driver-host` records the run and deadline before launching a detached host step. Named continuations reject reused steps before registration. The host checks the effective directory even when `--step-letter-sha256` precedes it in the ordinary form. Owners can take an investigated uncertain result by explicit confirmation. `superloop-lane waits` lists named host steps across restarts. Take an ended step with `seen` and remove it from the list with `close`. `superloop-lane wait` returns a batch for the loop, `later` renews a live check, and `waits LOOP --summary` gives the session its coverage line.

- [The security guide](https://github.com/coraxloop/superloop-tools/blob/main/SECURITY.md) explains when to report privately and what to leave out.

- The [contributing guide](https://github.com/coraxloop/superloop-tools/blob/main/CONTRIBUTING.md) explains how to report a fault, suggest a change or offer a fix and what replies to expect.

- The README explains how to judge a change first needed on another system and how tools find files and programs without guessing their paths.

- Library callers can look up an indexed approval by address without consuming it and record ordinary verdicts in a separate private stream.

- Read the plan and backlog beside the installed changelog to see what comes next and find reported problems by the words on screen. Search the installed backlog decisions by an old label to see what happened to it.

- If an interruption leaves you reconstructing which steps were running, start with `waits LOOP` for named host steps. The recovery design (``open:lanes:wait-and-step-recovery-design``) separates launch receipts from resuming the worker. Follow the remaining recovery work in the plan.

- Since 0.31.0, 74 work items entered the backlog and 292 left it. The ten chapters now group 311 remaining items by what can be settled together.

- Run `pool-state --backend codex LOOP` to see the last account windows saved by host Codex. After switching sign-ins, use only a reading from a step started after the switch. The default Claude JSON stays unchanged.

- Codex can select the newest listed model in a family once. Use `-m series:sol` on the host or `Model: series:sol` in a boxed letter (`--model series:sol` if omitted). A missing or invalid catalogue gives `model-catalogue`. No match or a tie at the newest version gives `model-series-unresolved`. Dispatch checks the cache again after a dry run. Later steps keep the literal across catalogue updates. Host reports include `model_catalogue_fetched_at` on selection. Boxed launches keep that evidence in the launch report. An older host driver treats a series record as damaged. Use `-m change:MODEL` to resume with a literal.

### Known limits

- A failed settings write can leave a prepared step unable to resume. The next resume fails with `MissingReport`. This remains open (`prob:lanelifecycle:recover-prepared-settings-publication-failure`). See ``prob:lifecycle:recover-prepared-settings-publication-failure``.
- After a completed first-loop pool return, a second import is unsupported. The settled host import journal and private pool records require a reviewed reset before another move.

## [0.31.0] - 2026-12-23

### Fixed

- A failed client process without a terminal turn event reports its observed status only after known causes (attempt wall, rate limit, capacity, driver signal and parent loss); stderr evidence is named when published, while the routine approval notice is excluded as a cause.

### Changed

- Compatibility: `RATE-LIMITED` and exhausted-capacity lines now carry `cause=rate-limit` and `cause=model-at-capacity`; `parent-loss` outranks a child signal; Agy lines add `denied_actions=N`. The cause appears once, after capacity and denied-action fields. After a capacity rejection, a driver error uses `cause=driver-error` and a forwarded stop uses `cause=driver-signal-SIGTERM` or `cause=driver-signal-SIGINT`. Classed refusals keep their `refusal=` token without a conflicting driver cause. A signal ending without a turn result now uses `cause=client-ended-without-turn-result client_status=signal-N` instead of `cause=child-signal-N`.

- Compatibility: The pre-custody GnuPG bridge refuses every call except version, help and configuration queries when its registered directory is absent, naming that directory and the default home; create the registered directory at mode 0700 and establish a fresh key there (`[ORCHESTRATION-alg:signing:establish-a-loop-signing-key]`), or carry only its signing subkey with owner authorization (`[ORCHESTRATION-alg:signing:migrate-loops-under-one-identity]`), setting aside the default directory only after a signature verifies.

- Select superloop-lint v0.33.0 for the tools build and checks. Compatibility: operations installs the 0.33.0 checker and selects it through `SUPERLOOP_LINTER_BINARY` before building.

- Count Agy result `denied_actions` beside the verdict; record the remaining Codex event and real Claude stream evidence as open work without inferring a count from worker prose.

## [0.30.1] - 2026-12-22

### Fixed

- Fix the ordinary Claude node wrapper's owner home, SSH configuration and one-route alias in its rendered file; preserve command-only calls for one-route homes and select only listed aliases in multi-route homes. Compatibility: the eleven ordinary homes move to the fixed-path wrapper on preparation, their `node-ssh COMMAND [ARG...]` call form is unchanged, and the sandbox exclusion and allow rule use the measured absolute `WRAPPER *` spelling; private entered homes still have no excluded command.

## [0.30.0] - 2026-12-22

### Added

- Compatibility: the entry's private `bind-custody` form gains `OWNER_HOME` and binds the pinned Claude and socat directories, the instance charter, and any present lane routes under the entered loop home. The binds are read-only, nosuid and nodev. A loop without node routes may still publish; the provider returns the copied charter's digest for the launch observation. The backend vector names the entered programs and records their expected SHA-256 values. Host publication hashes the bound Claude executable against the reviewed 2.1.355 digest in tools, independently of the boxed 2.1.318 installation record. A missing or changed executable refuses before the vendor process starts.
- Compatibility: `superloop ensure-roots` keeps a search-only ACL for the registered loop uid on its lane scratch root. An entered Claude step grants that uid access to its own workspace through held descriptors, removes the grant on controlled exit, and reconciles a crashed grant at the next launch. Inspect reports a crash-left grant without changing it. Existing workspaces containing hard-linked files or foreign-owned paths refuse until reconciled.
- Compatibility: the provider records a private lease through the helper's enforced call deadline; the helper writes an access-only worker file and acknowledges the digest it reads back under worker custody. A live lease refuses another issue or refresh, a mismatched or expired acknowledgement fails, and only the next issue or refresh clears an expired record. On a controlled acknowledgement failure, the helper restores the prior worker inode; its next publication reconciles a crash-left backup. Boxed Claude runtime and credential exercise gates remain closed while protected destination binding, pool-switch exclusion and the owner trial remain open. No boxed Claude cutover is authorized by this partial route. Operations: inspect a live or expired provider lease with the read-only `driver-credential lease-state` form or driver status before maintenance. A live lease keeps pool selection held. Reconcile the estate's pool scripts through the entry lock before permitting a switch; a read-only status check alone races with a switch. Do not treat synthetic lease and destination-digest tests as vendor acceptance, reload evidence or a reason to open the boxed gate.

### Changed

- Compatibility: installation of 0.30.0 changes the matching lane and entry binaries and their rendered Claude sandbox settings; renewable Claude source custody remains on each loop's existing route until operations explicitly cuts that loop over. The installed linter for checks is 0.32.0. The installed Claude and Codex harnesses still owe worker-originated crossing tests that check whether a non-secret entered-HOME stub stays unread. Operations: cut over operations' own loop first with its own moved sign-in. Measure projection acceptance, refresh of the moved source, revocation scope, sandbox denial inside entry and long-call reload. Hold admission at each session boundary, move active and resting members with the one-time move, reconcile pool scripts, keys and run-evidence readers with ADR 037, and retire host renewable copies only after each reader uses the private route. A copied member discovered with `cmp -s` needs a separate person-performed login; closed Claude runtime gates stay closed. At the first act, after setting the per-loop vector and marker and before any lane uses the home, check again whether `/etc/claude-code` exists (it was absent on the host on 2026-12-22). Try the non-secret entered-`HOME` stub with Bash `cat` and Read, a sandbox-bypass request, a workspace settings override, an ssh to the node from the entered client, and both an Edit-tool attempt and a sandboxed Bash append against each execution-home settings file. Any successful access, ssh or settings write fails cutover. Record UTC spans; rollback moves the current sign-in back to its source, including a copy rotated during the trial, restores the prior host selection, and removes the marker. The node `bwrap` fixture measures namespace startup and denial mechanics; signed-in client acceptance and reload remain vendor measurements.
- Compatibility: the driver entry interface moves from 1 to 4 in this release, through private preparation and inspection, protected host publication, and boxed lease issue and acknowledgement; install matching lane and entry binaries together. An older lane or entry refuses new boxed launches, including Codex. Claude source files must be regular, singly linked 0600 files; an existing hard link now refuses. Preparation alone does not activate private host launches: operations selects the private five-word vector in the owner-held per-loop `$HOME/.config/loops/<loop>/host-workers.toml` and writes the loop-owned 0600 `lanes/.claude-private-active` marker at the held session boundary before its own loop's first act; rollback removes the marker and restores the loop's previous host selection: it reinstates the previous per-loop host settings file, or removes the per-loop file when the loop had none.
- Compatibility: a per-loop `host-workers.toml`, when present, replaces the owner-wide host settings map for every backend of that loop; later owner-wide vector changes must also be applied to each per-loop file. An executed step's `backend-settings.json` gains a `backend` member identifying the selected backend.
- Compatibility: a legacy Claude host vector makes no new entry state query and launches as before. The private five-word host vector alone opts into the entry-mediated state query; operations selects the per-loop vector and writes the marker explicitly after preparing the source, then runs the signed-in first act on its own loop before releasing that loop.
- Select `superloop-lint` 0.32.0 for tools checks and reports. Compatibility: build and release checks require the installed 0.32.0 linter; reports use the version and digest printed by that run.

### Fixed

- Compatibility: every rendered Claude sandbox block now enables the sandbox and sets `failIfUnavailable: true`; preparation refuses an explicit false value, and inspection reports it. Private host settings additionally set `allowUnsandboxedCommands: false`, deny Edit and Write on both execution-home settings files, and load only execution-home user settings, excluding workspace settings. A missing Linux sandbox dependency therefore refuses a launch instead of allowing an unsandboxed Bash fallback. The entered launch additionally needs the reviewed pinned `socat` and the matching pinned Claude executable; deploy those before cutover.
- Confine the ordinary Claude home's node route to one fixed wrapper, with one matching sandbox `excludedCommands` entry and one ssh allow rule instead of a wildcard exclusion. Compatibility: preparation updates existing ordinary-home settings, so inspection reports settings drift until they are rendered again; private execution-home settings carry neither rule.
- Record the cause when a step ends early in its report. Compatibility: operations can now distinguish that cause in the step report.
- Give capture refusals their own class and name the refused input path. Compatibility: refusal records and diagnostics now expose the path and the capture class.
- Let a `ScheduleWakeup` stop pass the heartbeat hook before its arm check. Compatibility: a stop no longer requires or consumes an arm marker.
- Start Agy children with umask 0077 and a private runtime directory. Compatibility: new child files and runtime state are private to the launching account; operations should remeasure any workflow that expected group or other read access.

## [0.29.0] - 2026-12-21

### Added

- Add host-owned mode-0700 `tmp/session/` beneath each loop's temporary cache root for host session files. Ordinary entry and provisioning create or check it; inspection remains read-only. Compatibility: `superloop verify` reports status 3 for an existing loop missing the tier until its next ordinary entry or provisioning. Entry does not move files from `tmp/lanes/session/`; a correctly owned tier with another mode is corrected to 0700 without replacing its contents.

- Add a documented, ignored measurement B fixture with independently filed small and tenfold unrelated-history request stores, alternating four samples per store and reporting its build profiles. Request-lock release lines now carry `read_bytes`, `hashed_bytes`, `byte_overflow`, `owner_thread_cpu_ms` and `helper_cpu_ms:null`; helper-process CPU remains unavailable. Two thread observer functions in `request-core` and `execute-command` count digest submissions under a held request lock. This is fixture evidence, not an installed measurement command or live-node acceptance.

- Record workspace route receipt, node-start acknowledgement, terminal reception and final-frame write on the door's clock, with observed final-write attempts and successes. The node sends `started` after receiving `start` under workspace protocol 2. Workspace effects record the directly observed judgement wall; workspace `mediation_wall_seconds` is always null, while unobserved compute spans and final-write counts remain null. The reply uses the effect's observed walls.

- Select `superloop-lint` v0.28.1 for tools builds and checks. Compatibility: operations installs that linter before building; Meson admits only a checker whose embedded commit matches the selected revision, supplied through `SUPERLOOP_LINTER_BINARY`.

- Require a prepared Claude home for ordinary launch. Preparation creates the managed `CLAUDE.md` link to a nonempty, readable instance publication; launch refuses a missing, regular or foreign link with the remedy `prepare-signin-home --backend claude LOOP --dry-run`. Compatibility: retire every estate Claude `CLAUDE.md` copy map before preparing homes, including periodic and instance-install reapplication; then dry-run, review and apply preparation before launch. A map that writes through a managed link changes the publication. Preparation replaces an exact regular copy; remove a differing copy before retrying. `--charter` is refused for Claude. Claude launch now emits `refusal=claude-charter-source`, `refusal=claude-charter-link`, `refusal=claude-home-path`, `refusal=claude-home-owner-mode` and `refusal=claude-home-locked`. Derived read narrowing takes effect only when `sandbox.enabled` is true; preparation and drift output report a disabled sandbox but do not enable it. Absent `settings.json` is recreated with required read entries while preserving owner settings. Codex preparation refuses `AGENTS.override.md` as `codex-charter-override`; inspection errors use `codex-charter-override-inspection:<kind>`. Charter observation gains `override_path`, nullable `override_present` and `override_error_kind` in `backend-settings.json`.

- Require a paired install of the door service, boxed stub, box template and node runner for workspace protocol 2. A mixed pair refuses workspace requests; an older boxed stub can refuse a reply after output was delivered because it requires numeric final walls. Older record readers refuse the new optional `workspace_route`, `judgement_wall_seconds` and nullable completed-workspace walls. Retained runs receive the stub through the explicit repin step before their next round.

### Fixed

- Correct workspace `judgement_wall_ms`, which in 0.28.0 included execution: the commands-work reader now takes it only from `judgement_wall_seconds`. It is unavailable for older records and for learned, quick-rule, allow-alongside or otherwise unobserved judgements; workspace `mediation_wall_seconds` is always null for a recorded workspace effect and its reply. These values do not compare across 0.28.0 and 0.29.0.
- Write one final frame and one `door-request-end` line for each judged workspace request; 0.28.0 wrote both twice.

## [0.28.0] - 2026-12-21

### Added

- Deliver the instance publication to ordinary Agy homes through a managed `.gemini/AGENTS.md` link, and document the one-part installer render bound of 22,000 bytes. Compatibility: every ordinary Agy step now needs the instance publication installed and readable. Operations must check each Agy home and `.gemini` for caller ownership and no group or other write; a missing publication reports `agy-charter-source`, an unsafe home `agy-home-unsafe`, and an unsafe `.gemini` `agy-gemini-unsafe`. Before installing, operations must replace any regular file or directory at `<agy home>/.gemini/AGENTS.md`; the driver refuses that object with `agy-charter-link` and never removes it. No per-loop charter registration is owed.
- Record a bounded per-step charter observation or failure kind in `backend-settings.json` and session-start evidence, with a 16-hex byte handle, file identity, UTC time, driver package version and fresh or resume form; pure steps record exclusion, and boxed Codex records `not_observable_from_driver`. Compatibility: `backend-settings.json` gains `step_policy`; these are new record members, not proof of vendor loading. An Agy run from before mode recording whose successful prior step lacks `step_policy` settles FAILED with `refusal=agy-step-policy-missing` when first resumed, with the dead pid and cause in stderr evidence; a repeated resume proceeds as a new step; an ERROR result remains failed without that record. Reconstruction now reapplies the Agy stream policy, so a step previously settled `ok` can settle FAILED with a classed refusal.
- Record the boxed-production acceptance and dependency order in the backlog; this changes no installed door behavior.

### Changed

- Select `superloop-lint` v0.28.0 for tools builds and checks. Its regenerated label export adds that release's labels; `build-sync` reads imports through `normalized_imports()`, and Meson admits only a checker whose embedded commit is the selected revision. Compatibility: operations installs `superloop-lint` v0.28.0 before building tools 0.28.0; a 0.27.x checker stops the build and release suites. Build consumers supply the selected checker through `SUPERLOOP_LINTER_BINARY` and resolve the linter repository at its tagged commit.

### Fixed

- Skip processes that vanish during `loop-home`'s UID census, so retirement and migration quiescence do not refuse on their `ENOENT` or `ESRCH` reads.
- Name observed directory metadata when a door installation or repin preview refuses, and direct host-only door repinning to the owning host account. Compatibility: operators run a repin preview or apply from the owning host account outside `superloop enter`; no key enrollment or estate-map change is owed.
- Start Agy vendor and preflight children with umask 0022 so their new files exclude group and world write while retaining reads another account may need. Compatibility: the earlier Agy 1.6.1 sandboxed shell probe created a mode 0666 file with umask 0000; operations must remeasure the sandbox shell after this driver change because Agy may reset the child's mask.

## [0.27.1] - 2026-12-20

### Fixed

- Let agy `workspace-write` run commands inside agy's sandbox with `--mode auto --sandbox`; refuse a missing or different `init` permission mode; and fail a pure or non-pure terminal `SUCCESS` turn with denied actions but no settled message as `agy-denied-action-empty-result`. Denied action names remain in stderr evidence, including as a notice when the turn settles a message. Compatibility: no agy mode combines workspace edits with denied commands; callers needing command denial use pure mode without workspace access or another backend. Reads remain open to the host account's view. Operations installs the lane binary and entry together as usual, with no home, settings or map change; no other migration is owed.

## [0.27.0] - 2026-12-20

### Added

- Render one installation target from ordered `parts`, each with its own base and optional overlay. The combined UTF-8 output is size-bounded and checked for repeated labelled headings at any level; a differing existing regular destination retains its outgoing bytes in `.pre-deploy` before replacement.

### Changed

- Select `superloop-lint` v0.27.1 for tools builds and checks. Its allowance rows are typed, unused capacity refuses, and diagnostic records include labels; the tools' empty allowance table remains valid. Compatibility: build consumers supply the selected checker through `SUPERLOOP_LINTER_BINARY`, with all linter-repository dependencies resolved from its tag.

### Fixed

- Keep `CLAUDE_CONFIG_DIR` out of the `toolbox` client's inherited environment while passing it into the container explicitly, so a newly started container monitor does not retain the selected Claude home.

## [0.26.0] - 2026-12-20

### Changed

- Select `superloop-lint` v0.26.0 for tools builds and checks. Its command work is recorded as tracing spans; `ungoverned_activation` carries `policies`, `policy_import` carries `crateless`, and list-entry refusals name the entry more precisely. Compatibility: build consumers supply the checker through `SUPERLOOP_LINTER_BINARY` and resolve both linter-repository dependencies from the selected tag.
- Recheck a held launch artifact's bytes, owner, mode, size, inode, mtime, link count, path binding and extended attributes when only ctime changes. A filesystem without xattr support contributes an empty attribute set. Compatibility: package transactions that re-link an unchanged system library no longer refuse custody; changed bytes or custody still refuse.
- Define `settings_sha256` over the settings path, driver vector, backend map and host settings path. A changed host backend map changes the digest.
- Classify generated `docs/public-pack-provenance.toml` in a cut's public manifest, so the replayed archive's own manifest admits its generated member.
- Reconcile the door's serial request-store status, remaining work and operations observations in the design and backlog; no installed door behavior changes.

### Fixed

- Give the door retirement fixture a null stdin so a closed test runner descriptor cannot create a premature disconnect refusal.

## [0.25.0] - 2026-12-19

### Added

- Add explicit state-directory `run_in` and `record_panic_in` entry points to `session-core` while preserving the Claude hook's environment-selected state. Compatibility: Antigravity orchestration state uses its harness directory without changing Claude behavior.
- Add Antigravity `session-start` and `pre-invocation` hooks. `session-start` returns `{}`; accepted `PreInvocation` events inject the bounded rulebook or change notice for their checkpoint window and deliver turn-start mail presence even when orchestration is disabled. Compatibility: the private adapter gains two camelCase protojson subcommands and retains fail-open responses.

### Changed

- Retain only `.gemini/antigravity-cli/{conversations,brain}` in the Agy pure HOME across steps (removing every other entry and reseeding `settings.json`, the agent file, and `0400` authority at each step start); refuse encoded inputs above 191,580 bytes as `agy-input-too-large`; admit measured 1.6.1 alongside 1.6.0 in pure mode; and omit cumulative Agy `result.duration_seconds` from `terminal_result`. Classify `lane-lifecycle` child-input failures with backend refusal tokens in durable reports. Compatibility: pure 1.5.32 steps and oversized pure or non-pure prompts now refuse; unrecognized pure-HOME entries outside `.gemini/antigravity-cli/{conversations,brain}` are removed by allowlist cleanup instead of refusing; a reconstructed Agy step reports `wall=0s` (matching Codex), while ordinary completed steps report lifecycle-measured per-step wall. The Agy sign-in and stream refusal guidance is clarified.
- Place the door's eleven principles in worker contracts as the lasting measure for boxed work against an activated host worker; the other-ref, policy-republishing, audit-exit and workspace-confinement questions retain their own owners. The serial-speed requirement now states how to measure door-added time without treating missing splits as zero.
- Withdraw ``prob:lanes:non-boxed-worker-support-removed``: the tools ship activated host workers through `superloop driver-host` and host drivers, and the generic repository admits that form. The other home and custody work stays open.
- Retire the superseded one-file-per-row and archive-segment stages, ``prob:door:collection-journal-becomes-one-file-per-row`` and ``prob:door:collection-retires-terminal-rows-to-archive-segments``. Addressed integration and measurement remain at (`prob:door:a-request-commands-work-follows-its-change-and-not-the-collections-size`) and the serial build table (`tab:requeststore:serial-builds`); no installed speed improvement is claimed.

## [0.24.1] - 2026-12-18

### Fixed

- Match anchored Antigravity server-restart notices across any stopped subject (`[Notice] All your ` followed by a first sentence ending in ` have been stopped due to server restart`) so restarts while subagents are active clear armed timers before `Stop` evaluates. Compatibility: `sender=system` and bare restart headers naming subagents alongside or instead of background tasks now clear live timers; matching is scoped to the first sentence, and non-`system` senders and other stop causes remain excluded.

## [0.24.0] - 2026-12-18

### Added

- Add a host `agy` lane driver with durable NDJSON prompt input, isolated CLI home, stream result evidence and owner-side `driver-host` selection. Compatibility: boxed launch remains limited to its existing vendor backends, and host settings may now name `backend_argv.agy`.
- Add a private Antigravity Stop and PreToolUse scheduler guard using the shared session graph. Compatibility: registration is separate from installation; Antigravity decisions use camelCase protojson at exit zero.
- Export `superloop-machine-output`'s JSON diagnostic layer and resolved filter for caller-owned tracing registries. Compatibility: existing tracing initializers retain their filter precedence and JSON event output; the new signatures expose `tracing-subscriber` 0.3 `Layer`, `LookupSpan` and `EnvFilter`, requiring `tracing-subscriber` 0.3.23 or later, and a move to 0.4 would be breaking.

### Changed

- Compatibility: a Claude or Codex step that exits zero with a terminal error event now reports `exit=1` and `verdict=FAILED` (or `verdict=RATE-LIMITED` when a rejected Claude `rate_limit_event` precedes the terminal error) instead of `exit=0` and `verdict=ok`; this also applies to an over-budget step, which previously reported `exit=0` and `verdict=OVER-BUDGET`.
- Compatibility: box input now refuses `credential-mount` for a loop's Agy sign-in directory and `credential-image-input` for `jetski_state.pbtxt` and `antigravity-oauth-token*` files.
- Compatibility: configured `workers.toml` `driver_argv` refuses `agy` as a `--backend` selector; host `driver-host --backend agy` remains available as an override.
- Select Claude or Antigravity toggle state explicitly or from unambiguous harness environment markers, and label all toggle results. Compatibility: ambiguous automatic mutation now requires `--harness`; unlabelled toggle output is removed.
- Use the newest tool result in transcript order when a timer identifier repeats within the `session-core` heartbeat window. Compatibility: an earlier success followed by a later failure or cancellation on the same timer identifier now settles to the later outcome instead of staying armed, and a repeated success now measures the armed window from the later result.
- Pin Claude hook Stop block and violation reasons and PreToolUse refusal and off-warning messages to `superloop heartbeat off --harness claude` and `superloop heartbeat on --harness claude`. Compatibility: the pinned message bytes change to name the Claude harness explicitly.

## [0.23.1] - 2026-12-18

### Fixed

- Pin every dependency from the linter repository to its `v0.23.0` release and refuse a lock that mixes linter source commits. Fresh consumers now resolve the checker, Markdown writer and publication profile from the same signed release without a manual lock update.

## [0.23.0] - 2026-12-18

### Changed

- Select `superloop-lint` and `superloop-publication-profile` from the signed linter repository release `v0.23.0`, and keep tools declaration assertions in this tree. Tools builds and installs no linter; operations installs its separately signed release beside tools. Compatibility: tools gates, Meson checks and pack acceptance use the selected checker, and consumers of the publication profile resolve it from the linter repository. The linter and Markdown writer sources and the two linter specification documents live in that repository; tools imports the documents' labels for its citations.

## [0.22.0] - 2026-12-17

### Added

- Extract `superloop-source-identity` for Git checkout observation and explicit release verification with caller-declared overlay paths. The linter and installer consume it directly, and the shared projection tests an independent Git consumer. Compatibility: `superloop-cli-common::source_identity` is removed without a re-export; callers pass their overlay policy to the new crate.
- Check now reports bounded stage timings and actual-work counters in an identified JSON stderr observation, including refusals and tracing-disabled executions. The separation is governed by (`inv:output:observation-never-judges`) and (`inv:output:observation-stays-out-of-build-artifacts`). Compatibility: the new `observation` control kind has envelope schema 2 and a separate payload schema 1; existing kinds retain schema 1 and their bytes. Default INFO adds `stage_complete` diagnostics. Every command's usage error now ends with a second, `unadmitted` observation record. With `RUST_LOG=off`, a refused configuration now prints no refusal diagnostic after retirement of `--text`. Semantic reports and build stamps are unchanged; stderr readers must select JSON record kinds.

### Changed

- Retire `superloop-lint check --text` so configuration refusals use the JSON stderr contract. Compatibility: a caller passing `--text` now gets the usage error for an unknown argument.

### Fixed

- Refuse release tag expressions in Meson and install, and bind installed provenance to the verified checkout commit. Compatibility: an expression that resolves to a commit without naming an exact tag ref now refuses.

## [0.21.0] - 2026-12-15

### Added

- Set and preserve a configurable shared-container task limit in `superloop-runtime create`. Launches near the limit refuse with capacity evidence, and `status` reports usage and refusals. Compatibility: the default limit is 8,192 tasks; an existing higher or unlimited setting is retained.
- Extract `superloop-file-publication` for staged file and batch publication with explicit mode, link, replacement and interruption behavior. Compatibility: callers use its retained publication entry points and receive a working-directory read error instead of a relative fallback.
- Extract `superloop-machine-output` for machine JSON results and control records, with `ExitClass`, `EarlyExit`, `DebugArgs` and `emit_result`, diagnostic redaction, and a bounded panic publisher. Compatibility: tools callers use the new crate directly; the old `superloop-cli-common` output API is removed.
- Extract `superloop-publication-selection` for pure path selection, including `must_exist` presence, relocation-source collision diagnostics and `MustExistMissing` issues. The tools publication profile is a separate tier-1 package; checker verdict and stamp composition belongs to lint. Compatibility: the old `superloop-cli-common` public-set API is removed.
- Verify the shared publication on Rust 1.90.0 in the generated workspace and independent Git consumers, alongside the nightly and stable legs. Compatibility: the acceptance battery now requires the installed Rust 1.90.0 toolchain.
- Adopt mechanism-first shared-library eligibility (`crit:buildcontracts:shared-library-eligibility`) and the focused tier-0 package decision (`dec:sharedpublication:foundational-tier-placement`), closing ``open:build:foundational-shared-helper-crate-tier``; extract `superloop-byte-match` with direct lint and pack consumers and shared Git-consumer acceptance. Compatibility: the old `superloop-cli-common::burn_match` module is removed without a re-export; callers use the new crate.

### Changed

- Include Claude worktree transcripts in chat export, assign overlapping folders to the longest registered loop name, and preserve written order while interleaving sessions. Compatibility: older worktree conversations can move to later page addresses when first included.
- Declare `tracing` in shared-library packages only when they emit events or spans, removing it from `superloop-byte-match` and `superloop-test-support`. Compatibility: their published dependency closure no longer includes `tracing` through these packages; `superloop-execwrap` still depends on it.
- Make later shared-library content pushes the loop's signed release step after the first person-authorized push established the public repository. Compatibility: pack commands and shared ref shapes are unchanged; later releases no longer wait for a separate person's word, while signed tags, fast-forward branches, immutable published tags and public ref and signature read-back remain required.

### Fixed

- Keep unknown process evidence scoped to its affected work, defer that work without blocking other lanes, and retain unreadable desktop sessions. Compatibility: uncertain holders require inspection before their work can resume.
- Tolerate unreadable runtime task counts, start a stopped container before raising its lower limit, and name possible host limits in capacity diagnostics. Compatibility: an unreadable count alone permits launch.
- Preserve publication I/O errors in checker output and classify a failed working-directory lookup separately from aliased output paths. The session toggle and hook refuse an unknown working directory. Compatibility: these paths now report the underlying failure before writing project state.
- Refuse linter export and projection writes after mixed Python runtime reader observations, and keep both readers' evidence before returning a refusal. Compatibility: those commands leave existing output files unchanged on a mixed-reader failure.
- Refuse unknown or malformed process evidence during bound-root clearance, cache migration, lock recovery and ticket reaping, instead of treating an uncertain holder as dead. Compatibility: recovery can now defer where previous evidence was incomplete.
- Make linter citation-site and export terminal refusals return process exit 2, matching their records; they previously returned 1.
- Correct boundary-mode byte matching so a rejected candidate advances one byte while accepted matches remain non-overlapping. Compatibility: previously missed overlapping candidates may add linter census findings or change cut and replay leak-guard classifications and offsets; substring matching retains its behavior.
- Admit attributable profile and owner-reach findings through fingerprint allowances and show their finding codes, locations and counts in maintenance evidence. Compatibility: existing label fingerprints, list syntax and the report's shape are unchanged; attributable shared-profile and constant findings now move from `configuration.unattributed_findings` into their pair's `configuration.activations[].findings`. An unchanged repository that passed `check` continues to pass. Previously unrecognized rows for these policies are now audited against observations, while projection and assembly freshness rows and roster rows retain their unsupported diagnostics. Projection and repair behavior, and audit `clean`, are unchanged.
- Terminate `superloop-pack release --tag-message` with one LF before signing, so Git can verify a tag when the supplied text lacks a final newline. Compatibility: release override text keeps its internal bytes but now has exactly one final LF; unsigned `cut --tag-message` remains verbatim, and callers comparing release tag object IDs must use a new `--check` result.
- Preserve per-site outcomes when `superloop-lint fix --profile test` rejects a Python repair candidate: correct sites remain unchanged, local refusals keep their reasons, and tentative edits report the file's rejection cause with their own expected label without counting as changes. Compatibility: source selection, accepted Python syntax and command exit statuses are unchanged; rejected repair candidates now report already-correct sites as unchanged.

## [0.20.0] - 2026-12-11

### Added

- Let `superloop-pack release --bootstrap` create a signed first release from a pinned `development` commit while `main` is absent, creating both branches and the tag in one expected-absence transaction. Compatibility: later two-parent releases keep their command and ref behavior; first-release callers must explicitly select `--bootstrap` and pin `--expected-development`, and a present `main` or tag refuses instead of being replaced.

### Fixed

- Clarify that Meson does not install `superloop-run-report`, while operations builds the remote runner from the signed tools tag and installs it with provenance on compute nodes for `superloop-gate-submit`. Compatibility: documentation only; the build and installation routes are unchanged.

## [0.19.1] - 2026-12-11

### Fixed

- Publish executable runtime test fixtures through a separate reaped copy before the program under test starts them, removing a writable-inode race from release verification. Compatibility: test only; installed runtime exec behavior is unchanged.
- Separate the tools archive consumer into the installation `release` suite and the scoped projection, selected-toolchain and Git-consumer checks into `shared-release`; disable automatic Git GC and maintenance in the consumer fixture, since detached maintenance is a likely explanation for a loose object disappearing during a refusal clone, though it was not observed. Compatibility: the host installation release suite no longer needs the shared nightly and stable matrix or a registry index; the node whole-tree check still runs `shared-release`, which refuses missing selected toolchains or index access. `/dev/full` remains a character-device prerequisite wherever execwrap's tests run. Installed program behavior and projected shared source are unchanged.

## [0.19.0] - 2026-12-11

### Added

- Let `superloop-pack cut` project a scoped shared library from a `public-set` selection, with selected package members, a generated root Cargo manifest and a provenance member (``inv:buildcontracts:shared-source-projection``, ``inv:buildcontracts:shared-dependency-closure``). Compatibility: unscoped cuts and published source are unchanged; scoped cuts refuse symlinks, Cargo manifests outside selected members, path dependencies on unselected packages, and `--public-tag`.
- Check a scoped shared cut in the release consumer battery: repeated tree identity, source fidelity, closure refusals, emitted-tree lint, nightly and stable workspace builds and tests, and two independent stable Git consumers (``req:publictools:shared-support-is-verified``). Compatibility: release verification now needs the selected stable toolchain, `/dev/full` as a character device, cached registry resolution for generated workspaces, and a reachable registry index through network or configured mirror for the Git consumers; the installed programs and published source are unchanged.
- Author the shared selection, README, changelog and focused linter declarations in the tools tree, and exercise their projected tree in release acceptance; place the five accepted shared-publication statements at their lasting mints (``inv:buildcontracts:shared-source-projection``, ``inv:buildcontracts:shared-dependency-closure``, ``inv:publictools:signed-release-is-verified``, ``req:publictools:shared-support-is-verified``, ``rule:publictools:shared-publication-authority``). Compatibility: shared publication inputs and verification now use the real scoped manifest; no shared repository or release is created, and the tools' published source and installed programs are unchanged.

### Fixed

- Render no-context math and footnote input that the Markdown writer previously refused: collect definitions, choose spelling per complete top-level block, and validate the deferred run before writing. Compatibility: no public API or record change; the linter's formatter supplies footnote context and source ranges, so its output is unchanged. The source projection comes from the maintained writer fork at `d7ba1a59189cd13390d86f381f118a8dcea7e1ba`.
- Make `check` admit fingerprint allowances written by `burn --append` for policies whose fingerprints audit observes, up to each row's `maximum`; keep every finding visible with tolerated ones marked, and count excess failures in the verdict (``claim:report:fingerprint-allowances-apply-per-pair-in-report-order``, ``claim:control:label-debt-round-trips-through-the-check-fingerprint``). Compatibility: repositories whose only failures are covered allowances may change from exit 3 to exit 0; no previously passing repository becomes failing. JSON adds a total `tolerated` count, `configuration.activations[].tolerated`, and `findings[].tolerated` on admitted findings; `warnings` no longer counts an advisory finding an allowance admits.
- Let pack replay count only untolerated linter failures when checking its narrow pre-existing finding exception, and print the linter's tolerated count in verification evidence. Compatibility: older linter reports without the new fields still decode as zero tolerated; Rust callers matching every `CheckEvidence::Linter` field must account for its new `tolerated` field. The archive format is unchanged.
- Seed the release pack consumer fixture from the workspace lock used by the build, then resolve its own dependency graph offline without selecting newer index versions. Compatibility: test only; the fixture publishes no resolution and source archives still omit the workspace lockfile.

## [0.18.1] - 2026-12-10

### Fixed

- Pin the runtime container marker in the release harness and check both native and portal toolbox arguments, so the test passes in a container build toolbox. Compatibility: test only; installed behavior, interfaces and data formats are unchanged.

## [0.18.0] - 2026-12-10

### Added

- Record the ratified shared-publication invariants and adopted support and publication-authority statements in a design for a future generated source distribution. Compatibility: documentation only; the shared repository, projection and consumer route are not yet available (``rec:publictools:shared-library-publication-design``).
- Define shared-library eligibility by independent contract meaning, authority, dependency closure and testability, with eligible, ineligible and undetermined verdicts. Compatibility: documentation only; no package is added to a shared publication (``crit:buildcontracts:shared-library-eligibility``).

### Changed

- Put the signed tools release on the public forge before installation and use its tag on `main` as the installation source; the tag-before-install rule now requires signature verification (``alg:contributing:release``, ``rule:deployment:tag-before-install``). Compatibility: operations now starts installation from the published tag, verifies its signature, resolves its own dependency lock before Meson configuration, and records the tag, resolved lock and artifact digest together; a private merge and the maintainer's lock are no longer installation inputs.
- Use a host lane driver's carried absolute niceness as the runtime target instead of a runtime addition, so a missing driver marker does not trigger a second addition; `run-host` now requests the target before an agent starts through the portal (``dec:workercontracts:host-process-niceness``). Compatibility: configured backend vectors and stored records are unchanged; install host driver and runtime together for this behavior; a `run-host` started without a carried target or marker now makes the runtime's addition, in place and through the portal.
- State that the tagged `superloop-lint` copy is built only when `release_tag` is `v` followed by Meson's project version. Compatibility: no behaviour, selection or naming change (``docs/backlog.md:4306``).
- Direct the status-2 refusal for a missing host settings file in `superloop driver-host` to operations instead of the owner (``sec:loophome:driver-launch``). Compatibility: callers matching the old diagnostic text update it; the file's grammar, ownership and location are unchanged.

### Fixed

- Start `run-toolbox` directly through `toolbox run` when the runtime is on the host, while retaining the portal route from a container. Compatibility: the selected toolbox, declared forwarded environment words, priority words and agent arguments retain their recorded forms; a native host caller no longer requires `flatpak-spawn`; a Claude host step remains to be proven after installation.
- Add the licence-required change notice to the Markdown writer's modified source files. Compatibility: formatter behaviour, output and interface are unchanged; the published source of four files gains one comment line each.
- Correct the Markdown writer's README to identify its modified upstream source and local changes, and remove upstream crate installation and release instructions. Compatibility: documentation only; no behaviour, output or interface changes.
- Pair each Claude rate-limit window's utilization with its own reset when recording pool state and deciding a dispatch refusal. Compatibility: new `lane-pool.json` records include per-window readings; for seven-day events, its flat `utilization` and the value in `rate-limit.txt` are now the seven-day reading. The dispatch diagnostic can name a window other than the event's named window when that window has the latest qualifying reset. Older flat records remain readable as one window; a flat record that names a window other than `five_hour` is bounded to five hours after observation because it may hold a mixed pair, while an unnamed flat record retains its own reset. The threshold and override keep their existing behavior (``sec:claudelane:rate-limits``).

## [0.17.0] - 2026-12-08

### Fixed

- Scan lane-driver evidence inside the namespace-root cache migration receiver, so loop-owned mode-0700 run directories remain measurable without executing a helper there. Compatibility: previews now work for loops with boxed or retained runs, and dry runs report runs scanned, loop-owned runs scanned, lane drivers and loop-UID processes (``tab:workercontracts:namespace-anchor-callers``). As the receiver reads loop-controlled files, `superloop-lane bound-roots` now gives named refusals for a FIFO lock, a lock over 4 KiB, a `bound-roots.json` over 1 MiB, or a symlinked lock or record; these prevent hangs, link traversal and reads without a size bound. Known regression in 0.17.0: a run directory that its owner can search but not list is refused, although 0.16.0 measured that run through its lock files by path (`prob:lanes:bound-roots-searches-unlisted-runs`).

### Added

- Place host lane scratch beneath checked owner-controlled cache junctions, and add `superloop migrate-cache NAME --dry-run` with digest-bound `--expect-digest HEX` and a recoverable stage. The namespace-root receiver checks lane-driver evidence and counts loop-UID processes before any rename without running an executable. Compatibility: existing loops require a quiescent migration; `XDG_CACHE_HOME` moves to `<loop>/cache/` and entry `TMPDIR` to `<loop>/tmp/files/`. An unmigrated loop's `verify` refuses at status 4, while a migrated loop with an absent scratch leaf can report status 3 until entry creates it. Today's lane workspaces remain where they are (``tab:workercontracts:loop-roots``).
- Add a strict, bounded read of the version-one conversion phase record through a held deployment directory, keeping absent, invalid and interrupted records distinct, and extend the pure report shape with no-conversion and early entry-failure results that need no invented observation time. Compatibility: no installed command reads or writes this record yet; source evidence and phase progression remain with their owners (``sec:superlooplane:conversion-phase-record-proposal``).
- Add a one-attempt store-selection observation for status callers, distinguishing publication contention from checked absence and retaining typed refusals for unsafe or damaged evidence. Compatibility: no installed status route calls it, and installation retirement keeps its existing reference read (``def:requeststore:program-selection``).
- Retain the checked inventory file and held retained-root and wrapper directories in the installer's admission pin result. Package callers can take these owned capabilities with the executable pins; the current selection type still accepts only the executable pins. Compatibility: no installed participant route or child handoff changes (``def:requeststore:program-selection``).
- Add a pure, versioned conversion report model for agreed operator outcomes, observation instants, conclusiveness and the guarded preview token, and document the coordinator interface and remaining phase agreement. Compatibility: no installed command calls the model or changes a store or participant route (``sec:superlooplane:store-conversion-coordinator-proposal``).
- Connect retained installation evidence to the selection maintenance guard and its typed release failure, and expose an admission resolver that pins only executable files required by complete fixed invocation vectors. Compatibility: no installed participant route calls this resolver yet; maintenance still verifies the full retained closure (``def:requeststore:program-selection``).
- Add installer package pinning of a selected retained set's checked inventory and executable handles without an installation lock or per-admission payload hash. Complete path-and-argument vectors remain distinct when program paths repeat; a path-only lookup refuses ambiguity. Compatibility: no installed participant route calls this package operation yet (``def:requeststore:program-selection``).
- Add a callable retained-set preparation operation for package callers already holding installation maintenance: it checks full bytes and declared runtime prerequisites for each requested set, keeps their evidence separate, and lends a descriptor view only to the same guard acquisition. A released or replaced guard cannot reuse it. Compatibility: no dispatcher form or selection route changes (``def:requeststore:program-selection``).
- Add guarded retained installation verification through `superloop-install retained-install-verify`, with exact expected references, injectable runtime prerequisite checks and a current report. Production verification conservatively refuses unrecognized descriptions. Compatibility: `retained-verify` remains read-only and unchanged (``def:requeststore:program-selection``).
- Record the source routes for all five store-selection participant categories, their owning packages and source locators, the reproducible searches and the inspected landing parent. Compatibility: documentation only; the census claims no live harness registration or selected admission (``tab:requeststore:program-selection-participants``).
- Add a checked, bounded lifetime-lease wait independent of a published exclusion, so maintenance can drain admitted users while leaving a damaged selection copy untouched. Compatibility: no installed route uses this operation yet (``inv:requeststore:program-selection-lock-order``, ``inv:requeststore:selection-lifetime-exclusion``).
- Expose the owner-wide selection directory establishment through `superloop-install selection-root-establish`, using the entry's HOME validation and reporting created or already-valid custody without changing store selections or registrations. Compatibility: no existing command form changes (``def:requeststore:program-selection``).
- Add callable permission-owner transactions for filing, triage, review, adjudication and one consuming approval. They check named current rows or the ordered approval prefix, retain registered-orchestrator authority, stage request evidence and memberships together, and record an operation outcome for a lost-reply retry. Compatibility: installed helper selectors and production dispatch still use the unchanged collection; these paths have no live caller yet (``tab:requeststore:serial-builds``).
- Add package-level installation custody for retained sets: a held guard rechecks the named root and lock identities before staging reports, and an owner-side function establishes the shared selection directory with private ancestors and an owner-owned mode-0755 leaf. Compatibility: no dispatcher command, runtime-prerequisite verdict or selection publication is added (``def:requeststore:program-selection``, ``alg:requeststore:program-selection``).
- Expose read-only retained-set listing and full byte verification through `superloop-install`. Listing keeps damaged and incomplete candidates visible; verification checks a named wrapper against its carried inventory without granting installation, selection or retirement eligibility. Compatibility: existing installation and retirement forms are unchanged (``def:requeststore:program-selection``, ``alg:requeststore:program-selection``).
- Add the neutral schema-two policy reader in `execute-command`: from retained snapshot bytes, an independently authenticated loop, UID and registered root, the exact learned key and an object-reading capability, it refuses a malformed, noncanonical or differently bound snapshot before any object read, telling a binding mismatch from damaged shape, then requests the manifest and, only when it names the key, the one selected group, each by full digest, kind and byte bound, bounding the manifest's key bytes at 4 MiB and checking each citation by the record's rule (at most 160 bytes, nonblank under the existing text validation, bytes unchanged), and returns a checked group, a verified absent key, or an unavailable projection or object with its read cause or typed validation fault. Compatibility: nothing calls it in production; the installed schema-one snapshot reader and its callers are unchanged, and no stored form changes (``alg:requeststore:serial-policy-export``).
- Define a callable addressed request query under registered custody: named current, body and result rows, and bounded pending, run-member and single-request history pages use supplied domain validators and selection-bound opaque continuations. Compatibility: installed helper selectors and production dispatch still use the unchanged collection; this query neither initializes nor converts a store and makes no speed claim (``tab:requeststore:serial-builds``).
- Add checked selection admission, explicit descendant lease handoff, bounded exclusion, excluded-candidate publication bound to activation, saved-set references, and recovery from the conversion record after an exclusive lifetime-lease drain and fresh checks of the guard, authority and observed document in `loop-home`. Each store format selects its exact root: the legacy format the registered root and the serial format its `store` child. First exclusion of an existing selection keeps its format, root and set until admitted users drain. Admission tries both of its locks without waiting and reports contention as `program-selection-busy`, apart from a checked exclusion, only after releasing any lease it took. A timeout leaves exclusion durable and reports its own class; a repeated exclusion names its recorded maintenance and points to resume or recovery; maintenance refusals retain typed public causes, including the failed precondition and safe next action; maintenance publication locks and the exclusive lifetime lease are released by an explicit fallible unlock, and a failed release reports `program-selection-release-failed` with its lock role and operating-system cause, any earlier refusal and any completed publication; a never-handed shared lease explicitly unlocks at completion while a handed lease remains until last close; references are empty only when both the selection and its publication lock are confirmed absent; and a return without an earlier selection leaves new dispatch inactive. Compatibility: no production route calls this API yet, and existing store formats and commands retain their behavior while retained installation and participant adapters are built (``def:requeststore:program-selection``, ``alg:requeststore:program-selection``).
- Add a library preparation operation that stages a retained program set as a four-member wrapper: it checks a complete staged closure against its independently reviewed inventory, copies and verifies it in a private sibling, and publishes the exact reviewed inventory, a canonical set descriptor, an immutable staging report and the checked payload by no-replace rename beside earlier sets under a bounded installation maintenance lock. The inventory digest covers the reviewed file bytes and the domain-framed descriptor digest names the set; a repeated call verifies the existing wrapper without replacing it, and the staging report records verified bytes and unverified runtime prerequisites. Compatibility: no command, selection, registration or store changes, staging grants no installed or selected status, and nothing calls it yet (``def:requeststore:program-selection``, ``alg:requeststore:program-selection``).
- Offer each request-model collection transition on one validated current request: marking for review, a triage decision, adjudication against the latest review, waiter departure, and service claim and completion, plus an indexed review that needs only the prior review and the caller's identity lookup in the batch that records it; `Request::validate` is public so a caller can check the row it holds. Compatibility: the collection path runs through these same transitions with unchanged results and refusals; no stored format, helper selector or production dispatch changes (``tab:requeststore:serial-builds``).
- Add the checked per-store program-selection document reader in `loop-home`: the validated owner HOME fixes one shared selection directory independently of registry overrides, a validated registry row and held registered root bind each store, and version-one selection metadata has a fixed canonical full checksum and held no-follow custody checks. The deployment owner establishes the directory; an ordinary read refuses its absence without creating it. Compatibility: no installed route reads a selection yet; existing store commands and formats keep their behavior while admission and publication are completed (``def:requeststore:program-selection``).
- Add `superloop driver-host` for owner-side host worker starts and continuations. It reads the registered loop's `driver_argv` and `runs_root` from the loop's settings and the selected backend vector from the owner host file, requires the effective runs root, including a continuation's run-directory parent, to identify exactly that loop's registry row, and executes the configured durable driver as the invoking owner with the loop's owner-side vendor home and both settings sources named in its evidence. Unsafe or malformed sources, an incompatible driver vector and conflicting session words refuse before a child starts; the entry and the durable driver share one interpretation of driver options and the effective root, and the driver refuses settings evidence whose `host_settings_path` is not an absolute path. Compatibility: existing direct and boxed launch forms keep their behaviour, and this is the first command that reads the owner host file. An owner adopting it needs `runs_root` and a consolidated `driver_argv` in the loop's settings, the selected backend in the host file and the loop's owner-side vendor home; workers it starts share the owner's identity. Rolling back to a `superloop` without this command removes it, so a rollback must also restore a usable launch route and its reviewed settings (``dec:publictools:host-worker-launch``).

### Changed

- Document the ordered tools release procedure, route the public versioning section to its number test, and make the pack guide number a corrective release by that test (``alg:contributing:release``, ``sec:publictools:versioning``, ``sec:publicpack:release``). Compatibility: documentation only; release command behaviour and installed programs are unchanged.
- Record the linter maintainers' authorship and review of the linter and its adopted Markdown writer, the tools' integration gates, the nightly-mend and declaration-pinning test exceptions, and the next landing and release path (``dec:contributing:linter-path-ownership``).
- Explain Python test selection, labels and docstring placement in the linter README, help and findings, and repair safe Python docstring shapes with `fix --profile test` while refusing unsupported shapes with a manual recipe. Compatibility: when a selected Python reader cannot start, lacks a required capability or breaks its protocol, `check`, `project` and `fix --profile test` now refuse with status 1 before publishing, where a missing interpreter produced a `source_parse_failure` finding with status 3; `report`, `coverage`, `export` and `citation-sites` now refuse with status 1 where they exited 0 with Python silently omitted, including an incomplete export. A per-file reader failure other than a corpus syntax error also moves from status 3 to status 1. Genuine corpus syntax errors remain `source_parse_failure` findings with status 3. Python finding text changes while finding codes, serialized fields and allowance fingerprints stay unchanged. `fix --profile test` now edits the named safe shapes and leaves a correct site untouched, where it formerly refused all Python sites; it requires `python3` only when its active test-profile sources include Python. No Python read means no runtime member or interpreter prerequisite. Which files the label graph reads, their derived labels and their `integration` class do not change (``sec:indexlinter:python-test-reading``, ``[SUPERLOOPLINT-rule:lintcontracts:verdicts]``, ``spec:output:linter-build-identity``).
- Update the serial request-store design to distinguish the landed engine from domain recovery and installed service, divide integration into owner-scoped cuts, and require conversion to preserve source filing associations independently of candidate consistency. Specify matched-program continuity until each store’s window, one retained program-set selection per store with contained store roots and an owner-derived shared selection directory, dispatch establishment and conversion in one previously rehearsed window per store, activation recovery governed by the conversion record with a checked selection copy and repair under existing deployment custody, staged request and retirement integration with commit-boundary review-identity agreement, explicit predecessor reads, provenance-based classification and key-handle diagnostics for committed current/history faults and refusal of review clearing or identity rebinding, engine-owned byte totals and one explicit initializer shared by conversion and fixtures, private custody-owner readership for addressed questions with retained door and gateway answer restrictions, resumed-conversion verification, the schema-two public-policy snapshot and admitted selected-group reader contract with separate reader and adapter witnesses, transaction-local approval selection, bounded scoped-index reads, complete mutation-local membership inspection and leftmost-pending status reads, zero shape placeholders for engine-derived totals, unavailable-learned verdict evidence and refusal to hide damaged learned sources as unavailable publications, retained-set metadata and exact inventory/descriptor bindings, read-only verification, staging versus installation, guard evidence and lock phases, complete retirement-reference accounting with a saved-return witness, checkable inspected-tree census stamps with optional matching development-history commits, program-selection lock-order and lifetime-exclusion invariants with recovery obligations and focused witnesses, nonblocking admission contention distinct from exclusion, explicit release of non-handed locks and never-handed shared leases with reported release failures, irreversible handoff marking and conservative shared descendant leases, operator listing/verification, explicit runtime-prerequisite checks in the observed execution context with reviewed production recognizers, shared entry/installer home validation and fallible guard release, and installation-verification reports with expected-reference provenance, idempotent shared-directory establishment commands and actionable refusals, and the source-citation correction boundary, the approval callable-form boundary, escalation binding and commit-checked disposition/consumption agreement with candidate-current reads, legacy append limits and located census evidence, public-object custody and adapter fault-mapping obligations with typed unsafe-custody refusals before judgement, metadata-before-content checks, explicit refusal when custody cannot be established, existing public-object writer bounds and custody-failure precedence over later absence with typed observed/unestablished causes preserved to the command boundary and distinct bounded details replacing the combined refusal text, publisher re-establishment of absent object directories, and distinct unavailable causes for absent object directories and post-check access denial, common public citation validation, inherited admission and excluded-candidate transitions, a new attempt after verified return and meaningful maintenance refusal classes, and whole-door measurement obligations (``rec:requeststore:serial-design``, ``alg:requeststore:serial-policy-export``, ``alg:requeststore:serial-conversion``, ``req:requeststore:unconverted-store-matched-programs``, ``dec:requeststore:per-store-program-selection``, ``open:requeststore:program-selection-authority``). Compatibility: documentation only; production dispatch and stored formats are unchanged.
- Place the host-launch design's shared argument and effective-root interpretation in the tier-0 common command crate, keeping the tier-1 entry dispatcher and settings owner in place. Clarify the common crate’s documented scope and the interpreter’s placement condition, name the downward edges, implementation relocation and its completion check, and require design descriptions of new internal edges to name both tiers (``dec:publictools:host-worker-launch``). Compatibility: documentation only; no crate tier, dependency, installed command or launch behaviour changes in this revision.
- Add the request-core serial store substrate on exactly redb 5.0.0, the measured release: checked addressed rows, whole-batch mutations whose request, index, counter and charge changes are checked before commit, bounded one-snapshot reads, read diagnostics that include direct row and opening metadata reads, a commit-lock wait bounded by the caller's deadline and nonzero polling interval, one explicit empty-store initializer shared by conversion and disposable fixtures, which selects a fresh store identity, writes the checked initial rows and refuses an existing or partial store without replacing it, and a review-identity agreement at commit: a new review must be bound in the same batch to the first history event that introduces it, and a batch that clears a recorded review, changes a review under its identifier or reuses an identity refuses whole; named writes discard a proposed ``logical_bytes`` total and the engine derives request, history, run and class totals from the transaction's changed entries, with owned request and run totals prepared for an owner's admission check and invalidated by a later charge-affecting write; raise the workspace Rust minimum to 1.90 for redb's selected profile (``dec:requeststore:serial-engine``, ``alg:requeststore:serial-engine-open``, ``def:requeststore:serial-store``, ``alg:requeststore:serial-commit``). Compatibility: no installed request caller or stored format changes, and the initializer checks custody but not its caller's conversion exclusion, which stays with the conversion owner; builders and downstream source consumers now need Rust 1.90 or later and exactly redb 5.0.0 until a newer release is reviewed, while the workspace continues to track current nightly.
- Refuse a serial request-store batch that changes a filed request's run, checking that before the batch's other agreements so the refusal names its cause, and check its retained membership and newly appended history before commit; these run and pending-membership refusals name the request (``inv:requeststore:filing-run-is-immutable``). Compatibility: this engine slice has no installed caller or stored-format change; a future caller that attempts to reassign a retained request must file a new identity instead.

### Fixed

- Keep ordinary and displayed code-span words in heading titles and recognized opening bold-run names, and make label export refuse rows its reader would reject, naming each label, file and defect. A bold run whose first word is in code font opens no head. Compatibility: an exported `head` can gain previously omitted words, changing a consumer's committed registry; a mint whose bold run no longer opens a head can instead export its whole source line as `head`; and an export whose selected row has an empty head now fails with status 1 and writes nothing. Code-span words now take part in head judgement: a non-`sec` division or recognized bold head can gain or lose `uncatalogued_head` or `misclassified_head`, while a document title still validates as `Document`. Code font before a bold run, or as its first word even with a plain environment word after it, prevents a head: with a mint, `headless_mint` can appear; without one, `mintless_head` can clear. A bold run beneath a heading that starts in code font no longer names that heading, which is judged under its own title. A run whose code word itself is the environment word retains its prior verdict with or without a mint. `labels.outlines-conform` follows the changed set of heads. A middle dot inside a heading's code span now cuts its name at that dot. Finding codes and the registry format are unchanged (``sec:indexlinter:writing-a-label-in-prose``, ``sec:indexlinter:head-policy``, ``sec:indexlinter:area-head``, ``sec:indexlinter:area-registry``).
- Keep a stopped learned-index rebuild and a live request write within the 65,536-byte history bound. At 65,537 bytes the rebuild retains canonical custody and publishes a named capacity outcome; status reports the history limit and lookup reports capacity rather than damaged-index rebuild advice. Compatibility: a live write previously published an oversized index that the next reader called damaged; it now commits the request and publishes the named unavailable-capacity index in the same write, so callers see a capacity miss without rebuilding unchanged custody (``rule:requeststore:serial-auxiliary-state``).
- Distinguish a lost installation-guard binding from mismatched prepared evidence with a typed prepared-view refusal, so selection publication reports an invalid guard without rereading it after a view failure. The admission fixture now states whether permission bits or only its file-open hook proved unrelated data was skipped. Compatibility: package callers of prepared-view accessors receive `PreparedViewFailure` in place of a string error; no installed participant calls this adapter yet (``def:requeststore:program-selection``).
- Let a verified return to original routes begin a distinct excluded maintenance attempt under the existing exclusive lifetime lease, with an exact predecessor and conversion-record check; add a witness that missing or damaged selection still refuses during lease contention, and name return's next revision. Compatibility: no installed route uses this selection API yet; the old exclusion remains durable until the checked replacement (``alg:requeststore:program-selection``).
- Keep a retained installation verification refusal's original phase and cause when guard release also fails, and report release role, operating-system causes and completed phase separately. Failed and unsupported prerequisite checks now have distinct phases, a damaged closure directs deployment maintenance, and an unknown descriptor format refuses installation verification. Staging still accepts a reviewed nonempty format name. Compatibility: command forms and successful output status are unchanged; machine readers of failed reports must handle `prerequisite-failed` or `prerequisite-unsupported` in place of `prerequisites`, the new `guard-check`, `descriptor-format` and `prerequisite-observation` phases, and the added `completed_phase` and `release_failure` fields (``def:requeststore:program-selection``).
- Preserve an installation-maintenance descriptor-close error alongside the unlock error, earlier refusal and completed publication in the selection release failure. Compatibility: no installed route uses this selection API yet; the refusal class and lock role are unchanged (``def:requeststore:program-selection``).
- Close the local installation-lock descriptor after a failed unlock without invoking the lock destructor, carry a typed lock role and operating-system cause, and report staging's actual last completed step. Selection-directory establishment now distinguishes invalid HOME from unsafe custody without parsing error text. Compatibility: command forms and successful output are unchanged (``def:requeststore:program-selection``).
- Report an installation-maintenance unlock failure as an error instead of a lock-destructor panic, preserving an earlier staging refusal and naming the completed phase; a staged report is not a successful installation check (``def:requeststore:program-selection``).
- Distinguish active admission from another maintenance record in selection resume and activation refusals, and expose requested and published record identities separately in typed maintenance conflicts. Equal requested and published records now explicitly mean the caller's own exclusion is durable, and the repeated-exclusion detail says so. Compatibility: no installed route uses this API yet; later callers can inspect the fields without parsing diagnostic text (``alg:requeststore:program-selection``).
- Distinguish a mismatched recovery observation from intervening selection bytes, return a non-waitable recovery result while the caller holds lifetime exclusive, and pin the absence of a missing stable lock. Compatibility: no installed route uses this API yet; a later installer can branch on the new typed precondition and cannot wait against its own lease (``alg:requeststore:program-selection``).
- Name a present but unusable retained wrapper and its failed check in verification refusals, with deployment-maintenance guidance; make the damaged-row witness check the candidate and cause. Compatibility: retained inspection forms and status codes are unchanged (``def:requeststore:program-selection``).
- Make retained-set verification distinguish malformed and absent set references and direct the operator to listing; strengthen the restrictive-umask witness and dispatcher checks for damaged candidates. Compatibility: the read-only commands keep their existing forms and exit statuses (``def:requeststore:program-selection``).
- Classify a serial store's committed current-row/history disagreement or missing committed tip as `request-store-integrity`, with the failed check, table and encoded-key handle; keep disagreement caused by a proposed current row as `request-store-conflict`. Compatibility: callers should route a stored-state fault for custody examination rather than retrying it as a rejected batch; no installed caller or stored format changes (``inv:requeststore:stored-object-integrity``).
- Name the retirement route in `plan-read` when a saved boxed plan differs only by the missing priority marker selector and its matching box-gate hash. Other mismatches keep their present guidance. Compatibility: plan acceptance is unchanged; settle and harvest such an older run, retire it, then start a fresh boxed run for further work (``dec:workercontracts:host-process-niceness``).

## [0.16.0] - 2026-12-04

### Added

- Read owner-wide host backend vectors from `~/.config/loops/host-workers.toml` through the entry's settings custody checks, keeping loop driver settings and host backend evidence separately named. An explicit complete host file may be selected for a fixture or exceptional launch. Compatibility: no command reads the file yet, so nothing changes for an installation; the loop's image backend vectors and existing single-source evidence remain unchanged (``dec:publictools:host-worker-launch``).

### Fixed

- Set a covered worker's host-selected niceness inside an existing Codex runtime container or Claude toolbox before its agent starts, and carry a checked chain marker when one is available; `superloop run-bridge gh` requests its caller's niceness inside its toolbox the same way. An engine exec can start from the container monitor at niceness 0 even when its client stands at 10, as measured for the Codex runtime container; the toolbox routes rest on the same engine path and were not measured. `superloop-runtime run-host` is unchanged and makes no addition of its own. Compatibility: install the updated `superloop-runtime` and `superloop` programs; a newly started worker takes the corrected priority, while an already-running worker keeps its current priority. An adjustment failure, including a container or toolbox without `renice`, is reported and does not stop work (``dec:workercontracts:host-process-niceness``).
- Let direct host-form lane driver starts and resumes establish host niceness before their backend work begins. The driver selects the loop from its effective registered runs root, including the default and the parent of `-d` on resume; a box's planned environment selects any checked launch marker by name. Boxed and unresolved drivers follow a marker only when their actual niceness supports it; an unresolved driver without one reports why it takes the unnamed addition. Compatibility: finish in-flight boxed rounds before installing the updated lane program. A boxed run whose plan an earlier release saved has no marker selector in its saved vector, so further work on it refuses: a further round, that round's dry run and a door repin as `plan-read` (`protected plan differs from the current pinned plan`, with `box_gate` and `runtime_argv` among the differing keys; the reconciliation it suggests does not apply), a helper attempt crossing the installation as `helper-pin` with that line, and its repair and exercise as `box-gate` (`runtime option prefix differs from the permitted plan`). Settling, harvesting and retiring it remain available: settle and harvest it as usual, retire it, and start a fresh boxed run for further work. Existing driver arguments remain valid, and a caller that still prefixes `nice` keeps that higher starting niceness under the additive rule (``dec:workercontracts:host-process-niceness``).

### Changed

- Fix the filing association for each retained request identity while preserving the domain-specific meaning of ``run`` (``inv:requeststore:filing-run-is-immutable``). Specify the substrate's whole-batch refusal, membership and charge checks and their acceptance case (`sec:requeststore:fixed-filing-association`). Compatibility: design text only; the engine does not yet enforce this run-change refusal, and no stored state or running behaviour changes.
- Record the host-worker entry design: one owner-run command supplies validated settings to the durable driver, reads host backend vectors from one owner-wide file separately from per-loop image programs, records both settings sources, derives repeated paths and keeps the existing detached-launch arrangement (``dec:publictools:host-worker-launch``). Compatibility: design only; no command or host settings file is implemented, the loop-settings grammar and installed launch lines are unchanged, and predecessor programs remain until the coordinated migration is complete.
- Bound the heartbeat guard's stop-time transcript search to the current user turn and wakeup evidence, at most 16 MiB. If that bound is exhausted before either is established, the stop is allowed, its distinct limit failure is logged, and the person receives a `systemMessage` on each affected stop; the message does not claim a lapse. Compatibility: stored numeric turn counts and warnings, including marker `0`, reset when the guard first uses byte-position markers; the next state write records the new form, and a rollback resets it again.
- Derive checked private request-store objects from the principle against silent accidental corruption and the axiom of reasonable checks (``ax:publictools:reasonable-checks``, ``prin:publictools:no-silent-accidental-corruption``, ``inv:requeststore:stored-object-integrity``). Define the store identity, keys, values, initialization, byte accounting, command-bound retry evidence, checksum framing, atomic writes, diagnostic refusal and limits; distinguish checksums from authenticated bindings (``def:digests:stored-checksum``). Compatibility: documentation only; existing state is answerable to the principle but is not audited or changed, installed callers and dependencies are unchanged, and the engine probe did not measure the checksum envelope.
- Have the private request helper answer named, pending and purpose-selected questions and return only affected rows from a scoped atomic change. The door, operator commands and gateway no longer carry or decode the unrestricted collection on each pass; the helper still reads and validates the whole stored file once per call and commits a whole snapshot, so this is a transport saving rather than a whole-request speed promise. Compatibility: finish in-flight requests, stop door and gateway services while door loops are idle, and install the matching helper, lane and gateway programs together in one window (``rule:requeststore:helper-interface-stage``). Before starting gateways, take each door through its preview, install, zero-change preview, restart, run repinning and verification sequence (``rule:superlooplane:door-rebuild-rollout``, ``alg:superlooplane:door-rollout-sequence``); an older lane or gateway program is refused by the new helper, and the new programs by an older helper. The stored collection format and the successful command outputs are unchanged. A named row that another writer changed now refuses as ``requests-conflict``, an uncertain commit reports ``requests-commit-uncertain``, and a changing command no longer imports live door rows that it does not address.
- Adopt the serial request-store design: independently addressed records and indexes, one transaction owner over redb 5.0.0, atomic batches, bounded read scopes, explicit maintenance, separately bound readable policy, notification waiting and one excluded conversion (``rec:requeststore:serial-design``). Retain identities, evidence and retry outcomes without a lifetime evidence ceiling; use maintained summaries for ordinary status and explicit queries for details. State the costs of shared storage, mixed-moment list pages, writer exclusion for consistent exports and no return to old writers after changing work. Compatibility: approved design, not an installed service; all nine engine probe cases were rerun at two sizes and their manifests name one worker and one controller binary, while whole-request performance and power loss remain unmeasured.
- Specify the independently buildable helper interface, content-preimage tokens, scoped answers and atomic bulk path (``rule:requeststore:helper-interface-stage``, ``def:requeststore:helper-preimage-token``, ``rule:requeststore:helper-bulk-stage``). Remove the unchanged-format collection ceiling in a separate release after that helper stage replaces the two-image transport, retaining separate input and live-work bounds (``dec:requeststore:unchanged-format-ceiling``). Compatibility: no installed protocol or storage change in this documentation; the helper and its callers cross in one coordinated release, the installed collection checks remain until the subsequent release or conversion, and the unchanged format still reads whole history.
- State the time principle’s allowances for administrative sets and reasonable standard work, and require ceilings to have a stated purpose and justified size and exhaustion consequence (``prin:publictools:time-independent-of-what-grows-through-use``, ``prin:publictools:ceilings-have-a-stated-purpose``). Compatibility: existing limits are answerable to these principles; this change neither audits nor removes them implicitly.

## [0.15.1] - 2026-12-02

### Fixed

- Apply a loop's host niceness in the entry's relay on the host side, after any desktop portal crossing and before the container engine starts, so a command entered from a desktop session's own shell runs at the loop's value and its marker names the niceness actually applied; ordinary entry, the GnuPG and SSH bridges, driver launch, provision and `verify` share that relay, and `verify`'s probe now lists the marker. Compatibility: install `superloop` and `superloop-lane` together, since launch and resume refuse as `entry-version` unless the entry reports the lane's exact version; run each door's verified door step at an idle boundary, which every rebuild of the lane program owes (``rule:superlooplane:door-rebuild-rollout``, of the superloop-lane package); and before its next boxed launch, refresh each pilot installation whose recorded vendor proxy is the deployed file with `superloop-lane install --pilot LOOP --refresh-proxy`, previewed with `--dry-run`, since the proxy's bytes carry the release version. Services need no restart, and nothing on the node changes. Running processes keep their niceness: a session entered from a desktop shell before this release stays at its starting niceness, with a marker that overstates it, until it is entered again, and covered programs started inside it read that marker as stale and add their own value.

## [0.15.0] - 2026-12-01

### Changed

- Start covered host work at its starting niceness plus 10, or plus 5 for the loop named `orchestration`, capped at 19 and added once per inherited process chain. The loop entry, lane launcher and rotation, host and runtime workers, and vendor, door, shared mail and gateway services use this policy; a loop's vendor and door services add that loop's value, and the shared mail and gateway services, which serve every loop, add 10. A failed priority request is reported without stopping the work, and launch evidence now lists the chain marker. Compatibility: install the matching entry and lane programs together; restart vendor, shared mail and gateway services, and run each door's verified door step at an idle boundary rather than relying on a restart alone. A door service started by that step, or any restarted service, adds its value to the niceness it starts with, so remove a niceness set for it by hand, such as a `Nice=` line in a unit drop-in, and start a service run by hand from an ordinary shell rather than from an entered session. An entered session takes the value on its next entry and a lane on its next transient launch or rotation; running processes keep their current niceness. Because the value adds to the starting niceness, a loop previously niced by hand should start its next session from an ordinary shell. Entering a different loop from an existing session adds that loop's value, up to 19.

- Replace the node-mail design’s administrative commands, locks and reload acknowledgements with one watched registration file, service-owned provisioning, fatal configuration errors and readiness after the first successful transition (`dec:publictools:node-mail-registration-publication`), (`dec:publictools:node-mail-managed-storage`), (`rule:publictools:node-mail-registration-failures`), (`dec:publictools:node-mail-unit-type`). Narrow continuing inspection of account-owned folders to type and ownership (`rule:publictools:node-mail-account-folder-custody`). Recover through descriptor-captured private links before takeover, distinct attempt directories and three added directory syncs, without completed-letter sweeps (`dec:publictools:node-mail-private-recovery`), (`alg:publictools:node-mail-recover-private-work`). Separate registration observation from its mechanism and specify watch-failure exits (`rule:publictools:node-mail-registration-observation`), (`rule:publictools:node-mail-mailbox-watch-failure`). Compatibility: this changes the design’s submission grant to effective service read/write, its capture, rollback and cleanup sequence, and its acceptance cost; the former administrator command and state protocol is withdrawn. It does not install or enable the service.

## [0.14.3] - 2026-12-01

### Fixed

- Compare the UTC label time written by the common request collection with the decimal time of a later mode setting, so a corrected enforce class can leave audit when that setting resolves its correction (``proto:superlooplane:door-mode-maintenance``). Compatibility: existing UTC and decimal labels are read and request records do not change shape. Lane commands follow the corrected order from the host install, among them `retire` and the policy snapshot a lane command publishes; the door service runs the program pinned by its door installation, so a door loop's requests follow it only through its door step after the host install, at an idle boundary, and not by a restart alone (``rule:superlooplane:door-rebuild-rollout``). A class held in audit by this defect then takes the strictest of its newest class setting, the loop setting and the row floor without another mode command, which can be enforce or allow.

- Bound owner-side request reads at 120 seconds, stopping a stalled helper and waiting up to five seconds for each output worker; a helper that cannot be reaped after the kill is still waited for. A busy helper executable now refuses immediately. Give a waiting writer a turn across processes while shared readers continue to arrive; when turn ordering fails, log its reason and continue under the request lock. A writer first in its local queue now sleeps and earns bounded lock-wait credit while an older shared reader ticket defers it, instead of spinning without a credit frame. Turn-state writes no longer sync, failed removals are retried and abandoned tickets expire within ten seconds of their last renewal. An exclusive refusal names known local readers with acquisition instants, and a contended shared acquisition has a matching release line (``proto:superlooplane:request-lock-hold-observation``). Compatibility: older and newer request commands may run together; writers receive their turn once the door service and lane commands run this program; the door service runs the program pinned by its door installation, so each door loop gains the turn through its door step after the host install, at an idle boundary, and not by a restart alone (``rule:superlooplane:door-rebuild-rollout``); request records do not change shape.

- Give the node-mail design record’s confined-account measurement its whole 15:20–15:23 window and replace its time-bound justification with the limits the record states (``prob:docs:node-mail-design-record-corrects-two-phrases``; ``sec:publictools:node-mail-measure-account``).

- Render a Claude worker route's sandbox exclusion with the argument wildcard already used by its allow rule (``req:superlooplane:standalone-route-selection``). A 2026-11-29 route check found that the bare exclusion left an allowed SSH command with arguments inside the sandbox, where it could not reach the node; the wildcard exclusion released that command. Compatibility: update the host lane program and merge the `expected` exclusion reported by `owner-settings-drift` into an existing Claude home's owner settings; preparation does not change those settings for the owner.

## [0.14.2] - 2026-11-28

### Changed

- Track the floating nightly channel with rustfmt and clippy (``dec:contributing:toolchain-tracks-nightly``): the toolchain file names no dated toolchain, a check that a channel move turns red is mended in the tree, and the first build after a move is a full rebuild. Compatibility: a rustup build selects the current nightly with the rustfmt and clippy components, where earlier releases named a dated toolchain, and the gate's formatter and lint checks run on it; a packaged compiler that ignores the toolchain file, as in a host build toolbox, still builds the tree when it meets the workspace's `rust-version` of 1.88. A registered compute home must carry that nightly before a round builds this tree: a round does not refuse a toolchain download, so rustup may install the nightly into a home its account can write.

### Fixed

- Make `install --pilot LOOP --move-proxy` distinguish a loop with no pilot installation from a completed installation whose generation lock file is absent: since 0.14.0, where the loop's configuration directory exists, it answered both with `install-generation-lock: complete generation has no lock file` and named no way on. The first now refuses as `install-generation: no completed pilot installation for LOOP; install it before moving its proxy` before any service, run or target probe; a dry run of the second previews without creating a file, and its digest-bound apply creates and holds the owner-private lock file before changing the proxy path. Compatibility: replace the host lane program before using the move; existing generation records and units need no rewrite. Install in this order: on the host, replace `superloop-lane` with its entry `superloop` and the other programs of this release together, since launch and resume refuse as `entry-version` unless the entry reports the lane's exact version; an installation whose generation records the proxy file the host install replaces, as one does after a move, refuses a fresh boxed launch as `proxy-program` until `install --pilot LOOP --refresh-proxy --proxy-bin RECORDED_PATH` records that file's new digest, while one recorded on a file the install leaves alone meets nothing; and for each loop that runs a door, at an idle boundary, run `superloop-lane install-door LOOP --dry-run` and, where it reports changed door bytes, the door step of (``alg:superlooplane:door-rollout-sequence``), which this rebuild owes although the door's behaviour does not change (``rule:superlooplane:door-rebuild-rollout``). The node entry's behaviour does not change, so reinstalling it only aligns its version.

## [0.14.1] - 2026-11-28

### Fixed

- Let `install --pilot LOOP --move-proxy` preview and apply on completed generation records written by any released pilot installer: the move introduced in 0.14.0 refused every such record as `install-generation` because it required a `loop` member no installer wrote. On hosts where the distribution's service manager package supplies a global user-service drop-in, it also refused as `proxy-unit`; the move now admits that protected platform file while naming and refusing other overrides. Compatibility: install this release's host programs together, since the move runs only on a configured vendor proxy that answers the lane program's own version and otherwise refuses as `proxy-program`; existing generation records need no rewrite, and the move still requires an explicit digest-bound preview and apply at an idle installation, restarting its vendor service only if it was active. Install in this order: on the host, replace `superloop-lane` with its entry `superloop` and the other programs of this release together, since launch and resume refuse as `entry-version` unless the entry reports the lane's exact version; an installation whose generation records the proxy file the host install replaces, as one does after a move, refuses a fresh boxed launch as `proxy-program` until `install --pilot LOOP --refresh-proxy --proxy-bin RECORDED_PATH` records that file's new digest, while one recorded on a file the install leaves alone meets nothing; and for each loop that runs a door, at an idle boundary, run `superloop-lane install-door LOOP --dry-run` and, where it reports changed door bytes, the door step of (``alg:superlooplane:door-rollout-sequence``), which this rebuild owes although the door's behaviour does not change (``rule:superlooplane:door-rebuild-rollout``). The node entry's behaviour does not change, so reinstalling it only aligns its version.

## [0.14.0] - 2026-11-28

### Added

- Add a daily compute-node volume sampler with immutable, sequenced JSON records and a bounded export of kept samples and unfinished reservations. It verifies a directory descriptor before reading volume counters, refuses unknown project inheritance, and names a replacement state directory with a new nonce. Compatibility: installation ships the program and unit templates but activates no timer, samples no volume and changes no stored request or worker form; provisioning must supply a root-owned, non-writable-by-others configuration, reviewed volume identities, reader-group access and unit activation before observations begin. The load reading's output is unchanged, but a missing `--known-hosts` or loop now fails with status 1 instead of as a usage error.

### Changed

- Require one `reply_designation` object with `state: unmeasured` on each top-level reservation round, refusing old or malformed rows by run with the rewrite preview command. Compatibility: before installing, read each loop's census at zero absent and invalid rows with no pending conversion, and verify no lane process older than the row-form writer remains. A loop with old-form rows can still pause, inspect its census, retire a dead preparation or started run when the retirement proof is available, resume a pending maintenance rewrite or run a fresh node-retirement rewrite, apply `census rewrite-replies` by digest and resume; a `started` run whose recorded writers are absent can be converted before strict launch recovery for an interrupted settlement. A preparation with neither a lease nor launcher identity has no retirement route and is named for owner repair. Other reservation commands refuse until their rows are converted. Journal bytes remain unchanged; a rollback before-image decoded as a reservation receives the ordinary strict check. Install in this order: before the host install, read each loop's census with `superloop-lane census LOOP` and bring it to zero where the installed program can, with `census rewrite-replies LOOP --dry-run` and then `--expect-digest HEX`, which in 0.13.3 converts rows of settled and failed rounds only, so a started or preparing round's old row waits for this release's census commands; let a rotation started by the earlier program finish; and verify that no lane process started from a program older than 0.10.0, the first release to write the member, remains. On the host, replace `superloop-lane` with its entry `superloop` and the other programs of this release, since launch and resume refuse as `entry-version` unless the entry reports the lane's exact version. Then, for each loop: refresh each pilot installation's vendor proxy with `install --pilot LOOP --refresh-proxy --dry-run` and `install --pilot LOOP --refresh-proxy`: an installation recorded on the release's configured proxy path, which the host install replaces, refuses a boxed launch as `proxy-program` until its refresh, while one recorded on a file the host install leaves alone, such as `superloop-lane-vendor-proxy` beside the lane program, meets no refusal, reads `changed` 0 at its refresh and keeps that proxy until this release's `install --pilot LOOP --move-proxy --dry-run` and `--expect-digest HEX` move it to the configured path at an idle loop; where new enforcing work refuses as `proxy-unit`, run `repair LOOP`, or the move preview and apply when the refusal names a different proxy path; on a loop still above zero, follow the commands its census names, which now include converting a started round whose recorded writers are absent; and for each loop that runs a door, at an idle boundary, run `superloop-lane install-door LOOP --dry-run`, stop its door service, run `install-door LOOP` and `systemctl --user daemon-reload`, repin each run listed in `repin_required_runs` with `launch LOOP RUN --repin-door --dry-run` and then `--expect-digest`, and start its door service, which rebuilds an unavailable learned index before it accepts a request (``rule:superlooplane:door-rebuild-rollout``, ``alg:superlooplane:door-rollout-sequence``). The volume sampler activates nothing until it is provisioned, and the node entry's behaviour does not change, so reinstalling it only aligns its version.

- Start Claude worker sessions with account-synced plugins, claude.ai connectors and configured tool servers left unloaded, and record the plugin, tool-server and skill names of each session's own start record in `session-load.json`. Compatibility: a lane that relied on an account connector, a synced plugin or a configured tool server loses it; estate worker forms use none of them, while the registered instruction file, sign-in and provisioned settings remain available. Where the report has room, a Claude run's `RUN-REPORT` line gains `session_load` and at most two plugin and two tool-server names of at most 64 encoded bytes each, as `loaded_plugins` and `loaded_mcp_servers`, with `loaded_plugins_omitted` and `loaded_mcp_servers_omitted` counting the names left out; the added text stays within 384 bytes and the whole report within the host reader's 4096 bytes. A failed write of `session-load.json` reads `session_load=unwritten` and leaves the child's result as it was.

- Add `install --pilot LOOP --move-proxy --dry-run` and its digest-bound `--expect-digest HEX` apply to move a vendor proxy at an idle loop. The preview names idle blockers and whether an active service will restart, and runs the target's `--version` once; apply keeps an inactive service inactive, verifies a new invocation for an active one, and publishes the unchanged-form generation last. Compatibility: the `superloop-lane` command's behaviour changes; other programs of the release can relink, and `install-door LOOP --dry-run` shows whether a door step is owed (``rule:superlooplane:door-rebuild-rollout``). Installing it does not itself restart a service or change a loop that does nothing. A move changes the vendor unit and generation; an interrupted move can leave their paths split, and a fresh preview and apply converges them. An earlier lane program does not enforce the split or hold a rotation against the move, so finish recovery with this program before using it.

- A changing `rotate` now holds the loop's shared configuration lock from before it reconciles the old run and reads the plan and old reservation, through handover, pending-intent recovery, the new run's dispatch and failure recording. An installation holding the lock exclusively makes rotation refuse `install-busy`, including with `--force`; an installation arriving during rotation likewise finds the loop busy, and its refusal names a changing rotation among the possible holders. Preview remains read-only without this rotation-wide hold. Compatibility: only the host `superloop-lane` program's behaviour changes; other programs of the release can relink, and `install-door LOOP --dry-run` shows whether a door step is owed (``rule:superlooplane:door-rebuild-rollout``). A rotation started by an earlier lane program does not hold this lock, so an installer's idle check does not see it; let such a rotation finish before an installation that relies on that check. Stored reservation and generation forms do not change.

- Name a `preparing` run whose preparation lease is unheld or absent as `preparing-without-launch` in the census, with its retirement preview command, adding `--confirm-missing-lease` when the lease is absent, and the full retirement apply and reply-row rewrite commands; a preparation with neither lease nor launcher identity is named `preparing-without-lease-or-launcher` without a command, a lease that cannot be measured is named `preparing-lease-unmeasured` without a command, and a held lease is not named. Compatibility: the census adds these blocker kinds and the complete recovery commands, so a reader that pins the census's blocker kinds or guidance meets new text; it changes no reservation or command that writes one.

- After a completed legacy or workspace compute command, print one `door-complete stdout_bytes=N stderr_bytes=M` line on the boxed worker's standard error, using the door's verified delivered-byte counts; when a completed workspace request's terminal record fails, that line also carries the record error. A completed Git request remains silent. A `door-request-concurrent` refusal names a known request of the same box holding admission by ID, class and elapsed hold, or says `waiting_slots=2/2` for a third workspace waiter. Compatibility: the boxed `door-ssh` stub prints the new completion line, so each loop's `install-door` step must repin the runs it names before those workers see it; callers comparing completed command standard error byte for byte will see a closing line and, after a partial final line, a separating LF. The restarted door service supplies holder evidence where it knows it, as optional `holder_request_id`, `holder_class`, `holder_held_seconds` and `waiting_slots_full` keys of the final frame, which an earlier stub ignores, so a worker reads the holder words once both the service and its stub are new. Stored record forms do not change.

- Read an owner's request status or listing under one shared store hold and one local custody inventory, where each took two, and return only pending rows from a pending listing, which still validates every run's custody to report shape staleness and the helper's door rows. A rebuild of a lost learned index, and the custody inventory that every request write takes, now index the owner collection once instead of searching it for each record, shortening the store hold on a large store. Compatibility: update the host `superloop-lane` program; refresh each installed door service at an idle door step and repin the runs the installation lists (``rule:superlooplane:door-rebuild-rollout``), because the service's own writes and its index rebuild use the same projection. The node entry, worker stub and request record forms do not change, so either order is safe.

### Fixed

- Make the door transport's queued-capacity regression test independent of whether a dropped peer's request write succeeds while another handle remains open. The test in ``packages/superloop-lane/src/door/transport.rs`` checks the final reply the stub actually receives; the door's dispatch behavior is unchanged.

- Keep a `started` run with an unrecorded writer identity out of the reply-row conversion that this release opens to started runs, and have the census name retirement, whose proof measures the writer's absence. A recorded end, a present report or unreadable report evidence with that missing identity is named for owner repair because retirement cannot clear it and strict recovery needs a converted row. A `retiring` run's census entry names the same confirmation flags as its pending absence plan. Compatibility: these are new refusals and guidance in the host lane program; no stored form or reply selection changes.

- Name `superloop-lane resume LOOP` in the `launch-paused` refusal that a launch, a launch recovery or a resumed round prints while the loop's launch admission is paused; the refusal named no command before. Compatibility: only the host `superloop-lane` program's refusal text changes; its kind, its exit status and the admission record do not.

- Apply `retire rewrite LOOP RUN --expect-digest HEX` as the retirement rewrite it previews: the reconciliation that precedes a changing `retire` read `rewrite` as the loop name and the loop as the run, so an apply refused before the rewrite began, while its `--dry-run` preview, which skips that reconciliation, worked. Compatibility: only the host `superloop-lane` program's behaviour changes; previews, their digests and stored forms do not change.

- Refuse a fresh enforcing launch, a resumed worker round or repair as `proxy-unit` when the recognized vendor unit names a different proxy path from the completed generation, and name the move preview; settlement-only recovery remains available. Compatibility: the `superloop-lane` command's behaviour changes, while the behaviour of the door service and stub and the stored forms do not, and `install-door LOOP --dry-run` shows whether a door step is owed. An installed loop whose unit is the installer's unedited form naming the recorded path sees no new refusal; while the unit is absent or hand-edited, new enforcing work refuses as `proxy-unit` until `repair LOOP` restores it, which repair does unless the unit names another proxy path. After a path move is interrupted, use the new move preview and apply instead of repair or an earlier lane program, which does not see this split.

- A legacy request whose learned lookup misses now leaves one door-service journal line after filing, naming its run and request ID; an absent, interrupted or damaged index names the stopped-service rebuild command, while a capacity limit points to status and a refused rebuild points to its underlying cause instead of recommending another unchanged scan. Owner request commands look each door row up in a first-match index of the collection instead of searching the collection for each row, and return the same rows. Compatibility: update the host `superloop-lane` program and refresh each installed door service at an idle door step, repinning the runs `install-door` names (``rule:superlooplane:door-rebuild-rollout``); the behaviour of the node entry and the worker stub, the request record forms and their readers do not change, and `install-door LOOP --dry-run` shows whether the stub's bytes changed with the service's.

- Rebuild a door's absent, damaged or interrupted learned index before the door service binds its socket, and under the store lock on a later request write or owner `triage` or `adjudicate` that finds it so, so that a publication that once stopped between its tombstone and its index no longer sends every later request to the agent. A rebuild that cannot complete records `index rebuild refused` with its cause and keeps the named miss, without another scan on each write, until the next service start or a stopped-service `requests rebuild-index`; a capacity limit remains a named miss. Compatibility: install the lane program on the host and run each door's step at an idle boundary, repinning the runs `install-door` names (``rule:superlooplane:door-rebuild-rollout``); the service's first start rebuilds an unavailable index before it accepts connections, so on a large store a request is refused by its stub without dispatch for the rebuild's length, which the service journals as `door learned index startup` with its wall. Request records and the index's form do not change, so either install order is safe and no rollback floor arises.

- Align the lane guide's producing default with `gpt-6-sol` at medium effort while keeping the door's own model setting explicit (``setup:superlooplane:door-model-and-effort``).

## [0.13.3] - 2026-11-26

### Fixed

- Let a legacy compute request's node preparation read an exited step's remaining output for up to two seconds, within the request deadline, before it concludes that a surviving writer holds the step's pipes. A Git step or checkout removal that ended just after the 50-millisecond pipe poll no longer refuses a healthy request as `door-compute-refresh-refusal` with `preparation supervisor ended while its writer remains`; a writer that really keeps the pipes open still receives that refusal and advice, up to two seconds later, or `door-request-deadline` when the request's deadline comes first. Compatibility: the preparation program is embedded in the door service and sent with each legacy compute request, so a loop receives this repair with its door step; the node entry, the wire and stored records do not change. Install in this order: on the host, replace `superloop-lane` with its entry `superloop` and the other programs of this release, since launch and resume refuse as `entry-version` unless the entry reports the lane's exact version, and let a lane process started before the rename end before its owner commands, which it can refuse with `owner-program: … (deleted): ENOENT`; refresh each pilot installation's vendor proxy with `install --pilot LOOP --refresh-proxy --dry-run` and `install --pilot LOOP --refresh-proxy`, since a boxed launch refuses as `proxy-program` until then; and for each loop that runs a door, at an idle boundary, run `superloop-lane install-door LOOP --dry-run`, stop its door service, run `install-door LOOP` and `systemctl --user daemon-reload`, repin each run listed in `repin_required_runs` with `launch LOOP RUN --repin-door --dry-run` and then `--expect-digest`, and start its door service (``rule:superlooplane:door-rebuild-rollout``, ``alg:superlooplane:door-rollout-sequence``). Until its door step a loop's legacy compute keeps the earlier preparation. Reinstalling the node entry only aligns its version, in either order. Stored records do not change, so this release sets no rollback floor: a rollback to 0.13.2 replaces the same programs, refreshes the proxy and repeats the door step.

## [0.13.2] - 2026-11-26

### Fixed

- Let simultaneous door judgements of one loop wait for the owner refresh guard within each call's existing budget, so the second request can receive its own agent verdict instead of an immediate `door-agent-refresh-busy` referral. The wait ends when the request stops or the call's cleanup allowance begins; a guard still held then refers `door-agent-refresh-busy` without starting the vendor, and the vendor never runs under the guard. Compatibility: the change is in the door service's agent runner, so a loop receives it with the one door step the next entry orders for this release (``rule:superlooplane:door-rebuild-rollout``), and until then keeps the immediate referral; the boxed stub, the node entry, the wire and stored records do not change.

- Send a declared workspace call's schema-three `compute-deadline` frame before box admission when the call comes from the box's registered worker, so a command sent while another command of its box holds the box's guards waits through the bounded guard wait and then either runs or receives `door-request-concurrent` with its admission figures, instead of `door-workspace-unavailable` after the stub's ten-second first-frame window. A stop during admission and a full peer-capacity refusal also keep their own names; capacity remains an immediate schema-two final that the workspace stub reads by name, and on every route the stub now also reads that final by name when its request write finds the door already closed, where it reported the failed write. A peer that leaves during a contended first-mode store wait now ends that wait at once, so the handler no longer holds the box's guards until the lock frees or the request deadline passes. Compatibility: the door service and boxed stub both change. A refreshed door gives the early announcement and named admission replies to every stub that sends schema three; a refreshed stub names the immediate schema-two capacity final. Schema-two calls, Git and legacy compute keep their frames. An older stub against a refreshed door can still misname a capacity refusal as `door-workspace-unavailable` or report it as a failed write; a refreshed stub against an older door names capacity but can still misname a delayed first frame or another early schema-two final. Install in this order: on the host, replace `superloop-lane` with its entry `superloop` and the other programs of this release, since launch and resume refuse as `entry-version` unless the entry reports the lane's exact version, and let a lane process started before the rename end before its owner commands, which it can refuse with `owner-program: … (deleted): ENOENT`; refresh each pilot installation's vendor proxy with `install --pilot LOOP --refresh-proxy --dry-run` and `install --pilot LOOP --refresh-proxy`, since a boxed launch refuses as `proxy-program` until then; and for each loop that runs a door, at an idle boundary, run the door step once for both door entries: `superloop-lane install-door LOOP --dry-run`, stop its door service, run `install-door LOOP` and `systemctl --user daemon-reload`, repin each run listed in `repin_required_runs` with `launch LOOP RUN --repin-door --dry-run` and then `--expect-digest`, and start its door service (``rule:superlooplane:door-rebuild-rollout``, ``alg:superlooplane:door-rollout-sequence``). Until its door step a loop's door serves as its pinned copy did, and its Git and legacy compute routes do not change. The node entry's behaviour does not change, so reinstalling it only aligns its version, in either order. Stored records do not change, so this release sets no rollback floor: a rollback to 0.13.1 replaces the same programs, refreshes the proxy and repeats the door step.

- Give fresh-launch `prepare-home`, `prepare-runtime` and all three `bound-source` publication stages a 600-second hang bound instead of the 60-second wall limit, which refused rootless Podman preparation slowed by host load in launches that succeeded when repeated. The private runner retains the same timeout refusal and cleanup. Compatibility: no operator acts and no stored form changes; a fresh-launch dry run prints `timeout_seconds: 600` for the shared setup program and `prepare-home`, and no preview digest binds that field. A step that is truly stuck is now refused after ten minutes instead of one, and for that long the run's other changing commands refuse as `launch-busy` and the loop's installations as `install-busy`, as they already did while preparation ran.

## [0.13.1] - 2026-11-25

### Fixed

- Initialize the compute class and loop mode settings from the registry floor before a declared run's first workspace request, so a quick-ruled command no longer receives `door-mode-setting-refusal: class or loop first setting is absent` merely because legacy compute has never run. Read the node entry's standard input without a userspace buffer, so a coalesced `start` or heartbeat frame no longer leaves the command at `door-workspace-not-started` with `node-heartbeat-silence` (``rule:superlooplane:door-mode-initialization``, ``proto:superlooplane:workspace-executor-call``). Compatibility: rebuild the whole `superloop-lane` crate, including its boxed stub and door service, and rebuild and reinstall `superloop-lane-node-exec` on each compute node. For each loop, refresh its door at an idle boundary and repin every run named by `install-door`'s `repin_required_runs` before restarting the service (``rule:superlooplane:door-rebuild-rollout``). The wire and stored forms do not change, so either install order is safe; until the door is refreshed an affected request can receive the old mode refusal, and until the node entry is refreshed a coalesced start can end `door-workspace-not-started` without running. A loop's first workspace request writes absent settings from its floor while retaining settings recorded by hand. Where that floor is `allow`, so is the first setting, and a miss then runs alongside judgement; a loop that wants misses to wait records `enforce` for its loop or compute class before declaring a workspace. After the tools are installed by rename, a lane process started before the rename can refuse owner commands with `owner-program: … (deleted): ENOENT`; restart each door service and let other long-running lane processes end before issuing their owner commands.

## [0.13.0] - 2026-11-25

### Added

- Print the strict canonical digests of the loop's protected `workspace-quick-policy.json` and `workspace-blacklist.json` with `superloop-lane workspace-digests LOOP`, ready for its `workers.toml` policy table. Let the loop set `workspace_deadline_ms` in `door.toml` from 60,000 through 86,400,000 milliseconds, defaulting to the ordinary 1,800,000-millisecond compute bound; `compute_deadlines` still serves legacy exact forms only. Compatibility: the command needs only this release's lane program, since it prints the same digests a 0.12.0 door already checks. Set the new key only on a door refreshed to this release, as the waiting entry below orders; a 0.12.0 door refuses it, so remove it from `door.toml` before the door step of a rollback to 0.12.0.

- Serve an allow-mode workspace miss under its filed intent while the agent judges alongside, and let enforce and audit misses publish one waiting notice, release box admission during bounded judgement, then re-read, claim and run only on an allowance. At most two workspace requests of one box wait at once; a third receives a named refusal before filing. Agent refusals and referrals record an ending without starting a command. A waited command may run for less than its requested bound so the door can stop it and report its own deadline within the window announced to the stub (``rule:superlooplane:door-request-admission``, ``inv:superlooplane:workspace-execution-follows-its-own-claim``). Compatibility: install in one window, in this order: on the host, replace `superloop-lane` with its entry `superloop`, since launch and resume refuse as `entry-version` unless the entry reports the lane's exact version, together with the other programs of this release; refresh each pilot installation's vendor proxy with `install --pilot LOOP --refresh-proxy --dry-run` and `install --pilot LOOP --refresh-proxy`, since a boxed launch refuses as `proxy-program` until then; and for each loop that runs a door, at an idle boundary, run `superloop-lane install-door LOOP --dry-run`, stop its door service, run `install-door LOOP` and `systemctl --user daemon-reload`, repin each run listed in `repin_required_runs` with `launch LOOP RUN --repin-door --dry-run` and then `--expect-digest`, and start its door service (``rule:superlooplane:door-rebuild-rollout``, ``alg:superlooplane:door-rollout-sequence``). Until its door is refreshed, a loop keeps its legacy compute route, its Git route and its owner commands unchanged; only a declared workspace needs the refreshed door, since the 0.12.0 door still refuses a request requiring judgement. The 0.12.0 node entry already serves this call, so reinstalling the node entry only aligns its version. Record forms do not change: do not roll a door or the host's lane back below the release that first wrote a workspace record in that run, and roll back only when no workspace request of the loop is waiting, because a 0.12.0 owner command would import a judged request that this release's door has not yet claimed.

## [0.12.0] - 2026-11-25

### Added

- Publish a replaceable, read-only boxed workspace context for declared runs, including the grant's first shell, and teach the stub to send schema-three argv for shell-equivalent plain words or the worker's unchanged shell text for everything else, with a one-line waiting notice. A simple leading assignment becomes an environment addition; a grant with no shell uses `/bin/sh` and reaches judgement as an undeclared-shell miss. Compatibility: the door that serves schema three is the serving caller below, in this same release; install as that entry orders. An undeclared run publishes no context and its stub sends the same schema-two bytes; Git transport does not read a workspace context. A box launched by an earlier program has the door directory bind but no context file, and keeps schema two until a later declared launch round publishes one. A schema-three stub against an older door reports `door-workspace-unavailable` at once. Stored request forms do not change for an undeclared run (``proto:superlooplane:workspace-launch-declaration``, ``proto:executecommand:compute-workspace``).

- Serve a declared run's schema-three workspace command when its protected table has an exact quick allowance or its request has a learned allowance in allow or enforce mode. The door claims the request, streams the node entry's separate output to the boxed stub, records the effect, and returns the command's status; a published blacklist entry records a refusal, while a command requiring judgement receives a named no-run refusal. A workspace command runs for at most the ordinary 1,800-second compute bound, with the requested and registered bounds announced separately and the judgement window read from the door configuration; a command the door stops at its own deadline is reported as `door-request-deadline` with both bounds, and the selected cause is kept beside the node's evidence even when no terminal frame was observed. The two owner-written JSON tables beside `door.toml` must parse strictly and match both digests in `workers.toml` and the grant (``inv:superlooplane:workspace-execution-follows-its-own-claim``, ``proto:superlooplane:workspace-executor-call``). Compatibility: the whole release installs in one window, in the order the other entries here refer to: replace `superloop-lane` with its entry `superloop`, the private `requests-helper` and the lane gateway's `gateway-service`, all from this release, restarting a running gateway service on the new program; rebuild and reinstall `superloop-lane-node-exec` on each compute node, in either order with the doors, since the 0.11.0 entry speaks the same protocol; then for each loop at an idle boundary run `superloop-lane install-door LOOP --dry-run`, stop its door service, run `install-door LOOP` and `systemctl --user daemon-reload`, repin each run listed in `repin_required_runs` with `launch LOOP RUN --repin-door --dry-run` and then `--expect-digest`, and start its door service; and refresh each pilot installation's vendor proxy with `install --pilot LOOP --refresh-proxy --dry-run` and `install --pilot LOOP --refresh-proxy` (``rule:superlooplane:door-rebuild-rollout``, ``alg:superlooplane:door-rollout-sequence``). Declare no workspace before that order is complete for the loop. The typed quick-rule citation's reader arrives with its writer, so after a quick-rule workspace command starts, do not roll any door or host reader back below this release: an older reader refuses that record, and a bound collection can then refuse the loop's records. A 0.11.0 door also refuses a `door.toml` that sets the optional `workspace_judgement_wait_ms`, whose default is 30 seconds, so leave it unset while a rollback below this release remains possible. Undeclared runs and schema-two Git and compute requests keep their existing path. This release does not serve judgement waits or allow-mode misses; do not invite loops to declare workspaces until a release that serves them is installed.

### Fixed

- Size the request-owner transport cap for two collection images and its envelope, so a request collection can still be triaged or adjudicated after it grows beyond half its storage bound. Oversize input refusals now name the measured bytes and cap. Compatibility: the new 193 MiB bound is shared by `requests-helper` and its two clients, `superloop-lane` and the lane gateway's `gateway-service`, which are installed together as the serving entry under Added orders; the stored collection and wire shapes do not change. Owner commands run by the host's lane reach the new bound as soon as those programs are installed, while a door still running its 0.11.0 copy keeps the 64 MiB bound for its own publications until its door is refreshed.

- Cancel a workspace command when the node entry's output reader fails, and close a failed pipe setup without waiting for the control route's silence bound (``proto:superlooplane:workspace-executor-call``). Compatibility: no wire or record shape changes; a reader error now ends the command and reports incomplete output, and the repaired node entry is reinstalled on each compute node with this release, as the serving entry under Added orders.

## [0.11.0] - 2026-11-24

### Added

- Read the workspace caller terminal states and node observation before a serving caller writes them, count the three new endings separately from pending in request shapes, and bind the observation's reason, ending and outcome to the adapter's results (``proto:superlooplane:workspace-readers``). The existing reply reader accepts the documented final reason names. Compatibility: this release writes no new workspace record or reply, and the readers need no box repin of their own. The whole release installs in one window, in the order the other entries here refer to: at an idle boundary for each loop, with no request in flight, stop its door service; replace `superloop-lane`, whose release carries the door service, door stub and vendor proxy, together with its entry `superloop` and the private `requests-helper`, all from this release; then for each loop run `superloop-lane install-door LOOP --dry-run`, `install-door LOOP` and `systemctl --user daemon-reload`, repin each run listed in `repin_required_runs` with `launch LOOP RUN --repin-door --dry-run` and then `--expect-digest`, and start its door service; refresh each pilot installation's vendor proxy with `install --pilot LOOP --refresh-proxy --dry-run` and `install --pilot LOOP --refresh-proxy` (``rule:superlooplane:door-rebuild-rollout``, ``alg:superlooplane:door-rollout-sequence``); and rebuild and reinstall `superloop-lane-node-exec` on each compute node in the same window, rehearsing it over the registered route before a later workspace caller is enabled. The derived shape index is repaired from records; once a later caller has written these forms, a rollback must retain this reader.

- Build the unselected door half of the workspace executor call: the protected route's node name binds the grant before SSH, the door composes and checks protocol-one frames over the constant node entry, maps node endings by reason into typed door results, closes an acknowledged stopped route within a bound, and retains the entry release and incomplete output as evidence (``proto:superlooplane:workspace-executor-call``). Compatibility: no serving caller uses this adapter, so no request record or reply changes on a serving path; the updated node entry installed with this release and the existing node-named route registration are what a later caller uses, and operations rehearses the installed entry over the registered route before any declared workspace run is activated.

- Show the latest durable `incomplete` attempt in `requests status LOOP` as `incomplete_attempt`, beside the request counts, even if the owner helper committed a completed row before the lane found a differing publication reply; the historical marker remains after later completion (``test:unit:status-names-incomplete-attempt-after-successful-owner-commit``). Compatibility: the existing attempt journal and request records keep their formats; the lane status output gains an object or null, so a consumer that validates its exact top-level keys must accept that field. It needs the updated lane program, installed as the workspace-reader entry above orders, and no box, run or record rewrite of its own; a loop's pinned door service keeps writing the marker it already writes.

### Changed

- Carry the node entry's observed child start in its terminal and the door's evidence, and name a command that fails before spawn as `node-start-failed`, with `not-found`, `not-executable` or `other` and the attempted step index. A quiet command that started and was stopped remains interrupted, and `not-started` requires positive evidence that no child of any step started. The node frames one diagnostic on standard error; the door maps it to command status 127 or 126. If an earlier child leaves output held when a later start fails, `node-output-incomplete` and `incomplete` take precedence; if it reaches the output limit, `node-output-limit` and `refused` take precedence instead. Both retain `start_failure` only after an earlier child started, and the record reader checks the adapter's actual mapping (``test:unit:workspace-node-held-output-precedes-a-later-failed-start``, ``test:unit:workspace-node-output-limit-precedes-a-later-failed-start``, ``test:unit:workspace-failed-start-status-is-record-readable``; ``proto:superlooplane:workspace-executor-call``, ``proto:superlooplane:workspace-readers``). Compatibility: the node entry and the lane carry it, installed as the workspace-reader entry under Added orders. The terminal adds the optional `child_started` and `start_failure` members within protocol one; an older door that selected this route would refuse them, but no released serving path selects it. A new door reads a 0.10.0 entry's missing start observation as unknown and never calls it `not-started`. No existing record is rewritten.

- Make the workspace disposition follow the door mode: a published blacklist entry blocks in every mode; under allow a quick or learned allowance runs at once, a miss runs while it is judged and a learned refusal runs with what the door would have done recorded; under enforce a quick or learned allowance runs at once, a miss waits for judgement and a learned refusal blocks; under audit every request waits (``proto:executecommand:compute-workspace``). Compatibility: nothing calls the workspace disposition yet, so no deployed door, request or record changes.

- Let an absolute shell absent from the workspace grant's declared shell list reach judgement, marked as an undeclared shell in the agent input; the node executor no longer refuses it at admission (``proto:executecommand:compute-workspace``). Compatibility: the node entry and the lane carry it, installed as the workspace-reader entry under Added orders; no deployed door selects this route yet, so existing requests and records do not change.

- Bound the node entry's wait for start to ten seconds or its command deadline, without renewal by heartbeats; running heartbeat silence retains its separate 120-second bound (``proto:superlooplane:workspace-executor-call``). Compatibility: the node entry carries it, installed as the workspace-reader entry under Added orders; old and new door halves send the same call and start frames. No deployed serving caller selects the workspace route yet.

### Fixed

- Close the node entry's internal output-pipe descriptors on exec, so a command or unrelated process cannot keep those pipes open after the command's standard streams close; a failed start retains its `node-start-failed` reason and a daemon with closed standard streams no longer causes `node-output-incomplete` (``test:unit:workspace-node-closed-standard-streams-do-not-hold-output``). Keep a close-on-exec read end until the command ends, so cancellation stops a blocked command before a broken pipe lets its shell continue (``test:unit:workspace-node-entry-stalled-output-bounds-memory-and-command``). Compatibility: no wire or record shape changes; the repaired node entry is reinstalled with this release in the workspace-reader install window under Added.

- Preserve duration-derived float bits when the lane and owner helper decode a compute request's nested effect record. A realistic record changed `preparation_wall_seconds` by one ULP at the owner boundary and made the helper refuse the candidate as a changed evaluated transition; the shared JSON parser now uses round-trip float decoding. This reproduces a precommit refusal, not the reported postcommit reply mismatch (``test:unit:compute-record-survives-owner-service-publication``, ``test:unit:compute-record-measurements-survive-owner-service-sweep``). Compatibility: request record schemas and serialized fields are unchanged, and existing records need no rewrite. The lane, a loop's pinned door copy and the host's one `requests-helper` decode a publication on either side, so the repair holds only between programs of this release: install as the workspace-reader entry under Added orders, with each loop's door stopped and no owner `requests` command running from the helper's replacement until that loop's door is refreshed; a mixed old and new pair can still disagree on a float, as the 0.10.0 programs did. Historical incomplete markers remain visible in `requests status`.

- Keep a completed door command's streamed output and exit status when effect recording or publication fails, while printing `door-record-incomplete` and the record error beside them (``test:unit:door-stub-keeps-command-status-after-effect-record-failure``, ``test:unit:door-compute-stub-keeps-command-failure-beside-record-failure``). Compatibility: the change is in the door service, installed as the workspace-reader entry under Added orders; the stub already installed reads `status` and prints `request_record_error`, so it needs no box rebuild or record rewrite of its own, and the runs `install-door` lists are repinned there as for any rebuilt stub. A record failure before execution still refuses with status 125, and no command is replayed.

- End a present-route compute command's process group when the door closes its node route, including a silent command or preparation step, preserve the worker's standard-input EOF independently of route life, and bound node lock waits, Git preparation and partial-checkout removal by that request's deadline and route life, with each preparation writer retaining the run lock if the node script dies and a marked checkout rebuilt on the next request (``proto:superlooplane:door-request-lifetime``, ``proto:superlooplane:compute-checkout-preparation``). Compatibility: the change is in the lane and its pinned door service, installed as the workspace-reader entry under Added orders; the embedded node script travels with each request, so it needs no separate node install or record rewrite. A stopped request retains its existing deadline or disconnect reason. A surviving preparation writer keeps the run lock; a later request can name that holder for inspection if its node footer reaches the door within the request's remaining lifetime, otherwise the door reports its deadline. The worker command inherits no run lock, and a nested timeout may continue to bound a command after its outer supervisor dies. A supervisor signal death before the deadline is reported as the command result, including the rare case where an outside actor killed only that supervisor.

- Let `retire LOOP RUN --dry-run` answer for a boxed run whose worker home the caller cannot enter: `worker_projection` reports `{"present":null,"visibility":"not-visible-to-caller"}` on permission denial, while present and absent entries the caller can reach keep their current report (``test:unit:public-retire-preview-reports-a-hidden-worker-projection``). Compatibility: a retirement preview that refused as `retire-projection` solely because the caller could not traverse the worker home now prints `would-retire` with unknown projection presence, and a retirement confirmed with `--confirm-missing-lease` or `--confirm-missing-harvest-fields`, which builds its plan from that preview, no longer refuses there either; an unrelated I/O error still refuses, the preview digest keeps the same inputs, and a plain retirement never made this read. A loop whose run refused previews it again and retires it with that preview's digest; a projection the preview could not see stays inside the retired home.

- Refuse a first `launch --door-scope work` without the door's complete registered route, with the same `door-scope-route` remedy as `set-door-scope` (`dec:door:the-door-is-measured-against-the-unmediated-host-worker`). Compatibility: existing records and successful routes are unchanged; a work-scoped first launch that previously reached later preflight or reservation without a valid route now refuses before reservation. Review-scoped launches are unchanged.

- Make `set-door-scope` say what to do next: a preparing run's refusal reads the run's preparation lease, waiting while a launch holds it, naming the retirement preview when it is unheld and its missing-lease confirmation when it is absent, and inferring nothing when it cannot be measured; a pending whole-record rewrite refuses with its resume; and a `work` target is read through the door's own route loader and given the registered node alias, mirror path, run ref and clone remote address (`dec:door:the-door-is-measured-against-the-unmediated-host-worker`). Compatibility: reservations and history keep their form, and no door restart or record rewrite is needed; a pending rewrite, or a missing or malformed registered route for a change to `work`, now refuses before the change, naming its resume or the registration it needs, where the command previously could proceed.

## [0.10.0] - 2026-11-22

### Added

- Let a loop preview and digest-bind a `superloop-lane set-door-scope` change on an existing unretired run, with a bounded history; census now shows each run's `door_scope` (`prin:publictools:well-made-and-good-to-use`). Compatibility: install the lane command without restarting the door; old records read with empty history and gain it only on change, and a release without this command reads a changed record by its new scope and ignores the history, so a rollback needs no step. Started runs use the new scope at their next request read, settled runs at their next round; requests already read keep their admitted scope. Preparing, retiring and rotated runs refuse; outstanding digest-bound previews must be repeated after a change. Switching to `work` does not seed the node mirror or a remote in the worker clone.

- Install the protocol-one `superloop-lane-node-exec` entry for an admitted workspace call. It checks the bounded frame, grant, placement and installed node identity before opening the workspace, frames typed pre-acknowledgement refusals, names its build in the acknowledgement, starts only after a separate control frame, bounds queued output and blocked writes, reports node-specific ending causes including endings before start, and marks held output pipes incomplete after an idle or total drain bound (``proto:superlooplane:workspace-executor-call``). Compatibility: installing this unselected node entry changes no running door or stored record; operations build and install the entry and its root-owned identity file on each node, and confirm the registered alias-to-name mapping, before a later door caller is activated.

- Add a read-only reply designation query to the held loop-home reply session: it lists retained delivery instants and phases for one worker, loop recipient and exact outgoing name (``spec:loophome:reply-designation-query``). Compatibility: no public command, round record or settlement behavior changes and no operator acts; nothing calls the query yet.

- Read the door's stored workspace judgement input: an agent-judged `compute-workspace` record requires `workspace_agent_input` and every other record refuses it. Its execution, working directory, environment and grant must equal the record's workspace effect, its readable display keeps only the execution's shape, and its flag rows must be true of the exact bytes and, with the omitted count, account for every non-ASCII code point and ASCII control; the reader renders no display and applies no flag selection beyond that floor (``inv:superlooplane:stored-workspace-agent-input-reads-from-its-record``). Compatibility: no door writes this field yet and no store holds a workspace record, so door requests, records and answers are unchanged and no operator acts now; every door loop installs this release before any later release that writes workspace judgement records, and a rollback from that later release returns to this release, not to 0.9.0, whose reader refuses the field.

- Show counts of round rows without a reply designation and pending whole-row images in `superloop-lane census`, naming each affected run and its available recovery command (``alg:superlooplane:run-census-and-admission``). Compatibility: census adds a read-only result member and now refuses a malformed or unknown-phase rewrite journal as `census-record`, naming the journal's path, instead of listing it among skipped names; it changes no reservation or journal and performs no conversion, and an operator acts only where that refusal names a journal.

- Record `reply_designation: {"state":"unmeasured"}` on newly created first and continuation round rows (``spec:superlooplane:round-reply-designation-member``). Compatibility: existing rows keep their form, and ordinary readers accept rows with or without the member; no reply is designated or selected.

- Add `superloop-lane census rewrite-replies LOOP` with a read-only preview, digest-bound apply and resumable per-digest journal for live and retired round rows (``alg:superlooplane:round-reply-row-rewrite``); census now also counts invalid members, reports retained record count and bytes, aggregates rows without the member by run with this command, and lists rollback images as evidence rather than blockers. Compatibility: no installation hold or ordinary-reader change is required; each loop converts during its own paused minute, and an older process can create another old-form row that census counts for a later conversion. The loop operator must attest that its mail cutover is not pending because lane commands cannot see that state.

### Changed

- Bind each protected door SSH registration to its node's registry name: `door-node-registration.json` gains a required `node` member in the node identity file's grammar, written by `register-door-node LOOP --node NODE` and read strictly (``proto:superlooplane:door-node-registration``). Compatibility: every reader refuses a registration without `node`. `install-door` and `retire LOOP RUN --node` refuse as `door-node-registration` and name `register-door-node --node`; a door service of this release answers every routed request, Git transport included, with `door-compute-unregistered` and logs the `door-node-registration` refusal until its route is re-registered. In the release window, stop each door, run `register-door-node --dry-run` with the route's current facts and `--node` set to the node's registry name, check that both transport actions read `unchanged` and that the registration gains only `node`, repeat with `--expect-digest`, preview and apply `install-door`, then restart. A rollback below this release re-registers with that release's command, without `--node`, because its reader refuses the new member. No serving path reads `node` yet, and runs and stored request records do not change.

- Admit every well-framed, work-scope command through the registered compute route without a Cargo or Git family list: the route keeps its one-command frame and its refusal while admitting literal `~`, `^`, `@`, `%` and `#` bytes in its words, the shape keys and the readers of the two retired refusal reasons, resolves a first word containing a slash against the run's prepared checkout, and the direct `superloop command judge` keys every argument vector under its general command key (``prob:door:the-old-compute-routes-command-list-is-deleted``; ``prob:door:compute-grammar-admits-command-families-by-measured-shape``; ``test:unit:compute-frame-admits-unlisted-command-families``; ``test:unit:direct-judge-argv-uses-general-command-key``). Compatibility: deploy `superloop-lane`, `superloop-lane-door-service` and `superloop` together and restart each door; the node needs nothing, since the service sends its node program with each request. A previously unlisted command now reaches judgement, under allow running while it is judged and under audit or enforce waiting for it; existing learned labels and rubric rows keep their shape keys and now cover every command sharing a shape; installed deadline forms still read; and a direct Cargo argv no longer shares the door's compute labels. An older reader refuses a store holding a compute record with words its list did not admit, so roll back only before the first such record, or after the runs holding those records are retired and then with no learned-index rebuild on the older release, since a rebuild also reads retired custody. The former ``rule:superlooplane:door-cargo-admission`` is withdrawn.

- Answer a work-scope lane's push to its own registered mirror with the door's transport rule instead of the door agent, recording `transport-rule` as the decision source with the registered `mirror_ref`; the transport still checks every ref of the push's command list against the registered ref before forwarding any byte, and refuses a push naming another ref with nothing forwarded (``test:unit:door-registered-receive-rule-skips-agent-and-keeps-packet-refusal``). Compatibility: every door loop runs 0.9.0 or later, whose reader accepts `transport-rule` records, before installing this release, then restarts its door; allow and enforce pushes of the registered ref skip the agent call, audit still waits for the loop's judgement, refusals keep their reasons, and a rollback from this release returns to 0.9.0, not to 0.8.2, whose readers refuse the new source.

### Fixed

- Read only a saved plan without a backend field as the legacy Codex form, and refuse an explicit null backend as `backend-selection`, as the strict plan reader already does (``test:unit:saved-backend-reader-keeps-legacy-codex-default``). Compatibility: no released writer stores a null backend, so valid saved plans, reservations and records read as before.

- Start each exercise probe box from a process whose soft and hard core limit is zero, set by the exercise command before it starts the container program, and refuse as `exercise-core-limit` if it cannot set it (``test:unit:exercise-probe-box-inherits-zero-core-limit``). Compatibility: the exercise command keeps the zero limit for the rest of its run; pinned box vectors, plans, reservations and records do not change, and no operator acts.

- Withdraw a boxed worker's published sign-in projection when the helper cannot write the preparing reservation after publishing it, and keep the service's or the reservation's own refusal when the withdrawal cannot start or meets a changed entry (``test:unit:claude-fixture-service-round-reservation-write-withdraws-publication``; ``test:unit:helper-withdrawal-setup-refusal-keeps-service-error``). Compatibility: a failed preparing-reservation write now withdraws the projection it had just published before its refusal is returned; the refusal an operator reads keeps its kind and text, with any withdrawal failure appended as cleanup evidence; no pinned plan, reservation or record form changes.

- Withdraw a boxed worker's published sign-in projection, `.codex/auth.json` or `.claude/.credentials.json`, once the helper's registered service has stopped the box and joined its authority thread, by metadata beneath the worker's credential directory without opening the entry; keep the next round's publication before readiness, report projection presence by metadata in `retire --dry-run`, and set the helper's core limit to zero, soft and hard, before it serves (``test:unit:codex-worker-projection-withdraws-and-republishes``; ``test:unit:codex-service-end-withdraws-the-worker-projection``; ``test:unit:claude-fixture-service-round-publishes-read-mode``). Compatibility: existing runs resume unchanged and republish their projection at their next round; the projection is now absent between rounds and in newly retired homes, while homes retired earlier keep the file earlier releases left and a killed helper leaves its projection until a later removal; `retire --dry-run` output gains `worker_projection`; the Claude half stays behind the closed production gate; a helper crash leaves no core file and is diagnosed from its error and a fixture.

## [0.9.0] - 2026-11-21

### Added

- Accept the door's registered receive transport rule as a request record's decision source, `transport-rule`, kept on the deterministic rung of retained decisions and bound to the record's mirror ref (``test:unit:registered-receive-rule-round-trips-and-binds-the-mirror-ref``). Compatibility: no door writes this form yet and existing records keep theirs; every door loop installs this release and restarts its door on it before any later release that writes transport-rule records is installed, and a rollback from that later release returns to this release, not to 0.8.2, whose readers refuse the new source.

- Read a door's workspace request against the grant its loop declared at launch, taken from the run's protected reservation through the registered runs descriptor and checked against the registered loop, run, worker and scope and the caller's node, with the request's original wire decoded once by the strict envelope decoder (``test:unit:door-workspace-request-binds-protected-grant-and-raw-wire``). Compatibility: no production caller selects this reader yet, so door requests, records and answers are unchanged and no operator acts.

- Pair the workspace classifier's exact agent input with an escaped, display-only rendering of each execution word and shell text, and flag the U+2028 and U+2029 line separators with their field and byte offset (``test:unit:workspace-agent-input-pairs-readable-execution-with-exact-bytes``). Compatibility: no door request, record or route changes and no operator acts; the rendering appears only when a later release activates the workspace route.

### Changed

- Default the boxed Claude helper's owner credential path to access-only reads and publication; due or expired authority refuses without invoking the vendor program. An owner-held cutover request remains refused until carrier exclusion can be proved (``inv:superlooplane:one-claude-source-refresher``). Compatibility: the production Claude gate remains closed, Codex boxes are unchanged, and Claude owner checks can now refuse as `credential-read-due`, `credential-read-expired`, `credential-mode` or `credential-cutover-gate`.

- Refuse named vendor credential variables in a box plan, owner sign-in binds at launch, and recognized credential files in image and install inputs as `credential-environment`, `credential-mount` and `credential-image-input`; pin the Claude periodic cutover refusal at its production entry (``inv:superlooplane:box-inputs-exclude-recognized-credentials``). Compatibility: the production Claude gate remains closed; Codex plans, launches, builds and installs now refuse the same recognized credential inputs, while ordinary Codex boxes and harvest keep their existing forms; a loop whose inputs are refused removes the named variable, bind or file and reruns the command.

### Fixed

- Admit the exact `tmp/arg0-linux` dispatch scratch tree alongside `tmp/arg0` during sign-in convergence, and raise the private installation report's bound from 65536 to 1048576 bytes, beneath the child runner's 2097152-byte output bound, so the report keeps its per-entry metadata for a vendor-maintained tree of several hundred changed entries (``test:crate:pilot-install-preserves-arg0-linux-dispatch-links``, ``test:crate:pilot-install-reports-large-fictional-sign-in-walk-in-preview-and-act``). Compatibility: previews and acts of `install`, with or without `--pilot` and `--refresh-proxy`, and of `repair` that refused on a link inside `tmp/arg0-linux` or on a private report between 65536 and 1048576 bytes now complete, and an acting installation without `--refresh-proxy`, or an acting repair, then converges the vendor-maintained `plugins`, `skills` and `cache` entries to owner-only modes and lists each repair; the report keeps its shape, every entry outside the two named scratch trees keeps its link and type refusals, a link refusal now names the full sign-in path and a remedy where it named only the entry, and an oversized refusal names the sign-in path and the inspection step.

- Name the searched round window and each in-window worker delivery with its complete `bind-reply` command in a missing-binding launch refusal whose saved state admits a late binding; when none is present, name the box report that needs a hand reading, and null-readback settlement only when the saved state admits its preview. Compatibility: the refusal keeps its exit status and reservation state; its report and error detail now carry candidate instants and recovery commands, and no delivery is bound by launch.

- Select the protected run's backend for `record-hosts`, observed-plan conflicts, network evidence and the network exercise, so a Claude run cannot read or write Codex's reviewed host list and `record-hosts` writes the reviewed names under the run's own backend (``test:unit:network-evidence-selects-saved-backend-hosts``). Compatibility: Codex-only loops keep the same host list, settings bytes and refusal details; a saved run whose backend program is no longer configured still refuses `missing-setting` from the saved-run loader before `record-hosts` writes anything, and the enforcing vendor proxy still serves only `vendor_hosts.codex`.

- Run a Claude launch dry run through the launch's installed-input and read-only preview checks before the closed `backend-unavailable` gate; check source custody from metadata without reading its document, and the refresh-mode marker and any existing refresh lock as the act does without creating the lock, defer the unanswered Claude driver contract to launch time, and name the selected backend in setting refusals (``test:crate:claude-dry-run-reaches-every-launch-check-before-the-gate``). Compatibility: a Claude-only operator now sees the first launch check that refuses before the final runtime gate, whose refusal says the read-only checks passed and carries source custody metadata, while changing Claude launches remain gated first and Codex launch behavior is unchanged.

- Select a Claude-only loop's configured backend in the public `plan` and `make-home --letter` forms and the free-worker-UID chooser; keep Codex as the default when both programs are configured (``test:integration:plan-previews-the-configured-boxed-backend``). Compatibility: a Claude-only candidate now reaches plan construction instead of refusing for absent `backend_argv.codex`, and `make-home --letter` now creates a Claude-shaped home for such a loop, with no credential file; existing Codex candidates keep their selection, and production Claude launch remains closed.

- Rebuild saved-run plans for the backend named by their reservation across settlement, harvest, follow, checkpoint, import, checkout, exercise, rotation and resumed rounds; an absent backend in a legacy record keeps the Codex default. Service fixtures wait for joined threads to disappear from procfs under their hang guard (``test:unit:claude-only-settle-reads-recorded-backend``; ``test:unit:claude-only-resume-reads-recorded-backend``; ``test:unit:codex-only-record-readers-keep-the-default``). Compatibility: the production Claude gate remains closed and valid Codex runs retain their plan. A malformed or unsafe reservation can now be refused while the backend is selected, before a later saved-run check, and a loop whose settings are broken in more than one way may now see its registry or settings-grant refusal before the backend-setting refusal.

- Carry the verified runs root into helper service and private runtime preparation instead of selecting a Codex plan to find the reservation; align the Claude fixture's installed paths with the loop root and default its held runtime to a stand-in (``test:unit:helper-service-plan-readers-keep-wrapped-gate``; ``test:unit:helper-service-refuses-a-run-outside-registry-runs-root``; ``test:crate:claude-service-fixture-defaults-to-held-standin-runtime``). Compatibility: the production Claude gate stays closed, and no refusal kind changes for a Codex loop: the helper service already reported a broken `backend_argv.codex` inside `helper-pin`, and private preparation still reports it as `missing-setting`, now after reading the run's reservation, so a preparation without a reservation reports `launch-reservation` first. No reservation or install record changes.

## [0.8.2] - 2026-11-20

### Fixed

- Keep learned shape history in the door's fast lane and operator records, but send no earlier request text, identifiers, verdict reasons or adjudication reasons to the bounded agent on a miss (``inv:superlooplane:door-agent-input-has-no-learned-history``). Compatibility: the agent for both `superloop-lane` and `superloop command judge` now sees only the current request, capability class, fixed instruction and reviewed rubric, so its verdict on a miss can differ where an earlier verdict leaned on earlier reasons; a lesson a door loop means to outlast a run belongs in its reviewed rubric or in the agreeing labels the fast lane decides by. Stored records and the learned index need no rewrite or rebuild. Install `superloop-lane` and `superloop` together and restart each door.

- Make the door wait-error fixture assert the durable disconnect, skipped final write and incomplete attempt after closing its client at the read boundary, independent of which stop check observes the close. Product behavior and record formats are unchanged (``test:unit:door-wait-errors-send-final-and-record-incomplete``).

## [0.8.1] - 2026-11-19

### Changed

- Link sign-in operations and permission-triage referrals to the generic owner-desk list (`[ORCHESTRATION-reg:oper:owner-desk-list]`), distinguishing an unmet command condition from a new owner decision without changing command or classifier behavior. CONTRIBUTING defines the citation form and routes to the existing invariant statements.

### Fixed

- Admit up to eight content-free client `error` notices completed before the door agent's turn, counted as `startup_notice_count` without their text, while retaining strict in-turn item refusals; a failed turn no longer supplies a verdict, even after a message. Drop the ignored `sandbox_permissions` override and keep read-only sandboxing and the disabled code-mode host. Compatibility: the runner travels in both `superloop-lane` and `superloop`; stop each door, install both programs, then restart the door before its next agent judgement; records gain the count and need no conversion (``prin:publictools:well-made-and-good-to-use``; ``test:unit:agent-startup-notices-are-content-free``; ``test:unit:agent-startup-notice-limit-names-overflow``; ``test:unit:agent-failed-turn-with-message-refuses``).

## [0.8.0] - 2026-11-19

### Added

- Before each door agent start, the owner publishes the current access-only Codex projection under the loop refresh lock, then releases that lock before the client runs. The entered receiver rejects renewable input and clears checked stale temporaries; the manual full-source `door-sign-in` command and its credential digests retire. Content-free expiry evidence and typed pre-start referrals distinguish owner authority from local publication failures. Compatibility: verify each door's accepted template client; drain and stop each door, remove its former renewable copy and leftover placement temporaries as the loop with `superloop enter LOOP -- /usr/bin/sh -c 'rm -f -- "$HOME/.codex/auth.json" "$HOME"/.codex/.door-auth-*'`, then run `install-door` and start the door; no per-renewal placement is due. `superloop command judge` misses use the door's last projection and refer once it has expired (``prob:door:door-credential-follows-the-canonical-sign-in``; ``proto:superlooplane:door-access-projection``).

- A clean build configured with the workspace release tag installs a separate regular `superloop-lint-<tag>` and its build record beside `superloop-lint`. The command hook recognizes release-shaped tagged names, and the version smoke checker accepts the tagged installed name when invoked against it. Other valid build tags retain their existing install without a tagged copy. Compatibility: the plain command remains the linter installed by that build; build-sync's census reads the workspace version only when a build tag is configured, and refuses a tagged build whose workspace declares none (``prin:publictools:well-made-and-good-to-use``).

### Fixed

- Make the helper close test shut down its stop peer's receive half before checking a failed acknowledgement. Dropping one descriptor alone can leave another holder able to receive the byte. Compatibility: no program or record format changes (``test:unit:helper-close-answers-every-queued-control``).

- Publish the scope-floor design reasoning, recorded vendor facts and open reliance choices without changing execution or activation (`rec:scopefloor:directory-and-expansion`).

- Clarify that non-erasing command-text inspection does not establish runtime working-directory or filename-expansion containment (``rule:permissiontriage:command-string-scope-extraction``).

- Formatter refusals now say that an integrity failure would change the document's meaning and describe a writer failure using the error shown in the same message. The writer refusal also confirms valid Markdown. Native build guidance tells deployers to record private merge and lock inputs separately (``rule:output:linter-findings-status``; ``reg:superlooplane:native-build-provenance``).

- Door agent invalid-output records now name the first refused item by a checked kind, item-event phase and one-based stream line, without retaining the item's text. Unknown, warning-shaped and tool items still refuse until an observed kind can justify a narrower rule. Compatibility: a door loop sees `agent_observations.answer.unexpected_item` on this refusal; verdict and tool-free admission rules do not change (``prin:publictools:well-made-and-good-to-use``; ``test:unit:agent-unexpected-items-name-kind-and-position-without-text``).

## [0.7.0] - 2026-11-17

### Fixed

- Clarify the door record wave’s retained owner executable and step-4 path report, live triage admission holds, and failed-round repinning. The repin binds only the stub digest; the service verifies the compute SSH configuration per request. Compatibility: operators retain `changed` from the wave's first `pause`, resume only a pause introduced by the wave, and run the ordinary resume dry run after admission resumes. No program or record format changes (``alg:superlooplane:door-request-life-deploy``).

- Door lookup and queue fixtures wait for durable filing or entry into the store read before selecting expiry or closing their peer. Compute and input deadline fixtures inject expiry at the check they claim; the open-input case proves completion before releasing its reader rather than requiring a short wall. Tests only; installed request limits and the deployment wave are unchanged (``prob:gates:elapsed-time-assertions-are-censused-and-rewritten``).

- An observed full peer close now ends admission, owner wait and running compute alike: no final is attempted, the durable final-write observation is `not-attempted`, and the service returns successfully. A close selected during a request-store read retains its typed disconnect cause instead of becoming a read failure and logs the coincident store error under a stop-specific journal prefix. Compatibility: the unreleased ending shape gains `not-attempted` while `unknown` remains for lost observations; the service result changes and a spurious broken-pipe diagnostic disappears. The request-life wave still supplies the one refresh and restart, with no additional rewrite or operator step (``prob:door:a-door-requests-life-is-watched-stopped-bounded-and-recovered``).

- The door gives final replies the remaining request lifetime instead of a separate two-second write window. A slow live peer can drain queued output and receive its final; a partial final closes the write half and cannot be followed by credit. The stopped-caller notice rounds the remote bound upward to whole seconds, explains its unobserved start and admits a repeat without asking the worker to await a loop response. Compatibility: the door and SSH stub receive these changes through the same coordinated rewrite, repin and restart wave; no second stop or new record shape is required (``prob:door:a-door-requests-life-is-watched-stopped-bounded-and-recovered``).

### Added

- Door stop replies now carry the remote state and supplied relative bound, and the SSH notice tells the caller whether to ask again or report an unconfirmed effect to its loop. Top-level effect and reply walls identify their awake monotonic clock, distinct from the suspend-counting deadline; historical clocks remain unobserved. Compatibility: these required ending fields join the held record rewrite and the same coordinated door reinstall/restart wave. The wave names digest-bound repinning and the startup recovery retry commands.

- Door finals count only complete output frames delivered before them and seal the writer against later output. A child's exit no longer starts a two-second delivery race: output drains under the request lifetime, with a typed stop on expiry or full close. A partial failed frame closes the stream and leaves its terminal evidence in the record. Compatibility: this repair rides the request-life rewrite and reinstall wave, with one restart per door (``proto:superlooplane:door-request-lifetime``).

- Door requests count their deadline from acceptance on the boot-time clock through admission, judgement and compute; suspend no longer extends that budget. A full peer close stops those phases, while half close and Git receive/upload retain EOF semantics. Replies and durable endings retain one typed first cause, and compute SSH uses the derived 30-by-4 keepalive. Compatibility: deploy both request-life slices in the coordinated stopped-door rewrite and reinstall wave; keep every affected loop and shared installation held until its own conversion and startup checks complete. Missing interrupted measurements are null rather than invented zero. The wave distinguishes running publications from effects awaiting startup recovery and states the shared-installation and first-apply rollback boundaries (``proto:superlooplane:door-request-lifetime``; ``alg:superlooplane:door-request-life-deploy``).

- Door request effects retain their ending cause, local final-write observation, child disposition and the remote timeout's unobserved start. Startup marks stranded pending requests abandoned; installer previews report whether admission locks are idle. Compatibility: hold the global tools install until every affected loop has quiesced boxes, exercises and retirement, finished active publications, retained idle recovery entries and stopped its door. Each loop then previews and applies its own digest-bound rewrite, refreshes and starts with the new tools. Finish all old record commands before global replacement. The first rewrite write prohibits old-reader rollback; a failed apply leaves the door stopped until its resumable transaction completes. Apply refuses a live service; interrupted rewrites resume and are not atomic across all files. Coordinate this record change with the accompanying behavior slice in one restart wave (``sec:superlooplane:door-request-endings``).

## [0.6.0] - 2026-11-17

### Changed

- The readable version sentence names the full public source tree before its commit. Install matching linter and pack releases together; the deploy's explicit `tools_source_commit` handover also names the public commit in build records (``spec:output:linter-build-identity``).

- Formatter refusals pin table-row and table-header ranges across overlay slots, give an ambiguous header a line, a range and an action, and name the first differing writer event. A writer refusal asks for the smallest non-private excerpt that still refuses, shared with whoever supplied the build together with its build record's identity, and states that the package declares no public issue route; a run retained by a reference-dependent list can start before the failing block (`rule:output:linter-findings-status`).

- Linter identity includes the public commit's tree, allowing equal public source to be recognized across commit histories. Version answers put their readable message first and name an unavailable artifact digest plainly. Malformed diagnostics remain visible as identified JSON error records. In-tree Meson builds use ignored `build/`; generated outputs no longer invalidate the source observer. Compatibility: the citation-sites reader requires identity, so deploy the matching `superloop-pack` and `superloop-lint` together; a null artifact digest remains accepted (``spec:output:linter-build-identity``).

### Fixed

- Inspect literal command text independently of shell and launcher body selection: every argument and redirect, including option values, positional arguments and printf/echo data, is inspected at any bounded depth of literal command text, so a visible refused path cannot hide when a recognizer picks the wrong body. Option-bearing sh/bash and dash/ksh/zsh `-c`, literal `env -S`, `stdbuf` and `flock` launch forms are interpreted with the existing parser; nonexecuting help and version queries carry no body, and unsupported command-string or launcher grammar is unresolved, with a refusal naming a supported literal-body spelling. Brace expansion is unresolved, and paths after equals, colon or attached option letters are checked. Unparseable data uses a quote-dropping lexical view, preserving ordinary prose and patterns while exposing their path fragments. Compatibility: inline protected-path data and brace-bearing text can acquire estate scope; ordinary timed builds and benign stdin controls keep their verdicts. Encoded producer output, unread script inputs, fixed refusal-family remedies and replay remain deferred (``rule:permissiontriage:command-string-scope-extraction``).

- The topology probe gives its own canned classifier a 20-second hang bound, below the harness hook timeout, so host load no longer fails an otherwise complete acceptance trial at two seconds; the deliberate 20 ms timeout trials are unchanged. Each trial's progress now names its classification reason and, when journalled, its model status and wall. Compatibility: the verdict schema and installed hook settings are unchanged; progress-line readers must accept the added fields (``prob:gates:elapsed-time-assertions-are-censused-and-rewritten``; ``prin:publictools:well-made-and-good-to-use``).

- Mail retry-clock tests hold logical time through an interrupted scan, then advance it to prove the retry; a loaded test node can no longer complete the retry before the pending-state assertion. Mail reminder and inventory log captures run in their own test processes, so another test cannot suppress their events through a shared tracing callsite; failures print the captured diagnostics. Tests only; installed mail behavior is unchanged (``prob:gates:elapsed-time-assertions-are-censused-and-rewritten``).

- A launch refused at reply readback names its published launch report on the terminal, with guidance and the exact `read-launch-report` command as a JSON string before the final `wall_seconds`; the original refusal and non-zero exit remain. In the report, `next_command` keeps the released `bind-reply LOOP RUN --step STEP --delivery UTC_INSTANT` action when the saved reservation admits late binding, or the released `settle LOOP RUN --round STEP --dry-run` action when settle's saved-record checks admit it; neither action is prescribed when its checks fail. The new `recorded_cause` names the saved cause, including a later reaping fault, and `guidance` claims no letter delivery, identifies the report's own command field, and withholds the settle preview after an unsettled observer disposition (``test:unit:launch-readback-refusal-report-retains-cause-and-remedy``; ``test:unit:launch-refusal-advice-follows-recorded-admission``; ``test:unit:launch-binding-advice-withholds-unadmitted-settlement``; ``test:unit:launch-nonbinding-refusal-prescribes-settle-preview``).

- Sign-in entry fixtures now keep executable writes and child starts in one test interval, so a child forked by another test cannot retain a writer and make the inspector report an unmeasured entry. Every sign-in report assertion prints the full report on failure, including its inspection error. Tests only; installed door behavior is unchanged (``prob:gates:load-sensitive-tests-made-deterministic``).

- Formatter refusals put the unchanged-file assurance and location first; serialization refusals name the writer detail before recovery advice, and both serialization and integrity-guard refusals give self-builders a concrete test location and other readers the build-record identity to report; only a deferred reference-dependent list adds the location caveat. Table and integrity-guard refusals use the same reader-facing order, keeping their structured categories and ranges (``rule:output:linter-findings-status``).

- The built-helper fixture now waits for its control socket to accept a connection, and reports a helper that exits before readiness. Its child, evidence and peer waits use distant 120-second hang guards. A socket pathname appearing during bind can no longer make a loaded test node refuse a healthy helper. Tests only; installed helper behavior is unchanged (``prob:gates:elapsed-time-assertions-are-censused-and-rewritten``).

- Suspended lane steps count accepted resume attempts and append each observed outcome to its record. A stop recorded before acceptance leaves no attempt; a stop recorded at the check before spawn leaves `not-started:stopped:SIGNAL`. If a signal is delivered but the watcher has not recorded it at that check, a child can start; the driver records `started-stopped:SIGNAL` if it stops that child, or the child's status if it exits first. Compatibility: the `suspend_resumes` field keeps its name and bound, but can count an attempt that did not start; a line without an outcome leaves the attempt's ending unknown (``spec:output:codex-lane-report``).

- Format emphasized footnote references with their definitions instead of rejecting them. Each block is validated with the document's actual footnote definitions as context and still chooses its own spelling, so a later fallback no longer re-spells unrelated blocks; public constructs are pinned to exact bytes. Documents without footnotes format as before, and the event comparison is unchanged (``claim:fmt:construct-fixtures-have-stable-bytes``).

- The door fixture socket test now retries its exact stub call until the listener accepts it, with a distant hang guard, and reports a server failure before listen; a loaded test node no longer turns the brief bind-to-listen interval into a connection refusal. The compute-node fixture distinguishes its own `no` mode from the outer TERM by the deadline diagnostic; the 120-second probe timeout is its hang guard. Tests only; installed doors and operator procedures are unchanged (``prob:gates:elapsed-time-assertions-are-censused-and-rewritten``).

- A permission-triage journal-lock denial now names the one unavailable caller-loop or estate journal lock, each exhausted approval-lookup or verdict-recording wait, and whether its budget came from the journal's 10 ms minimum, half the hook's remaining time, or the journal's 4000 ms maximum. It then tells the reader to retry later if needed and routes a continued refusal by reader and journal: a worker or in-session subagent reports to its loop's orchestrator; a loop orchestrator may inspect ``escalations.jsonl`` in its registered state root and reports an unreadable loop journal to the superloop. At a held estate journal it states the refusal in its own session and reports to the superloop only after the lock clears. The superloop reports a continued refusal to the owner of this hook; a host with no estate route names the current session and the owner instead of a nonexistent superloop. Lookup-only denials follow the same route. The `journal-degraded` reason is replaced on these lock paths; readers matching the whole reason must accept the new wording. Other failure reasons and decisions are unchanged. Compatibility: install the new binary; no state migration or service restart is needed (``prob:gates:elapsed-time-assertions-are-censused-and-rewritten``; ``prin:publictools:well-made-and-good-to-use``).

- The oversized model cleanup test now keeps its descendant alive for 300 seconds, far beyond its explicit 20-second cleanup deadline, so a missing cleanup cannot pass after that descendant exits by itself. Installed model deadlines are unchanged (``prob:gates:elapsed-time-assertions-are-censused-and-rewritten``).

- Judge recognized SSH payloads' absolute paths against declared domain roots by text, independent of the caller's filesystem; keep local redirects, pipe neighbors and SSH option values local. Only the bare `ssh` client is attributed: a qualified client or launcher, an assignment before the client or an enclosing shell, an `env` option, a login or interactive shell startup, an unmodeled SSH option or a command joined before the client keeps the local judgment, while ordinary timing wrappers, plain `env` and noninteractive `bash -c` keep attribution. A missing-root scope refusal names its class without echoing the path, sends a worker to its loop and an orchestrator or in-session subagent to the owner, and replaces only the exact scope-contradiction reason within the existing infrastructure-failure grammar. Compatibility: remote absolute paths under the caller's checkout or run root but outside every declared domain root are now estate-scoped, because caller-local registration describes no remote filesystem; a loop whose remote host shares those paths declares them in its domain rubric. Relative protected names, including bare remote words such as `make hooks` and `cargo test -p registry`, also become estate-scoped. Other relative words retain the documented approximation (``rule:permissiontriage:remote-scope-paths``).

- A domain-rubric root needs a component with literal text: `/`, `//`, `///`, `/*/` and other slash-only or wildcard-only roots no longer name a domain candidate for local or remote paths, where the broad ones previously matched every path. Compatibility: a rubric relying on such a root gains no domain scope from it, and an orchestrator rubric that bounded its worker rubrics with one makes the worker-rubric check refuse the worker roots it alone covered; declare a restricting root instead (``sec:permissiontriage:reason-grammar``).

### Added

- Custody campaigns retain an immutable start binding and a separate bounded recovery sequence. Failure summaries and diagnostics name the child, stage, first cause and last recovery receipt; cleanup facts remain readable after uncertainty and distinguish observed actions from resource absence. Sealer process and thread creation is denied so helpers cannot outlive a killed keeper. Direct sealers die with a killed keeper and cannot unset their parent-death signal or change the credentials that could clear it; the documented manager activation and stop limits bound orphaned generator processes. A signal descriptor records cooperative stop requests and bounds invocation-based recovery without stopping by name alone. Direct sealer status additionally compares every gid and supplementary group with the measured keeper identity before release. Accept and duplication failures retain kernel resource context, while case tests enforce their shared resource guard and keep diagnostics inside test capture. Interrupted holder-stop recovery either completes the bound stop or records an explicit unit-unloaded observation in lifecycle schema 3; operator reconciliation skips stop and reset for an already-unloaded unit and retains a live UID witness when available. Never-submitted holders are recorded as not attempted, and between-case stops do not claim a reservation. Schema-3 calibration evidence records the measured campaign owner, rejects old envelopes, and separates observation receipts from campaign roots; calibration-run prints its published matrix digest. The hard-kill procedure locates the last case without a terminal receipt and preserves runtime manifests. Operators preserve completed evidence and reconcile retained runtime objects explicitly (``sec:credentialcustody:campaign-failure-evidence``).

- Compile checked public-source identity into the linter; retain dirty state, share the installer's clean-HEAD release rule and refuse unverified producer claims outside the two-path private overlay (``spec:output:linter-build-identity``).

- Record the Python reader's implementation and version beside linter build identity when Python was read, including syntax refusals. Mixed interpreter observations refuse before verdict publication; non-Python commands need no interpreter. Build reports retain this runtime evidence (``spec:output:linter-build-identity``).

- Identify the running linter on both version spellings and every result or refusal, including build reports and audit responses. Measure the running image independently of installation sidecars; retain version and formatting access when its digest is unavailable. Compatibility: JSON envelopes gain `identity`, and version messages describe it while `fields.version` stays unchanged (``spec:output:linter-build-identity``).

## [0.5.0] - 2026-11-16

### Added

- Install the collection journal design with the tools documentation, including the staged cuts, their acceptance and deployment boundaries, and the warning that no supported command prunes the current journal (`prob:docs:collection-journal-design-joins-the-tree`).

- Add owner-invoked own-path placement preparation and a read-only orphan census. The explicit private parent is the inventory, so an interrupted placement remains discoverable without a second catalog. Launch binds the placement and grant to one preview and publishes them together; the unselected executor checks the opened root's UUID and file handle before cwd or spawn. The census takes the runs root from the registry; no workers override is required. Compatibility: deploy P1 at every reservation consumer first, refresh and restart each loop's door copy and verify its build identity before the first placement. Install the matching lane binary on the node, verify its hash against its build record, and use its placement dry run against the real parent to probe the identity interface before apply. Placement acceptance tests require that interface on their temporary filesystem and no longer skip its absence. Published placements prohibit rollback below P1. Existing runs need no migration; no door route, seed publisher, holder or cleanup is enabled (``proto:superlooplane:workspace-placement-reader``).

- Door operators get request-keyed agent usage start and finish journal lines and persisted token counts in the existing request observations. The optional `agent_expected_tokens` setting defaults to 16,384, a policy starting figure to calibrate to about twice a day's observed median, not a measured limit; a call's excess and an hour's first excess are error-severity journal lines, the hour's return under its threshold an info line, and none alters a verdict. The installed door generation's closed shape changes, and the launcher, each run's boxed helper and the door service all read it: after the tools are installed, the launcher refuses a loop's launch, resume and repin until that loop's door is refreshed, and once it is refreshed a round whose boxed helper started under the earlier release refuses its next helper request. So install the tools, then refresh and restart each door when none of its loop's rounds is in flight and before its next launch. Refresh writes the effective expectation into the generation and replaces the embedded runner. Write the key only after the install, since an earlier `install-door` refuses it, and refresh again for it to take effect. No request rewrite is needed. The alarm remains journal-only until the self-letter route and typed publisher exist (``proto:superlooplane:door-agent-token-accounting``; ``prob:door:door-agent-token-use-is-recorded-and-an-outsized-one-is-an-error``).

- Add `superloop-credential-custody` for strict parameter records, sealed-length observations and calibration identity comparisons. Meson installs it with the other public commands and its build record, and nothing calls it yet; a rehearsal needs the operator's separate root-owned installation with its reviewed parser and parameters. Each observation requires an immutable caller-owned parameter file and private sealed directories with protected ancestry before any probe or parser runs, so rehearsal operators prepare those modes explicitly. Format discovery is its own `format-discover` command with a small tagged record and an `observed` receipt, so no completion is asserted for a campaign that has not run. Children never inherit descriptors from 3 upward, process groups are cancelled before their leader is reaped, aliased identity members refuse, and text byte counts must match the frozen encoding form. Executed programs are checked under protected ancestry and run by retained descriptor; evidence and calibration ancestry are protected, with repository and dynamic-loader custody explicitly assigned to operator witnesses. Probe identities retain only SHA-256 digests, keeping arbitrary probe output out of receipts. Observation records now use schema 3 and calibration/result envelopes schema 2, binding completed campaign outputs and measured code/configuration; old success/configuration assertions and old calibration forms refuse without compatibility readers. Operators retain original campaign evidence and prepare separately protected sealed-only analysis copies. Parser-source reads deny every Git transport even when repository configuration enables one, and interpreter execution must match the retained file used for its identity digest. Root-only calibration-run, descriptors, barrier-release and completion commands reuse the bounded launcher cores, measured artifacts and public cases, retaining exclusive immutable case state and one pair at a time. The commands refuse ordinary users and require independently installed role confinement; nothing invokes a campaign automatically. Calibration-run selects its campaign with `--campaign` and refuses the old `--case` spelling; operators follow the documented one-shot per-case sequence rather than blindly retry an effect after a lost reply. The private resident driver waits for captured-barrier inventory and release requests, polls invocation-bound completion within the same case deadline, and retains the keeper until a read-only client has observed completion. A private authenticated request core retains its connection-bound peer while the keeper processes administrative metadata; the existing status endpoint refuses these actions. Launch-policy schema 2 separates the fixed direct-sealer construction from the five unit roles and refuses the obsolete sealer-unit form. Output binding loss latches uncertainty and records its refusal class independently of output verification, so restoring a swapped output cannot reopen success. A private two-sealer core now passes pipe capabilities directly to a measured native image, observes EOF without reading plaintext, bounds diagnostics and sealed output, and cancels failed cases through the creation manifest; capture contradictions also latch uncertainty and terminal receipts retain the original cause across custody or publication failure; direct sealer children now require Landlock ABI 6 with signal and abstract-socket scoping, read only the single host-key file, and are refused new filesystem write opens, socket creation, cross-process resource limits, kernel keyrings, IPC and process-group/session changes; cancellation also targets the retained leader pidfd; manager startup is quiet and artifacts are bounded at 64 MiB; private runtime FIFOs retain keeper writers until matching fixture descriptors are captured and leave a protected creation manifest; a private pinned manager CLI adapter builds closed unit vectors and compares bounded invocation-bound property replies; a retained keeper core binds stopped process identity and a bounded administrative status socket, quarantining ambiguous failures; a private external observer checks the stopped fixture’s exact descriptor inventory and each direct sealer’s own confinement status; a private release core binds its immutable inventory receipt and persists single-use intent before pidfd continuation; one null-device standard-stream template binds manager submission and inventory; the private observer protocol transfers only an observation-only retained pidfd after checking the peer lacks signalling capability in every set; the peer is pinned by the connection’s kernel pidfd without a numeric fallback; a native namespace peer witnesses successful handoff without signalling authority; a private completion core retains invocation-bound generator results before holder cleanup and requires both sealer EOF/exit results and synced immutable outputs before its exclusive completion receipt; a private read-only completion transaction binds retained generator and sealer results to a fresh nonce and a live kernel-pinned keeper connection; its private path-opening adapter requires an immutable measured control manifest and protected socket, rechecks retained objects and measures peer birth without observation capability; valid terminal evidence survives expiry before holder cleanup, and manager construction is confined to the keeper; completion requests generate their own kernel-random nonce and compare the connection-pinned keeper’s measured process start time; a private sequential campaign core publishes a bounded matrix only from revalidated completed case evidence and stops on the first failure; the schema-2 matrix additionally retains measured sealed-output digests and configuration bindings, with a protected private handoff reader; observation-record integration remains separate. Open and spawn refusals retain numeric errno and descriptor/resource context without leaking paths or foreign diagnostics (``guide:credentialcustody:observations``; ``sec:credentialcustody:launcher-cores``; ``sec:credentialcustody:sealer-core``).

- Add the rehearsal-only `credential-fixture` build artifact with two named synthetic streams, a cooperative start barrier and explicit negative cases. Ordinary installation omits it; a rehearsal operator stages its reviewed binary and build record separately. Its strict public-only case may be root-owned 0444 for a manager-allocated non-root identity; private observation inputs retain their existing custody (``sec:credentialcustody:fixture``).

- Read and retain optional own-path placement facts in protected plans, binding the owner-held grant to a filesystem UUID and directory file handle. Reservation byte readers reject duplicate placement-path keys before accepting decoded values; unrelated duplicate keys and records without placement keep their existing behavior. No writer, execution route, cleanup operation or node payload is selected. Compatibility: deploy these readers at every reservation consumer before a later writer adds placement; that writer raises the rollback floor. Existing runs need no migration or service step (``proto:superlooplane:workspace-placement-reader``).

- Prepare an unselected node-executor library for exact commands in a reservation-declared workspace, with a retained cwd, explicit environment, one sequence deadline and node-measured outcomes. It provisions nothing and writes no request record; no installed command or door route selects it, so deployment needs no rewrite or restart. Later callers still require the workspace readers before publishing effects (``proto:superlooplane:workspace-node-executor``; ``prob:door:w2b-node-executor-runs-in-the-declared-workspace``).

- Add dedicated private door receivers that retain the entry and identity program and enter the registered loop with a minimal environment. No door caller or installed generation selects them yet: ordinary entry, running doors and direct triage keep their existing behavior. This preparation needs no hold, per-loop refresh or restart. A manually invoked private word requires its seven-role rights frame and refuses a missing socket or mismatched image before entering the loop (``claim:loophome:door-receiver-retains-entry-and-isolates-consumer``).

- The lane tools now read the workspace stage's records before any program writes them: an optional workspace grant in a protected run plan, retained through the pinned read, round resume, door re-pinning and interrupted recovery; schema-seven compute-workspace request records, including a sequence whose overall deadline expired between steps; and schema-six preflight refusals named `door-workspace-unregistered`, `door-workspace-context-differs` or `door-workspace-protocol-refusal`, or the shared `door-caller-authority-refusal` and `door-review-compute-refusal`, which carry at most the first 65,536 raw bytes of the refused frame, marked truncated when the frame was longer. A build carrying an earlier form of these readers refuses such a truncated prefix and this one refuses that form's longer evidence; nothing writes either yet, so no record needs a rewrite, and a later writer of these refusals needs this release deployed first. Legacy `door-request-refusal` and `door-changed-ref-refusal` records still admit their original bounded raw arguments even when those arguments resemble the new tagged form; existing run listings remain readable. Only an explicit launch declaration, below, writes the grant; nothing writes the request forms yet and the door selects no workspace operation, so existing runs, reservations, request records, door modes and node payloads behave as before. The request reader's refusal of an unsupported schema now reads `schema must equal 6 or 7`, and the learned-index status and rebuild messages name schema seven beside six; `requests rewrite` and `requests rebuild-index` leave schema-seven records unconverted. Deploy with no rewrite and no service step; once a later release writes a workspace declaration or record, the loop cannot roll back below this release (``proto:superlooplane:workspace-readers``; ``proto:executecommand:compute-workspace``; ``prob:door:w1-workspace-contracts-and-readers-land-first``).

- Launch accepts `--compute-workspace JSON` for a new run: the dry run shows the declared grant and its digest, and the apply, repeating the declaration with `--expect-digest`, records the grant once in the run's protected reservation and plan before the home is built. The grant is immutable: preparation retries, later rounds, door re-pinning and recovery keep it, and a different grant needs a new run. Its baseline environment is shown to workers, previews, records and the judge, so the declaration must acknowledge it as public, and duplicate names and recognizable credential names or values refuse without echoing them; that recognition is limited and is no secret detector. Duplicate resource names in the grant refuse rather than keeping the last value. The run's mail birth is reserved before its preparing reservation is published, as for an undeclared launch, so an interrupted preparation never names an unreserved birth. A declaration also requires the loop's `workers.toml` to publish `workspace_policy = { quick_policy_digest = "HEX", blacklist_digest = "HEX" }` matching the grant. Without the argument and the table nothing changes: undeclared launches write the same reservation and plan bytes, and no workspace execution route opens; the one change they see is which refusal comes first, since a fresh launch reads an existing reservation before probing the entry program, box and proxy, so a malformed one reports its `uid-table` read refusal first. The workspace readers above are the floor for any declared run. Before any loop's `workers.toml` carries `workspace_policy`, install this release's `superloop`, `worker-run` and `superloop-lane`, refresh each loop's door copy with `install-door` and restart its door service, and let every run whose boxed helper started under an earlier release end: each of these validates the settings, and an earlier one refuses the table as `unknown-setting`. To roll back below this release, first remove `workspace_policy` from every loop's `workers.toml`; keep the reservations of declared runs, which the readers still resume (``proto:superlooplane:workspace-launch-declaration``).

- Inbound mail binding and verification can retain received custody through a selected library session, with distinct operations, unchanged pin records and read-only verification. The selected library session retains the existing pin record format (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

### Changed

- Pin formatter refusal locations across one or more overlay slots, including LF and CRLF padding and multibyte prefixes, through check and write mode. The line and byte position refer to the unchanged complete input (``test:integration:refusal-locations-cross-overlay-slots``).

- Formatter writer refusals now use `serialization_failure` instead of `source_parse_failure`, identify the block's starting line and byte position, and suggest simplifying it or reporting it with the formatter version. Ambiguous table rows name a line and give their original byte range. Callers must recognize the new kind; exit statuses and refusal to overwrite rejected files are unchanged (``rule:output:linter-findings-status``).

- The exec wrapper uses textwrap 0.16.4 with the ICU line breaker. Non-ASCII text may wrap at different positions in calligraphic output; plain output is unchanged (`sec:publictools:build`).

- The Markdown formatter uses the adopted upstream writer 23.0.1, retaining reference labels, authored code spans and blank-line padding. The writer now receives the parser flags and uses Unicode reference-label comparisons. Compatibility: after the rebuilt linter is deployed, `superloop-lint fmt --check` flags tables whose separators previously omitted code spans from header widths; run the rebuilt `fmt` over repositories held to this linter to size separators to the whole header cell. Escaped entities formerly refused by the integrity guard now format successfully; the unchanged guard still refuses changed document events (`sec:publictools:build`).

- Chat export uses MiniJinja 3 with explicit Serde contexts, retaining HTML escaping and its single safe Markdown value. The embedded-template feature set stays limited to macros, cross-template operations and Serde (`sec:publictools:build`).

- Build Unix process and namespace operations against nix 0.32. The workspace uses none of the changed socket-accept or splice interfaces; no command form or operator action changes (`sec:publictools:build`).

- The helper-parent lock regression observes the exact mailbox lock's waiter in `/proc/locks` before releasing its holder, deriving its device and inode token from the kernel holder line rather than `stat`, including on btrfs. No installed behavior changes (``test:unit:live-round-parent-publication-takes-mailbox-lock``; ``test:unit:mailbox-waiter-uses-kernel-holder-device``).

- The public helper-stop recovery rehearsal checks the retained-letter refusal and the complete resumed recovery on one raced record per reply variant, preserving every assertion while removing duplicate setups. Its hidden library stop bound is injected after the real helper is paused at the unlink event; installed launches keep 90 seconds (``test:integration:public-helper-stop-recovers-resumed-reply``; ``test:integration:public-helper-stop-recovers-resumed-no-reply``).

- Keep ordinary mail preparation off the retained delivery history with a writer-owned lookup rebuilt at restart and updated after durable transitions. Delivery checks and record formats stay unchanged; the service still reads history for retention and exceptional recovery, and still counts staging across mailboxes. Install the binary and restart the mail service; loops need no mailbox rewrite or resubmission (``proto:loophome:mail-preparation-index``).

- An allow-mode door releases its admission slot after the durable effect and sent final reply, before joining its advisory agent. Later calls from that worker can overlap agent work and see judgement history before the earlier verdict is recorded; learning and correction authority do not change. The waiting publication gets a fresh, uncredited lock-admission allowance of at least 300 seconds or the original request deadline plus maximum credit if later, with failures visible in the journal and status and retained for recovery. Hold new requests and require `unpublished_effects` to be empty before refreshing and restarting each door; no record migration is needed (``rule:superlooplane:door-request-admission``).

- The public resumed-launch fixture waits for reservation publication events instead of polling against a ten-second deadline; its 180-second hang bound does not select a launch outcome (`public_resumed_launch_uses_real_work_scope`).

- Pin the public rollback retention boundaries with a live work process, an in-place changed request and a durable dispatch intent. These test-only controls distinguish unsafe restoration and deletion from the supported live retry; they add no recovery command (`public_resumed_rollback_retains_dispatch_intent`).

- Exercise five real public resumed-launch refusals with exact rollback and an identical retry: inspector, helper pin, stale socket, credential thread start and readiness. The fixture checks both reply and failed histories, preserves the explicit thread choice, and confirms scope teardown; vendor execution remains synthetic. Tests only (`public_resumed_inspector_refusal_restores_and_retries`).

- Exercise a complete resumed host launch in a real work scope with a declared driver/vendor stand-in, actual helper peer checks and settlement, and confirmed scope teardown on both success and refusal. Tests only; the five rollback refusals are not claimed by this foundation (`public_resumed_launch_uses_real_work_scope`).

- Exercise a positive resumed-launch preview with canonical mail provisioning and the real built helper preflight, preserving the reservation and run files. This changes tests only; the five live rollback refusals remain a separate acceptance (`public_resumed_preview_uses_canonical_custody`).

- Pin live rollback and failed-round choice preservation over a production-published workspace grant and placement, including the exact settled reservation bytes; the public inspector-refusal case also restores and retries a placed `alpha/R` (``test:unit:live-round-rollback-restores-placed-reservation``; ``test:unit:failed-round-choice-survives-live-rollback``).

- After a failed boxed round, `launch LOOP RUN --round STEP` now refuses until the launching loop chooses `--fresh-thread` or `--resume-thread`. Settlement keeps the observed or requested thread, or explicitly records its absence; with no recorded thread only an explicit fresh choice is available. The dry run shows the choice and whether session files exist, without promising vendor acceptance. Reply-settled rounds and host-lane choices are unchanged (``test:unit:failed-round-choice-is-explicit``; ``test:unit:failed-round-settlement-keeps-thread-provenance``).

  Compatibility: before making a new settlement, replace every launch and settlement program copy used for these runs, and let no settlement begun by an old program complete across the handover. Older launchers do not enforce the choice; additive record members do not establish a reader floor. This conclusion comes from reading the old release's source, not from running its binary.

- Door request operations reuse their first collection read for door projections until that request-lock hold ends, replacing the view after their own confirmed collection commits. Helper preview and commit still read live state and retain their conflict checks, so independent permission writes and appended journal lines are preserved. This removes repeated whole-journal reads from a hold without changing record formats, the helper protocol or lock rules. Installed commands gain it immediately; refresh and restart each door after its in-flight requests finish to update its own copy (``prob:door:door-parts-contend-for-the-request-lock-within-one-request``).

- Policy publication now evaluates all classes from one inventory, and the lane and permission helper use identifier lookups for collection reconciliation instead of repeated scans. Modes, refusals, disposition order, record schemas and the helper protocol are unchanged. Audit-only publications still need no inventory. Install the lane and permission helper together, then refresh and restart each door after its in-flight requests finish; existing door copies retain the old cost until refreshed (``prob:door:door-parts-contend-for-the-request-lock-within-one-request``).

- Door request transactions skip their final policy publication only after the learned-index write and its first publication, including the directory sync, have succeeded. A failed write or publication still gets the existing final recovery attempt. Successful transactions have one fewer policy attempt in the request-lock release line and shorter holds, especially with large collections; record formats and lock rules are unchanged. Installed commands gain this immediately; an existing door gains it after refreshing its own copy and restarting its service (``prob:door:door-parts-contend-for-the-request-lock-within-one-request``).

- Door request writers now wait in arrival order within one process, including unnamed mode writes and concurrent phases of the same request. A retry keeps its place; expiration, refusal and unwinding remove it. Newer writers in that process cannot repeatedly overtake an older waiter. Readers and other processes still contend through the operating system lock; transaction work, acquisition deadlines, wait credit and admission remain unchanged. Commands use the new ordering from installation; a door needs its own refresh and restart after in-flight requests finish. Unnamed exclusive waits, such as a request's first mode check, now also appear in the existing `door-request-lock` wait lines with a null request identifier. No configuration or record migration is needed (``prob:door:door-parts-contend-for-the-request-lock-within-one-request``).

- Door request projection computes each record’s lookup key once instead of hashing it again for every candidate. The first matching row and the complete projected record stay unchanged; no lock, helper call or publication moves. This reduces record-transaction work and shortens holds as collections grow. Existing doors gain the improvement after their own refresh and restart; finish in-flight requests first. No record migration or operator configuration change is needed (``prob:door:door-parts-contend-for-the-request-lock-within-one-request``).

- Door request writers now report one bounded `door-request-lock` release line with the operation, request identifier when known, acquisition wait, hold time and named transaction phases. This diagnoses queue stalls; lock scope, ordering and deadlines are unchanged. Commands that take the exclusive lock in their own process, such as the owner's changing `requests` commands and retirement, print the line on their own stderr as soon as the new binary is installed; existing door copies show the lines only after their per-loop refresh and restart; let in-flight requests finish first. Request contents and filesystem paths are not included (``prob:door:door-parts-contend-for-the-request-lock-within-one-request``).

- Prepare the library contract for three door entry operations, with fixed capability roles and a sealed, bounded invocation. No production caller or installed command changes; no new operator preparation is required (``claim:loophome:door-frame-fixes-local-entry-custody``).

- Mail binding’s release sentinel now follows the test-only admission hook itself, and acceptance pins override refusal before plan reads and refusal of a changed prior binding. Production command behavior and record formats are unchanged (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- `bind-mail` and both `launch … --round` modes now retain received configuration, storage, identity-program, journal and run custody through binding or read-only verification. Install with neither command in flight, then rerun an identical binding and a settled run’s dry resume. The reply entry’s owner, mode, ACL and link requirements now apply to these commands too; provisioner-written homes and recorded bindings need no migration. Unset `ENTER_LOOP_REGISTRY`, even an empty or canonical value: `bind-mail` newly refuses it before plan reads, while resume refuses after its existing plan and reservation reads. A process crossing the install refuses `anchor-missing` with its selected operation or `verified-prefix` before publication or preparation; rerun it afterwards. Running containers are unchanged until their next resume (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:inbound-binding-retains-custody``).

### Fixed

- Make door compute deadline and disconnect tests decide by readiness and controlled phase clocks; require typed fixture endpoints and reconcile answer output counts. Compatibility: test fixtures only; installed door behavior is unchanged (``sec:superlooplane:door-test-fixtures``).

- Claude-home lock coverage now exercises the deployed five-second limit directly, so changing it cannot pass by supplying a separate test budget. Installed lock behavior is unchanged (``test:unit:claude-directory-lock-refuses-with-path-within-bound``).

- Permission-triage model and journal tests now start short timeout claims after fixture readiness, use held events for ordering, and give ordinary fixture runs distant hang guards. Their interrupted fixtures outlive the model run's hang guard, so a missing kill or group kill fails the test instead of passing after the fixture exits. A loaded test machine no longer changes their verdicts. Installed time limits and behavior are unchanged (``prob:gates:elapsed-time-assertions-are-censused-and-rewritten``).

- Selected fake topology rosters now have a 120-second per-trial hang bound, over sixty times the largest trial wall measured under node load; their outcome assertions and full-roster deadlines are unchanged. Release builds still refuse test rosters (``prob:gates:elapsed-time-assertions-are-censused-and-rewritten``).

- A launch that refuses at reply readback now leaves a readable launch report with its cause and next command while still exiting non-zero. A later digest-bound settlement archives that refused report before publishing the recovered report; no reply binds automatically (``test:unit:launch-readback-refusal-report-retains-cause-and-remedy``).

- A repeated late `bind-reply` no longer suggests failed-round settlement when the last round is already settled, even if the run remains failed; the ordinary phase refusal applies (``claim:superlooplane:late-reply-recovery-keeps-delivered-replies``).

- Correspondence transport failures now print `failure=exit status=N`, `failure=timeout call_limit_ms=N`, or `failure=signal signal=SIGNAME` beside `SSH-FAILED`. An optional `stderr_truncated=true` marks a cut; the last field is `stderr_last_line`, either `(none)` or a quoted, bounded diagnostic with the current cursor redacted and equals signs escaped. Compatibility: the deployed client printed only `host=NAME SSH-FAILED`; install the new client and let exact-line readers accept these appended fields and parse the last field as quoted data. Cursor files, exit codes and feed verdict lines are unchanged (``prob:watchers:correspondence-client-names-a-failed-transports-status-and-error``; ``prin:publictools:well-made-and-good-to-use``).

- Door test fixtures expose an owned client whose answer read consumes validated progress frames; raw wire reads require an explicit opt-in. The sized-run test waits for each resumed reader to finish after proving the writer can acquire without waiting. Tests only; installed doors and operator procedures are unchanged (``sec:superlooplane:door-test-fixtures``).

- Door test replies use a shared final-status reader across service, compute, concurrency and startup fixtures; intermediate protocol events are requested explicitly. Lock-wait progress cannot be mistaken for an answer. Tests only; no installed behavior or deployment procedure changes (`prob:gates:elapsed-time-assertions-are-censused-and-rewritten`).

- Correspondence subprocess checks now give executable readiness a distant hang guard and use publication itself to prove cursor-lock ownership. Unexpected child results name their exit status and stderr with a bounded stdout tail, and the slow SSH fixture stays beyond its five-second cutoff (``prob:gates:elapsed-time-assertions-are-censused-and-rewritten``; ``rule:conformance:ordering-and-timing-evidence``).

- The build-child limit regression observes the direct child’s unreaped successful exit before starting its drain budget and requires completion with an indefinitely held pipe. Scheduler delay no longer decides whether its evidence is a child wall end (``test:unit:build-children-have-stream-and-time-limits``).

- Request-wait regressions use the store’s existing logical clock: an immediate result credits no pause and timeout credits exactly the requested second. Installed wait deadlines and pauses are unchanged (``test:unit:requests-wait-immediate-run-and-usage``; ``test:unit:requests-wait-timeout-has-no-rows-and-a-refusal``).

- Claude-home lock coverage checks the five-second budget in exact logical 25 ms steps; public command cases keep the full-budget lower bound and a distant hang guard, without a scheduler upper-bound verdict. Installed lock limits are unchanged (``test:unit:claude-directory-lock-refuses-with-path-within-bound``; ``test:integration:claude-preparation-preview-and-apply-refuse-locked-loop``; ``test:integration:claude-move-preview-refuses-locked-loop``).

- The Markdown writer validates retained code-span spelling inside table cells consistently with its renderer, so a literal or escaped pipe beside emphasis or bold does not trigger a false serialization refusal. Exact source/event matching and validation of the surrounding block remain required. Serialization refusals name the starting line of the buffered block, including after overlay slots (`prin:publictools:well-made-and-good-to-use`).

- Door transport tests decide disconnect, receive expiry, child exit and input release from their events, with distant hang guards instead of short fixture windows. Installed programs and door deployment are unchanged (`prob:gates:elapsed-time-assertions-are-censused-and-rewritten`).

- The unreaped-feeder regression checks the process-state branch directly, so a corpse and a deadline cannot pass as the same negative reading and scheduler delay cannot decide the verdict (``test:integration:an-unreaped-corpse-is-not-a-feeder-still-reaching-its-exec``).

- Registry capture coverage now gates pipe output and child exit separately, retaining the late stderr and unsuccessful-exit checks without scheduling sleeps or lower elapsed-time verdicts (``test:crate:registry-capture-waits-for-child-and-both-streams-under-load``).

- The retained credential-authority regression now observes its completed publication pass and joins through a completion event, preserving replacement-home and evidence checks without short elapsed-time verdicts. The deployed authority cadence is unchanged (``test:unit:service-credential-authority-retains-custody``).

- A repeated late `bind-reply` names the settlement recovery only for the active failed round. Repeating an earlier round’s binding after a later failure keeps the ordinary phase refusal, instead of suggesting a recovery that cannot admit that step (``claim:superlooplane:late-reply-recovery-keeps-delivered-replies``).

- Door transport tests distinguish pre-spawn refusal from running-child expiry by a test-only spawn hook, without a node-speed verdict; deployed deadlines are unchanged (`[ORCHESTRATION-rule:conformance:ordering-and-timing-evidence]`).

- Door transport deadline fixtures consume lock-wait progress before checking the final reply, using the shared bounded frame reader; deployed behavior is unchanged (`[ORCHESTRATION-rule:conformance:ordering-and-timing-evidence]`).

- Build-child regressions now check named timeout evidence without an elapsed-time verdict; retained-pipe coverage waits for completion while its holder remains alive. Production limits are unchanged (``test:unit:build-children-have-stream-and-time-limits``; ``test:unit:build-runner-bounds-retained-pipe-after-stop``).

- Request-reader regressions now order writer publication through contention events and check deadline credit with the existing fixture clock, so scheduler delay cannot decide their verdicts. Installed lock limits are unchanged (``test:unit:request-reader-outlasts-slow-writer-sync``; ``test:unit:request-reader-refuses-after-lock-bound``).

- The helper dead-driver regression now observes its unknown-identity measurement before releasing the driver-end case, and requires reaping and removal evidence without a ten-second elapsed verdict or finite child lifetime. Production behavior is unchanged (``test:unit:helper-reaps-dead-driver-through-built-process``).

- Silent-helper cancellation tests now distinguish the control request from client disappearance and require completion plus stop/wait evidence from a child with no natural end, instead of a five-second elapsed-time verdict. Installed behavior is unchanged (``proto:superlooplane:container-attempt-completion``).

- Helper wall-stop coverage now waits for completion and checks the named wall cause against a child with no natural end; node scheduling no longer decides an elapsed-time verdict. Production deadlines are unchanged (``test:unit:helper-wall-stop-retains-cause-in-outcome-and-round``).

- Door sized-run waiters remain parked after their reads while the writer publishes, replacing a fifteen-second performance verdict with lock ordering. Refusal-frame comparisons use the peer’s encode/decode form; retained-reader fixtures assert the injected zero drain and observe early runner completion. Installed behavior is unchanged (``prob:gates:elapsed-time-assertions-are-censused-and-rewritten``).

- Helper retained-reader tests now inject drain expiry and wait for holder, runtime-stop and cleanup events, with distant hang guards instead of short scheduling windows. Deployed helper deadlines and cleanup behavior are unchanged (``proto:superlooplane:container-attempt-completion``).

- An over-budget round with a letter-delivered reply can recover through `bind-reply` after the missing-binding readback refusal, then digest-bound `settle`; the public regression reproduces the unbound preview refusal and the successful reply settlement (``claim:superlooplane:late-reply-recovery-keeps-delivered-replies``).

- Repeating `bind-reply` after a late binding now names the existing binding and gives the `settle --dry-run` recovery route instead of claiming that only a started or settled run may bind (``claim:superlooplane:late-reply-recovery-keeps-delivered-replies``).

- A reply left unbound when launch refuses at readback can now be recovered: run `bind-reply`, then preview and apply `settle` with its digest. Only the selected last failed round with the exact missing-binding refusal and no reply or reply binding is admitted; other failed runs still refuse. Deploy is a notice: running launchers keep their code, and the new binding command can recover an existing matching refusal without a record migration (``claim:superlooplane:late-reply-recovery-keeps-delivered-replies``).

- Resuming a failed boxed round now checks session files against that run’s allocated worker, rather than the allocation block’s base. A run refused for this mismatch can repeat its preview after installing the new lane command; foreign-owned session files still refuse (``claim:superlooplane:round-inspection-uses-the-allocated-worker``).

- Door class, full-store and mode-exercise fixtures consume lock-wait progress before reading their final reply. This removes first-frame assumptions from these tests without changing installed doors (``prob:gates:load-sensitive-tests-made-deterministic``).

- Meson lint, release, Cargo and slow-suite limits now leave headroom for loaded runs and end hangs rather than refusing healthy checks. Installed commands are unchanged (``prob:gates:elapsed-time-assertions-are-censused-and-rewritten``; ``prob:build:release-linter-check-timeout-from-measured-wall``).

- The steward overlap harness now waits for its fixture's entered event under a distant guard; delayed scheduling no longer reports a missing lock holder. Installed steward behavior is unchanged (``prob:gates:elapsed-time-assertions-are-censused-and-rewritten``).

- Three permission-triage topology assertions now share the same implemented-roster fixture result, avoiding two duplicate 345-trial probes while retaining each status, stderr and verdict check. Installed topology behavior is unchanged (``test:integration:disabled-table-rows-are-candidates-and-do-not-block``; ``test:integration:fix-implemented-roster-reaches-ready``).

- The topology ceiling fixture now gives its version preflight a distant test-only hang guard while keeping the 20 ms trial ceiling, so a delayed process start cannot turn censored-trial evidence into an infrastructure exit. Deployed topology ceilings and verdicts are unchanged (``test:integration:bite-two-generated-counts-and-censored-latency-survive-failure``).

- The correspondence harness now checks admin-only feed delivery and an empty watch's deadline separately, so a 250 ms watch window cannot turn node scheduling delay into a failed combined case. The deployed poll and watch behavior is unchanged (``test:integration:release-harness-keeps-all-correspondence-pins``).

- The correspondence watch harness now checks immediate expiry and an empty-then-content repoll as separate events; content delivery has a distant hang bound. These checks no longer require two transport calls within 500 ms, and deployed watch behavior is unchanged (``test:integration:release-harness-keeps-all-correspondence-pins``).

- Correspondence feed tests now decide empty, admin, partial-failure and watch-expiry verdicts on a stepped clock; the binary harness retains content, cursor, refusal and SSH timeout checks without short polling verdicts. The installed client still uses the system clock and the same SSH transport, and its poll and watch output, exit codes and deadlines are unchanged; the clock and reader its feed core now takes are internal and add no setting, environment variable or argument. Compatibility: operators need no configuration or state change when installing this build (``test:unit:stepped-watch-expires-after-empty-rounds-and-cuts-final-round``; ``test:unit:stepped-poll-distinguishes-empty-admin-content-and-floor``; ``test:unit:stepped-poll-keeps-partial-total-and-over-budget-failures``; ``test:unit:stepped-failed-transport-does-not-advance-cursor``).

- A run whose driver failed after its bound reply was read back can now be settled. Both launch paths leave it `failed` with its round `failed`, the reply retained and no settlement refusal, a state every command but `retire` refused; `settle LOOP RUN --round STEP --dry-run` and then its `--expect-digest` apply now re-read the reply against its delivery, end the round `settled` with that reply and the run `settled`, keep `driver_end` unsuccessful as the record of the failure, and publish the recovered launch report, after which the next round resumes the recorded thread with no choice owed. A failed round that `settle` still refuses now names each recorded term of that state: its driver and helper end states and successes, its readback end and reply, any pre-driver failure and any recovery record's state. Compatibility: no record shape changes and runs already in this state need no migration; install the lane program before settling them (``test:unit:driver-failed-after-readback-settles-with-its-reply``; ``proto:superlooplane:failed-round-settlement``).

- The permission-triage two-stealer test now gives each of its five channel events a distant 120-second hang guard, so a delayed test thread cannot look like a failed lock ordering. The deployed lock wait is unchanged (``test:crate:journal-two-stealers-restore-during-release``).

- The permission-triage no-stdin fixture now uses a 120-second hang guard for its five usage and version invocations, so load cannot make a healthy hook outlive a two-second sentinel. The tests still fail if the hook waits for input; deployed hook behavior is unchanged.

- The permission-triage failed-kill fixture now starts its short model deadline after its descendant records readiness, and checks that descendant is still alive when the failed kill returns. A loaded shell start no longer makes a missing PID look like a failed cleanup; the deployed model deadline is unchanged (``test:crate:failed-group-kill-bounds-helper-joins``).

- The permission-triage zombie-lock fixture now waits for its shell's exit without reaping it, so node load cannot turn a 10-second fixture poll into a failed lock-recovery test. Deployed lock recovery is unchanged (``test:integration:a-zombie-lock-holder-is-dead-for-stale-recovery``).

- The permission-triage lock-recovery test checks that its unreaped holder is actually a zombie before testing recovery, so a different process state cannot satisfy the fixture (``test:integration:a-zombie-lock-holder-is-dead-for-stale-recovery``).

- Permission-triage's no-input fixture now ends its deadline process and its sleeping descendant as a group, leaving no orphan after the test succeeds (``test:integration:real-binary-exit-status-usage-and-argument-contract``; ``test:integration:version-does-not-read-stdin-and-prints-version-and-digest``).

- The same no-input fixture now sleeps briefly between PID and reap event checks, avoiding a busy core while retaining the 120-second hang guards (``test:integration:real-binary-exit-status-usage-and-argument-contract``).

- The failed-kill test now holds its descendant on a pipe until the runner returns, so the helper-join claim follows an event instead of a 30-second fixture lifetime (``test:crate:failed-group-kill-bounds-helper-joins``).

- Ordinary permission-triage tests now pin the unchanged 120-second topology default directly and prove timeout, group kill, and reap with a shorter override; the full 120-second run remains available on demand (``test:unit:unconfigured-ceiling-is-the-pinned-production-maximum``; ``test:integration:short-ceiling-times-out-and-reaps-version-process``; ``test:integration:actual-production-ceiling-times-out-and-reaps-version-process``).

- The topology ceiling matrix now checks recorded walls on its existing 20 ms trials, with one separate real half-second process wait; ordinary gates no longer repeat that wait across 171 trials (``test:integration:topology-ceiling-trials-account-for-short-real-wait``; ``test:unit:one-half-second-process-wait-reaches-its-ceiling``).

- The pack cut replay now judges the hung linter's 120-second refusal and retained diagnostics without an upper wall verdict; the deployed route timeout is named and pinned, and the real route test still spends that timeout (``test:unit:route-citation-timeout-is-pinned``; ``test:integration:cut-route-refuses-a-hung-linter``).

- Ordinary pack tests now prove a hung citation linter's refusal, both kept streams and group reap with a short in-process bound; the unchanged 120-second binary replay is available on demand (``test:unit:resolved-sites-timeout-retains-diagnostics-and-reaps-group``; ``test:integration:cut-route-refuses-a-hung-linter``).

- A first-dispatch helper-stop refusal now preserves the observer’s actual stop result. Recovery no longer accepts an observer merely because it is absent; a premature observer exit still refuses settlement. Compatibility: running launchers keep their old accounting (``test:unit:dispatch-observer-end-precedes-helper-stop-refusal``).

- The boxed helper now removes its control pathname before draining queued stop connections and closing the listener, answering requests that already reached it. Errors from peers drained after cancellation are logged without failing an otherwise clean stop; the honoured controller request and listener errors still propagate. The launcher still requires the helper's successful exit. Compatibility: deploy the host wait fix with this close fix; installation does not replace an in-flight helper (``test:unit:helper-close-answers-every-queued-control``).

- A launcher now waits for its exact helper child after a failed stop handshake and proceeds to settlement only after a successful exit. Non-zero exits and the existing 90-second timeout retain both the handshake and exit errors; a successful exit keeps the handshake error in its recorded helper-end detail. Compatibility: new launchers tolerate the close race in an older helper; a launcher already running retains its old stop behavior (``test:unit:helper-stop-waits-for-exit-after-handshake-failure``).

- A resumed round left awaiting settlement after a helper-stop error can now be recovered with its original `launch --round STEP --dry-run`, then the preview's digest. Admission requires a completed successful driver end, no helper end recorded unsuccessful, and the existing process-absence and evidence checks. A recovered reply settles normally; without a reply, complete `settle` and explicitly choose the next thread. Compatibility: install the matching launcher and private settlement entry before recovery; a running launcher keeps its old code (``test:integration:public-helper-stop-recovers-resumed-reply``; ``test:integration:public-helper-stop-recovers-resumed-no-reply``).

- A default door test now checks that two pending agent judgements release the request writer lock, using entry and release events instead of the on-demand six-second credit fixture. Deployed lock and agent behavior is unchanged (``test:unit:door-pending-judgements-release-request-writer-lock``).

- The driver-follow bounded-wait test now runs through its child-owning 120-second hang guard, so a hung command is stopped and reaped rather than leaving an unreachable elapsed-time check after `.output()`. Its one-second minimum and document assertions remain (``test:integration:bounded-wait-emits-state-only-and-keeps-offset``).

- The request reader's renewed-budget test releases its competing writer on the observed contention hook and checks that the hook fired; a 300 ms fixture delay no longer spends the reader's one-second real budget. Deployed reader budgets are unchanged (``test:unit:request-reader-renews-budget-per-read``).

- The store lock-retry credit and deadline tests now use a test-only clock, including progress frames at each 50 ms threshold. The six-second service integration proof remains available by its documented on-demand command and no longer runs in ordinary or Meson slow gates; deployed lock and agent budgets are unchanged (``test:unit:request-lock-clock-credits-exact-contention-and-expires``; ``test:unit:door-wait-credit-announces-fifty-ms-steps-and-caps-deadline``).

- The receive deadline tests now check the input pump's deadline with a held-open partial packet and start the recording fixture's deadline after its request is filed, so durable mediation work cannot decide the test. The deployed receive deadline and packet handling are unchanged (``test:unit:door-input-pump-deadline-before-packet-keeps-ref-not-reached``; ``test:unit:door-receive-deadline-before-packet-records-not-reached``).

- The driver-follow bounded-wait test keeps its one-second minimum and uses a distant hang guard instead of treating three seconds of loaded-node wall time as a failure. The command's wait setting is unchanged (``test:integration:bounded-wait-emits-state-only-and-keeps-offset``).

- The compute refusal fixture now waits for its filed request event before adjudicating it; compute announcement and admission tests use distant frame and effect hang guards. The two-box admission fixture checks release and distinct records without a short wall limit. Deployed admission and request deadlines are unchanged (``test:unit:door-compute-deadline-refusal-names-the-owner-bound``; ``test:unit:door-two-boxes-share-the-bounded-store-wait``).

- The request-store contention tests now decide by the named lock refusal and holder evidence instead of 500 ms and one-second upper wall bounds. The request deadlines and lock handling in deployed commands are unchanged (``test:unit:request-writer-deadline-names-lock-wait-and-holder``; ``test:unit:request-reader-renews-budget-per-read``).

- The helper's absent-launcher test now waits for the observed zombie state, with a distant hang guard, before checking that the unreaped launcher is treated as absent. Deployed process classification is unchanged (``test:unit:helper-detects-the-launchers-absent-process``).

- The trickling-peer deadline test now keeps its writer socket open until the frame read returns, so a loaded reader observes the deadline rather than an early end-of-file. The door's frame deadline is unchanged (``test:unit:door-frame-deadline-bounds-a-trickling-peer``).

- Busy-admission exercise tests now carry a controlled admission clock into the fixture service thread and prove one refused attempt from events. They no longer spend thirty real seconds per case; deployed admission and exercise retry budgets are unchanged (``test:unit:door-exercise-retries-concurrent-admission``; ``test:unit:door-exercises-busy-admission-is-unmeasured``; ``test:unit:door-enforce-retains-floor-claim-before-busy-admission``).

- Test-build fixture executables now retry transient text-file-busy spawn errors under a distant hang bound; the held-writer test drives expiry with an already exhausted budget and proves release by the retry event. Deployed spawning is unchanged (``test:unit:fixture-spawn-retries-only-text-file-busy``; ``test:unit:fixture-exec-fork-during-write-is-bounded``).

- Door agent exercise tests now run their semantic and timeout probes through the existing controlled judge, so a loaded node cannot make a real-clock 2,600 ms probe appear to fail. The deployed exercise still measures real time and keeps its production budgets (``test:unit:door-agent-case-uses-production-handler-and-names-unmeasured-vendor``; ``test:unit:door-agent-audit-loop-measures-all-modes-without-prior-labels``).

- The door exercise admission fixture now waits for its first observed refusal before releasing the held admission, and only that test widens its retry to a distant hang bound. A loaded node can no longer exhaust a two-second test retry before that release; the deployed exercise and the tests that hold admission throughout keep the two-second retry (``test:unit:door-exercise-retries-concurrent-admission``).

- Agent fixture tests now use one distant hang bound for runner cap and semantic judge budgets, including recorded-runner and temporary-home checks, so node load cannot turn their verdicts into fixture timeouts. The immediately refused 10 ms request is decided before execution; the shortened reaping claim uses a controlled clock. Running doors keep their production budget (``test:unit:runner-isolates-loop-sign-in-and-rubric``; ``test:unit:agent-input-limit-and-refresh-link-replacement``; ``test:unit:real-agent-absent-sign-in-is-unmeasured-from-runner``).

- Read the door file-refusal test through lock-wait progress to its final reply, preventing a progress frame from failing the refusal assertion. This changes tests only and requires no operator action (``prob:gates:door-file-refusals-test-reads-the-final-frame``).

- A successful door request no longer takes an exclusive recovery hold for another request whose advisory handler is still live. Idle and malformed unpublished effects still trigger recovery; the shared-read preflight remains. Refresh and restart each door under the documented hold to enable this. Peer-reply tests compare both values after the same JSON round trip, without changing the protocol or dependency features (``claim:superlooplane:unpublished-effects-recover-without-reexecuting``).

- Door recovery preserves decided enforce outcomes as observed instead of reopening them for triage. A successful request with nothing unpublished adds no exclusive recovery hold. Real retirement retries its run’s abandoned effects without a door restart; dry-run stays read-only. Status names malformed activity leases per record and keeps other records visible and recoverable. Refresh and restart each door under the documented hold to enable the door changes; retirement and status change with the installed lane program (``claim:superlooplane:unpublished-effects-recover-without-reexecuting``).

- Doors retain abandoned recorded effects for startup or later-request recovery, and give post-reply publication at least five minutes of lock admission or the remaining request-wide allowance if greater. Request status distinguishes running publication work from work awaiting recovery. Hold new work and drain unpublished effects before a normal refresh and restart; for old abandoned effects, stop the old door before starting the refreshed door, verify recovery, then resume. Pending effects are not reconstructed.

- The separate-process door admission fixtures use the controlled admission clock for both ordinary and root-refusal peers, so scheduling stalls cannot change their logical wait verdicts. Door timing is unchanged (``rule:superlooplane:door-request-admission``).

- Doors send no request-lock progress or second refusal after a successful final reply. Late agent and publication failures name the request and phase in the service journal; `requests status` and retirement expose recorded effects awaiting publication, including work still running. Refresh and restart a door to update its own copy; installed status and retirement commands gain the listing immediately (``rule:superlooplane:door-request-admission``).

- The slow 206 MiB route transfer check now uses the gate build profile and reports transfer time as a measurement, without treating node load as a failed upload. Its integrity and 512 MiB output-bound checks remain; the door's 120-second production command deadline is unchanged.

- Keep running journal byte accounting under writer and reservation exclusion, and prune at the hourly deadline or capacity pressure instead of before every mail delivery (``proto:loophome:mail-journal-byte-accounting``).

- Reconsider unchanged mail refusals through bounded per-letter hourly retries, and publish quiet-at-rest service activity counters with rate-limited diagnostics when a refusal cannot be written (``proto:loophome:mail-change-wakeup``; ``proto:loophome:mail-activity-counters``).

- A resumed launch whose preparing publication fails now reports `unchanged: preparing reservation was not published` when a locked read-back proves the exact settled bytes remain. A changed or unreadable reservation still takes rollback and may report `retained:`. Compatibility: no record shape changes; a running launcher keeps its old wording (``test:unit:round-preparing-publication-refuses-without-retaining-unchanged-run``).

- Mail event scheduling resolves only selected senders, and transport resolves its sender and recipient through the existing custody verifier; global staging, retention and identity admission remain explicit accounting costs. Repeated fallback scans no longer postpone hourly refusal reconsideration (``proto:loophome:mail-change-wakeup``).

- Notice in-place repairs of refused mail, reconsider missed changes hourly, and leave not-yet-due refused senders out of unrelated wakes (``proto:loophome:mail-change-wakeup``).

- Make the door admission final-interval test use a controlled clock, so a stalled test cannot skip its release event. Production keeps the same real-clock budget and polling order (``prob:gates:load-sensitive-tests-made-deterministic``).

- A refused resumed launch before driver dispatch restores its original settled reservation and permits the same round name to be retried only when process absence is proven and the attempt's own files are removed. The refusal ends with `rollback: restored` or `retained:` and a reason; for `retained:`, leave the run and its files alone: nothing yet recovers a retained attempt, a crash during a resumed launch or a run stranded before this change. Derived environment and credential refreshes are kept. The preparing record includes the settled bytes, so a settled record above about half the 4 MiB bound refuses to resume with `round-rollback: preparing reservation is N bytes; limit is 4194304 bytes`. The helper-parent update takes the mailbox lock, and refusal evidence is written before absence checks, as `.round-refusal-RUN-NONCE.json` in the runs root, which retirement does not yet inventory; rollback's raw records use the placement-aware reader. Compatibility: the added reservation members are accepted by existing readers; a running launcher keeps its old code (``test:unit:live-round-rollback-restores-exact-bytes-last``; ``test:unit:live-round-rollback-waits-for-process-absence``; ``test:unit:live-round-parent-publication-takes-mailbox-lock``; ``test:unit:live-round-before-image-preserves-placement-floor``; ``test:unit:live-round-raw-reader-preserves-placement-floor``).

- Schedule mail from event-named outboxes and known unfinished senders, retaining delivery checks while avoiding unrelated outbox scans and repeated recovery-history reads (``proto:loophome:mail-change-wakeup``).

- Gate unchanged refused mail by source identity, configuration changes and retry deadlines; report persistent notification fallback and release obsolete uncovered paths (``proto:loophome:mail-change-wakeup``).

- Keep permanent mail refusals off the retry clock; transient failures retain their bounded retries (``proto:loophome:mail-change-wakeup``).

- The agent usage regression check now allows a long hang bound for its completed vendor event, so ordinary node load cannot turn its usage evidence into an unrelated fixture timeout. Running doors and their deadlines are unchanged (``test:unit:agent-usage-complete-survives-cleanup-refusal``).

- The agent stderr-drain regression checks now use a fixed clock for the open-pipe and expired-deadline cases, with a long outer hang bound for their completed vendor event. Running doors and their drain deadline are unchanged (``test:unit:agent-stderr-drain-deadline-blanks-open-pipe``; ``test:unit:agent-stderr-drain-empty-open-pipe-is-not-eof``).

- A complete, successful external checkout pack transfer could be refused as a broken pipe when the machine was busy; it now reads the packing stream to its end before closing the indexing stream. Interrupted reads and writes retry. Real failures still name both Git exits and bounded error tails in the `checkout-git` refusal; successful checkouts keep their output and leave no transfer files. Focused library proofs that launch the lane binary now refuse one older than any source Cargo recorded for it, naming the build command that the documented focused battery runs first, so they cannot exercise a stale executable. No run or record migration is needed (``test:crate:focused-library-binary-refuses-stale-sources``; ``test:unit:checkout-transfer-complete-before-index-close``; ``test:unit:checkout-transfer-eof-with-live-packer``; ``test:unit:checkout-stream-retries-interrupted-io``; ``test:unit:checkout-pack-failure-names-own-stderr``; ``test:unit:checkout-index-failure-names-own-stderr``; ``test:unit:checkout-pack-stderr-flood-stays-bounded``; ``test:unit:checkout-pack-transfer-needs-no-temporary-directory``; ``test:unit:checkout-recorded-transfer-names-both-exits``; ``test:unit:checkout-transfer-spawn-failures-name-command-status``; ``test:unit:checkout-transfer-copy-failure-keeps-status-and-stderr``; ``test:unit:checkout-transfer-missing-streams-name-the-absent-end``).

- Bound mail scan wakes after restored refusals, keep delivery available through notification-limit fallback, and retry known unfinished letters on a capped backoff without waiting for unrelated changes (``proto:loophome:mail-change-wakeup``).

- Make the mail service wait for kernel notifications between scans, eliminating continuous idle polling and repeated history reads per mailbox; preserve delivery checks and reduce ordinary arrival latency, while large-population active scans remain a documented limitation (``proto:loophome:mail-change-wakeup``).

- Door agent invalid-output refusals retain stderr only after end of stream: an open empty pipe, a cleanup deadline, and JSON strings or arrays cannot expose an answer. Complete plain vendor errors remain readable. Refresh and restart each installed door to receive it; direct triage receives it with the global tools install.

- The top-level `superloop-lane` launch usage now lists `--compute-workspace JSON` with its existing arguments, matching the launch refusal's usage; parsing and existing runs are unchanged (``prob:lanes:top-level-usage-lists-the-compute-workspace-argument``).

- Clarify launch interruption on each side of reservation publication: only a published reservation lets retirement name its reserved mail birth. Pin the production ordering-helper call and distinguish legacy refusal evidence from workspace-tagged evidence; no launch or reader behavior changes (``proto:superlooplane:workspace-launch-declaration``; ``test:unit:workspace-private-make-uses-birth-publication-boundary``).

- The `launch LOOP RUN --round STEP` usage now says its budget is per round, defaults to 3,600 seconds and is not inherited from dispatch. Pass `--budget SECONDS` on each resumed launch that needs a longer allowance; command behavior and existing runs are unchanged (``proto:superlooplane:resumed-letter-placement``).

- The correspondence publication/deadline fixture's partial-failure poll now starts with fresh alpha content, so its round ends once both hosts have been polled, under a 120-second hang bound instead of the fixture's 400 ms round. Its slow transport gets a five-second feed deadline, below the stub's ten-second sleep, so it reaches and logs its call before the timeout. Both cases check the call log after the client exits. The partial-failure warning and cursor-isolation assertions remain; installed correspondence behavior is unchanged (``test:integration:failure-isolation-admin-publication-and-deadlines``).

- A refused resumed-round request publication now removes the temporary it created and preserves an occupied destination; the preview’s `helper_preflight.checked` now reads `saved runtime environment and unoccupied final round-request name`, claiming nothing about the later inspector’s temporary. This does not yet roll back a published preparing reservation (``test:unit:round-request-failure-removes-only-its-temporary``).

- The preserved-checkout fixture disables automatic Git maintenance in both repositories before snapshotting the pushed objects, so a transient maintenance lock cannot change its verified file list (``test:unit:checkout-clones-only-verified-preserved-objects``).

- The boxed first dispatch tells the worker to carry out the brief and report as it asks. Install `superloop-lane` with no launch in flight: the launcher, its container helper and the box's prompt client are that one program, so only a launch that crosses the install can pair builds that disagree on that exact prompt, and the prompt client then refuses with `round prompt does not name a mail delivery and step` before it reaches the helper (``proto:superlooplane:container-attempt-completion``).

- A resumed launch, preview or apply, no longer reads the round before it: a dispatch `--letter` file moved, deleted or edited after the dispatch, a rotated run’s absent home `brief.txt`, or a previous step’s absent retained mail no longer refuses the next round, which needs only its own bound retained `mail-STEP.txt`. The preview’s `helper_preflight.not_checked` now reads `busy lease and scope admission before publication`, `every step after the preparing reservation is published` and `launch-time descriptor transfer and intervening changes` (``test:crate:built-helper-resume-retains-mail-custody``).

- After vendor execution, unparseable answers from the entered door-agent runner now report stdout and stderr byte counts and format classes, the parsing stage and, when stdout was parsed, content-free completed-turn, failed-turn and error-event counts, without recording answer text. An invalid-output refusal keeps the bounded stderr tail and first line only for a complete, uncut plain-text stream with no JSON object line; usage-limit text remains visible, while truncated or mixed answer streams are blanked. The vendor arguments and verdict policy are unchanged. Refresh and restart each installed door copy to receive these diagnostics; direct triage receives them with the global tools install. This does not establish the cause of an existing invalid-output refusal (``prob:door:entered-agent-runner-reads-the-answer-the-vendor-gave``).

- A resumed launch now checks its saved client environment (`launch/runtime.env`) and its round request (the step’s delivery binding, and `round-launch-STEP.json` not already present) in the preview and again before it changes the run, so `saved client environment is invalid`, `saved client environment has foreign ownership or protection`, `round request lacks its delivery binding` and `round-launch-STEP.json already exists` now refuse with the reservation still settled; the preview lists the new check under `helper_preflight.checked`. The changing launch now verifies retained mail exactly as its preview does and no longer rewrites it: where the retained `mail-STEP.txt` no longer matches its delivery, the apply refuses with `retained evidence differs from verified delivery` instead of quietly restoring it, and rerunning the identical `bind-mail` for that step restores changed bytes from the journal before the next preview. Compatibility: no command, reservation or request format changes; a refusal after the round is published can still strand it until the separate rollback work lands (``test:unit:round-inspection-validates-before-publication``; ``test:integration:resumed-launch-validates-before-reconciliation``; ``test:crate:built-helper-resume-retains-mail-custody``).

- A resumed boxed round now reads its retained mail through the loop-owned run directory instead of requiring that directory to belong to the host. Both `launch … --round STEP --dry-run` and the changing launch now check that mail binding and the helper’s plan and arguments before a round is published, so a refusal there leaves the reservation settled and the round name unused; the preview lists what it checked under `helper_preflight.checked` and the launch-time steps it cannot guarantee under `helper_preflight.not_checked`. Compatibility: initial letters and initial rotation sources keep their existing custody rules; settled runs need no migration and running helpers keep their loaded code. Install with no resume launch in flight, then rerun the resumed dry run, read its `checked` and `not_checked` fields, and launch. Installing this does not repair a round already stranded by the earlier refusal: keep that run’s reservation, retained mail and evidence in place for the separate recovery step (``test:unit:retained-round-mail-requires-exact-source-and-binding``; ``test:crate:built-helper-resume-retains-mail-custody``).

- The suspended-driver recovery fixture names its mode and clock settings in failed assertions, including an unexpected resume record. Its thirteen cases and production behavior are unchanged (``prob:gates:load-sensitive-tests-made-deterministic``).

- The door attribution fixture tolerates scheduling stalls while waiting for its four probe connections and gives real fixture operations a generous hang bound. A controlled delay pins the accept bound without sleeping; the separate deadline test still checks production budgets, and installed programs are unchanged (``prob:gates:load-sensitive-tests-made-deterministic``).

- The door-agent budget fixture drives deadline selection with a controlled clock and checks real descendant cleanup after an observed readiness event. CPU stalls no longer consume its deliberately short logical timeout. Live exercise and door-call deadlines are unchanged, and installed programs behave as before (``prob:gates:load-sensitive-tests-made-deterministic``; ``test:unit:agent-probes-separate-semantic-and-timeout-budgets``).

- The door effect-order fixture now forces a store-lock progress frame before reading the final reply, with a generous hang bound. Its effect, queue and label assertions no longer depend on the first frame being final; production behavior is unchanged (``prob:gates:load-sensitive-tests-made-deterministic``).

- A boxed helper whose setup fails after it binds its first socket, whose credential thread cannot start, or that panics while serving now cancels and joins the threads it started and removes the sockets it bound, so such a failure no longer leaves the run’s request or control socket behind or its control thread running. A socket whose name was replaced during the run is left in place, and the helper then exits with `replacement socket retained` even if the request succeeded; a socket whose identity cannot be read back after bind is left in place with an error saying `retain its slot`. Compatibility: successful runs keep their protocol and result. When a request refuses and the credential thread also fails, the request’s error is now the reported one, where 0.4.2 reported the thread’s, and thread and cleanup failures follow it after `; cleanup`; with no request error a credential-thread failure still comes first. A panicking helper now waits, as a refused request already did, for an in-flight credential pass, and any of these exits can wait up to the control reader’s existing five-second timeout while a control peer stays silent. A helper running at the install keeps its old code until its run ends (``test:unit:helper-service-setup-failures-clean-owned-sockets``; ``test:unit:helper-service-cleanup-joins-an-accepted-control-read``; ``test:unit:helper-service-cleanup-retains-replacement-sockets``).

- Worker allocation blocks can no longer contain namespace uid 65534. **Before installing**, inspect every worker range in the allocation ledger. A containing block refuses with `worker uids include reserved uid 65534 for loop: NAME`: ordinary entry fails for every loop, permission triage denies affected routed calls, and driver launch, mail provisioning and worker retirement, replacement allocation and mail migration cutover refuse when they read the whole ledger. An affected estate must migrate or retire the allocated identities and their owned data, then correct its ledger **using its current tools, before installing this version**. Keep the original records for that migration; nothing is renumbered or rewritten in place. Automatic allocation now skips 65534. Homes whose blocks exclude it need no action (``prob:homes:worker-blocks-exclude-the-overflow-uid``).

- Door installation now exposes `agent_program_admission` at the top level of preview and apply output, separating `admitted`, `refused` and `unmeasured` from the legacy execute-bit observation. No metadata field authorizes runtime execution, and no installed generation changes shape. Validation-only runner configuration cannot execute without a registry loop uid; the ordinary configured door route is unchanged (``reg:superlooplane:door-agent-metadata``).

- Door executable metadata keeps its existing `usable` permission observation separate from the new `admitted` custody verdict. The door-agent exercise creates its protected probe programs beneath the effective account's home, independently of caller-controlled `HOME` and `TMPDIR` (``reg:superlooplane:door-agent-metadata``; ``test:unit:door-agent-case-uses-production-handler-and-names-unmeasured-vendor``).

- Door rubric checks no longer admit the host's numeric uid as a subordinate owner, and runtime checks the registry's loop uid. Door and direct-triage agent calls now refuse a linked, foreign-owned, writable or set-id vendor program (including unsafe ancestors) as `door-agent-program-custody`; configure the resolved protected target. `install-door LOOP --dry-run` reports `executable_status.admitted` and its refusal without running the vendor. The shared program changes direct triage at the global install; refresh each door's installed generation and restart its service to take the fix there. Existing generation and request record formats need no migration (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- `superloop-lane door-sign-in` again accepts a private home carrying the mail system's search-only entry (mode 0710), which it refused with `door-sign-in-private-home-owner-mode` on every mail-provisioned loop; any other access ACL still refuses, and the dry run and placement are otherwise unchanged (``test:integration:door-sign-in-receiver-admits-only-private-home-traversal-acl``).

- The release suite now exercises the workspace producer’s refusal of a Cargo configuration changed during compilation, which keeps the earlier published binaries and record, and its rebuild when a Cargo-home configuration is created (``test:integration:test-release-producer-dependencies``). The producer also depends on the checkout's ancestor directories and the Cargo home, so adding or removing an entry directly in one of them can rerun Cargo at a later build even when no source changed.

- The release build’s compiler-input recorder now treats a string include as one path and records missing included configurations without adding a refusal of its own; Cargo still decides whether the build requires them (``test:integration:test-release-configuration-includes``).

- The release suite (`meson test --suite release`) now refuses a build whose record names a compiler or wrapper override, even an empty one: `RUSTC`, `RUSTC_WRAPPER` or `RUSTC_WORKSPACE_WRAPPER`, their `CARGO_BUILD_` forms, or `rustc`, `rustc-wrapper` or `rustc-workspace-wrapper` under `[build]` in a Cargo configuration the build read, a compiler cache wrapper included. Unset the variable or remove the key, then remove the build directory's `workspace-build.json` before building. Compiler flags are now read with each Cargo source's own token boundaries, so a unit separator inside plain `RUSTFLAGS` no longer hides `--cfg test`, and no path is parsed as shell syntax (``test:integration:test-release-flag-sources``).

- Request-schema conversion (`superloop-lane requests rewrite`) now refuses a custody file whose converted form exceeds the 1 MiB run-file limit in both the dry run and the apply, before writing custody or a pending journal; the apply previously wrote the pending journal and the custody files before it and then stopped at that file, leaving a conversion that every resume refused. The refusal (`requests-rewrite-refusal`) names the custody file, its converted bytes and the limit, and exactly 1 MiB is accepted. A conversion an earlier build left stopped at such a file now refuses before any further write and cannot complete with this release; keep its journal and custody files as they are (``test:unit:rewrite-checks-converted-custody-byte-bound-before-publication``).

- The release suite (`meson test --suite release`) now refuses unless the build directory's `workspace-build.json`, written by the workspace build itself, lists exactly the scanned binaries with their sizes and SHA-256 digests and records no `--test`, `--cfg test` or `--cfg=test` in the compiler-flag variables or the Cargo configuration that build read; Python optimization settings no longer remove its checks, and Meson's timeout now also stops the compiler processes the test starts. A retained build directory writes the record at its first build after this change; after changing compiler flags, wrappers or the toolchain for a retained build directory, remove its `workspace-build.json` before building so that the workspace build runs again and records them. The record stays in the build directory and is not installed (``test:integration:test-release-build-record``; ``test:integration:test-release-admission``).

- Request-schema conversion (`superloop-lane requests rewrite`) now refuses a helper collection whose commit input exceeds the helper's 64 MiB input cap in both the dry run and the apply, before writing custody or a pending journal, even when applying an older preview; the refusal names the collection, the measured bytes and the cap (``test:unit:rewrite-refuses-helper-input-before-publication``).

- Request-schema conversion (`superloop-lane requests rewrite`) now admits plans up to 121 MiB, up from 32 MiB, so loops with larger retired request stores can preview and apply their conversion; a loop whose preview was refused with `plan exceeds bound` reruns the dry run, and oversized-plan refusals now report the measured bytes and bound. Record shapes and the door and helper readers are unchanged (``test:unit:rewrite-converts-plan-above-old-bound``; ``test:unit:rewrite-plan-bound-reports-measured-bytes``).

- The generic repository's public pack verifies: its root documentation partition owns the generated ``docs/public-pack-provenance.toml``, and its publication manifest classifies that member with a reserved exact row and declares the unpublished-label register through `public.unpublished`, which the public-set readers released in 0.4.2 accept. With those declarations, the pack and linter built for this closure passed all eight verification checks against the supplied 41-entry external register with zero occurrences (``prob:pack:pack-verify-burn-evidence-rule``).

## [0.4.2] - 2026-11-12

### Added

- Reply sessions can retain a worker lifetime lease across the service identity drop and bind or verify delivery pins through received configuration, storage, endpoint and journal custody, as a library prerequisite for the reply entry (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Reply-binding inventory can retain received configuration and storage custody through loop snapshots, mailbox metadata and endpoint freshness, sharing one loop-storage capability between endpoints (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:loophome:binding-inventory-retains-received-custody``).

- Active lifetime verification exposes a non-admitting stage whose lease acquisition rechecks custody, receipts and loop-owned bindings, with rootless interleaving and read-only journal metadata regressions (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Mail endpoints can open and recheck freshness beneath received loop-storage custody, retaining canonical journal paths and existing endpoint identity, mode, group and filesystem checks (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:loophome:endpoint-opening-and-freshness-retain-loop-storage``).

- Mail reservation binding and verification can use received journal custody without reopening the journal path, retaining delivery checks and compaction admission while the service writer remains active (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:loophome:journal-reservation-binding-retains-custody``).

- Draft owner-operated Claude credential acceptance distinguishes external token-only startup, refresh attempts, same-process reload and the margin, binding-cost and contention measurements; it leaves vendor outcomes and activation unmeasured (``prob:box:claude-sign-in-and-endpoints-in-the-box``; ``prob:box:claude-print-probe-refresh-margin-measured-against-refresh-ahead``; ``sec:superlooplane:claude-credential-acceptance-draft``).

- Gated Claude credential exercise payload observes the locked token-only projection and schema-2 provider evidence without reporting credential-derived digests; namespace and vendor acceptance remain unmeasured (``prob:box:claude-boxed-workers``; ``proto:superlooplane:claude-credential-exercise-payload``).

- Credential exercise selects one protected backend through the public and private forms, excludes foreign live runs and keeps Claude measurement gated before owner access (``prob:box:claude-boxed-workers``; ``proto:superlooplane:credential-exercise-backend``).

- Add `superloop-capture-admit` for verified capture admission, manifest-bound identities, quota refusal and current/keep/lease-aware pruning (`prob:servers:capture-admit-admits-and-prunes-sealed-generations`).

- Gated Claude harvest inventories and removes its selected worker state without preserving credentials or sessions, and refuses missing or foreign backend ownership (``prob:box:claude-resources-and-harvest-measured``; ``proto:superlooplane:harvest-selected-worker-state``).

- Gated Claude program comparisons read the installation reference through held configuration custody retained across the authority thread, refusing unsafe or absent custody; the related entry refusal assertions use short constants (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``proto:superlooplane:claude-install-reference-custody``).

- Gated Claude periodic publication selects live worker homes by protected backend and records owner-program evidence without a fabricated OAuth host (``prob:box:claude-boxed-workers``; ``proto:superlooplane:claude-periodic-credential-publication``).

- Gated Claude credential paths bind the held owner program to the completed installation's reviewed digest and the loop's credential-structure program pin before credential access and again before refresh execution (``prob:box:claude-boxed-workers``; ``proto:superlooplane:claude-owner-program-binding``).

- Gated Claude preflight and per-round credential publication share the locked provider and post-refresh expiry check, preserving token-only files and the existing publication receipt shape; a failed refresh or an expired result leaves the prior worker file untouched (``prob:box:claude-boxed-workers``; ``proto:superlooplane:claude-round-credential-publication``).

- The gated Claude owner provider reads only the ``claudeAiOauth`` object of the owner's credential file and refuses any departure from the loop's structural record, and its token-only worker encoding carries the access token with its expiry, scopes and account descriptors and neither refresh field nor the host's plugin state; the owner's own program refreshes, expiry is checked again on the clock read after that program returns, the Codex adapter is unchanged and Claude execution remains gated (``prob:box:claude-boxed-workers``; ``proto:superlooplane:claude-owner-credential-encoding``; ``rec:superlooplane:claude-credential-structure-input``).

- Boxed launch checks the entry deployment and interface before reservation and names both versions on refusal; the entry query resolves no loop state (``prob:box:launch-probes-the-entry-version-before-the-reservation``; ``req:superlooplane:entry-version-before-reservation``; ``proto:loophome:driver-entry-interface-query``).

- Claude candidate launch vectors carry selected print and model arguments through structural container checks while execution remains gated on credential and trial acceptance (``prob:box:claude-boxed-workers``; ``proto:superlooplane:boxed-launch``; ``conv:superlooplane:backend-selection-compatibility``).

- Boxed image checks bind the protected backend to its own measured program, template and manifest hashes, including the Claude sibling template in mixed installations; Claude execution remains gated (``prob:box:claude-boxed-workers``; ``pre:superlooplane:launch-input-checks``; ``proto:superlooplane:boxed-launch``).

- Exact compute forms in the loop's installed configuration select longer whole-request deadlines while other forms retain 1,800 seconds; the service announces the remaining window to the stub and deadline refusals name the registered bound (``prob:door:door-compute-deadline-per-form``; ``setup:superlooplane:compute-deadline-registration``).

- Owners can explicitly declare unchanged upstream trees non-participating with a reason, retaining partition and census coverage while refusing label activations and preserving the inactive-prose guard for all other owners (``prob:linter:non-participating-owner-for-unchanged-upstream-trees``).

- Door capacity refusals identify the fixed sixteen-peer service bound and a 120-second retry cadence; the worker contract treats them as transient while node compute scheduling remains with the owner-controlled wrapper (``open:door:door-compute-capacity-under-many-lanes``; ``rule:superlooplane:door-peer-capacity``).

- Registered `cargo test` commands admit `--no-run` for compile-only checks under the existing judgement tiers, retaining the exact argv and refusing the flag on other verbs or in runner arguments (``prob:door:door-compute-admits-test-no-run``).

- The mail service emits structured stderr spans and events for inventory skips, each naming the skipped loop or worker and the reason the scan's failure report collects, and for delivery, refusal codes, restoration, recovery, pruning and clock waits, with `RUST_LOG` filtering and a quiet `info` default; refusal sidecars are unchanged (``prob:mail:inventory-skips-are-events-and-the-refusal-names-its-class``).

- Claude plan and home construction select their own worker state leaf and immutable configuration mounts, refuse cross-vendor layouts before writes and leave runtime and credential acceptance explicitly unavailable (``prob:box:claude-boxed-workers``).

- Registered test commands accept one restricted filter after a named test target, including the explicit exact-match suffix, while retaining the argv and refusing additional or unbound filters (``prob:door:door-compute-admits-test-name-filter``).

- Boxed launch accepts an explicit `--backend {codex|claude}` selector, validates that vendor's configured program without cross-vendor fallback and names the selection in its preview; Claude execution remains refused as `backend-unavailable` pending its plan, home, entry, credential and runtime adapters, and resumed rounds refuse a backend selection; existing settings files select Codex as before (``prob:box:claude-boxed-workers``; ``conv:superlooplane:backend-selection-compatibility``).

- Namespace entry has a shared capability foundation for verified maps, bounded descriptor handoff, operation-bound custody checks and ledger/registry reads beneath one configuration anchor; production caller migration remains deferred (``req:workercontracts:namespace-anchor-authority``).

- Publication manifests declare the unpublished-label register destination through `public.unpublished`; cuts generate it there and bind the owner snapshot to it, refusing excluded-definition citations without a declaration and unsafe or conflicting destinations; readers built before this release (the linter, the build-sync census and the pack) refuse the field as unknown, so a tree that declares it is read by this release's linter, build-sync and pack, installed together (``prob:pack:manifest-declares-the-unpublished-register``).

- The contributing guide gives slice workers the branch workflow, source declarations, node verification bar and working-step report contract (``guide:contributing:superloop-tools``).

### Changed

- Close the helper-authority cancellation record after its activation, scope and panic regressions, retaining the release compatibility statement beside the protocol (``prob:box:helper-service-cancels-when-its-authority-thread-exits``).

- Pin fixture-admission absence in every workspace release artifact with a current unit-test positive control and an empty-set refusal (``test:integration:test-release-admission``; ``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``).

- Reply binding now has an actual-package acceptance through the public binding body, including vector construction, rights handoff, result comparison, reservation publication and an identical retry. A fixture host-root seam leaves the normal launcher’s root walk and executable selection unchanged; no deployment action or command syntax change is required (``claim:superlooplane:reply-entry-retains-custody``; ``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Retain the fixture enclosure when a watchdog collects output after an unconfirmed namespace stop, so consuming the child handle cannot authorize removal during unwind (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``test:unit:claude-fixture-unconfirmed-stop-retains-enclosure``).

- Pin the Claude fixture transaction's bound-evidence read-back, dead-helper exclusion and authority panic cancellation, and retain uncertain source custody and child output on fixture failures; production behavior is unchanged (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``prob:box:helper-service-cancels-when-its-authority-thread-exits``; ``test:unit:claude-fixture-periodic-dead-helper``; ``test:unit:helper-authority-panic-cancels-service``; ``test:unit:claude-fixture-move-rechecks-custody-before-drop``; ``test:unit:claude-fixture-watchdog-retains-child-output``).

- The inbox watcher readiness problem is closed with its record in the hook package's README: a loop takes the fix by restarting its inbox watcher from the updated recipe with the same command, and a watcher that is not restarted keeps working on its previous recipe (``prob:hooks:inbox-recipe-resets-its-readiness-before-each-watcher-launch``).

- Exercise the test-only Claude periodic authority over a live fixture reservation, including event-controlled evidence and configuration scope loss, mapped worker publication and exact enclosing-storage inventory; production remains gated (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``test:unit:claude-fixture-periodic-publication``).

- The anchored mail service's refusal sidecar names an entry refusal by its anchor class in `code` (`anchor-declaration`, `anchor-missing`, `anchor-transport`, `anchor-owner`, `anchor-mode`, `anchor-kind`, `anchor-identity`, `anchor-escape`, `anchor-exec`, `anchor-io` or `anchor-uid-map`) and any other entry refusal as `entry-refusal`, where it wrote `io-failure`. Such a sidecar is written only when the service's own configuration custody fails before a letter's delivery is accepted and holds again when the refusal is projected, because a lasting fault stops the service at its next scan instead; filesystem failures keep `io-failure`, the `reason` text is unchanged, the letter stays refused until its sender withdraws or changes it, 0.4.1 wrote no entry refusal, and nothing in this tree reads the field. The reply-session library, which has no production caller, now receives its five mail capabilities into an owned bundle validated before lifetime repair, rechecks the live outbox at binding and inside the journal verifier, and revalidates journal custody after the admission wait; its direct lifetime guard refuses a registry override in the entry form, exit 2. The reply command, its pathname journal admission and the held caller switches are unchanged (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``test:unit:mail-service-records-anchor-refusal-code``; ``test:unit:mail-entry-refusal-code-uses-a-closed-allowlist``).

- Keep a replacement enclosure intact when mapped fixture cleanup fails during host drop, disarming automatic pathname-recursive removal before fallible cleanup (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``test:unit:claude-fixture-cleanup-failure-keeps-replacement``).

- Check the mapped fixture cleanup's current-directory identity against its held enclosure before removal, retaining stderr on refusal and measuring renamed-directory custody (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``test:unit:claude-cleanup-checks-mapped-enclosing-identity``).

- Make the private credential-authority wait injectable for event-driven pass boundaries, retaining the production thirty-second cancellable interval (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``test:unit:helper-authority-waits-for-pass-release``).

- Inventory fixture cleanup reports metadata-query errors when checking that the parent-owned root and marker remain, retaining the directory and regular-file checks (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- The closed dead-pid fixture record now preserves the dated measurement of recurring collision windows at the node’s pid churn (``prob:gates:fixtures-name-a-dead-process-by-a-number-no-process-can-hold``).

- Exercise one test-only Claude helper round through held namespace custody, with mapped worker publication and enclosing-storage cleanup controls; production remains gated (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``test:unit:claude-fixture-admitted-round``).

- The anchored reply session refuses ambient registry overrides as entry declarations rather than backing-store I/O, converging on mail exit 2 before the command migration (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Fixture admissions validate actual helper-thread inputs and exact evidence destinations before exposing a binding, retain cleanup with the host, and reject noncanonical digests and password-database account roots (``proto:superlooplane:helper-runtime-admission``; ``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``).

- Helper unit tests carry opaque fixture scope through consumer refusals and one-shot periodic custody, with root creation and held-anchor identity checks; production retains its closed Claude gate (``proto:superlooplane:helper-runtime-admission``; ``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``).

- The inventory fixture removes its home root only from the parent that created it, and only after namespace cleanup has removed the mapped children; that cleanup retains the root and marker, its phases admit only a real directory directly beneath the temporary directory, and metadata failures are reported instead of treated as absence (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Bounded fixture output always gives the child the null device as standard input, as the replaced `Command::output` call did by default, instead of the test's own input, and retains both output streams in timeout diagnostics, with a non-null input control (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- The reply-session acceptance honours matching and nonmatching libtest filters, exact and skipped selections, listing, quiet and colour flags and libtest's `--option=value` spellings without accidentally running a filtered fixture (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Helper authority carries the same borrowed program binding through evidence construction and publication, retaining production evidence bytes and the compiled census boundary while custody tests pass an explicit runtime admission (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``proto:superlooplane:helper-runtime-admission``).

- Dead-process fixtures use distinct positive process IDs above Linux’s PID ceiling, with a live-lock control, so PID counter wrap cannot turn a recovery fixture into a live-owner refusal (``prob:gates:fixtures-name-a-dead-process-by-a-number-no-process-can-hold``; ``test:unit:dead-lock-fixture-pid-exceeds-kernel-limit-and-live-lock-refuses``).

- The helper runtime-admission protocol uses the lane manual's bold protocol-statement form, retaining its label and contract (``proto:superlooplane:helper-runtime-admission``).

- Helper-service custody alone constructs and consumes the admission thread token; program binding is borrowed from the admission without producing another owned proof (``proto:superlooplane:helper-runtime-admission``; ``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``).

- Helper-service refusal tests call the admitted production cores with the gate explicitly; the six test-only forwarding wrappers are removed and the core documentation names the actual endpoint selection (``proto:superlooplane:helper-runtime-admission``; ``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``).

- Claude fixture cleanup rechecks retained identity after mapped cleanup and refuses a linked runs directory, with precise replacement regressions (``prob:gates:lane-fixture-homes-leave-no-temporary-root-behind``; ``test:unit:claude-cleanup-rechecks-host-identity-after-mapped-removal``; ``test:unit:claude-cleanup-refuses-a-linked-runs-directory``).

- The custom reply-session acceptance lists its test without entering the namespace and refuses unsupported filter arguments (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Mail inventory and reply-session acceptances bound subprocess waits, inherited output pipes and cleanup, reporting retained fixture paths on cleanup failure (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Helper credential pins and Claude evidence consume an explicit reviewed program binding while retaining the compiled reference and closed runtime gate (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``proto:superlooplane:claude-owner-program-binding``).

- Claude helper-service refusal regressions distinguish publication custody, launcher identity and periodic refused evidence through cancellation (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``test:unit:helper-service-periodic-claude-gate-publishes-refusal``).

- Held mail inventory acceptance pins empty and canonical registry-override refusals and checks the service’s credentials against every registered loop before narrowing to the selected loop (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Helper-service runtime gates use explicit admission cores and a custody-bound thread token, retaining the existing refusals and introducing no fixture admission (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``proto:superlooplane:helper-runtime-admission``).

- Claude namespace mutation cleanup retains the host fixture identity instead of trusting a namespace-writable path record, with redirection and directory-replacement regressions (``prob:gates:lane-fixture-homes-leave-no-temporary-root-behind``; ``test:unit:claude-cleanup-retains-host-fixture-identity``).

- Pin Claude helper-service gate refusals and their existing validation order before introducing fixture admission (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``test:unit:helper-service-claude-gate-baseline``).

- Pin the wrong-program digest refusal through a due Claude round publication, including retained worker bytes and inode (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``test:unit:claude-namespace-held-program-standin``).

- Pin Claude namespace fixture cleanup across timeout and host panic, including subordinate-owned worker storage (``prob:gates:lane-fixture-homes-leave-no-temporary-root-behind``; ``test:unit:claude-namespace-fixture-cleanup-survives-timeout-and-panic``).

- Contain Claude namespace fixture descendants across process-group changes with a per-case PID namespace and a watchdog regression (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``test:unit:claude-namespace-watchdog-contains-detached-descendant``).

- Record a synthetic probe of the namespace watchdog's kill sequence, in which a descendant in a process group of its own survives, keeping descendant cleanup and its regression through the namespace wrapper open (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``).

- Bound the Claude trial draft's worker-file observations, same-process rejection evidence and expired print-call regime without selecting a repair policy (``prob:box:claude-sign-in-and-endpoints-in-the-box``; ``prob:box:claude-print-probe-refresh-margin-measured-against-refresh-ahead``).

- Pin held Claude owner-program execution in the mapped namespace with a recorded-digest native stand-in, transferred custody and expired-result preservation (`prob:box:claude-program-binding-formats-pins-and-measures-its-hash`).

- The capture state record specifies the completed-step driver and monitor fallback, and the finished-state observation item closes there on its retained historical observations, invalid-monitor and rollback regressions, corrected lock-name wording and the supplied watcher glossary (`prob:lanes:claude-lane-finished-state-null-driver`).

- The remaining door merge-failure, deadline, wait-error, decided-enforce and learned-hit regressions consume validated lock-wait credits before their final reply within one bounded window (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``test:unit:door-final-reply-follows-lock-wait-credits``).

- Pin restoration of the completed observation through resume-preparation rollback, retaining the production snapshot bytes in the retried archive (``prob:lanes:claude-lane-finished-state-null-driver``; ``test:integration:claude-rollback-restores-completed-snapshot``).

- Pin completed driver identity retention when embedded monitor text is invalid, with the real driver publication and follower as the control (``prob:lanes:claude-lane-finished-state-null-driver``; ``test:integration:claude-finished-state-keeps-identity-with-invalid-monitor``).

- Door enforcement, adjudication and incomplete-record regressions consume request-lock credit frames before their final-reply assertions, with deterministic multi-credit coverage (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``test:unit:door-final-reply-follows-lock-wait-credits``).

- Five credential-exercise JSON macro bodies are split into reviewable lines without changing their fields or values (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``proto:superlooplane:claude-credential-exercise-payload``).

- A mapped-identity fixture exercises Claude provider preparation, round publication and observation with synthetic authority, retaining the worker file on expired refresh and keeping the public runtime gate closed (``prob:box:claude-boxed-workers``; ``test:unit:claude-namespace-publication-keeps-worker-authority-separate``).

- Credential binding regression checks isolate activation-start clearing and mid-activation anchor replacement, and census provider refusals pin their detail (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``proto:superlooplane:claude-program-binding-cadence``).

- Capture admission uses the sanctioned agent-text terminal report with matched statuses, classed diagnostics and suppressed panic payloads; its interrupted-generation and write-order follow-ups are met (``prob:servers:capture-admit-orders-its-writes-and-declares-its-output-mode``).

- Keep capture admission and pruning available after an interrupted generation rename, publish keep before current, and cover special-entry refusals (``prob:servers:capture-admit-orders-its-writes-and-declares-its-output-mode``).

- The audit-before-effect regression waits through request-lock credit frames before asserting the final reply, retaining its no-effect-before-label checks (``test:unit:door-audit-label-precedes-effect``; ``proto:superlooplane:request-lock-wait-credit``).

- Periodic Claude refresh regression coverage exposes repeated owner-program calls for unrotated authority inside the refresh-ahead window and retains worker bytes at expiry (``prob:box:claude-print-probe-refresh-margin-measured-against-refresh-ahead``; ``proto:superlooplane:claude-periodic-credential-publication``).

- Credential evidence regression cases refuse cross-schema provider fields and foreign backends at both publication and census, retaining prior evidence on a refused publication (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``proto:superlooplane:claude-periodic-credential-publication``).

- Gated Claude program bindings reuse successful verification only for unchanged held custody within one thread and activation; metadata, policy and required-pin checks remain on every boundary (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``proto:superlooplane:claude-program-binding-cadence``).

- Native creation is accepted through its production namespace composer, receiver and home creation, with reserve and finish bound to the protected receipt, active mail configuration, placed brief and redacted worker credential (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:native-creation-completes-reserve-and-finish``).

- Runtime preparation executes its received container program through the production namespace receiver after pathname replacement, with real anchored birth setup and distinct image-inspection results (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:runtime-preparation-executes-received-podman``).

- The complete rootless helper service refreshes a due synthetic owner source through its real periodic authority, publishes the rotated bearer without the refresh token to a live mapped worker, and records successful custody evidence before its socket attempt (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:helper-service-refreshes-live-credentials``).

- Service credential-authority fixtures keep every refresh endpoint on loopback, order the first check after parent guard release, clean retained homes during unwinding and bound cancellation before joining (``prob:box:service-credential-spawner-fails-closed-and-pins-its-guards``; ``claim:superlooplane:service-authority-cancellation-prevents-first-check``; ``claim:superlooplane:service-authority-retention-cleans-up-on-panic``).

- Credential regressions exercise the helper publication transaction with foreign client custody and retain the failed-refresh preservation case as its own bounded test (``prob:box:claude-credential-tests-the-mismatch-site-and-splits-the-long-test``; ``test:unit:helper-credential-mismatch-precedes-reservation-publication``; ``test:unit:claude-failed-round-refresh-preserves-worker-file``).

- Native creation carries the selected backend into its private form and credential capability, reconstructs that plan through held configuration and keeps Claude preflight behind the runtime gate (``prob:box:claude-boxed-workers``; ``proto:superlooplane:native-creation-selected-credential-custody``).

- The helper service's credential-authority spawn retains its own directory and executable custody after the parent releases its guards; a replaced-home fixture measures the real authority loop's first healthy and refused evidence, its received client execution and its cancellation (``test:unit:service-credential-authority-retains-custody``).

- The helper transfers only the protected backend's credential client and clock into its authority thread; Claude has a distinct executable role and foreign-only capability maps refuse without ambient fallback (``prob:box:claude-boxed-workers``; ``proto:superlooplane:selected-credential-executable-custody``).

- Owner credential refresh runs behind a provider boundary that keeps the Codex adapter's existing transport and custody, with test stand-ins for staged publication, an owner program's own publication, owner replacement and refusal, and Claude execution remains gated (``prob:box:claude-boxed-workers``; ``proto:superlooplane:owner-credential-provider``).

- The private boxed entry argument form and its refusal boundaries are pinned beside the interface-version constant through the production parser, so an argument-contract change requires a deliberate update of the versioned test (``prob:box:entry-probe-fixtures-follow-the-workspace-version``; ``req:loophome:driver-entry-versioned-form``).

- Boxed resumed paths bind session evidence and resume arguments to the protected backend; Claude quota rejection does not authorize capacity retries, and execution remains gated (``prob:box:claude-boxed-workers``; ``proto:superlooplane:selected-backend-round-evidence``).

- Document the existing executable-byte pins and the verified door step owed by lane-crate rebuilds, including changes outside the helpers' own sources; this chooses the record's documentation option and adds no rebuild-invariance guarantee (``prob:door:runner-template-keyed-on-embedded-bytes``; ``rule:superlooplane:door-rebuild-rollout``).

- Cut-tree acceptance retains its Cargo target and Meson build directories across rounds, resets fixture sources and checks fresh cut identities on every run; configuration compiles publication selectors once (``sec:publicpack:publication-follow-ups``).

- Private boxed entry carries the protected backend explicitly, validates only its configured program and binds the driver selector without changing settings evidence; matching lane and entry versions are required, and Claude launch remains unavailable pending the image, runtime and credential adapters (``prob:box:claude-boxed-workers``; ``sec:loophome:driver-launch``; ``conv:superlooplane:backend-selection-compatibility``).

- Every workspace package depends on the shared `tracing` crate so instrumentation requires no per-package dependency change (``rule:buildcontracts:tiers``).

- Boxed plans bind the selected backend through home and runtime checks, resumed-plan reconstruction and credential publication; Codex refresh skips Claude records. Old runs without a binding must drain and retire before deployment; no backend is inferred for them (``prob:box:claude-boxed-workers``).

- Replay regressions pin malformed historical manifests, unpublished owner and path-class audit context, and drift-path burn refusals before destination writes; existing tests already cover committer and email preservation and audit mapping (``prob:pack:replay-optional-tests``).

- A built-binary cut regression pins existing tag-blob register planning and owner rewriting independently of clean-worktree admission, preserving the complete public tree when source files change after preflight (``prob:pack:register-planning-from-tag-blobs``).

- ACL widening fixtures reach the settings and handed-lock readers with a non-writable mask and pin their named refusals; settings diagnostics describe nominal modes with validated ACLs (``prob:homes:exact-mode-readers-reason-about-the-acl-mask``).

- The compute grammar explicitly retains dash-led run-binary names in the existing `-p` value domain; regressions pin that choice and the stricter check, clippy and test selector matrix (``open:door:compute-run-bin-value-rule``).

- Built-binary cut regressions pin the refusals of an absent and a failed linter, malformed citation JSON and an unknown protocol namespace or version, with measured protocol fixtures, retained failure diagnostics and no publication on refusal (``prob:pack:cut-executable-route-refusals-tested``).

- Read-only request listings expose admitted door judgements, runner observations, call-count provenance, rubric digests and effect walls without requiring review (``prob:door:requests-show-exposes-judgement-fields``).

- Strict schema-five door records retain bounded agent observations, including rubric failures and cleanup probes; the explicit digest-bound rewrite preserves schema-four judgements with null historical observations (``prob:door:request-record-keeps-agent-observations``).

- Request rewrite previews mark each custody file with a digest-bound `changed` flag and name the fixed conversion schema pair explicitly (``prob:door:requests-rewrite-preview-omits-unchanged-files``).

- The README names the built and installed public commands, private helpers and build-only report tool while retaining the source-consumer lockfile policy (``sec:publictools:build``).

- Replay coverage pins refusal before destination writes when a historical manifest lacks its required register declaration, even when TAG declares one; the replay contract states that this optional field has no fallback (``prob:pack:manifest-declares-the-unpublished-register``).

- Door agent isolation documents that credential-free records and logs depend on the configured agent not emitting credentials; captured failed-agent stderr has no credential filter (``prob:door:agent-stderr-tail-credential-filter``).

- Request-list shared-deadline regressions run the plain, pending and state-filtered forms on scoped threads, retaining their independent contention assertions while overlapping the production wait allowances (``rule:superlooplane:requests-list-contention``).

- Real-Git regression coverage verifies repeated no-op pushes through the door stub and handler, including completion, unchanged mirror refs and recorded no-ref outcomes around a push carrying new objects, while the historical mixed-version refusal is not reproduced by this fixture (``proto:superlooplane:registered-ssh-transport``).

- Two-identity request fixtures exercise valid documents and marked requests and assert named registry and state-root owner mismatches for both mapped callers; their ignore reasons name the required UID/GID map and fixture capability (``test:integration:requests-entry-requires-one-account-for-door-and-permission-custody``).

### Fixed

- `bind-reply LOOP RUN --step STEP --delivery INSTANT` hands its private `_bind-reply` entry one operation-bound bundle of the owner home, runs root, entry executable, configuration, loop storage, private storage, identity executable and journal; the entry reads the reservation and evidence directory beneath the received runs root, keeps the worker lifetime lease through the service identity drop and evidence publication, and rechecks the worker's outbox and the journal's custody after the admission wait. Compatibility: the public syntax, delivery selection and reservation records are unchanged, but the public command and its private entry must come from one build: an older public process reaching the new entry refuses as `anchor-missing: operation=mail-binding purpose=manifest` and a newer one reaching an older entry as `verified-prefix: private launch requires bound home, runs root and letter descriptors`, both before any binding, so install with no `bind-reply` running and run the same command again afterwards. `bind-reply` refuses an ambient `ENTER_LOOP_REGISTRY`, empty or canonical values included, and now needs a root-owned `/usr/bin/setpriv` reached without links; a host-owned `~/.config/loops` at 0700 whose registry, allocations and mail-service files are host-owned at 0600, the provisioned service search and read grants showing as 0710 and 0640 and passing; `~/.var/loops/LOOP` host-owned at 0711, its `private` directory loop-owned at 0700 and `~/.var/loops/.mail-service` service-owned at 0700; and an owner home and runs root that are distinct and give their owner full access with no setuid, setgid or sticky bit and no group or other write. Trees written by the mail provisioner and the home preparation pass; a hand-widened mode, a symlink, a foreign owner, unsafe reply evidence or custody changed during an admission wait refuses by its named anchor boundary (``claim:superlooplane:reply-entry-retains-custody``; ``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- The helper service stops when its credential-authority thread exits for any reason, including a custody activation or scope refusal and a panic, and the thread's own error remains the helper's reported error (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``test:unit:helper-authority-activation-failure-cancels-service``). Compatibility: in a release build the authority's activation and scope checks cannot refuse and an evidence-publication failure already stopped the service, so the one reachable change is a panicking authority thread, which now cancels the in-flight round at once and ends the helper with `credential-thread: authority thread panicked`, where the helper used to keep serving without refresh until the run ended and then report that error; successful refresh, evidence and the thirty-second cadence are unchanged, no file, argument, setting or gate changes, an upgrade needs no step, and a helper already running keeps its old behaviour until its run ends.

- Inbox watchers start each watch with an empty readiness file, avoiding a stray missing-file error on the failure channel and premature arming after directory replacement. A running watcher keeps the old form until it is restarted from the updated recipe (``guide:superloopclaudehook:ordinary-inbox-waiting``).

- Private rotation handover, the half of `rotate LOOP RUN`, `--dry-run` included, that reads the old run's settled replies, saved briefs and last context observation, receives the five-role reader bundle: its plan's settings, registry and allocations come from the validated configuration snapshot, its runs-root argument and the public read's reservation identity are bound to the received runs root, and the reservation, reply and brief digests execute the received hashing file. Compatibility: the public syntax and journal admission are unchanged, but the launcher and the private entry must come from one build, an older launcher's handover refusing as `rotate-private: anchor-missing: operation=rotation-handover purpose=manifest` and a newer launcher's handover to an older entry as `verified-prefix: private launch requires bound home, runs root and letter descriptors`; either refusal comes before any private read and before the rotation records an intent, so `rotate` is run again once both sides are installed, and a rotation whose intent is already recorded resumes without a handover. `rotate` now needs a root-owned `/usr/bin/sha256sum` reached without links, a host-owned `~/.config/loops` of mode 0700, and an owner home and runs root with full owner access and no setuid, setgid or sticky bit, and refuses an ambient `ENTER_LOOP_REGISTRY` at the handover (``claim:superlooplane:rotation-handover-retains-custody``; ``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Steward protocol fixtures separate ordinary list/read budgets from timeout measurements, with a delayed-list regression and controlled-clock repeated feeds (``prob:gates:steward-transcript-list-step-deterministic-under-stall``).

- Private round inspection, the half of `launch LOOP RUN --round STEP` that reads the settled thread and records the next round's request, receives the five-role reader bundle: its plan's settings, registry and allocations come from the validated configuration snapshot, and its reservation, step events, event boundary and optional request publication stay beneath the received runs root. Private settlement's step-directory check and thread read take the same held walk. Compatibility: the public syntax is unchanged, but the launcher and the private entry must come from one build, an older launcher's descriptor suffix refusing as `round-private: anchor-missing` and an ambient `ENTER_LOOP_REGISTRY` refusing before private state reads; the launcher requires a root-owned `/usr/bin/sha256sum` and a host-owned `~/.config/loops` of mode 0700; and every directory beneath the runs root down to the step directory, the `steps` archive and each step archive must belong to the loop identity without group or other write, links refuse, and every step archive needs both its boundary files, where the pathname walk accepted the reported step's archive without its end (``claim:superlooplane:round-inspection-retains-custody``; ``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Process-absence fixtures share the kernel-impossible PID constant, including public retirement's real presence check (``prob:gates:fixtures-name-a-dead-process-by-a-number-no-process-can-hold``; ``test:unit:dead-lock-fixture-pid-exceeds-kernel-limit-and-live-lock-refuses``).

- The node absence probe matches the paths retirement removes, the checkout beside the mirrors and the build and temporary directories beneath the registered node root, and worker-home components in whole arguments or option values, so a sibling run’s prefix collision or script text no longer holds retirement (``prob:lanes:node-absence-probe-binds-the-run-at-component-boundaries``).

- Composed reply entry explicitly refuses registry overrides in its existing lifetime error envelope before lifetime admission or changing identity (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Held mail inventories preserve every snapshot refusal, including invalid service ACLs, rather than losing the cause and retirement state; pathname inventories retain their existing skip behavior (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Held mail inventories preserve namespace-entry and anchor refusals instead of reducing them to per-actor skips, and revalidate private-storage custody after acquiring the configuration's read lock (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Anchored lifetime admission revalidates loop-storage after waiting for its receipt lock, refusing custody changes during the wait before returning a lease (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Interrupted-settlement report tests compare measured walls within JSON floating-point precision while keeping every other report field exact, including resumed rounds and older socket evidence (``prob:lanes:settle-report-wall-survives-json-round-trip``).

- Retirement process scans bind driver paths at argument and component boundaries and leave container-name ownership to the labelled container scan, so sibling fixtures and unrelated hub commands do not hold a run by a shared name substring (``prob:lanes:retire-busy-census-binds-to-the-runs-own-processes``).

- Active worker lifetime leases can retain receiver-validated configuration, storage and identity-execution custody while verifying and locking the receipt, without reopening the owner-home paths; reply binding keeps its existing route until its journal and endpoint custody move (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Mail entry requires its exact two-record declaration before descriptor receipt and configuration reads, replaces the consumed stdin socket with the null binding, and preserves descriptor duplication and rights-socket inspection failure causes in mail and worker entry refusals (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Private checkout retains configuration, hashing, Git and its external destination parent across namespace entry, refusing mismatched capabilities before state reads; settled checkpoint, checkout, import and harvest-preview cases distinguish execution through the received tools (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:checkout-entry-retains-custody``).

- Completed driver captures retain advisory driver and monitor state after lock removal, bound to the current step and start marker and never treated as live PID authority (``prob:lanes:claude-lane-finished-state-null-driver``; ``proto:lanelifecycle:completed-step-observation``; ``proto:workermonitor:completed-driver-observation``).

- Harvest recovery carries only its five used capabilities and requires no Git executable; checkpoint restores its relative-home refusal before descriptor receipt and has a focused coverage witness, and the namespace recovery fixture receives its hashing capability from the host (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:harvest-entry-retains-configuration``; ``claim:superlooplane:checkpoint-entry-retains-configuration``).

- Private import marking retains configuration, hashing and Git custody across namespace entry before validating the preserved checkpoint and import journal (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:import-entry-retains-configuration``).

- Private harvest and recovery retain configuration, hashing and Git custody through namespace entry before inspecting collection state; measurement refuses surplus capability declarations and private-report custody has its production test witness (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:harvest-entry-retains-configuration``; ``claim:superlooplane:private-reports-retain-received-custody``).

- Public harvest preserves protected backend refusals before child execution; namespace recovery independently pins its closed Claude gate and unchanged state (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``proto:superlooplane:harvest-selected-worker-state``).

- Private checkpoint entry retains configuration, hashing and Git custody through namespace entry, refusing malformed bundles before checkpoint state reads (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:checkpoint-entry-retains-configuration``).

- Private credential exercise refuses relative owner homes before reader custody; its digest inventory retires the removed reply comparison instead of pointing at an unrelated line (``proto:superlooplane:credential-exercise-backend``; ``rule:digests:inventory-evidence``).

- Credential measurement no longer requires or transfers an unused Git executable; its exact five-capability frame retains configuration and hashing custody (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:private-exercise-readers-retain-configuration``).

- Gated Claude exercise refuses worker files whose bytes differ from the token-only encoding, including duplicate members hidden by JSON value equality (``prob:box:claude-boxed-workers``; ``proto:superlooplane:claude-credential-exercise-payload``).

- Follow and context readers retain configuration and runs custody across namespace entry; replaced configuration paths supply no input, while raw follow events and bounded context evidence keep their public formats (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Driver reports and retirement lock reads retain operation-bound home, runs, entry and hashing custody across namespace entry; reader tool ownership and exact descriptor frames refuse before state reads (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:private-reports-retain-received-custody``).

- Private observed-host reads retain operation-bound configuration custody through namespace entry, preserving the protected reservation and observation checks when the configuration pathname is replaced (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:private-exercise-readers-retain-configuration``).

- Private credential measurement retains configuration, reservation and helper-evidence custody across namespace entry and pathname replacement, preserving worker token checks and refusing a disappearing census entry (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:private-exercise-readers-retain-configuration``; ``claim:superlooplane:reservation-census-stays-beneath-received-root``).

- Harvest and removal recovery require the protected backend's runtime gate before collection processing, refusing Claude records while activation remains closed (``prob:box:claude-program-binding-formats-pins-and-measures-its-hash``; ``proto:superlooplane:harvest-selected-worker-state``).

- Service authority fixtures require a spawning-thread endpoint and refuse before spawning when it is absent; nested guards restore the prior endpoint and a new thread inherits no hook, while production keeps its fixed endpoint (``prob:box:service-credential-test-hook-closes-by-default``; ``claim:superlooplane:service-fixture-endpoint-required``).

- Private harvest and home-layout readers retain configuration and checkpoint-tool capabilities through namespace entry, refusing changed identities and unsafe modes before plan reads (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:private-exercise-readers-retain-configuration``; ``claim:superlooplane:checkpoint-tools-use-received-capabilities``).

- Private worker-identity selection scans reservations, driver directories and protected residue beneath the received runs-root descriptor, retaining record validation and refusing a substituted root or linked record by name (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:reservation-census-stays-beneath-received-root``).

- Helper custody regression checks execute the received runtime through the production namespace receiver and socket service after pathname replacement, authorize a mapped loop peer, retain authority-thread evidence, and complete a loopback refresh through the production spawner beneath the retained home (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``claim:superlooplane:helper-service-executes-received-runtime``; ``claim:superlooplane:service-reservation-key-binds-held-runtime``; ``claim:superlooplane:service-credential-authority-retains-custody``).

- Door-agent exercise probes give verdict and output checks execution headroom beyond cleanup while retaining the separate short timeout and child-reaping bound; delayed real-runner fixtures pin the distinction (``prob:gates:door-modes-runner-probes-red-intermittently-after-the-custody-move``; ``test:unit:agent-probes-separate-semantic-and-timeout-budgets``).

- Native creation previews derive their ordered capability roles from the receiver definitions; the public preview fixture pins the complete required and optional lists, and partial-map exercise fixtures pin their runs-root alias refusal envelope (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- The network exercise acceptance executes its reservation-selected native capability through the production namespace entry after pathname replacement, distinguishing the held image-inspection exit from the replacement without claiming a measured box boundary (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Helper receipt names aliased home and runs roots as the runs-root refusal, and the credential handoff exercises the received client file through the refresh path while refusing a pathname fallback (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Runtime version-query regression derives its expected program version from the workspace package version, retaining its no-state-access assertion across release bumps (``prob:box:runtime-subprocess-contract-follows-the-workspace-version``; ``test:integration:version-and-usage-do-not-open-runtime-state``).

- Credited compute refusal regressions drive the production stub with the 1,000 ms caller budget on early and queued refusals, retaining raw announcement checks, the shared credit cap and exact final diagnostic assertions (``proto:superlooplane:request-lock-wait-credit``).

- Container helpers and the four container-backed exercises receive configuration custody alongside executable custody; registry, ledger and worker settings reads use the held directory despite pathname replacement, and ambient registry overrides refuse before helper pins or private reads (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``; ``proto:workercontracts:namespace-anchor-handoff``).

- Runtime and native creation read worker settings beneath the received configuration directory, retain the bounded parser and validated ACL checks, and refuse missing or unsafe held files despite substituted settings; isolated host-composer cases require registry-override refusal before pinning (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Compute deadline regressions retain the stronger unextended spawn-budget bound and force store contention on early execution-window refusals, queued deadline expiry and queued adjudicated refusals, keeping requested and registered figures exact while asserting their separate effective bound (``proto:superlooplane:request-lock-wait-credit``).

- Entry-version fixtures derive the current package version and their mismatches at compilation, keeping fresh and resumed probe contracts valid across workspace version bumps (``prob:box:entry-probe-fixtures-follow-the-workspace-version``; ``req:superlooplane:entry-fixture-package-version``).

- The credential refresh fixture joins the production helper bundle and its shared authority-thread handoff, verifying a real refresh exchange with only the client and clock capabilities transferred (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Native creation previews describe the capability bundle instead of retired descriptor flags, and creation receipt keeps owner home and runs root distinct while permitting the letter directory to reuse either (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Native creation selects worker UIDs from its verified configuration and held loop-storage history, preserving receipt and reconciliation checks after configuration or storage path replacement (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Admission-release regression readers consume store-wait progress before their final completion, with both release timings forced through a contended store and the execution and custody assertions retained (``proto:superlooplane:request-lock-wait-credit``).

- A service-to-stub regression pins a contradictory RUN-REPORT beside the unchanged node measurements and its persisted refusal; the spawn-budget assertion retains the original requested bound while the registration and request assertions remain exact (``proto:superlooplane:compute-deadline-and-evidence``; ``proto:superlooplane:request-lock-wait-credit``).

- The completed-command regression consumes sibling-record-wait progress through the production stub before checking the final completion, with a forced progress frame and unchanged execution-count and custody assertions (``proto:superlooplane:request-lock-wait-credit``).

- Estate-referral regressions use the production stub to consume contention progress before asserting the final adjudicated refusal and unchanged custody evidence (``proto:superlooplane:request-lock-wait-credit``).

- Compute replies preserve the exact registered and requested deadline bounds under store contention and name the credited bound separately as `effective_deadline_ms` (``proto:superlooplane:request-lock-wait-credit``).

- Namespace executable checks share their pin and image validation, retain the active operation’s refusal envelope and reject surplus exercise arguments before parsing the private form; the attempt runner and real runtime entry exercise held execution across pathname replacement (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Runtime and native creation plans use the registry and allocation snapshot validated beneath their configuration capability, including settings grants and worker identity selection, without reopening ambient registry paths (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Anchored native creation and runtime verification refuse every ambient registry override, including the canonical registry path, before reading grants or changing custody (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Warm public-cut acceptance leaves its configured Meson tree intact; only the replaced archive is reconfigured, and both setup walls remain reported (``prob:build:cut-acceptance-reconfigures-only-the-changed-tree``; ``proto:publicpack:configure-changed-cut-tree``).

- The container helper pins its credential client and clock before namespace entry and transfers only those held executable capabilities to the refresh thread, which executes them by descriptor (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Native creation reserves and finishes worker mail lifetimes beneath configuration and storage descriptors verified before namespace entry; its bundle retains the letter directory, any already-open rotation source, and credential refresh executables (``prob:homes:ancestor-trust-resolves-the-namespace-uid-map``).

- Authenticated compute-shaped requests receive their deadline announcement before admission, including route and root-registration refusals, so the stub retains the named refusal through admission and record waits (``prob:door:compute-stub-first-wait-covers-admission``; ``proto:superlooplane:compute-deadline-and-evidence``).

- A valid RUN-REPORT that disagrees with node measurements refuses as `door-compute-report-contradiction`, and a present report with an absent or invalid wall or exit as `door-compute-report-refusal`; replies retain the report's parsed wall and exit in `run_report` beside the node measurements, and missing node evidence keeps `door-compute-evidence-refusal` (``prob:door:run-report-contradiction-is-named-apart-from-missing-evidence``; ``proto:superlooplane:compute-deadline-and-evidence``).

- Door store contention receives bounded, measured deadline credit in the service and matching stub, with cumulative wait frames and reply figures; a two-requester regression pins pending custody and the existing unlocked agent-judgement boundary, without attributing the historical long custody hold to the agent (``prob:door:request-record-lock-released-before-triage``; ``proto:superlooplane:request-lock-wait-credit``).

- Mount, network, door-shape and door-attribution exercises retain their protected reservation’s selected executable and hashing custody through namespace entry, refusing changed records, programs and descriptor declarations (``proto:workercontracts:namespace-anchor-handoff``).

- Runtime preparation carries its configuration, worker storage and executable capabilities across namespace entry, verifies the native lifetime beneath held storage, and previews the bundle without requiring provisioned private paths (``proto:workercontracts:namespace-anchor-handoff``).

- Compute completion retains the node-measured wrapper wall and child user/system CPU even without a RUN-REPORT line; a present contradictory report refuses by name. Schema-six request custody uses the explicit rewrite for older records, preserving their walls with unmeasured CPU. The historical deployed null-wall observation has not been remeasured (``prob:door:door-compute-wrapper-wall-measured``; ``proto:superlooplane:compute-deadline-and-evidence``).

- Release refuses a non-string declared public version in Cargo repositories before check, dry-run or apply can proceed, retaining destination refs, objects and worktree (``prob:pack:release-refuses-a-non-string-public-version``).

- Container helpers retain host-verified entry, Podman and hashing file custody across namespace entry and execute protected-plan hashes, attempts and cleanup through held descriptors; the bundle refuses missing, substituted and excess descriptors and changed declarations (``proto:workercontracts:namespace-anchor-handoff``).

- Route documentation distinguishes the door registration route, the registry-only check-mode finding and every empty artifact rendered for retired routes (``proto:superlooplane:door-node-registration``; ``prob:homes:home-preparation-admits-a-loop-with-no-active-route``).

- Worker custody entry keeps consumed stdin bound to the null device and refuses non-UTF-8 launcher paths without lossy conversion; capability duplication failures name their system cause as `anchor-io` (``proto:workercontracts:namespace-anchor-handoff``).

- The two-account mail fixture leaves coordinator verification to the rootless worker acceptance, which checks unchanged verification and missing-lock refusal through the production descriptor handoff instead of an obsolete private invocation (``proto:workercontracts:namespace-anchor-handoff``).

- Worker-run birth and retirement and native lane retirement carry configuration, storage and executable custody through namespace entry and identity children; the runner retains only declared descriptors, and native retirement preserves its bounded command handling (``proto:workercontracts:namespace-anchor-handoff``).

- Cut and replay projection batch blob reads, object hashing and index updates per tree instead of spawning Git per file, preserving binary contents, path spelling, symlinks and modes; real Git traces pin the bounded process counts (``prob:pack:replay-projection-spawns-git-per-file``).

- Interrupted request rewrites can renew their helper snapshot after a concurrent helper arrival, requiring a new preview digest while retaining the original custody plan and preserving unrelated helper requests (``alg:superlooplane:request-schema-rewrite``).

- Anchor refusals retain the caller operation, failed custody or transport check and configuration parser cause; writable ancestors refuse as mode failures and system failures retain their errno (``req:workercontracts:namespace-anchor-refusals``).

- Mail startup carries verified configuration and executable descriptors through namespace entry, reads settings, ledger and registry beneath the held configuration, and preserves named capability and identity-drop refusals; scan-time configuration reads retain that anchor (``req:workercontracts:namespace-anchor-acceptance``).

- Host rubric and sign-in source walks validate the initial UID map and reject unrelated nobody ownership, including sticky ancestors, while retaining explicit owner and loop grants (``req:workercontracts:namespace-anchor-authority``).

- Citation planning bounds each linter invocation and both output streams to 120 seconds, killing its process group and reaping its leader on timeout while retaining diagnostics and refusing before publication; real-process and built-binary regressions pin cleanup and unchanged destinations (``prob:pack:cut-linter-invocation-time-bound``).

- Door agent calls give Codex sibling private configuration and temporary directories, keeping its home outside the child temporary root and removing both after reaping (``prob:door:door-agent-codex-home-outside-temp``).

- Cuts refuse a selected owner snapshot carrying an `unpublished` field when the publication manifest has no register declaration, preventing unaudited register publication and dangling snapshot references (``prob:pack:manifest-declares-the-unpublished-register``).

- Registered state-root ownership refusals name the state root instead of the loop registry; mapped request fixtures assert the custody root and both uids (``prob:door:two-uid-fixtures-assert-owner-mismatch``).

- Runtime rubric admission compares the effective uid with the real entered uid, restoring refusal of entries that change only the effective uid (``proto:superlooplane:bounded-rubric-judgement``).

- Custody readers compare the complete mode with the named read/search ACL mask for private files, the registry, loop tiers, settings and transferred configuration locks, refusing ordinary group grants and widened masks; fixtures also preserve the ledger readers’ ACL contract (``prob:homes:exact-mode-readers-reason-about-the-acl-mask``).

- The route-rendering contract names the owner-side Codex home as the destination for door-only loops and distinguishes it from the canonical credential source (``prob:homes:render-routes-codex-home-from-custody``).

- Standalone route rendering refuses an absent loop before publication while retaining empty node sections for retired routes; fixtures pin missing-key refusal without active routes and preserve home contents across registry refusals and route reactivation (``prob:homes:home-preparation-admits-a-loop-with-no-active-route``).

- Codex reconciliation collapses identical complete generated SSH headers to one, preserves owner comments and refuses conflicting or incomplete duplicate headers (``prob:homes:reconciled-ssh-config-header-written-once``).

- Codex home preparation and reconciliation select the loop’s active registry routes when no nodes are named, while an explicit node list remains the selection override (``prob:homes:codex-reconcile-resolves-nodes-from-routes-row``).

- Sign-in home checks resolve the loop’s active registry rows when no nodes are named, preserving explicit subsets and reporting registry failures without changing the home (``prob:homes:check-signin-home-resolves-active-registry-rows``).

- Sign-in homes prepare and reconcile an empty node section when the loop has no active routes, report the observation, and retain credentials, worker-key bindings and unrelated SSH stanzas (``prob:homes:home-preparation-admits-a-loop-with-no-active-route``).

- The empty-route home fixture declares its executable dependency in the build ledger, including the shifted call-site identities (``prob:homes:home-preparation-admits-a-loop-with-no-active-route``).

- Registry path admission and worker-identity refusal text share component-fault classification, preserving dot-component precedence and accepted path forms (``prob:homes:routes-worker-form-shares-path-component-predicate``).

- The shared route-path classification test carries the inventory label derived from its function name (``prob:homes:routes-worker-form-shares-path-component-predicate``).

- A registered Git receive can complete beside its box’s running compute request while same-class requests and other operations retain bounded admission exclusion (``rule:superlooplane:door-request-admission``).

- Deferred list rewrites remove complete dotted stale-family and singleton assignments; rendered TOML is parsed before replacement, so active dotted-singleton duplication refuses without changing the source (``prob:linter:deferred-writer-parses-its-output-before-replacing``; ``prob:linter:deferred-mode-rewrite-keeps-a-stale-catalogued-table``).

- Folder-matrix checks and writes ignore cell padding and valid table delimiter layout while preserving exact cell content, row identity, order and count; equivalent layouts remain unchanged, while a tab anywhere in a delimiter row and an empty delimiter cell remain stale, matching the formatter’s space-only delimiter grammar (``prob:linter:matrix-comparison-normalises-cell-layout``).

- Claim projections stop the introductory gloss at the first trimmed level-one rustdoc heading, leaving section headings and bodies out of test-index and folder-matrix cells (``prob:linter:claim-extractor-stops-at-rustdoc-sections``).

- Request-list contention refusals add listing-level elapsed time; regressions pin the shared deadline at a contended second acquisition and include helper state in read-only snapshots (``rule:superlooplane:requests-list-contention``).

- The door rubric check admits the caller’s service uid alongside root and the loop uid at install and runtime; a mapped non-root service fixture verifies distinct loop custody and foreign-owner refusal (``prob:door:door-rubric-custody-admits-service-uid``; ``proto:superlooplane:bounded-rubric-judgement``).

- The shared request reader rejects upload bounds and output counts on preflight refusal records (``conv:superlooplane:door-transport-compatibility``).

- Tools packs classify their generated provenance as an optional exact publication member; a fresh pack audit against the supplied 41-entry estate register measures zero occurrences and zero owed debt (``prob:pack:tools-tree-burn-register-matches``).

## [0.4.1] - 2026-11-06

### Changed

- Regression coverage verifies that 24 repeated learned door decisions retain their adjudicated allow and execute once per request without calling an agent; attribution of the historical excess wall remains open (``prob:door:learned-hit-judgement-wall-after-bite-6``).

### Fixed

- The region-reader catalogue classifies a terminal `.j2` template by its inner file kind and treats a `LICENSE-AGPL_3_0` licence notice as opaque (``prob:linter:region-reader-catalogue-gains-j2-and-the-agpl-text``).

- To-do derivation excludes the header's ownership citation from the summary and name, preserves it through label insertion and repair, and leaves summary citations unchanged (``prob:linter:todo-derivation-keeps-the-ownership-slot``).

- Reach reconciliation supplies self and the crate-bearing root without declared rows, refuses redundant structural-root rows, and preserves explicit reach to a crateless root (``prob:linter:reach-reconciliation-supplies-the-structural-root-like-self``).

- Catalogued burn policies accept exact ABNF exclusions on their owner surfaces, retain derived share exclusions, and report the paths excluded from both prose and code censuses (``prob:linter:catalogued-burn-families-accept-an-exclude-relation``).

- Pack verification declares and probes its unzip prerequisite, refusing ``unzip_unavailable`` before extraction when it cannot run; deployment names the prerequisite as a requirement independent of build placement (``prob:pack:stage-verify-declares-its-extraction-dependency``).

- List rewrites retain active family containers, remove stale singleton and family entries beside deferred bytes, and canonicalize inline owners without duplicate keys in either mode; malformed rewrite sources refuse without writes (``prob:linter:deferred-mode-rewrite-keeps-a-stale-catalogued-table``).

- Nested corpus roots require tracked ownership metadata before loading their snapshot, and a failed tracked-file census names its own refusal (``prob:linter:nested-root-with-no-tracked-paths-is-accepted-vacuously``).

- Publication tests compare author, committer and tagger instants as epoch seconds, also checking stored offsets and the reported date across Git date renderings (``prob:pack:cut-acceptance-compares-epoch-seconds``).

- Sign-in home tests pin the check-mode registry user refusal without writes and bind reversed host selections to each worker stanza (``prob:homes:registry-node-user-refusal-check-mode-test``; ``prob:homes:codex-home-hosts-test-pins-stanza``).

- Request listings share one bounded lock-acquisition deadline across reads and name the elapsed wait and retry remedy on contention expiry, without changing request records (``rule:superlooplane:requests-list-contention``).

- The door attribution probe shares a 55-second budget from its main function across calls and retries, caps stub calls at 35 seconds and receive at 15 seconds within the remaining budget, and names top-level timeouts while leaving missing observations unmeasured (``proto:superlooplane:registered-ssh-transport``).

- The door's direct policy publication reads the loop registry through the ACL mask that mail provisioning leaves on it, so the door publishes its policy after the cutover (``sec:loophome:mail-migration``).

- The door's tier custody check compares the private and direct tier modes through the ACL mask that mail provisioning leaves on the private tier, so the policy publication passes its custody check after the cutover (``sec:loophome:mail-migration``).

## [0.4.0] - 2026-11-05

### Changed

- Installed worker instructions use the mounted mailbox, name its submission grammar and verified steering rule, and distinguish the initial brief and inert legacy slots (``prob:mail:confined-box-mount``; ``prob:mail:legacy-entry-retirement``).

- Round previews refuse missing or drifted birth metadata, configuration state and mailbox grants without creating or repairing them (``prob:mail:round-transport-over-mail``).

- Worker preparation publishes its claim watermark atomically under the run-table lock so interrupted writes preserve rebirth capacity (``prob:mail:worker-birth-in-the-lane-launcher``).

- Migration documentation assigns worker mailbox instructions to the instance's held cutover documents, outside the migration command (``prob:mail:migration-command``).

- Mail migration snapshots and parks only mail configuration, restoring private configuration ancestors by metadata while credential siblings remain in loop custody (``prob:mail:migration-command``).

- Entry dispatch exposes its intercepted-word inventory, live capture documentation is retained, and follow drops obsolete zero-valued correspondence cost fields (``prob:mail:legacy-entry-retirement``).

- Round previews verify retained mail pins without publication, admission waits for bounded pin writers, and the estate pin projection has its own 1 MiB implementation bound (``prob:mail:round-transport-over-mail``).

- Inbox presence checks report unavailable folders through the existing fail-open path, and ordinary waiting refuses an unavailable inbox (``prob:mail:notice-and-ordinary-waiting``).

- Mail directory overflow identifies the registry or allocations metadata instead of blaming the submitted letter (``prob:mail:delivery-core-and-user-unit``).

- Worker preparation retains a unique claim stamp across retirement, and mail compaction releases deregistered-loop pins while projecting inventory pins from its single record read (``prob:mail:worker-birth-in-the-lane-launcher``).

- Mail migration inventories legacy stores and retained run evidence, relocates worker execution homes, preserves opaque history with restartable manifests, and holds activation behind verified deployment and rollback boundaries (``prob:mail:migration-command``).

- Retired mail custody remains service-recoverable after UID release, while unavailable active endpoints retain their inbox evidence (``prob:mail:worker-birth-in-the-lane-launcher``; ``prob:mail:delivery-core-and-user-unit``).

- Ordinary loop entry no longer dispatches legacy letters commands; worker follow retains event evidence without reading correspondence sidecars, and initial briefing is an immutable input outside mail (``prob:mail:legacy-entry-retirement``).

- Resumed rounds bind service-verified mail before authorization, retain exact delivery bytes for step evidence, and release journal pins on retirement; reply settlement consumes verified worker-to-loop mail and the legacy round-letter commands are retired (``prob:mail:round-transport-over-mail``).

- Mail hooks expose only the arrival notice from inbox presence, and ordinary filesystem waiting arms before listing and reconciles every wakeup without reading letters (``prob:mail:notice-and-ordinary-waiting``).

- Box launches bind only their worker mail folder read-write at /mail, identify it through SUPERLOOP_MAIL, and include its service ownership and worker binding in confinement checks (``prob:mail:confined-box-mount``).

- Delivery reports an oversized loop configuration as invalid-directory, preserving oversize for letter admission (``prob:mail:delivery-core-and-user-unit``).

- Worker launch refusals name mail provisioning and legacy-home relocation, and protected receipt reads have a 4 KiB implementation bound (``prob:mail:worker-birth-in-the-lane-launcher``).

- Worker retirement transfers retained mailbox custody to the service before releasing the UID, and worker-run close serializes retirement against launch while retaining names (``prob:mail:worker-birth-in-the-lane-launcher``).

- Worker creators reserve immutable mail identities before home creation, publish only complete endpoints and retain retired names and UID receipts across retries and replacement (``prob:mail:worker-birth-in-the-lane-launcher``).

- Lane preparation accepts the preserved service search ACL, and delivery retries contended loop configuration without blocking other loops (``prob:mail:loop-mail-at-birth``).

- Mail scans isolate unavailable actors, bound loop configuration reads and install a refusal-aware user unit in the user data search path (``prob:mail:delivery-core-and-user-unit``; ``prob:mail:loop-mail-at-birth``).

- Mail provisioning pins its helper image and enters the private working directory before dropping credentials, preserving access beneath a private host-home prefix (``prob:mail:loop-mail-at-birth``).

- Explicit loop provisioning stages isolated mail folders and creates loop-owned routing configuration while preserving existing bytes, retained names and service ACLs on retry (``prob:mail:loop-mail-at-birth``; ``prob:mail:mail-configuration-never-shares-the-registry-file``).

- The host-session mail core serializes opaque delivery, fresh loop-owned routing decisions, durable refusal projection and capacity-aware recovery; its user unit enters the existing subordinate namespace without enabling itself (``prob:mail:delivery-core-and-user-unit``).

- Mail completion clears resolved transport errors and measures retention age from the latest known instant so clock rollback postpones pruning without permanent pins (``prob:mail:journal-records-recovery-and-retention``).

- Mail publication syncs protected snapshots before acceptance, publishes inbox bytes by one no-replace rename, and recovers through journal witnesses and restartable source restoration without redelivery (``prob:mail:journaled-inbox-publication``; ``req:mail:inbox-publication``).

- Mail persistence protects delivery records and UTC reservations, derives recovery from publication witnesses, and bounds retained history with pinned evidence and restartable compaction (``prob:mail:journal-records-recovery-and-retention``; ``req:mail:records-recovery-retention``).

- Registry, worker allocation and mail parsing share the identity production, with leading hyphens refused, command words admitted as names and storage failures separated from syntax (``prob:mail:name-grammar-alignment``; ``reg:mail:identity-names``).

- Door admission waits up to 30 seconds within the request deadline before refusing concurrency, reports the actual wait and a 30-second retry recommendation in JSON and stderr, and admits requests when the held guard clears (Door request admission, ``rule:superlooplane:door-request-admission``; capability mediation (`rule:workercontracts:capability-mediation`)).

### Fixed

- The migration census binds a retired worker home to its inode alone, because the anonymous device numbers of btrfs subvolumes change across mounts while inodes stay (``sec:loophome:mail-migration``).

- The ancestor-trust checks of the allocation ledger, the workers settings and the runs root accept the overflow uid that an unmapped root shows inside a user namespace, so the migration can read the ledger it freezes as namespace root (``sec:loophome:mail-migration``).

- The private protected-file reader compares the mode through the ACL mask that mail provisioning leaves on the registry and the ledger, so the door install runs after the cutover (``sec:loophome:mail-migration``).

- The namespace-root migration fixture writes its ledger, registry, service settings and home with the real estate's modes (``sec:loophome:mail-migration``).

- Driver launch opens step letters without following symlinks or blocking on special files, and names `--step-letter` and its path in refusals (`rule:workercontracts:launch-and-evidence`).

- Document that compute store writers, including the admission record, retry against the compute request's own 1,800-second deadline (`rule:workercontracts:capability-mediation`).

## [0.3.2] - 2026-11-02

### Fixed

- Round launches retain the selected letter text beside the pointer brief for both driver backends, including resumed and threadless continuations; retries preserve the pointer input (`rule:workercontracts:letters-and-retention`).

- Replay attributes unparseable public root metadata to its input context before refusing (`req:output:failure-class-naming`).

- Replay author examples use the same double-quoted identity as cut (`spec:outputspec:command-and-output-contracts`).

- Release refuses conflicting public and Cargo workspace versions, naming both declarations (`rule:commandcontracts:public-release-version-agreement`).

- The 0.2.0 release notes have one dated section listing each entry once, every entry citing its contract label, so release-note selection is unambiguous (`rule:commandcontracts:public-release-version-agreement`).

- Door writers retry contended record locks until the request deadline, retain completed effects across a sibling's longer record hold, and report lock wait time and known holder identity in the service journal and worker refusal (`rule:workercontracts:capability-mediation`).

- Door records retain the base writer wait after their request deadline, connection refusals disclose only typed lock contention, and request-scoped wait diagnostics distinguish retry expiries from final timeouts (`rule:workercontracts:capability-mediation`).

- Release honors Git’s merge and tag signing switches, reports preview signing intent and final object identities, and refuses signer failures before moving refs (`rule:commandcontracts:public-release-signing`).

- Release signing declares its disposable GPG test dependencies, cleans fixture agents and socket directories on every exit path, names signer failures, and checks unsigned object shapes before promotion (`rule:commandcontracts:public-release-signing`).

- The release unsigned-shape test name agrees with its inventory label, keeping the candidate linter gate enforceable (`rule:commandcontracts:public-release-signing`).

- Disposable signing-home cleanup diagnostics use the explicit stderr writer required by the workspace gate (`rule:commandcontracts:public-release-signing`).

## [0.3.1] - 2026-11-02

### Added

- The public-set manifest accepts an optional `[public] version = "X.Y.Z"`, the repository's release version, distinct from the manifest-format `version`; every manifest reader refuses a malformed declaration.

### Changed

- `superloop-pack release` takes the release version from the Cargo workspace manifest's `[workspace.package] version` when development carries one, and otherwise from the manifest's `[public] version`; it refuses `version-missing` when neither is declared and reports the selected `version_source`.

## [0.3.0] - 2026-11-02

### Added

- The digest specification (`spec:digests:handles-and-bindings`) distinguishes digest handles, 16-hex-digit prefixes of the full digest sized against a declared collision budget, from cryptographic bindings, which keep the full digest and state the forgery they prevent, the trusted reference and the actor-controlled side; it installs with the other specifications.

- The digest specification inventories each digest use by package, file and line as a binding or a handle, and names the unstated protections and the handle migrations that need coordinated reader changes.

- `superloop-pack replay` reports burn matches as pre-existing when the matched value already occurs in the public root at the same path or corresponding metadata field, allowing already-public history to replay while refusing introduced values.

- `superloop-pack replay --author "Name <addr>"` sets every replayed commit's author and committer identity while preserving source dates; the private report records the mapping and source metadata remains subject to burn checks.

## [0.2.0] - 2026-11-02

### Added

- `build-sync census` reads explicit ledgered installation maps and document roots; `--installations-only` checks document repositories without Cargo metadata (`rule:buildcontracts:installation`).

- `superloop-pack replay` projects linear source history onto an existing public development branch, preserving commit metadata and skipping unchanged public trees. Each source commit uses its own manifest, bounded by the tag's final public policy; missing historical manifests, README sources and licences refuse. The entire range is preflighted against the external burn register before destination writes; refusals name their check, source ordinal and commit, and path or field, and retain a private refusal record and diagnostic scratch (`rule:buildcontracts:repository-boundaries`).

- `superloop-pack release` validates a pinned public development tree and creates an unsigned merge and annotated version tag in one expected-old transaction advancing main and development, with check and dry-run reports and an explicit three-ref push allowlist (`rule:commandcontracts:public-release-version-agreement`).

- `superloop-lint` reports `inactive_prose_owner`: a declared owner whose partitions attribute Markdown sources but which activates no `labels.mints-well-formed` row, because such an owner's prose silently left the corpus and read like a clean result (`[SUPERLOOPLINT-rule:lintcontracts:ownership]`).

- `superloop-lint` accepts `nested = [{ owner, root, reason }]` in the owner declarations for a nested corpus checked as its own repository; the loader refuses an unregistered owner, a root outside the owner's partitions, a root without a loadable linter snapshot, or an empty reason (`[SUPERLOOPLINT-rule:lintcontracts:ownership]`).

- `superloop-lint` defers an activated pair whose row names a repository-local programme (`programme = { package, binary }`) instead of refusing an uncatalogued policy; the report gains `deferred` and `deferred_policies`, the pair's list table is accepted by shape, and `clean` stays the catalogued policies' verdict (`[SUPERLOOPLINT-rule:lintcontracts:verdicts]`).

- `superloop-pack cut` takes the default annotated tag title from the manifest's required `[public] name` (`NAME TAG`, then the CHANGELOG section body; `--tag-message` overrides verbatim), and the shared reader refuses a blank or multi-line name (`rule:buildcontracts:build-provenance`).

- `superloop-pack cut` and the linter's `public_set` check refuse an include row that selects the root README while `[public] readme` names a different source, naming the selector to turn into an exclusion with a reason (`rule:buildcontracts:repository-boundaries`).

### Changed

- `superloop-pack cut` retains the historical snapshot and the linter's output when `citation-sites` refuses, and names the retained directory in the refusal (`req:output:report-path-validity`).

- Private architecture, runbooks and linter design history leave the tools tree together with their ownership and prose inventory; public projections and the empty label register remain checked, and consumer-generated lockfiles remain local build inputs (`[SUPERLOOPLINT-spec:lintcontracts:linter-contracts]`).

- Public tools now carry their README and reusable worker, command, linter and build contracts directly; operational history and instructions are served by the instance publication (`spec:workercontracts:worker-boundaries`).

- Tools installations retain public specifications and executable identities while instance-owned maps, wrappers and the runtime unit leave the tools build (`spec:buildcontracts:build-and-installation`).

- Sign-in home commands accept `--charter PATH`, default to the instance worker-charter publication, refuse unavailable inputs before changing a home, report the resolved path, and reconcile existing Codex charter links (`rule:workercontracts:launch-and-evidence`).

- The unresolved-import finding names the owner and prefix it searched, and says when the owner activates no `labels.mints-well-formed` row (`[SUPERLOOPLINT-rule:lintcontracts:references]`).

### Fixed

- Nested-root containment is judged against the tracked universe, so an untracked or ignored file under a nested root no longer refuses the declaration (`[SUPERLOOPLINT-rule:lintcontracts:ownership]`).

- A burn or lower rewrite of the list declarations keeps the bytes and position of list tables deferred to a repository programme (`[SUPERLOOPLINT-rule:lintcontracts:maintenance]`).

- A `programme` row checked outside a Git checkout refuses with a message naming the programme check and its reason (`[SUPERLOOPLINT-rule:lintcontracts:verdicts]`).

- The pack's real-linter fixtures activate their prose, so the fixtures pass the `inactive_prose_owner` finding (`[SUPERLOOPLINT-rule:lintcontracts:ownership]`).

## [0.1.0] - 2026-10-12

### Added

- `superloop-lane` and `superloop-gate-submit` for running worker lanes and checking changes before integration.
- `door-ssh` and `door-service` for mediating command execution.
- `build-sync` and `superloop-install` for staging build outputs and installing declared releases.
- `superloop-lint` for checking repository documentation and declarations.
- `superloop-pack` for publishing selected source trees with independent Git history.
- `superloop-steward` for polling transcripts and reporting work progress.
- `superloop-claude-hook` and `permission-triage-hook` for handling harness events and command permissions.
- GPL-3.0-or-later code and CC0-1.0 documents, with no backwards compatibility before 1.0.

[Unreleased]: https://github.com/coraxloop/superloop-tools/compare/v0.38.2...HEAD
[0.38.2]: https://github.com/coraxloop/superloop-tools/compare/v0.38.1...v0.38.2
[0.38.1]: https://github.com/coraxloop/superloop-tools/compare/v0.38.0...v0.38.1
[0.38.0]: https://github.com/coraxloop/superloop-tools/compare/v0.37.0...v0.38.0
[0.37.0]: https://github.com/coraxloop/superloop-tools/compare/v0.36.0...v0.37.0
[0.36.0]: https://github.com/coraxloop/superloop-tools/compare/v0.35.0...v0.36.0
[0.35.0]: https://github.com/coraxloop/superloop-tools/compare/v0.34.1...v0.35.0
[0.34.1]: https://github.com/coraxloop/superloop-tools/compare/v0.34.0...v0.34.1
[0.34.0]: https://github.com/coraxloop/superloop-tools/compare/v0.31.0...v0.34.0
[0.31.0]: https://github.com/coraxloop/superloop-tools/compare/v0.30.1...v0.31.0
[0.30.1]: https://github.com/coraxloop/superloop-tools/compare/v0.30.0...v0.30.1
[0.30.0]: https://github.com/coraxloop/superloop-tools/compare/v0.29.0...v0.30.0
[0.29.0]: https://github.com/coraxloop/superloop-tools/compare/v0.28.0...v0.29.0
[0.28.0]: https://github.com/coraxloop/superloop-tools/compare/v0.27.1...v0.28.0
[0.27.1]: https://github.com/coraxloop/superloop-tools/compare/v0.27.0...v0.27.1
[0.27.0]: https://github.com/coraxloop/superloop-tools/compare/v0.26.0...v0.27.0
[0.26.0]: https://github.com/coraxloop/superloop-tools/compare/v0.25.0...v0.26.0
[0.25.0]: https://github.com/coraxloop/superloop-tools/compare/v0.24.1...v0.25.0
[0.24.1]: https://github.com/coraxloop/superloop-tools/compare/v0.24.0...v0.24.1
[0.24.0]: https://github.com/coraxloop/superloop-tools/compare/v0.23.1...v0.24.0
[0.23.1]: https://github.com/coraxloop/superloop-tools/compare/v0.23.0...v0.23.1
[0.23.0]: https://github.com/coraxloop/superloop-tools/compare/v0.22.0...v0.23.0
[0.22.0]: https://github.com/coraxloop/superloop-tools/compare/v0.21.0...v0.22.0
[0.21.0]: https://github.com/coraxloop/superloop-tools/compare/v0.20.0...v0.21.0
[0.20.0]: https://github.com/coraxloop/superloop-tools/compare/v0.19.1...v0.20.0
[0.19.1]: https://github.com/coraxloop/superloop-tools/compare/v0.19.0...v0.19.1
[0.19.0]: https://github.com/coraxloop/superloop-tools/compare/v0.18.1...v0.19.0
[0.18.1]: https://github.com/coraxloop/superloop-tools/compare/v0.18.0...v0.18.1
[0.18.0]: https://github.com/coraxloop/superloop-tools/compare/v0.17.0...v0.18.0
[0.17.0]: https://github.com/coraxloop/superloop-tools/compare/v0.16.0...v0.17.0
[0.16.0]: https://github.com/coraxloop/superloop-tools/compare/v0.15.1...v0.16.0
[0.15.1]: https://github.com/coraxloop/superloop-tools/compare/v0.15.0...v0.15.1
[0.15.0]: https://github.com/coraxloop/superloop-tools/compare/v0.14.3...v0.15.0
[0.14.3]: https://github.com/coraxloop/superloop-tools/compare/v0.14.2...v0.14.3
[0.14.2]: https://github.com/coraxloop/superloop-tools/compare/v0.14.1...v0.14.2
[0.14.1]: https://github.com/coraxloop/superloop-tools/compare/v0.14.0...v0.14.1
[0.14.0]: https://github.com/coraxloop/superloop-tools/compare/v0.13.3...v0.14.0
[0.13.3]: https://github.com/coraxloop/superloop-tools/compare/v0.13.2...v0.13.3
[0.13.2]: https://github.com/coraxloop/superloop-tools/compare/v0.13.1...v0.13.2
[0.13.1]: https://github.com/coraxloop/superloop-tools/compare/v0.13.0...v0.13.1
[0.13.0]: https://github.com/coraxloop/superloop-tools/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/coraxloop/superloop-tools/compare/v0.11.0...v0.12.0
[0.11.0]: https://github.com/coraxloop/superloop-tools/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/coraxloop/superloop-tools/compare/v0.9.0...v0.10.0
[0.9.0]: https://github.com/coraxloop/superloop-tools/compare/v0.8.2...v0.9.0
[0.8.2]: https://github.com/coraxloop/superloop-tools/compare/v0.8.1...v0.8.2
[0.8.1]: https://github.com/coraxloop/superloop-tools/compare/v0.8.0...v0.8.1
[0.8.0]: https://github.com/coraxloop/superloop-tools/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/coraxloop/superloop-tools/compare/v0.6.0...v0.7.0
[0.6.0]: https://github.com/coraxloop/superloop-tools/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/coraxloop/superloop-tools/compare/v0.4.2...v0.5.0
[0.4.2]: https://github.com/coraxloop/superloop-tools/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/coraxloop/superloop-tools/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/coraxloop/superloop-tools/compare/v0.3.2...v0.4.0
[0.3.2]: https://github.com/coraxloop/superloop-tools/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/coraxloop/superloop-tools/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/coraxloop/superloop-tools/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/coraxloop/superloop-tools/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/coraxloop/superloop-tools/releases/tag/v0.1.0
