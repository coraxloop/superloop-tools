# Collection journal: bounded request work · `proposal:collectionjournal:bounded-request-work`

This staged design makes a request-lock hold cost the rows it touches rather than the collection's history. It separates local optimizations that preserve the format and helper protocol from later protocol, storage, retention and notification changes. The slices and stage 2 are design requirements; stages 3 to 6 state intended reductions whose storage, transaction and recovery design the serial record completes (`sec:requeststore:serial-outline`). Their sketches are not independent build instructions and do not claim that every stage or command is implemented; the linked backlog items carry their implementation status.

## Measurement basis · `sec:collectionjournal:measurement-basis`

The source census is anchored at tools commit 803d6bdf. Source locators below refer to that baseline unless a later implementation is explicitly named. Measurements dated 2026-11-14 use a synthetic approximately 21 MB one-line snapshot and a live journal of 21,114,757 bytes. The live population contains 6,977 after-effect rows and seven before-effect rows, with no permission or gateway rows; all three non-audit classes are in use. A synthetic acceptance also includes permission rows and legacy lines, because those exercise authority, preservation and legacy-merge paths absent from that population.

A policy publication reads the collection to evaluate effective modes; it does not rewrite the collection journal. Owner commits rewrite the journal. With three non-audit classes, the baseline filing performs eleven owner reads: the run read, mode check, capacity inventory, before and after inventories, and two publications with three class inventories each. Effects perform ten reads, waiting publication nine and explicit policy publication three. A one-class fixture understates this multiplier. Triage makes six whole reads: the lane's owner read (``channel.rs:488``), the ``channel_doors`` inventory (``:435``), the helper's preview read and, in the commit, the snapshot read, ``Transaction::open`` and ``replace`` (``permission-triage/src/journal/owner.rs:297-402``).

The baseline contains seven linear searches inside loops over rows, two of them over permission rows, which the one-class fixture lacks:

- lane triage, per changed door row (``channel.rs:504-510``);
- helper owner merge, per filed record (``owner.rs:70``);
- publication validation, per door row (``owner.rs:213-217``);
- gateway authority, per proposal row (``owner.rs:245``);
- permission authority, per permission row, in every preview and commit (``owner.rs:349``);
- the disposition append's ``saved`` scan, per decided permission row (``owner.rs:374-377``);
- the collection reader's legacy merge, per legacy source line, on every owner read when legacy lines exist (``journal/requests.rs:98``).

Validated collections refuse duplicate identifiers, so per-call indexes can replace these searches while retaining row order, results and exact errors. A matched-byte comparison with different row counts is load-confounded and cannot establish a scaling coefficient.

