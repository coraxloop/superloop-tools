# superloop-tools · `guide:publictools:superloop-tools`

Have a fault, an idea or a fix? [Start here](https://github.com/coraxloop/superloop-tools/blob/main/CONTRIBUTING.md). The [linter](https://github.com/coraxloop/superloop-lint) is a separate project.

superloop-tools helps a team divide work, check the results and track what happened. A loop assigns tasks and reviews the results. Each worker gets a separate workspace called a lane. A door checks a request before a command runs. The tools also manage sign-ins and check changes before they are joined.

**Axiom (Reasonable checks)** · `ax:publictools:reasonable-checks`

For every finite selection of tests or checks of a tool in its operating environment, there is always another test or check that could be added; what is required is a reasonable selection justified by the tool's purpose, the consequences of failure and the cost of checking, not exhaustion of all possible checks.

This axiom concerns the selection of checks, not permission to disregard a required property or a known failure. A design states what its checks establish, what they leave undetected and why that strength and cost are reasonable for the use; the possibility of another check is neither a demand to add it nor a justification for checking nothing.

**Principle (Well made and good to use)** · `prin:publictools:well-made-and-good-to-use`

These tools are well made and ergonomic in the practical sense: they are designed for the comfort and efficiency of whoever calls and operates them, when an operation goes wrong as much as when it goes right. A friction met in their use is therefore read as one of two things: a manufacturing defect, ground down where it is; or, more often, the symptom of an engineering or design question that was settled without its user's comfort and efficiency in mind, and then the repair goes to that question and to wherever else it was left unasked, not only to the place where the friction surfaced. A loop and its workers act through these tools all day, so an awkward tool is paid for at every use, and a user who cannot see, stop or recover an operation works around it.

**Principle (A change is judged by what it improves)** · `prin:publictools:changes-are-judged-by-what-they-improve`

A change is worth making when it makes the tools better, whichever system first showed the need. Running them on systems other than Linux is not a goal of ours, and we do not rule it out. Our checks run on Linux, so we claim nothing about other systems. Anyone may take the source and adapt it.

**Principle (A place is looked up, not assumed)** · `prin:publictools:places-are-looked-up`

A tool does not assume where a file or program is, not even where Linux usually keeps it. It asks whatever decides the place: a registry, a setting, an installation map or a stated rule. If nothing decides it, the tool says so and stops. A guessed place can be right on this machine and wrong on the next.

**Practical test.** Change the location in the setting or map that decides it and see whether the caller follows the change or refuses (it uses the contract) or silently keeps using the old location (it guessed). A rule that pins a system program to a path or names `/proc` itself as the interface is also a contract.

**Principle (Time is independent of what grows through use)** · `prin:publictools:time-independent-of-what-grows-through-use`

An operation's time does not depend on a thing that grows through use, such as the number of sent messages, except that non-constant time actions are expected when they are reasonable and standard within the domain of the problem. Linear over small sets that administration changes is fine, as over the number of mailboxes or of superloops.

**Principle (Ceilings have a stated purpose)** · `prin:publictools:ceilings-have-a-stated-purpose`

A ceiling has a stated purpose: the resource, operation or property it protects. Its size and consequence of exhaustion are justified against that purpose. A fixed allowance on accumulated use, without such a reason, is arbitrary; a bound on a named input or on live work is judged by what it protects.

**Principle (Accidental corruption is not used silently)** · `prin:publictools:no-silent-accidental-corruption`

Tools check retained state for accidental alteration before relying on it, within a stated and justified detection strength under (`ax:publictools:reasonable-checks`), and refuse the dependent operation with a named diagnostic when that check fails rather than silently using the altered state.

A well-formed alteration can change an answer while passing schema validation. Each design states which retained state it relies on, what its check covers, where verification precedes use, its detection strength and cost, and how failure reaches the caller. Detection includes alterations that preserve the state's syntax and domain shape; schema validation alone is not that check. A logged check failure followed by use of its candidate is still silent use for the caller relying on the answer.

Accidental-corruption detection does not by itself authenticate content against an actor who can replace both content and check, detect replay of an older valid state or absence of state, or guarantee detection beyond the check's stated strength. Existing authentication, freshness and required-state obligations retain their force. Existing tools and their statements are answerable to this principle, which does not by itself establish that they comply.

Slice workers start with the contributing guide (`guide:contributing:superloop-tools`) and read the plan (`reg:toolsbacklog:priorities`) with the backlog (`plan:toolsbacklog:superloop-tools-backlog`). Contributors changing the linter or its adopted Markdown writer follow the linter path ownership decision (`dec:contributing:linter-path-ownership`).

The design of an operation that can outlive a few seconds says how its caller watches it, stops it, bounds it and recovers after an interruption.

## Build · `sec:publictools:build`

Start in the workspace root. Cargo 1.100 and later skip registry versions younger than seven days here. This gives people time to spot faults before macros and build scripts run on your machine. Git repositories and the compiler follow their own release schedules. An older Cargo can silently ignore the delay. Make and check the lock with current Cargo first, then copy it to the same source tree and use the last command with your older toolchain. If a dependency requires a newer rustc, upgrade Rust or make a compatible lock with ``CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback cargo generate-lockfile`` on the current toolchain and check it before copying it.

For a personal build we recommend verifying the tag signature and checking dependencies before compilation. Remove any previous lock because Cargo keeps versions it has already selected.

```sh
cargo --version  # Use 1.100 or later to select versions.
rm -f Cargo.lock
cargo generate-lockfile
cargo deny --locked --workspace check advisories sources  # Recommended for personal use.
cargo build --locked
```

If you release or install for others, verify the release signature and use Cargo 1.100 or later with cargo-deny. Stop at the first failure. Keep the checked lock through compilation, tests and installation.

```sh
set -eu
python3 packages/build-sync/workspace.py resolve .
sha256sum Cargo.lock > "$RECORD/lock.sha256"
# Set this to the executable from the verified superloop-lint v0.46.0 release.
export SUPERLOOP_LINTER_BINARY="${SUPERLOOP_LINTER_BINARY:?set the checker path before setup}"
meson setup "$BUILDDIR" .
sha256sum -c "$RECORD/lock.sha256"
ninja -C "$BUILDDIR"
meson test -C "$BUILDDIR" --suite release --print-errorlogs
sha256sum -c "$RECORD/lock.sha256"
meson install -C "$BUILDDIR" --no-rebuild
```

Use a new build directory for `BUILDDIR` and an empty directory outside the checkout for `RECORD`. Save the lock, audit report and workspace build record there. Start a fresh build by repeating the sequence.

The workspace builds executable programs and shared libraries. ``meson.build`` names each program and where it is installed. The rehearsal-only `credential-fixture` and its build record are available in the build tree and are not installed by Meson. Meson builds and installs the public commands `superloop`, `superloop-mail`, `superloop-lane`, `superloop-runtime`, `superloop-pack`, `superloop-install`, `superloop-gate-submit`, `superloop-capture-admit`, `superloop-credential-custody`, `superloop-chat-export`, `superloop-claude-desktop`, `superloop-correspondence`, `superloop-node-status` and `superloop-steward` into the configured binary directory. The independently released `superloop-lint` is installed beside them.

Private helpers, including `build-sync`, `gateway-service`, `gateway-runner`, `worker-run`, `account`, `vendor-proxy`, the permission helpers, the lane door helpers and the `superloop-claude-hook` adapter, install below the configured libexec directory in `superloop`. Meson builds `superloop-run-report` for the workspace but does not install it; operations builds it from the signed tools tag and installs the remote runner with provenance on each compute node for `superloop-gate-submit`. Server-kit scripts and units have an explicit opt-in installation (`rule:buildcontracts:server-kits`); a build alone does not deploy or activate them. Package documentation describes each program's commands and configuration.

Consumers of `superloop-byte-match`, `superloop-source-identity`, `superloop-file-publication`, `superloop-machine-output`, `superloop-publication-selection`, `superloop-execwrap` or `superloop-test-support` use the [published shared repository](https://github.com/coraxloop/superloop-tools-shared) at a full Git revision; its README gives the contracts and verified support, while the [pack guide](https://github.com/coraxloop/superloop-tools/blob/main/packages/superloop-pack/README.md) gives a Cargo example in its Shared Git consumption section. No public tree published from these tools carries ``Cargo.lock``. The dependency census traces each external package back to the direct dependencies that use it. A version change alone passes that check.

Design records in ``docs/design/`` preserve reasoning and open choices. A record that states the approved design of a build in formal statements binds that build and its acceptance; the lasting contract is stated in ``docs/spec/`` when the build is accepted. The scope-floor record explains directory and expansion limits (`rec:scopefloor:directory-and-expansion`).

The node-mail design records best-effort local delivery, administration through one registration file, service-owned and sealed mailbox roots, the shared sending sequence with its persistence order and access evidence, and acceptance of its unit (`rec:publictools:node-mail-design`).

The host-worker launch design connects the session to the current durable driver through owner-read settings, separate host and image backend vectors, and a coordinated caller migration; it is not an implemented command (`rec:publictools:host-worker-launch`).

The shared-library publication record describes a generated source distribution and its acceptance; it is not an implemented distribution (`rec:publictools:shared-library-publication-design`).

The container CPU design proposes an estate-owned weighted slice, leaves out a toolbox that also hosts a desktop application, and records the creation and migration prerequisites (`rec:containercpu:desktop-yield`).

The lasting contracts live in ``docs/spec/``; the contributing guide describes the build and verification workflow (`sec:contributing:verification`).

The serial request-store record (`rec:requeststore:serial-design`) is the approved design of addressed records, indexes and serialized commits, and the independently buildable helper interface. Its redb design names atomic publication, indexed summaries, bounded read scopes, explicit maintenance and conversion; its engine evidence is a rerun of all nine probe cases whose manifests name one worker and one controller binary, and it is not an implemented service or evidence of measured whole-request speed. The concurrent concept (`proposal:requeststore:concurrent-custody`) remains a superseded proposal, not the implementation direction.

## Versioning · `sec:publictools:versioning`

This is version 0.38.2; before 1.0 backwards compatibility is explicitly excluded, every release may change any interface, file format or command, and compatibility code (a reader that accepts an older form, a shim, a deprecated alias) is a defect to be reported, not a courtesy.

Two exceptions remain: ``build-sync --ledger`` reads the program row of a generated file, and ``build-sync census --installations-only`` reads installation rows. Each goes in the first release after its last caller has moved.

Choose the release number by (`alg:contributing:release`).

## Public releases · `sec:publictools:public-releases`

A release publishes the checked tree of `development` and its commit history. The release commit joins the previous `main` and `development`, or has only the development parent at bootstrap. The publication manifest declares the included sources and explains exclusions. A cut requires an explicit publishing identity and both committed licence files. For the tools, the signed release tag is published on the public forge's `main` before installation (`rule:deployment:tag-before-install`). Operations and anyone else building that tag use the same public source; its lock handling is (`sec:publictools:build`).

**Invariant (Verified signed release)** · `inv:publictools:signed-release-is-verified`

Every signed release tag published from these tools' public repositories names a tree whose required verification passed.

**Requirement (Verified shared support)** · `req:publictools:shared-support-is-verified`

The shared distribution states support only for platforms and toolchains that its recorded verification exercised.

**Rule (Shared publication authority)** · `rule:publictools:shared-publication-authority`

The shared repository lives under the loop's forge account, which also publishes the tools; that account can technically push content. The loop may create the empty repository through its own sign-in because that publishes no content. The first content push, which establishes the repository's public identity, is a person's act: the person runs it, or the loop runs that one push on the person's explicit word. That first push atomically creates `main`, `development` and the release tag. Each later release follows the same verified release procedure as the tools: its tree is verified, its tag is signed, its branches only fast-forward, no published tag moves or is deleted, and the loop reads public refs and signatures back afterward. A separate person's word would add a wait without another check. The pack prepares objects and never pushes. The loop runs and watches each later push itself as a release step; no scheduled or triggered job pushes. This rule and the loop's conduct confine content pushes; the forge cannot protect the repository from its own account.

## Acknowledgements · `sec:publictools:acknowledgements`

We thank the Torrust developers for the tooling that these tools grew beside.

## Licensing · `sec:publictools:licensing`

The code in every first-party crate, including the linter, is licensed under the GNU General Public License version 3 or any later version (`GPL-3.0-or-later`); see `LICENSE-CODE`. The documents are licensed under CC0 1.0 Universal (`CC0-1.0`); see `LICENSE-DOCS`. Third-party notices in the tree keep their own terms.
