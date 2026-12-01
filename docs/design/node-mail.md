# Mail among compute-node accounts · `rec:publictools:node-mail-design`

This record specifies a design, not an installed implementation or deployment approval. It applies (`prin:publictools:well-made-and-good-to-use`), (`[ORCHESTRATION-prin:oper:concept-before-constraints]`) and (`[ORCHESTRATION-prin:oper:tools-come-last]`).

This service carries letters between registered accounts of one compute node. It does not relay mail elsewhere. A letter is opaque bytes, including an empty file, up to 1,048,576 bytes. Receipt grants no authority.

The adopted contract is (`[ORCHESTRATION-spec:nodemail:node-mail-system]`): node locality, account provenance, data-only receipt, private correspondence, opaque bounded bytes and sent following delivery. Its scope approves no deployment (`[ORCHESTRATION-sec:nodemail:service-scope]`).

A letter enters its sender’s ``sent`` folder only at the same time as or after delivery (`[ORCHESTRATION-inv:nodemail:sent-follows-delivery]`). An empty ``sending-`` marker is not a sent letter. Delivery, capacity and fairness otherwise operate on a best-effort basis. An interruption may cause a duplicate.

The writer needs to distinguish waiting, sending and delivered. The reader needs readable correspondence and an address to answer. The administrator needs one registration file, clear diagnostics and a withdrawal procedure that does not give retained mail to another holder.

## Interface and shared sending · `sec:publictools:node-mail-reuse`

The writer closes a file in ``draft``, then moves it into ``outbox`` as ``RECIPIENT.SLUG.letter``. The reader ignores ``receiving-`` names in ``inbox``, reads completed letters and moves them into ``read``.

**Choice:** the final names are ``SENDER.TIMESTAMP.letter`` in ``inbox`` and ``RECIPIENT.TIMESTAMP.letter`` in ``sent``. The timestamp has the form ``YYYY-MM-DDTHH:MM:SS.mmmZ``. A taken name means waiting for the next UTC millisecond and trying another name, for at most sixteen candidates and 100 ms. Exhaustion returns a letter before delivery and leaves completion pending after delivery, so one account cannot hold the shared sender indefinitely. Nothing is replaced. There is no persisted watermark or promise of a total delivery order. **Choice:** the inbox and sent names are chosen independently and may have different timestamps; neither is a reference to the other. Choosing one common timestamp was possible but would couple completion to a second directory’s collisions.

|Choice|Reason and alternative|
|------|----------------------|
|Five folders outside private homes|Keeps service access separate from home access; folders inside homes were possible.|
|Literal account names and ``RECIPIENT.SLUG.letter``, parsed from the right|Keeps ordinary names unchanged; encoding every name was possible.|
|Slugs of one to sixty-four lowercase letters, digits or hyphens|Keeps submissions easy to type and sort; unrestricted slugs were possible.|
|Timestamp-only final names|Reuses the familiar host form; a random suffix was possible.|
|No account or submission name beginning ``sending-`` or ``receiving-``|Separates work from correspondence; escaping those names was possible.|
|Refuse actor-created additional hard links|Keeps takeover to one submission; the checked private recovery alias is service work, not permission for actor aliases.|
|Check the service identity through both resolvers|Catches a name resolving to different numbers; trusting the name alone was possible.|
|Listed pairs are directed|Makes each permitted direction explicit; unordered pairs were possible.|
|Whole-file publication and fatal configuration errors|Makes the administrator’s file the interface; retaining the old configuration after a rejected replacement was possible.|
|Retained roots remember withdrawn names|Avoids a lifetime ledger; retained registration rows were possible.|
|In-memory refusal state and reconsideration of affected work|Avoids repeated unchanged attempts without a persistent record; timestamp comparison alone was possible but unreliable.|
|Work follows notifications and known waiting files|Avoids repeated whole-population scans; periodic full scans were possible.|

Missing recipient selection is an error and listed pairs are directed. These are design choices implementing (`[ORCHESTRATION-rule:nodemail:recipient-policy]`), not additional meanings claimed for its words. Reason projection is best effort, as the adopted contract states.

The node entry belongs in the existing ``superloop-mail`` executable, built by package ``superloop`` at ``packages/superloop/src/bin/superloop-mail.rs``, delegating to the ``loop-home`` mail library. **Choice:** a node entry over one sending owner avoids another executable and a copied transport. A second configuration of the host entry alone cannot replace its subordinate identities, registries and journal assumptions. The existing host behavior stays unchanged until its own contract and conversion permit a replacement (`[ORCHESTRATION-spec:mail:superloop-mail-system]`).

The existing ``AddressDomain`` boundary supplies spelling, submission parsing and final naming; membership belongs to the resolver beside it. The node address is the exact registered account name (`[ORCHESTRATION-def:nodemail:address]`), without normalization or escaping. Parsing from the right permits ordinary dotted names as well as hyphenated names. Registration and submission check representable complete working and final names, rather than silently truncating an account. No first-version helper is required.

|Existing mail-library surface|Node use and boundary|
|-----------------------------|---------------------|
|``names.rs``, ``instant.rs``|Retain the domain boundary and calendar spelling; no watermark or journaled instant.|
|``directory.rs``, ``configuration.rs``, ``configuration_store.rs``|Keep host registration separate; the node resolver uses its complete administrator-owned snapshot and checked account mapping.|
|``io.rs``, ``acl.rs``, ``publication.rs``|Reuse checked opened-object and filesystem operations where their semantics fit; one sending owner holds the ten-step sequence, not an endpoint or copied transaction loop.|
|``journal.rs``, ``preparation_index.rs``|No node transaction journal, phase recovery, private preparation index or capacity accounting. Existing host consumers remain separate.|
|``service.rs``, ``notify.rs``, ``retry.rs``, ``refusal.rs``|Reuse observation and bounded affected-work primitives; node configuration transitions, return and restart follow this record rather than host journal timers.|
|``entry_anchors.rs``, ``worker_anchors.rs``, ``birth.rs``, ``worker_provision.rs``|Host namespace and worker-lifetime machinery is not a node account allocator; retain the principle of checked descriptors without manufacturing host rows.|
|``steering.rs``, ``reply_entry.rs``|Host authority only; node receipt grants no authority and exposes no verifier.|
|``migration.rs`` and related modules|Do not import host mail history or run host conversion against node mailboxes.|

## Placement, folders and custody · `sec:publictools:node-mail-placement`

**Choice:** mailbox roots stand at ``/var/spool/superloop-node-mail/accounts/ACCOUNT``. A separate spool keeps homes private and isolates mail storage; placing mail inside homes was possible. Use one persistent ``mail_spool_t`` mapping for this separate tree, supported by the scoped readings below. It costs a local mapping to maintain; using a traditional mail subtree would first require checking its other owners and cleanup uses. Each mailbox has a service-only work directory containing private hard links to sources whose attempts still need recovery or cleanup. These links preserve access to the existing bytes; they are not private copies or a delivery-record store.

The service owns the mailbox root, ``outbox``, ``inbox`` and ``sent``. The account owns ``draft`` and ``read``. No group is shared between accounts.

**Decision (Service-owned managed storage)** · `dec:publictools:node-mail-managed-storage`

The administrator establishes the spool and its persistent label mapping; the dedicated service identity owns the spool and ``accounts`` directories at mode ``0711``, the private preparation parent at mode ``0700``, and each mailbox root. The service prepares and seals mailboxes as part of the registration transition. Administrator-owned roots with manual folder work, or permission-override capabilities over that layout, were alternatives. Service ownership avoids adding those override capabilities, but removes the separate custody barrier against an ordinary service bug: preserving retained names, seals and contents rests on the service’s correctness. Someone who knows an account name can read the account’s uid and whether its root is sealed from the root’s access list; per-account traversal entries on both ancestors would conceal guesses but add grants to synchronize.

The table gives the intended discretionary permissions. The mandatory policy and unit restrictions must also permit the service’s operations.