The 2026-11-14 field readings put helper parsing near 1.9 s per whole read and lane inventory work near 2.2 s per call. Filing holds were 42–49 s, effects 38–43 s, waiting publication 34–36 s and explicit policy publication 10.7 s. The field costs about 1.6 times the fixture per call (a helper read of 1.85–2.0 s against the fixture's 1.2 s at 21 MB), a factor whose cause neither data set establishes; the remaining factor of about 2.6 between fixture and field holds is the class multiplier. These are workload observations, not latency guarantees; filesystem, cache state, row mix and load differ between fixture and field. The estimates below use those baseline observations. Exact read counts are the deterministic acceptance.

## Slice A: publish once, inventory once per publication, index by identity · `sec:collectionjournal:slice-a`

Implementation status and remaining work: (`prob:door:door-parts-contend-for-the-request-lock-within-one-request`).

Scope, in two packages, with no format, protocol or reader-floor change:

1. **One inventory per publication.** Split ``effective_locked`` (``store.rs:827-855``) into a pure part that takes the already-read rows and a reading wrapper. ``publish_snapshot_locked`` (``snapshot.rs:196-215``) reads ``all_runs(None)`` once, and only if any class with a loop setting is not audit. It then evaluates every class against those rows. Single-class callers keep their one inventory: ``effective_mode`` ``:821-825``, ``ensure_first_mode`` ``:902``, and ``file`` ``:1948``. One read per publication is also more coherent than three separate baseline reads: the classes are evaluated against one state, not three successive ones.
2. **The second publication only after a failed first.** ``write_learned`` (``store.rs:2090-2112``) returns whether its publication succeeded. Success means ``Ok`` with ``published:true``, after the directory sync (``snapshot.rs:278-280``). ``commit_run`` (``:1917-1918``) publishes again only if the learned write failed, the publication failed, or nothing was published. Withdrawal on failure (``snapshot.rs:135-144``) is unchanged. The not-provisioned case returns before any inventory and stays as it is.
3. **Searches by identity.** Replace the linear searches listed in the measurement basis with maps from identifier to row, built once per call from a collection that has already passed ``validate``, which refuses duplicate identifiers (``request-core/src/model.rs:238-246``). Results and errors must be unchanged:
   - a missing lane preview source keeps ``requests-channel-refusal: preview source disappeared``; a missing helper publication source keeps ``requests-conflict``;
   - a source-identifier mismatch is still ``requests-conflict``;
   - authority failures are still ``requests-authority``;
   - dispositions are still appended in row order.

In ``publication``, build the map from ``next`` (validated), not from ``candidate``, which is validated after (``owner.rs:229``).

Tests that must discriminate:

- **Effective modes.** Use a store with four classes: audit; enforce with a pending correction; allow; enforce without one. The published snapshot's ``modes.effective`` must be byte-equal to a verbatim copy of the old per-class loop. A filing's release line must show 6 helper reads and 3 ``inventory_other`` calls with three non-audit classes, instead of 11 and 8.
- **Publication outcomes:**
  - first succeeds → exactly one policy call;
  - first fails, second succeeds → snapshot present, two calls;
  - both fail → snapshot absent, request recorded;
  - directory sync fails after the rename → counted as failure and retried.
- **Searches.** A property case over shuffled collections with unique identifiers compares each function's observable result between the old linear search and the map. The observable results are:
  - the lane triage's ``changed`` list and ``next`` bytes;
  - the helper's publication result and errors;
  - authority errors;
  - appended dispositions.
- **Mutations:**
  - restoring per-class inventories must fail the count assertion;
  - always publishing twice must fail it too;
  - never retrying must fail the recovery case;
  - a wrong map key must fail equivalence.

**Expected saving.** Against the field lines, slice A removes five whole reads from a filing (11 → 6), from ``record_effect`` (10 → 5) and from ``publish_waiting`` (9 → 4), and two from ``publish_snapshot`` (3 → 1). ``ensure_first_mode`` is unchanged at 1.

At the field's per-read cost (about 1.9 s in the helper plus about 2.2 s of lane decode and projection, from the lines' per-call means), that is roughly:

|Path|Measurement baseline|After slice A|
|----|--------------------|-------------|
|Filing|42–49 s|about 22–29 s|
|``record_effect``|38–43 s|about 18–23 s|
|``publish_waiting``|34–36 s|about 14–16 s|
|``publish_snapshot``|10.7 s|about 3.6 s|

A one-class fixture predicts only the second-publication saving and must not be used for the three-class estimate. Triage also gains the identifier indexes; its saving must be measured independently. Provisioned comparisons use three non-audit classes and state node load beside their medians.

**Estimate:** three to four hours with the bar. The deploy is the tools install and each door's refresh and restart, after in-flight requests finish.

**Measured result (2026-11-14, field).** A refreshed door's first twenty minutes with one lane live, 46 lock-release lines and no timeout, read helper reads, other inventories and publications per line as filing 6/3/1 at 21.4–25.5 s, effect record 5/1/1 at 18.5–23.6 s, waiting publication 4/1/1 at 14.3–18.1 s, agent record 4/1/1 at 14.9–17.0 s and first mode check 1/1/0 at 3.5–4.4 s, each count constant across every occurrence, with no publication retried.

