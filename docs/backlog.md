# Backlog of the tools repository · `plan:toolsbacklog:superloop-tools-backlog`

Start with the plan in ``docs/plan.md`` (`reg:toolsbacklog:priorities`) for priorities, decisions and allocations. Find earlier labels in the installed decision record (`rec:backloghistory:dispositions`). Search here by symptom or diagnostic and in ``CHANGELOG.md`` for completed changes.

## Charter · `sec:toolsbacklog:charter`

**Convention (Status grammar)** · `conv:toolsbacklog:status-grammar`

Write the heading, stable label, status and whole item on one physical line of at most 150 words. OPEN is available, ACTIVE is allocated and PARKED gives the event that brings it back. Add “Planned for” and the release number only when chosen. Remove that promise when the choice changes. Use the caller’s words, include the safe literal part of any diagnostic and give the clearest observation with its date and the release observed (identify a source revision for an unreleased reading, or say when the version is unknown) and a checkable end beginning “Done when”. Replace earlier evidence. For repeats keep the count and last date. A declined line under Declined gives the reason and begins its reconsideration condition with “Reopen when”.

**Convention (Item kinds)** · `conv:toolsbacklog:item-kinds`

Keep each label’s original kind, area and slug. A Problem names a change, a Claim a finding to verify, an Open Problem or Open Question an unresolved design, a Question a named respondent, a Goal a direction, a Decision an adoption still owed and a Record evidence awaiting an event. Reserve `todo` for generated findings. Give each independently closable change one item. Keep design, detailed measurements and test matrices with their owners and cite the relevant passage.

**Convention (Intake and exit)** · `conv:toolsbacklog:intake-and-exit`

The loop searches all areas and release history for the symptom and completion condition. An answer to a finding carries its label. Give the work to the repository or operations owner whose change will settle it. Keep private evidence with its owner. Confirm the receiving place before transferring work. Preserve a reason found nowhere else in the guide, design or code that needs it.

A landing closes the item it names for completion. Remove that line and repeat its label and the user’s words, including the diagnostic, in the Unreleased entry. Give any remaining work a fresh label or merge it into an existing live item before closing. Redirect every reference that sends work to the old label. For a merge, transfer or overtaken item, the receiving line or document names the old label. A declined request has one line under Declined. At release report how many work labels came in and how many went out since the previous release. Count entries into and exits from open work across the intervening landings, including items opened and closed between releases. Moves and status changes within open work count neither way.

**Convention (Working the backlog)** · `conv:toolsbacklog:working-the-backlog`

The orchestrating session decides intake, order, allocation and release through the backlog manager under ``def:dispatch:backlog-manager``. Mark the item ACTIVE on acceptance and return unfinished work to OPEN or PARKED when the assignment ends. Split partial assignments first. Keep holder names in process records. Give waiting work a place on the checklist of the event that releases it. Use the plan for priorities across chapters and check each line before taking work. Follow ``proto:dispatch:slice-dispatch`` and the selection and reporting instructions in (`sec:contributing:slice-work`).

**Register (Areas)** · `reg:toolsbacklog:areas`

Choose a chapter by the outcome and a group by what one change settles. Follow the first available group for the planned outcome. Search by area across chapters. Moving an item preserves its label.

|area|subject|
|----|-------|
|`mail`|the superloop mail system's implementation: the delivery core and its records, the folders at loop and worker birth, the box mount, the notice and waiting, the round transport and the one-time migration|
|`door`|the capability door: the door service and stub, compute through the door and its command grammar, the triage agent and the requests store|
|`lanes`|the lane lifecycle of `superloop-lane` and the drivers: launch, rounds, resume, settle, retirement and its scans, run directories, reports, letters and re-pin|
|`box`|the lane box: the container helper, the vendor proxy, the box image and the exercise cases|
|`gates`|the repository's tests where they go red under node load, fixture timing, and the speed of the test battery|
|`homes`|the loop entry and the loop-home package, the sign-in home commands, the reconcile and the repair, and their tests|
|`servers`|the server-side packages: staff provisioning and node status|
|`estate`|what the published tree of this repository carries|
|`deploy`|what the drivers report when a deploy changes a launch input|
|`build`|the Meson layer, build-sync and its census, the installer, binary names and release harnesses|
|`linter`|the label linter: its check, formatter, export, census and burn|
|`docs`|the repository's specifications, package READMEs and changelog where the fix is prose|
|`watchers`|the worker monitor of driver follow and the letters tool|
|`gateway`|the lane gateway and its runner|
|`hooks`|the heartbeat guard and the Claude hook|
|`pack`|the public pack: cut, replay and release|
|`desktop`|the chat export and the desktop session tools|

## Open work · `sec:toolsbacklog:open-work`

### Protect what we have · `sec:toolsbacklog:protect-what-we-have`

We can stop a worker, upgrade and clear old records once we’ve shown that no sign-in leaks and no recoverable work disappears.

**Open Question (Does the first history check need longer?)** · `open:lanes:first-history-time-limit` **OPEN.** Reading 0.35.0 on 2026-12-28, we saw that the first checkout, import mark or harvest can spend its 300 seconds proving saved history. A harvest can repeat the entire check if it times out before saving the removal plan. Done when measurements on large single repositories and runs with many repositories support a decision on the first-use limit and the guide gives a tested recovery procedure for each case.

**Open Question (What if a file changes while we first read its attributes?)** · `open:lanes:first-attribute-measurement` **OPEN.** Reading 0.34.0 on 2026-12-28, we saw that a launch can miss a change if a program’s extended attributes change during the first measurement and return to their recorded values before the recheck. Refusing every difference in `ctime` across the first read would also stop a launch when a package update adds or removes a hard link to the same file. Done when tests exercise both changes during the first read, the launch guide explains which launches proceed and why, and the checks agree with it.

**Protect credentials across all workers**

**Problem (Check the Agy view without spending a turn)** · `prob:lanes:agy-view-probe` **OPEN.** Give the owner a version probe like Codex’s `--view-version`. Close when it verifies the installed client inside the view and refuses an unavailable view without sending a prompt.

**Problem (Workers can read other accounts’ credentials)** · `prob:lanes:codex-sandbox-masks-host-credential-directories` **OPEN.** Keep renewal and other loops’ sign-ins outside every worker launch (``inv:superlooplane:worker-cannot-call-loop-entry``). Close when synthetic reads fail across login, renewal and resume and a worker cannot extend its own access.

**Problem (A retirement preview could hide any read error as `not-visible-to-caller`)** · `prob:lanes:the-retirement-previews-hidden-home-arm-has-its-test-chapter` **OPEN.** Since 0.11.0 a permission denial reading a worker's sign-in projection reports `{"present":null,"visibility":"not-visible-to-caller"}`; no test shows that another error, such as a regular file where the state directory should be, still refuses, or that `--confirm-missing-lease` takes the same arm. Done when both cases are tested.

**Open Question (Claude allowRead can reopen a denied region)** · `open:homes:claude-allow-read-overlap` **ACTIVE.** An owner’s sandbox.filesystem.allowRead can reopen a protected subtree. Done when preparation refuses overlapping entries by name and a worker probe confirms the protected path stays unreadable.

**Stop the right worker**

**Problem (A stopped Claude step keeps running)** · `prob:lanes:a-stopped-claude-lane-driver-ends-its-vendor-child` **OPEN.** A bridge can outlive its step by a day. The host driver now kills its own step group. Private entry creates separate groups and ordinary exit can leave a helper and its socket behind. A detached helper can also leave the host group. A step cgroup would cover separate sessions, but crossing the entry’s UID and container boundaries needs delegated control. Done when both launches collect all step helpers, including adopted zombies outside the group, without consuming another child’s status, remove bridge sockets and name survivors on a bounded deadline. Test a helper outside the group and a client ignoring TERM.

**Problem (A lock can cross a boot or process namespace)** · `prob:watchers:lock-stamps-cross-boot-and-process-boundaries` **OPEN.** Review of the unreleased stamped locks found that start ticks distinguish reused PIDs only within a common boot and PID namespace. A different process can match both fields after reboot or from a container. Done when writers bind both identities, readers compare only evidence from a common scope, inconclusive evidence blocks unsafe recovery and tests change boot and namespace independently.

**Protect the live installation**

**Problem (Read the remaining JSON reports safely in a terminal)** · `prob:output:terminal-controls-in-remaining-reports` **OPEN.** When I check an environment, inspect a registry, migrate a cache or review a topology verdict, a path or captured program reply can send a control sequence to my terminal. The same can happen when an installation, release or request report quotes JSON inside prose. Done when those reports escape U+007F–U+009F, preserve the decoded text and existing indentation, and tests show that a terminal receives the escape spelling even for U+009B in outside text.

**Problem (Can a failed install have replaced a file?)** · `prob:build:install-exit-effects` **OPEN.** Statuses 7 to 10 can follow a replacement. Done when the exit table says for each status whether any target may already have changed.

**Problem (Tell me when an install path needs HOME)** · `prob:build:installer-resolves-home-only-for-home-paths` **OPEN.** An absolute map root works without `HOME` since `fix(install): accept absolute map roots without HOME`. A `~/` root or a registry lookup without `HOME` still gives me `invalid_root`. Done when the diagnostic names the missing `HOME` and tests show whether an explicit `--root` needs it.

**Reconnect after a reboot**

**Problem (I need to know whether this store needs a move)** · `prob:homes:loop-previews-and-reverses-runtime-migration` **OPEN.** With an existing store the loop may first see exit 125 after reboot. The host account cannot inspect a private tier. Done when the loop can detect its own store without creating one, preview a move, bind it by digest, verify the result and roll back after every interruption. Entry must point to If reboot came first on an old store across boots.

**Problem (After a reboot, podman inside my loop tells me to delete its state)** · `prob:homes:podman-in-an-entry-survives-a-reboot` **OPEN.** After a reboot a loop can retain the old runtime root despite a change to `XDG_RUNTIME_DIR`. New stores use boot-local storage. Existing databases can retain disk paths and refuse with `current system boot ID differs from cached boot ID`. A stale boot ID blocked a fixture even with the new environment. Linking only the two runtime children restored `podman ps -a` with a fresh runtime root. The entry guide preserves both database names. Done when a migrated store survives a reboot, `podman ps -a` succeeds and the operator can verify both runtime paths without deleting any state.

**Problem (Repairing every sign-in home takes a separate review cycle)** · `prob:homes:reconcile-homes-by-reviewed-list` **OPEN.** The survey lists all homes but each reconciliation needs its own preview and application. Done when a single preview gives one digest per home and an apply accepts that list, refusing changed inputs and identifying each completed home on retry.

**Recover a broken home repair**

