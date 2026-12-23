# Command and output contracts · `spec:outputspec:command-and-output-contracts`

This part fixes the command boundary assigned to it by the accepted specification programme (`[ORCHESTRATION-dec:decisions:spec-concept-accepted]`) and its declared part scope (`[ORCHESTRATION-part:spec:output]`). It elevates the ratified output contract into normative prose; implementations are evidence about conformance, not a source of authority when they contradict that contract. Every label minted here has area `output`.

## Scope · `sec:output:scope`

This division governs bytes and process statuses observable at a first-party command boundary. It does not govern the internal representation of a result, the lane lifecycle that produced it, or the policy decision a consumer makes from it. Stream assignments, framing, exit meanings, and terminal report lines are external compatibility surfaces and therefore remain stable under the architecture rule that owns such stability (`[ORCHESTRATION-rule:architecture:external-contract-stability]`). A deployed program that differs is nonconforming; its behavior does not silently amend this part.

Runtime values are evidence, not standing specification data. In particular, this part fixes that a budget occupies a report field and fixes that field's bytes and position, but it fixes no current budget value, following the accepted mutable-facts ruling (`[ORCHESTRATION-rule:architecture:dynamic-facts-stay-in-registries]`).

**Definition (Output mode)** · `def:output:output-mode`

An output mode is one sanctioned ownership contract assigning every tool-authored result byte, diagnostic byte, terminal publication, and process status at one executable boundary. The sanctioned modes are exactly `hook-json`, `agent-text`, `machine-json`, and `feeder-stream`. A mode includes its stream grammar and failure behavior; it is not a presentation preference or a serialization option.

Bytes merely relayed from another producer retain that producer's provenance. The relaying command nevertheless owns whether, where, and with what framing those bytes cross its own boundary. Stream ownership is evaluated separately at every process boundary, so a caller that explicitly merges a child's standard error into its own standard output does not retroactively change the child's declared report stream.

**Terminology (Report stream)** · `term:output:report-stream`

The report stream is the standard stream on which a mode or command publishes its terminal result. In `agent-text` it carries the final `RUN-REPORT` line; in `machine-json` it is standard output carrying the result object; in `feeder-stream` it is standard output carrying one frame and its payload. The hook harness owns the corresponding terminal protocol in `hook-json`, so that mode has no workspace report line. A command must name its report stream even when the successful terminal publication may be empty.

**Signature (Process result)** · `sig:output:process-result`

For one invocation, the observable process result is `(status, stdout-bytes, stderr-bytes, elapsed, publication-state)`. `status` is the numeric process status returned to the direct caller; the two byte members are ordered byte strings, not lines inferred by a reader; `elapsed` is wall time measured across the invocation; and `publication-state` is one of `not-started`, `started`, or `complete`. `started` means at least one result or payload byte was accepted by its stream, while `complete` means the mode's entire terminal form was accepted. Process termination does not turn a started publication into a complete one.

**Requirement (Reported places are checked at publication)** · `req:output:report-path-validity`

A report that names a place checks that place when it publishes the report. A path proved earlier may now name another object, so an earlier path check cannot warrant the place asserted by a terminal report.

**Requirement (State results after their exit line)** · `req:output:result-after-exit`

A result is stated only after its exit line has been read. Earlier output or apparent silence cannot prove that a command has finished or establish its result (`sig:output:process-result`).

**Requirement (Plan forms agree)** · `req:output:plan-forms-agree`

A plan published as both a structured document and an argument vector states one action: the forms agree for every input admitted by their grammar. Any input byte that would delimit the argument form is encoded without ambiguity or refused by the grammar before either form is published, because an executable consumer must receive the action the reader reviewed.

**Table (Sanctioned modes)** · `tab:output:sanctioned-modes`

The table assigns each mode to one native consumer and fixes the role of both standard streams. A consumer may relay a stream later, but the producing boundary remains governed by this row.

|Mode|Native consumer|Standard output|Standard error|Terminal result and status basis|
|----|---------------|---------------|--------------|--------------------------------|
|`hook-json`|Hook harness|Empty or harness-protocol JSON on allow; Antigravity carries its decision in JSON for both allow and block.|Harness block reason only where that harness protocol uses standard error.|Harness verdict; Claude allows at 0 and blocks at 2; Antigravity decisions return 0.|
|`agent-text`|Agents and orchestrator|Command-declared human evidence and, when selected, the terminal report.|Command-declared human evidence and, when selected, the terminal report.|Exactly one final `RUN-REPORT`; shared statuses plus declared exceptions.|
|`machine-json`|Structured automation and agents|At most one JSON result object followed by LF.|Newline-delimited JSON control and diagnostic records.|The JSON object is the report; shared statuses plus declared exceptions.|
|`feeder-stream`|Sonnet watcher and byte-stream consumers|Exactly one frame and its verbatim payload on success.|Classed diagnostic on usage or failure; never payload.|Frame completion; shared statuses.|

## Shared contract · `sec:output:shared-contract`

This division binds every mode before a mode-specific rule specializes it. It adopts the ratified declaration, exit, safety, and panic decisions (`rule:output:single-mode-declaration`), (`rule:output:default-exit-classes`), (`rule:output:diagnostic-redaction`), and (`rule:output:panic-suppression`).

**Rule (Single-mode declaration)** · `rule:output:single-mode-declaration`

Every first-party executable that is shipped or invoked as a workspace helper must declare exactly one sanctioned output mode in its owning command contract. Every subcommand and every terminal path of that executable remains inside that mode. An executable absent from the binary-mode map is not thereby unregulated: it is ineligible for shipment until its owner assigns one of the four modes and demonstrates conformance.

**Rule (No runtime mode switch)** · `rule:output:no-runtime-mode-switch`

No argument, environment variable, caller identity, pipe state, terminal detection result, or subcommand may select a different output mode. A mode may contain command-declared result variants, but none may transfer stream ownership or select a second grammar. Adding a format flag that changes human-readable output into JSON, or JSON into text, is forbidden.

**Rule (Terminal invariance)** · `rule:output:terminal-invariance`

Result and diagnostic formats are byte-identical whether a standard stream is a terminal, pipe, socket, or regular file. The `machine-json` terminal refusal is a status-bearing refusal before result publication, not a switch to a pretty or human-readable format. No other mode acquires terminal-only color, decoration, prompts, or alternate framing.

**Rule (Default exit classes)** · `rule:output:default-exit-classes`

The shared exit classes are fixed as follows:

|Class|Status|Meaning|
|-----|-----:|-------|
|success|0|The command completed successfully under its declared contract.|
|failure|1|Startup, execution, validation, relay, publication, or internal runtime failure.|
|usage|2|The caller supplied invalid arguments or invoked a contractually refused usage.|

No mode may reinterpret status 1. Claude `hook-json` alone gives status 2 the harness-owned meaning of block on an intentional block path; Antigravity carries its block verdict at status 0 in protojson. Machine terminal refusal and all ordinary argument errors retain the usage meaning.

**Requirement (Finding statuses carry their own finding)** · `req:output:finding-status-ownership`

A status reserved for a finding is returned only when that finding occurred and its report carries the finding. A child process's status is never passed through as that reserved status: the calling command maps a child failure to its own failure status and emits a diagnostic that names the child and the child's status, so one status cannot mean both a finding and a failed child.

**Rule (Declared specific exits)** · `rule:output:declared-specific-exits`

A status outside 0, 1, and 2 is valid only when the owning command fixes the number, stable name, meaning, result-publication state, and applicable terminal paths. A child status, library error, signal number, or provider status may not escape merely because it is available. This part declares only status 42 for `superloop-lane driver status` and status 3 for `superloop-lint` and `superloop-lane bound-roots`; every other number remains nonconforming until separately declared.

**Rule (Diagnostic redaction)** · `rule:output:diagnostic-redaction`

Before diagnostic text or a diagnostic field is published, the producer must classify its data. Secret values and fields whose safe representation cannot be established are omitted; permitted free-form text is centrally redacted; and the resulting diagnostic retains a stable failure class. Redaction applies equally in normal, debug, usage, failure, and panic paths. A debug flag may add safe diagnostic detail but may never relax classification.

Verbatim capture tool payload and explicitly relayed child evidence are producer data rather than the relaying helper's diagnostic text. Their contracts forbid the relay from inspecting or redacting them; the upstream producer remains responsible for what it produced.