## Slice B: one owner read per hold · `sec:collectionjournal:slice-b`

Implementation status and remaining work: (`prob:door:door-parts-contend-for-the-request-lock-within-one-request`).

**The boundary.** An exclusive or shared hold answers every lane-side question about the collection against the collection as read at the hold's first owner read. The questions are:

- projection in ``read_run`` and ``all_runs`` (``store.rs:1500-1526``);
- the door rows in ``channel_doors`` (``channel.rs:433-460``);
- the door row looked up by ``claim_request`` (``channel.rs:726``);
- the door row looked up by ``channel_record_effect`` (``channel.rs:750``).

The hold's own owner commits replace that view with the collection the commit returns. The helper's preview and commit keep their own live reads and preimage checks (``owner.rs:317-332``, ``:391-399``), so no collection is ever published from the view without a live preimage check.

**Why this is enough, and needs neither a revision nor a cache across holds:**

- The view's only use is answering questions about door rows. Door rows change only through owner commits.
- The orchestrator's direct path refuses any door-row change. Door bodies are exactly ``source_id`` and ``record`` (``permission-triage/src/requests.rs:28-35``), and that path requires the caller's ``loop_name`` on every changed row (``journal/requests.rs:276-283``).
- The door's own owner commits run under its exclusive lock. Readers hold the shared lock, which excludes those writers.
- Legacy escalation lines appended by the hook (``journal.rs:390-396``) and merged at reading (``journal/requests.rs:82-98``) make permission rows, never door rows.
- What a hold sees is therefore the state at its start. It is the same state baseline code sees at its first read, which ``change_one_locked`` already persists into local custody (``:2686``).
- The one owner that could in principle touch a door row outside the door's lock is the gateway (``lane-gateway/src/channel.rs:61-77``). Its actions are gateway-scoped; the helper-side check that makes that rule explicit belongs in stage 2, where the protocol changes.

**Mechanism.**

- A per-hold slot, set at lock acquisition for that lock key and cleared when the guard drops, holds an ``Arc`` of the typed collection.
- ``channel_read`` and the three direct reads (``channel.rs:488``, ``:726``, ``:750``) consult it.
- The rewrite paths (``channel.rs:244``, ``:287``, ``:336``) keep their live reads, because they compare plans with live state.
- A guard released on another thread does not carry the view.

**Tests that must discriminate:**

- One helper read per hold for filing, ``record_agent``, ``publish_waiting`` and the channel route of ``record_effect``.
- Projection equivalence with fresh reads when an independent permission writer files a row and appends a legacy line mid-hold.
- A hold's own triage commit followed by a claim in the same hold sees the committed rows.
- No reuse across holds: a door row changed by an owner triage in another process between two holds is seen by the second.
- Shared holds keep their own view.
- **Mutations:** a view kept past the guard; a view not replaced after the hold's own commit.

**Expected saving:** a filing goes to one whole read (about 4 s in the field) plus local work, so about 6–8 s from baseline 45 s or from slice A's 25 s; ``record_effect`` and ``publish_waiting`` likewise. Triage keeps its helper preview and commit reads.

**Deploy:** the tools install and door refreshes; no floor change. **Estimate:** a working day with the bar.

**Measured result (2026-11-14, provisioned fixture).** On an approximately 21 MB journal with three non-audit classes and 34 live run records, three release rounds a tree with node load recorded, the median holds against slice A were 10.53 → 2.48 s for a filing, 6.91 → 2.14 s for an agent record, 8.82 → 2.59 s for an effect record and 8.20 → 2.50 s for a waiting publication, each with one owner read; explicit snapshot publication kept its one read (2.01 and 2.28 s), and triage went from 17.40 to 16.32 s with one owner read beside its live preview and commit.

## Target and later stages · `sec:collectionjournal:target`