|Object|Owner and permissions|
|------|---------------------|
|Active mailbox root|Service-owned; owner ``rwx``, named account entry ``--x``, group and others ``---``; ACL mask ``--x``.|
|``draft``, ``read``|Initially account-owned, mode ``0700``, no service ACL; continuing inspection follows (`rule:publictools:node-mail-account-folder-custody`).|
|``outbox``, ``inbox``, ``sent``|Service-owned; owner ``rwx``, account ACL ``rwx``, group and others ``---``, sticky bit set. The ACL mask is ``rwx``.|
|Private work directory and attempt directories|Service-owned, mode ``0700``, no account grant; inside the mailbox root, on its filesystem and in its project-quota placement.|
|New submission|Account-owned; owner ``rw-``, service ACL ``rw-``, effective through its mask, no other access.|
|Taken source|Service-owned, mode ``0600``; the submission ACL is masked until the second name check, then removed and synced.|
|Marker|Service-owned, mode ``0600``, no actor access.|
|Unfinished receiving file|Service-owned, mode ``0600``, no actor access.|
|Given inbox or sent letter|Recipient- or sender-owned respectively, mode ``0600``, no service-created grant to another account.|
|Reason file|Service-owned, owner ``rw-``, sender ACL ``r--``, no other access.|

The outbox has a default ACL giving new ordinary files service read and write access. A moved file keeps its own permissions, so the writer must preserve both grants when preparing it. Both permissions must be effective through the access-list mask. A sender’s ``chmod 600`` masks the named service entry even if that entry remains present; capture then refuses the submission as missing effective access. A missing grant is an ordinary sending refusal, leaving the letter unsent with a best-effort explanation. The write grant lets the service link the sender-owned file before takeover under protected-hard-link checking; it also permits the trusted service to alter bytes before takeover, which the former read-only grant did not. The sending algorithm does not use it to alter payload bytes. This removes that pre-takeover discretionary protection, not an isolation boundary against the service that can already take ownership with ``CAP_CHOWN``.

The sticky exchange directories prevent an account from removing or replacing service-owned work. ACL masks affect the mode displayed by tools; the displayed group bits are not a grant to a shared group.

``CAP_CHOWN`` can take ownership of an object the service can reach on a writable mount, whatever that object’s own permissions; after taking ownership it may read or change the object. The unit limits writable paths to the mail storage and hides private homes; the implementation opens submissions through checked directory descriptors and requires their existing effective read and write grant before takeover. Mode ``0700`` alone does not protect a reachable ``draft`` or ``read`` directory from a service holding ``CAP_CHOWN``; making those directories inaccessible to the service requires an additional unit or mount restriction.

The service remains trusted. ``CAP_LEASE`` permits obtaining a lease on a file it does not own. It does not replace ordinary access checks.

**Rule (Account-owned folder custody)** · `rule:publictools:node-mail-account-folder-custody`

The service checks that ``draft`` and ``read`` are plain directories owned by the registered account, through checked paths without following symlinks. Their group, mode and access lists are not registration conditions; inspection needs metadata, not permission to read their contents. The account has only traversal access to the service-owned mailbox root and cannot replace these directory entries through that grant; changing their permissions does not admit another account through the root. This removes the mode, group and ACL failure an account could previously cause, without an isolation exception. A missing directory, wrong owner or wrong object type is a configuration-transition error. Account-created mounts remain an acceptance question, not a claim that every account action is harmless (`req:publictools:node-mail-acceptance-evidence`).

## Sending, return and restart · `sec:publictools:node-mail-sending`

This design reads “any sending error” as an error **before delivery**. After delivery, an error cannot truthfully return the attempt as unsent.

The service first checks the address, policy, filename, file kind, owner, size, effective read and write grant and opened endpoint identities. A letter waits while ``sent/sending-NAME`` stands for its name. It refuses symlinks and actor-created additional hard links; after capture it recognises its own checked private alias. It uses descriptors for the objects it checked and confirms that the source name still identifies the opened file. A different same-name submission does not wait for an earlier attempt’s private-directory cleanup after that attempt’s placeholder has been replaced by its final name.

**Decision (Private recovery names)** · `dec:publictools:node-mail-private-recovery`

Each attempt starts at ``work/taking-ID/NAME`` inside its sender’s mailbox: ``NAME`` is the complete original submission basename, and ``ID`` is 32 lowercase hexadecimal digits drawn afresh from the system random source. Create the directory exclusively, choosing an ID absent under both ``taking-`` and ``ready-``. Try at most sixteen candidates; a random-source failure or exhausted collisions is an ordinary sending error before takeover. The mailbox supplies the sender, the link basename supplies the recipient and slug, and the directory separates retained attempts even when they use the same name or inode. Each component fits independently without narrowing the submission grammar; no filename concatenates the sender, submission and inode. The directory is empty before capture and otherwise contains just that link; unexpected entries or custody require administrator reconciliation. No counter, payload copy or phase file is kept. The directory’s ``taking-`` or ``ready-`` prefix records whether the protected second source-name check and ACL removal have completed; only the service can change that private name.

The alternative of sweeping inbox and sent would make recovery depend on accumulated correspondence, contrary to (`prin:publictools:time-independent-of-what-grows-through-use`). Linking after takeover leaves an unindexed stopping point. Capturing by moving the public source would change its visible location before the approved move to sent. The per-attempt directory without cleanup syncs is chosen because it separates retained attempts without a same-name settling rule. Keeping both cleanup syncs was an alternative, but their loss only leaves tidying to repeat. A flat form using ``taking-NAME`` and ``ready-NAME`` is also possible because those prefixes fit wherever the required ``sending-NAME`` fits; it needs a separate rule to settle an earlier same-name attempt. That form remains an alternative if the measured cost warrants reconsideration, not a choice to substitute during implementation.

The chosen form adds one mkdir, one hard link, one directory rename, one unlink, one rmdir and three directory syncs per normally completed attempt. Two capture syncs preserve discoverability under the record’s persistence model; the taking-to-ready sync preserves progress and avoids a possible duplicate. Measure their cost before implementation (`req:publictools:node-mail-acceptance-evidence`).

**Procedure (Capture and release a private source)** · `alg:publictools:node-mail-private-capture`

While holding the exclusive lease and keeping the source descriptor open, capture links through ``/proc/self/fd/FD`` using ``linkat`` with ``AT_SYMLINK_FOLLOW``, not through another lookup of the submission’s public name. Do not use ``AT_EMPTY_PATH``, which requires ``CAP_DAC_READ_SEARCH``, a capability the unit does not grant. Sync the attempt directory and then its work parent before taking ownership; a failure leaves the source sender-owned. Recovery checks the linked inode and any known public names through descriptors. The private path is not a new account address or a delivery claim. Cleanup unlinks the private alias and removes the empty attempt directory without syncing either removal. A reappearing sender-owned alias or empty directory is cleanup only, not a new submission or evidence requiring another delivery. This conclusion follows the owner, identity and link checks; an unexpected state still requires reconciliation. Cleanup must not read sender-owned payload bytes or delay a different same-name attempt. Step 3 renames the attempt directory from ``taking-ID`` to ``ready-ID`` without replacement and syncs work before receiving begins. The original ACL alone cannot prove this boundary: its owner could remove it and move the source before takeover. The private directory name preserves that distinction even if a stop follows takeover immediately.

Every sync below must succeed before the following transition is allowed. These syncs establish the required persistence order on storage that supports durable file and directory synchronization. Tests check that the implementation and storage honor it.

|Step|Action and persistence order|Failure|
|----|----------------------------|-------|
|1|Open the source and obtain an exclusive lease.|A held-open file, one whose size changed since it was checked, or a name whose ``sent/sending-NAME`` still stands waits. Other admission errors leave it unsent.|
|2|Create this attempt’s private directory and link the opened, still sender-owned source into it as ``NAME``. Sync **the attempt directory, then its work parent** before taking ownership. Take ownership, check the source name and size, set mode ``0600`` to mask the submission’s access list, check the lease, then sync **the source file and outbox directory**.|A capture failure leaves the source sender-owned; clean only the attempt’s private entries. After takeover, restore source ownership after safe marker and receiving cleanup, retaining the private alias until that ownership return is synced. The outbox sync preserves the source name before a marker can survive in ``sent``; otherwise power loss could make a marker look like a moved empty letter.|
|3|Exclusively create service-owned empty ``outbox/sending-NAME``, then confirm the source name again: a rename the sender began before takeover has finished once this creation holds the outbox. Remove the source’s access list and sync **the source file**. Rename the private attempt directory from ``taking-ID`` to ``ready-ID`` without replacement and sync **the work parent** before step 4.|Never overwrite an existing entry. Resolve existing work or return this submission after ordered cleanup.|
|4|Exclusively create the service-owned recipient file ``receiving-SENDER.SLUG.letter``, reserve its full size, then sync **the inbox directory**.|Remove the attempt’s work and return the source.|
|5|Move the marker to ``sent/sending-NAME`` without replacement; sync **sent, then outbox**.|Roll back before delivery.|
|6|Copy the exact source bytes. Sync **the receiving file** after the last byte. Read the lease again while still holding it.|If the lease is no longer exclusive, roll back.|
|7|Give the receiving file to the recipient. Sync **that same file**. Try to rename it to its final name without replacement, then sync **the inbox directory** before step 8.|Giving is delivery. Afterwards, finish the sender’s side. If the recipient has already moved the file, sync the inbox directory and continue. If the bounded name search is exhausted, leave the recipient-owned file under its ``receiving-`` name, continue sender completion and report the inbox naming as pending.|
|8|Move the source over its own sent marker. Sync **sent, then outbox**.|Leave completion pending; do not report the letter unsent.|
|9|Rename the sent letter to its final name without replacement. Sync **sent**.|Leave completion pending. A collision uses the next millisecond.|
|10|Give the sent letter to the sender and sync **that file**. Release the lease and close the descriptor. When this attempt’s naming work is finished, unlink its private alias and remove that empty directory. Neither cleanup operation requires a directory sync.|Leave ownership or naming completion pending if it fails; private cleanup failure is cleanup pending, never an unsent result.|