**Rule (Argument and path omission)** · `rule:output:argument-and-path-omission`

An error or usage diagnostic must not reproduce raw process arguments, an offending value, a command line, or a caller-supplied path. It may name a stable argument role, parser error class, stream role, or failure class. Successful structured result fields may carry a path or reference only when their command contract declares that field. The mandatory `dir` and `ref` fields in the two legacy lane reports are declared report metadata, not free form error text, and remain present on every terminal report path.

**Rule (Panic suppression)** · `rule:output:panic-suppression`

Every entrypoint must replace its language runtime's default panic or uncaught exception presentation before fallible argument handling. No mode may emit a panic payload, traceback, raw source path, raw argument, or default panic text, including under debug. A panic maps to runtime failure 1 unless the declared orchestrator-hook fail-open path applies.

Where output is still possible, `hook-json` records a classed and redacted internal failure without corrupting the hook response; `agent-text` emits classed evidence followed by its failed terminal report; `machine-json` leaves standard output empty and emits one classed JSON diagnostic on standard error; and `feeder-stream` follows the pre-relay or mid-relay failure rule according to publication state. Failure to publish the diagnostic does not authorize a second panic presentation.

**Scenario (Publication after failure)** · `scenario:output:publication-after-failure`

If a failure occurs while publication-state is `not-started`, the command must leave the result stream empty and use only the mode's failure channel. If bytes have been accepted, they cannot be withdrawn, overwritten, or retrospectively reclassified as a complete result. The command preserves those bytes, emits no fabricated suffix or replacement object, diagnoses only on the permitted failure channel, and returns failure 1.

An `agent-text` command whose evidence is already accepted still attempts its one truthful failed terminal report because that report is part of the mode; it must not claim completion if the report itself cannot be published. A `machine-json` command never appends a second object to repair a partial first object. A capture tool never inserts diagnostic bytes into a frame or relayed payload.

## Hook JSON mode · `sec:output:hook-json-mode`

This division specializes the harness-owned mode ratified for hook callbacks (`spec:output:hook-json-streams`). The hook protocol, not workspace report syntax, determines the JSON response schema.

**Specification (Hook JSON streams)** · `spec:output:hook-json-streams`

The hook harness owns both standard streams. On an allow path, standard output is empty or contains only one response permitted by the event's hook JSON protocol, and standard error is empty. On an intentional Claude block, standard output is empty and standard error contains only the redacted reason in the harness-prescribed form. On an intentional Antigravity block, standard output contains exactly one camelCase protojson decision and LF while standard error is empty. `RUN-REPORT` tokens, machine-mode control records, capture tool headers, workspace diagnostics, and human evidence are forbidden on both streams.

Whether the harness JSON response ends in LF is part of the harness protocol, not a workspace newline convention. A hook must write the response as one complete publication and must not mix a partial response with a diagnostic.

**Rule (Hook JSON statuses)** · `rule:output:hook-json-statuses`

For Claude callbacks, status 0 means allow and status 2 means intentional block. For Antigravity callbacks, status 0 carries the verdict in the protojson `decision`: Stop `continue` and PreToolUse `deny` intentionally block; Stop `stop` and PreToolUse `allow` allow. A nonzero Antigravity status fails open under that harness protocol. Invalid CLI arguments still use the shared usage status 2. An operational failure that is not declared fail-open uses status 1 and is not an intentional block. The status and response must agree with the selected harness protocol.

**Scenario (Orchestrator-hook fail-open)** · `scenario:output:orchestrator-hook-fail-open`

If the orchestrator injection hook cannot complete an internal injection, it may deliberately fail open. It appends one structured, redacted `internal_error` record to its declared out-of-band hook log, emits no bytes on either standard stream, and returns allow status 0. A partial JSON injection response is discarded before publication; once response publication has started, the ordinary publication-after-failure rule applies instead.

This exception is limited to internal injection failure. It cannot convert an intentional guard block into allow, emit the log record on a harness-owned standard stream, or expose exception text, traceback, arguments, or paths.

## Agent text mode · `sec:output:agent-text-mode`

This division fixes the human-evidence mode and preserves the ratified legacy report contract (`spec:output:agent-text-streams`) and (`proto:output:run-report-line`).

**Specification (Agent text streams)** · `spec:output:agent-text-streams`

An `agent-text` command may emit human-readable evidence only on the streams its command row declares. Evidence may contain multiple lines and may include verbatim child evidence when the command declares that relay. After all evidence and diagnostics have been written and flushed, the command publishes exactly one terminal `RUN-REPORT` line on its report stream. Every terminal path, including usage, runtime failure, declared specific status, and panic, must end in that report unless the report stream itself cannot accept it.

**Invariant (Final report is final)** · `inv:output:final-report-is-final`

No tool-authored byte may follow the LF terminating the terminal report on either standard stream. Before writing the report, a wrapper must drain every child stream and finish every own diagnostic. The process then returns the same status recorded in the report. A caller's later relaying or annotation is a new process boundary and does not weaken this finality at the producer.

**Protocol (Run-report line)** · `proto:output:run-report-line`

A report is exactly one physical line. It begins with the seven ASCII bytes `RUN-REPORT`, then one ASCII space, then the command's ordered `key=value` fields separated by one ASCII space, and ends with one LF byte. It has no leading whitespace, repeated separator, trailing space, CR, quoting, escaping, or continuation line. Each placeholder in a declared form occupies one field and therefore contains no ASCII whitespace or line terminator. A command must refuse an input that cannot be represented without changing this grammar.

The ordered field list is part of the command contract. The decimal `exit` value is the process status returned to the direct caller. `wall` is elapsed wall time in the unit shown by its value. A `verdict` is drawn from the command's declared vocabulary and must agree with `exit`; automation branches on the status and fields, never on preceding evidence.

**Specification (Lane-driver report)** · `spec:output:codex-lane-report`

The terminal report for `superloop-lane driver start` with `--backend codex`, `--backend claude`, or host `--backend agy` is written to standard output after all lane evidence, with exactly one terminating LF, in whichever of these four base field orders the step selects:

```text
RUN-REPORT lane=<lane> exit=<code> wall=<seconds>s budget=<seconds>s verdict=<verdict> dir=<run-dir>
RUN-REPORT lane=<lane> exit=<code> wall=<seconds>s budget=<seconds>s verdict=<verdict> suspend_gap=<seconds>s dir=<run-dir>
RUN-REPORT lane=<lane> exit=1 wall=<seconds>s budget=<seconds>s verdict=CRASHED-HOST-EXIT pid=<pid> dir=<run-dir>
RUN-REPORT lane=<lane> exit=1 wall=<seconds>s budget=<seconds>s verdict=FAILED dir=<run-dir> cause=attempt-wall attempt_elapsed_seconds=<seconds> attempt_bound_seconds=<seconds>
```

A step that accepts a resume attempt after a measured suspend gap appends `suspend_resumes=N` immediately after `dir`, before any attempt-wall fields. `suspend_resumes=N` counts accepted resume attempts, from one through three, and is omitted when zero. Its run directory retains one line per accepted attempt in `suspend-resumes-STEP.txt`; each line begins `suspend_resumes=N suspend_gap=Gs awake=As`. The driver appends `outcome=VALUE` when it closes the attempt: `not-started:stopped:SIGNAL` when a recorded stop prevents the spawn, `started-stopped:SIGNAL` when the driver stops a started child, `child-status:exit-CODE` or `child-status:signal-NUMBER` for a child exit, `child-status:terminal-ok` or `child-status:terminal-error` for a terminal event, or `attempt-error` for a runtime error. `SIGNAL` is `SIGTERM` or `SIGINT`. A line without `outcome` records an accepted attempt whose ending the driver did not publish; it does not establish whether a child started or finished. A driver killed or crashed before closure, or a failed close write, can leave such a line; a failed close write fails the step. The attempt is recorded before its child starts, and its outcome is appended after that attempt ends. Recovery requires a child that exited with its own status rather than by a signal, a measured gap and no terminal result event for the step, a recorded thread identity, no explicit stop or helper attempt-wall end, and remaining awake budget; each attempt uses the saved brief and ordinary backend resume form without creating a new step.