Implementation status and remaining work: (`prob:door:door-parts-contend-for-the-request-lock-within-one-request`).

The target: a hold costs what its own request costs, whatever the history. At the measurement baseline every question the hold asks is answered by reading the population. The table names each population-proportional cost and the stage that removes it.

|Population-proportional cost (803d6bdf)|Removed by|
|---------------------------------------|----------|
|Whole-journal read, parse, transport, decode and validate per owner read (``channel.rs:410-413``, ``journal/requests.rs:54-98``, ``transaction.rs:87-116``)|B (to one per hold), 2 (answers, not collections), 3 (rows by identity)|
|One inventory per non-audit class per publication (``snapshot.rs:208-215``)|A|
|Whole-journal rewrite per owner commit (``owner.rs:368-399``)|3|
|Review history unbounded per row, revalidated on every read (``model.rs:69``, ``:137-138``, ``:326-327``)|3, 4|
|Linear searches in loops (measurement basis list)|A|
|Hook approval check and disposition read the whole journal (``journal.rs:354-362``, ``:405-411``)|3|
|Door inventories decode every live run on every check (``store.rs:1530`` onward)|5|
|Run file, shapes file, learned index and policy snapshot rewritten whole per commit (``store.rs:1838-1918``, ``snapshot.rs:257-280``)|5, 6|
|``wait_answer`` polls on a clock (``door.rs:932-999``, sleeps at ``:950``, ``:997``)|6|

The questions the hold actually asks, and what answers them in the target:

|Question|Answered by|
|--------|-----------|
|A live record's door row (projection)|the row addressed by its common identifier|
|The pending set (owner status and listing)|a pending membership|
|A class's correction-pending state|a lane-side counter maintained on label transitions|
|Capacity|lane-side run and request counters|
|Deduplication|identity existence, plus tombstones for archived identities|
|A claim|in its row, with an in-flight claims membership|
|An approval match for the hook|a membership keyed by the approval's match key|
|A run's rows (retirement)|a per-run membership|

## Stage 2: the helper answers questions · `sec:collectionjournal:stage-2`

Implementation status and remaining work: (`prob:door:collection-helper-answers-questions-within-a-declared-scope`).

The stored format is unchanged; the protocol is replaced. The helper protocol carries answers, not the collection:

- rows by identity, with each row's opaque content-precondition token (`def:requeststore:helper-preimage-token`);
- the pending rows;
- an apply operation on named rows, whose preimage is the named rows' opaque revision tokens rather than the whole collection, returning only the changed rows and revision tokens; the caller interprets no token as a storage layout or authority.

Owner commits declare their scope (door or gateway). The helper refuses a commit that changes rows outside its scope's kinds, which makes slice B's boundary an enforced rule. Scope does not enlarge the authenticated caller's authority; named preconditions and domain validation still run before the whole batch or none is committed. The build handoff is (`rule:requeststore:helper-interface-stage`); it can be implemented over the existing format before the serial storage design is complete.

- **Reader floor:** helper, door and gateway at the same release. There is no compatibility path before a first release.
- **Deploy:** install, then refresh every door and restart the gateways in one window, with in-flight requests finished first.
- **Operator-visible result:** the same command outputs; release lines whose helper phases no longer carry the collection's transport.
- **Saving alone (after B):** the lane's decode becomes proportional to the answer; about 2 s per hold is the decoding cost estimated from the 21 MB measurement baseline (`sec:collectionjournal:measurement-basis`), not a promised saving elsewhere. Triage loses its two whole-collection transports. The helper still parses the whole file once per call: this stage changes transport, not the kind of storage work.

## Stage 3: per-identity storage · `sec:collectionjournal:stage-3`

