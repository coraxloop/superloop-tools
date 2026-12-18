# Build and installation contracts · `spec:buildcontracts:build-and-installation`

These contracts keep reusable source, executable identity and installation inputs independently checkable. The census compares declarations with measured build outputs and refuses disagreement.

**Invariant (Shared source projection)** · `inv:buildcontracts:shared-source-projection`

Each released tree of `superloop-tools-shared` is reproduced exactly from one recorded tools commit by the recorded projection definition, and each entry it publishes under `packages/` has the path, bytes and mode of that commit's entry.

The scoped cut, entry comparisons and repeated-tree checks establish this property for a candidate shared tree.

**Invariant (Shared dependency closure)** · `inv:buildcontracts:shared-dependency-closure`

Every local path that a manifest in a released shared tree declares, directly or through workspace inheritance, resolves to an entry of that same tree.

The cut validates declared paths before publication; the release battery builds and tests the generated workspace in isolation. Semantic admission remains with (`crit:buildcontracts:shared-library-eligibility`).

**Rule (Repository boundaries)** · `rule:buildcontracts:repository-boundaries`

The tools repository holds reusable implementations and their public contracts. The generic repository holds reusable policy and shapes. Each instance owns its values, deployment maps, operational instructions and history. Dependencies point from an instance to public tools and policy; public contracts never depend on private instance labels. Independent checkouts and pinned source identities make each layer reviewable without another repository's administrative files. The linter is a separate repository: tools consume its publication-profile library and select its checker by a reviewed full commit, with the resolved lock and checked binary identity bound to that selection. A lane preserves and tests the same source object before import. Publication and deployment retain their respective source identities rather than inferring equality from similar content.

**Criterion (Shared library eligibility)** · `crit:buildcontracts:shared-library-eligibility`

First identify and record the proposed mechanism boundary separately from its tools-specific bindings. State the operation that remains when the caller supplies names, paths, environment selection, identities and numeric policy. Formats, protocols and codecs can also be lifted when the library defines the mechanism's behavior for every admissible caller-supplied codec, including decoding failures. Identify a class of program outside the tools' domain that could plausibly want the operation; this supplies evidence of independent meaning, not a requirement for a named consumer or demonstrated demand. A binding is caller data when the library's contract defines behavior for every admissible value. A value whose effect on the operation only the tools define, or a callback that decides the proposed mechanism's central result without an independently specified library operation, supplies missing semantics instead. Supplying the tools' state machine as a callback while leaving no independently meaningful operation does not pass this stage. Record the lifted bindings and the admissible input or codec contract; renaming an item or making its tools policy configurable is not sufficient.

Apply the following conditions to the recorded mechanism boundary rather than its present packaging. That boundary is eligible for a separately published shared library when its observable contract has a meaning independent of the tools' domain, its behavioral choices are defined by that library's contract or identified external contracts rather than tools policy, its implementation and verification dependencies satisfy the same boundary, and its behavior can be specified and tested without tools state. Tools-specific bindings remain with the caller. A boundary with no independently meaningful operation, or one retaining a tools-defined identity, state transition, path, environment variable or protocol as necessary semantics, is ineligible. Every verdict names the boundary it judges; an ineligible verdict names the boundaries examined and the failed condition, not a claim that no other extraction can qualify. Eligibility of a mechanism does not admit its containing package or establish that its extraction is complete. Eligibility alone does not require publication.

To decide independent meaning, read the API, implementation, governing statements and callers for inputs, outputs, errors, side effects, constants, ambient reads and accepted formats, distinguishing the mechanism's choices from its caller's bindings. To decide contract authority, trace each observable choice to an external contract or the library's explicit general-purpose definition, using relevant history to distinguish that authority from tools policy. A tools policy may select, configure or call an operation, but it must not supply the operation's missing semantics. Policy owned by the generic orchestration repository or an estate convention counts as tools-side policy, not an identified external contract, when it supplies an item's semantics. An operation whose own documentation fully defines its semantics is judged by that definition even when a tools convention selects it. Test who may change that definition: the library's contract owner changes library semantics through its reviewed public contract and release, or an identified external authority changes the external contract; a tools-policy change alone cannot redefine the operation for the same admitted inputs. This authority test is a procedural guard against silent redefinition, not proof of independent meaning: condition 1 remains the substantive gate. A format defined here can become the library's independently specified format only when its operation has independent meaning as well as passing that authority test. Its origin alone neither admits nor excludes it.