`lane` is the declared lane or resume-step identity; `exit` is the lane process status; `wall` is the time the host was awake during the step and `budget` its effective reporting threshold, both nonnegative decimal seconds followed by literal `s`; `verdict` is `ok`, `OVER-BUDGET`, `FAILED`, `STALLED-KILLED`, `RUNAWAY-KILLED`, `RATE-LIMITED`, or `CRASHED-HOST-EXIT`; and `dir` is the declared run-directory token. `ok` and `OVER-BUDGET` require exit 0, and `FAILED` requires shared failure or usage status 1 or 2. Every remaining verdict requires runtime-failure status 1: the two kill verdicts, `RATE-LIMITED`, which reports that the provider refused the dispatch so no work was attempted, and `CRASHED-HOST-EXIT`, which reports a step whose driver died before publishing anything. A copy of the same line may be stored as lane state, but that internal storage does not alter the standard-output contract.

`CRASHED-HOST-EXIT` occurs only in that stored copy. No invocation returns it as its own verdict, because the step it describes had no driver left to publish one; the next step's driver writes it into the crashed step's stored report so the run directory records a settled outcome rather than an absent one. A reader of stored reports must therefore accept it, and accept it as a failed step, exactly as it accepts every other verdict in the vocabulary. The same obligation covers `SUSPEND-KILLED`, a retired verdict no conforming lane produces: stored reports written before a host sleep became a measurement still carry it, and a reader that refused them would report a broken producer over a settled record.

The second and third forms each carry one additional field after `verdict` and before `dir`, and the two conditions are disjoint, so a report never carries both. `suspend_gap` is the seconds the host spent suspended during the step, present exactly when that measurement is nonzero and on whichever verdict the step earned, because a host sleep is a fact about the host rather than an outcome of the step: it neither stops a child nor consumes its budget, and `wall` plus `suspend_gap` is the elapsed time an observer outside the host saw pass. `pid` is the decimal identifier of the dead driver whose lock the reporting step cleared; writing that report removes the lock file the identifier was read from, so the field is the only surviving record of which holder died.

Optional fields after `dir` follow emission order: `suspend_resumes=N`; `capacity_attempts=N` and `capacity_waits=<seconds-list>`; Agy `denied_actions=N`; one `cause=VALUE` with any cause-specific fields; `backend_program=<token> settings=<token> settings_sha256=<hex>`; bounded `session_load=<state>` evidence fields; then `refusal=<token>`. `settings_sha256` is SHA-256 over the compact JSON serialization of the whole settings evidence object: the settings path, driver vector, backend map, and, for host runs only, the host settings path. Readers compare this digest, which also changes when the host backend map changes. The attempt-wall fields describe a `FAILED` boxed step stopped at its attempt wall: elapsed whole seconds and the bound crossed, which is four times the active round's budget or the protected plan's explicit wall. A host `--backend agy` workspace-write step selects `--mode auto --sandbox --disable-slash-commands`; when its `init` frame is absent or has a missing, non-string, or different `permission_mode`, its stream policy refuses as `agy-unexpected-permission-mode`. A `FAILED` host `--backend agy` step emits `refusal=<token>` when a classed pre-spawn, pure-custody, or stream-policy check refuses it: `agy-auth-absent`, `agy-charter-source`, `agy-home-unsafe`, `agy-gemini-unsafe`, `agy-charter-link`, `agy-pure-custody-incomplete`, `agy-auth-preflight-spawn`, `agy-unexpected-permission-mode`, `agy-pure-unmeasured-version`, `agy-pure-undenied-action`, `agy-denied-action-empty-result`, `agy-step-policy-missing`, or `agy-input-too-large`. On pure and non-pure steps, a terminal `SUCCESS` with nonempty `denied_actions` and no non-whitespace last message refuses as `agy-denied-action-empty-result`, keeps the denied action names in stderr evidence, and publishes no last message. A successful turn with a settled message retains a stderr notice naming any denied actions. For `agy-step-policy-missing`, the report keeps the classed token while `stderr.txt` records the dead holder pid and missing-record cause; a repeated resume proceeds as a new step with its own policy. A step whose child exits zero when its step transcript region ends in a terminal error event reports `exit=1` and `verdict=RATE-LIMITED` when that region satisfies the backend rate-limit rejection rule, or `verdict=FAILED` otherwise; the natural child exit adds no attempt-wall fields. `--backend codex` never emits `refusal=`. A reader branching on `exit` and `verdict` sees the same failure, and a reader locating `dir` splits on fields rather than taking the rest of the line.

The single cause is chosen in this precedence: `attempt-wall` (with `attempt_elapsed_seconds` and `attempt_bound_seconds`), `rate-limit`, `model-at-capacity`, `driver-signal-SIGTERM` or `driver-signal-SIGINT` or `driver-signal-unknown` or `driver-error`, `parent-loss`, `child-signal-N`, then `client-ended-without-turn-result`. A capacity refusal remains an observation when a retry ends with a driver error or forwarded stop; the driver cause then wins. `driver-error` appears only when a driver error ends a step after a capacity rejection was seen; it does not interpret the diagnostic. A classed refusal retains its `refusal=` token without a conflicting driver cause. A forwarded stop is named by `driver-signal-SIGTERM` or `driver-signal-SIGINT` when that signal is observed. The last form appears only after a nonzero natural exit without a terminal turn result and carries `client_status=signal-N` when the runtime exposes a signal, otherwise `client_status=runtime-exit-N`. Runtime exit codes 129 through 192 may add `signal_consistent_with=N`; they do not prove a signal. Other runtime exits add `client_cause=see-stderr` when a stderr tail is published, otherwise `client_cause=unknown-to-driver`. Agy `denied_actions=N` counts the terminal result denied-action array on pure and non-pure steps as an observation beside the verdict, including zero; it does not change the verdict. The cause appears once after capacity and denied-action observations and before settings evidence. An absent cause leaves the report without `cause=`.

Before an ordinary host Agy child starts, its registered home receives `.gemini/AGENTS.md` as a managed link to the instance publication; pure mode excludes this preparation. `agy-charter-source` means the publication is missing or unreadable; `agy-home-unsafe` means the held home has an unexpected owner or writable mode; `agy-gemini-unsafe` means the `.gemini` directory is an alias or has an unsafe owner or mode; `agy-charter-link` means the managed leaf is an unexpected object or cannot be replaced. Each is a classed pre-spawn refusal in `run-report.txt`.

Before an ordinary host Claude child starts, its registered home must already hold `CLAUDE.md` as a managed link to a nonempty instance publication; only `prepare-signin-home --backend claude` creates a missing link, and pure mode excludes this preflight. A regular `CLAUDE.md` refuses launch even when its bytes match the publication. `claude-charter-source` identifies an unavailable publication, `claude-charter-link` an unexpected or unsafe charter leaf, `claude-home-path` an unsafe path, `claude-home-owner-mode` an unsafe owner or mode, and `claude-home-locked` a contended home lock. Each is a classed pre-spawn `refusal=` token in `run-report.txt`.

The 2026-12-21T09:24Z and 09:26Z Agy 1.6.1 `workspace-write` file-tool probes reported DONE with `denied_actions=[write_file]` and changed no target through the charter link, outside the working root, or inside it. File tools write nowhere under that permission default, although commands meet their grant. This measured deviation does not meet the generic clause for file-tool writes within the working root; under (`[ORCHESTRATION-def:lanes:sandbox-modes]`) from orchestration 0.9.1, admission applies only after evidence covers every declared writable root. Working-root evidence is recorded; driver-supplied scratch-root evidence remains owed in the backlog. A `write_file` allow rule requires a new measurement.

The driver modes named in this report use the grants in (`[ORCHESTRATION-def:lanes:sandbox-modes]`), with mapping evidence required by (`[ORCHESTRATION-req:lanes:sandbox-mode-mapping-evidence]`). The output-mode table above governs report streams, not sandbox grants. The backend driver guides carry the arguments, settings dependencies, dated observations and unmeasured boundaries for Codex, Claude and Agy; a report field alone does not establish a grant.

For host Agy pure steps, `agy-pure-undenied-action` also covers an `init` frame whose `agent` is missing or differs from `superloop-pure`, completed tools outside the measured read-only allowlist without a matching denial, and a pure working directory that is nonempty or inaccessible after the step; this stream and directory check is defense in depth alongside the measured headless permission mode.