Implementation status and remaining work: (`prob:door:a-request-commands-work-follows-its-change-and-not-the-collections-size`). Addressed records and indexes with serialized commits are the chosen direction (`dec:requeststore:addressed-state-with-serial-commits`), reversing this stage's supersession by (`proposal:requeststore:concurrent-custody`). Neither the earlier serial sketch nor the concurrent protocol is the serial implementation plan.

The serial record owns the completed layout, transaction, recovery and conversion design (`sec:requeststore:serial-outline`), (`alg:requeststore:serial-commit`), (`alg:requeststore:serial-conversion`). Immutable changed-object packs and copied index paths become visible through one durable head. Conversion excludes every participant and its launch route; old sources remain read-only evidence. The design is unimplemented and supplies no deployment duration or existing migration command.

The intended saving is work on the affected requests and index paths instead of the common collection. Auxiliary run, shape, learned and policy stores must also be addressed before ordinary work meets (`rule:requeststore:ordinary-work-and-history`). Speed and sync costs require the measurements in (`sec:requeststore:serial-work-and-evidence`).

## Stage 4: retention · `sec:collectionjournal:stage-4`

Implementation status and remaining work: (`prob:door:a-request-commands-work-follows-its-change-and-not-the-collections-size`). The following earlier retention sketch remains a proposal, not the chosen file layout. The serial record uses retained immutable evidence, permanent occupied identities and explicit offline repacking (`alg:requeststore:serial-retirement`); its custody and conversion procedure supersede the sketch's segment and tombstone paths.

Kept hot:

- identities;
- rows that are pending or claimed;
- rows of live runs.

Moved to archive (``archive/YYYY-MM/`` segments, appended, read only by explicit history queries), each leaving a tombstone of about 150 bytes (identity, kind, terminal state, decision outcome, run, archived-at) for deduplication:

- terminal door rows (after-effect, completed or withdrawn before-effect) of retired runs;
- decided permission rows past a retention window, keeping their decision under their identity for re-escalation;
- terminal gateway proposals.

Never archived: a door row with an active service claim. Retirement completes or withdraws it first, as departed waiters already do (``channel.rs:742-801``). Dispositions stay in their day files, which are the permission learning record. Review references resolve through the retired run's retirement record, which already keeps the run's records.

Run retirement archives that run's rows through its per-run membership (the work follows the retired run). The conversion archives the existing history once, which also covers the field's 374 retired runs.

- **Format:** additive to stage 3 (archive and tombstones).
- **Operator-visible result:** archive counts in retirement reports.
- **Saving:** no hot-path time after stage 3. It reduces hot payload storage; retained identity tombstones still grow with the number of identities, so perpetual deduplication has no bounded-total storage claim (`proposal:requeststore:retention`).

## Stage 5: the door's record projections · `sec:collectionjournal:stage-5`

Implementation status and remaining work: (`prob:door:door-keeps-a-store-of-its-own-records`).

- One canonical record owns each request; local run records become projections instead of a separately authoritative store. This replaces ``door-requests.json`` rewritten whole per commit (``store.rs:1874``, cap ``MAX_RUN_BYTES`` at ``:49``); the chosen direction is (`dec:requeststore:addressed-state-with-serial-commits`).
- Shapes and the learned index are maintained by applying the changed record, not derived from every run on every commit (``:1838-1846``, ``repair_shapes`` at ``:1783``).
- Status reads summaries maintained with each change (`rule:requeststore:status-uses-maintained-summaries`). They change in the same head as requests and indexes (`rule:requeststore:serial-auxiliary-state`); neither lagging counts nor the concurrent proposal's post-claim policy reread is adopted here.
- The crossing belongs to the canonical-format release, with every writer and launch route excluded, followed by conversion and restart; existing sources remain read-only evidence. The serial record gives that procedure (`alg:requeststore:serial-conversion`).
- **Operator-visible result:** request-sized publication and incremental projection work, measured separately.
- **Saving:** the last live-population inventories leave the normal mutation path; commits remain serialized, with the head barrier before acknowledgement or effect (`alg:requeststore:serial-commit`).