To decide dependency closure, follow source, build, feature, target, runtime and fixture dependencies, including those needed for verification, and apply this criterion to every internal dependency of the proposed mechanism. Identify how the extraction removes dependencies on the tools' bindings. To decide whether the contract stands alone, read documentation and available tests for admitted and rejected inputs, representations, platform assumptions and failure effects, and establish that fixtures can exercise the contract without tools state. The item's own tests are owed at extraction; their absence alone does not make eligibility undetermined. A missing semantic choice is not inferred solely from current implementation behavior. Missing or contradictory evidence about the proposed boundary leaves eligibility undetermined.

This criterion judges contract independence, while (`rule:buildcontracts:tiers`) governs permitted source dependencies within this repository; a low tier does not itself establish eligibility. The adopted `pulldown-cmark-to-cmark` code can meet this criterion and still be published as a fork through its upstream's line rather than in the shared library (`dec:linter:adopted-markdown-writer-fork-route`). Admission to the shared library makes no compatibility or stability promise beyond (`sec:publictools:versioning`). Publication value and package shape are separate decisions for each candidate.

**Rule (Artifact synchronization)** · `rule:buildcontracts:artifact-sync`

Meson orders and stages Cargo outputs through build-sync. The helper selects executable artifacts from Cargo metadata or an explicitly supplied built artifact, validates the requested binary identity, and records package, version, release group, source repository and commit, toolchain, domain, digest and wall. Changed bytes are flushed to a sibling temporary file, set executable and atomically renamed. Equal bytes with a wrong executable mode are repaired without replacing bytes or modification time; equal valid outputs remain unchanged. A missing or changed identity record is published without pretending the binary was rebuilt. Stamp probes accept only empty regular files. Shared workspace compilation and artifact staging remain separate so staging cannot trigger an unaccounted build.

**Rule (Installation inputs)** · `rule:buildcontracts:installation`

The repository declaring an installation owns its map, source root, destination and ledger evidence. A map path does not redefine the source root. Instance maps may consume explicitly supplied public build outputs and generic shape roots. Inputs cannot escape their declared roots. Tools install public documents natively; included documents remain covered by the installation census. Exactly one owned installation-inputs row declares maps and document roots. Every selected document needs a matching declared copy or an admitted native public installation, and every measured destination needs a ledger identity. A document-only census retains these checks without claiming a Cargo graph verdict.

Staging runs the same installation declarations below an explicit destination prefix. Preflight materializes sources, digests, destinations, modes and provenance before mutation. Verification re-reads installed bytes, modes and identities. Two clean stages must agree, and an unchanged repeated install must preserve the promised metadata. Retirement requires a reviewed old/new destination inventory and the consumer acknowledgements required by the deploying instance.

**Rule (Build provenance)** · `rule:buildcontracts:build-provenance`

An executable's build record binds it to its reviewed source, toolchain and execution domain. Build and temporary directories, toolchain paths and source inputs are explicit. A compute artifact is not evidence that a host artifact was built in the authorized host environment. Deployment checks the actual artifact digest and domain and retains command status and wall with the source identity.

The full artifact digest binds the executable bytes to the independently retained build record against an artifact supplier who can replace delivered binaries but cannot rewrite the trusted record. Reviewed payload and Meson expression digests likewise bind measured source to the reviewed ledger against a contributor changing executable inputs without updating their reviewed declaration. Both uses require the protection statements of (`rule:digests:full-digest-justification`); a record returned under the same supplier's control needs independent review before it can be that reference.

**Rule (Server kit authority)** · `rule:buildcontracts:server-kits`

Protocol-coupled clients and server helpers share a release authority. A server kit installation names its prefix, program and unit destinations and staged evidence without implicitly activating services. State and timer intent survive replacement. Pending work is accounted for before a protocol switch, and a second installation proves idempotence. Live account, service and registration changes belong to the instance's authorized deployment procedure.

**Rule (Dependency tiers)** · `rule:buildcontracts:tiers`

Internal source dependencies point strictly downward: tier 0 is common command vocabulary and the development-only executable-fixture support in `superloop-test-support`, tier 1 is domain libraries, tier 2 is public tools, and tier 3 is private helpers. Tier 3 may depend only on tiers 0 and 1. The rule covers ordinary, development, build and target-specific dependencies. `superloop-test-support` has no internal source dependencies and may be consumed only through development dependencies. Process invocation is a separately declared protocol and does not authorize a source edge. Owners, consumers, external admissions, resolved closure, test tools, executable-bearing calls and installation destinations are checked against the ledger; no unnamed exception disables a census.

Tools-only workspace packages declare the shared `tracing` dependency, including binaries and internal test support, so adding an instrumentation point there requires no package dependency change. A package selected into the shared library declares `tracing` only when it emits events or spans. Executable entry points choose subscribers; libraries only emit observations.

**Table (Package destinations)** · `tab:buildcontracts:package-destinations`

