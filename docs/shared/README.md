# superloop-tools-shared

This generated source distribution contains `superloop-execwrap`, a Unix process and log-routing library, and `superloop-test-support`, a development-only executable fixture library. Their API and behavioral contracts are in the package READMEs. The tools repository remains the authoring source; contributions belong there.

Both crates are consumed as Git dependencies pinned to a full commit revision. The inherited `publish = false` does not offer a package-registry release. The root Cargo manifest is generated from the selected members; the emitted publication manifest records the projected inventory, and `docs/shared-library-provenance.toml` identifies the source tools commit and projection definition. Provenance is not a signature check: verify that the signed tools tag named in it resolves to its source commit.

## Verified support

The implementation uses Unix APIs. Release acceptance exercises the generated workspace on selected nightly and current stable Rust on Linux, and separately exercises each crate in a stable Git consumer workspace. The package manifests inherit `rust-version = "1.90"` from the tools workspace. This publication was verified on the recorded selected nightly and current stable toolchains; Rust 1.90 support has not been verified. Other Unix platforms have not been verified.

Fresh Git consumer resolution needs a reachable Cargo registry index, directly or through a configured mirror, even though the Git dependency itself uses a local file URL in the release battery. The workspace legs resolve from the local registry cache. `superloop-execwrap` tests require `/dev/full` as a character device, and `superloop-test-support` requires executable `/usr/bin/cp` on Linux.

The Linux acceptance run selected nightly `rustc 1.102.0-nightly (e25a27c33 2026-12-10)` and stable `rustc 1.100.1 (20ddd0171 2026-11-25)`. The two generated-workspace resolutions each contained 56 packages; the stable execwrap and test-support Git consumer resolutions contained 44 and 23 packages. The release acceptance record retains each complete lock identity. A different compiler or resolution is outside that evidence.

## Licences

The code is GPL-3.0-or-later (`LICENSE-CODE`); the documents are CC0-1.0 (`LICENSE-DOCS`).