## Stage 6: wake-ups and the policy snapshot · `sec:collectionjournal:stage-6`

Implementation status and remaining work: (`prob:door:door-parts-contend-for-the-request-lock-within-one-request`). The serial record specifies subscription, authority rereading and recovery from missed notices (`alg:requeststore:serial-wait`); the concurrent notification layout is no longer the implementation direction.

- ``wait_answer`` and other answer waiters use notification followed by authoritative reads instead of idle polling. A stable-directory watch wakes a named query; overflow rechecks authority and a lost watch is re-established or reported unavailable (`alg:requeststore:serial-wait`). A probe of 2026-11-14 measured a sub-millisecond wake-up with one watch per directory and no idle cost; that observation is not acceptance of the unbuilt serial protocol.
- The policy snapshot stops embedding the learned index whole. At the measurement baseline it rewrites the learned index twice per commit, which is small in the baseline but grows with groups. The serial design publishes separate readable indexed objects without exposing private request custody (`alg:requeststore:serial-policy-export`). That is a coordinated consumer-floor change for execute-command and its adapters.

**Cut order and expected work reduction:**

Row A's figure was measured in the field after its slice (`sec:collectionjournal:slice-a`); rows B and 2 are field estimates from the measurement basis (`sec:collectionjournal:measurement-basis`), B having been measured only on the provisioned fixture (`sec:collectionjournal:slice-b`); none is an end-to-end speed claim for the new store.

|Stage|Saves on its own (field)|
|-----|------------------------|
|A|about half of every local hold|
|B|the rest of the repeated reads (holds of about 6–8 s)|
|2|about 2 s a hold, and triage's transports|
|3|whole-collection work; the serial cost is designed and remains to be measured|
|4|hot payload storage (identity tombstones still grow)|
|5|the local inventories; request-sized changes with serialized commits|
|6|clock work and the snapshot's growth|

A and B change no format. Stage 2 is the protocol; stage 3 is the storage behind it; 2 and 3 can be designed together and landed in that order.

## Safe operation before migration · `sec:collectionjournal:safe-operation`

No supported command compacts or prunes the one-line collection journal, with the door either stopped or running. Owner commits refuse a publication that differs from the evaluated transition; no action removes rows. The direct orchestrator path cannot change door rows, and ``rewrite-door`` is a schema migration, not retention. The conversion in (`alg:requeststore:serial-conversion`) is designed but unbuilt; it is not an existing repair command.

Hand edits can lose service claims, permit an effect twice or strand a waiter, break deduplication and re-escalation identity, lose review and label history, or discard dispositions used for permission learning. Concurrent edits can also leave a torn tail that readers refuse. Stopping the door alone does not make hand pruning safe: the hook and gateway also use the collection, and the semantic losses remain after a clean rewrite.

Before the staged changes, fewer live lanes reduce queueing but not a transaction's own work. Batched triage amortizes one hold across several decisions. Unused non-audit classes can be moved to audit as a tightening; changing a class still in use makes its requests require owner adjudication and is not a performance-only change. Those operational choices trade throughput or owner latency for contention; they are not substitutes for bounded storage.

Measurements collect counts and sizes without journal content: mode counts; journal bytes and line count; row counts by kind; live run-record, shapes and learned-index bytes; and release-line phases with load. A result distinguishes owner reads from the helper's internal preview and commit reads, and policy snapshot publication from collection-journal replacement.

## Placement record · `sec:collectionjournal:placement-record`

**Problem (The collection journal's design joins the tree as a tracked design document)** · `prob:docs:collection-journal-design-joins-the-tree`

**CLOSED (2026-11-14).** This tracked, classified and installed design gives the staged work a durable citation. The docs owner partition and prose inventory include it; the native installation ledger records it, and the dependency census verifies the root build scope. The request-lock and stage items cite its title and it cites their remaining work. Placement changes no running program or journal format.