|Present source|Destination and tier|
|--------------|--------------------|
|`build-sync`|Tier 3; release group `build-sync`.|
|`execute-command`|Tier 1; release group `execute-command`.|
|`lane-gateway`|Tier 3; release group `lane-gateway`.|
|`lane-lifecycle`|Tier 1; release group `lane-lifecycle`.|
|`loop-home`|Tier 1; release group `loop-home`.|
|`superloop-test-support`|Tier 0; release group `test-support`; development dependency only.|
|`permission-triage`|Tier 3; release group `requests`.|
|`request-core`|Tier 1; release group `request-core`.|
|`run-worker`|Tier 3; release group `run-worker`.|
|`session-core`|Tier 1; release group `session-core`.|
|`staff-provision`|Tier 3; release group `staff-provision`.|
|`superloop`|Tier 2; release group `superloop`.|
|`superloop-chat-export`|Tier 2; release group `superloop-chat-export`.|
|`superloop-claude-desktop`|Tier 2; release group `claude-desktop`.|
|`superloop-claude-hook`|Tier 3; release group `claude-hook`.|
|`superloop-antigravity-hook`|Tier 3; release group `antigravity-hook`.|
|`superloop-cli-common`|Tier 0; release group `superloop-cli-common`.|
|`superloop-byte-match`|Tier 0; release group `superloop-byte-match`.|
|`superloop-source-identity`|Tier 0; release group `superloop-source-identity`.|
|`superloop-file-publication`|Tier 0; release group `superloop-file-publication`.|
|`superloop-machine-output`|Tier 0; release group `superloop-machine-output`.|
|`superloop-publication-selection`|Tier 0; release group `superloop-publication-selection`.|
|`superloop-correspondence`|Tier 2; release group `correspondence`.|
|`superloop-execwrap`|Tier 1; release group `superloop-execwrap`.|
|`superloop-gate-submit`|Tier 2; release group `superloop-gate-submit`.|
|`superloop-capture-admit`|Tier 2; release group `superloop-capture-admit`.|
|`superloop-credential-custody`|Tier 2; release group `credential-custody`.|
|`superloop-install`|Tier 2; release group `superloop-install`.|
|`superloop-lane`|Tier 2; release group `lane`.|
|`superloop-node-status`|Tier 2; release group `node-status`.|
|`superloop-pack`|Tier 2; release group `superloop-pack`.|
|`superloop-run-report`|Tier 2; release group `superloop-run-report`.|
|`superloop-runtime`|Tier 2; release group `runtime`.|
|`superloop-steward`|Tier 2; release group `steward`.|

**Table (Session and request domains)** · `tab:buildcontracts:session-request-domains`

|Package|Tier and domain|Accountable owner|Consumers|
|-------|---------------|-----------------|---------|
|`session-core`|Internal tier 1: typed session observations, heartbeat and rulebook decisions, toggles and persistence.|ORCHESTRATORHOOK|The Claude and Antigravity adapters and loop session entry points.|
|`request-core`|Internal tier 1: common request transitions, single-use claims, identical-retry completion, review identities and atomic transactions.|PERMISSIONTRIAGE|The permission/request release group and lane door integration.|
|`execute-command`|Internal tier 1: command judgement, escalation and learning through bounded semantic persistence operations.|PERMISSIONTRIAGE|Door, permission hook, gateway and direct session adapters.|

**Rule (Capture admission installation)** · `rule:buildcontracts:capture-admission-installation`

Meson installs `superloop-capture-admit` in the binary directory and its provenance in the build-record directory. The tier-2 package takes the tier-1 `lane-lifecycle` dependency solely for the pure `parse_utc_instant` lease reader, sharing its validated UTC grammar instead of maintaining a second parser at the sudo boundary; the call performs no filesystem or process operations. Node provisioning installs those artifacts root-owned and grants the reading account a sudoers route naming only this binary running as the non-root store account; account creation, group membership and the initial 0750 store root belong to provisioning.

**Problem (Confined capture admission and pruning)** · `prob:servers:capture-admit-admits-and-prunes-sealed-generations`

`superloop-capture-admit` supplies the store account’s admission and prune boundary: copied bytes are verified against the strict manifest, a NAME is bound to its complete manifest digest, and current, kept and live-leased generations survive pruning. Its package guide states the admitted formats and refusal contract; node provisioning owns the confinement that makes a sealed generation immutable to its readers.

**Problem (Capture admission write order and output mode)** · `prob:servers:capture-admit-orders-its-writes-and-declares-its-output-mode`

Capture admission leaves receipt-less generations unsealed without blocking operations on sealed identities, reserves their names against overwrite, and publishes keep before the current selector. Its agent-text contract names its report stream, terminal fields and refusal classes. Its package guide names the pure UTC-parser dependency and the fixtures for interrupted publication and special-entry refusals.