The directory syncs in steps 5, 8 and 9 preserve progress for restart; delivery has its own persistence boundary before step 8, so these syncs are not what establishes sent following delivery. Step 10’s ownership change needs the file sync. Its private cleanup needs no directory sync: losing either removal leaves cleanup to repeat without changing the delivery conclusion.

The lease is held through copying and checked after copying, before giving. It remains held through sender-side completion. After delivery the service reads no more of the source, so a broken lease leaves nothing to protect and completion goes on. Lease-break handling before delivery must prevent further unchecked use of the source.

Rollback removes the attempt’s marker and syncs **its directory**. It removes its unfinished receiving file and syncs **the inbox directory**. Only then does it restore the submission’s effective service read-and-write grant and sync **the source file** before returning ownership through the held inode. After returning ownership, sync **the source file** again; retain the private alias until that second sync succeeds, including when the sender moved the public name before takeover. The first sync prevents a crash from returning an account-owned letter without the grant the service was responsible for restoring. Then clean the private entries in (`alg:publictools:node-mail-private-capture`) order. A failure before ownership return leaves the source protected and reports the obstruction. If the source sync fails after ownership return, the letter stays returned with that failure reported; it is not taken from the sender again. A surviving sender-owned private alias proves neither delivery nor absence of delivery and never causes resubmission. If the original outbox name no longer names this inode, report where capture occurred without replacing a newer submission or searching the account’s other folders.

A recipient-owned file already occupying the receiving name is moved to a fresh final name without replacement. Then the service attempts delivery of the source. It does not infer that the source was delivered from that other file’s ownership. If moving the obstruction fails before delivery, this attempt returns the letter. After interrupted work, an earlier attempt may already have delivered it, and the best-effort reason then says so.

**Procedure (Recover private work)** · `alg:publictools:node-mail-recover-private-work`

Startup reconciles private attempts before admitting new submissions. Lost mail notifications request the same addressed recovery between sending attempts. Finish the active attempt before starting that recovery; recovery never reconciles the active attempt’s private directory concurrently. List each applicable mailbox’s work directory and outbox, not inbox or sent; inspect inbox and sent only at names derived from a retained attempt or queued submission. Outbox work includes returned letters and their reason files. For each attempt, check private custody, its sole link, the linked inode’s owner and access list, and whether the known outbox and sent working names identify that inode. Never substitute another inode found at a reused name. An empty attempt directory is removable preparation or cleanup; no takeover can depend on it. Empty letters are distinguished from markers by inode identity and the ordered source state, not size.

A ``taking-`` directory is incomplete takeover regardless of the source’s ACL: the account could change that ACL before losing ownership. A ``ready-`` directory records the protected second name check and ordered ACL removal in step 3. Within that state, the source’s service read-and-write access list, even masked by mode ``0600``, can also indicate rollback restoring the grant. A source at ``sent/sending-NAME`` whose submission access list remains is not evidence of delivery; do not finish it as sent. With a ``ready-`` directory and that list removed, the source cannot leave the checked outbox name through an account’s action while service-owned; its move over the sent marker and its later final naming follow delivery. These ordered transitions, checked ownership and matching names establish completion; link count alone never does. An unexpected link count or access-list shape requires reconciliation, not a guessed phase.

**Table (Private recovery stopping points)** · `tab:publictools:node-mail-private-recovery-states`

|Stopping point or state|Recovery action and conclusion|
|-----------------------|------------------------------|
|Before capture, or attempt directory empty after interrupted creation or cleanup|The source is still the account’s unless another retained attempt identifies it. Remove only the checked empty attempt directory; no cleanup sync is required, and ordinary outbox admission remains separate.|
|Private alias created but either capture directory sync unfinished|No takeover was allowed. A surviving alias is sender-owned; discard it by the private cleanup order. A missing alias has no taken source depending on it.|
|Private alias sender-owned, at any later stop|It may be pre-takeover, returned, or completed. Do not infer which, do not read its bytes and do not resend from it. Known recipient-owned receiving work may be named as cleanup, never as delivery proof; do not remove service-owned receiving work on this evidence. If that naming remains pending, retain this attempt for cleanup retry without blocking a different same-name submission; otherwise remove the private entries. Any source still queued is independently considered after reconciliation.|
|Source service-owned in a ``taking-`` attempt, with any ACL, or in a ``ready-`` attempt with the submission ACL restored|The durable alias locates the source through interrupted takeover or rollback. The taking state remains a return even if the account removed the ACL before takeover. The ACL does not prove that no earlier giving occurred. Clean any identified marker safely, restore the effective grant and sync the source before returning ownership through the inode, then sync the source again before private cleanup. A source moved to ``sent/sending-NAME`` is returned, not completed as sent; move that matching entry back to outbox without replacement and sync both directories when possible, and report a collision without overwriting the newer letter. If the returned sender-owned letter remains at ``sent/sending-NAME``, the best-effort reason tells the sender that this file holds the submission name until the sender moves or removes it.|
|Source service-owned in a ``ready-`` attempt at its original outbox name, with ACL removed; marker absent, in outbox or in sent|Step 3 finished; delivery may or may not have happened. Remove only matching service-owned receiving work and this attempt’s marker, sync their directories, perform the ordered rollback, including the restored-grant sync before ownership return and the source sync afterwards, then clean private entries. Retry the surviving queued source under admission; a duplicate is possible.|
|Private directory rename or its work-parent sync interrupted|A surviving ``taking-`` state returns the source; a ``ready-`` state at the original outbox name also returns before retry. Step 4 cannot precede the successful sync. Both names present or unexpected custody require reconciliation.|
|Recipient-owned receiving name encountered during a retry|Name it without replacement and sync inbox; it is the recipient’s file, not proof that this source arrived. Then retry the source. If naming fails before this attempt’s giving, return the source with the interrupted-work qualification.|
|Source service-owned in a ``ready-`` attempt at ``sent/sending-NAME``, no longer at its outbox name, with ACL removed|Step 8 followed giving and the inbox sync. Finish final naming and ownership, then private cleanup. A different inode at the original name is another submission.|
|Source service-owned in a ``ready-`` attempt at neither known source name, with ACL removed and the expected private/public links|Step 9 followed delivery and moved the protected source to its final sent name. Finish ownership through the private descriptor, without enumerating sent or reading payload bytes, then private cleanup. This conclusion requires the ordered ACL/name state, not link count alone.|
|Giving ownership, its sync, private unlink or attempt-directory removal interrupted|Reconcile ownership and identity as above. A reappearing sender-owned alias or empty attempt directory is tidying only; repeat cleanup without resending.|
|Rollback interrupted|The private alias remains until ownership return is synced. Complete required marker and receiving removals, restore the effective grant and sync the source before giving back, then sync the source again. A sender-owned alias permits only private cleanup.|
|A ``taking-`` source was moved by its sender to ``draft``, ``read`` or another name, or its public name was unlinked|The private descriptor still locates the inode. Complete the ordered ownership return without searching those folders or inventing a replacement public name. If the sender removed its last public name, removing the private alias completes that sender’s deletion.|
|Rollback interrupted after ownership return|The restored grant was synced before ownership changed. Reconcile the surviving owner; a sender-owned alias is cleanup only and is never resubmitted from the alias. Any surviving queued submission is considered independently after reconciliation.|
|Foreign custody, conflicting work, unexpected entry, link count or ACL, or no safe binding for a retained source|Keep uncertain bytes protected, name the location and require administrator reconciliation; do not guess delivery or a former account binding.|