**Requirement (Charter observation never refuses launch)** · `req:output:charter-observation-never-refuses-launch`

A step's charter observation records what it observed, or the kind of failure that prevented observation, and never refuses the launch it describes. It does not wait for a writer on a non-regular object and reads a regular file to a fixed 1 MiB cap; a stalled mount beneath the path is outside that bound. Refusing a launch for an absent or unusable charter belongs to the home preparation that delivers it. The observation is evidence about a launch; letting evidence failure stop that launch would turn evidence failure into an outage.

For a Codex home, the observation includes `override_path` and `override_present` for `AGENTS.override.md`. A metadata error other than absence records `override_present: null` and `override_error_kind`; the observation continues without refusing launch.

Its `sha256_prefix` member holds the first 16 hex digits of the charter’s SHA-256; together with the byte length, it is a visual handle for the bytes observed from the opened descriptor. The handle binds nothing and does not prove which bytes the vendor loaded. Sixteen hex digits make comparison with the first 16 hex digits of the installation record’s charter hash practical while keeping this observation compact; accidental prefix collisions remain possible.

**Specification (Lane-verify report)** · `spec:output:lane-verify-report`

The `superloop-gate-submit` terminal report is written to standard output after the relayed server evidence, in exactly this field order and with exactly one terminating LF:

```text
RUN-REPORT lane=verify-<name> exit=<code> wall=<seconds>s verdict=<verdict> ref=refs/lanes/verify-<name>
```

The same `name` token occurs in `lane` and `ref`; `exit` is the verifier process status; `wall` is nonnegative decimal seconds followed by literal `s`; and `verdict` is `ok` exactly when `exit` is 0 and `FAILED` when `exit` is 1 or 2. No other exit is declared. The server wrapper's stderr report may appear earlier as relayed evidence after the verifier explicitly merges child streams. At the server wrapper boundary that report remains a standard-error report.

**Specification (Server-wrapper report)** · `spec:output:server-wrapper-report`

The server run wrapper drains the child's output and writes its terminal report to standard error, in exactly this field order and with exactly one terminating LF:

```text
RUN-REPORT exit=<code> wall=<duration> rootfs_tmp_left=<size> workspace_left=<size>
```

`exit` is the status the wrapper returns for the run, `wall` is one whitespace-free duration token, and the two space fields are the measured whitespace-free availability tokens for root temporary storage and workspace storage. `exit` is one of the shared statuses unless a separate owner-ratified contract declares another. All four fields are mandatory. The `exit` field itself carries the verdict; a `verdict` field must not be inserted. The report is the wrapper's last authored line even when child evidence was relayed on either stream.

**Rule (Lane-watch stalled status)** · `rule:output:lane-watch-stalled-status`

`superloop-lane driver status` reserves status 42 with the sole meaning `stalled`: the watched lane has no completion report and its event evidence is absent or older than the declared stall threshold. The age compared with that threshold is awake time wherever the step's own monitor publishes it — the run directory's `.monitor` record, whose published quiet counts an awaited gateway run as progress, read only while the driver named by the lock is alive and the reader's own boot clock is readable and not behind the record's — and the modification-time-derived age in every other case, because a host suspend freezes a producer without stalling it while a file timestamp cannot tell the two apart. A `superloop-lane driver status` diagnostic may compare the modification-time-derived age first and consult the record only once that age reaches the threshold, since the awake age never exceeds it. Producer-tree liveness evidence from an established TCP connection or I/O movement contradicts an age-only stall and keeps the observation at status 0 with verdict `running`. Status 0 otherwise means the observation completed without that stalled verdict, including an alive or completed observation; statuses 1 and 2 retain runtime-failure and usage meanings. Status 42 does not redefine failure 1 and may not be used by another helper without its own declaration.

As an `agent-text` command, `superloop-lane driver status` declares standard output as its evidence and report stream. Before shipment, its owning command contract must declare one terminal report order containing at least `exit`, `wall`, and `verdict`, and must bind its stalled verdict to exit 42. A completed lane's stored report may be quoted as evidence, but cannot replace the diagnostic's own terminal report or its process status.

**Requirement (Agent-text status agreement)** · `req:output:agent-text-status-agreement`

On every terminal path, the report's decimal `exit` value must equal the status observed by the direct caller. `ok` may accompany only status 0; `FAILED` may accompany only 1 or 2; kill verdicts require 1; the `superloop-lane driver status` stalled verdict requires 42; and `OVER-BUDGET` is a successful process outcome carrying an independent timing finding and therefore requires 0. The server wrapper has no separate verdict field, so its `exit` field is the complete status assertion.

A wrapper must not report a child's status as its own unless its command contract declares that exact propagation. In particular, relaying another command's report as evidence never satisfies the wrapper's obligation to report its own status.

## Structured modes · `sec:output:structured-modes`

This division fixes the `superloop-lane driver follow` capture tool's schema-two envelope and the single-object machine protocol ratified for structured consumers (`spec:output:machine-json-streams`). The owner-ratified entry-47 migration retires `feeder-stream`: its `DELTA`, `FINISHED`, and `LAST-MESSAGE` frames have no remaining mapped producer.

**Specification (Capture documents)** · `spec:output:feeder-streams`

Every completed `superloop-lane driver follow` invocation writes exactly one compact JSON document followed by one LF to standard output. The document is an object with integer `schema` equal to 2 and a nonempty ordered `records` array. Every successful document starts with a state record sampled immediately before publication; a bounded wait makes a live round yield that record even without a delta or completion. It writes no `RUN-REPORT` and no human diagnostic to standard output. Success exits 0. Usage exits 2 and runtime or relay failure exits 1; these codes are unchanged by the machine-output extraction. A caller timeout is not a monitor status.

Unlike the generic machine-result failure rule below, the entry-47 specialization requires driver-follow usage and runtime failures to publish their one-record failure envelope on standard output. superloop-machine-output `ControlPlaneRecord` JSON is additionally written as one LF-terminated record on standard error; argv failures use `EarlyExit`, statuses use `ExitClass`, runtime diagnostic text is subject to the ADR-010 redaction policy, and the shared JSON panic hook suppresses default runtime text.

**Protocol (Lane-feed envelope)** · `proto:output:delta-frame`

The envelope and successful record forms are:

```json
{"schema":2,"records":[{"kind":"state","at":"2026-09-26T00:00:00Z","step":null,"started_at":null,"wall_seconds":null,"driver":null,"events":null,"monitor":null,"report":false,"last_message":false,"offset":0}]}
{"schema":2,"records":[{"kind":"state","at":"2026-09-26T00:00:00Z","step":null,"started_at":null,"wall_seconds":null,"driver":null,"events":{"bytes":16,"age_seconds":0},"monitor":null,"report":false,"last_message":false,"offset":0},{"kind":"delta","bytes":16,"truncated":false,"events":[{"event":"one"}]}]}
{"schema":2,"records":[{"kind":"state","at":"2026-09-26T00:00:00Z","step":null,"started_at":null,"wall_seconds":null,"driver":null,"events":null,"monitor":null,"report":true,"last_message":false,"offset":0},{"kind":"finished","report":"RUN-REPORT exit=0\n","last_message":null}]}
{"schema":2,"records":[{"kind":"state","at":"2026-09-26T00:00:00Z","step":null,"started_at":null,"wall_seconds":null,"driver":null,"events":{"bytes":16,"age_seconds":0},"monitor":null,"report":true,"last_message":true,"offset":0},{"kind":"delta","bytes":16,"truncated":false,"events":[{"event":"one"}]},{"kind":"finished","report":"RUN-REPORT exit=0\n","last_message":"final answer"}]}
```

