# Changelog

This records changes to the projected shared distribution. The tools repository's changelog records changes to the tools as a whole; a tools release need not change shared content or produce a shared release.

## [Unreleased]

## [0.24.0] - 2026-12-18

### Added

- Export the `superloop-machine-output` JSON diagnostic layer and resolved filter for caller-owned tracing registries. Compatibility: existing initializers retain their filter precedence and JSON event output; the new signatures expose `tracing-subscriber` 0.3 `Layer`, `LookupSpan` and `EnvFilter`, requiring `tracing-subscriber` 0.3.23 or later, and a move to 0.4 would be breaking.

## [0.22.0] - 2026-12-17

### Added

- Add `superloop-source-identity` for Git source observation and explicit release verification under caller-declared overlay paths, with an independent Git consumer. Compatibility: no prior shared contract exists for this crate.
- Add the `observation` control kind and a bounded complete-line JSON writer to `superloop-machine-output`. Compatibility: the new kind uses envelope schema 2 with caller-owned payload fields; existing kinds retain schema 1 and their bytes. The shared crate does not define a tool's observation vocabulary.

## [0.21.0] - 2026-12-15

### Added

- Select `superloop-file-publication` for staged file and batch publication with an explicit mode, link and replacement contract and an independent Git consumer. Compatibility: no prior shared contract exists for this crate.
- Select `superloop-machine-output` for machine JSON results and control records, with `ExitClass`, `EarlyExit`, `DebugArgs`, `emit_result`, diagnostic redaction and bounded panic publication. An independent Git consumer exercises it. Compatibility: no prior shared contract exists for this crate.
- Select `superloop-publication-selection` for pure path selection with `must_exist` presence, relocation-source collision diagnostics and `MustExistMissing` issues. An independent Git consumer exercises it. Compatibility: no prior shared contract exists for this crate.
- Select `superloop-byte-match` as a Git-consumable library with an independent consumer acceptance test. Its literal byte offsets, ASCII-letter boundary rule and non-overlapping accepted matches are specified in the package contract. Compatibility: no prior shared matcher contract exists.

### Changed

- Exercise the projected workspace and each independent Git consumer on Rust 1.90.0, matching the package manifests' minimum compiler version. Compatibility: shared release acceptance requires that toolchain in addition to nightly and stable.
- Remove unused `tracing` dependencies from `superloop-byte-match` and `superloop-test-support`. Compatibility: neither crate now brings `tracing` into a consumer's dependency closure; `superloop-execwrap` continues to use it for emitted events.

## [0.20.0] - 2026-12-11

### Added

- Prepare the first generated Git source distribution of `superloop-execwrap` and `superloop-test-support`: source-faithful crate trees, a projected Cargo workspace, public contracts, both licences and source provenance. On Linux, the shared release battery verifies the projected workspace on the selected nightly and current stable toolchains and two independent Git consumers on stable; Rust 1.90 and other Unix platforms remain unverified. Compatibility: no earlier shared release or compatibility promise exists; consumption begins with a pinned Git revision after publication, not a package registry.

[Unreleased]: https://github.com/coraxloop/superloop-tools-shared/compare/v0.24.0...HEAD
[0.24.0]: https://github.com/coraxloop/superloop-tools-shared/compare/v0.22.0...v0.24.0
[0.22.0]: https://github.com/coraxloop/superloop-tools-shared/compare/v0.21.0...v0.22.0
[0.21.0]: https://github.com/coraxloop/superloop-tools-shared/compare/v0.20.0...v0.21.0
[0.20.0]: https://github.com/coraxloop/superloop-tools-shared/releases/tag/v0.20.0