Recovery no longer sweeps completed correspondence for unindexed leftovers. A recipient-owned receiving file with no retained attempt, a service-owned inbox orphan, and leftovers from older implementations or manual changes are found only when met by a known name or by the administrator’s manual inspection with the service stopped. Damage to the private work directory can hide unfinished work; report detected damage and do not reconstruct it by a history sweep. There is no separate check command. Private names and their custody must be preserved with the mailbox on restore.

A withdrawn sender’s remaining files stay inside its sealed mailbox. Startup does not send them. A withdrawn recipient causes surviving submissions from active senders to be returned; matching service-owned unfinished work is cleaned up before source ownership returns. Recipient-owned mail in the withdrawn mailbox remains there.

If a stopped attempt and sender withdrawal coincide, a service-owned source in the sealed mailbox stays service-owned for administrator reconciliation. Startup removes and syncs only its matching unfinished receiving file in an active recipient's inbox. It does not infer the former sender's number from the sealed root or give that source to a new holder.

An administrator resolving an orphan stops the service, removes the affected account from the registration file, inspects the named files and retains uncertain bytes before starting the service again. It does not turn an unexplained marker into a sent letter or grant a sealed mailbox to a new holder.

## Registration and recipient policy · `sec:publictools:node-mail-registration`

**Decision (Registration through one complete file)** · `dec:publictools:node-mail-registration-publication`

The administrator writes a complete temporary file in the administrator-owned directory ``/etc/superloop-node-mail/``, closes it and renames it over ``registration.toml`` with the required custody. Only the administrator may write that directory; the service can traverse it and read the registration. The published file must not remain open for further writing. This file is the administrative interface; there is no ``apply``, ``seal``, ``reopen``, reload or separate check command. Commands publishing a whole candidate or editing individual rows were alternatives. An in-place save can be read halfway through, and a rename-away save can leave the file absent when read; either may stop the service.

The registration has no version field in this form. Only ``recipients``, ``accounts`` and, for listed policy, ``pairs`` are allowed.

```toml
recipients = "open"

accounts = [
  { name = "build-team", uid = 24001 },
  { name = "analysis-team", uid = 24002 },
]
```

The file is administrator-owned and not writable by accounts or the service; a narrow read grant lets the service read it. The numbers are illustrative. Each row contains exactly a name and its numeric uid. The name must resolve to that uid. Duplicate names, duplicate uids, the service’s own uid, reserved prefixes and unrepresentable complete mail filenames are refused.

For listed policy:

```toml
recipients = "listed"

accounts = [
  { name = "build-team", uid = 24001 },
  { name = "analysis-team", uid = 24002 },
]

pairs = [
  ["build-team", "analysis-team"],
]
```

``pairs`` is required with ``"listed"`` and may be empty. It is not accepted with ``"open"``. Each pair contains two registered names, in sender–recipient order. Duplicate pairs and unknown names are errors.

**Choice:** missing ``recipients`` is an error, not an implicit default. The diagnostic supplies the line to add: ``Missing recipients setting. Add recipients = "open", or select "listed" and supply pairs.``

Errors identify the file, location, offending value and remedy. For example: ``accounts[1].uid: "analysis-team" resolves to 24002, not 24001. Correct the uid, publish the complete file and start the service after repair.``

**Decision (Registration notification)** · `dec:publictools:node-mail-registration-notification`

The service watches the registration’s dedicated parent directory with its own kernel notification instance, installed before the first reading. Watching the file inode and repeatedly checking its path was the alternative; there is only one configuration watcher.

**Rule (Registration observation)** · `rule:publictools:node-mail-registration-observation`

Close-write, name creation, removal, movement and attribute changes request a reading of the registration. Events received during a send or transition coalesce into a reading after that work completes. Check configuration work between sends, not after draining the queue. An event is a hint, not the contents or outcome of a change; judge absence when opening the file, not from a removal event alone. A safe reading with identical bytes checks custody but does not repeat the transition. A configuration-queue overflow requests a fresh reading, not mail-history recovery. Before relying on the watch or reading the file, check that its dedicated parent is the expected administrator-owned directory, without a symlink substitution and without write permission for another account. Replacement or mounting over that parent is maintenance requiring stop and start.

The registration is a checked administrator-owned single-link regular file, opened without following a symlink. Loss of its watch follows (`rule:publictools:node-mail-mailbox-watch-failure`). Changes through another path or a memory mapping are not a supported publication route. The service finishes an already running attempt with its original bindings before reading again. A file merely held open has not started and does not delay withdrawal.

## Provisioning, withdrawal and retained history · `sec:publictools:node-mail-lifecycle`

The service provisions and seals within the registration transition; the administrator establishes the service identity, outer deployment and mandatory-policy mapping. Resolve the service name through the user database and a manager-started identity probe before granting access; compare uid and primary gid, provision numeric ACLs and read back their effective masks. A mismatch diagnostic names the service name, both values and their resolvers. Validation and inspection of the whole candidate precede filesystem changes. A sealed root named by a row, changed uid or invalid row ends the service with the failed place named.

**Procedure (Change node-mail registration)** · `alg:publictools:node-mail-registration-change`

1. The administrator publishes the complete file as (`dec:publictools:node-mail-registration-publication`) describes. Startup is the first transition; later readings follow (`rule:publictools:node-mail-registration-observation`).
2. Between sends, the service reads, parses and resolves the complete candidate, then inspects active and retained roots without changing them (`req:publictools:node-mail-retained-root-reading`). No new send starts during the transition. It does not isolate an account whose check fails (`rule:publictools:node-mail-registration-failures`).
3. Before dropping a withdrawing sender’s binding, finish its pending givings under the old binding. Untaken submissions, including held-open letters, stay unsent. An unresolved giving is a transition error; after a restart, missing former bindings are not guessed from the current account database.
4. Seal removed roots and prepare missing roots under the service’s custody, preserving (`rule:publictools:node-mail-identity-reuse`) and (`rule:publictools:node-mail-custody-confirmation`). Read back the resulting custody before the candidate becomes active. Completed changes remain if a later operation fails.
5. Activate the prepared snapshot and reconsider known affected work. Ordinary registration transitions use fixed custody checks and known affected work, never full recovery or an enumeration of completed correspondence. Report completion, then read the current file again if another notification arrived during the transition.

Registration reading and comparison cost the configuration’s bytes; validation and resolution cost its administrator-selected accounts and pairs. Custody inspection and retained-root reading cost the administrator-created roots and the fixed folder objects, including work, per active account, not their correspondence. Preparation costs the changed roots’ fixed layout; sealing changes only a root. Finishing a withdrawal costs its pending givings, the work that withdrawal asks to complete. Account lookup uses the system’s name service and can block or fail; filesystem calls can also block, so these work dependencies promise no maximum elapsed transition time. Configuration changes received meanwhile are read after the current transition, not interleaved with it.

**Rule (Identity reuse requires sealing)** · `rule:publictools:node-mail-identity-reuse`

A candidate uid still granted by another name’s unsealed root cannot receive a new grant until the earlier root is sealed. The transition names both roots if their custody cannot be resolved and ends rather than admitting the reused identity. Recreating the same name and uid without withdrawal cannot establish whether the holder changed.

**Rule (Registration failures)** · `rule:publictools:node-mail-registration-failures`

An error reading registration or carrying out its transition ends the service with a configuration-failure exit and a diagnostic naming the file or path, failed operation and completed changes. A parse error also names its location, offending value and repair. An invalid file makes no candidate changes; a later failure may leave completed preparations or seals, which are reported rather than silently undone. There is no paused or isolated account state and no continuation under the previous configuration after an error. An ordinary refused or returned letter follows the sending contract and does not end the service. Configuration failure stops mail for every account until the administrator repairs the fault and starts the service successfully (`dec:publictools:node-mail-restart-policy`).

**Requirement (Read retained roots once)** · `req:publictools:node-mail-retained-root-reading`

One checked reading of active and retained roots supplies the transition’s custody work, including unregistered roots left unsealed by interruption. It reads root metadata and grants, not letters; unreadable custody is an error, not an empty result. The provisioner must seal a retained root from its checked grant without requiring the withdrawn row in the active resolver or guessing the former holder from the current account database.

### Mailbox roots and retained history · `sec:publictools:node-mail-retained-roots`

**Choice:** A new mailbox root is made complete under a service-only preparation parent beside ``accounts`` on the same filesystem, read back and published by rename without replacement; an unfinished preparation holds nobody’s letter and is removed and begun again, while anything other than an identified unfinished preparation refuses the change. Preparing in place was possible, but a half-made root has no account grant yet and could not be told from a sealed one.