The state record has keys in the displayed order: `kind`, `at`, `step`, `started_at`, `wall_seconds`, `driver`, `events`, `monitor`, `report`, `last_message`, and `offset`. `at` is the UTC sample instant to the second with `Z`; `step` and `started_at` are trimmed marker text or null when absent; `wall_seconds` is null unless `started_at` parses as an RFC 3339 UTC instant. `driver` is null for a missing or malformed lock, otherwise it holds the selected `.codex-lane.lock`, `.claude-lane.lock`, or `.agy-lane.lock` name, driver pid, optional child pid, and `alive` according to either process's `/proc` presence; a live lock wins over a stale one, with ties broken by newer mtime and then lock name. `events` is null for a missing source, otherwise it holds its byte size and mtime age in seconds, with null for an unreadable mtime and zero for a future mtime. `monitor` is null for a missing or malformed `.monitor`, otherwise it holds numeric `quiet`, `wall`, `event_size`, `boot`, `awake`, and optional `awaiting`. With no backend lock and a run report present, a validated completed-step snapshot of the current step supplies `driver` as the step's historical identity with `alive` false and `monitor` from its retained monitor text, which stays null when that text is invalid (`prob:lanes:claude-lane-finished-state-null-driver`). `report` and `last_message` say whether their respective files exist, and `offset` is the stored offset read for this probe.

For event size `S`, stored nonnegative offset `O`, and configured nonnegative cap `C`, a delta exists only when `S` is greater than `O`. If `S - O` is at most `C`, the selected bytes range from `O` to `S` and `truncated` is false. If it is greater than `C`, the selected bytes are the last `C` bytes ending at `S` and `truncated` is true. `bytes` is the selected byte count, not a Unicode character count. A missing, malformed, or negative stored offset is treated as zero.

Each selected payload line is parsed independently as JSON and placed in `events` in file order. A line that cannot be parsed, including a partial line selected by cap truncation, appears in place as `{"raw":"<line text>"}`. A terminal LF does not add an empty event; an empty line within the selected range becomes `{"raw":""}`. Non-UTF-8 text uses Unicode replacement characters so the containing document remains valid JSON.

The finished record's `report` is the `run-report.txt` text. `last_message` is the `last-message.txt` text when that file exists and null otherwise. When unread event bytes and a settled report both exist, the one envelope contains both records with delta first; terminal readiness therefore cannot hide unread evidence.

**Requirement (Mtime-anchored debounce)** · `req:output:verbatim-relay`

`--bounce SECONDS` defaults to 30 and uses the same nonnegative integer grammar and joined or separated spellings as `--cap`; zero restores immediate delta service. `--wait SECONDS` shares that grammar, defaults to zero for an unbounded wait, and when positive publishes state alone if no delta or completion is ready by the invocation's deadline without changing the offset. The bounce window is measured from `events.jsonl`'s modification timestamp, never from invocation time, so a log already quiet for the window serves immediately. Pending unread bytes are served when the mtime age reaches the window, unread bytes reach the cap, `run-report.txt` has settled, or the unread region's last complete line is a heartbeat — a JSON object whose top-level `type` is `tool_progress` and whose `heartbeat` is boolean true. Until one of those four conditions holds the existing one-second poll remains pending. An unreadable mtime fails open and serves; a future mtime has age zero and holds subject to cap, report, and heartbeat-tail preemption.

The fourth condition is required because a hold anchored to the transcript's age can never close while a worker's tool call refreshes that timestamp once per window: the capture consumer would wait out its own timeout with a live worker and a growing transcript on the other side, and a consumer counting empty reads would escalate over an ordinary wait. The window exists to batch a burst of real events, and a tail that is a heartbeat is not a burst but the worker's liveness, which is the one thing the capture consumer is waiting to read. The heartbeat probe reads at most the last eight kibibytes of the unread region rather than the whole file and counts only a newline-terminated line, so a partially written heartbeat continues to hold; a heartbeat release publishes the whole unread region with the real events ahead of the heartbeat included and leaves the record forms above unchanged.

The stored offset advances to sampled size `S` only after the complete envelope is accepted and flushed. A publication failure retains the previous offset. If standard output rejects bytes after publication begins, accepted bytes cannot be withdrawn; the capture tool writes the classed, redacted control record on standard error and returns failure 1.

**Scenario (Lane-feed failure document)** · `scenario:output:mid-relay-failure`

Usage and runtime failures use the same envelope, with the established class name and diagnostic text:

```json
{"schema":2,"records":[{"kind":"usage_error","message":"superloop-lane: usage_error: invalid command-line arguments\n"}]}
{"schema":2,"records":[{"kind":"event_source_failure","message":"superloop-lane: event_source_failure: event source inspection failed\n"}]}
```

**Problem (Completed Claude steps retain driver and monitor observations)** · `prob:lanes:claude-lane-finished-state-null-driver`

A completed step's state record keeps its driver and monitor observations after the driver lock is gone. The shared lifecycle publishes a completed driver identity and monitor snapshot after the run report and before releasing the driver lock; the follower reads a bounded, validated snapshot only when a run report is present, no backend lock exists and the step and start markers match, and retains the historical identity with liveness false. Invalid monitor text leaves that identity intact while the monitor becomes null. Resume archives the snapshot, and interrupted preparation restores it through the same sidecar rollback. The lifecycle and follower guides state these contracts, the follower's guide separating its known lock-name check from the exact step and start-marker comparison (``proto:lanelifecycle:completed-step-observation``, of lane-lifecycle; ``proto:workermonitor:completed-driver-observation``, of superloop-lane). Real-driver regressions pin the completed observation, invalid monitor text and rollback restoration (``test:integration:claude-finished-state-retains-driver-and-monitor``, ``test:integration:claude-finished-state-keeps-identity-with-invalid-monitor`` and ``test:integration:claude-rollback-restores-completed-snapshot``, of superloop-lane), and the estate runbook's watcher glossary names `rate_limit_event` and its captured fields. These fixtures establish neither live vendor acceptance nor boxed activation.

**Specification (Machine JSON streams)** · `spec:output:machine-json-streams`

A machine-result command publishes at most one complete JSON object encoded as UTF-8 followed by exactly one LF on standard output. A completed successful result uses status 0; a declared finding-bearing result may use its specific status. Runtime failure 1, usage failure 2, help, version, and precondition refusal publish no result object. Standard error contains only complete JSON control-plane or diagnostic objects, one per line and each followed by one LF.

The result object is the report; `RUN-REPORT` lines, human diagnostics, capture tool frames, and JSON arrays used as an outer stream envelope are forbidden. A control record on standard error neither counts as nor substitutes for the result object.

**Specification (Linter build identity)** · `spec:output:linter-build-identity`

Every `superloop-lint` result and stderr record carries `identity`, including informational output, help, usage and terminal refusals, and panic diagnostics. Both `--version` and `-V` leave stdout empty and publish one version record on stderr; `fields.version` remains `NAME X.Y.Z` and `message` describes the same identity. The version record puts `message` first so its answer is visible before the structured evidence; it names the full public tree before the commit, so equal committed source can be compared directly in the sentence, and uses `tree:unknown` when unavailable; other publishers retain their existing field order. An unavailable digest reads `artifact digest unavailable (REASON)`, not a value with the `sha256:` prefix. The identity members are `schema:1`, `repository`, `version`, `source_commit`, `source_tree`, `source_state`, `release_tag`, `artifact_sha256` and `digest_absence`. Unverified source metadata is null with state `unknown` (or `dirty` when Git observes local changes); it never acquires a source name from an adjacent build record. Identity adds evidence without changing clean calculations or status classes. It is retained in build reports; direct reports retain elapsed time last.

Source state is compiled at build time: `candidate` for an unqualified clean source, `dirty` for local changes, and `release` only when an explicitly selected tag resolves to the clean checkout HEAD under the installer's existing predicate. Only release state carries `release_tag`. This qualifies source, not publication or approval of the artifact. The producer hands over a public commit explicitly; its repository declares the paths a private overlay may add or modify. A path outside that declaration, or a public-commit guess containing an added path, refuses the build. No merge parent is inferred. A clean private verification overlay is a candidate only when the producer explicitly supplies the checked public commit, even under an estate tag. Without that handover its source is unknown; local changes still make it dirty. Archives without verifiable Git history remain buildable with unknown source identity, including when a producer supplies a commit they cannot check. No runtime sidecar or Git query changes this compiled evidence.

The full Git `source_tree` names the checked public commit's tree, or is null when that commit is unknown. Within the same repository, equal tree IDs mean equal committed public source even when commit history differs; unequal tree IDs mean different public source. This does not compare private lock inputs, dirty edits or compilers: a dirty build names its committed base, not its complete input. Artifact digests distinguish the resulting executables. Against an independently retained reviewed public tree, the full tree ID binds candidate public source: the source supplier controls the candidate but cannot replace that reference. Two self-reports alone establish correspondence, not authenticity of a malicious builder. The citation-sites consumer requires the current identity object, including when its artifact digest is null; a pack and a separately released linter are admitted as a tested pair at their selected source revisions.

