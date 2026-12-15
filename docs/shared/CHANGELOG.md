# Changelog

This records changes to the projected shared distribution. The tools repository's changelog records changes to the tools as a whole; a tools release need not change shared content or produce a shared release.

## [Unreleased]

### Added

- Select `superloop-byte-match` as a Git-consumable library with an independent consumer acceptance test. Its literal byte offsets, ASCII-letter boundary rule and non-overlapping accepted matches are specified in the package contract. Compatibility: no prior shared matcher contract exists.

### Changed

- Remove unused `tracing` dependencies from `superloop-byte-match` and `superloop-test-support`. Compatibility: neither crate now brings `tracing` into a consumer's dependency closure; `superloop-execwrap` continues to use it for emitted events.

## [0.20.0] - 2026-12-11

### Added

- Prepare the first generated Git source distribution of `superloop-execwrap` and `superloop-test-support`: source-faithful crate trees, a projected Cargo workspace, public contracts, both licences and source provenance. On Linux, the shared release battery verifies the projected workspace on the selected nightly and current stable toolchains and two independent Git consumers on stable; Rust 1.90 and other Unix platforms remain unverified. Compatibility: no earlier shared release or compatibility promise exists; consumption begins with a pinned Git revision after publication, not a package registry.

[Unreleased]: https://github.com/coraxloop/superloop-tools-shared/compare/v0.20.0...HEAD
[0.20.0]: https://github.com/coraxloop/superloop-tools-shared/releases/tag/v0.20.0