Set initial modes and grants while the service owns the prepared objects, then give ``draft`` and ``read`` to the account; preparation must not depend on changing their permissions after that handover. Repeated provisioning inspects those directories under (`rule:publictools:node-mail-account-folder-custody`), without resetting the account’s permissions.

The root is service-owned both when active and when sealed. **The seal is the absence of the account’s traversal grant on that root.** The service retains owner access for recovery. Nothing inside the root is changed by sealing.

The withdrawn account’s untaken submissions remain inside, unsent. Its delivered letters and read history remain too. Their locator is the retained mailbox directory name.

A row over a sealed root refuses the complete file: ``Mailbox build-team contains retained mail for its previous holder. Choose another name, or ask the administrator to reopen it for that same holder.``

To reopen, the administrator establishes that this is the same holder, verifies the account mapping, restores that root’s traversal grant and publishes the row with the service stopped; a running service would otherwise seal the unregistered root again. The next start checks the reopened mailbox’s owners against the row and exits on a mismatch, with the narrow account-folder check in (`rule:publictools:node-mail-account-folder-custody`). Reopening is not an automatic consequence of adding a row, and the file has no reopening assertion.

A changed uid for an active directory also refuses the complete file. It needs withdrawal and administrator reconciliation, not an ownership update in place.

Registration can rebuild structure and access, not letters or the history embodied in retained roots. A restore must preserve those roots and their seals rather than reconstructing history from current rows. This directory is the memory; preserving it now rests on the service’s correctness under (`dec:publictools:node-mail-managed-storage`). Retaining even an empty sealed root prevents unnoticed reuse through ordinary provisioning. Deleting it, or recreating the same name and uid without withdrawal, defeats that memory. Open descriptors, surviving processes and aliases outside the root remain the administrator’s responsibility when reusing a uid.

Hand-carried correspondence remains separate history. Cutover stops manual carriage for new submissions after the service is ready; it neither resubmits old letters nor deletes old copies. Automated history conversion is not part of first delivery.

### Administrative operations · `sec:publictools:node-mail-administration`

**Table (Administrative operations)** · `tab:publictools:node-mail-admin-operations`

|Administrator’s act|File operation or command and result|
|-------------------|------------------------------------|
|Register or withdraw an account|Publish a complete replacement at ``/etc/superloop-node-mail/registration.toml``. The service completes its current operation and carries out the change, including preparation or sealing. The journal reports completion or the failure and completed changes.|
|Ask what is happening|``systemctl status superloop-node-mail`` reports the unit’s state; ``journalctl -u superloop-node-mail`` reports startup, completed configuration transitions and named failures. There is no separate runtime-state file or status helper. A completed transition’s log entry is historical evidence, not permission for concurrent manual custody work.|
|Repair a configuration failure|Repair the named file, identity or filesystem fault, publish a complete file and run ``systemctl start superloop-node-mail``. Startup succeeds only after the first transition succeeds; another error leaves the unit failed.|
|Reopen retained mail for the same holder|Stop the service, establish the holder, verify the mapping and retained custody, restore the root’s traversal grant and publish the complete file before starting. The administrator, not a flag or account name, establishes continuity of the holder.|
|Enable an accepted installation|After acceptance, ``systemctl enable --now superloop-node-mail``. Installation alone leaves the unit disabled.|

**Rule (Confirmed custody changes)** · `rule:publictools:node-mail-custody-confirmation`

The service completes the withdrawing sender’s pending givings before dropping its binding, then removes only the retained root’s account traversal grant and reads back the seal before activating a candidate that reuses the uid. It does not change contents or revoke existing descriptors. An unreadable root, ambiguous grant or failed custody change ends the transition. Manual reopening requires the service stopped throughout the custody work and file publication; the next start validates the reopened root against the complete candidate. The same-holder decision remains the administrator’s.

### Refusals, waiting and retry · `sec:publictools:node-mail-refusals`

A returned submission remains in outbox under its original name, owned by its sender. The service attempts a plain-text reason beside it, owned by the service and readable by the sender.

**Choice:** use ``NAME.error``; if that cannot be represented, use a noncolliding service reason name and identify the source safely in the text. A reason never overwrites an actor’s file. A different sidecar spelling was possible. **Choice:** the service removes its reason when the corresponding letter has gone or is taken again; timed expiry was possible but would detach the explanation from the submission.

Examples:

```text
analysis-team.notes.letter: unknown recipient "analysis-team".
Check the address or ask the administrator to register it.
This attempt was not delivered.
```

```text
analysis-team.notes.letter: 1048577 bytes exceeds the 1048576-byte limit.
Split or shorten the letter and submit it again.
This attempt was not delivered.
```

```text
analysis-team.notes.letter: the recipient's inbox cannot receive this letter.
Ask the administrator to repair mailbox access, then retry.
This attempt was not delivered.
```

For a returned letter left at its sender-chosen working name, substitute the actual name and path safely in this reason:

```text
Your returned letter remains at sent/sending-NAME because its outbox name is occupied.
Move or remove that returned file to release NAME; do not overwrite the newer outbox letter.
An earlier attempt may already have delivered.
```

After interrupted work, the best-effort reason written during recovery says that an earlier attempt may have delivered. A later refusal repeats that line only while the letter is unchanged since its return and the service has not restarted. After giving, errors are reported as completion pending, not as unsent.

**Choice:** writing the reason is best effort; failure is logged. This matches the reason beside a refused submission in (`[ORCHESTRATION-inv:nodemail:opaque-delivery]`). Requiring successful reason placement was the alternative.

The service remembers refused source identity and change observations in memory. It reconsiders changed submissions and known work affected by a completed configuration transition; unchanged registration bytes cause no repeated transition. Startup follows the recovery procedure. It uses bounded retries for failures whose repair may produce no useful notification. No delivery record is kept.

Comparing the source’s change time with the reason’s time is not sufficient. The clock can move, timestamps can compare equal, and takeover itself changes the source. The reason is an explanation, not a reliable retry record.

A held-open letter waits without an account-facing error. A writer's close, a move or any other change of the letter wakes another lease attempt. After an attempt waits, its read-close hints are ignored until its retry is due, so the service's own read-close cannot make it spin. A bounded retry of known waiting files covers those closes and missing hints. The lease decides whether all conflicting opens have gone.

## Service and access prerequisites · `sec:publictools:node-mail-service`

One systemd service runs under its dedicated account. Notifications identify changed folders. Startup and lost-mail-notification recovery follow the sending section. Ordinary registration changes inspect root and folder custody and known affected work, not folder contents; ordinary sending follows addressed changed and waiting letters and does not invoke full recovery (`prin:publictools:time-independent-of-what-grows-through-use`).

**Rule (Watch failure)** · `rule:publictools:node-mail-mailbox-watch-failure`

Failure to install a required registration or mailbox watch during startup or a registration transition is a transition error. Loss of either watch during ordinary operation ends the service with an ordinary failure, not the configuration-failure status; the bounded restart policy returns through startup recovery (`dec:publictools:node-mail-restart-policy`). Report the watched path and failed operation. Neither case substitutes periodic full recovery or a polling scan of completed correspondence.

**Table (Work dependencies)** · `tab:publictools:node-mail-work-dependencies`

|Pass|Work it follows|
|----|---------------|
|Registration reading and comparison|Configuration bytes and fixed file and parent custody checks.|
|Transition validation, retained-root inspection and provisioning|Administrator-selected accounts, pairs and retained roots; a fixed folder layout per account, not their contents.|
|Withdrawal completion|The known pending givings that withdrawal asks to finish.|
|Ordinary send|The addressed letter’s bytes, fixed custody checks, bounded name attempts and private capture/cleanup.|
|Startup or lost-mail-notification recovery|Mailbox roots, outbox entries including returned letters and reasons, and retained attempt directories; each attempt has at most one private link. No completed inbox or sent listing.|
|Configuration overflow|One fresh file reading and, only if changed, its transition.|
|Known retry, cleanup or mailbox notification|The named affected entry or known pending work.|
|Manual orphan inspection|The correspondence the administrator explicitly asks to inspect.|

The administrative set and the unfinished or queued work can grow; these dependencies are not constant-time or elapsed-time promises. Accumulated completed letters in inbox, sent or read do not determine an automatic pass (`prin:publictools:time-independent-of-what-grows-through-use`). Stale private cleanup is unfinished work, not a retained delivery history.