Malformed or non-object tracing diagnostics produce an identified JSON error record with `fields.code` equal to `diagnostic_serialization_failure`. Its message states that unclassified text was omitted: parsing failed, so the writer cannot establish which fields are safe to publish under (`rule:output:diagnostic-redaction`). Valid diagnostic objects retain their contents. This wrapper does not change a command's exit status.

The artifact measurement is SHA-256 of the opened running image, without a mutable-path fallback. The full digest is for comparison against an independently retained release artifact or approved executable pin: a supplier controlling candidate installation bytes cannot substitute different bytes for that trusted reference. The executable's own report is evidence, not authentication of a malicious executable; the reader must also hold the independent reference. The linter does not require that reference or a readable image to judge. When measurement is unavailable, `artifact_sha256` is null and `digest_absence` is `unreadable` or `no-running-image-handle`; otherwise the absence reason is null. An execute-only installation retains version and formatting access. Readers performing artifact admission decide whether a missing digest is acceptable.

An invocation that reads Python also carries `runtime.python`, with the reader's `implementation` and `version`, and no path. The version is the implementation's major, minor and micro numbers followed by its release level and serial; it comes from the same process that parsed source, including a syntax-error result. No Python read means no runtime member and no interpreter prerequisite. Runtime is evidence beside the build identity, never part of it. Build-report bytes remain stable for equal input, build and runtime. A changed interpreter changes that evidence; mixed observations refuse before result or success-stamp publication. Refusal diagnostics retain the first observed runtime and name the disagreement.

**Invariant (Observation never judges)** · `inv:output:observation-never-judges`

An execution observation never determines a finding, a clean verdict, which checks run, a file mutation or the bytes of a semantic report, and recording it leaves every operation's value and error unchanged. A measurement must not become a second judge or change what it measures.

**Invariant (Observation stays out of build artifacts)** · `inv:output:observation-stays-out-of-build-artifacts`

An execution observation never enters a build report or stamp, and never decides whether a stamp is written. A changing time must never trigger downstream rebuilds or certify success.

Every admitted `superloop-lint` command writes one final identified `kind: observation` JSON control record at the end of stderr after its semantic result publication attempt; this includes judging, informational and formatting commands, precondition and terminal refusals, and `RUST_LOG=off` runs. Usage errors write an `unadmitted` observation; help and version retain their existing behavior without one. Check no longer emits per-stage progress records. The outer observation record and its payload both use schema 2; unrelated record kinds retain schema 1. Observation delivery is secondary: failure to write it neither changes the selected exit nor repairs partially written stderr.

The schema-2 payload has `operation`, `coverage`, `output`, `exit_code`, `publication`, `detail_complete`, `saturated`, `counter_scope`, `unmeasured`, `loss` and `stages`. `operation` is the admitted command token or `unadmitted`; `coverage` names the CLI or library entry, semantic-publication or library-return end boundary, serial schedule and a versioned `<selector>-spans-vN` profile token that advances whenever its coverage changes. `output` is `direct`, `build` or `none`; `exit_code` is null for a library capture; `publication` is `not-attempted`, `complete` or `failed`, with library publication not attempted. The bounded stage rows appear in first-entry order with a prior parent index, name, mode (`admit`, `read`, `evaluate`, `verify`, `publish` or `unknown`), inclusive monotonic `elapsed_ns`, invocation count, sparse completed/refused/unwound outcome counts, sparse refusal-class counts, measured counter counts, optional explicit `policy` and `owner`, and `attribution_lost` and `counts_collapsed` flags. Refusal classes are `usage`, `terminal`, `configuration`, `plan`, `reader`, `admission`, `verification`, `mutation` and `publication`; findings-bearing work can complete without a refusal. Existing check stages acquire `check.` where they describe check-only work; `labels.analyze` becomes `analysis.labels`, `configuration.check` and its guard checks gain `guard.`, and `result.publish` becomes `publication.result`. Shared `startup.`, `admission.`, `configuration.`, `plan.`, `reader.` and other `labels.` stages retain their names.

The closed counter vocabulary covers executable acquisition; aggregate and purpose-specific reads; aggregate and language-specific parses; reader launches and probes; resolution; cache requests, hits and misses; checks and inspected items; and destination comparisons, writes, bytes and mode repairs. `counter_scope` names declared stage scopes for measured counters, while `unmeasured` lists the remaining closed counters explicitly; an absent stage count means work outside its measured scope, and a present zero means measured zero. Rows are keyed by parent, stage and explicit policy/owner tokens. At most 32 distinct attributed pairs per stage under a retained parent and 1,024 rows including the root are retained; excess or invalid attribution folds into an unattributed row, and excess buckets suppress new subtrees while charging counters to a retained ancestor. The payload is capped at 524,288 bytes and the complete identified line at 1,048,576 bytes; size folding first merges attributed rows into unattributed siblings, then folds deepest rows into parents. Parent folding preserves counters without double-counting inclusive child time and records omitted invocations and outcomes in `loss`. `loss` also counts dimension and bucket overflow, invalid updates, undeclared stages or counters, lifecycle errors, open invocations, and attribution or parent folds. `detail_complete`, row flags and `saturated` distinguish complete detail from folded, open or saturated measurement; loss prevents omitted detail from appearing complete.

The CLI root interval starts at the first application-owned instruction, before executable hashing, diagnostic setup and argument parsing, and ends after the semantic publication attempt, before observation encoding or delivery. Loader work, work before entry, observation delivery, teardown and caller transport are outside it. The direct report's `elapsed_micros` remains a separate legacy interval ending before completion logging and publication. Formatter `fmt --check --write-report` build reports omit nested `elapsed_micros`; direct formatter results retain their timing fields. A parent's remainder includes unattributed work and observer bookkeeping; it is neither CPU time nor a policy's exclusive algorithm cost. Only spans on the exact `superloop-lint-observation` target enter the observation layer; its INFO spans and TRACE counter events remain enabled independently of user diagnostic filtering, and the diagnostic layer excludes that target. Library callers explicitly compose the exported observation layer or use scoped `record_operation` capture, which restores their dispatcher afterward, including for nested captures and unwinds; capture neither installs a global subscriber nor writes stderr.

**Specification (Codex sign-in home check)** · `spec:output:codex-signin-home-check`

`superloop-lane check-signin-home --backend codex LOOP` publishes one JSON object followed by LF with `loop`, `home`, `ok`, `missing`, `varied` and `varied_lines`, plus `location` when a home location differs. The `varied` field is a list of label strings for permitted configuration differences; `varied_lines` contains one object per varied label, in the same order, with `label`, the verbatim `expected` configuration line, and the whole `actual` home configuration line carrying the same key, or null when that key is absent. A line carries the key when, after leading whitespace, it begins with `writable_roots` or `trust_level` followed by optional whitespace and `=`, or with the `[projects."` header prefix, and the first such line of the file is reported. Both lists are always present and empty without permitted configuration differences. Variations do not fail verification: a completed check exits 0 when `missing` is empty and `ok` is true, or 1 when `missing` is nonempty and `ok` is false; invalid arguments exit 2.

**Specification (Bound roots clearance)** · `spec:output:bound-roots-clearance`

`superloop-lane bound-roots --runs-root DIR PATH [PATH...]` is a read-only, lock-free scan of the immediate run directories under DIR. PATH values must be existing absolute UTF-8 paths whose spelling equals their filesystem canonicalization; missing paths, symlink aliases and noncanonical components refuse as `bound-roots-path` with status 2. Each record must be an object with exactly `schema` equal to 1 and `roots` an array of absolute path strings. A recorded root matches a requested path when it equals that path or is beneath it by path components. Locks use the shared monitor parser and process probe, with selection ordered by driver-or-child liveness, modification time and lock name; `/proc/PID/stat` states Z and X are dead, an absent record is dead only when `kill(PID, 0)` also reports no process, and unreadable or malformed process evidence is unknown and refuses clearance with the PID and cause. A run is live while either its driver or its recorded child is live. Missing locks are not live; a present lock that cannot be inspected, read or parsed refuses as `bound-roots-lock` rather than permitting clearance. This is a measurement at invocation, not a reservation against subsequent launches. It cannot rule out PID reuse or a process changing during the scan. A reader in another PID namespace may see a live host process as absent; this scan has no trusted host namespace identity to detect that. If a process's main thread has ended while other threads continue, its stat state can report death even though those threads remain.

