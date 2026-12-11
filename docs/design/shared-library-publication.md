# Shared library publication design · `rec:publictools:shared-library-publication-design`

This record binds the planned build and its acceptance. The three invariants below are ratified and the requirement and rule are adopted, but the shared distribution, its projection, verification battery and repository have not been built or published. Their statements live here under the TOOLS owner until the build is accepted; the lasting locations are named below. Existing tools publication and installation follow (`alg:contributing:release`) and (`rule:deployment:tag-before-install`).

## Purpose and boundary · `sec:sharedpublication:purpose`

The planned `superloop-tools-shared` repository would be a generated source distribution of independently usable `superloop-execwrap` and `superloop-test-support` crates. An outside project would select a crate, pin a Git revision or release tag, read its contract and licences, build with its own toolchain and environment, test its use and choose when to update. The tools tree would remain the sole authoring location for implementations, tests, contracts and publication inputs, so its maintainers could change a crate and its tools callers in one commit. The generated repository would have independent publication history but no independently authored implementation.

The design seeks source fidelity, declared-path closure, reproducible provenance, truthful support claims, change-driven publication and stable published names. Eligibility is judged by (`crit:buildcontracts:shared-library-eligibility`); planned manifest checks alone would not establish runtime prerequisites or arbitrary source-level reads, so review and isolated tests would remain necessary. A shared signed release tag would identify a verified release; outsiders could still fetch other public commits.

## Published shape and Cargo projection · `sec:sharedpublication:shape`

The planned tree would contain each selected package's manifest, README, source and tests, plus root ``Cargo.toml``, ``README.md``, ``CHANGELOG.md``, ``LICENSE-CODE``, ``LICENSE-DOCS``, ``rust-toolchain.toml``, ``.gitignore``, ``public-set.toml``, focused ``.linter/`` declarations and generated ``docs/shared-library-provenance.toml``. Package ``meson.build`` files, the tools root Meson graph, unrelated packages and ``Cargo.lock`` would be excluded. Shared publication documents and focused linter declarations would be authored in the tools tree and copied to declared destinations; the published README would route contributions back here. Code would retain GPL-3.0-or-later and documents CC0-1.0, with both licence files included. The inherited `publish = false` would remain: initial consumption would be through Git, not a package registry.