**Choice:** use a persistent no-login service identity and system unit named ``superloop-node-mail``. A dynamic uid would invalidate durable numeric grants. The unit uses its own group and no supplementary account groups, ``CAP_CHOWN`` and ``CAP_LEASE``, ``NoNewPrivileges=yes``, ``UMask=0077``, ``ProtectSystem=strict``, ``ProtectHome=yes``, ``PrivateTmp=yes`` and ``PrivateDevices=yes``. Writable paths are limited to managed mail storage; no runtime-state publication directory is required. The capability scope remains that stated under custody; no DAC-only claim hides drafts or read history from a capable trusted service.

Use the manager's normal executable transition, with no required new process domain or ``SELinuxContext`` override. The access measurements support their tested operations, not an unmeasured final unit. A failed prerequisite prevents enabling and names the operation and object class without printing payload bytes. Additional syscall restrictions need measurements of the actual operations rather than a speculative filter list.

There is no delivery journal, capacity allocation, lifetime ledger, evidence attribute or verification socket. There is no promise of exactly-once delivery, a deadline, a fair share or survival of storage failure.

**Decision (Unit service type)** · `dec:publictools:node-mail-unit-type`

Use ``Type=notify`` with readiness sent by the main process only after its first registration transition succeeds. Process existence alone must not complete startup. ``Type=simple`` with a separately published administrative state was the alternative; that command and state protocol is not retained.

**Decision (Unit restart policy)** · `dec:publictools:node-mail-restart-policy`

Use a dedicated nonzero configuration-failure exit in ``RestartPreventExitStatus`` so a failed registration reading or transition stays stopped; the administrator repairs the fault and starts the unit. Retrying the same file or adding a path unit were alternatives. Other process failures retain ``Restart=on-failure``, ``RestartSec=5s``, ``StartLimitIntervalSec=10min`` and ``StartLimitBurst=5``: one crash gets another start, while failures exhausting that allowance remain failed and visible. An administrator’s stop stays stopped. The manager’s start timeout bounds waiting for readiness, not a blocked name-service or filesystem call inside the process; acceptance reads the resulting manager behaviour.

## Supplied measurements and their limits · `sec:publictools:node-mail-measurements`

These are supplied observations, not results from the final service. The original scripts and outputs remain measurement evidence; the summaries do not silently substitute a corrected recipe for what ran. Access, ownership and naming success do not establish power-loss durability. Numeric probe identities are not production allocations.

### M1: service-manager access · `sec:publictools:node-mail-measure-service`

On 2026-11-29, on one enforcing node with ``selinux-policy-44.6-1.fc44``, matching database and manager uid 2 read outbox, wrote outbox and staging, renamed into inbox and was refused a control directory. Both the manager-selected shell context ``system_u:system_r:initrc_t:s0`` and the explicitly requested ``system_u:system_r:unconfined_service_t:s0`` passed, exit 0 and wall 0.04 s each. Matching identity was established by database and transient-unit readings; no stand-in ``runuser`` reading is claimed. Earlier name resolution gave uid 99 through the database and 65534 through the manager, explaining an ACL refusal without identifying a mandatory-policy denial. The successful reads establish neither the final executable's transition nor its complete operation set.

### M2: confined account and ACLs · `sec:publictools:node-mail-measure-account`

On 2026-11-29 under the same measured policy, a confined login in ``staff_u:staff_r:staff_t:s0-s0:c0.c1023`` created an outbox letter under umask 077 with service entry ``user:2:r--`` and effective mask ``r--``, shown mode 640 and type ``mail_spool_t``. It could not list private staging. The service read the letter and granted account read access to a service-owned inbox file, exit 0 and wall 0.05 s. The account read, could not append, moved and reread that file. A mode-0600 observation left a named service entry present but ineffective through its mask; a separate service-created outbox file without an account grant was unreadable by the account. These demonstrate ACL effects, not the new ownership-giving sequence.

Supplied observations from 15:20 to 15:23 UTC on 2026-11-29 found confined-account writes under ``mail_spool_t`` and ``user_home_t`` and refusal under ``var_lib_t``. The administrator read policy version ``selinux-policy-44.6-1.fc44`` at 15:47 UTC, not during that earlier window; no intervening change was known. A service search entry changed a private home's shown mode from 0700 to 0710 through the ACL mask, not a group grant. These are scoped placement observations, not an access guarantee for other labels or policies.

### M3: unit hardening · `sec:publictools:node-mail-measure-hardening`

On 2026-11-29 under the measured policy, the M1 operations passed with ``ProtectSystem=strict``, ``ProtectHome=yes``, ``PrivateTmp=yes``, ``PrivateDevices=yes`` and writable paths limited to the disposable tree, exit 0 and wall 0.08 s. The control remained inaccessible; homes were hidden and an outside-tree write was refused. This did not test the final executable, its new capabilities, leases or persistence sequence.

### M4: persistent spool label · `sec:publictools:node-mail-measure-persistence`

On 2026-11-29 from 16:04:53 to 16:05:07 UTC under ``selinux-policy-44.6-1.fc44``, restoring a hand-labelled disposable spool tree returned it to ``var_spool_t``. One local ``mail_spool_t`` mapping was added without reloading kernel policy, exit 0 in 1 s; the local list grew from six lines to seven. Restoration relabelled eight objects and verified the root, outbox, staging and inbox; the second pass changed nothing. Default-context service access passed with database and manager uid/gid 2, exit 0 in 0.05 s, and new files inherited the wanted type. The confined account's ACL exchange also passed. Removing the mapping without reload exited 0 in 1 s; the local list equalled its before-list, the tree returned to its default label and was removed. The probe does not establish behavior across policy updates, whole-system relabeling or power loss. These walls measure probes, not delivery cost.

Supplied expected-label readings on 2026-11-29 found ``mail_spool_t`` for the traditional mail-spool paths and ``var_spool_t`` for a separately named spool. The required mapping tools were present. This supports the local-mapping choice; it does not establish that another mail application's tree is available for use. Failed mapping cleanup or a differing before/after list requires diagnosis, not removal of unrelated rules.

### M6: ownership and sticky directories · `sec:publictools:node-mail-measure-takeover`

The supplied run on 2026-11-29 from 22:57:58 to 22:58:29 UTC used disposable mail storage and service-owned sticky exchange directories with account ACLs. After takeover and access restriction, account attempts to read, write, chmod, remove, rename, replace or link the service's work were refused. An account could plant its own marker-looking file; its owner distinguished it from service work. A descriptor opened for writing before takeover could still write, so ownership alone was insufficient. This was not a two-account, power-loss or complete sending test; the original script and output are the evidence for its exact operations.

### M7: exclusive lease and competing opens · `sec:publictools:node-mail-measure-lease`

The supplied run on 2026-11-29 from 23:00:00 to 23:00:26 UTC found ``CAP_CHOWN`` alone insufficient to lease the account's file and ``CAP_CHOWN`` with ``CAP_LEASE`` sufficient. A closed file admitted an exclusive lease; existing readers or writers prevented it. A competing opener waited, the lease observation showed it was no longer exclusive, and the attempt returned the source. Symlinks, additional hard links and unreadable sources were not started. The probe does not establish forced-break handling during prolonged completion, the final program's path checks or crash persistence.

### M8b: two accounts and receiving-file publication · `sec:publictools:node-mail-measure-two-accounts`

The supplied run ended at 23:35:51 UTC on 2026-11-29 and cleanup at 23:35:52 UTC, on XFS with enforcing policy and kernel ``7.2.11-300.fc45.x86_64``. A system unit used service uid 2 and ``CAP_CHOWN`` plus ``CAP_LEASE``; actors used two distinct otherwise unused numeric identities without capabilities, in the administrator's context rather than confined logins. Mailbox roots were administrator-owned. A 330,000-byte receiving file was created exclusively and fully reserved; a second exclusive create failed. Both parties' tested access and mutation attempts before giving were refused. Giving made the bytes readable. When the recipient moved the file to read before final naming, that rename found no file and sender completion still succeeded. A planted receiving file stopped exclusive creation; that case did not execute rollback. An empty letter completed all ten steps. The script used ordinary rename, not the final no-replace operation, and did not test power loss, full storage or the complete named sync sequence. Its script and output remain the evidence, not a claim that every design operation was measured.

### Private-link permission probes · `sec:publictools:node-mail-measure-private-links`

On 2026-12-01 from 18:24:55 to 18:25:08 UTC, a disposable spool-labelled tree on XFS with project quotas enabled was tested by a manager-started stand-in identity under ``initrc_t`` with ``CAP_CHOWN`` alone. A hard link to a read-only-granted account-owned source was refused before takeover. After takeover linking succeeded, the count became two, the alias was readable and unlinking restored the count to one. The scoped audit reading recorded no denials. The command wall was 0.09 s, not the cost of the recovery sequence. The probe tree had no project of its own.