Completed scans publish exactly one JSON object plus LF on stdout with `schema:1`, `paths`, `unrecorded_live_runs`, `verdict`, and `refusal`. Each `paths` entry has the requested `path` and a `runs` array; each run has `run`, `lock`, `driver_pid`, `child_pid`, and `live`, with null lock and pids for an absent selected lock and null `child_pid` for a one-line lock. Run lists are sorted by run name and paths retain argument order. `unrecorded_live_runs` contains the same run objects for live drivers or children without a record. Status 0 means `verdict:"clear"` with `refusal:null`: no matching live run and no unrecorded live driver or child. Status 3, named `clearance-refused`, means the scan completed and published its complete finding-bearing object with `verdict:"refused"`; `refusal` has `kind` and a `runs` array of run names. `bound-roots-unrecorded` takes precedence when any live driver or child is unrecorded; otherwise `bound-roots-live` names the matching live runs. Matching evidence remains present regardless of refusal.

Status 1 means runtime, validation or publication failure and publishes no stdout result. Invalid JSON or record shape refuses as `bound-roots-shape`, naming each affected run in the stderr diagnostic's `failures` array. Record and lock failures retain the valid matches and unrecorded live runs in an `evidence` object of the same report shape with `verdict:"refused"`; malformed evidence never permits clearance. The top-level `kind` is the first failure in run-name order (lock failures precede record failures within a run); each `failures` entry retains its own kind and run. Unknown process evidence uses `bound-roots-process` with `pid` and `cause` in each failure; other read failures use `bound-roots-read`, unrepresentable run names use `bound-roots-name`, and publication failures use `bound-roots-publication`. Diagnostics are JSON objects plus LF with `schema:1`, `command:"superloop-lane bound-roots"`, `class:"runtime"` or `class:"usage"`, and a stable `kind`. Status 2 means invalid arguments (`bound-roots-usage` or `bound-roots-path`) or terminal stdout (`bound-roots-terminal`), with empty stdout and a stderr diagnostic. Diagnostics do not echo raw arguments or caller-supplied paths; run names and structured evidence paths are declared report metadata.

**Rule (Terminal stdout refusal)** · `rule:output:terminal-stdout-refusal`

Before semantic work or result publication, a machine-result command must detect standard output attached to a terminal, emit one classed JSON refusal record on standard error, leave standard output empty, and return usage status 2. The refusal applies to every `superloop-lint` subcommand. It does not authorize a text fallback and does not depend on whether standard error is a terminal.

**Rule (Linter findings status)** · `rule:output:linter-findings-status`

`superloop-lint` status 3 means exactly that a judging command completed, published its complete result object on standard output, and the object contains at least one finding of failing severity. It is the binary's only specific status. `check`, `assemble`, `burn`, `project`, and `fix` may return 3; `fmt --check` returns 3 for a needed change or a rejected file, and formatter write mode returns 3 for a rejected file while applying other safe changes. A refused precondition or failed command returns 1 with empty standard output instead. The configuration and completed-verdict distinction is defined by (`[SUPERLOOPLINT-rule:lintcontracts:verdicts]`).

Formatter per-file refusals use `read_failure` for unreadable input, `source_parse_failure` for invalid UTF-8 or ambiguous table structure, `serialization_failure` when the Markdown writer cannot preserve a parsed block, and `integrity_guard` when the final event comparison differs. A serialization refusal first says that the file was not changed, names the block's starting line when known, names the writer detail before the recovery action, and reports `input_range` as a zero-width byte range at that start. Footnote context is provided separately, so it does not combine ordinary blocks. Reference-dependent lists can retain multiple blocks; the diagnostic states that the start can precede the failing block only when output was actually deferred across blocks. This range does not locate the offending cell or the end of the block. Lossless-spelling refusals name the first differing input event in the preferred rendering when available, without source text, and ask the author to reduce a copy to the smallest excerpt that still refuses, with the same writer detail, and share only non-private content with whoever supplied the build, together with its build record's source commit and binary SHA-256. A self-builder uses that excerpt as a test case for the Markdown writer in the linter repository's Markdown writer. The message states that the package declares no public issue route; it does not invent a contact or request the whole document. Table-header and table-row refusals name the physical line, give its content byte range excluding CR and LF, and ask for unambiguous cell counts. Byte ranges are zero-based, end-exclusive offsets in the complete original file, including overlay slots; lines are one-based. Table and guard refusals also put the unchanged-file assurance first, then location and recovery. Guard refusals retain their event index, difference and event range and add the original line. They identify the document as valid Markdown, direct self-builders to a formatter regression test in the linter repository's formatter tests, and ask other readers for a non-private excerpt and the build record's source commit and binary SHA-256. Compatibility: writer refusals previously classified as `source_parse_failure` now use `serialization_failure`; callers classify the new kind separately, without a legacy alias. Statuses, JSON framing and the refusal to overwrite a rejected file are unchanged. Programs classify by `kind` and the structured fields, not the prose in `cause`; the table diagnostic tokens `table-code-pipe-header` and `table-code-pipe-row` remain present.

**Rule (Informational success)** · `rule:output:informational-success`

The `linter report`, `linter coverage`, and `linter shape` commands return 0 whenever they complete and publish their result, regardless of the length or content of advisory listings. They never return 3. Runtime and usage failures remain 1 and 2, so informational does not mean infallible. This keeps advisory reporting separate from judging commands (`[SUPERLOOPLINT-rule:lintcontracts:verdicts]`).

## Output evidence · `sec:output:output-evidence`

This division binds planned helpers to their modes and turns the byte contracts above into release evidence. The map specializes the ratified planned map (`tab:output:binary-mode-map`); the verification set strengthens its ratified gate (`gate:output:output-conformance`).

**Table (Binary mode map)** · `tab:output:binary-mode-map`

This is the complete planned helper map. A row fixes one mode, native consumer, report stream, and every status exception; absence from the table grants no implicit mode.

|Binary|Native consumer|Mode|Report stream|Status exception or terminal note|
|------|---------------|----|-------------|---------------------------------|
|Orchestrator hook|Hook harness|`hook-json`|Harness protocol; no workspace report|0 allow; 2 block; declared internal injection failure may fail open as 0.|
|Heartbeat guard|Hook harness|`hook-json`|Harness protocol; no workspace report|0 allow; 2 block.|
|`superloop-antigravity-hook stop`|Antigravity hook harness|`hook-json`|Protojson on standard output|0 with `continue` blocks; 0 with `stop` or `{}` allows; 2 is CLI usage.|
|`superloop-antigravity-hook pre-tool-use`|Antigravity hook harness|`hook-json`|Protojson on standard output|0 with `deny` blocks; 0 with `allow` allows; 2 is CLI usage.|
|`superloop-antigravity-hook session-start`|Antigravity hook harness|`hook-json`|Protojson on standard output|0 with `{}`; 2 is CLI usage.|
|`superloop-antigravity-hook pre-invocation`|Antigravity hook harness|`hook-json`|Protojson on standard output|0 with `injectSteps` context or `{}`; 2 is CLI usage.|
|`superloop-lane driver start` with codex, claude, or agy|Agents and orchestrator|`agent-text`|Standard output|Shared statuses; legacy six-field report.|
|`superloop-lane driver follow`|Sonnet watcher and capture consumers|`machine-json`|Standard output|Shared statuses; exactly one schema-two envelope on every completed invocation, its first record the worker's state, with superloop-machine-output control records on standard error.|
|`superloop-gate-submit`|Agents and orchestrator|`agent-text`|Standard output|Shared statuses; legacy five-field report.|
|`superloop-lane driver status`|Agents and orchestrator|`agent-text`|Standard output|Status 42 is `stalled`; the owning command must declare its nonlegacy report order.|
|Server run wrapper|Agents and orchestrator|`agent-text`|Standard error|Shared statuses; legacy four-field report after relayed child evidence.|
|`credential-fixture`|Rehearsal automation|`machine-json`|Standard output|Metadata envelope only; synthetic streams use two named descriptors; injected failures retain failure status.|
|`superloop-credential-custody`|Structured automation|`machine-json`|Standard output|Shared statuses; one schema-1 observation envelope, classed JSON diagnostics, no plaintext streams.|
|`superloop-capture-admit`|Agents and orchestrator|`agent-text`|Standard output|Shared statuses; `RUN-REPORT exit=STATUS wall=SECONDS.FRACTIONs verdict=VERDICT`, with six fractional digits and `ok` exactly for zero, otherwise `failed`.|
|`superloop-pack`|Agents and orchestrator|`agent-text`|Standard output|Shared statuses 0, 1 and 2, plus refusal statuses 3 through 10 as the package guide's exit-status table declares; terminal `RUN-REPORT exit=STATUS wall=SECONDS.MILLISs verdict=VERDICT` follows evidence.|
|`superloop-install`|Agents and orchestrator|`agent-text`|Standard output|Shared statuses 0, 1 and 2, plus refusal statuses 3 through 10 as the package guide's exit-status table declares; terminal `RUN-REPORT exit=STATUS wall=SECONDS.MILLISs verdict=VERDICT` follows evidence.|
|`superloop-lint`|Automation and agents|`machine-json`|Standard output|Status 3 is completed with failing findings.|
|`superloop-lane bound-roots --runs-root DIR PATH [PATH...]`|Close-out automation and agents|`machine-json`|Standard output|0 clear; 3 `clearance-refused` with a complete finding-bearing result; 1 runtime failure and 2 usage or terminal stdout refusal with no stdout result.|
|`superloop-lane render-routes`|Owner staging and agents|`machine-json`|Standard output|Shared statuses; success declares `fields.output` as the staging path, and refusals carry `class` on standard error.|