**Problem (The Codex home repair's apply is not atomic and leaves staged siblings that no later run detects)** · `prob:homes:codex-home-repair-apply-atomicity` **OPEN.** `prepare-signin-home --backend codex --repair` renames the key before linking it, so a failure between them leaves the home's key path missing, and a killed repair leaves `.repair-*` files that no later preview notices. Done when the key link is in place before the rename takes effect and the next preview refuses or sweeps `.repair-*` leftovers, as reconcile already does for its own.

**Problem (The sign-in scratch fixtures bypass the binary entry and its namespace-root switch)** · `prob:homes:sign-in-fixtures-through-binary-entry` **OPEN.** The sign-in fixtures call `sign_in::converge` directly, so convergence through `_install-private`, which refuses `rootless namespace root is required` outside a namespace, is never exercised before a real installation. Done when a fixture converges a sign-in directory through the binary entry inside a namespace root.

**Problem (Home preparation refusals leave me guessing the accepted form)** · `prob:homes:lane-home-preparation-and-repair-refusals-are-true` **OPEN.** `superloop-lane prepare-signin-home` prints no help, its usage omits `--repair` and `--key`, a misplaced `--dry-run` answers `reconcile requires exactly one of --dry-run or --expect-digest HEX`, a reconcile refusal suggests an `--existing-key` it does not take, and repair asks for `--key` although the selected routes row names the worker key. Claude previews with `--dry-run` while Codex creates at once. An operator's first route took three guesses. Done when help and usage name each backend's forms, every refusal names the missing choice and has a test, repair reads the key from the routes row and writes the generated roots comment.

**Problem (I ask for a preview of a new Codex home and am told to ask for a preview)** · `prob:homes:creating-a-codex-home-can-be-previewed` **OPEN.** `prepare-signin-home --backend codex NAME --dry-run` for a loop without a home answers `reconcile requires exactly one of --dry-run or --expect-digest HEX`, although I gave one. So I learn what is missing (routes, key, project) one refusal at a time, from a command that would write. Done when that call lists everything it would create and everything that is missing, writes nothing, and says so.

**Check who actually has access**

**Problem (An unmapped owner can look trusted as uid 65534)** · `prob:homes:ancestor-trust-resolves-the-namespace-uid-map` **OPEN.** Inside a user namespace real root appears as uid 65534, and since the November hotfix the allocations reader, the driver launch's settings and run-path checks and the lane home's checks accept 65534 outright beside 0 and the caller. The namespace anchor already proves root through the uid map. On the host, direct triage's vendor rule has the reverse fault: it admits nobody-owned components and refuses loop-owned ones. Done when these checks trust an owner only if it maps to root or the caller, name an unmapped owner in the refusal, and are tested inside and outside a namespace.

**Problem (A grant to the wrong user still passes preserved_mode)** · `prob:homes:preserved-mode-comparison-takes-the-expected-access` **OPEN.** The custody readers' shared `preserved_mode` check accepts one named ACL entry with access 1, 4 or 5 whoever it names, so directories pass with read grants, files with search grants, and a private anchor's ACL re-pointed at another uid still revalidates. Done when every caller passes the object's kind, the grantee and its provisioned access, and a re-pointed or widened grant refuses.

**Finish through an upgrade**

**Problem (A lane command running during an install refuses with a deleted path)** · `prob:lanes:a-lane-process-keeps-its-owner-commands-across-a-rename-install` **OPEN.** A `superloop-lane` command that starts a child of itself after an install by rename resolves its own executable as `… (deleted)` and refuses with `owner-program: … (deleted): ENOENT`. Done when a lane command opens its own executable once at start and starts its children from that descriptor, with a test that replaces the file under a running command.

**Find runs missed by the index**

**Problem (`bound-roots` can say `clear` for a clone a sandbox binds)** · `prob:lanes:bound-roots-canonical-recorded-roots` **OPEN.** The scan canonicalises the requested path but compares each recorded root as spelled, so a root recorded through a symlink (a home alias to its real directory) matches nothing and the clone reads `clear`. Today every record is canonical only because dispatch writes it so. Done when recorded roots that still resolve are canonicalised before matching, with a test of a symlinked record.

**Problem (Bound-roots refuses a run it could measure)** · `prob:lanes:bound-roots-searches-unlisted-runs` **OPEN.** Since 0.17.0 the shared scanner opens every run directory for reading, so a loop-owned 0711 run that the owner can search but not list fails with `bound-roots-lock` and `bound-roots-read`, which 0.16.0 measured. Done when run directories are opened by path and their named children read through them, and the mode-000 test holds its expectation under any identity, since namespace root opens what the mode forbids.

**Open Question (How does close-out read a loop's private runs?)** · `open:lanes:close-out-census-private-runs-route` **OPEN.** The owner's `superloop-lane bound-roots --runs-root DIR PATH` cannot open loop-owned 0700 runs of boxed rounds or door checks, reports `bound-roots-lock` and `bound-roots-read` and exits 1 with no verdict on the clone asked about. Decide whether close-out reads through the loop's namespace, as migration does, or passes over runs whose bindings it cannot read and says so. Done when a private bound clone is reported or explicitly marked unreadable and never reported clear.

**Problem (An index rebuild says busy without saying who)** · `prob:docs:index-rebuild-guide-names-live-launch-as-busy` **OPEN.** An index rebuild against a stopped door service refused `install-busy` because a launch was still live, and neither the guide nor the refusal says that both must be absent. Done when the guide and the refusal's remedy name the stopped service and the absent launch as separate conditions.

**Limit retired records** · waits for retention decision

**Problem (Clear temporary directories after retiring Claude runs)** · `prob:lanes:retire-claude-temporary-directories` **OPEN.** Each ordinary host Claude run leaves a directory named `_` and four characters under its `TMPDIR`, and no tool removes it. Done when I can see which runs still need them and clear only retired runs’ directories without disturbing a resume.

**Problem (Retired records keep lengthening the runs directory)** · `prob:lanes:retired-run-records-are-pruned` **OPEN.** Retirement records accumulate beside preparation locks without a pruning rule. A runs directory can grow past a thousand retired entries. The census lists and sorts every entry. Exercise an interrupted cleanup and a concurrent launch. Done when an agreed retention rule supports a preview and repeatable pruning of eligible records, protects evidence and pending recovery, keeps an occupied lock from being replaced, and measurements show ordinary lookups stay bounded as retirement history grows.

### Pick up interrupted work · `sec:toolsbacklog:pick-up-interrupted-work`

We stop here when a loop can find a wait or step by name and both readers can continue from the last confirmed event without running work twice.

**Resume after a failed settings write**

**Problem (One failed write leaves a lane unable to resume)** · `prob:lanelifecycle:recover-prepared-settings-publication-failure` **OPEN.** When publishing `backend-settings.json` fails after a step is prepared, the prior report is already archived and the step lock released, so the next resume refuses with `MissingReport`. Done when such a failure is settled or the prior boundary restored, and a test shows the next resume proceeds with the prior evidence kept.

**Record each launch by name**

**Problem (Refusals without a step name)** · `prob:lanes:early-refusals-retain-the-step-name` **OPEN.** A refused continuation can report `lane=unknown`. The owner then needs a separate log for each step to tell which one was refused. Done when all three host drivers name the parsed step on early failures whenever they can establish it unambiguously.

**Problem (Spurious parent loss after detachment)** · `prob:lanes:session-leader-recognises-intentional-detachment` **OPEN.** If the registering entry returns at the wrong moment, a detached step can report `cause=parent-loss` although nothing was lost. Done when a session leader with an intentionally departing owner entry preserves the real cause under either scheduling order and direct supervised runs retain the existing check.

**Problem (A continuation can repeat its first step)** · `prob:lanes:driver-recognises-the-first-step-on-reuse` **OPEN.** A continuation that reuses the first step’s name can archive a success under the same name as live work. Done when the driver refuses the current name before archiving across all host and box forms, including the direct route.

**Problem (After a restart I have no list of work still owed)** · `prob:watchers:launch-records-a-wait` **ACTIVE.** Named host launches record their wait, and `waits` lists it after a restart. Other launch forms leave no row. Done when launch confirms a durable wait by lane, worker and step or reports refusal, `waits` lists it with the deadline from launch and budget, `seen` takes an ending once and `close` retires resolved work. A pre-boot step without a report shows a local cut when launch is proven. Unknown effects remain visible.

**Remember waits** · waits for launch records

**Problem (A watch says finished while the work runs)** · `prob:watchers:service-status-refusal-is-not-completion` **OPEN.** After a service-manager reload a refused status query can make a watch report completion while work continues. For named host steps, listing and rearming survive a fresh session and a changed boot identity. Done when each affected route distinguishes refusal from inactivity and reports completion once. Keep watcher coverage until wake-up and refused queries are proved.

**Problem (My waits disappear when the application or host restarts)** · `prob:watchers:a-wait-outlives-its-session` **OPEN.** For named host steps, listing and rearming survive a fresh session and a changed boot identity. Other launches can still lose their waits. Done when startup shows outstanding work, one background wait covers host steps, a reader can take a result or defer a live alert, and completion breaks through deferral. Prove rearming after timeout and restart, including recovery after a lost receipt. Keep watcher coverage until wake-up and refused service queries have been proved on the routes that use them.

**Problem (A worker awaiting its loop's answer is recorded as stalled)** · `prob:lanes:read-back-wait-is-credited-by-monitor` **OPEN.** Past budget and 120 seconds without new events the monitor records `stalled`, and past four budgets `runaway`; it credits an approved gateway run but not a delivered read-back awaiting its loop's reply, which the budget rule now credits. Done when a delivered read-back's wait counts as progress, recorded apart from the loop's later choice to stop.

**Problem (The follow specification describes records the tool does not write)** · `prob:watchers:the-follow-specification-matches-its-records` **OPEN.** ``docs/spec/output.md`` names `.monitor` where the files are `.monitor-PID-SEQUENCE`, omits monitor fields, lists delta keys in an order the code does not emit, and says every invocation opens with a state record although a failure opens with its failure record; the Claude driver guide still names `lane-feed` as the consumer. Done when the specification and guide describe the records `driver follow` writes.

**See a run in one place**

**Problem (I cannot see a run's state in one place)** · `prob:lanes:a-read-only-per-run-status-shows-scope-phase-and-door-state` **OPEN.** A loop whose launcher exited before its report has no command showing its run's phase, its round's phase or why `settle` refuses; `settle` prints `phase: settled` when the round settled failed without a reply; a loop read a round as seven hours over budget after a sleep the driver had excluded; no command shows a run's door scope. Done when one read-only status per run shows scope, run and round phase, a failed round apart from a settled run, awake time against budget with the sleep gap, and the door's state.

**Reconnect to the original job** · waits for run detail

**Problem (After a cut I cannot tell whether a remote check is still running)** · `prob:watchers:register-and-rejoin-detached-work` **OPEN.** A server job can outlive its host step. Done when gates and detached jobs register before submission, the loop checks the original log and ending through an independently authorised route and two reconnections yield one start and one receipt. A refused query, a missing registration or another job’s marker leaves the outcome unknown.

**Resume once by name** · waits for job registration and run status

**Problem (After a restart I write a continuation letter for every cut step)** · `prob:lanes:an-interrupted-lane-step-is-taken-up-again-by-one-command` **OPEN.** A restart can force a new brief and watch for each cut step. A step dies with the session that launched it, and after a wake a driver can meet `codex-rt is not running` before its runtime returns. Done when `continue` by lane, worker and step starts one successor with its wait, recorded model and current roster effort. Show both readers the cut time or last confirmed instant and last event. Retain read-back, require inspection before repeating uncertain work and refuse racing continuations.

**Account for sleep**

**Decision (A suspended step runs into a fixed retry limit)** · `dec:lanes:a-step-resumes-after-a-host-sleep-as-often-as-its-launching-loop-allows` **OPEN.** Decided on 16 November and not built: the fixed limit of three resumes after a measured suspend gap goes, no limit applies unless the launcher sets one, and `suspend_resumes` counts accepted attempts over the step's life, driver restarts included. Each resume still needs a newly measured gap, a child that exited without a result and awake budget left. Done when the driver and ``docs/spec/output.md`` carry no fixed limit.

**Problem (After a sleep my worker thinks its time is up)** · `prob:lanes:driver-tells-the-worker-its-awake-budget-after-a-suspend` **OPEN.** After an overnight sleep a review published half its scope as out of time after 492 s of awake wall, and two slice lanes stopped citing the elapsed wall, while the driver correctly subtracted the gap. Done when the driver tells the worker its remaining awake budget after a suspend gap, in the session or the step's environment.

**Stop or pause by name**

**Problem (I can stop a step only by killing it)** · `prob:lanes:a-lane-has-a-named-stop-a-pause-and-a-node-hold` **OPEN.** A correction two minutes into a host step costs a signal that reads `cause=driver-signal-SIGTERM` with no reason; a boxed round whose worker hung on its model connection after its work landed ran on to its attempt wall at four budgets, blocking the door's refresh. `pause` and `resume` close only launch admission. Test two launches side by side and a unit whose stop left descendants running. Done when a named stop records who, when, target and reason in a hold before signalling, tells the worker when it can, ends the process group and node-side children within a bound and leaves the thread resumable, for host steps and boxed rounds, with a turn-boundary pause designed alongside. Releasing the hold starts nothing.

**Correct a running step**

**Problem (I cannot correct a host step while it runs)** · `prob:lanes:host-step-letter-or-named-stop` **OPEN.** A correction two minutes in cost a signal, another step and another watch. A running host worker cannot send a notice either. Done when the worker can receive authenticated corrections between calls, acknowledge them and send notices without access to the loop’s own outbox.

**Explain a stopped step**

**Problem (A new driver cause can hide a known refusal)** · `prob:driver:child-errors-have-typed-kinds` **OPEN.** A report once showed `cause=driver-error` beside a classed `refusal=` token. 0.31.0 mended that line, but child results still carry `Err(String)` and the report picks cause and refusal partly by message prefix. Done when refusals, pool refusals, budget stops and driver failures are distinct kinds, the report chooses cause and token by kind, and a test shows an added cause arm cannot replace a known refusal.

**Problem (A step that died on the output limit reads only `FAILED`)** · `prob:lanes:codex-lane-report-carries-failure-reason` **OPEN.** A Codex step lost 2,623 s when one answer exceeded `max_output_tokens`; the report said `verdict=FAILED` and the `turn.failed` error stood only in `events.jsonl`, as for a content classifier. Usage limits and capacity already have names. Done when the report line carries the class of any `turn.failed` error beside the verdict.

**Problem (One failed patch ended a Codex step)** · `prob:lanes:codex-tool-error-does-not-end-turn` **OPEN.** A failed `apply_patch` context match inside a running turn ended the run as `runtime_failure` within 94 s, although the turn had neither completed nor failed, and the report named the earlier tool diagnostic instead of why the child stopped. Done when a tool error leaves its turn running, and a child that fails after one is reported by its exit status and last event rather than the tool diagnostic.

**Problem (My launch ends before the worker says anything)** · `prob:deploy:required-launch-input-named-in-notice` **OPEN.** A required input can be refused by the wrapper after dispatch. The deployment notice is settled. Done when an exercised wrapper refusal before the first session event reaches the loop as a named launch failure with a safe cause, distinct from a missing selector at preflight.

**Distinguish no work from success**

**Problem (An empty step can look successful)** · `prob:lanes:work-observed-in-run-report` **OPEN.** A refused command, an unwritable clone and an idle round can all end cleanly. Done when reports distinguish ‘work observed: none’ from observed effects and missing evidence, readers show the distinction and older reports remain readable.

**Problem (A step whose every command was refused reads as ok)** · `prob:driver:command-refusals-have-countable-events` **OPEN.** A step in which the sandbox refused every command ended `verdict=ok`, because the worker reported the fault and exited 0. With Claude the message was “Sandbox is required but failed to initialize”. Agy reports carry `denied_actions=N` since 0.31.0; Codex events have no stable refusal event and the Claude fixture is synthetic. Try the common report field ‘work observed: none’. Done when real Codex and Claude streams with refused tools are captured and each report counts refusals beside the verdict, or states that its backend cannot, without reading worker prose.

**Keep the selected effort**

**Problem (Codex warns that the effort override is deprecated)** · `prob:lanes:codex-effort-option` **OPEN.** Client 0.180.0 deprecates `-c model_reasoning_effort`. Dispatch and the probe now use `--effort`, and the driver separates stop warnings from the cause. Done when the pinned help and an observed run confirm the requested setting, dispatch, preview and agent runner agree on a supported setting, demonstrate the requested effort and refuse an unsupported selection instead of silently using low.

**Preview the next step** · waits for lane identity and roster

**Problem (I retype the thread and model to start the next step)** · `prob:lanes:step-by-worker-name` **OPEN.** One unconfirmed `thread ... not found` followed about 80 rounds and a thread record of about 120 MB. Done when naming the lane and worker previews the recorded run, thread and model, effort from the single estate roster and required declarations including signed-letter status and read-back instructions before dispatch.

**Separate machine load from failure**

**Problem (A pinned report expects wall=0s on a busy machine)** · `prob:lanes:subprocess-report-pins-normalize-real-clock-wall` **OPEN.** The Claude terminal reconstruction and Codex resume fixtures mix deliberate zeroes with measured times. Done when fixed-clock and untimed cases still check exact zero and only measured wall digits vary, with every other field checked.

**Problem (A few tests still fail because my machine is busy)** · `prob:gates:elapsed-time-assertions-are-censused-and-rewritten` **OPEN.** Most tests now wait for an event. These still decide by the clock: the transcript client's tests (reads of one second, watches of 150 and 300 ms, `STEWARD-TRANSCRIPT-FAILED … status=124`), two route tests that must end within 10 and 30 seconds, ``bounded.rs`` in `loop-home` (5 and 6 seconds), and the notification tests that expect one event per wait. One test compares an exact byte count, once read 31 more, and does not print them. Receive and wait-credit tests still share production clocks. Done when event-based checks still detect the faults, including successive notification batches through the service, and three complete runs pass under twice the processor load.

**Problem (A test hangs and I learn its name two hours later)** · `prob:build:mesons-cargo-suite-passes-libtests-slow-test-notices-through` **OPEN.** Run directly, `cargo test` says after a minute which test is still running. Under `meson test --suite cargo` that line stays hidden until the suite ends or its limit of 7,200 seconds is reached. Done when the notice `has been running for over 60 seconds` appears while the suite runs.

**On return** · automatic reply binding installed

**Recover ambiguous replies**

**Open Problem (A late or ambiguous reply has no recovery route)** · `open:lanes:designated-reply-recovery-for-pending-ambiguous-and-late-deliveries` **PARKED.** Once rounds bind a designated reply automatically, a reply still pending, two deliveries under one designation, or a reply arriving after settlement each need a route. Revisit when automatic designated binding is installed. Done when each case has a route designed from its custody state.

**On return** · report selection changes or failure recurs

**Recheck report identity**

**Record (A retirement rewrite changed zero reports instead of one)** · `rec:lanes:retired-report-rewrite-inode-test-red-once` **PARKED.** The inode reuse fixture once read changed 0 instead of 1. Revisit when the mismatch recurs or report selection changes. Done when the chosen suffix, inode and order explain the count and both generations survive.

### Start the right worker · `sec:toolsbacklog:start-the-right-worker`

We can widen unattended work once the intended worker gets the right rules, can edit the first checkout and cannot change the evidence we rely on.

**Redirect retired drivers**

**Problem (A retired driver still accepts old launches)** · `prob:lanes:retired-driver-names-successor` **OPEN.** Old launch forms still invoke `codex-lane` and `claude-lane`. Done when an obsolete installed entry refuses before starting a worker and directs the caller to `superloop driver-host`.

**Make the first checkout writable**

**Problem (A new clone's first step does nothing and reads ok)** · `prob:lanes:first-dispatch-into-a-new-clone-admits-its-git-directory-or-refuses` **OPEN.** A Codex step in a new lane clone cannot create Git's index lock because the clone's `.git` is not among the writable roots, stops with nothing done and reports exit 0 and `verdict=ok`; two false starts in one day. Try the common report field ‘work observed: none’. Done when the first dispatch into a new clone admits its Git directory or refuses by name.

**Problem (The check complains about a line that its own file tells me to add)** · `prob:homes:check-signin-home-admits-lane-clone-git-roots` **OPEN.** The generated ``config.toml`` says `writable_roots: add the lane clone's .git per dispatch`. When I do, `check-signin-home` reports `config-roots` as varied, and a real deviation looks the same. Entries for lanes that are long gone stay as well. Done when `.git` directories of clones below the loop's lanes directory are listed as expected, anything else is still reported, and the reconcile preview offers to drop project and root entries whose directory no longer exists.

**Check the instructions at launch**

**Problem (A host setting breaks resume in a box)** · `prob:lanes:client-offer-stays-with-host-launches` **OPEN.** In 0.37.0, adding ``--client-offer`` to ``driver_argv`` gives host workers the client’s own tools and skills. It also changes the plan for a boxed run. Its tools stay the same but resume fails at ``plan-read``. Done when a test adds the option between launch and resume, both host drivers receive it and a retained box resumes with its original arguments and tools.

**Problem (A Codex lane can run without its charter)** · `prob:lanes:a-codex-launch-checks-its-lane-homes-charter-link` **OPEN.** Preparing a Codex sign-in home links its `AGENTS.md` to the `--charter` path; moving the charter can leave a dangling link and a worker without instructions or warning. `check-signin-home --backend codex LOOP` names it under `missing`, but no launch runs that check. Decide refusal against report: a refusal stops work the day a path moves. Done when a Codex launch refuses or reports a home whose charter link does not reach a readable file.

**Problem (An unreadable Codex charter override could read as absent)** · `prob:homes:charter-observation-inspection-error-test` **OPEN.** When the metadata of a Codex `AGENTS.override.md` cannot be read, the charter observation records `override_present: null` with `override_error_kind`; no test reaches that arm, so a change that read the error as absence would report no override while one may steer the worker. Done when a test forces the inspection error and holds both fields.

**Problem (A usage error names the wrong option)** · `prob:lanes:codex-lane-typed-directory-refusal` **OPEN.** With two faults, `-t 0 -r S -d existing-relative prompt` is refused for `-t` but the message names `-d`, because the Codex driver re-parses its arguments to describe the directory. Done when argument parsing returns a typed directory refusal, as it does for the runs root, and the driver prints that one.

**Check the registered owner**

**Problem (Host launch reads an unchecked registry)** · `prob:homes:driver-host-checks-registry-custody` **OPEN.** The host entry trusts the selected registry before choosing the loop and runs root. Done when its owner and mode contract is explicit and a wrong-owner or wrong-mode registry is refused at that boundary, including the override route.

**Problem (A loop uid can overlap reserved worker ids)** · `prob:homes:registry-rejects-uid-ledger-overlap` **OPEN.** The loop registry accepted a loop uid inside another loop's reserved worker block; only the later estate-wide check refused it. Done when registering or reading such a row refuses at once, naming the uid and the block that holds it.

**Protect host evidence**

**Problem (A host worker can rewrite its own run record)** · `prob:lanes:host-run-evidence-needs-separate-custody` **OPEN.** In the direct host form the driver and its vendor child run as one identity and the Codex backend writes its last message into the run directory, so the run's evidence is not proof against the worker. Done when a synthetic host run measures which captured bytes the worker can change, and the report or guide says which fields a reader may trust.

**Prepare a Claude home safely**

**Problem (Claude preparation accepts a missing worker key)** · `prob:homes:claude-home-preparation-checks-worker-identity` **OPEN.** Claude home preparation succeeds when the worker key that its ssh stanza names is missing, while Codex preparation refuses that absence, so the first node call fails instead. Done when Claude preparation refuses or reports a missing worker identity file by path, as Codex does.

**Open Question (Who supplies a new Claude home’s missing settings?)** · `open:homes:claude-lane-settings-creation-owner` **OPEN.** Ordinary host runs supply their own temporary directory. Reconciliation applies missing Read rules. My first review lane asked approval for every shell call beyond plain reads. Done when creation sets the policy for automatic approval of sandboxed shell calls and the default permission mode or names who supplies them.

**Problem (The Claude settings byte editor has no exact insertion test)** · `prob:homes:claude-settings-preserves-surrounding-json` **OPEN.** The lane guide says Claude home preparation adds missing entries while preserving the surrounding JSON text, but no test compares bytes after an insertion; the final parse checks only validity, so a reformatted owner file would pass unseen. Done when a case table inserts into owner files that differ in spacing, member order and nesting and asserts every byte outside the insertion unchanged.

**Problem (The Claude sign-in paragraph sits under the Codex route)** · `prob:homes:claude-signin-paragraph-placement` **OPEN.** In the lane guide the Claude home preparation sentences stand inside the Codex sign-in source procedure ``alg:superlooplane:sign-in-source-preparation``, so a reader looking for the Claude route reads Codex rules. Done when the Claude account has its own paragraph and the labelled procedure keeps its meaning.

**Open Problem (The Claude home move's live-driver scan cannot read a desktop host's process environments)** · `open:homes:claude-home-scan-process-evidence` **OPEN.** Before a Claude home or pool move, the scan reads every owner-uid process environment; when some are unreadable it guesses from their command lines, misses carriers under other uids and counts bridges falsely. Done when the scan rests on recorded evidence, such as the run record's driver pid or the home's lock, and a read-only command answers whether a home is carried.

**Measure worker access**

**Problem (A sandbox mode's real effect is unmeasured)** · `prob:lanes:sandbox-mapping-effects-unmeasured` **OPEN.** Agy 1.6.1 `workspace-write` let shell commands write in the working root but refused file-tool writes there (`denied_actions=[write_file]`), a measured deviation. Codex and Claude in each ordinary mode, Agy's scratch roots (`agy-tmp`, `agy-runtime`), `danger-full-access`, network effects and the shell umask after the 0077 change are unmeasured. Done when dated attempted-action records cover every declared writable root of each backend mode, as the generic evidence requirement asks.

**Problem (A preview shows another loop's command)** · `prob:lanes:best-of-preview-hides-peer-command-line` **OPEN.** The Codex best-of form printed a running driver's whole command line while explaining that it passed over another loop's process. Done when a preview names only the reason for its choice and no argument of another loop's process.

**Problem (A Codex worker may load tool servers its launch never chose)** · `prob:lanes:codex-driver-records-and-bounds-session-tools` **OPEN.** The Claude driver can turn off account plugin sync, connectors and configured tool servers and records what loaded; the Codex driver takes the home's defaults and leaves no record of what a session loaded. Done when the Codex driver records each session's loaded tools and keeps out what the launch did not choose where Codex permits, and an offered but unused tool is reported without counting as contamination.

**Claim (Can account plugins reach a Claude worker?)** · `claim:lanes:a-claude-worker-session-loads-no-account-plugin` **OPEN.** The driver turns off plugin sync, connectors and configured tool servers. One measured session fell from 32 tools to 24, but no worker session on an account carrying a synced plugin has been read. Done when such a session's start record lists none of the plugin's tools or skills, or the driver records what it could not turn off.

**Render instructions once**

**Problem (the orchestrator hook injects every missed rulebook render instead of one render and a notice)** · `prob:hooks:hook-injects-one-render-per-start` **OPEN.** After a 17-hour absence one session start received two full rulebook renders, the one before and the one after a change, instead of one render and the change notice. Done when a start after any number of missed changes injects the current render once and leaves the change to the snapshot diff notice, with a test for two missed renders.

**Problem (A subagent receives the full rulebook after compaction)** · `prob:hooks:session-start-hook-skips-subagent-contexts` **OPEN.** A review subagent that compacts receives the whole orchestration rulebook, about 9.5 KB, through `SessionStart:compact`, because the hook's guard looks for a truthy `agent_id` or a `/subagents/` transcript path and the compaction input apparently carries neither. Done when the compaction-time input is measured and the guard refuses it, or the measurement shows the harness hands the parent's input and an upstream report is filed.

**Problem (Three spec-authority hook fixtures carry an expected stdout no test compares)** · `prob:hooks:spec-fixture-stdout-unchecked` **OPEN.** The orchestrator hook fixtures ``spec-nonstring-source.json``, ``spec-nonstring-cwd.json`` and ``spec-nonstring-prompt.json`` record the bytes the hook must print, but their tests check only status and state, so a wrong injection for those inputs would pass unseen. Done when both tests compare stdout with `expected_stdout`.

**Preserve heartbeat choices**

**Problem (A message changes whether a wakeup counts as prompted)** · `prob:hooks:wakeup-authorization-across-a-message` **OPEN.** In `session-core`, reconcile prompt authorization across a message arriving between Stop feedback and a `schedule` call. PreToolUse can admit the call using the outstanding prompt marker while Stop treats the same call as unprompted after the message starts a new turn. Done when a test sends a prompt, a message and a timer request through both hooks and both agree when authorization expires.

**Problem (heartbeat guard: a paused loop's OFF state does not survive a compaction)** · `prob:hooks:heartbeat-off-does-not-survive-compaction` **OPEN.** `superloop heartbeat off` run from another directory removes a flag the hooks never read, because the toggle keys it by the shell's working directory while the hooks key it by the payload's, so a paused loop's stale wakeup still fires; and the OFF warning's text invites an `on` from that stale tick. Done when the toggle prints the hooks' key when it differs or takes an explicit root, and the OFF warning no longer invites re-arming.

**Problem (I see no warning before compaction)** · `prob:hooks:heartbeat-guard-reports-the-context-headroom-at-every-stop` **OPEN.** A session sees nothing of its context use until the harness compacts it, often before its handoff is written. Done when every stop prints `used X of Y context` from the transcript's last usage record and a capacity the loop stores per model with date and source, adds `approaching limit, please ensure you are prepared` under 100k tokens of space, prints `capacity not configured` while no figure exists, and stays within the stop's timeout.

**Explain a sandboxed preview**

**Problem (A launch preview inside the desktop sandbox says the door's directory moved)** · `prob:door:door-generation-check-names-a-namespaced-caller` **OPEN.** A preview refused in two milliseconds with `registered socket directory differs from generation`; nothing had moved: inside the application's user namespace the directory's group reads as the loop's own id, so it differs from the recorded host group. Done when the check reads the caller's uid map first and, inside a user namespace, says so and names the host route.

**On return** · signed-letter activation

**Verify incoming letters**

**Problem (Which worker letters have verified signatures?)** · `prob:lanes:a-worker-reads-its-superloops-letters-only-under-a-good-signature` **PARKED.** Signed letters cannot be used until the verified reader, single-key verifier home and activation switch ship together. Revisit at activation. Done when the verifier and activation route land with distinct statuses for a broken home, an unusable key and an expired signature, and a signed letter is read through real delivery into a resumed round.

### Publish what was reviewed · `sec:toolsbacklog:publish-what-was-reviewed`

We’re finished when the reviewer and installer can verify the same change and a stopped publication can reach every remaining destination.

**Save the last report**

**Problem (The last step has no filed report)** · `prob:lanes:final-step-report-file-written-at-step-end` **OPEN.** After RUN-REPORT the current last-message.txt stays at the run root until the next step. A closing message once overwrote another report. Done when the loop can read the last step’s own named report at completion without another launch, without worker access to its outbox and without overwriting an earlier report.

**Rehearse the host release**

**Problem (Is my private Claude source empty before I upgrade?)** · `prob:superlooplane:preview-private-claude-source` **OPEN.** The upgrade requires an empty private source. A missed migration can leave dispatch refusing `claude-pool-member-absent`. Done when a read-only preview distinguishes empty, populated and unverifiable sources for each loop without revealing credentials and tells the installer when to stop.

**Problem (Will a limited series resume on the same model?)** · `prob:superlooplane:series-after-usage-stop` **OPEN.** A `-m series:NAME` step records the literal model it chose, and the dispatch contract ends at the usage stop; nothing shows a resume after the catalogue changes or after a sign-in switch. Done when a test resumes a limited series step after a catalogue change and the guide says the saved literal holds until `-m change:MODEL`.

**Problem (The repin apply exited silently with nothing changed)** · `prob:lanes:the-repin-preview-prints-its-digest-once-and-refuses-a-malformed-one-by-name` **OPEN.** `launch LOOP RUN --repin-door --dry-run` prints `preview_sha256` twice, so a script that greps it passed two digests to `--expect-digest`, and the apply exited silently with nothing changed. Done when the preview prints its digest once and a malformed `--expect-digest` is refused by name with its remedy.

**Problem (I interrupt a cut and its checker keeps running)** · `prob:pack:cut-forwards-termination-to-the-linter-group` **OPEN.** The checker runs in a separate process group. Its 120-second limit depends on the cut remaining alive. Done when interrupting or terminating a cut during a hung check leaves no checker or descendant running and the timeout case still collects both streams.

**Review the same revision**

**Problem (I copy reports, diffs and branches between checkouts by hand)** · `prob:lanes:review-papers-by-revision` **OPEN.** Moving papers by hand can leave the reviewer on a different revision. Done when worker and reviewer can find the same papers and pinned revision in separate checkouts even after another push.

**Choose checks for each change** · waits for product owner

**Problem (I change two sentences and have to run every suite)** · `prob:docs:the-verification-section-follows-the-testing-principle` **OPEN.** The guide asks each change to report all workspace tests, and a change of prose to run the census, lint and release suites. A filtered run once missed a failure in the touched package. Which checks must a landing pass, and which must a deploy pass? Done when the product owner decides and the guide distinguishes author, landing and deployment checks for prose, declarations, a package and a changed record, including how to establish an unrelated base failure.

**Problem (A one-line documentation change waits half an hour for the whole check)** · `prob:gates:gate-batteries-are-profiled-and-sized-to-the-change-class` **OPEN.** The whole check took 23 to 32 minutes on a shared 30-processor machine, and a red code test stops a pure text change. Known savings: build the lane test program once instead of twice (185 seconds), leave the public cut out for documents (115), and shorten tests that wait out real deadlines, such as the referral test's nine seconds of disk writes. Which checks a kind of change needs is decided in (`prob:docs:the-verification-section-follows-the-testing-principle`). Done when one command picks those checks from the changed files, a documents-only change is checked in under five minutes, and the time of the complete check is written down again after the savings.

**Problem (I cannot tell whether a red test is mine or an accepted one)** · `prob:gates:recorded-failures-have-a-readable-home` **OPEN.** The full check allows about fifteen known failures whose names are absent from the tree. Mail publication tests can need a second group. `runner_group_restart_reaps_roster_run` can report `replacement skipped TERM forwarding` for an unknown reason. Done when the tree lists each accepted failure with its cause and the condition under which it leaves, the check compares names and messages with that list, and the gateway case is either explained or repaired.

**Problem (A wrapper change passed its own tests but failed the shell harness)** · `prob:docs:branch-checks-affected-shell-callers` **OPEN.** A copied priority shell fell behind the program in December. Done when the guide directs a branch author changing arguments or output to the relevant shell and contract checks before handoff and the product constant points back to its fixture.

**Publish the reviewed change** · waits for review handoff and gate policy

**Problem (A release can go out with a signature that nobody can verify)** · `prob:pack:release-verifies-the-signatures-it-publishes` **OPEN.** `superloop-pack release` compares what was signed with its preview, but never verifies the signature. A signing program that answers success and returns rubbish leaves a rubbish signature in the merge commit; for the tag, a first line `-----BEGIN PGP SIGNATURE-----` is enough. Only the maintainer's own check before the push would notice. Done when the command runs `git verify-commit` and `git verify-tag` on the new objects before it moves any branch and refuses as `signing` with nothing changed, and tests show this for a rubbish commit signature, a tag missing its signature block, a rubbish tag signature and a tag that points to another commit.

**Problem (I install a release and nothing checks who signed it)** · `prob:build:installation-verifies-release-tag-signature` **OPEN.** With `-Drelease_tag` the build checks that the tag is the clean checkout. It does not check the signature or the key, and neither does `superloop-install`. The rule (`rule:deployment:tag-before-install`) leaves that to the person who installs, so an unsigned tag or one signed with another key installs like any other. Done when the installer names the expected publishing key once, and configuration and `superloop-install` refuse an unsigned tag, a damaged signature and another key by name before anything is built or changed.

**Problem (I mistyped a commit while preparing publication)** · `prob:pack:publish-reviewed-revision` **OPEN.** Copying publication commands by hand can change the revision or destination. Done when one approved operation checks the reviewed commit, tree and patch, publishes to the required destinations and shows where to continue after an interruption.

**Check the installed package**

**Problem (After an install I cannot ask whether everything arrived)** · `prob:build:the-installer-reads-an-installed-inventory-back-against-its-frozen-one` **OPEN.** `superloop-install inventory` lists a staged release with digests and modes. To see that the installed files match, I write a shell loop; the last time it compared 103 files. Done when one read-only command takes that inventory and a prefix, names every missing, changed or wrongly set file, and ends with status 0 only if there is none.

**Problem (I package the tools: the licence is missing and the build wants the network)** · `prob:build:native-meson-install` **OPEN.** `meson install --destdir` gives me the programs without `LICENSE-CODE`, `LICENSE-DOCS` or any notice of the libraries that are compiled in. A build without network has not been shown. Done when the staged tree carries both licences and the notices of the linked crates in the documentation directory, and configure, build and the default tests pass with the network off and the crates supplied from a directory.

**Problem (An error message sends me to a page that is not installed)** · `prob:build:tools-documentation-installs-under-the-package-doc-root` **OPEN.** When a loop's keyring is missing, the refusal `gpg-keyring-absent` ends with `see …/doc/superloop-tools/packages/loop-home/README.md`. The install brings the specifications, changelog and their `INDEX.md` under `share/superloop-tools/docs`, but no package README, so on a fresh machine that file does not exist; it is about not losing a signing key. Done when the install places the README, the changelog, the specifications and every package's documents under `share/doc/superloop-tools` with an index, removed documents disappear with the next release, the install check rejects an orphan page, and every path named in a message exists in a staged install.

**Problem (Where are the installed pages and which release supplied this one?)** · `prob:build:installed-page-index-and-provenance` **OPEN.** On 2026-12-29 at `24445d21`, Meson installed the tools’ specifications and `superloop-install` could record the source of a copy. Neither gave other repositories a common way to list their pages with their sources. This takes up the index in ``prob:build:installer-tree-targets-and-index-writer``. The narrower item (`prob:build:tools-documentation-installs-under-the-package-doc-root`) covers the tools’ own pages. The writer and the tools’ `INDEX.md` are built. The generic repository still needs to connect its rendered pages. Let one declaration name the generated pages and order their producers before the index. Measure the tree state again at build time to catch edits after configuration. Done when superloop-tools and the generic orchestration repository each choose a directory, the same writer links from `INDEX.md` to each native page there once with its source path, names the repository, release, full commit and tree state, and `sha256sum` of an altered page differs from its row.

**Problem (The build asks for Git and a home directory)** · `prob:build:stage-verified-export` **OPEN.** On 2026-12-29 at `24445d21`, I could supply a commit to `build-sync`, but the tools’ Meson setup looked for Git and `superloop-install` read `HOME` even for an absolute root. Absolute map roots now work without `HOME`. Done when the tools guide shows how I can check an export against the signed tag, use the tools without Git or `HOME` to produce labels and their build record and stage them under a chosen prefix in `DESTDIR`, verify the label digest, source commit and installed modes, repeat the install with the same inventory and see who sets ownership.

**Avoid needless repins**

**Problem (Every run must repin after an unrelated launcher change)** · `prob:lanes:the-door-stub-keeps-its-bytes-when-only-the-launcher-changes` **OPEN.** A release that touched only the launcher's settlement code changed the installed bytes of the door stub and the vendor proxy, so every run pinned to the stub needed a repin at the next door refresh. Done when the stub builds from its own sources and keeps its digest when they do not change.

**Problem (A door update repins runs that are finished)** · `prob:lanes:installer-repin-unmeasured-list-scope` **OPEN.** One door update listed eleven runs to repin, seven of them finished or retired, and the door was down eleven seconds instead of three; a blocked preview always shows an empty list, and a measurement refusal other than two kinds stops the install without naming its run. Done when the list holds only runs that can resume, against each run's own pin, and every refusal names its run.

**Open Problem (A release that only changes the number still costs every loop a step)** · `open:build:a-release-is-light-enough-to-follow-every-deploy` **OPEN.** The version is part of every program, so every file changes. The proxy record of each installation and the door record of each loop must then be renewed. Done when one command makes the version change across the workspace, a release that leaves a program's behaviour alone asks nothing of a running loop, and the notes of a release point to the one list of steps instead of repeating it.

**On return** · the last map caller moves

**Retire the old installer**

**Problem (Which installations still need the map installer?)** · `prob:build:retire-map-installation-after-last-caller` **PARKED.** Some installations still use the map installer and check that repeating an install changes nothing. Revisit when the last map caller moves. Done when the replacement owns setup and the obsolete route is retired.

### Share accounts safely · `sec:toolsbacklog:share-accounts-safely`

We can add loops when renewal, missed delivery and a safe return work on the host. Boxes and the door need their own trial.

**Exclude competing renewals**

**Problem (A second renewal can log a Codex account out)** · `prob:homes:codex-renewal-has-one-owner` **OPEN.** A host client can renew beside the helper or door before enrolment. Until enrolment keep renewers apart and do not log in during a renewal. Done when the guide covers this interval, a login cannot race renewal, and a supervised rotation or revocation shows one renewal owner and a clear recovery route.

**Problem (A door stop or time limit can lose an in-flight renewal answer)** · `prob:superlooplane:door-stop-can-cut-renewal` **OPEN.** In the 0.35.0 candidate on 2026-12-28, a stop or the call's time limit during the door's curl request can end curl after the vendor has spent the old token but before its answer arrives. Done when the door lets an entered renewal finish within its own bounded request time, saves a complete answer before honouring the stop of publication, and tests a stop while the request is open.

**Finish an import across renewal**

**Problem (A renewal can wedge import completion or a repeated return)** · `prob:superlooplane:import-completion-records-initialization` **OPEN.** The completion check compares the original stamp even after renewal. Done when initialization is recorded before activation and renewal between a stopped return and its retry cannot prevent safe completion.

**Keep unproved routes stopped**

**Problem (A restart can reopen an unproved sign-in route)** · `prob:homes:codex-host-only-route-hold` **ACTIVE.** A paused service can restart and a fresh login would undo enrolment. Done when ordinary box starts and door calls for a host-only enrolment refuse even after boot or resume with ‘The shared sign-in is proven for the host only. Do not log in.’ until both supervised proofs pass.

**Protect the first login**

**Problem (Two members can name one Codex account)** · `prob:homes:codex-first-login-account-collision` **OPEN.** The first login establishes account identity. Done when a second name for the same account is reported at login before publication without exposing secrets.

**Problem (The login client can outlive the staging lock)** · `prob:homes:codex-client-staging-lock` **OPEN.** If the parent exits during login another caller could reuse staging. Done when the client also holds the lock and an interrupted parent cannot admit another writer until the client exits.

**Prove shared access on one host**

**Problem (I have to hand back work when an account reaches its limit)** · `prob:homes:codex-shared-source-pilot` **ACTIVE.** A shared sign-in needs one renewal service and a safe return to local custody. Keep the keeper’s login template. Done when enforced route holds, safe staging and custody approval precede enrolment, host start, resume and return work, delivery is withheld throughout five days and the same earlier issue time is verified before and after the late step without fallback. Require immediate and late success, restored delivery on every exit, one renewal by timer alone, one failed run reaching the operations inbox and an isolated second enrolment with start, resume and shared renewal before wider use.

**Question (Does Codex renew through its own program as Claude does?)** · `q:box:codex-adapter-moves-to-the-owner-program-refresh` **OPEN.** The Codex adapter keeps its own HTTP refresh exchange, while Claude's renewal runs the vendor's program in the owner helper; the two vendors refresh differently, and the exchange is protocol code the tools keep or retire. Decide at account enrolment for the shared Codex sign-in. Done when decided and the adapter follows.

**Problem (A new loop's first Codex sign-in is placed by hand)** · `prob:homes:first-codex-signin-placement-form` **OPEN.** The copy-in form replaces a failing sign-in but refuses a missing one, leaving first placement to the operator. Done when a placement form tells first enrolment from replacement and places the first sign-in in custody.

**Problem (A loop cannot say in one line whether its vendor answers)** · `prob:homes:vendor-sign-in-probe-is-an-installed-command` **OPEN.** A driver can refuse a missing setting before it reaches the vendor, so its refusal cannot establish vendor availability. Done when one installed command, used by loops and operations alike, probes the caller's own vendor home with closed input and prints a class (usable, limit, authorisation, other) and a wall, never content.

**See and switch accounts** · waits for pilot for shared switching

**Problem (I infer a loop’s account from the vendor’s retry time)** · `prob:homes:codex-account-view-and-switch` **OPEN.** At a usage limit I cannot see which permitted account a loop uses or how to move it. Done when operations can see the binding without reading sign-in bytes, check availability and make an authorized change with the next dispatch showing its result.

**Problem (Operators mistake the Codex usage table for a gate)** · `prob:superlooplane:codex-allowance-reading` **OPEN.** Guides and usage text call the windows `pool-state --backend codex LOOP` shows by several names, which hide that they only display usage while the Claude pool's readings refuse dispatch. Done when one term names the Codex reading across guides and usage, apart from the Claude gate.

**Problem (A step starts with the account nearly spent)** · `prob:lanes:prelaunch-usage-window-is-visible` **OPEN.** Drivers do not show the remaining allowance before launch, so a step cannot stop at a clean boundary before the limit. A wave of reviews can use a shared weekly allowance. `pool-state --backend codex LOOP` shows only windows saved by earlier steps. Done when a launch reports the allowance, its reset and the reading's age, distinguishes expired observations and reports the change since the preceding step where comparable, and warns or refuses by name below a chosen threshold.

**Problem (My first dispatch after a host sign-in change sees the previous account at 0.95)** · `prob:lanes:pool-reading-binds-to-the-sign-in-it-was-observed-on` **OPEN.** Private selection binds a usage reading to a member. An ordinary host can still read a home-wide lane-pool.json without that selection. Done when switching accounts outside private custody cannot block the new account on the previous reading and renewal of the same account preserves a valid reading.

**Problem (Homes on one account spend past the threshold)** · `prob:lanes:the-pool-guard-reads-the-newest-reading-of-the-shared-pool` **OPEN.** Each home refuses only on its own last reading, so another home on the same account can dispatch on a stale record after a refusal; work outside the driver, such as a session's subagents, is not seen at all. Decide at account enrolment which reading governs. Done when every driver reads the newest reading for its account before dispatch, and the guide says what work it cannot see.

**Problem (How do I switch Claude accounts on the host?)** · `prob:homes:a-claude-home-holds-a-pool-of-sign-ins-with-a-switch` **OPEN.** The pool commands cover private custody. The separate host walk can leave probe records behind. Done when the supported host route is stated, switching keeps the correct reading with each account, and any required probe cleans up or retains at most one record per loop.

**Protect a busy member**

**Problem (A lease expires during a live provider call)** · `prob:superlooplane:expired-lease-checks-liveness` **OPEN.** Expiry alone can displace the holder. Done when independent liveness protects a long call and expiry can release a dead holder before the gate opens.

**Problem (A queued placement blocks an unaffected active member)** · `prob:superlooplane:pending-placement-defers-selection` **OPEN.** A pending place or retire can stop an authority read. Done when an unaffected active source still passes its check, queued selection is deferred and the remedy names the member.

**Problem (An exercise can read an unsettled pool selection)** · `prob:superlooplane:exercise-snapshot-checks-pool-selection` **OPEN.** The snapshot can bypass the selected-authority check. Done when the real exercise path enforces the same pool settlement check before the boxed gate opens.

**Return a private account safely**

**Problem (A return stopped early can only be finished)** · `prob:superlooplane:reopen-clears-unmoved-return-without-journal` **OPEN.** A stop after the returning record is written but before the host journal exists leaves a return that `--reopen` cannot clear, so the only way on is to complete the return. Done when no member has moved, no host journal exists and `--reopen` clears the returning record under the same custody checks, a moved member or a present journal still takes return recovery, and the stopped boundary and both outcomes are tested.

**Problem (After a return the host sees no usage reading)** · `prob:superlooplane:claude-return-reading-race` **OPEN.** A private run already live when a return begins can finish after the host readings are restored and write a schema-two reading into the returned host home, which the host reader then treats as unavailable; the sign-in itself is unaffected. Done when the return refuses while a private run lives, or suppresses its reading writer under the reading lock, with the host run-evidence owner named.

**Problem (A retired sign-in's usage reading stays behind)** · `prob:superlooplane:retired-member-host-reading-remains` **OPEN.** After a return, retiring a pool member leaves its old usage reading in the host home, where a reader can take it for a live member's. Done when the settled retire removes that reading under the pool-reading lock, keeping the others and the return journal, tested in a returned home and across a restart at the retirement boundary.

**On return** · private rollback released

**Retire the temporary return route**

**Problem (The first loop still has an exceptional return route)** · `prob:superlooplane:end-first-loop-host-return` **PARKED.** The command that returns the first loop's Claude sign-ins from private custody to the host is an exception to private credential custody, bounded to one first move. Revisit when a release installs a private rollback. Done when that release removes the host-return command and its first-move bound for every loop, a returned host source counts as a custody finding, and the first-move claim is kept as history.

**On return** · second import after return

**Reset a returned account**

**Problem (A loop that returned its sign-ins cannot move them again)** · `prob:superlooplane:claude-return-reset` **PARKED.** A completed return leaves the import journal and the private selection, intent and initialization records, so a second move refuses a new digest. Revisit when a returned loop needs a second import. Done when a reviewed reset archives the settled records under their custody and locks, proves every member is back on the host with no return pending, and admits another import.

**On return** · layout, host proof and supervised exception

**Try shared access inside a box**

**Problem (Can a box or the door use the shared Codex sign-in?)** · `prob:box:codex-shared-source-in-boxes` **PARKED.** The shared sign-in is still on trial on the host. That trial covers neither boxes nor door calls. Revisit when a supervised node trial is available. Done when one supervised boxed round and one door call work with expiring access, survive a missed delivery, and the return is rehearsed on both routes.

### Keep requests fast · `sec:toolsbacklog:keep-requests-fast`

We stop when familiar requests still meet the time limits with ten times the history and each caller can tell what happened.

**Read only the requested records**

**Problem (Every request command gets slower as the history grows)** · `prob:door:a-request-commands-work-follows-its-change-and-not-the-collections-size` **ACTIVE.** One label took 53 s, including 46 s waiting for the lock. A wait read the journal about 185 times in three minutes. Convert a near-limit permission journal with audit evidence intact. Compare fixed work at tenfold unrelated history. Include both peer-refresh orders, a build log identifying the probe and compaction after a retained reader releases its view. Done when all ordinary callers use addressed reads and serialized commits after conversion, the helper refuses a write beyond the caller’s door or gateway scope, the helper and all consumers switch together, and each change updates only its request and affected run, shape, learned summaries and counters while retaining evidence.

**Problem (The store's later cuts can widen who reads a run's requests)** · `prob:docs:serial-readership-cuts-and-witnesses` **OPEN.** The door's run answer keeps door-only rows and the gateway's answer its own selection, but cuts B, C1 and D of the serial design only point back to the earlier cut; the distinct-identity witness needs the ignored privileged test form or a test identity hook; and a citation of the policy export claims more privacy than that export gives. Done when each cut states its restriction, the witness runs, and the citation says only what the export supports.

**Problem (A store engine update could strand existing records)** · `prob:requeststore:engine-update-opens-existing-stores` **OPEN.** Tests reopen only stores written by the same engine version. An update could pass and still fail on older files. Done when the candidate opens a store written by 5.0.0, recovers committed records after the writer is killed and meets the read bounds, and the workspace asks for `redb = "5"`.

**Problem (One addressed rows answer can be any size)** · `prob:requeststore:addressed-rows-answer-has-byte-bound` **OPEN.** A page is bounded to 256 rows and about one mebibyte, but an addressed `rows` answer has no byte bound, so 256 complete records with bodies and results can arrive in one answer. Done when the answer has a byte bound and a test shows its refusal.

**Problem (Service changes can be staged against stale evidence)** · `prob:door:checked-service-contribution-staging` **OPEN.** Four command forms now reach the owner. Done when the owner derives the changed record and contributions from checked rows and history in one atomic write, refuses a wrong source, target or changed observation and covers missing, extra and duplicate members, nullable claims on both row kinds, all final-write values and the three checked reply associations before enabling staging.

**Problem (A review answer reads every event of its request)** · `prob:requeststore:review-answer-reads-only-review-events` **OPEN.** In the unreleased store, ten non-review events add ten history reads to review and adjudication although the answer includes only reviews. The fixture described in ``docs/design/request-store-serial.md`` measures one extra read per event. `review_ids` gives each review's ordinal but mutation has no checked bounded enumeration of that request's bindings. Done when the engine can enumerate that prefix and the owner reads only review events, with one more review adding one read and ten other events adding none.

**Problem (A caller's mistake is reported as a damaged store)** · `prob:requeststore:stored-faults-keep-provenance` **OPEN.** `append_history` reports integrity both for a missing committed tip and for a supplied row that skips an ordinal; `check_current_references` reports integrity for a batch row naming a payload the batch never added, a caller conflict; and `review_binding` reports conflict for committed history that is missing, a stored fault. Done when each path reports where the fault arose and a test covers the review-binding case.

**Problem (A crashed verdict-lock recovery leaves a claim file)** · `prob:permissiontriage:reap-verdict-lock-claims` **OPEN.** The orphan reaper recognizes only `escalations.lock.steal.*`; a crash during `verdicts.lock` recovery can leave claim files. Done when the existing reaper recognizes and safely cleans the verdict-lock claim names under the same custody rules.

**Problem (Activate the addressed hook without losing escalation or recovery)** · `prob:permissiontriage:activate-addressed-hook` **OPEN.** The prepared route has no installed helper authentication constructor, its helper root is still supplied by the test caller, worker and estate escalations have no authorized addressed filing path, and a denied hook has no operation-outcome recovery handle. A use with changed rubric digests can return a plain conflict after consumption. Done when activation verifies a use's derived operation identity from its checked document and scope, authenticates the helper in its transport type, obtains its root from its own registration, files both escalation scopes under their proper custody, and joins a denied tool use to its operation outcome for reconciliation. The transport must stop at the hook's deadline, read at most one byte past the cap and pass the remaining time to the helper. Measure the installed use path without debug assertions and decide a physical-read limit. The permission-triage guide describes these conditions and (`prob:requeststore:release-writable-open-read-bound`) tracks the read bound. Keep installed selection closed until they hold.

**Problem (A writable store open reads allocator state that grows with the store)** · `prob:requeststore:release-writable-open-read-bound` **OPEN.** With debug assertions off, a prepared helper's writable open read 11 times and 25,554 bytes beside no unrelated events, and 11 times and 37,842 bytes beside 100,000 unrelated events; one saved allocator-state tree read grew from 4 KiB to 16 KiB. Addressed row counts alone do not bound this physical read. Done when a release-profile test counts the open's physical reads without a clock, a justified byte bound is stated and met as unrelated history grows, or an owner that keeps the store open removes the per-call cost.

**Problem (The request-store census points to the wrong function)** · `prob:docs:request-store-census-locators-follow-source` **OPEN.** Two edits required locator repairs. Done when the design locates the actual caller by a stable symbol or detects stale references as the source moves.

**Problem (A storage operation silently inherits a collection size limit)** · `prob:build:shared-cli-boundary-discrepancies` **OPEN.** The shared transaction reader uses COLLECTION_STORAGE_CAP (64 MiB). The publication reader also calls it. The working-directory and panic findings were repaired in December. Done when the storage contract or each caller makes the limit explicit and a reader can tell which policy refused a large record.

**Explain a failed judgement**

**Question (Does `superloop command judge` publish its own Codex projection?)** · `q:door:judge-publishes-its-own-projection` **OPEN.** `superloop command judge` publishes no access-only projection, so its agent misses use the door's last one and refer once that has expired. Decide whether the judge gains an owner publication, routes its misses through the door, or keeps the stated limit; ask operations first whether any loop relies on it. Done when decided and the guide says which.

**Problem (A door credential failure tells the owner to log in for nothing)** · `prob:door:door-agent-credential-refusals-keep-their-cause` **OPEN.** The receiver's own reason is dropped, so a session sees only `receiver refused`; with under one millisecond left the owner passes zero and the receiver's timer is switched off instead of reading as expired; and every unmapped error, clock and custody faults included, becomes `door-agent-owner-credential-unavailable` with the remedy to log in again. Done when the receiver's reason reaches the evidence, no remaining time reads as expired, and only an authority fault names the login remedy.

**Problem (A door's agent fails and nobody hears)** · `prob:door:door-reports-an-agent-that-cannot-answer` **OPEN.** A door whose agent cannot answer refers every agent-judged request without telling its loop. Learned requests can mask the failure while new requests wait for an unreachable model. Since 0.8.0 unusable authority refers before the vendor starts. Done when the door keeps a readiness state its loop can read, suppresses repeated failing starts, and a triage that cannot reach its model refuses at once naming the vendor exit even on empty output or a reserved model_providers entry.

**Problem (A door verdict can arrive without a completed turn)** · `prob:door:entered-agent-runner-reads-the-answer-the-vendor-gave` **OPEN.** The runner can accept an agent message without a turn completion. Check the actual client arguments, including --disable, safe refusal evidence and older client behaviour. Done when the answer contract states which endings are admissible and replay of real client output covers a missing turn, reasoning before notices, an unknown or non-string event kind and notice overflow.

**Problem (A vendor refusal says why but not where)** · `prob:door:triage-vendor-verdict-names-the-failing-component` **OPEN.** Direct triage's vendor admission reports why a program was refused and drops the component of its path that failed, so an operator cannot tell where to look. Done when the verdict names the failing component.

**Problem (A stopped door judgement can lose its result or leave the vendor running)** · `prob:door:agent-cancellation-covers-every-first-signal-window` **OPEN.** The agent runner guards its cleanup against a second signal, but a first signal during normal cleanup, before the vendor's handle exists, during error cleanup or after an early return is not covered. Done when the existing runner handles all four windows, keeps the original result through cleanup, and a test shows each.

**Define what the door may decide** · waits for policy owner

**Open Question (Can a request's words instruct the door's agent?)** · `open:door:whether-the-door-agent-input-frames-request-words-as-untrusted` **OPEN.** Permission triage wraps requester text in nonce-delimited untrusted blocks, while the door's agent input puts the request's words in the same object as the instruction and the rubric, on the legacy and the workspace route alike; for compute and workspace commands the words are the requester's own. Done when the door's agent input frames requester text as permission triage does on every route, or the reason it need not is recorded beside the agent input's contract.

**Decision (A grammar miss can be mistaken for a denial)** · `dec:door:a-grammar-miss-escalates-and-never-blocks` **OPEN.** A command the grammar does not recognise goes to the triage agent and then to a referral; only a published deny entry refuses. Under allow a miss runs at once and is judged alongside; under audit and enforce it waits for judgement. The workspace route follows this since 0.13.0. Done when the execute-command guide states the decision and (`prob:door:each-refusal-before-judgement-protects-a-loop-the-host-or-the-record`) has closed every place where a miss still refuses.

**Decision (Who prepares a command’s workspace?)** · `dec:door:the-door-validates-the-workspace-path-and-not-the-workspace` **OPEN.** The superloop states a lane worker's workspace path on the compute node and places in it what the work needs; the door checks that a compute command stays within that path, may require an order such as a clean before a build, and does not clean, clone, reset or provision. Done when the execute-command guide states the decision and the placer review, W3b, W4, D3 and W5 are closed or declined.

**Switch the command route** · waits for addressed store

**Problem (The triage agent is asked whether a request is the run's own without being told the run)** · `prob:door:d3-door-caller-switch` **OPEN.** A fetch of the run's own mirror and many ordinary commands are referred because the agent's input holds the request's words, class and rubric but not the run, its registered mirror or the command's bound; a push naming another ref is refused with nothing forwarded. Done when the agent's input carries the door's verified facts as typed members, other-ref pushes follow the joint decision with operations, and the door takes the consumer program by digest rather than running source from the document.

**Problem (A refusal the door could give at once comes after a wait)** · `prob:door:a-refusal-a-cheap-check-can-give-comes-before-any-wait` **OPEN.** A work-scoped run's first compute request waited 335 s for a label under audit and was then refused for an absent lane ref, which a read of the node's ref could have said in seconds. Done when refusals that need no judgement are checked before any request waits.

**Problem (A workspace write waits against the wrong deadline)** · `prob:door:workspace-writer-obeys-request-budget` **OPEN.** The writer uses the 15 s base where admission promises the request deadline. Done when contention proves the intended bound at claim and commit, and the claim contract still describes the atomic operation after conversion.

**Problem (Workspace calls end with words about the door's inside)** · `prob:door:the-first-workspace-slice-names-each-ending-and-refusal-as-what-happened` **OPEN.** A miss's refusal reads as a malformed request and leads with a debug name; a referral's line does not say that nothing ran or what to do; a peer's departure is recorded as `door-agent-no-budget`; the concurrent refusal explains admission beside `waited=0.0s`; a final write more than 2 s after the announced window loses the reply though the record is right; a capped deadline reply names the wrong bound; and the third waiter's line describes another wait. No test drives the installed node entry with whole frames. Verify the last write reaches the caller after a slow ending. Done when each ending and refusal says what happened and what to do, and a test drives the installed entry through coalesced whole frames, including a real door refusal with status 125 and a command that itself exits 125.

**Problem (A passing silence test never starts the command)** · `prob:gates:workspace-node-silence-after-start-and-stalled-output` **OPEN.** The test gets an acknowledgement and immediately lets the control deadline expire. A stalled-output test also assumes an 8 MiB write fills the pipe. Done when controlled events show silence cancels an already running child and a deliberately blocked writer stops the child without an unbounded queue.

**Read status during a write** · waits for addressed store

**Problem (A single request waits repeatedly for its own store)** · `prob:door:door-parts-contend-for-the-request-lock-within-one-request` **OPEN.** Writes held the lock for 9–26 s. Compare the same addressed rows and lock waits before and after retirement. Done when tracing one request shows bounded holds without a whole-journal reread, a real departure commit leaves an unrelated row visible, and an ordinary batch above 4,096 is refused with its count and the limit.

**Problem (I cannot list waiting requests while a command runs)** · `prob:door:a-pending-listing-reads-while-its-lanes-command-runs-and-names-the-locks-holder` **OPEN.** I see `request lock: Resource temporarily unavailable` and `holder_request_id=unknown`: `requests list LOOP` was refused twice in 72 s while the door served one allowed request, because each of its four or five short holds re-reads the whole collection and a listing in another process has no place in the door's queue; an adjudication went through only at its third attempt, after 89 s. Done when a loop can list waiting requests while its lane's command runs, and a lock refusal names its holder in any process.

**Problem (One bad record stops every read of a loop's requests)** · `prob:door:one-refused-record-leaves-the-rest-of-a-request-store-readable` **OPEN.** A pending listing refused outright with `requests-record-refusal: .launch-RUN: ENOENT` because one retired run's launch file was missing, so the live runs could not be listed; a record written by a newer writer, or one whose words a requester controls, would stop every read the same way. Done when a read that refuses one record names it and still answers for the rest, with a test.

**Problem (Triage refuses a short request id and does not print the full one)** · `prob:door:pending-listing-offers-ids-triage-does-not-know` **OPEN.** A referred fetch cost 25 s, 20 of them on a short id that `requests triage` refused as `legacy triage source id differs`. Done when triage accepts an unambiguous short id, or its refusal prints the full id it needs.

**Problem (requests status says what is not so)** · `prob:door:the-request-status-reads-a-record-never-built-as-empty-and-names-what-waits` **OPEN.** A door that never judged logs `requests-learned-index: index unavailable; requests rebuild-index LOOP` on every workspace request though nothing needs rebuilding; `shape_record` reads `stale` over an empty record; `oldest_waiting_age` read 326,862 s with nothing showing which record waits; a running request and a filed one look alike, because running means only that a lease is held; and a claim refusal reportedly reads as pending until restart. Check a record emitted by the actual refusal path before changing the reader. Done when status reads a never-built record as empty, names the waiting record, and tells running, filed and refused-at-claim apart.

**Problem (requests review refuses without saying why or what to do)** · `prob:door:a-request-state-refusal-names-both-states-and-the-command-that-applies` **OPEN.** `requests review` of a pending, unmarked request is refused with class `requests-state` and the request's id, after holding the request lock 9.4 s; it says neither which state the request is in, which state the command needs, nor which command applies. Done when the refusal names both states and the command for the present state, and is given before the collection is read.

**Identify an interrupted local request**

**Problem (A request whose handler died looks as if it never ran)** · `prob:door:local-request-import-preserves-uncertain-outcome` **OPEN.** On a lane without a bound request channel, `claim_request` records no claim. If the handler dies, import can treat a local request as unperformed. Observed in `claim_request_locked` in ``requests/channel.rs`` (unreleased), not traced end to end. Done when import reports “outcome unknown” or the child’s ending from `ending.local_child` for such a request.

**Reconcile missing endings** · waits for owner commit path

**Open Question (What ends a judged request that nobody claimed?)** · `open:door:judged-service-pending-request-ending` **OPEN.** A retired run can leave a service-pending record without a recorded departure. Exercise both withdrawal and decision orders, keeping any real executor’s claim intact. Done when the state paths are traced, conversion and live recovery distinguish a missing departure from a recorded one, and each case has an evidenced ending without replaying an effect.

**Problem (A completed command reports a different publication reply)** · `prob:door:a-reply-that-differs-after-a-committed-record-is-reproduced` **OPEN.** After `service publication reply differs` the owner may already have committed the result. The fixture changes the reply and writes the incomplete marker itself. Use an admitted release pair or witness refusal before mixing builds. Keep the original incident’s cause unknown until reproduced. Done when a real door produces the refusal and marker, status identifies the differing field or cause, and restart reconciles a divergent completed owner record without repeating the command.

**Deliver referrals** · waits for caller switch

**Problem (Nobody is told of a referral)** · `prob:door:a-referral-reaches-a-queue-its-tier-is-told-of` **OPEN.** A referral prints `unprovisioned:operations`, which names nothing a loop can act on, and waits for the lane's end. `door-before-effect` and `door-after-effect` requests can stay `filed` without notice. The tools give no route to operations or the owner. Done when a referral or after-effect review reaches a queue whose holder is told at once, and the printed route names that queue.

**Problem (A referred push waits two minutes and never says it was referred)** · `prob:door:a-referred-git-request-ends-at-once-by-name-as-a-workspace-referral-does` **OPEN.** A referred Git request holds its box's admission to its 120 s deadline, so the run's next request ends `door-request-concurrent`, and the worker reads `door-request-deadline: stop_cause=deadline; no remote command started` and Git's access-rights text, with no word of the referral, to whom or why. The workspace route ends a referral at once as `door-workspace-referred`. Done when a referred Git request ends at once naming the referral, its reason and its queue, and whether it releases admission while judged is decided under ``rule:superlooplane:door-request-admission``.

**Verify selected programs**

**Problem (The program-selection cuts still owe admission, provenance and recovery)** · `prob:door:program-selection-cuts-carry-admission-and-recovery-work` **OPEN.** The installer has no maintenance lock for its selection, inventory and retirement writes; the permission owner's root still comes from an environment variable; the child-provenance proposal is not accepted (`def:requeststore:program-selection`); the reader's owner, link-count and file-type refusals have no fixture; and a replayed exclusion reports `SavedPredecessor`. On a publication mismatch name the helper, lane and pinned door builds in the refusal and check what survives in the incomplete marker. Done when S1 to S3 land with those refusals witnessed and a replay reports an already-published exclusion.

**Problem (The vendor proxy is accepted against a file beside it)** · `prob:lanes:runtime-proxy-acceptance-reference-moves-to-an-independent-authority` **OPEN.** Installation accepts the boxed vendor proxy by comparing its digest with a 16-digit prefix in `superloop-lane-vendor-proxy.provenance` next to it, which whoever replaces the proxy can rewrite. Done when the reference comes from an independent record, such as the installed build record.

**Problem (The proxy repair message prints LOOP instead of my loop)** · `prob:docs:proxy-move-text-names-its-current-repair` **OPEN.** A not-loaded vendor unit refuses with `preview install --pilot LOOP --move-proxy --dry-run`, printing `LOOP` where the loop's name belongs; `superloop-lane install --help` refuses as an unexpected argument; and a loop with nothing to move hears `install it before moving its proxy`. Done when the refusal names the selected loop, `install --help` prints the install usage, and the empty case says there is no proxy to move.

**Problem (Only one installer path checks that its ancestors cannot be replaced)** · `prob:build:retained-set-refusals-and-custody-have-witnesses` **OPEN.** Ancestor replaceability is checked where the shared selection directory is established, but not for the retained root or the package's other paths. Done when the installer package answers the custody question for every path it writes, with a test where it checks.

**Measure a familiar command** · waits for converted store rehearsal

**Problem (A known request takes 20 to 37 seconds)** · `prob:door:learned-hit-judgement-wall-after-bite-6` **OPEN.** The publication path scanned live runs on a learned hit. Done when installed traces separate judgement from queueing and publication and the paired known-request p95 overhead is at most one second at both history sizes.

**Problem (A door fixture fails on a slow temporary directory)** · `prob:gates:door-fixtures-request-lock-reader-bound` **OPEN.** The reader budget can expire while a test writes its fixture on disk. Done when the remaining timed fixtures under a disk-backed TMPDIR establish readiness before testing the reader, without weakening the production limit.

**Measure direct triage use**

**Problem (Direct triage spends the shared allowance unseen)** · `prob:door:direct-triage-agent-token-use-is-recorded` **OPEN.** Door requests record the agent's tokens and alarm past eight times an expected 16,384 tokens per call or sixty-four times per hour, but direct triage calls share the same runner and record nothing, so a judgement costing a hundred times its budget is found only when the allowance is gone. Done when direct triage records its tokens and meets the same alarm, and a loop can set the three figures.

**Estimate a command’s duration**

**Problem (A routine check keeps coming back for approval)** · `prob:door:the-triage-agent-judges-a-duration-from-the-walls-recorded-for-its-shape` **OPEN.** A two-minute check is repeatedly referred because it might take more than 1,800 seconds. The agent cannot receive earlier request history. Done when the door can justify the duration decision for this case without disclosing history to the agent, and a genuinely uncertain command still receives review.

**On return** · store rehearsal and cancellation owner

**Control a request through retirement**

**Problem (Retiring a run leaves its placed workspace behind)** · `prob:door:w4-workspace-retirement-and-two-loop-activation` **PARKED.** Retirement does not clean a run's placed workspace from its placement record or count what is left. The route is untried in ordinary use. Revisit when the converted store's rehearsal is done. Done when retirement removes a placed workspace with a residue census that reports only bytes it measured, and each door loop has activated the route or said why not.

**Problem (A worker cannot tell whether its door call still runs, or stop it)** · `prob:door:a-door-requests-life-is-watched-stopped-bounded-and-recovered` **PARKED.** At a door restart a call reads `door-socket: door peer closed` or `Connection refused (os error 111)`, with no word that the door went away, whether the remote command stopped or when to ask again; a request whose ssh is lost runs on the node to its deadline holding the lane's compute lock; and no one can stop a request by its id. Revisit when the converted store's rehearsal is done. Done when an owner-only control socket shows live status and stops a request by its id under an authority the owner has decided, a caller can distinguish queued, running and expired work, an expired ticket cannot start later, the node confirms the remote stop, and a cut-off call names the door's absence.

**On return** · boxed production resumes

**Verify what ran remotely**

**Problem (The node's answer does not prove which program gave it)** · `prob:door:the-workspace-executors-frames-prove-which-program-answered` **PARKED.** The node account's own shell start-up files run before the workspace node entry, so the executor's frames report what that account ran, not which program answered. Revisit when boxed production resumes. Done when the workspace route uses a key restricted to the node entry.

**Problem (The boxed stub misreads some of what a worker types)** · `prob:door:the-boxed-stub-sends-a-workers-text-as-its-own-shell-would-read-it` **PARKED.** The stub's list of builtins and reserved words misses names such as `ulimit`, `pushd`, `mapfile` and `fc`, so `ulimit -a` or `kill %1` go as an argument vector and fail; a zsh or ksh grant has no word list; and text over 4,096 bytes is refused as `door arguments exceed limit` with no remedy, though the envelope carries 65,536. Revisit when boxed production resumes. Done when the stub reads these as the worker's shell would, the guide's list is pinned to the code, and the built stub is tested at its production path in a box.

**Problem (A node fault reads as the command's failure)** · `prob:door:the-workspace-node-entry-tells-the-nodes-own-faults-from-the-commands` **PARKED.** The workspace node entry reports a script whose interpreter is missing as `not-found` with 127 where a shell says 126, a parent directory that refuses access as `not-executable`, and descriptor and setup errors as the command's failure; its own reader failure is reported as held output; and descriptors numbered three or above that it inherits pass to every command. Revisit when boxed production resumes. Done when the node's own faults carry reasons of their own beside the command's, and inherited descriptors are closed.

**Problem (A push says it timed out after its update landed)** · `prob:door:deadline-reply-reconciles-landed-update` **PARKED.** Two mirror pushes printed the update to their exact tip and then ended `door-socket: door command deadline` with exit 1; the update had landed both times, so the worker must read the ref to learn what happened. Revisit when boxed production resumes. Done when a reply after a committed update says that it committed.

**Explain door decisions**

**Problem (The door and direct triage judge by different rubric copies)** · `prob:door:door-calls-bind-the-published-rubric-digest` **PARKED.** Door calls take the rubric by per-call publication, while direct triage takes the published snapshot by its digest, so the two can judge one command by different rubrics. Revisit when boxed production resumes. Done when door calls bind the published snapshot's digest as direct triage does.

**Problem (Some door refusals before judgement protect nothing)** · `prob:door:each-refusal-before-judgement-protects-a-loop-the-host-or-the-record` **PARKED.** Of thirteen refusals before judgement on the old compute route, three protect neither one loop from another, the host nor the record: the typed wrapper word the service then discards, separate words after the alias where OpenSSH would join them, and a second request of a box answered as concurrent instead of waiting; a route-form mismatch reads `door-caller-authority-refusal` without naming the argument. Revisit when boxed production resumes. Done when each refusal before judgement protects one of the three or is gone, and each that stays names its kind and remedy.

**Problem (An overlong quick-rule name is echoed whole)** · `prob:door:an-overlong-quick-rule-identifier-is-refused-by-a-bounded-prefix-after-the-digest-check` **PARKED.** The quick-rule table reader refuses an identifier over 160 bytes by printing it whole and unescaped, and does so before the table's digest check. Revisit when boxed production resumes. Done when a table whose digest differs is refused as that first, and an overlong identifier is named by its length and a bounded, escaped prefix.

**Problem (I cannot see why my requests are filed in audit)** · `prob:door:requests-modes-shows-effective-mode-and-correction` **PARKED.** `requests modes` returns the setting histories only: not the effective mode, the strictest of class row, loop row and floor, forced to audit while a correction is pending, and not the pending correction; nor is there a stated way for a setting to leave audit. Revisit when boxed production resumes. Done when the listing shows the effective mode and any pending correction, and how a setting leaves audit is decided.

**Learn from the right judgement**

**Problem (One refuse label sends a shape to the agent for good)** · `prob:door:learned-lane-names-the-push-shape-it-learns` **PARKED.** The fast lane decides a shape only when all its labels agree and counts are cumulative across retirement, so a single refuse label, or a mislabelled adjudication, sends every later request of that shape to the agent, and no command corrects a label; and `requests list` shows no shape key for a judged compute record, so a loop cannot see which label would cover it. Revisit when boxed production resumes. Done when what ends a label conflict is decided and built, and the listing shows each record's shape key.

**Problem (A referral hides why the fast lane missed)** · `prob:door:the-learned-index-stays-current-and-a-referral-keeps-its-miss-reason` **PARKED.** One run's identical compute words were referred six times in eighty minutes and adjudicated allow each time; the cause, an unavailable learned index, was invisible because the agent's verdict overwrites the record's field that held the fast lane's miss reason. Revisit when boxed production resumes. Done when the record keeps the miss reason beside the agent's verdict and the referral review shows it.

**Problem (Labelling allow on a command the door would refuse passes without a word)** · `prob:door:triage-warns-when-a-label-contradicts-the-would-do` **PARKED.** A loop's `requests triage` labelled allow on three requests whose fast-lane would-do was refuse (`door-compute-command-refusal`); the labels raise the shape's allow count, so the shape can become a fast-lane allow, and nothing said so. Revisit when boxed production resumes. Done when triage prints a warning line for each label that contradicts its request's would-do, with a test.

**Problem (A judgement that gets the refresh guard late times out instead of saying busy)** · `prob:door:a-judgement-that-wins-its-refresh-guard-late` **PARKED.** A door agent call waits for the owner refresh guard until its two-second cleanup allowance; a guard freed just before that starts the vendor with too little time, and the worker gets a timeout referral, not `door-agent-refresh-busy`. Revisit when boxed production resumes. Done when the wait reserves a minimum vendor window and a call without it gets the busy referral without starting the vendor.

**Bound the queue**

**Question (Should a large Git transfer through the door get more than 120 s?)** · `q:door:route-command-deadline-is-a-fixed-wall-or-a-bound-by-size-or-progress` **PARKED.** The door stops any route command at 120 s, so a 206 MiB upload on a loaded server is refused; the fixed wall guarantees a stalled peer cannot hold its box. Revisit when boxed production resumes. The caller sees `door-socket: door command deadline`. Done when it is decided whether the bound stays fixed or scales with size or progress under an absolute cap.

**Problem (Waiting calls from several boxes can take all of a door's peers)** · `prob:door:waiting-workspace-calls-leave-a-doors-peers-for-other-work` **PARKED.** Under enforce or audit each waiting workspace call keeps one of the door's sixteen peers; two per box are allowed, so several boxes can exhaust the door, and every peer may hold a one-mebibyte frame. Revisit when boxed production resumes. Done when waiting calls have a door-wide bound that leaves peers for other work, and a peer's read is bounded.

**Problem (A run reaches its request cap mid-round without warning)** · `prob:door:a-run-sees-its-request-count-against-its-cap-before-a-round-meets-it` **PARKED.** A run of about ninety rounds reached the cap of 2,048 requests per run, and six requests of one round were refused `door-requests-full-refusal` before they ran; nothing showed the count beforehand, and `requests status` kept naming that `incomplete_attempt` after the run was retired, with no way to clear it. Revisit when boxed production resumes. Done when `requests status` and a round's launch report show a run's count against its cap, a notice comes past a stated fraction, and a retired run's marker no longer reads as current.

**Problem (The door-agent exercise reports a slow queue as a failed agent)** · `prob:door:agent-exercise-meets-the-queue-or-refuses-early` **PARKED.** Twice the exercise's third fixture request was not filed before its own bound, `fixture request was not filed: stub_finished=false service_finished=false`, so the runner stage was never reached and the exercise exited 0 with verdict fail after five minutes. Revisit when boxed production resumes. Done when the exercise scales its bound to the queue it meets, or refuses early naming the queue as its reason.

**Problem (The attribution probe can lose its report at the box's time limit)** · `prob:door:attribution-probe-margin-measured-or-clocked-from-the-spawn` **PARKED.** The door attribution probe's 55 s budget starts when the stub's main runs, while the box run's 60 s cap starts at the spawn, so start-up, kill and teardown share a 5 s margin nothing measures; a call that outlives the box reads `unmeasured` and loses its partial report. Revisit when boxed production resumes. Done when the margin is sized from a measured start-up and teardown, or the budget's clock starts at the spawn.

**Keep the end of long results**

**Problem (A large output loses the run report and the wall)** · `prob:door:door-compute-timing-line-survives-a-large-output` **PARKED.** A check printing one 500,170-byte JSON line passed three times and the worker received neither `RUN-REPORT` nor the compute wall; a 480 KB linter report was truncated to its exit code; and no route brings a result over the 16 MiB bound, such as a 700 MB recorder output, from the run's node workspace to its box. Revisit when boxed production resumes. Done when the run report and wall reach the worker whatever the output's size, with a test above the bound, and a large result has a route to the box.

**Problem (A refusal can run into an unfinished error line)** · `prob:door:completion-output-keeps-its-follow-ups` **PARKED.** Revisit when boxed production resumes. The boxed stub's byte-count line landed, but refusal and socket-error lines can still join a partial error line, nothing checks that a holder in another worker, loop or home stays unnamed, and the built stub is not shown to print the count last with the command's exit status. Done when those three hold under test and the loop has decided whether a workspace reply's stop-cause next step stands beside the count line.

**Problem (A clean checkout looks dirty)** · `prob:door:compute-footer-tree-count-agrees-with-git-status` **PARKED.** I see `tree_clean=false tree_change_count=108` while `git status --short` prints nothing: the footer counts ignored paths (``compute_node.py:338`` passes `--ignored`). Revisit when boxed production resumes. Done when ignored paths have their own count and `tree_clean` agrees with `git status`.

**Send spending alarms**

**Problem (A door agent's outsized token use stays in the journal)** · `prob:door:token-alarm-publisher-sends-a-self-addressed-letter` **PARKED.** An excess over `agent_expected_tokens` is an error line in the door's journal without a session notification. A self-addressed letter reaches a loop's inbox since 0.5.0. Revisit when boxed production resumes. Done when the alarm arrives as a letter the loop addresses to itself.

### Connect loops and deliver mail · `sec:toolsbacklog:connect-loops-and-deliver-mail`

We can leave operations in charge when every account reaches the intended server and senders can tell whether a letter arrived or was refused.

**Tell the sender a letter failed**

**Problem (A refused letter reads as sent)** · `prob:mail:a-letter-the-transport-refuses-reaches-its-sender` **OPEN.** A refused report can appear sent. `io-failure` (EACCES) and `invalid-name` for a dotted slug appear only in the refusal file. Done when a refusal reaches the sending loop as a notice, or the round report names it.

**Change every server route together**

**Problem (The table of servers holds addresses where only names should stand)** · `prob:homes:route-table-keeps-endpoints-in-host-custody` **OPEN.** The rule says that shared documents name a server by its alias only (`[ORCHESTRATION-rule:server:alias-only-addressing]`), but `render-routes` and the home preparation need `hostname`, `port` and `host_key` in the shared table. So nobody can remove them there. Prepare one record beside the server registry for host, port, key type and host key. Switch routes together and prove each account’s access. Done when it is decided where the addresses live, both commands take the names from the table and the addresses from that private place, and a table without address columns is accepted.

**Problem (A server changes and my hand-kept worker home cannot take it over)** · `prob:homes:lane-homes-render-node-routes-from-the-routes-table` **OPEN.** `prepare-signin-home … --reconcile` refuses with `reconcile requires the generated Codex node header` when the `ssh_config` was written by hand. The refusal does not say what to do, so a server change can require manual edits in each home. Done when the preview shows how such a file would be taken over once, keeps foreign entries, and the refusal names that command.

**Provision a safe mailbox**

**Problem (Node provision locks a loop out of its own mailbox)** · `prob:mail:node-provision-preserves-private-home-access` **OPEN.** In an account home at mode 0700, a loop identity could reach neither its private directory nor its mailbox after provision, and a named search grant that fixed it was then refused by the next provision as an unrelated ancestor ACL entry; only an others-search bit (0711) worked. Done when provision itself grants or binds the access a loop identity needs, and a refusal names the closed ancestor.

**Problem (One unfamiliar folder stops every entry and mail delivery)** · `prob:homes:unknown-scratch-folder-blocks-loop-entry` **OPEN.** In 0.37.0, an unknown folder under a loop’s temporary root stops entry even for a caller that only needs the mail. Done when a test leaves that folder in place, enters the loop and delivers mail without taking ownership of the folder or trusting its contents. Check that an unsafe directory on the path actually used still stops entry.

**Problem (The mail service refuses until two undocumented settings are true)** · `prob:mail:durability-declarations-have-operator-guidance` **OPEN.** Provision writes `crash_consistent_rename=false` and `durable_sync=false`, publication refuses until both are true, and no guide names the settings, what each asserts or how an operator establishes them for a filesystem. Done when provision measures or asks for each value, refusal names the file and both keys, and the loop-home guide states each declaration, the evidence an operator needs for it and where to set it.

**Problem (First provision fails late and does not say what is in the way)** · `prob:mail:first-provision-refuses-early-and-names-existing-contents` **OPEN.** A loop id inside the mail group blocks was refused as a private-identity conflict only after nineteen roots were made, and a home holding an instance file and a bare repository was refused for an absent private directory without naming them. Done when reserved id ranges are stated where an id is chosen and checked before the first write, and the first provision either accepts entries it leaves untouched or names them.

**Problem (I register a loop in one place and a second file is still missing)** · `prob:homes:entry-provisions-standard-roots` **OPEN.** My new loop stands in ``registry.toml``, but before preparation the home check says `project: no LOOP_CWD in …/loops.d/NAME.env`, and the permission check knows only the loops with such a file. I wrote it by hand, copying another loop's. Chat export also defaults to loops.d. Done when chat export, the permission check and Codex home preparation read the registry too, a loop that is only registered there works with all three, and the old files can be removed without a refusal.

**Open Question (Provision fails while the mail service runs)** · `open:mail:new-mailbox-provision-under-running-service` **OPEN.** With the service running, `superloop provision` ends with status 2, `Resource temporarily unavailable` and `identity provisioning step refused`, even for a healthy home that `superloop verify` reads clean; a new loop made twenty roots and then failed to publish its mailbox. The service holds `writer.lock`. Stopping the service for 1.5 s let a retry succeed. Decide whether provision waits, asks the service, or lets it adopt staging. Done when the refusal names the lock (a missing lock too), an unchanged home succeeds, and the birth route says what to do meanwhile.

**Problem (A new loop needs a session before it can prepare its Codex home)** · `prob:homes:a-loop-without-a-session-gets-its-codex-home` **OPEN.** Before the first session, `superloop-lane prepare-signin-home --backend codex NAME` refused with `registry-record: NAME: no session id`. The Claude form accepts the same row. Done when the command prepares that home before the first session and only operations that need a session id ask for it at use.

**Explain and clear refused mail**

**Problem (`invalid-name` does not say what was wrong)** · `prob:mail:a-refused-outgoing-name-is-told-to-its-sender` **OPEN.** A letter named with a dot in its slug reads `invalid-name: outgoing` in its reason file, one repair took two guesses, and the reason file disappears when the corrected letter is delivered. Done when the reason names the refused part (unknown recipient, dot in slug, length, suffix) with one example of `RECIPIENT.SLUG.letter`, and stays readable after a later delivery.

**Problem (A refused letter stays in a finished worker's outbox for good)** · `prob:mail:a-loop-withdraws-a-refused-letter-from-its-workers-outbox` **OPEN.** The worker's mailbox belongs to its identity at mode 0700 and the mail program offers only `serve`, `scan` and `initialize`, so a loop cannot withdraw a refused letter a finished worker left. The service keeps watching the mailbox. Done when the loop or the round's settlement withdraws such a letter and a finished worker's mailbox stops being watched.

**Problem (I cannot tell whether refused letters are retried)** · `prob:mail:the-hourly-retry-of-refused-letters-leaves-no-trace` **OPEN.** After two retry periods the activity file showed `due_retries = 0` and `refusals_written = 0`, and the refusal records were unchanged, so an hourly retry could not be told from a stall. Done when the service's activity record counts each hourly reconsideration of refused letters with its last instant.

**Problem (A refused letter says only `unavailable endpoint`)** · `prob:mail:inventory-skips-are-events-and-the-refusal-names-its-class` **OPEN.** An extra ACL entry on one outbox made the service refuse every letter to that loop as `unavailable endpoint`. Skips are now `warn` events, but `journalctl --user -u superloop-mail.service` showed none of them, and a vanished worker folder is dropped without one. Done when the sidecar names the reason class and a fixture shows a skip reaching the unit's journal.

**Problem (Steering and submission name an unavailable mailbox differently)** · `prob:mail:loop-home-mail-follows-the-stated-record-bound-and-endpoint-refusal` **OPEN.** A steering letter to an unavailable worker mailbox is refused `invalid-directory: ... endpoint unavailable`, while submission names the same condition `io-failure`, the code the mail part reserves for it. Done when both paths name an unavailable endpoint alike, with a test.

**Move server checks to the workers’ own identity**

**Problem (How do I move server checks to the workers’ own account?)** · `prob:homes:host-worker-key-migration` **OPEN.** Host workers reach a server with their loop’s worker key, which the operator provisions for that route. Its place is the loop’s private tier under (`[ORCHESTRATION-rule:environment:private-credential-custody]`). I can leave the workers without a server key and run their checks from the loop when they hand in their work. Before moving a route, I need the loop’s distinct worker identity registered, a key home for each worker and a way to enrol its public key on the server under (`[ORCHESTRATION-def:lanes:host-worker]`). Done when I can verify a check from a fresh worker under that identity, retire the old server authorization, verify that the server refuses the old key and remove the desktop account’s copy and its links. Overtakes ``prob:homes:worker-key-placement-tool``.

**Verify a bridged signature**

**Problem (`git verify-commit` says no although the signature is good)** · `prob:homes:signing-bridge-states-its-verification-form` **OPEN.** Signing through `LOOP-gpg` works. Verifying fails with exit 2, and `git log` shows `N`, because git writes the signature to a temporary file that only my account can read, while the bridge runs as the loop. The commit is fine: the same check passes inside the entry. Done when the bridge hands the file over and verification works from both sides, or it refuses in words, naming the command that verifies inside the entry.

**Decide which remote paths are allowed** · waits for scope owner

**Open Problem (Which remote words are paths?)** · `open:hooks:remote-operand-roles-are-decided-on-a-measurement-by-command-form` **OPEN.** The scope hook judges bare and relative words of a remote command as an approximation, because holding every unknown remote operand at estate scope would deny ordinary compute rounds with no route out. Done when operand roles are decided from a measurement of denials by command form, with the owner's answer on whether a loop's remote domain covers its staff account's home, before relying on the hook.

**Problem (The scope check can miss expanded names and piped commands)** · `prob:hooks:the-scope-floor-reads-expansions-remote-standard-input-and-copy-operands` **OPEN.** The permission-triage scope floor is no security boundary. It catches a visible protected path in any literal text but cannot see a script a shell reads from a pipe, a transformed producer such as `printf '\057etc…' | xargs cat`, or copy and `xargs` operand roles, and every new refusal carries only the generic reason. Done when the owner has chosen what loops may rely on, a replay of each loop's piped-script commands has priced the refusals, and refusal families name a route, before the guide recommends the hook.

**Reduce idle mail cost**

**Problem (The idle mail service uses a sixth of a processor again)** · `prob:mail:service-passes-walk-every-mailbox` **OPEN.** Idle processor use rose from about 0.1 s per minute to over 16 per cent of one processor with no mail moving. Done when what it does at rest is read and an idle service again measures a small fraction of a second a minute.

**Problem (Every mail service restart reads as a failure)** · `prob:mail:service-exits-cleanly-on-stop-and-its-live-unit-file-is-not-rewritten` **OPEN.** On an ordinary stop the journal reads `Main process exited, code=exited, status=1/FAILURE`, and at restart the manager warns that the unit file changed on disk. Done when a requested stop exits 0 after finishing held work, a test stops the built service by its signal, and a deploy leaves the live unit file untouched until its install and reload.

**Retire one-time migrations**

**Problem (The old mail migration is still installed)** · `prob:mail:migration-reconciles-pre-record-run-history` **OPEN.** Only installations predating 0.4.0 need the migration. The old path copies vendor homes, refuses historical runs and can obscure failures. Done when the migration commands and their one-time support are retired, retained records remain readable and ordinary provision and delivery still work.

**Problem (The unused cache mover can still rename live data)** · `prob:homes:retire-cache-migration` **OPEN.** After migration old roots may still hold work. Done when the command and its one-time helpers are retired, ordinary entry still works and retained roots remain accessible.

**Walk through first setup**

**Problem (I want to try the tools and no page tells me how to begin)** · `prob:homes:first-estate-tools-setup-route` **OPEN.** The README lists the programs. I still have to find out which prefix, `-Ddomain` and `-Drelease_tag` a single machine needs, which installation tags to choose without doors, that a clone without tags cannot build a release, which hook events to register and what I lose without them, what the smallest permission setup is and that `audit` only records, and how the mail unit gets started. Done when one page leads from a fresh clone to a first loop with one worker on one machine, every command on it was run in that order by a worker given only the page on the fresh account offered by operations, and each later step says what it adds.

**Open Question (Can a hidden prompt stop the entry?)** · `open:homes:entry-interactive-prompt-route` **OPEN.** The loop entry starts a command as a background job of a non-interactive shell with standard input re-attached, so a command that reads a hidden prompt may lack the terminal's foreground group and stop. Nobody has tried it. Done when a throwaway hidden prompt through the entry is measured and the guide says whether interactive prompts work.

**Apply one priority setting**

**Open Question (Why does one loop by name get more of the processor than mine?)** · `open:homes:per-loop-registered-value` **OPEN.** On a shared host the entry lowers the priority of everything a loop starts, by 10; by 5 for one hard-coded name. The name stands in the program (``host_priority.rs``), so an estate that calls its leading loop otherwise cannot give it this place, and nobody finds the reason in the registry. Done when the value is a field of the loop's row in the registry with 10 as the default, the entry report shows which value was applied and from where, and no program compares a loop's name with a literal.

**Problem (An engine override can bypass the loop’s priority)** · `prob:homes:entry-host-priority-route-followups` **OPEN.** The loop's niceness now reaches direct and boxed drivers, the shared container and `run-host`, but an opaque engine override still escapes it, a usage refusal prints the priority line, and no real container's starting niceness or chain marker has been measured. Done when the override carries the loop value or is refused, the usage refusal is clean, and one measured launch per route shows the value and marker inside its container.

**Problem (Loop services compete with desktop applications at equal CPU weight)** · `prob:homes:host-service-units-take-the-loop-cpu-weight` **OPEN.** By default the lane door and vendor slices and `superloop-mail.service` stand at weight 100 inside `app.slice` as siblings of desktop applications, so niceness alone does not rank them. Done when the installed units take the weight chosen under (`dec:workercontracts:host-process-niceness`) or the guide records why equal weight is intended.

**Explain node exit status**

**Problem (node-status labels a code-less status as an ssh signal and leaves 137 ambiguous)** · `prob:servers:node-status-signal-labels` **OPEN.** `superloop-node-status` prints `ssh_signal=N` when the wrapper itself was signalled, and prints `deadline_ms=N expired` for any status 137 although an outside kill inside the deadline gives the same code. Done when the code-less case reads `wrapper_signal=N`, 137 reports an expired deadline only when the measured wall reached it and otherwise `ssh_exit=137`, with a fixture for each.

**Show resources by section**

**Problem (A run report omits CPU and memory use)** · `prob:servers:run-report-samples-the-cgroup-around-each-section` **OPEN.** A gate through `superloop-run-report` prints per-section walls and its `RUN-REPORT` line but no resource line: a green 253.2 s gate showed no CPU or memory delta, which the environment's gate requirement (``req:environment:gate-resource-deltas``) asks of every gate, so each loop copies a sampling block by hand. Done when the wrapper samples the named cgroup and process accounting around each section and prints the deltas with user and system CPU.

**Prove custody on the server** · waits for estate rehearsal decision

**Problem (How do we know the sealer is confined?)** · `prob:servers:custody-launcher-wires-the-manager-route-and-shows-the-sealer-confined` **OPEN.** The root sealer needs a confinement rehearsal. A child could signal other root processes and the host-key directory check rejected a valid layout. Decide who attests exclusions, where evidence lives and which unit runs the adapter. Done when both findings are closed under test and the owner's decisions let one approved rehearsal show the sealer confined.

**On return** · acceptance of an image-based node

**Check an image-based node**

**Problem (Will the node tools run on an image-based server?)** · `prob:servers:node-programs-verified-on-a-coreos-node` **PARKED.** Revisit when testing an image-based node. Acceptance exposed an undeclared `unzip` and Git date dependency. Done when `superloop-node-status`, `staff-provision`, the steward kit, the run wrapper and every node build step run on the image-based node, each dependency on a node python or distribution package is listed with its layer or replacement, and toolchains are placed system-wide or per account rather than in a shared workspace.

**On return** · isolated node accounts available

**Manage virtual security devices**

**Problem (Who manages virtual security devices for node users?)** · `prob:servers:a-vtpm-tools-package-manages-root-owned-virtual-tpms` **PARKED.** Revisit when provisioning isolated node accounts. Each node user could receive a software TPM as `/dev/tpm` in their containers, owned by root and narrowed per user; nothing is built. A signing-only key needs a non-exportable origin or a dedicated signer. Blocking one operation alone cannot establish that property. Done when one root-configured instance is published to one account only, survives restart, refuses a second writer and a missing state, reports its profile, and its engine runs without `CAP_SYS_ADMIN`.

**On return** · node mail scheduled

**Build the node sender**

**Open Question (When is the node mail service built?)** · `open:mail:node-mail-build-followups` **PARKED.** Registration, sending, recovery, observation and the publication primitive are library code; the service's commands and unit are not built. Revisit when node mail is ordered in the plan. Done when the open reading lines kept in the node-mail design are answered by the built service or by its design.

**On return** · node sender built

**Follow mail across machines**

**Open Question (What does host mail need from the node sender?)** · `open:mail:host-mail-sequence-and-service-view` **PARKED.** Generic v0.6.0 defines host mail. The design for (`prob:mail:host-service-and-coordinated-migration`) must cover mount covers, private process, network and IPC views, socket and namespace filtering, keyrings, the planted-socket observation and the restart table. Revisit when the node sender is built. Done when the design record lands, and its acceptance includes a wake that visits only the outboxes its events name, with per-letter cost independent of the mailbox count.

**Problem (I need to move every loop to host mail together)** · `prob:mail:host-service-and-coordinated-migration` **PARKED.** An operator needs one command to switch all loops to host mail and a way to verify that replies survive a restart. Revisit when the node sender is built. Build the host service and its unit ``req:mail:service-and-unit``, durable recovery and retention ``req:mail:records-recovery-retention``, the mailbox mount inside the box ``req:mail:box-mount`` and round delivery ``req:mail:round-transport``. Done when one coordinated conversion under ``req:mail:migration-command`` moves all loops together, a restart recovers pending letters without duplicate delivery and a boxed worker can send a reply that reaches its owner.

**On return** · before storage timer activation

**Check the storage sampler**

**Problem (The storage sampler’s kernel reads and exports need limits)** · `prob:servers:daily-volume-sampler-follow-ups` **PARKED.** Revisit before the `superloop-node-storage` timer is enabled on a node. Its review left the ioctl request's encoding, a nonce reread after listing, sequences that restart under a kept nonce after a partial wipe, an export that reads every attempt file, and no test that a custody refusal writes no attempt. Done when those hold under test and a forward clock jump and inode-counter order have stated remedies.

### Trust the checks · `sec:toolsbacklog:trust-the-checks`

We can rely on a passing check when it ran the intended program with realistic permissions and tells us when the machine prevented a fair result.

**Exercise real access boundaries**

**Problem (A two-user fixture stops at newuidmap)** · `prob:gates:two-uid-fixtures-map-from-the-subordinate-range` **OPEN.** On 2026-11-05 the learned-hit measurement failed with `newuidmap: write to uid_map failed: Operation not permitted` even though podman could map the account’s range. Done when the two-user fixtures state their required IDs, use a provisioned mapping and report the required range when it is unavailable.

**Problem (The two-user runtime check skips the writer used by dispatch)** · `prob:lanes:runtime-fixtures-two-uids-and-dispatch-writer` **OPEN.** A separate owner and loop fixture is ignored without a provisioned namespace. Done when the fixture runs with those identities and exercises private_prepare_runtime through the dispatch route, checking the resulting files and refusals.

**Problem (Five mail tests fail on an ordinary account)** · `prob:gates:mail-publication-fixture-owns-second-group` **OPEN.** The tests stop at `publication copy fixture requires a second mapped supplementary group` before they reach the code that copies a message into its recipient's folder, so that code is not checked at all on such an account. Decided: the tests make the second group themselves in a user namespace with `podman unshare` and `setpriv`; groups are not added to accounts. A trial that way passed all five in a quarter of a second each. Done when the five pass on an account with one group, and leave the list of accepted failures.

**Problem (A renamed test can break `podman unshare` for my whole account)** · `prob:gates:a-fixture-that-mounts-takes-a-private-mount-namespace-of-its-own` **OPEN.** The reply tests of `loop-home` mount a tmpfs over a home. They are safe only because their launcher recognises the same test names and wraps them in `unshare --mount`. If one side is renamed, the mount stays in the account's container namespace. It happened once with another test: every later `podman unshare` failed with `open /proc/self/status: no such file or directory`, and 127 tests with it, until the account's pause process was ended. Done when the mounting helper enters its own private mount namespace before it mounts, and a test that calls it without the wrapper leaves the account's namespace unchanged.

**Open Question (A green check leaves out the cases that need a second user, and does not say so)** · `open:gates:host-fact-dependent-tests-declare-their-skip` **OPEN.** The mail, custody and sign-in tests that need mapped accounts are ignored in the ordinary battery; I read `ignored` as a number and only find in a package README that `podman unshare` would run them. So the ownership and sealing they check can break while everything is green. Two answers are possible: the whole check runs these cases in a namespace of its own, or it ends with their names and the command that runs them. Done when one of the two is in place, and a broken ownership check in the mail service turns the whole check red or is named as not run.

**Check the intended build**

**Problem (A passing test promises more than it checks)** · `prob:gates:test-names-match-their-assertions` **OPEN.** In 0.37.0, ``migration_controller_executes_only_the_reviewed_inode_and_retains_output`` gives the script control only after execution starts. Replacing the path then cannot show which file the controller chose between opening and launching it. The test ``direct_judge_agent_input_excludes_learned_history`` never supplies marked history to the builder. We compared the names and assertions of 453 tests covering launches, migration and recovery. In 27 cases the name promised more than the test checked. Done when each test checks what its name promises or takes a narrower name. Check event boundaries, elapsed time, inherited access, worker IDs, backend selection, budget expiry and captured bytes. For the controller, exchange the path between open and launch, identify the program that ran and compare the saved output byte for byte.

**Problem (I follow the contributing guide and the tests fail in a fresh checkout)** · `prob:gates:a-test-that-launches-a-built-program-rebuilds-it-or-refuses-a-mismatch` **OPEN.** `cargo test --locked --workspace` needs things the guide does not name: 22 tests of `runtime_preparation` want the lane program built in the `gate` profile (76 seconds), two door start-up tests refuse a debug program above 64 MiB as `protected-file`, a sign-in test stops at `Meson must bind the runtime binary`, and 46 more want test programs that only Meson supplies. A temporary directory with a long path breaks the Unix sockets, and two core-limit tests need a hard limit above zero. Done when the commands of the guide, run in their order in a fresh clone, pass or name before the first test what is missing, and every test that starts a program refuses a stale one.

**Problem (A test fails with `Text file busy` though nothing is wrong)** · `prob:gates:executable-fixtures-use-isolated-publication` **OPEN.** A test writes a small program and starts it; if a parallel test starts another program in that moment, the file is still open and the start fails with error 26 or exit 126. The remedy exists: `superloop_test_support::publish_new` writes the file from a separate process, and `modify_existing` changes one. Several packages use it, but the custody sealer, manager and driver tests and the helper `fixture_exec::write_executable` in `superloop-lane` still write in their own process. Check that product-started scripts are protected before launch, removing the identity check in pin_matching still breaks its test, and the guide names both calls. Done when every program that a test writes and starts goes through that module, or a narrowly scoped retry for error 26.

**Problem (A release check can pass without checking the mail notice)** · `prob:gates:release-suite-python-tests-fail-explicitly-under-isolation` **OPEN.** An inherited PYTHONOPTIMIZE can remove the checks in ``inbox_wait.py`` including the expected message and refusal. Done when the release suite isolates the interpreter and a wrong notice or exit causes an explicit failure even with optimization requested.

**Problem (My copied checkout tests the tree it was copied from)** · `prob:docs:contributing-guide-names-the-invalidation-step-for-copied-checkouts` **OPEN.** Copying a warm checkout with its build directories saves a long build. But test programs built in the original remember its path (`CARGO_MANIFEST_DIR`), and a configured Meson directory points there too, so the copy can be green although its own sources are wrong. Clearing the products of this workspace takes about 5 seconds and building them again about two minutes. Done when the guide names the two steps after a copy (clear the workspace's own products, set up Meson anew), and a test that reads the repository refuses by name when it runs from another tree than the one it was built in.

**Isolate fixture files**

**Problem (My test run fills /tmp although I set TMPDIR, and leaves its directories there)** · `prob:gates:lane-fixture-homes-leave-no-temporary-root-behind` **OPEN.** Check empty_loop, resume host installation, short launch sockets and the 159 MB tree left on success. Before the first repair repeated runs left 30 GB in a memory-backed `/tmp`, and other tests then met `Disk quota exceeded (os error 122)`. Permission tests also leave their directories under TMPDIR, and a killed sign-in test leaves `claude-pool-import-*` or `claude-pool-rollback-*` owned by a mapped user, which I cannot delete without `podman unshare` and which makes the next check refuse. Done when a complete passing run with TMPDIR elsewhere leaves no unintended files or processes, classifies literal /tmp callers and confines any short-path exceptions, and leftovers of a killed run do not stop the next.

**Problem (A child can keep running after fixture setup fails)** · `prob:gates:failed-fixtures-reap-their-children` **OPEN.** In 0.37.0, ``subprocess_contract/termination.rs`` starts the installed entry in its own process group. If the readiness assertion fails, the test exits before stopping the group. Done when every such fixture takes responsibility for cleanup at spawn and a forced setup failure leaves no child running or waiting to be reaped.

**Format every door test**

**Problem (The formatter never checks one door test file)** · `prob:door:door-test-files-take-the-formatters-route` **OPEN.** ``concurrent_tests.rs`` enters the door module through `include!` (``door.rs:6563``), so `cargo fmt` neither formats nor checks it, while its sibling ``compute_tests.rs`` is a `#[path]` module (``door.rs:1185``); it also still spells the lock-wait cap as `120_000`. Done when the file is a module the formatter walks and uses `MAX_LOCK_WAIT_CREDIT_MS`.

### Keep instructions useful · `sec:toolsbacklog:keep-instructions-useful`

We can stop when people can follow the installed instructions, find the right definition and get the result the words promise.

**Document record upgrades**

**Problem (A release changes a stored form and I cannot look up how that is done)** · `prob:docs:the-versioning-section-states-the-practice-for-a-record-whose-form-changes` **OPEN.** The versioning section says what is forbidden, a reader that accepts an older form, and not what is done instead. The practice: there is one form with a strict reader; the reader of a new shape ships one release before its writer; old records are counted and rewritten once, with a preview and the consent of the loop that owns them. A design or a review cannot cite it. Done when (`sec:publictools:versioning`) states these three sentences as a labelled rule, says what a rollback can still read, and the release procedure points to it.

**Locate mail integrity checks**

**Open Question (Would a damaged line in the mail journal be noticed?)** · `open:docs:where-retained-state-is-checked-before-use` **OPEN.** (`prin:publictools:no-silent-accidental-corruption`) asks that tools notice an accidental change in what they stored before they use it. The new request store has a checksum for each value. The mail journal checks the form of a record and the digest of the letter, so a changed phase or time that is still well formed would be believed, and recovery after a crash acts on the phase. Done when the mail guide says what would notice such a change, or why nothing has to, and a test with one changed value shows it.

**Make the dependency list accurate**

**Problem (A kit script can escape syntax checks)** · `prob:build:kit-shell-list` **OPEN.** Six scripts occur twice in ``infra/meson.build``. Done when the kit includes the declared shell subset directly and a script added there reaches both installation and syntax checking.

**Problem (Every build warns `unused dependency tracing`)** · `prob:build:deliberate-tracing-dependency-warns-in-no-gate` **OPEN.** 21 packages list `tracing` and do not use it, because a comment in ``Cargo.toml`` says that every package depends on it. The shared crates have dropped it already. A new and real warning gets lost between these lines. Done when only packages that write events list it, the comment says so, and a build prints no unused-dependency warning.

**Explain accepted commands**

**Problem (The usage leaves out what commands accept)** · `prob:lanes:launch-usage-lists-the-podman-bin-argument` **OPEN.** `launch LOOP RUN` accepts `--podman-bin` and refuses a budget above 10,800 seconds, and `retire rewrite LOOP RUN` exists, yet the top-level usage names none of them; a reader learns the ceiling only from a refusal and the rewrite only from the census. Done when the usage lists every accepted form and option with the budget range, and each command's refusal usage comes from the same text.

**Problem (Exercise help omits the form that runs a case)** · `prob:box:exercise-usage-and-scope-name-their-forms` **OPEN.** A malformed `superloop-lane exercise` call answers only `exercise LOOP [--backend {codex|claude}] [--dry-run]`, so the `--run RUN --case CASE` form looks absent, and `--case door-attribution` on a review-scoped run ends `unmeasured` with `door-review-compute-refusal` without saying that `set-door-scope LOOP RUN --to work` would let it measure. Done when both usage refusals name both forms and the unmeasured report names the scope command.

**Problem (File permissions change type on their way to a system call)** · `prob:build:file-modes-cross-the-native-boundary-once` **OPEN.** In 0.37.0, Rust metadata reports permissions as `u32` while native status and `fchmod` use `mode_t`. On Linux the types agree. Where the native type is narrower, the build fails. Trace `StatInfo` in loop-home, the mail permission checks, credential directories and the lane installer. Done when each interface uses its own type, conversions at the boundary preserve every required bit and tests cover both accepted and refused permissions.

**Check actual declarations**

**Open Problem (Adding a package turns two tests red because of a number)** · `open:linter:surface-pin-claims-match-assertions` **OPEN.** ``declared_surface.rs`` and ``owner_reconciliation.rs`` in `packages/build-sync/tests` pin how many partitions, rows and edges the linter declaration has, and repeat the numbers in prose. Every new package or dependency has to correct them by hand. The prose has gone stale at least four times; it says 86 may-cite rows today where the test asserts 87. The second test already compares the declared rows with the real dependencies by name. Done when neither test nor its prose holds a count that a correct new declaration would have to change, and a wrong row is still refused by its name.

**Problem (A lane test does not say which rule it shows)** · `prob:linter:lane-package-claims-conform-activation` **OPEN.** The policy `profile.claims-conform` checks that a test begins with a sentence saying what it shows, or cites the claim of another. It is active for four packages and not for `superloop-lane`, whose door and driver rules are cited by tests without counting as covered, and whose driver test tables are edited by hand. On e9f672f6 checker 0.35.0 reported 435 missing_claim_statement findings across the four active packages. Pin 0.36.1 when available and recount. Work package by package, and write the sentence for a reader who meets the test red. Done when `superloop-lane` is active, its test tables are generated, and ``.linter/lists.toml`` holds no allowance `missing_claim_statement`.

**Repair the launch guide**

**Problem (I open the lane guide to find one step and meet a wall of text)** · `prob:docs:lane-readme-labelling-follow-ups` **OPEN.** ``packages/superloop-lane/README.md`` has 36 paragraphs of more than 2,500 characters; one has 8,063. A citation of one of them leads to a page, not to a statement. Two of them mislead: the door rollout sequence still orders a rewrite `described below` that belonged to one past migration, and the paragraph on schema-three refusals says that no installed program writes them, although the door does. Done when the operator's procedures come first as numbered steps with their commands, each cited rule is a paragraph of its own, reasons of past releases have moved to the changelog, and a reader follows the door rollout on an idle loop without asking.

**Problem (A link in the worker launcher's README leads nowhere)** · `prob:docs:the-worker-launcher-readme-links-an-absent-proposal` **OPEN.** ``packages/run-worker/README.md`` opens with a link to `docs/proposals/run-worker.md` and later leans on that page's "links section" for a reason. The page is not in the repository. Done when the README gives the reason itself and no longer links the page.

**Keep definitions findable**

**Problem (I follow a digest entry and land on the wrong line)** · `prob:docs:digest-coverage-index-has-a-checker` **OPEN.** The December readings found stale definition references as well as drift in the search index. A reader needs the member and its purpose after a source edit moves the lines. Done when definition rows identify a durable file and symbol or field without hand-maintained line numbers and a vanished target is detected.

**Keep private names out of print**

**Problem (A published page names private work identifiers)** · `prob:linter:commit-bodies-and-tracked-prose-are-checked-for-the-process-identifier-forms` **OPEN.** Names of lanes, runs and reviews, of other loops and of machines mean nothing to a stranger, and (`[ORCHESTRATION-rule:environment:process-names-stay-in-process-records]`) keeps them out of published files. The repository policy does not enable `labels.refused-patterns`. Done when it is active for the repository owner with the forms of lane, run and review names, refuses an invented one in `docs/backlog.md` and in a source comment, and passes the tree; names of loops and machines are refused by the private register at the public-pack check, and the guide states which private names to omit and how to record release scan counts.

**Refresh old chat pages**

**Problem (My exported chats keep old pages after the page engine was updated)** · `prob:desktop:an-engine-update-renders-old-pages-again` **OPEN.** The export renders a page again when its text, a template or an asset changed. The version of the template engine is not part of that comparison, so after an update that changes its output, old and new pages differ until I delete them. No update has done so yet. Done when the manifest also records the engine's version, and a change of it renders every page once.

**On return** · distribution packaging begins

**Supply command manuals**

**Problem (`man superloop-lane` finds nothing)** · `prob:build:man-pages-for-deployed-commands` **PARKED.** The programs answer `--help` and have a README, but a package is expected to bring a manual page for each command. Revisit when somebody packages the tools for a distribution. Done when the install places a page for every public command, made from the same text as its `--help`.

### Bring boxes back · `sec:toolsbacklog:bring-boxes-back`

Boxes are not ready for ordinary work until real rounds meet their limits, keep pace with the host and return their results safely.

**Recover a stranded round** · waits for retained case or boxed rehearsal

**Problem (A bound reply after a host shutdown leaves the run stuck)** · `prob:lanes:bound-reply-after-shutdown-settles` **OPEN.** Recovery can leave the last round settled by its bound reply and the run `failed` because the driver did not end successfully; settlement refuses the settled round while new rounds, mail binding and rotation refuse the run, so a loop relaunches under a new name over its pushed branch. Done when such a run settles and takes its next round.

**Problem (A round that finished past its budget cannot be settled)** · `prob:lanes:failed-round-settlement-accepts-an-over-budget-completed-verdict` **OPEN.** A driver that ended with exit 0 and `OVER-BUDGET` after 12,578 s of a 7,200 s budget makes `settle --round dispatch --dry-run` refuse `readback: absent reply requires a matching completed driver verdict`, although `OVER-BUDGET` is a successful step's verdict. Done when settlement accepts it, with a test on the failed-round fixture.

**Problem (Recovering an exited box: each refusal names the wrong next step)** · `prob:lanes:exited-box-recovery-refusals-name-the-next-route` **OPEN.** After a host shutdown or vendor cut, `retire` refuses `labelled container is still present`, `settle --round` refuses `run is not failed in the selected round` and `launch --round` refuses `round-state ... run settle`, none naming the route that works, the original `launch LOOP RUN --letter FILE` recovery; its dry run then refuses `letter-model` until every original flag is repeated. Done when each refusal names the same-run launch and the original flags, and the lane guide states the chain launch, settle, retire.

**Problem (`read-launch-report --round dispatch` says the file is missing)** · `prob:lanes:the-launch-report-reader-names-the-first-rounds-form` **OPEN.** A first round's report is read without `--round`, but asking for it by its step name refuses with a missing file, and several loops did so while diagnosing cut runs. Done when that refusal names the form for a first round.

**Problem (The census stops inside a loop entry)** · `prob:docs:reply-census-guide-names-host-route-and-stranded-preparation` **OPEN.** Invoked from inside a loop's entry, `superloop-lane census LOOP` stops at a host install-lock path that is absent there, and its guide does not say to run it on the host side. Done when the guide names where the census runs and the refusal inside an entry says so.

**Problem (A finished boxed round reads failed: `reply has no verified mail binding`)** · `prob:lanes:launch-settle-binds-the-outbox-reply` **OPEN.** Every boxed round whose worker mails its reply ends with exit 1 and asks for `bind-reply`, `settle --dry-run` and `settle --expect-digest` by hand; a worker that replies within a minute of ending always beats the loop's binding, and the round is recorded failed. Done when the lane issues each round a reply designation, the worker replies under it, and one completed designated delivery is bound and settled without a step of the loop.

**Problem (Filing a letter before binding breaks the binding)** · `prob:lanes:the-settlements-candidate-scan-finds-a-delivery-already-filed` **OPEN.** A reply or next-round letter moved to `read` before it is bound is lost to `bind-reply`, the candidate scan and the next launch, which refuse with `mail-delivery: io-failure: No such file or directory`; moving it back mends it, and the regular read-back makes this common. Done when a binding finds a filed letter under a custody contract for read history, or the refusal names the folder it looked in and what to run.

**Problem (A first dispatch cut by the helper's stop race has no proven route)** · `prob:lanes:helper-stop-races-the-control-close` **OPEN.** The helper's stop once refused 35 times in 100 (`helper-stop: Connection reset by peer`); the drain and the recovery of a resumed round landed, but the fixture seeds a settled dispatch, so a raced first dispatch's only route, interrupted-settlement recovery through the first-dispatch form, has never run for this state. Decide whether to prove that route or give the state its own. Done when a first dispatch raced this way recovers in a test.

**Rescue work before retirement**

**Problem (A checkpoint during interrupted removal blocks both harvest and retirement)** · `prob:lanes:checkpoint-during-removal-strands-harvest` **OPEN.** A new checkpoint can supersede an agreement while collection is `removing`. Harvest checks the agreement before recovery and retirement refuses pending work. Done when checkpoint refuses during removal or recovery records remaining paths first without unlinking. Drive private harvest through successful apply, interruption after the combined write and recovery. Verify a conflicting old agreement refuses without deletion and retirement can proceed after recovery.

**Problem (A worker's unpushed commits stay in a finished box)** · `prob:lanes:finished-box-round-publishes-unpushed-work` **OPEN.** Checkpoint and harvest cover only the registered source. With empty `checkouts` and `imports`, other commits can remain in the box alone. Both session and entry get `Permission denied`. Require recovery before ordinary boxed work resumes. Done when settlement records branches and detached heads in every clone and work tree, shows which heads the loop’s bare lacks, counts unreachable commits per clone and lets the loop choose whether to keep them. The loop can fetch preserved work with recorded authority and evidence without reopening the round or asking operations to enter the home.

**Problem (An interrupted retirement leaves the home and box behind)** · `prob:lanes:interrupted-retirement-resumes-from-its-retired-record` **OPEN.** A retirement cut after renaming the reservation left no reservation, no driver directory and a lane home with an exited box; `launch` refused the name as existing, and a retiring record without an absence plan is told to settle when its remedy is to repeat the retirement. Done when an interrupted retirement resumes from its retired record, `retire --node` then finishes, and the refusal names the retirement.

**Reject provisional plans**

**Problem (A run's plan can be read with the wrong worker)** · `prob:lanes:a-record-reader-refuses-a-provisional-worker-plan` **OPEN.** Plan loaders fill the worker uid, path owners, runtime `--user`, mail identity and door peer with the allocation's first slot and mark it `provisional-first-slot`, and nothing reads the mark; that is how boxed rounds refused `round-thread-files: session directory owner differs from worker` until one reader was repaired. Done when every production read of a worker-dependent field follows a selection or refuses on the provisional mark, and fixtures give base and allocated worker different ids.

**On return** · at node acceptance, before paired trials

**Prove execution confinement**

**Open Question (Must the workspace executor confine its commands to the workspace?)** · `open:door:whether-the-workspace-executor-runs-confined-to-its-workspace` **PARKED.** Revisit at node acceptance. The executor runs a command as the node account under mediation, not confinement, and the agent never sees what a build script, a test or a committed link does. A trial with user, mount and PID namespaces, a `bwrap` view and a delegated scope took 3 to 17 ms. Done when the joint text for the execution boundary is agreed and an acceptance on a registered node shows commands cannot reach beyond the declared view, with real builds and their cost under load.

**On return** · converted store rehearsal

**Start Claude in a box**

**Problem (Claude workers still run on the host)** · `prob:box:claude-boxed-workers` **PARKED.** Claude workers have no box yet. On the host any program with the same uid can read their sign-in and transcripts. Box harvest excludes their state. Backend selection, plan and home layout, entry dispatch, credential custody, saved-run readers and per-backend metadata have landed behind a closed gate; the program pin, the owner's sign-in trial, rounds in one home, the door's first modes, resources and harvest, the confinement cutover and the route off the runtime wrapper remain. Revisit when the converted store's rehearsal is done. Done when one loop's Claude lanes run boxed in production with stop and recovery shown.

**Problem (Which Claude program will the box run?)** · `prob:box:claude-template-pins-the-program` **PARKED.** Revisit when the converted store's rehearsal is done. The box has no measured Claude program: the template directory is recorded, but no digest-pinned program has been started, refreshed and resumed inside a box without the toolbox. Done when the pinned program runs in the box from the launcher-owned read-only `.local/bin`, its runtime dependencies are checked against the image and the SELinux bind label choice is measured or its disabled shape recorded as accepted.

**Problem (The Claude helper is accepted only with stand-ins)** · `prob:box:claude-program-binding-formats-pins-and-measures-its-hash` **PARKED.** The binding, its custody, its cache and the test-only admission seam are built and their follow-ups met; the helper has been driven only with a stand-in program. Open: the pinned program's hash wall per call and per 30 s pass, the admitted serve path inside a process namespace with its protocol failure matrix, and a stop that waits five seconds because the control listener outlives its thread. Revisit when the converted store's rehearsal is done. Done when the serve path is accepted in the namespace with the real program, the failure matrix exercises the production protocol, hash costs are recorded and stopping the listener no longer waits five seconds.

**Problem (Can boxed Claude start with only the projected token?)** · `prob:box:claude-sign-in-and-endpoints-in-the-box` **PARKED.** The owner helper reads the loop's one Claude home and publishes a token-only projection, refusing by name when the token is due; recognised credential inputs are refused at plan, launch, build and install, and the projection is withdrawn when the service ends. Unmeasured: whether the client accepts a projection without refresh fields, reloads after a rejection, and which hosts it reaches at start, refresh and resume; the proxy journal carries no run name. Revisit when the converted store's rehearsal is done. Before trial the enforcing proxy must serve the Claude host list. Done when the owner's trial records those measurements and every unlisted host is refused.

**Problem (A boxed Claude worker may start with minutes of authority)** · `prob:box:claude-print-probe-refresh-margin-measured-against-refresh-ahead` **PARKED.** The helper refuses only expired authority, so a print call that leaves the token unrotated inside the 600 s refresh-ahead window gives a worker under ten minutes and repeats the call at every preparation, round and 30 s periodic pass, up to twenty calls per helper per window and unbounded past expiry. The loop's reviewed script has not run. Revisit when the converted store's rehearsal is done. Done when the margin, the periodic contention and the expired regime are measured and the window or refusal follows them.

**On return** · store rehearsal and Claude launch

**Complete a confined Claude round**

**Problem (Can Claude resume in the same box home?)** · `prob:box:claude-rounds-resume-in-one-box-home` **PARKED.** Revisit when the converted store's rehearsal is done. No boxed Claude run has resumed a round. Done when a second round of one boxed Claude run reaches the first round's transcript in the same box home, its steering arrives as mail kept as step evidence, its branch reaches the workspace bare through the door, and the run's finished-step record is written.

**Problem (Which door modes admit Claude’s first requests?)** · `prob:door:claude-requests-take-the-floor-compliant-first-modes` **PARKED.** Revisit when the converted store's rehearsal is done. No boxed Claude run has sent a door request. Done when its requests enter each class at the audit or allow first mode recorded for the loop, the door's records and the triage agent read them without a backend-specific path, and enforcement is admitted only after agreeing adjudicated labels accumulate for Claude requests.

**Problem (Claude’s resource use and harvest remain unmeasured)** · `prob:box:claude-resources-and-harvest-measured` **PARKED.** Revisit when the converted store's rehearsal is done. Harvest of Claude worker state is proved only on synthetic contracts; no real Claude run has met the box's memory, process and CPU limits. Done when a real boxed Claude run is measured against those limits and its harvest keeps sources, outbox and inbox while excluding scratch, sessions and credentials.

**Problem (Is the outer box enough to confine Claude?)** · `prob:box:claude-confinement-cutover-disables-the-inner-sandbox` **PARKED.** Revisit when the converted store's rehearsal is done. The confinement case has not run for Claude. Done when the exercise shows the mode, an in-home destructive canary and refused outward and mount escapes for a boxed Claude run, and new boxed Claude dispatches then run with the inner sandbox and command approvals off, observed in the effective settings.

**On return** · store rehearsal and trial box

**Deliver the right instructions**

**Problem (Boxed workers get an older rulebook)** · `prob:box:pinned-worker-rules-follow-read-back-and-signing` **PARKED.** The charter pinned into every box says to read `brief.txt` and not to carry it out, and has no read-back gate, no commit-signing scope and no session-tool rule, which the host charter carries; only a brief's opener supplies them. Changing it changes every loop's template digest. Revisit when the converted store's rehearsal is done. Done when the pinned charter carries the adopted read-back, signing and session-tool rules and its template pin is rolled out with a compatibility note.

**Problem (A boxed worker guesses its loop's address)** · `prob:box:a-boxed-worker-is-told-where-its-reply-goes-and-what-it-may-write` **PARKED.** A worker wrote a full source identifier as recipient and the service refused it as `invalid-name`; nothing tells a worker its loop's mail address or that only `.cache/work` is writable, so loops repeat both in every letter, and the first boxed run lost two rounds. Revisit when the converted store's rehearsal is done. Done when the launch gives the worker its loop's address and its writable places.

**Open Question (How does a boxed worker know a steering letter is verified?)** · `open:box:in-round-steering-delivery-evidence` **PARKED.** The rules say only journal-verified mail from the worker's loop steers it, but nothing tells a worker in a running round how to recognise that, and whether it can ask the service for a verification of its own address is untraced; filename and mode alone prove no sender. Revisit when the converted store's rehearsal is done. Done when a concept settles the evidence and the worker rules state it.

**Problem (A boxed worker's report is refused `io-failure: Permission denied`)** · `prob:mail:a-workers-letter-is-ingested-whatever-mode-its-writer-gave-it` **PARKED.** A worker's letter written with an owner-only mode, as the box's private umask makes it, is refused at ingestion. Mode 0640 permits ingestion. Revisit when the converted store's rehearsal is done. Done when the box's mail path delivers a letter whatever mode its writer gave it, or the send fails visibly to the worker.

**On return** · doors installed for paired acceptance

**Check door registration**

**Problem (Setting up a loop's first door takes twelve hand steps)** · `prob:door:a-loops-first-door-is-set-up-from-a-listing-of-what-is-missing` **PARKED.** A first door needs four protected files, two registrations, a hard-linked key, a rubric publication, a registry entry and a floor only the owner can set; no command lists what is missing or removes a door, and neither the door unit nor the vendor proxy unit is enabled, so neither comes back after a reboot. Revisit when doors are installed for the paired acceptance. Done when a dry-run command lists in order what a loop's first door still lacks, and a command removes a door.

**Problem (A door installs cleanly and then refuses every routed request)** · `prob:door:install-door-validates-the-compute-registration` **PARKED.** `install-door --dry-run` and the install check only `node_root`, while the door's reader requires `compute_environment` to hold exactly RUSTUP_HOME, PATH and PUBLIC_PACK_TEST_LINTER; a registration written by hand installs and then answers `door-compute-unregistered` to every routed request, Git included, with the cause only in the service's journal. Revisit when doors are installed for the paired acceptance. Exercise a mismatched grant before contact and explain that matching local names cannot prove the remote node’s identity. Done when the install reads the registration with the door's own reader and names missing or extra keys, and a route that cannot load says why in the reply.

**Problem (A blocked door install preview hides what it would change)** · `prob:door:installer-preview-reports-the-admission-while-blocked` **PARKED.** `install-door --dry-run` with a started run reads `blocked`, lists the busy runs and nothing else: no `agent_program_admission`, no actions, and no word on what a round cut by a vendor limit needs to settle. Revisit when doors are installed for the paired acceptance. Done when the preview shows the admission and its actions beside what blocks it, and names the settling each busy run needs.

**Problem (My door refuses compute until I register a linter I never use)** · `prob:door:a-doors-compute-environment-holds-what-its-loop-registers` **PARKED.** Revisit when doors are installed for the paired acceptance. I see `compute_environment requires RUSTUP_HOME, PATH and PUBLIC_PACK_TEST_LINTER` at a door whose repositories have no pack tests. The third name belongs to the tests of this repository. Done when a registration with only the toolchain home and path is accepted, a loop can add the variables its own work needs, and a loop that runs the pack tests still gets the linter path.

**Keep the selected proxy running**

**Problem (Which installed proxy does a box actually run?)** · `prob:box:the-vendor-proxy-a-boxed-run-uses-is-the-one-the-deploys-install` **PARKED.** Revisit when doors are installed for the paired acceptance. An older installation can still select a stale proxy beside the lane program. `install --pilot LOOP --move-proxy` moves an idle installation since 0.14.0, but selection still prefers that sibling, and a moved installation then refuses `proxy-program` after each host install until its record is refreshed by hand. Done when every installation follows the release's proxy across an install without a manual refresh, selection no longer prefers the sibling, and a launch refuses a differing proxy version naming the move.

**Problem (I cannot identify the running proxy build)** · `prob:box:proxy-runtime-build-provenance-visible` **PARKED.** Revisit when doors are installed for the paired acceptance. The lane program has no read-only route to the release's build records, so an operator cannot tell whether the installed vendor proxy is the release's build. Done when a command compares the installed proxy executable with its recorded build provenance and names a difference.

**Problem (A restarted service can lose its program path)** · `prob:box:a-service-unit-keeps-its-program-path-across-restarts` **PARKED.** Revisit when doors are installed for the paired acceptance. A vendor service unit keeps a lane program path whose bytes may change before its next restart, and nothing admits the new bytes; a refusal at the proxy's own start was rejected. Done when the recorded binding and the executable a restart reads cannot disagree unseen.

**Problem (Proxy rotation can overlap a configuration write)** · `prob:box:proxy-rotation-excludes-concurrent-configuration-writes` **PARKED.** Revisit when doors are installed for the paired acceptance. Since 0.14.0 a changing rotation holds the configuration lock shared through handover and dispatch, up to an hour's worker budget, so successive holds can starve an installer and a record-only refresh can make a nested launch refuse `install-busy`. Done when the hold's bound is stated or shortened, and tests show a production-entry hold spanning a full rotation, an exclusive holder leaving reconciliation's reservation untouched and an installer refusing mid-rotation before it writes.

**Problem (What happens to enforcing rounds if the proxy dies?)** · `prob:box:a-vendor-proxy-crash-ends-live-enforcing-rounds` **PARKED.** Revisit when doors are installed for the paired acceptance. A changing launch or rotation runs in a transient unit bound to the vendor service with a control-group kill, so any stop, restart or crash of that service ends every live enforcing round, and the guide does not say so; an operator reads it as a lost connection. Done when the loop has decided whether rounds should survive a proxy restart, and the guide states the resulting binding, its consequence and the idle proof before a planned move.

**Problem (Proxy refresh refuses a withdrawn image without a way forward)** · `prob:install:pilot-proxy-refresh-repins-withdrawn-vendor-image` **PARKED.** Revisit when doors are installed for the paired acceptance. `superloop-lane install --pilot --refresh-proxy LOOP --dry-run` refuses `build-input: vendor image program` when the recorded Codex image was removed by a vendor update, and tells the operator to restore a release that no longer exists. Done when a supported command pins the pilot to an available vendor image and the refusal names it.

**Problem (The first boxed round after a boot fails in 13 s)** · `prob:lanes:launch-checks-vendor-proxy-readiness-after-a-boot` **PARKED.** Six minutes after a boot a boxed round failed with `failed to refresh available models: request timed out` and a socat broken pipe; a fresh round then ran normally. Revisit when doors are installed for the paired acceptance. Done when launch checks the vendor proxy with a bounded request before the first round after a boot and refuses with a named readiness cause.

**Rehearse launch through harvest**

**Problem (Box sign-in convergence strips vendor execute bits and prints raw names)** · `prob:box:signin-convergence-keeps-vendor-execute-bits-and-prints-names-safely` **PARKED.** Revisit when doors are installed for the paired acceptance. The 0.9.0 review found that convergence sets every sign-in file to owner read and write, removing the execute bit from vendor plugin scripts; refusals print entry names raw, so terminal escapes in a plugin name reach the operator; and a non-UTF-8 name needing repair panics the private child without a path. Done when convergence keeps measured execute bits, names are escaped, a non-UTF-8 name refuses by path, and the full-install and repair writers bound their own reports.

**Problem (A clean dry run, then ``crun: sethostname: Invalid argument``)** · `prob:lanes:dry-run-bounds-every-name-derived-from-the-run-name` **PARKED.** A 39-character run name passed `--dry-run` and failed the real launch at bound-source, because the container hostname `lane-LOOP-RUN` exceeds 64 bytes; run names are checked only up to 64 bytes themselves. Revisit when doors are installed for the paired acceptance. Done when the dry run checks every name derived from the run name and refuses with the limit and the longest admissible length.

**Problem (A boxed launch fails `did not become ready` with nothing after it)** · `prob:lanes:a-boxed-launchs-helper-readiness-wait-tells-a-slow-helper-from-a-stuck-one` **PARKED.** One of five staggered launches failed at `helper-start` after 30 s of waiting, the refusal one line with no helper output, and a relaunch worked; a loop's watcher noticed the failed launch five hours later. Revisit when doors are installed for the paired acceptance. Done when the refusal names the helper's last stage, a helper still advancing is waited for within the launch's budget, and the helper's start time is measured under one and five concurrent launches.

**Problem (A launch that fails early leaves no reason in the run)** · `prob:lanes:launch-records-an-early-failure-reason-in-the-run` **PARKED.** A resumed boxed launch under a `systemd-run --user` unit exited 1 after 2 s with its reason on standard output only, so the journal held just the exit, and the run kept `round-launch-resume.json` with no account of why. Revisit when doors are installed for the paired acceptance. Done when a launch failing before its container starts writes its refusal into the round's launch record and to standard error.

**Problem (Every harvest refuses `.matrix-guard is an unexpected fixed input`)** · `prob:lanes:harvest-admits-the-matrix-probe-guard` **PARKED.** The launch's bound-source probe leaves `.matrix-guard` and the initializer `brief.txt` in the home, and the harvest admits neither, so loops checkpoint and retire instead. Revisit when doors are installed for the paired acceptance. Done when a fixture creates a home with the production initializer and probe and the harvest collects it.

**On return** · trial template before route activation

**Check formatting inside the box**

**Open Question (A boxed worker waits minutes for a lint answer that takes under a second)** · `open:box:where-a-boxed-worker-finds-its-linter` **PARKED.** One formatted line cost two letters and a handoff, because nothing places `superloop-lint` in the worker's home. Proposed: the installed linter and its build record travel read-only in the runner template. Two conditions came with it: check the image at every template publication, and compare the verdict with the host's, because the linter's Python reader uses the image's interpreter. Revisit before the boxed route is enabled. Done when a boxed worker runs the check and the formatter on its own clone, sees which linter build answered, and gets the host's verdict on a fixed sample.

**On return** · store rehearsal then paired doors, boundary, backend proofs and comparison

**Reopen ordinary boxes**

**Problem (When can I run ordinary work in a box again?)** · `prob:door:boxed-production-resumes-after-history-independent-acceptance` **PARKED.** Boxes are not ready for ordinary work because door calls can read the entire growing request history under lock. Revisit when the converted store's rehearsal is done. For each decided request record class, route and separate queue, judgement and execution walls. Done when real callers pass the growth checks of (`req:requeststore:serial-speed-evidence`), paired rounds meet the adopted host comparison of (`dec:door:the-door-is-measured-against-the-unmediated-host-worker`), and operations confirms the installation and tells every loop.

**On return** · boxed Claude trial accepted

**Remove the old Claude wrapper**

**Problem (Claude still depends on the runtime wrapper)** · `prob:box:claude-lane-route-leaves-the-runtime-wrapper` **PARKED.** Revisit when the boxed Claude trial is accepted. Boxed Claude dispatch still has no route of its own beside the runtime wrapper's Claude entry. Done when producing Claude dispatch no longer launches through the wrapper, and a remaining-caller and live-install test shows the wrapper kept only where an owner's interactive use calls it.

**On return** · boxed production resumes

**Diagnose interrupted box launches**

**Problem (Two launches started together: `uid-race ... dry-run again`)** · `prob:lanes:concurrent-launch-worker-uid-race` **PARKED.** Two boxed launches of one loop within seconds refuse one with `prepare-home: ... uid-race: worker UID N is no longer the first available identity; dry-run again`; nothing is left behind. Stagger launches to reduce contention. Intervals of up to 80 s have been used. Revisit when boxed production resumes. Done when a launch claims its worker identity atomically, so two launches side by side both start, shown by a fixture.

**Problem (A host sleep fails a boxed round)** · `prob:lanes:host-sleep-fails-boxed-codex-run` **PARKED.** Host drivers survive a sleep, but a boxed Codex round ended `FAILED` after a 507 s gap (`write_stdin failed: Unknown process id`, `thread ... not found`), and after another wake a boxed vendor stream showed no event at all. Revisit when boxed production resumes. Done when a boxed round cut after a measured suspend gap resumes its thread, and after a wake its stream resumes or is ended and named within a bound.

**Problem (A boxed attempt that stopped says nothing of why)** · `prob:box:the-helpers-attempt-evidence-names-its-stop-cause` **PARKED.** The helper records `attempt-wall` when the wall ends an attempt, but a cancellation before the drain branch leaves no cause, so two unexplained test failures at one commit could not be told apart from a recurrence. Revisit when boxed production resumes. Done when every stop of an attempt records its cause in the attempt evidence.

**Problem (A healthy box round's stderr carries a socat connection-reset line every minute)** · `prob:box:box-control-heartbeat-reset-noise` **PARKED.** Revisit when boxed production resumes. A cleanly finished boxed round's stderr carried `socat … E read(6, …): Connection reset by peer` about once a minute, 42 lines in one round on 2026-10-15. The only `socat` in the box is the loopback forwarder to the vendor proxy socket in `box-init`, so the earlier blame on the control heartbeat is unproved. Done when the resets' source is named and a healthy round's stderr carries no error lines.

**Problem (A slow launch cannot say which step grew)** · `prob:lanes:a-launch-reports-each-preparation-steps-wall` **PARKED.** A boxed launch reports one total wall, so when `prepare-home` took 62 to 65 s on a busy host nobody could read what a quiet launch spends there or which stage grew. Revisit when boxed production resumes. Done when a launch's report, on success as on refusal, carries the wall of `prepare-home`, `prepare-runtime` and each `bound-source` stage.

**Warm a new workspace**

**Problem (A work-scoped run starts without its mirror, remote or package cache)** · `prob:door:a-work-scoped-run-has-its-mirror-remote-and-package-cache` **PARKED.** A work-scoped launch creates no mirror on the node and gives the worker's clone no remote for it, the launch preview with `--door-scope work` does not print the clone remote, and the node's Cargo home starts empty, so offline builds fail on the first missing crate. Revisit when boxed production resumes. Done when launch or the scope change makes the mirror and remote, the preview prints them, and the package cache is filled by the tools or askable through the door.

**Problem (An offline build failure does not say which Cargo home it used)** · `prob:door:offline-compute-refusal-names-the-cargo-home-it-resolved-against` **PARKED.** A loop fetched a crate into its account's default Cargo home and the door's compute still failed with `failed to select a version`, because it uses the Cargo home under the registered compute root. Revisit when boxed production resumes. Done when the failure names the Cargo home it resolved against and the judged `cargo fetch --locked` step that fills it.

**Problem (Every door lane starts with a cold build)** · `prob:door:workspace-placer-is-reviewed-apart-from-the-door` **PARKED.** A door lane's first compute request builds the whole workspace from nothing; one lane's first `pins activate` took 315 s, mostly compiling. The own-path placer and its census exist; the invalidation measurement, a seed publisher with its own node account, any namespace holder and acceptance remain. Revisit when boxed production resumes. Done when a measurement decides whether a seed pays and, if it does, placed lanes start from a seed built from reviewed commits, never from an earlier run's output.

**On return** · boxed production resumes and route census

**Upgrade a running door**

**Problem (A running box keeps the run context it was launched with)** · `prob:door:a-running-boxs-run-context-is-republished-by-a-command-of-the-loops` **PARKED.** Launch publishes a declared run's context into its box, and no command of the loop's can replace it for a running box; it is written by path although a protected directory descriptor is held, and a launch killed while publishing leaves a temporary file the box can see. Revisit when boxed production resumes. Done when a loop command republishes the context through the held descriptor and the stub reads it at each request.

**Open Question (Can each door move to a new release when it is idle?)** · `open:door:a-door-moves-to-a-new-release-at-its-own-idle-boundary` **PARKED.** Every release stops all doors together for a door step, because every door's pinned copy calls the one requests helper an install replaces. Revisit when boxed production resumes. Done when it is decided whether a door swaps at its own idle boundary with its pinned helper kept until the last door has moved.

**Problem (Legacy requests hold box guards during judgement)** · `prob:door:w5-legacy-compute-route-removed-after-a-census` **PARKED.** A legacy compute request waiting for judgement holds its box's guards for the whole wait, where a workspace request releases them; and a registered round can still download a missing toolchain, because the refusal was kept out of the frozen payload. Revisit when boxed production resumes. Done when a census shows no loop uses the legacy route, the route is removed, and a non-frozen owner refuses toolchain downloads.

**On return** · boxed production resumes

**Detect an idle boxed round**

**Problem (An idle boxed round reads as success)** · `prob:box:first-dispatch-prompt-asks-the-worker-to-carry-out-its-brief` **PARKED.** Two first dispatches ended at exit 0 after 188 s and 132 s with no change and no report, and both were reported as plain success. Revisit when boxed production resumes. Try the common report field ‘work observed: none’. Done when a round that ends with no change and no report section is reported apart from success.

**On return** · boxed production resumes after Claude and a supervised trial

**Assess another worker program**

**Open Question (Antigravity runs only on the host)** · `open:box:antigravity-runtime-custody-and-door-routes` **PARKED.** Revisit when boxed production resumes. `superloop-lane driver start --backend agy` runs only on the host; its guide says the boxed runtime remains unavailable. One trial consumed most of a weekly model allowance. Decide the pinned program and image, file-backed sign-in kept outside the box, an endpoint allowlist through the vendor proxy, whose enforcing unit serves one backend's host list, and the inner sandbox switched off inside the checked box. Done when one supervised boxed Antigravity round starts, refreshes, resumes and stops through the box's existing owners with only registered outward routes, and an unsupported activation refuses before launch.

**On return** · new box option requested

**Keep old runs readable**

**Problem (How can an old pinned run accept a new box option?)** · `prob:box:a-changed-box-option-has-a-route-for-runs-pinned-before-it` **PARKED.** Revisit when a change needs a new box option. A protected run whose plan lacks a newly required box option refuses `plan-read` on an ordinary resume after the upgrade; `repair` does not rewrite the plan and `--repin-door` covers only the door's parts. A cut adding one option turned 46 pinned fixtures red, so the loop decided not to deploy a release that strands runs. Done when a digest-bound repin, or a means that leaves the pinned vector alone, carries existing runs across a changed box option.

## Declined · `sec:toolsbacklog:declined`

**Claim (A no-op push was refused only because of mixed door versions)** · `claim:door:no-op-push-refusal-was-the-mixed-version-pair` **DECLINED.** The refusal was seen on a door service older than its stub; a real-Git regression through the production route holds the no-op push, and later failing no-op pushes met the request-store wall instead. Reopen when a no-op push to a door whose service and stub match is refused at the end of its exchange.

**Claim (a boxed Codex round re-logged one orphaned custom tool call output at every turn)** · `claim:lanes:codex-orphan-tool-call-output-measurement` **DECLINED.** One round logged `Orphan custom tool call output` 457 times and finished; nothing showed a cost. Reopen when the message recurs or a round's context is shown to grow from it.

**Claim (Lane harness frictions of the gateway era are re-measured under the current drivers)** · `claim:lanes:gateway-era-harness-frictions-remeasured` **DECLINED.** The empty read-only entries at a worktree root and the refused writes under `.vscode/` are the Claude sandbox's protected-name placeholders, not a driver's doing. Reopen when a tools driver itself leaves files in a worktree or blocks a Git operation.

**Goal (A study worker reads the forge itself, read-only)** · `goal:homes:read-only-forge-wrapper` **DECLINED.** It would need a second token per loop, a wrapper and a sandbox exception. A loop can place the issue or pull request as a file, and the worker's result can be checked against exactly that file. Reopen when a loop shows a study that placed files could not serve; the shape then is a read-only token per loop behind one named wrapper, never open network access.

**Open Question (Whether the dependency list needs a word for tools that only tests look up)** · `open:build:census-lookup-kind-for-test-path-tools` **DECLINED.** `gpg` in a test is listed like a program the test brings along. The list is still complete. Reopen when a missing system tool makes a test fail and the list did not name it.

**Open Question (Whether the tools explain a refusal while Rust is being updated)** · `open:build:system-toolchain-update-refusal-cause` **DECLINED.** For about 33 seconds of an update every Cargo command says that its program does not fit the toolchain. Running it again helps. The message is the toolchain's. Reopen when a tools command leaves something half done because of it.

**Open Question (Which policy change needs an owner boundary?)** · `open:commandcontracts:policy-encoder-owner-scoped-change` **DECLINED.** No concrete change could be identified. Reopen when policy code meets an owner-scoped encoding boundary.

**Open Question (Whether we prefer newer Rust libraries as a rule)** · `open:docs:modern-rust-library-preference` **DECLINED.** Every new dependency is weighed on its own and entered in the reviewed ledger. A general preference would decide none of them. Reopen when two changes argue about the same choice.

**Open Question (Whether the published history is rewritten because it names loops and a machine)** · `open:docs:published-history-is-rewritten-for-private-names` **DECLINED.** Earlier releases include loop and machine names and account numbers. These identifiers do not grant access. A rewrite would break every signed tag and would not reach the copies that people already have. Reopen when a published file is found to hold a secret or a person's data.

**Open Problem (Bundles whose argv differs per run would need an argv-template approval tier)** · `open:gateway:gateway-argv-template-approval-tier` **DECLINED.** Recurring gateway bundles are promoted once with `approve --promote`, vetted against the deny list, and then run without a verdict; templates with bounded slots would add a tier to the trust boundary that no loop has shown it needs. Reopen when a loop shows that promotion fails for bundles whose argument vector differs per run.

**Open Question (Should a differently spelled Claude charter link be accepted?)** · `open:homes:claude-charter-link-alias` **DECLINED.** A charter link written with `$HOME` instead of the prepared absolute target refuses even when it reaches the same file; that fails closed, and recognising spellings would widen what counts as a managed route. Reopen when a loop's home is refused for this spelling.

**Open Problem (A run in the interrupted-settlement state cannot be answered by letter)** · `open:lanes:interrupted-settlement-letter-route` **DECLINED.** The budget no longer kills a round, so a launcher dies only with the host session, which ends the box too; no working worker is left to answer. Reopen when a boxed worker is found working after its launcher has gone.

**Open Question (Should per-loop worker charters use a registry field?)** · `open:lanes:per-loop-worker-charter-registry-field` **DECLINED.** Workers follow the instance publication and no estate has asked for a charter per loop. Reopen when an estate needs a per-loop charter; the owner-held registry row would then carry it.

**Open Question (An empty outgoing letter is refused before delivery)** · `open:mail:empty-outgoing-letter-refusal` **DECLINED.** An empty letter is delivered as written; no sender has reported content lost that way, and a refusal would add a rule without a case. Reopen when a sender reports an empty letter that should have carried content.

**Open Question (An outgoing I/O failure and a completed delivery are reconciled)** · `open:mail:outgoing-io-failure-after-delivery` **DECLINED.** One sender saw `io-failure` for a letter that was nevertheless delivered; without the letter's name and minute the return and delivery records cannot be read. Reopen when such a refusal is reported with the letter name and minute.

**Open Question (Does a loop entry supply an inbox wait command?)** · `open:watchers:entry-inbox-wait-command` **DECLINED.** A new loop's entry had no `inotifywait`, and its recipe fell back to 30-second listings, which delivered every letter. Reopen when a recipe misses a letter or a wait of seconds is needed.

**Problem (A boxed lane's letter-inbox callback cannot initialise inotify and polls once a second)** · `prob:box:box-inotify-init-denied-letter-poll` **DECLINED.** Inside a box the inbox watch failed (`inotify_init` refused on 2026-10-26, errno 24 on 2026-11-27) and fell back to bounded listings once a second. Nothing failed: bounded listings are the documented fallback and the read-back gate needs no inotify. Reopen when a boxed waiter's polling costs measurable time or misses a letter.

**Problem (An exercise record carries a digest of sign-in bytes)** · `prob:box:exercise-projection-digest` **DECLINED.** The Codex credential exercise prints `projection_digest`, a SHA-256 of the projected token file; a digest of a high-entropy token gives no authority and lets the exercise show the worker's copy matches. Reopen when such a digest leaves the owner's records.

**Problem (The lane box build-out's review residuals and trial frictions)** · `prob:box:lane-box-build-out-residuals` **DECLINED.** These October findings of the first box bite were never reproduced, and the box route has since been rebuilt. The entry's driver check still follows a link and accepts any execute bit, but the driver path and its file belong to the host account that configures them. Gateway waits and Codex sign-in homes have their own items. Reopen when a boxed trial meets one of these again, or the driver path becomes writable by another account.

**Problem (Build directories fill the disk)** · `prob:build:a-warm-build-target-is-trimmed-to-its-live-generation` **DECLINED.** Each account has a quota visible with `df` and manages its own trimming. Reopen when account limits no longer isolate build storage.

**Problem (The census skips an install map that is not there)** · `prob:build:census-refuses-an-absent-unclassified-map` **DECLINED.** A declared map with a wrong path is passed over without a word. The tools install without maps now. Reopen when a repository with maps uses this census.

**Problem (The same hook sources gave two different programs)** · `prob:build:claude-hook-digest-not-reproducible` **DECLINED.** In October two builds of unchanged sources differed. A digest therefore proves which file is installed, not that nothing changed in it; the source commit in the build record does that. Reopen when somebody must rebuild a release and compare it byte for byte.

**Problem (The rendered rulebook cites in two forms)** · `prob:build:rulebook-render-emits-one-citation-form` **DECLINED.** A citation of an imported statement carries its repository in brackets, a local one does not. That is a difference with a meaning. Reopen when the rendered text comes near its size limit and shorter citations would help.

**Problem (A server build lists install steps that it never runs)** · `prob:build:workspace-move-small-findings` **DECLINED.** The steps do nothing there. Two cases of the priority wrapper are not tested with a marker present. Reopen when an install on a server fails or changes a file because of such a step or a present marker changes the wrapper arguments incorrectly.

**Problem (A sub-conversation can hang under the wrong call in an exported chat)** · `prob:desktop:chat-export-pairing-residuals` **DECLINED.** If a damaged transcript holds two calls with the same identifier, both get the same sub-conversation; the text itself is not lost. Checking counts cannot prove nearest-first pairing. A library limit below the CLI minimum can also lose the first multibyte character without counting it. Reopen when an exported chat shows a sub-conversation in the wrong place or a library caller needs limits below the CLI minimum or reports an uncounted character.

**Problem (A read-only check of the desktop tool failed once and did not say what changed)** · `prob:desktop:desktop-fixture-ignores-atime` **DECLINED.** On 22 October `sessions_dry_run_roots_live_forks_and_merge` ended with `read-only command changed bytes or metadata`; the same tree had passed twenty minutes before. The program promises to leave even access times alone, so the test compares them on purpose. Reopen when it is red again, and let the message then name the file and the value that changed.

**Problem (Two workers enter the same kind of test under different changelog headings)** · `prob:docs:contributing-guide-names-the-changelog-section-of-a-regression-pin` **DECLINED.** A change that only adds a test says `installed programs are unchanged`, and that sentence is what an installer needs, whichever heading it stands under. Reopen when somebody misread a release because of the heading.

**Problem (A count of lint findings is too low because the build stopped early)** · `prob:docs:lint-site-measurement-names-its-lower-bound` **DECLINED.** Cargo does not lint a crate whose dependency failed, so one pass gives a lower bound; `--keep-going` gives more. Only a compiler move needs such a count, and its next pass shows the rest. Reopen when a plan went wrong because of such a number.

**Problem (The 0.14.0 release text names its new forms)** · `prob:docs:reply-release-text-names-its-forms` **DECLINED.** The 0.14.0 section lacks a line for the `reply-designation-row` refusal and a rollback statement; the omission matters only for rollback to 0.13. Reopen when a rollback across it is planned.

**Problem (Door credential test chapters)** · `prob:door:credential-test-chapters` **DECLINED.** A retry test with a due source, a receiver leaving other names alone, an argument vector free of token text, probe leftovers after a killed exercise and a harness's stale ssh configuration met no failure since 0.8.0. Reopen when one hides a defect.

**Problem (The numbered publication primitive pays its barrier twice)** · `prob:door:numbered-publication-primitive-follows-its-caller` **DECLINED.** The library primitive repeats the predecessor directory sync for each successor, reads all predecessor bytes to check existence and has no reclamation of crashed staging names; no command uses it, and the serial engine commits through its own database. Reopen when a caller adopts the primitive.

**Problem (A new timing field in the node's answer would break the re-pin digest)** · `prob:door:repin-observer-evidence-filters-every-timing-key` **DECLINED.** The re-pin observer evidence removes the node's `host_wall_seconds` and `wall_seconds` by name, where the retirement filters every wall or elapsed key; this is correct for today's answer, and a new timing field would refuse as a changed digest rather than pass unseen. Reopen when the node's answer gains a timing field.

**Problem (Converting a large request store needs a plan that holds every file at once)** · `prob:door:request-rewrite-plan-scales-with-retired-custody` **DECLINED.** The legacy schema rewrite put every custody file's before and after images into one plan; a 19.9 MiB store met the old 32 MiB ceiling and the hotfix raised it to 128 MiB. The serial store's one conversion replaces that rewrite and keeps all evidence in the canonical store (`dec:requeststore:serial-retained-evidence`). Reopen when converting a production store meets a plan, journal or helper input bound.

**Problem (The quick-allowance switch carries policy evidence)** · `prob:door:w3b-quick-allowance-switch-carries-policy-evidence` **DECLINED.** A quick allowance is served since 0.12.0 with its tables bound by canonical digest to the loop's `workers.toml` and the run's grant, and `superloop-lane workspace-digests LOOP` prints those digests; no evidence beyond them was ever specified. Reopen when a loop needs a quick allowance whose grounds the digests do not carry.

**Problem (Other tests may look at a socket before a parallel test has let it go)** · `prob:gates:descriptor-tests-bound-only-what-they-opened` **DECLINED.** A program started by a parallel test holds a copy of every open file for a moment. A test that drops its end and looks at once can then be red without a fault. The known ones are repaired. Reopen when such a red appears again; the remedy is to shut the socket down instead of dropping it.

**Problem (A copied build checks another checkout)** · `prob:gates:gate-form-reuses-a-meson-build-directory-only-where-it-was-configured` **DECLINED.** The gate configures each checkout separately. Reopen when a copied build directory is reused without configuring it for its own checkout.

**Problem (A lock change looks like a failed test)** · `prob:gates:gate-setup-names-a-lock-change` **DECLINED.** Cargo already names the changed lock. Reopen when a caller mistakes setup failure for a red test again.

**Problem (One test home of the proxy move takes its modes from the umask)** · `prob:gates:proxy-move-fixture-modes-are-explicit` **DECLINED.** Under an unusual umask the interrupted-move test can fail on a file it did not mean to test. It fails loudly and hides nothing. Reopen when that test is red on somebody's machine because of the umask.

**Problem (The proxy move is not tested for every state of its lock file)** · `prob:gates:proxy-move-lock-tests-cover-present-and-absent-states` **DECLINED.** With a very strict umask the lock could be created without the owner's write bit, and a later command then refuses with `generation lock must be an owner-private regular file at mode 0600`. The refusal names the file and the remedy, and nobody has met it. Reopen when that refusal appears on a machine where no one changed the file's mode.

**Problem (Two route tests compare only a part of the refusal)** · `prob:gates:routes-contract-registry-substring-assertions` **DECLINED.** The tests look for `registry-table: missing ## Node routes` inside the output instead of comparing the whole line. Extra words in that refusal would pass unseen and harm nobody. Reopen when a wrong route refusal reaches a user past these tests.

**Problem (Should the settlement test require an exact wall value?)** · `prob:gates:settle-roundtrip-requires-exact-wall` **DECLINED.** Only wall_seconds receives a small floating-point tolerance. Requiring exact equality adds no evidence about the other fields. Reopen when the tolerance masks a real duration discrepancy or exact representation becomes part of the contract.

**Problem (The door's acceptance script runs only by hand)** · `prob:gates:superloop-door-acceptance-script-unmeasured` **DECLINED.** ``command_door.py`` compares callers of the built program and needs two provisioned accounts, so no suite runs it; its README names it as a manual step. The door's protocol and refusals are checked in every battery. Reopen when a release carries a door fault that this script would have shown.

**Problem (The permission probe's test helpers keep small doubts)** · `prob:gates:topology-suite-load-sensitive` **DECLINED.** A failed second sampling is remembered for the whole run and a trial already running keeps its old limit. Both make a test red on a very busy machine and neither hides a wrong permission verdict. Reopen when a ceiling classification fails after the 20-second probe repair or a cached sample failure masks the next trial.

**Problem (A closed gateway lane leaves its target behind)** · `prob:gateway:closed-lane-target-directory-outlives-registration` **DECLINED.** We know of nobody who runs lanes through the gateway. Reopen when a loop runs lanes through the gateway again.

**Problem (Gateway approvals can stall)** · `prob:gateway:gateway-approve-watchdog` **DECLINED.** We know of nobody who runs lanes through the gateway. Reopen when a loop runs lanes through the gateway again.

**Problem (Gateway acknowledgement is slow)** · `prob:gateway:gateway-day-frictions` **DECLINED.** We know of nobody who runs lanes through the gateway. Reopen when a loop runs lanes through the gateway again.

**Problem (A second loop needs a gateway)** · `prob:gateway:gateway-serve-per-loop` **DECLINED.** We know of nobody who runs lanes through the gateway. Reopen when a loop runs lanes through the gateway again.

**Problem (Liveness options, atomic request reads and stop records landed, the gwfix2 review residue is carried by no item)** · `prob:gateway:lane-gateway-liveness-frictions` **DECLINED.** We know of nobody who runs lanes through the gateway. Reopen when a loop runs lanes through the gateway again.

**Problem (A renamed loop needs its host settings changed)** · `prob:homes:a-loop-rename-runs-its-host-half-from-the-registry-row` **DECLINED.** Name continuity matters only across a rename. Reopen when another loop rename is planned.

**Problem (Cache migration lacks an isolated live trial)** · `prob:homes:cache-migration-live-act-and-fixture-isolation` **DECLINED.** Only installations predating the cache move are affected. Reopen when a home still needs migration.

**Problem (Cache migration trusts the final directory alone)** · `prob:homes:cache-migration-pins-declared-runs-root` **DECLINED.** Only installations predating the cache move are affected. Reopen when a home still needs migration.

**Problem (Cache migration hides the failing stage)** · `prob:homes:cache-migration-refusals-name-their-stage` **DECLINED.** Only installations predating the cache move are affected. Reopen when a home still needs migration.

**Problem (A loop's Claude lane home carries no keys directory where its face describes one, so its session-alias stanza names the worker key under lanes/keys)** · `prob:homes:claude-home-keys-directory-matches-the-face` **DECLINED.** A Claude home's ssh stanza names the worker key that the loop's routes row records, so no `keys/` directory is needed in the home; a face that describes one is the loop's document to correct. Reopen when a rendered stanza names a key that the routes row does not.

**Problem (No test pins that a Claude home move applied under a held lock leaves no pending move record)** · `prob:homes:claude-home-move-apply-under-lock-untested` **DECLINED.** The guide states that an apply refused under a held lock writes no `move-record.json`; no test holds it, but every Claude home has moved and a stray record would show itself at the next move. Reopen when a whole Claude home is to move again.

**Problem (The Claude home move leaves links into the previous home dangling)** · `prob:homes:claude-home-move-inbound-links` **DECLINED.** The move rewrote spellings only inside the moved home, so one loop's Codex key link into its old Claude home dangled; the loop repointed it, and every Claude home now sits in its loop's configuration tier. Reopen when a whole Claude home is to move again: its preview then names inbound links under the loop's configuration directory.

**Problem (A moved Codex home keeps absolute rollout paths, so a pre-move thread cannot resume)** · `prob:homes:codex-rollout-paths-survive-home-move` **DECLINED.** After the October home move `codex exec resume` of an older thread refused `no rollout found` (-32600) because `state_5.sqlite` kept the old paths; a one-time rewrite repaired nearly all threads. Reopen when a Codex home is to move again: the move then rewrites `rollout_path` or the check reports one outside the home.

**Problem (Nothing checks which service tier Codex uses)** · `prob:homes:codex-service-tier-default-checked` **DECLINED.** The tools do not write this setting and the vendor default needs no repair. Reopen when a home is found with another tier, or a bill shows one.

**Problem (A door entry can race cache migration)** · `prob:homes:door-entry-ensures-roots-before-migration-act` **DECLINED.** Only installations predating the cache move are affected. Reopen when a home still needs migration.

**Problem (The entry's stop report goes through a path)** · `prob:homes:entry-stop-report-channel-pin-rule` **DECLINED.** When I press Ctrl-Z, the inner half of the entry writes the signal into a small file that the outer half reads by name. The directory is created exclusively for me with mode 0700, so nobody else can exchange it. Reopen when the report directory can lie where another account may write.

**Problem (The report of `verify` can be misread)** · `prob:homes:fresh-loop-entry-frictions` **DECLINED.** It shows my own directories with owner 0, which is the view from inside the user namespace, and `nothing` both for a directory in order and for one that may be absent. The result is right. Reopen when somebody acts wrongly on such a line.

**Problem (The migration receiver resolves the runs root itself instead of taking it as a capability under row N)** · `prob:homes:migration-receiver-follows-namespace-anchor-row` **DECLINED.** Only installations predating the cache move are affected. Reopen when a home still needs migration.

**Problem (Old comments stay at the top of my generated `ssh_config`)** · `prob:homes:pre-tool-header-lines-kept-under-generated-header` **DECLINED.** Preparation intentionally preserves user comments, including obsolete server descriptions. Reopen when the tool itself writes a comment that it later cannot recognise.

**Problem (The registry knows only loops, not service accounts)** · `prob:homes:registry-reads-a-service-class-of-account` **DECLINED.** An account that only runs a service has no home, worker or toolchain, so a row for it would be refused or misread. Nobody needs such a row yet. Reopen when a service account is to be managed by these tools.

**Problem (Migration refuses any runs-root ACL that launch accepts)** · `prob:homes:runs-root-acl-acceptance-agrees` **DECLINED.** Only installations predating the cache move are affected. Reopen when a home still needs migration.

**Problem (A wrong-owner root has a repair route)** · `prob:homes:wrong-owner-cache-or-runs-root-has-a-route` **DECLINED.** Cache migration refuses a runs root or old cache root with the wrong owner, and offers no repair. Choosing a repair without a failing case would guess at the required authority. Reopen when a home is found with a wrong-owner cache or runs root; its refusal should then name the authority that can correct it.

**Problem (The neutral heartbeat decision reads its observation file whole and marks turns by position)** · `prob:hooks:heartbeat-guard-neutral-observations` **DECLINED.** `superloop heartbeat decide FILE` reads its whole observation file and marks turns by record index, but only tests call it; the Antigravity hook uses the guard's library directly. Reopen when a production caller adopts the command, or remove the command when it is next touched.

**Problem (The heartbeat guard refuses to re-arm after an outside failure)** · `prob:hooks:heartbeat-guard-retries-an-arm-failed-outside-the-session` **DECLINED.** During a ten-minute permission-classifier outage the heartbeat guard refused, as unprompted, the same-turn retry of a wakeup whose first arm had failed on the classifier. The guard's refusal of unprompted arming is deliberate and the next prompt re-arms. Reopen when a loop loses its wakeup this way more than once.

**Problem (A change to the batch partition rule refuses every journal interrupted under the old rule)** · `prob:lanes:conversion-partition-change-resume-path` **DECLINED.** No change to the partition rule is planned; the obligation to carry a resume path now stands beside `batches()`. Reopen when a change to the partition rule or `MAX_RESERVATION_BYTES` is proposed.

**Problem (The gateway state root stays outside worker-writable home)** · `prob:lanes:gateway-root-stays-outside-worker-home` **DECLINED.** The records read there only label the monitor's sidecar, which stops nothing, so a forged record changes no outcome. Reopen when gateway records decide a step's verdict or settlement.

**Problem (Old runs refused at the mail cutover have no owner route)** · `prob:lanes:historical-retirement-route` **DECLINED.** The historical failure needs a retained example before a repair can be verified. Reopen when a retained run meets both `interrupted-settlement` and an irreconcilable `plan-read` refusal.

**Problem (Host entry review residuals)** · `prob:lanes:host-entry-review-lows` **DECLINED.** The refusal wording for a symbolic link, the unescaped display form, a doubled citation, inventory order, inherited test hooks and three missing test cases led to no failure. Reopen when one of them misleads a launch.

**Problem (The host lock scan reads a lock-file pid's stat as UTF-8)** · `prob:lanes:host-lock-scan-reads-pid-stat-as-bytes` **DECLINED.** A non-UTF-8 command name makes retirement refuse rather than retire wrongly, and no case has been met. Reopen when a retirement refuses on such a read.

**Problem (On a host launch-wall end the attempt's elapsed field holds the whole launch's elapsed time)** · `prob:lanes:launch-wall-end-names-launch-elapsed` **DECLINED.** No reader compares the two records, and the value is correct for the launch. Reopen when a reader misreads a `launch-wall` end.

**Problem (The launch work's follow-ups after its deploy)** · `prob:lanes:launch-work-follow-ups-after-its-deploy` **DECLINED.** The lane and entry now refuse a mismatched pair, the killed launcher and the stop race have their own items, and the remaining entries are wishes no failure has called for. Reopen when one of them is met in use.

**Problem (The node absence probe sees a process working inside the checkout without naming it)** · `prob:lanes:node-absence-probe-reads-a-process-working-directory` **DECLINED.** The run lock still holds retirement while the run's own processes live, and no orphaned process has been found inside a retired checkout. Reopen when node retirement removes a checkout under a live process.

**Problem (The plan-read refusal for an older saved plan advises a repair that cannot work)** · `prob:lanes:repin-refusal-over-a-pre-move-plan-names-retirement` **DECLINED.** 0.17.0 names settlement, harvest and retirement for the repaired plan shape. No second case is known. Reopen when `plan-read` advises reconciling a plan that cannot be reconciled.

**Problem (The re-pin opens the reservation three times by path with no device and inode identity)** · `prob:lanes:repin-reservation-descriptor-identity` **DECLINED.** The runs root is private to the owner and checked on each open, so no other writer can swap the reservation between reads. Reopen when another identity can write beneath the runs root.

**Problem (a round whose turn ends without its reply of record is not resumed once by the driver)** · `prob:lanes:reply-of-record-one-resume-guard` **DECLINED.** The worker charter tells a worker to end its turn only with the reply of record, and the one measured case was an outside time bound, not a worker stopping early. Reopen when a round ends inside its budget without its reply.

**Problem (No test of the built binary shows the restart deadlock gone end to end)** · `prob:lanes:restart-deadlock-end-to-end-production-binary-test` **DECLINED.** An exited box recovered after a re-pin without refusal. Reopen when that sequence refuses again.

**Problem (The retirement scan's launcher exclusion is tested before the path match and without a uid check)** · `prob:lanes:retire-launcher-exclusion-after-path-match-and-uid` **DECLINED.** The apply's own scan, its digest and the retirement lease already prevent a held run from being retired. Reopen when a retirement preview is shown to hide a live process from its apply.

**Problem (An old run cannot settle or retire)** · `prob:lanes:retire-unrecoverable-settlement-with-retired-programs` **DECLINED.** The historical failure needs a reproducible example. Reopen when a retained run meets both `interrupted-settlement` and an irreconcilable `plan-read` refusal.

**Problem (A refused gateway run still looks busy)** · `prob:lanes:roster-run-sequenceless-refusal-credit` **DECLINED.** We know of nobody who runs lanes through the gateway. Reopen when a loop runs lanes through the gateway again.

**Problem (The run-directory allocation leaves two low review findings)** · `prob:lanes:run-directory-allocation-follow-ups` **DECLINED.** One fixture panics with `remove fresh run fixture` when its removal fails, and one test comment names the mapped error where the test checks the allocator error. A failed removal should be loud, and the comment misleads nobody who reads the test. Reopen when that panic appears in a real run.

**Problem (A started run whose driver died without a report and whose container exited has no route while no interrupted settlement exists)** · `prob:lanes:started-run-dead-driver-exited-container-route` **DECLINED.** The shape was predicted in review and has not been met; every run cut so far was in interrupted settlement, which has a route. Reopen when a run in this shape is found.

**Problem (The suspend-resume drivers keep the suspendok and watchsleep review residuals)** · `prob:lanes:suspend-resume-driver-review-residuals` **DECLINED.** Host drivers have survived long sleeps with correct elapsed times. None of these issues has been seen in a step. Reopen when a step fails or leaves its child because `/proc/uptime` or the clock could not be read.

**Problem (The census reads rewrite journals through their owners' readers)** · `prob:lanes:the-census-reads-rewrite-journals-through-their-owners-readers` **DECLINED.** No journal has been miscounted and the colliding name is hypothetical. Reopen when the census counts a pending rewrite for a run that does not exist.

**Problem (The reply-row conversion bounds its journals and its progress cost)** · `prob:lanes:the-reply-row-conversion-bounds-its-journals-and-its-progress-cost` **DECLINED.** Each loop converted its rows once before the strict reader was installed, so neither the journal count nor the progress cost grows in use. Reopen when conversions become routine.

**Problem (A commit message can name private work identifiers)** · `prob:linter:commit-messages-are-checked-for-working-names` **DECLINED.** A check in `superloop-pack` would come after signing. Review process identifiers before committing. Reopen when a published commit message contains a process identifier.

**Problem (The same cut prints its date as `Z` on one machine and `+00:00` on another)** · `prob:pack:cut-report-renders-its-date-from-the-parsed-instant` **DECLINED.** Both name the same instant; the difference comes from the installed git. Releases of the tools do not use `cut`. Reopen when a program compares two of these reports.

**Problem (The verifier reports an unsafe archive under the wrong check)** · `prob:pack:extraction-time-member-recheck-maps-to-the-extraction-check` **DECLINED.** A member found unsafe while unpacking is reported as `archive_members` and `extraction` as skipped. The archive is refused with the same status 5 and the same word `unsafe_member`. Stable names for exit statuses 3–10 are also deferred because callers already receive the check report. Reopen when somebody has searched in the wrong place because of it.

**Problem (The empty store's initializer reads randomness from a path)** · `prob:requeststore:initializer-entropy-source-is-checked` **DECLINED.** The serial initializer opens `/dev/urandom` by path; no failure was seen, and the getrandom system call would need no path at all if the code is touched. Reopen when the initializer runs where `/dev` is not the host's own.

**Problem (staff-provision cannot admit a key on a pod account without SELinux tooling)** · `prob:servers:staff-provision-pod-profile` **DECLINED.** On a compute pod account `staff-provision … check ACCOUNT` and `admit-key … --dry-run` refuse with ``sudo: semanage: command not found``, because the owner guard reads the SELinux login mapping and expects the home under the system’s home root; admitting a worker key there is a hand step. Reopen when a pod without SELinux needs a provisioned account.

**Problem (Host-wide Claude cutover ledger)** · `prob:superlooplane:claude-cutover-ledger` **DECLINED.** The first-move claim already records which loop took the exception. An ordered host-wide history of imports, returns and reopenings has no identified reader. Reopen when a second loop imports or operations asks for the history.

**Problem (Import and return walk members separately)** · `prob:superlooplane:share-claude-host-member-walk` **DECLINED.** Replacing every journal phase at once widens the custody surface under test (``credential.rs:1724``). Reopen when the same defect appears in two moves.

**Problem (Pool moves repeat the same recovery checks)** · `prob:superlooplane:unify-claude-pool-journals` **DECLINED.** Replacing every journal phase at once widens the custody surface under test (``credential.rs:1724``). Reopen when the same defect appears in two moves.

**Problem (driver follow test-form residuals)** · `prob:watchers:follow-record-test-form` **DECLINED.** Byte-form pins of delta and finished records, an offset test starting from a fresh source and a looser spawn bound were suggested by review; none has failed since. Reopen when one of them hides a defect.

**Problem (The failure line's appended fields are stated exactly)** · `prob:watchers:the-correspondence-readme-states-the-failure-lines-appended-fields` **DECLINED.** The guide leaves out that the 512-byte bound is of decoded text, where the tail's value starts and which end of a cut line is kept; no parser has been misled since 0.5.0. Reopen when one is.