On 2026-12-01 from 18:51:47 to 18:51:52 UTC, the same kind of disposable tree and domain permitted a link before takeover when the account’s source granted the service read and write. A path-based link and a link through an already open descriptor both succeeded; the source remained account-owned and its link count became two and then three. The alias was readable. The read-only control was refused; the scoped audit reading recorded no denials. The command wall was 0.06 s. Both probes restored the prior mapping list and removed their disposable trees. They establish the tested permission paths, not the final unit’s domain, a renamed or unlinked source during capture, project-inheritance boundaries, leases, crash persistence or the added directory-sync cost. Those remain acceptance readings.

## Build slices and evidence still needed · `sec:publictools:node-mail-tests-and-decisions`

**Requirement (Acceptance evidence)** · `req:publictools:node-mail-acceptance-evidence`

Before enabling, test the actual unit with confined accounts, the service-owned mode/ACL layout, sealing and uid reuse, close notifications, a competing opener and forced lease breaks, final-name collisions and reachable full-storage failures. Read the library’s stop fixtures at the candidate commit for every transition and named sync, and record their coverage, counts and results alongside the actual unit’s arbitrary-time kills and abrupt storage-loss results. The final executable has no stop points or separate test variant. Power-loss tests check the synchronization protocol; they do not substitute for its orders. No host namespace observation establishes node deployment access. No general load benchmark, separate check command or second parser is needed (`[ORCHESTRATION-prin:environment:testing-serves-the-product]`).

Exercise changes arriving during a send and during a transition, checking that configuration is considered between sends before the queue is drained. Verify that safe identical bytes do not repeat a transition; ordinary transitions and sends must not invoke full recovery or enumerate completed letters. Hold the administrative set fixed and vary completed correspondence to check this dependency separately from time spent on the work actually requested (`prin:publictools:time-independent-of-what-grows-through-use`).

Exercise preparation and sealing by the dedicated service identity without DAC-override capabilities, interruption before sealing a removed row’s root, repeated provisioning, pending givings during withdrawal and manual reopening with the service stopped. Readiness follows the first successful transition only. Exercise a watch-installation failure during a transition and loss of either watch during ordinary operation: the former stays stopped as a configuration failure, the latter follows bounded restart, and neither starts the removed periodic full pass. Parse, lookup, custody and transition failures end the unit and do not restart it; ordinary sending refusals do not end it. Diagnostics name the fault, completed changes and repair without claiming rollback. A failed transition may leave useful prepared roots or completed seals.

The following registration and recovery measurements M1–M12 are acceptance evidence still to obtain on the configuration and spool filesystems under the actual unit restrictions; they are not the dated access probes above and none is claimed as run.

|Case|Reading and required evidence|
|----|-----------------------------|
|M1: complete replacement|Install the directory watch before the first reading; write, sync and close a complete temporary file, rename it into place and read the selected bytes. Record the event sequence and rename cookies, and test replacement during startup and a transition.|
|M2: in-place write|Pause a truncating write after its first part and read then; demonstrate why this publication form can expose an incomplete file and is unsupported.|
|M3: rename-away save|Remove the old name by rename before creating the new one; record the events and whether the file is absent when read. Absence, not the removal event alone, causes the error.|
|M4: attributes and links|Change mode, owner and ACL, and add a hard link. Read attribute notifications and verify refusal when file custody is unsafe; an event is not itself the custody verdict.|
|M5: parent replacement|Replace the watched parent and observe the old watch’s loss and the missing coverage of the new directory. This is maintenance requiring stop and start, not a supported save. Include a mount over the parent.|
|M6: symbolic link|Place a symlink at the registration name and change its target through another path. The file is refused; do not claim that such target changes reliably notify the watched directory.|
|M7: overflow|Generate distinguishable events without draining the configuration queue, observe actual overflow, and verify a fresh file reading. A count of coalescible events proves no overflow; identical safe bytes still cause no transition.|
|M8: unrelated traffic|Generate unrelated configuration traffic and show that the dedicated directory and separate notification instance do not turn it into mail-queue overflow or registration transitions. Record counts, not unrelated file contents.|
|M9: mandatory policy|Read watch installation, provisioning, private-directory creation/removal and linking through ``/proc/self/fd/FD`` with ``AT_SYMLINK_FOLLOW`` before takeover under the final executable’s actual domain and restrictions. Test read/write grants and the read-only refusal, a source renamed or unlinked during capture, and the intended mailbox project-quota layout; record errors and relevant audit denials. Include a present read/write entry masked by ``chmod 600``; it must refuse capture just as a missing effective grant does.|
|M10: account-owned folders|As the account, change the mode, permitted group and ACL of its own ``draft`` and ``read``, including removing their read permission; registration still succeeds. Separately introduce a wrong owner, missing folder or non-directory as administrator; registration fails. Check the trusted root and exchange folders as well.|
|M11: user-filesystem mounts|Read ``fusermount3`` availability and mode and ``/etc/fuse.conf``; test whether the account can mount over its folders, whether the service sees that mount, and whether inspection or sending blocks. Use a disposable deployment with an independent recovery route. A blocked kernel call is not made bounded by a userspace deadline.|
|M12: private recovery cost|Before implementation, measure the per-attempt directory, link and three-sync protocol described below on the actual spool filesystem and mailbox quota layout. A scoped probe on 2026-12-01 used 200 letters in a disposable tree labelled as the mail spool, with a service stand-in, on XFS (``rw,relatime,seclabel,inode64,logbufs=8,logbsize=128k,sunit=256,swidth=256,prjquota``); it did not measure mailbox quota placement, the rollback grant sync or the final unit's restrictions. In milliseconds, median/p90/p99 were: added total 0.365/0.413/3.085; three directory syncs 0.251/0.292/2.957 (attempt 0.129/0.154/0.483, work after creation 0.001/0.002/0.004, work after rename 0.120/0.138/0.320); five operations 0.111/0.128/0.185 (mkdir 0.046/0.056/0.107, link 0.019/0.022/0.060, rename 0.018/0.021/0.039, unlink 0.013/0.015/0.039, rmdir 0.013/0.015/0.028); the 1 KiB file-write-and-sync baseline was 0.311/0.392/3.569. The probe exited 0 with no work left. These figures are preimplementation evidence, not the M12 acceptance reading under the actual unit.|

Before implementing private recovery, run M12 on the intended spool filesystem: measure mkdir, descriptor-based hard link, taking-to-ready rename, unlink, rmdir and the three directory syncs, both individually and as the ordinary attempt’s added work. Record repetitions, medians and tails, filesystem and mount options, quota placement and failures; compare an ordinary letter with and without that work without claiming the earlier permission-probe walls as its cost. Report the two capture syncs separately as discoverability barriers required by the record’s persistence model, and the taking-to-ready sync as progress preservation that avoids a possible duplicate. There are no cleanup syncs. Measure the additional rollback grant sync separately from successful-delivery cost. If the measured cost warrants reconsideration, bring back the flat alternative before implementation.

Alongside those timings, record which persistence dependencies the deployed filesystem supplies independently and the basis for that conclusion. Distinguish the cost of the record’s explicit barriers from filesystem-specific ordering; elapsed-time measurements alone do not establish crash ordering.

|Sync|Purpose in the record’s model|Filesystem-specific question|
|----|-----------------------------|----------------------------|
|Attempt directory after link|Keeps capture discoverable before takeover.|Whether the deployed XFS ordering already supplies this dependency.|
|Work parent after directory creation|Keeps the attempt directory discoverable before takeover.|The same question for the parent entry.|
|Work parent after ``taking-`` → ``ready-``|Avoids losing progress and returning a delivered letter for possible retry.|Whether the later inbox sync already forces this rename durable.|
|Both cleanup syncs|Removed; replaying cleanup changes no delivery conclusion.|No replacement measurement or barrier is required.|

Record the effective configuration-failure status, readiness type, restart settings and start timeout under the system manager. Check that configuration failure stays stopped with the same bad file present, repair plus start succeeds, a crash restarts and reconciles, repeated crashes exhaust the allowance, and an administrator’s stop stays stopped. Nothing in the former lock, helper or reload-acknowledgement acceptance substitutes for these readings.

**Procedure (Run unit acceptance)** · `alg:publictools:node-mail-acceptance-run`