For a render target with ordered `parts`, a part-attributable refusal adds one-based `part=N` immediately after `target=N`; whole-target refusals omit it. The reason remains the package guide's stable refusal token.

The Antigravity `pre-invocation` injection row follows the rulebook size bound (`[ORCHESTRATION-rule:hooks:rulebook-size-bound]`), scope marker (`[ORCHESTRATION-sig:hooks:scope-marker]`), change notice (`[ORCHESTRATION-proto:hooks:rulebook-change-notice]`), snapshot rotation (`[ORCHESTRATION-req:hooks:snapshot-rotation]`), prompt deduplication (`[ORCHESTRATION-proto:hooks:prompt-deduplication]`), and atomic state write (`[ORCHESTRATION-req:hooks:atomic-state-write]`). Its audience, disable, mail, direct-graph, refusal and internal-error paths follow (`[ORCHESTRATION-rule:hooks:top-level-only]`), (`[ORCHESTRATION-rule:hooks:disable-precedence]`), (`[ORCHESTRATION-rule:hooks:letters-context]`), (`[ORCHESTRATION-rule:hooks:direct-state-graph]`), and (`[ORCHESTRATION-inv:hooks:fail-open-safety]`); acceptance follows (`[ORCHESTRATION-gate:hooks:hook-conformance]`).

**Requirement (Failure-class naming)** · `req:output:failure-class-naming`

Every emitted error must carry one stable failure class without requiring a consumer to parse prose. JSON modes place it in a protocol-defined structural field; human diagnostics spell a fixed class token before redacted detail; and capture tool stderr does the same. Intentional hook block and linter finding codes are verdict data, not runtime error classes. The same cause retains its class across terminal and nonterminal streams, debug settings, and internal refactors.

**Verification (Stream ownership)** · `verif:output:stream-ownership`

For every mapped binary, subprocess tests capture standard output and standard error separately across success, usage, runtime failure, declared specific status, and terminal/nonterminal cases. Each test asserts the full byte string, proves every permitted class appears only on its owned stream, and seeds a forbidden `RUN-REPORT`, JSON record, capture tool header, human diagnostic, or raw payload to prove that cross-mode leakage fails. Relays are tested at both the producer and wrapper boundaries so an intentional merge cannot disguise the original ownership.

**Verification (Legacy report bytes)** · `verif:output:legacy-report-bytes`

Subprocess fixtures exercise success, usage, runtime failure, and applicable specific verdicts for both backends of `superloop-lane driver start`, `superloop-gate-submit`, and the server wrapper. For each of the three displayed legacy forms, the test compares the complete line including token, key spelling, field order, separators, units, and final LF; asserts its declared stream; asserts exactly one occurrence; proves no tool-authored byte follows it; and compares its `exit` and verdict semantics with the observed process status. Dynamic values are normalized only by fixture control, never by deleting or reordering fields.

**Verification (Capture documents)** · `verif:output:feeder-bytes`

Fixtures vary stored offset, event size, cap, bounce, wait, controlled mtimes, invalid and non-UTF-8 lines, empty payload, report text, and last-message presence. Every completed subprocess stdout parses as one schema-two object with a nonempty records array; exact-document cases pin the first state record and its ordered keys, state-only bounded waits, delta, finished, failure, raw-line, and combined ordering. State fixtures cover absent lock, monitor, event source, and start marker as null; dead process IDs; and sampled `at`, `wall_seconds`, and `age_seconds` types and plausible ranges. Timestamp tests pin quiet-log immediate service, fresh hold and later service, cap and report preemption, unreadable-mtime fail-open, future-mtime age zero, a heartbeat-tailed region released inside the window, an ordinary fresh tail still held for the window, and a torn heartbeat line that releases nothing. Separate publication fault injection proves preserved partial stdout, superloop-machine-output control records on stderr, failure status 1, and no offset advance after an incomplete document.

**Verification (Machine JSON shape)** · `verif:output:machine-json-shape`

Every `superloop-lint` subcommand is exercised with captured nonterminal streams and with terminal standard output. Success and status 3 each produce exactly one parseable object and one LF on standard output; failure 1 and usage 2 produce none; stderr is parsed as zero or more complete NDJSON records. Tests cover status 3 for all five judging commands, status 0 for all three informational commands regardless of advisory content, precondition refusal, help, version, unknown arguments, and terminal refusal without semantic side effects.

**Verification (Panic and redaction)** · `verif:output:panic-and-redaction`

Each mode is forced through a panic or uncaught-exception path before and after argument parsing, before publication, and after publication begins where the mode permits streaming. Captured bytes must contain the stable failure class but no seeded secret, raw argument, offending value, caller path, panic payload, traceback marker, source location, or default runtime text, with debug both off and on. The same matrix tests free-form credential redaction and proves that deliberately verbatim capture tool payload is unchanged while capture tool diagnostics remain redacted.

**Gate (Output conformance)** · `gate:output:output-conformance`

Release or deployment is blocked until every shipped executable appears once in the binary-mode inventory, declares one sanctioned mode, and passes the stream, legacy-report, capture tool, machine-shape, status, terminal-invariance, failure-class, redaction, and panic checks above. A missing row, undeclared status, changed field order, wrong stream, partial object presented as a result, post-report byte, traceback, or implementation/contract discrepancy is a failing finding. Passing internal unit tests or preserving an implementation accident cannot waive the gate; changing one of these external contracts requires a separate owner-ratified compatibility decision.

**Rule (Capture admission reports)** · `rule:output:capture-admission`

`superloop-capture-admit admit` reports `name=`, `digest=`, `files=` and `bytes=` on standard output; an unchanged identity adds `already-sealed` before those fields. Prune reports `removed=NAME bytes=N` for each removed generation, then `removed=N` and `bytes=N` totals. The binary declares `agent-text` under (`rule:output:single-mode-declaration`). After evidence and flushed diagnostics, every operation ends standard output with exactly one `RUN-REPORT exit=STATUS wall=SECONDS.FRACTIONs verdict=VERDICT`, with six fractional digits, `ok` for zero and `failed` otherwise, as (`proto:output:run-report-line`) requires. Refusals write their named cause with the stable class `usage-error` or `runtime-error` to standard error; panics suppress their payload, name `internal-error` and report status one. Refusals return the shared exit classes (`rule:output:default-exit-classes`): status two for an argument refusal and status one for every other refusal. The shared JSON `--version` response is the version contract rather than an operation report.
