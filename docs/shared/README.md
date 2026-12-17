# superloop-tools-shared

The [published shared repository](https://github.com/coraxloop/superloop-tools-shared) contains `superloop-byte-match`, a literal byte matcher, `superloop-source-identity`, a Git source observer, `superloop-file-publication`, a staged file publisher, `superloop-machine-output`, a machine CLI output library, `superloop-publication-selection`, a pure publication selector, `superloop-execwrap`, a Unix process and log-routing library, and `superloop-test-support`, a development-only executable fixture library. Their API and behavioral contracts are in the package READMEs. The [superloop-tools repository](https://github.com/coraxloop/superloop-tools) remains the authoring source; contributions belong there.

The selected crates are consumed as Git dependencies pinned to a full commit revision; the [pack guide's Cargo example](https://github.com/coraxloop/superloop-tools/blob/main/packages/superloop-pack/README.md) shows a full-revision pin of a released version and puts test support under `[dev-dependencies]`. The inherited `publish = false` does not offer a package-registry release. The root Cargo manifest is generated from the selected members; the emitted publication manifest records the projected inventory, and `docs/shared-library-provenance.toml` identifies the source tools commit and projection definition. Provenance is not a signature check: verify that the signed tools tag named in it resolves to its source commit.

## Verified support

`superloop-execwrap` uses Unix APIs. Release acceptance exercises the generated workspace on selected nightly, current stable and Rust 1.90.0 on Linux. Each crate also has an independent Git consumer test on stable and Rust 1.90.0. The package manifests inherit `rust-version = "1.90"` from the tools workspace. Other Unix platforms have not been verified.

Fresh Git consumer resolution needs a reachable Cargo registry index, directly or through a configured mirror. `superloop-execwrap` tests require `/dev/full` as a character device, and `superloop-test-support` requires executable `/usr/bin/cp` wherever it runs.

## Licences

The code is GPL-3.0-or-later (`LICENSE-CODE`); the documents are CC0-1.0 (`LICENSE-DOCS`).
