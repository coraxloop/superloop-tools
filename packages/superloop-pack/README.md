# `superloop-pack` · `guide:publicpack:public-pack`

`superloop-pack` builds provenance-bound ZIP archives from fixed Git tags and verifies them in an empty disk-backed staging directory. It executes typed child-process arguments and never invokes a shell.

## Command line · `sec:publicpack:command-line`

```text
superloop-pack build --tag TAG --out FILE.zip --burn-register PATH [--linter-version TEXT]
superloop-pack stage-verify --pack FILE.zip --burn-register PATH --linter PATH --staging DIR
superloop-pack cut --tag TAG --manifest public-set.toml --out DIR --author "Name <addr>" [--date RFC3339] [--public-tag NAME] [--message TEXT] [--tag-message TEXT] [--previous DIR] [--burn-register PATH] [--linter PATH]
superloop-pack replay --since SRC --tag TAG --manifest public-set.toml --out DIR --previous DIR --burn-register PATH --linter PATH --public-root OID [--accept-generated-drift] [--author "Name <addr>"]
```

`--linter-version` defaults to `unspecified`; supplying it binds an archive release's registered linter version into the manifest. All five commands (`build`, `stage-verify`, `cut`, `replay`, and `release`) declare `agent-text` output mode. Successful evidence and refusal lines go to standard output, followed by exactly one terminal report; `build` and `stage-verify` retain their path-free refusals:

```text
RUN-REPORT exit=STATUS wall=SECONDS.MILLISs verdict=VERDICT
```

A sole `--version` emits one JSON version record on standard error, leaves standard output empty and exits zero, or one if emission fails. Help and other accepted version argument forms retain their text and terminal report. Failure to publish the owned standard-output report also uses standard error.

## Public cut · `sec:publicpack:public-cut`

The cut command reads the tracked publication manifest from a clean checkout of the tag and writes only its selected Git blobs, preserving executable and symbolic-link modes. The public README source is consumed and published only at the root as `README.md`; the public manifest describes the emitted inventory. If a different README source is declared, a selected root `README.md` refuses and names the include selector to change to an exclusion with a reason. The manifest uses a namespace and version triple, include and exclude row tables, reserved exclusions, and a public table naming the required repository `name` (the default tag title is `NAME TAG`), README source, `licence_code` (`LICENSE-CODE`) and `licence_docs` (`LICENSE-DOCS`). Selectors ending in a slash are literal prefixes; other selectors support component-local `*` and `?` globs. A whole-tree manifest classifies every tracked path exactly once. Ordinary rows must match something; reserved rows may be absent. Excluded rows require reasons. Both licence files must be selected regular files; a missing code or documents licence refuses publication and names the missing path.

A scoped manifest adds `[scope]` with literal `packages = ["packages/name", ...]` roots and exact source-relative `inputs = ["path", ...]`; its include and exclude rows classify only tracked files in those roots and inputs, while each named package manifest and input must exist. `[[relocations]]` rows give explicit `source` and `destination` paths for selected named inputs; a scoped cut requires the README source to reach `README.md` and the manifest source to reach `public-set.toml`. It generates only root `Cargo.toml`: members come from selected package manifests, the resolver and inherited workspace dependency declarations remain, `[workspace.package]` and `[workspace.lints]` are copied verbatim, and profiles are omitted. Selected package entries keep their path, bytes and mode. The cut refuses missing or escaping declared local paths, dependencies on unselected packages, missing inherited values, root `[patch]` or `[replace]`, unsupported dependency forms and relocation collisions before destination refs change; a refusal names the manifest, field and affected dependency or path and exits 3. Scoped cuts currently refuse `public.unpublished`.