Acceptance runs the candidate executable, built from the unlanded last commit, and its unit restrictions on disposable storage with test accounts, from an operations script independently read before its root actions. For the acceptance, before any production use, mount that storage at the service's own spool path, ``/var/spool/superloop-node-mail``, so acceptance exercises its persistent label mapping; remove the disposable mount afterwards. Record the executable revision, unit configuration, numeric identities, kernel, policy, filesystem, the persistent mapping read and observed labels, commands, outcomes and walls. The supplied probes above are scoped evidence, not acceptance of the final unit. Controlled acceptance runs are permitted before acceptance; production activation and automatic enabling are not.

**Table (Deployment acceptance evidence)** · `tab:publictools:node-mail-deployment-evidence`

|Evidence|Smallest deployment reading|Acceptance result|
|--------|---------------------------|-----------------|
|Numeric identity|Compare the user database, a manager-started identity probe before grants, and the actual service process.|Uid and primary gid agree; a mismatch prevents grants and activation.|
|Labels|Read the persistent mapping for the service's own spool path with disposable storage mounted there; restore labels twice, inspect root, folders and new files, then use confined account logins and the actual unit.|The recorded mapping, effective labels and access agree with the design; the second restoration changes nothing. A hand-applied label or a spool mounted at another path is insufficient.|
|Capabilities and confinement|Read actual identities, groups and capabilities; send through the hardened unit and try a private-home read and an outside-tree write.|Only the planned powers and reach remain; no claim that mode bits hide reachable draft or read contents from the trusted capable service.|
|Registration publication|Run registration and recovery measurements M1–M12 and the transition cases in (`req:publictools:node-mail-acceptance-evidence`).|Only the supported publication path is relied on; no isolated-account state, administrative command protocol or unchanged-byte transition remains. A custody or transition failure is fatal, not successful continuation.|
|Readiness and restart policy|Record the effective readiness type, configuration-failure exit, restart delay, start-limit values and start timeout; fail configuration, repair and start, then crash once and repeatedly with thirty-second runs. Separately stop administratively.|Startup succeeds only after the first transition. Configuration failure stays stopped; ordinary sending refusals do not stop the unit. Crashes restart under the five-start, ten-minute allowance; an administrator’s stop stays stopped.|
|Repeated provisioning|Through registration, have the service prepare two roots, add representative mail, then repeat inspection and provisioning with changed account-folder permissions.|No lost mail, reset or widened grant; account-folder modes, groups and ACLs are not continuing registration conditions.|
|Sealing and reuse|Withdraw through the file; finish pending givings and seal in the transition, then try fresh access by the withdrawn uid and ordinary registration over the retained name. Interrupt before sealing and restart without the removed row. Reopen for the same holder only with the service stopped.|The service seals from checked retained custody; root traversal and ordinary name reuse are refused, and contents remain. The next start checks a manually reopened root’s owners. Open descriptors, surviving processes and external aliases remain the administrator’s separate reuse responsibility.|
|Lease breaks|Hold conflicting opens and force lease breaks during real sending by the final unit; use the library stop fixtures for controlled transition coverage, not stop points in the executable.|Before giving, unchecked bytes do not proceed; afterwards completion follows the sending contract and is not reported unsent.|
|Full storage|Exhaust a bounded disposable filesystem at reservation and at reachable metadata operations, including reason placement and completion. A copy cannot exhaust space already fully reserved; completion exhaustion requires actual metadata exhaustion.|No false sent; pre-delivery failures return or retain protected work when cleanup fails, and post-delivery failures remain completion work. Reason failure is logged.|
|Persistence|Read and count the library stop fixtures at the candidate commit for interruption at every transition and failure at every named sync. Separately kill the final unit at arbitrary moments and abruptly remove its underlying storage on a disposable deployment-representative stack.|Restart follows the state table without false sent. Process killing alone does not establish power-loss durability; missing fixture or deployment evidence is not a pass.|

**Gate (Enable the accepted unit)** · `gate:publictools:node-mail-enable`

Enable only when every reading in (`tab:publictools:node-mail-deployment-evidence`) and every case in (`req:publictools:node-mail-acceptance-evidence`) passes for that candidate and deployment, with no unresolved boundary failure; otherwise report ``not yet`` with the failed operation and remedy. A successful start, green library tests or an old access probe is insufficient.

### Build slices · `sec:publictools:node-mail-build-slices`

The first builder can start from the schema, naming, custody and transition contracts above without choosing limits, generations or a journal. New module names below identify proposed owning surfaces within the existing mail library, not additional services. Test names describe focused cases to add, not tests claimed to exist. Host behavior remains unchanged until its separate contract and cutover are authorized.

|Commit|Files and owning boundary|Focused evidence and use of the existing library|
|------|-------------------------|------------------------------------------------|
|Define node registration and mailbox custody|Node parser/resolver and provisioner under ``packages/loop-home/src/mail/``, adjacent tests and ``mod.rs``; reuse ``names.rs``, ``io.rs`` and ACL operations where appropriate.|``node_registration_validates_complete_policy``; ``node_names_preserve_literal_accounts``; ``node_provisioning_seals_only_root``; ``node_registration_refuses_reused_root``. Cover missing/unknown fields, duplicate identities, directed pairs, reserved prefixes, complete-name limits, numeric mismatch, initial modes and ACLs, narrow continuing account-folder checks, sealed roots, changed uid and manual same-holder reopening. Change the provisioner’s uid-0 assumption, root ownership and withdrawn-row dependency; the landed provisioner is not this design unchanged. Use ``AddressDomain`` beside membership resolution; do not alter host registration or publication.|
|Implement exclusive sending|One sending owner in the mail library and its tests; extend reusable checked filesystem operations, not the host's journal sequence.|``sending_waits_for_open_source``; ``sending_rechecks_lease_after_copy``; ``sending_delivers_before_sent``; ``sending_orders_syncs``. Cover descriptor capture before takeover, each capture sync, original-name movement, maximum-length names in distinct attempt directories, missing read/write grants, source substitution, racing opens, empty/binary/boundary bytes, reservation and no-replace collisions; M12 precedes implementation. Pinned endpoint access remains useful; the old eleven-method journal adapter need not constrain the new sequence.|
|Recover interrupted sends|Restart and rollback in that same sending owner; node reason projection beside ``refusal.rs``.|``sending_restart_interprets_each_folder_state``; ``sending_rollback_precedes_source_return``; ``sending_restart_handles_reused_submission_name``. Cover interruption at every transition and sync boundary in (`tab:publictools:node-mail-private-recovery-states`), including capture before ownership, actor ACL removal and rename before takeover, the taking-to-ready rename and sync, the masked original ACL, two retained same-name attempts, rollback ownership return, cleanup reappearance, empty source versus marker, recipient moves and withdrawn parties. Use (`alg:publictools:node-mail-recover-private-work`); remove completed-letter sweeps. Duplicates are allowed; false sent is not. No node ``Journal`` is instantiated.|
|Connect service observation and configuration transitions|Node service integration as library code using the existing notification and retry owners; replace paused reload with serial fatal-on-error transitions and one dedicated directory watcher.|``node_configuration_error_stops_service``; ``node_configuration_finishes_running_binding``; ``node_configuration_identical_bytes_skip_transition``; ``node_configuration_precedes_next_send``; ``node_retry_tracks_only_known_work``. Cover held-open withdrawal, completion of pending givings, close hints, bounded retries and separate configuration overflow. Remove the landed reload’s full recovery pass and the sixty-second full-pass fallback for an unavailable mailbox watch; follow (`rule:publictools:node-mail-mailbox-watch-failure`). Keep host entry and its journal timers separate.|
|Enable the measured unit|The node entry through ``command.rs`` and ``packages/superloop/src/bin/superloop-mail.rs``, service provisioning and system-unit installation in the package's existing installation surfaces; package documentation, Meson inventory and installation ledger for new installed files. When the unit is accepted, state its lasting contract in ``docs/spec/``, including the registration file, service-owned custody, fatal configuration errors and startup readiness.|``node_unit_preserves_two_account_boundary`` and deployment evidence for numeric identity, labels, capabilities, repeated provisioning, sealed access, forced lease breaks, full storage and persistence. This commit lands only after that acceptance. Controlled runs of the candidate unit, built from this unlanded commit, on disposable acceptance storage are allowed beforehand; production activation and automatic enabling are not.|

Retained structure and access can be reprovisioned from registration; letters and the history represented by sealed roots cannot. Existing hand-carried history stays separate. The record chooses a program shape and build order, not permission to erase correspondence, change host mail or enable an unverified service. Deployment waits for the measured unit's acceptance in the last build slice.