Only the root Cargo manifest would be projected: derive members from selected ``packages/*/Cargo.toml``, preserve the source resolver, copy `[workspace.package]` and `[workspace.lints]` verbatim, and retain only `[workspace.dependencies]` inherited by selected members without altering those retained declarations. The projection would copy no profiles and add no repository URL. Every package entry would retain its source path, bytes and mode, including member manifests. The existing emitted publication-manifest snapshot and the new provenance member would be generated separately, not as Cargo rewrites. The inherited dependencies currently needed are `textwrap`, `thiserror`, `tracing` and `tempfile`; neither selected package currently depends on another tools crate or on `pulldown-cmark-to-cmark`, whose separate fork publication would be unaffected.

## Scoped manifest and refusals · `sec:sharedpublication:selection`

The planned ``public-set.shared.toml`` would select the two package scopes and named root inputs without classifying unrelated tools paths. Within that scope the existing common manifest reader would check missing inputs, ambiguity, unsafe paths and applicable dead rows; excluding package Meson fragments would be selection. Pack's existing blob projection would own generation and validation. Named input relocations would cover publication documents and configuration without a templating language. Implementation would belong in ``packages/superloop-cli-common/src/public_set.rs`` (tier 0) and ``packages/superloop-pack/src/cut.rs`` (tier 2), an edge already allowed by (`rule:buildcontracts:tiers`); no new crate or tool is planned.

Pack would check local paths declared by selected manifests and the generated root: direct, inherited, renamed, optional and target-specific dependencies in ordinary, development and build tables; declared targets, build scripts, READMEs, licence files and workspace paths; and paths required by emitted publication or configuration manifests. An in-tree dependency on an unselected package, an escaping or missing local path, a missing inherited value or an unsupported resolution-affecting form would refuse the cut. The first implementation would refuse root `[patch]` and `[replace]` tables. Selection patterns would not be literal file references; provenance paths would name their source-repository context explicitly. A refusal would name the manifest, field and affected dependency or path, exit with status 3 and leave destination refs unchanged. Pack would neither silently add crates nor substitute registry dependencies for local paths.

Manifest inspection would not establish `include_str!` inputs, dynamically chosen fixtures or arbitrary build-script reads. Review and independent build and test evidence would cover that boundary. The existing whole-tree census would retain tier and ledger ownership.

## Versions, release selection and provenance · `sec:sharedpublication:versions`

The planned shared version would equal the tools release version of its source commit, with tags `vX.Y.Z`; package versions would continue to inherit the copied workspace value. Release groups would remain protocol-authority metadata rather than separate version units. A real shared release would be cut only from a tools release commit whose shared content changed, so some tools versions would have no matching shared release. Version advancement, refreshed source identity and release stamps alone would not count as a shared-content change; code, tests, contracts, dependencies, lints, toolchain selection, licences and meaningful publication-document changes would. This comparison would select releases and never normalize emitted bytes. The existing pre-1.0 compatibility policy (`sec:publictools:versioning`) would remain.

The scoped cut requires `--tag vX.Y.Z` matching the source root's `workspace.package.version`. Its generated ``docs/shared-library-provenance.toml`` records `tools_tag`, full `source_commit` and `source_tree`, source-repository `source_manifest_path` and full `source_manifest_blob`, and `projection_definition`, without local paths or run timestamps. The definition is `superloop-pack/shared-projection/1`; its literal in ``packages/superloop-pack/src/cut.rs`` is bumped whenever a projection rule changes. The scoped reader uses `[scope]` package roots and named inputs with explicit `[[relocations]]`; the source manifest is a named input relocated to ``public-set.toml``. Neither ``public-set.toml`` nor the existing archive-provenance schema is overloaded. The shared signed tag message would include the tools tag and full commit with release notes through the existing `--tag-message` facility; a matching nonempty changelog section would be required.

## Toolchain and platform claims · `sec:sharedpublication:support`

Execwrap uses Unix APIs, while initial verification is planned on Linux; the publication would distinguish that implementation restriction from verified support and would claim no other Unix platform without evidence. Test support's Linux verification prerequisites would also be explicit. The copied `rust-version = "1.90"` field would be inherited metadata, not current evidence of Rust 1.90 support. Until the later minimum-version leg passes, the planned README would say: “The package manifests inherit `rust-version = "1.90"` from the tools workspace. This publication was verified on the recorded selected nightly and current stable toolchains; Rust 1.90 support has not been verified.” That sentence would become publishable only after its nightly and stable checks run.

|Subject|Selected nightly|Current stable|Rust 1.90|
|-------|----------------|--------------|---------|
|Generated workspace: build all targets and test|Required for first publication|Required for first publication|Later scope|
|Independent Git consumers|No separate leg|Required for first publication|Separate later slice|

Stable would be selected explicitly for the generated workspace, overriding its nightly toolchain file. Compiler versions and dependency resolutions would be recorded. The later Rust 1.90 leg would first require that compiler to be provisioned; its two consumer workspaces would declare `rust-version = "1.90"` and resolver 3, resolve afresh and run their checks. Support claims would cover only configurations actually exercised, as (`req:publictools:shared-support-is-verified`) requires.

The slice 3 fixture battery now selects stable explicitly, records compiler versions and each resolved lock identity in its release output, and verifies both generated-workspace builds and independent Git consumers on Linux. That fixture evidence establishes no Rust 1.90 or other Unix-platform claim, and the real shared manifest and publication inputs remain slice 4.

## Acceptance · `sec:sharedpublication:acceptance`

The existing `release-pack-consumer` owner in ``packages/superloop-pack/tests/consumer.py`` would gain the shared branch. It would check equal tree IDs from repeated identical cuts; fidelity of package entries and absence of package Meson files and ``Cargo.lock``; scoped selection, manifest-path closure and refusals that preserve destination refs; an explicit linter check of the emitted repository; fresh resolution followed by `cargo build --all-targets` and `cargo test` in the generated workspace on selected nightly and current stable; and two independent stable workspaces using Git file URL dependencies pinned by full `rev`. One would consume execwrap ordinarily; the other would exercise test support as a development dependency through `cargo test`.

The source whole-tree gate would retain fmt, clippy and rustdoc; the generated battery would not duplicate them, and its `cargo test` would cover doctests. The release suite would explicitly invoke the second-manifest cut because the source linter's ordinary root check discovers only ``public-set.toml``. Any acceptance left in ``packages/superloop-pack/tests/cut_acceptance.py`` would also need its `slow` registration invoked. Execwrap's `/dev/full` test is to fail with a named prerequisite when the device is missing (today it returns success), with the README prerequisite landed alongside it; that README is already the crate's rustdoc root. The archive fixture would retain its archive generation, missing-`unzip` refusal, staged verification and `superloop-cli-common` consumption, while its handwritten shared-members approximation would be replaced by the real projection. Once the shared repository exists and passes acceptance, the outside-consumer route in ``packages/superloop-pack/README.md`` and root entry points could be updated; the tools source archive would still carry execwrap for tools builds.

## Release preparation and transport · `sec:sharedpublication:release`

Normal preparation would select a signed tools release, verify its source identity and version, and check for changed shared content. In a clean local shared clone on `development`, `cut --previous` would prepare candidate D. The exact projected tree would be verified before notes and a provenance-bearing tag message were prepared. `release --check` would retain M and D and would have to show the expected publishing identity and `commit,tag` signing. Pinned apply would create R with parents M and D and exactly D's tree, sign `vX.Y.Z`, and advance both branches to R. A person holding the shared repository's forge account would perform the atomic public push; pack and agents would prepare only. Public refs and signature would be read back, and tree-bound verification evidence would stay with the release record. The unsigned `cut --public-tag` route would be excluded.

The only planned release-code extension is bootstrap: when `main` is absent, initial cut would supply D and bootstrap would create signed R with D as its sole parent, atomically create `main`, advance `development` and create the tag. Expected absence would be pinned, and a concurrently created `main` would refuse apply. Normal release behavior would remain unchanged. Tools publication authority remains with (`alg:contributing:release`); installation admission remains with (`rule:deployment:tag-before-install`).

## Ratified and adopted statements · `sec:sharedpublication:statements`

The following three invariants are ratified under the TOOLS owner. The first two bind the planned shared build and its acceptance; the third already governs the tools' own signed releases by its words. Their labels would move to ``docs/spec/build-contracts.md`` for the first two and root ``README.md`` at (`sec:publictools:public-releases`) for the third only when the shared build is accepted, without duplicate mints.

**Invariant (Shared source projection)** · `inv:buildcontracts:shared-source-projection`

Each released tree of `superloop-tools-shared` is reproduced exactly from one recorded tools commit by the recorded projection definition, and each entry it publishes under `packages/` has the path, bytes and mode of that commit's entry.

This would preserve one authoring source and reproducible provenance. Planned blob projection, entry comparisons and repeated-tree checks would enforce it.

**Invariant (Shared dependency closure)** · `inv:buildcontracts:shared-dependency-closure`

Every local path that a manifest in a released shared tree declares, directly or through workspace inheritance, resolves to an entry of that same tree.

This would prevent dependence on an enclosing tools checkout. Planned path validation and isolated builds would enforce its declared-path scope; semantic admission is separately governed by (`crit:buildcontracts:shared-library-eligibility`).

**Invariant (Verified signed release)** · `inv:publictools:signed-release-is-verified`

Every signed release tag published from these tools' public repositories names a tree whose required verification passed.

This ensures released trees passed their required checks. The planned shared release preparation would bind verification evidence to the candidate tree before signing and publication.

The following engineering statements are adopted under the TOOLS owner. The requirement would move to the root README and shared-distribution documentation, and the rule would move to root ``README.md`` at (`sec:publictools:public-releases`), only when the shared build is accepted.

**Requirement (Verified shared support)** · `req:publictools:shared-support-is-verified`

The shared distribution states support only for platforms and toolchains that its recorded verification exercised.

This would keep shared-only support claims within the evidence. The planned recorded matrix and publication review would enforce it.

**Rule (Shared publication authority)** · `rule:publictools:shared-publication-authority`

Only a person holding the shared repository's forge account creates that repository and pushes to it; each push only fast-forwards `main` and `development` and never moves or deletes a published tag, and preparation by tools or agents confers no push.

This assigns the external publication act and preserves names. The account holder's planned transport discipline and forge protections would enforce it; pack cannot enforce an independently performed push. Creating absent branches and tags would be bootstrap, not movement or deletion of published names.

## Delivery slices · `sec:sharedpublication:slices`

|Slice|Work and documentation timing|Acceptance bar|
|-----|-----------------------------|--------------|
|1. Design record|This record, the contributing route, publication classification and the canonical lock exclusion; no shared behavior is presented as built.|Label routing, file classification, document checks and the repository whole-tree gate.|
|2. Projection|Scoped common manifest reader, pack Cargo projection, path refusals and generated provenance, with tests; pack documentation follows implemented behavior.|Fidelity, repeatability, closure, scope isolation and destination-ref preservation, plus the full gate.|
|3. Acceptance and fixture repair|Extend the consumer battery, fix ``/dev/full``, and land its prerequisite and truthful toolchain/platform text.|Nightly and stable workspace checks, stable Git consumers, emitted-tree linter check, actual data-loss test execution, release suite and resource evidence; stable provisioning first.|
|4. Publication inputs and accepted contracts|Real shared manifest, README, changelog and configuration inputs; move the five labels to their lasting locations without duplication.|Actual projection and independent acceptance, provenance and licence checks, claim/evidence review and the full gate.|
|5. Bootstrap and first publication preparation|First-release support and tests; prepare release objects; the account holder creates and pushes the repository, after which consumer-route documentation changes.|Expected-absence races, signature failure, conflicting tags, unchanged normal release tests and remote read-back.|
|6. Rust 1.90 verification|Provision and exercise the separate minimum-version consumer leg; amend support claims only after success.|Fresh compatible resolution and both consumer checks on recorded Rust 1.90, without substitution.|

Release-history documentation for both distributions belongs with the implemented publication flow. No later slice's behavior is available merely because it is described here.