The manifest's `public.unpublished` field declares the destination of the generated register of public citations whose definitions are excluded; entries record only each label, its owner, and its manifest path class. The declaration requires a selected owner snapshot; the cut sets that snapshot's `unpublished` field to the manifest path. Without the manifest declaration, no register is generated; excluded-definition citations and a selected owner snapshot carrying an `unpublished` field refuse, whether its source register is selected or excluded. Unsafe destinations, collisions with publication inputs and selected symlinks refuse. An existing selected destination must be the register named by the source owner snapshot. The public snapshot declares that register; the linter reports those citations as resolved-unpublished and rejects uncited entries. Recutting a public tree retains its live unpublished addresses when its manifest snapshot declares the register; a public tree whose owner snapshot carries the field without that declaration refuses. The cut invokes the required `--linter` executable through its versioned `citation-sites` JSON protocol; pack does not link the linter library. The protocol requires the current `identity` object; an absent or null identity refuses, while a null artifact digest remains valid. Deploy the matching pack and linter together. Each citation-sites invocation has a 120-second bound, including draining both output streams; timeout kills the child process group, reaps the leader and retains its partial streams with the historical snapshot, refusing before publication. The same bound applies to replay citation planning, whose refusal keeps the timeout reason and the retained scratch path. A non-zero linter exit refuses and retains the linter's standard output and error in the diagnostic scratch its refusal names. Built-binary regressions pin the refusals of a missing `--linter`, a non-zero exit, malformed JSON and an unknown namespace or version before publication, with source refs and worktree unchanged; their transport fixtures replay or alter a response measured from the real linter. Register planning and owner-snapshot rewriting read the requested commit’s blobs independently of the clean-worktree preflight. Projection reads blobs with a Git batch and writes hashes and index entries in batches per tree, preserving their bytes and modes. A declared register requires an outside-tree `--burn-register` in the existing values schema. Missing, empty, malformed, or source-contained inputs refuse. The guard checks each entry's label, owner and path class with the burn register's declared match kind after lowercasing both field and value (`identifier` bounded by ends or non-ASCII-letter bytes, `substring` anywhere); a refusal names the field and kind and never the value, and names the entry by its one-based ordinal (`entry N of M`) when any case-folded burn value occurs in its label. The audit input is never published.

An initial output must be absent or an empty directory and receives one root commit with no source history. For later releases, `--previous` and `--out` must resolve to the same clean public repository; one commit is added over its head, even when the tree is unchanged. The required author supplies both author and committer, commits are unsigned, and `--date RFC3339` sets both dates for initial and later commits (an explicit offset or Z is required, fractional seconds are truncated to Git’s whole-second precision); without it the source commit time supplies both dates. The default commit subject is `feat(release): publish NAME` with `--public-tag NAME`, or `feat(release): publish the source set` without it, with no body. `--message TEXT` overrides the whole message verbatim, requires non-empty text, and normalizes trailing newlines to one; the report records `message_override=yes` when supplied. The source commit remains in the cut report only. `--public-tag NAME` creates an annotated, unsigned tag on the public commit, validates its Git ref name, uses the publishing author as tagger and the commit date as tag date, and binds the release notes; identical inputs reproduce the same tag object, and the report includes `public_tag=NAME`. The tag message is `REPOSITORY NAME`, with REPOSITORY taken from required `public.name`, followed by a blank line and the body of the published `CHANGELOG.md` section `## [VERSION] - DATE` (NAME without its leading `v`), ending at the next `## ` heading with link reference definitions omitted and trailing blank lines trimmed; a missing file or section or an empty section body refuses with the required heading, while `--tag-message TEXT` overrides the whole tag message verbatim, refuses empty, whitespace-only or NUL text, and records `tag_message_override=yes`. The report gives copied files, bytes, public commit, stored date and tree hashes, tag, source commit and elapsed wall time. The public tree is assembled separately before publication, without Git content filters; unsupported entries, dirty inputs, overlapping source/output roots and moved tags refuse.

## Replay · `sec:publicpack:replay`

`replay` performs the one-time transition from private source history to public development history. Run it in a clean source checkout with HEAD at TAG. SRC and TAG accept commit IDs or refs and are reported as full IDs. Both `--out` and `--previous` must name the same clean public clone, checked out on `development` at exactly `--public-root`; a mismatch reports both IDs. An empty range refuses with `nothing to replay`.

The command preflights the entire first-parent range SRC..TAG, oldest first, and refuses merges, disconnected ancestry, invalid identities, unsupported entries, missing licences and invalid manifests. Each source commit is projected through its own committed manifest at the `--manifest` path: its selection rows classify that commit's tree, and its README source and licence paths are the commit's required inputs. TAG's committed manifest bounds every projection from above: a historical path is emitted only when TAG's rows select it at its public destination (README.md through TAG's README source), and generated paths obey the same bound. The bound only removes paths, so a path an older manifest excluded never becomes public. A historical manifest that predates `[public] name` takes TAG's name; an existing name is preserved. The optional `public.unpublished` field has no TAG fallback: each historical manifest must declare its register when its selected citations need excluded definitions, or replay refuses before changing the destination. A missing or invalid historical manifest, an unclassified historical path, and a missing README source or licence refuse with the commit and path; nothing falls back to another commit's policy, an internal root README or today's working tree. The selected manifest is rendered as a public snapshot of the bounded selection, consuming exclusion and reserved rows. Owners and unpublished citations come from each historical tree. A declared register destination must pass the final manifest bound or replay refuses; register audit evidence names that declared destination.

Citation planning materializes one historical input tree at a time under TMPDIR and invokes the linter's `citation-sites` protocol. A successful invocation removes the snapshot; a citation-sites refusal retains the historical snapshot and linter stdout/stderr in a `pack-citations-*` directory named in the reason. These scratch reads bypass Git filters and hooks and never live under the output repository. Set TMPDIR to a private disk-backed directory outside both checkouts. Preflight may write private diagnostic evidence there, but leaves destination objects, refs and worktree untouched. No destination write occurs until the entire range and staged public trees pass validation.

The external, nonempty burn register scans every projected path and blob, every source message, and both identities, including commits that will be skipped. Matching uses the register's case-folded identifier or substring rules and never prints the matched value. Private messages and identities require a separately reviewed source decision; replay never silently sanitizes them. Unsupported metadata that cannot survive the unsigned `commit-tree` writer refuses.

A matched value already occurring in the public root's blob at the same path is pre-existing public content: replay reports the match and continues because that value was already public there, even when other bytes in the file changed. Root matching uses the same case-folded identifier or substring rule as candidate matching. A value absent from the root's blob at that path, or a path absent from the root, still refuses. The same rule applies separately to each scanned metadata field when the matched value occurs in the public root commit's corresponding field. Path matches still refuse. The private JSON report and summary line list every pre-existing match with its ordinal, commit, path or field, matcher kind and register kind, never the matched value. This keeps already-published history replayable after the register grows, including history repaired before the range's tip.

Every refusal after preflight begins prints a JSON record and writes a detailed private `refusal.json` in a retained `pack-replay-evidence-*` directory under TMPDIR, which also holds any staging repository. The record names `check`, `ordinal` (0 is SRC, the excluded base; 1 is its first child), `commit`, `field`, and `path`; a path matching the register is replaced by its `sha256:` digest. Burn matches add `matcher_kind` (identifier or substring) and `register_kind`, never the value. Unresolved ordinals and commits remain unset in the JSON context. The private report lists checks completed before refusal; stdout gives their count and the report and scratch paths. The operator removes retained evidence and citation snapshot directories after review. Refusals during validation leave destination objects, refs and worktree untouched.

The projected SRC tree must match the public root. Differences refuse as `generated drift` with the affected paths unless `--accept-generated-drift` explicitly accepts them. Accepted drift is recorded and enters the first changed public tree. After preflight, a private staging repository holds only public ancestry and projected objects. Every projected tree passes the linter's public-pack check with evidence that it consumed the external register. A tree equal to its mapped parent's tree is listed as `skipped` and maps to that parent. Otherwise one unsigned, single-parent commit preserves the original timestamps, timezone offsets and message bytes, and the original author and committer identities unless `--author` maps them. Source signatures are omitted and reported. Only after all checks pass does an expected-old update advance `development`.

Use `--author "Name <addr>"` to attribute public history to the publishing loop. Every replayed commit then uses that name and email for both author and committer, preserving each source identity's timestamp and timezone offset and the source message bytes. Without the option, source identities are preserved. The private mapping records original and resulting identities and dates; skipped commits create no new identity. Source metadata burn scans run before mapping, and mapped identities also undergo burn checks, so attribution cannot conceal a source match or introduce a new burned identity.

Built-binary regressions pin malformed historical manifest refusal, unpublished label/owner/path-class audit context, drift-path burn checks and complete author/committer identity preservation, with destination refs, object counts and worktree compared on refusal.

Keep the JSON report private: it records the full range, public root and final tip/tree, ordered mapping and parent mapping, original and resulting identities and dates, message digests, selected and omitted path counts, drift, projection/linter versions and digests, policy/register digests, and check exits and wall seconds. A human summary and the terminal report follow the JSON on stdout; no report is placed in the public clone. Identical inputs reproduce identical public objects and mappings; timing and scratch locations are observational fields. `cut` remains available for historical publication reproduction and selection tests when the historical manifest satisfies the current publication contract, including the register declaration when its owner snapshot carries `unpublished`; it remains outside normal import, deployment and release.

## Release · `sec:publicpack:release`

```text
superloop-pack release --repository DIR --version X.Y.Z --manifest public-set.toml --author "Name <addr>" [--date RFC3339] [--tag-message TEXT] [--changelog CHANGELOG.md] [--expected-main M] [--expected-development D] [--check | --dry-run]
```

Release runs against a clone of the public repository with `main` and `development`. Run `--check` before apply and retain its M and D; pass those full object IDs as `--expected-main` and `--expected-development` to apply. Apply requires both pins and refuses with `unpinned` if either is absent; `--check` and `--dry-run` may omit them. The working tree must be clean, main must be an ancestor of development, and development must differ from main. An existing version tag refuses. When D carries Cargo.toml, its `[workspace.package] version` must equal the requested version, and any declared `[public] version` must be a string equal to that Cargo version; non-string declarations refuse as `version` in check, dry-run and apply, while a disagreement refuses as `version-mismatch` and names both fields and versions. Otherwise the selected manifest must declare `[public] version = "X.Y.Z"`; an absent declaration refuses as `version-missing`. Either source differing from the requested version refuses as `version-mismatch`. The top-level manifest version array describes the manifest format, not the repository release. The manifest at D must name the public repository, and the selected changelog at D must contain a non-empty `## [X.Y.Z]` section (optionally followed by ` - YYYY-MM-DD`). Paths are repository-relative. Validation reads committed D blobs even when another branch is checked out.

The command creates a merge R with parents M then D and exactly D's tree, with subject `chore(release): merge development into main for vX.Y.Z`. The supplied author is both author and committer; both dates use `--date` or D's committer date and offset. The annotated tag's title is `NAME vX.Y.Z` from the manifest name; its body is the matching changelog section, with reference definitions omitted and trailing blank lines trimmed. `--tag-message` replaces the tag text verbatim, while the changelog section remains required. Empty, whitespace-only and NUL-containing overrides refuse.

Repository `commit.gpgsign` and `tag.gpgsign` independently enable merge and tag signing through Git’s configured `gpg.program` and `user.signingkey`, as with `git commit -S` and `git tag -s`; false or absent leaves the corresponding object unsigned. There is no signing option flag. Signing failure refuses before refs move.

Apply stages objects privately, then locks and verifies both branches and tag absence in one Git expected-old transaction before promoting objects and committing all three refs. A stale development tip refuses without advancing either branch or publishing the tag; check the newer development and obtain new pins before retrying apply. A conflicting tag requires reconciliation, never replacement or a different version chosen to bypass the conflict. The release contains D, so advancing development to R needs no force push. A release is never rewound: a failed installation takes a corrective new release, numbered under (`[TOOLS-alg:contributing:release]`); it is a patch only when that test says so. For the tools, transport the signed merge and tag atomically to the public forge before installation (`[TOOLS-rule:deployment:tag-before-install]`); operations builds only the published tag on `main` (`[TOOLS-def:deployment:development-build]`), (`[TOOLS-rule:deployment:host-builds-from-tags]`), with lock handling at (`[TOOLS-sec:publictools:build]`).

`--check` validates and reports state `checked`; `--dry-run` reports state `prepared`. Both compute the prospective objects without writing repository objects or refs. Apply reports `locally-committed`. The `signing` report field is `none`, `commit`, `tag`, or `commit,tag`; `signing_key` is null in previews and unsigned applies, and otherwise the JSON-quoted configured key identifier (or author identity selector if no key is configured). Previews never invoke the signer and report unsigned-shape hashes for `commit` (printed as `R`) and `tag_object`; apply reports the final hashes after signing. Each report gives M, D, R, the tree, annotated tag object, JSON-quoted title, body byte count, JSON-quoted `version_source` (the selected file and field), and exactly these three refspecs:

```text
refs/heads/main refs/heads/development refs/tags/vX.Y.Z
```

The superloop's transport script holds its coordination lock through remote acknowledgement and pushes those three refs together with `git push --atomic REMOTE refs/heads/main refs/heads/development refs/tags/vX.Y.Z`. It must refuse a remote without atomic push support. Pack never pushes. After transport failure, retain the prepared local objects and revalidate local and remote tips under the coordination lock before retrying exactly those objects; never overwrite intervening imports. Remote acknowledgement is recorded by the script. A clone checked out on old main may need its index and working tree synchronized afterward; the command changes refs and objects only.

## Archive build · `sec:publicpack:archive-build`

The build command resolves `TAG` as a tag ref, its commit, tree, and commit time. It requires `HEAD` to equal that commit and `git status
--porcelain=v1 --untracked-files=all` to be empty. Git creates the unmanifested archive directly from the tag's object database with the pathspec `.` and `:!local`; ignored, untracked, and modified working-tree bytes therefore cannot enter even if the work tree changes after preflight.

The command hashes that archive, parses and hashes the non-empty burn register, renders the provenance member, and creates the final ZIP with Git's typed `--add-file` mechanism. A fixed `--mtime` equal to the commit time applies to both archives. The tag is resolved again before a mode-0644 staged file is renamed over the destination. A missing or moved tag, dirty or wrong checkout, malformed register, failed Git archive, or failed publication refuses the build. Success prints the final ZIP SHA-256 followed by the complete manifest.

## Provenance manifest · `sec:publicpack:provenance-manifest`

The member `docs/public-pack-provenance.toml` has this strict schema; unknown fields refuse verification:

```toml
pack_format = 1
tag = "v1.0.0"
commit = "0123456789abcdef0123456789abcdef01234567"
tree = "89abcdef0123456789abcdef0123456789abcdef"
archive_sha256 = "64 lowercase hexadecimal digits"
burn_register_sha256 = "64 lowercase hexadecimal digits"
burn_register_count = 2
linter_version = "registered version text"
```

`archive_sha256` identifies the deterministic ZIP before the manifest is added. The digest printed by the command identifies the complete published ZIP. The register count uses the linter's strict TOML shape: one non-empty `values` array whose entries contain exactly a non-empty `value` and a `match` value of `substring` or `identifier`.

## Verification · `sec:publicpack:verification`

The deployment prerequisites are Git and an executable `unzip` on PATH, plus the explicitly supplied linter. The node image or its package layer supplies `unzip` before the verifier or release consumer gate runs; bsdtar does not satisfy this prerequisite because the verifier executes the program named `unzip` from PATH. The extraction stage probes `unzip -v` without an archive and refuses `unzip_unavailable` with status 5 if the program cannot run successfully, before attempting extraction or writing staging contents.

Verification performs these checks in order and prints every outcome and wall duration. When one refuses, every later check is printed as skipped.

1. `staging` (status 4) requires an absolute, existing, empty directory whose complete component chain contains no symlink. Its filesystem device ID must equal the device ID of the process temporary root. The report prints both IDs and `same_mount=yes`; the registered temporary root is the disk-backed storage-class reference.
2. `archive_members` (status 5) parses the ZIP end record, central directory, and every corresponding local header before extraction. It rejects ZIP64, split, encrypted, non-UTF-8, duplicate, escaping, absolute, backslash, symlink, special-file, `local/`, and `.git/` members, plus local/central name disagreement and file/descendant collisions.
3. `extraction` (status 5) checks the `unzip` prerequisite, invokes it directly with typed arguments, then proves the extracted regular-file/directory tree exactly equals the audited member tree and contains no symlink or special file.
4. `manifest` (status 6) reads the strict provenance member and validates its format, object IDs, digests, non-zero register count, and non-empty fields.
5. `burn_register` (status 7) requires the supplied register to resolve outside staging, parses the same strict non-empty shape, and matches its raw-byte SHA-256 and entry count against the manifest.
6. `inert_index` (status 8) runs typed `git init -q` and `git add -A` in staging. It creates no commit and imports no history.
7. `linter_execution` (status 9) directly runs the supplied executable as `check --root DIR --public-pack --burn-input PATH` and parses its single JSON result. Only the linter's declared success or findings statuses reach the verdict check.
8. `linter_verdict` (status 10) requires process success, `clean: true`, zero failures, `public_pack: true`, and zero `owed` in the burn block and its family rows. At least one family must bind the supplied register through `source_kind: external`, its exact `source` path, and a positive `declared` value count. Every bound family must have zero occurrences, including kept occurrences: a public pack never carries a registered private value. Growth (`occurrences > registered`) is `burn_evidence` even when the linter exits with findings. Only a burn refusal carries family details, naming only the rows responsible for debt, growth, private occurrences, or a failed register binding. The summary's `burn_declared` retains its value-count meaning: it sums declared values in the bound external families, not the number of burn families.

The verifier proves standalone root conformance, absence of owed burn debt, and a non-vacuous zero census of the supplied register's values. A clean linter report without a bound external family refuses because it does not prove the register was read. It intentionally does not build the extracted workspace. The release orchestrator performs the third proof: a package-scoped build of those exact extracted bytes on its registered build machine, bound to the manifest source identity.

Activating `public-pack.values-absent` requires a policy document naming the values file and a burn-list section as well as the activation row. The policy's owner section accepts `surface`, `values`, `exclude`, and the optional `activation = "public-pack"`; unknown fields and other activation values refuse. Without that selector, plain checks retain the requirement for a repository-local, non-empty values document. With it, plain `check --root .` validates the declaration but does not read or report that private-value census. Public-pack mode still requires the approved register and reports its measured burn family.

For a pack-only policy owned by TOOLS, the owner section can read:

```toml
[owners.TOOLS]
activation = "public-pack"
surface = "*VCHAR"
values = "local/linter/public-pack-burn.toml"
exclude = '%s"local" [ "/" *VCHAR ]'
```

Keep that approved document untracked under the excluded `local/` tree. Add `/local/` to Git's ignore rules because the build refuses visible untracked paths, and declare a corpus-shape ignore row such as `{ name = "private-register", pattern = '%s"local" [ "/" *VCHAR ]' }` when the universe is `tracked-exclusive`. Ordinary worker and review clones then need no private inventory. The build excludes `local/`, and verification reads its supplied register from outside staging. Public-pack mode uses that external input only when the declared local document is absent; a shipped values document outside `local/` selects `source_kind: repository` and cannot satisfy the verifier's external binding. An empty or invented register is not a substitute for the approved inventory.

The ownership declaration must also account for the generated `docs/public-pack-provenance.toml` member. A narrow documentation partition can explicitly include that path alongside its existing public guide without admitting every document. A publication manifest that enumerates source files must also classify the generated member: an exact include row with `reserved = true` admits it in the pack without requiring it in the source checkout. The tools manifest uses this declaration, and its documentation partition already owns the path. The real-linter fixture checks both the owned member and its omission: the same source passes a plain check without private values, but only the pack with declared provenance ownership verifies.

This follows the gate's root/probe distinction: the root check has no burn input; the probe checks archived bytes without `local/`, with an external register. Verification consumes the `burn` evidence from that superloop-pack `check` result. It retains the stronger requirement that the supplied register was actually read and has zero private occurrences; it does not replace that evidence with a separate burn invocation or accept a clean but unmeasured census. Deploy a linter that understands the selector before activating it in a repository's shared policy documents.

## Exit statuses · `sec:publicpack:exit-statuses`

|Status|Meaning|
|-----:|-------|
|0|Success, help, or version.|
|1|Internal or report-publication failure.|
|2|Invalid command arguments.|
|3|Archive build, cut, replay or release refusal.|
|4|Staging refusal.|
|5|Archive-member or extraction refusal.|
|6|Manifest refusal.|
|7|Burn-register refusal.|
|8|Inert-index refusal.|
|9|Linter launch or JSON-report refusal.|
|10|Linter acceptance-verdict refusal.|

Panics are caught behind a silent panic hook. Neither payloads nor Rust's default panic text are published.

## Library surface · `sec:publicpack:library-surface`

`build` and `verify` accept explicit request values and return successful evidence or typed, path-free refusals. `write_build_report` and `write_verify_report` publish those results under the binary's output contract.

## Test register · `sec:publicpack:test-register`

The package tests create fictional Git repositories in disk-backed temporary directories. They cover object-database exclusions and provenance round trips, dirty checkout and moved-tag refusals, a green stub-linter verification, forbidden archive members, register mismatch, non-empty staging, owed burn debt, false superloop-pack reports, and agent-text help and usage paths. End-to-end fixtures build packs in-process and verify them with the executable named by `PUBLIC_PACK_TEST_LINTER`, which a route running these tests must set to the absolute path of its registered linter. They cover a clean bound external family, refusal of an unread register, family-named growth refusals, registered debt, refusal of kept private values, and pack-only activation with an ignored untracked register and narrow provenance ownership. An absent variable fails by name; the tests never search `PATH` or silently skip the real-linter fixtures.

A short in-process citation timeout checks the refusal, both retained streams and group reaping. Run the full 120-second binary replay on demand with `cargo test --locked -p superloop-pack --test replay cut_route_refuses_a_hung_linter -- --ignored --exact`; ordinary tests keep the pinned production value and the short refusal proof.

The binary dispatcher exposes `build`, `stage-verify`, `cut`, `replay`, and `release`. `stage-verify` explicitly extracts into the supplied staging directory and initializes its verification checkout before invoking the declared linter. There is no `verify` command or old executable alias. The source archive contains the supported `superloop-cli-common` and `superloop-execwrap` libraries under those package names.

## Publication follow-ups · `sec:publicpack:publication-follow-ups`

**Entry (Plan from tagged blobs)** · `entry:publicpack:blob-sourced-planning`

**PARTIAL.** Citation planning and the owner snapshot rewrite now read the selected commit's blobs. Preserving the owner file's leading comment remains open; the existing snapshot serialization is unchanged.

**Entry (Declare the unpublished register in the manifest)** · `entry:publicpack:manifest-register-declaration`

**MET.** The public manifest declares `public.unpublished`; it controls generation and the destination, and the owner snapshot follows it. Excluded-definition citations refuse without the declaration. The existing audit of register fields and its declared match kinds remain unchanged.

The repository cut acceptance runs as Meson's `slow` test `cut-tree-acceptance`, using the built pack and candidate linter. Its shared 1,800-second budget covers the cut, linter check, public Cargo build, single README mints and a Git archive configured with an explicit source commit. The required `--work-root` is a fixed directory beneath the Meson build root: repeated runs reset and clean the fixture repositories while retaining the public Cargo target and both Meson build directories. Cut and recut identities are compared anew on every run. Cargo tests retain the small publication fixtures and refusal checks.

**Protocol (Configure the changed cut tree)** · `proto:publicpack:configure-changed-cut-tree`

The public cut runs ordinary `meson setup build`: it configures a new build directory and leaves an already configured directory intact. The extracted archive retains `--reconfigure` on warm runs because extraction replaces its sources and the explicit source-commit option changes, so every round still configures the current cut's tree, while the public tree's own configuration is checked when its build directory is new. Both setup commands report their measured wall time in the acceptance log. The public Cargo target and both Meson build directories survive repeated acceptance rounds.

Replay archive and audit-input digests are subject to (`[TOOLS-rule:digests:full-digest-justification]`). A trusted replay record binds returned archive bytes and the independently supplied audit input against a supplier substituting either; a record controlled by that supplier is not an independent reference. Full-length fields remain the replay reader contract.

**Problem (public-pack verify refuses burn evidence over a tree its own linter reports clean)** · `prob:pack:pack-verify-burn-evidence-rule`

**CLOSED (2026-11-12).** The `burn_evidence` refusal over a tree the linter reads clean and the missing staged index were fixed earlier, and the remainder was two declarations of the generic repository: ownership of the generated ``docs/public-pack-provenance.toml`` in its root documentation partition, and its classification in its exact-file publication manifest. The generic commit `fix(pack): declare generated publication members` makes both, with a reserved exact row, and declares the generic unpublished-label register through `public.unpublished`; it landed on the generic repository's development branch on 2026-11-12 over the v0.1.4 release, clean under the deployed 0.4.2 linter, whose public-set readers accept that field, and its gate passed once the node's own tool copies had been rebuilt at the deploy tag. Without the declarations a built generic pack's linter check reported the provenance member as unaccounted and unclassified, and `linter_verdict` refused with `linter_status`; with them, when this closure was prepared on 2026-11-06 with pack and linter binaries built from that route, the staged check was clean and all eight verification checks passed against the supplied 41-entry external register with zero occurrences.
