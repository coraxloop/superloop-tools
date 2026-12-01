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
|Refuse additional hard links|Makes takeover concern one submitted file; accepting aliases would require more coordination.|
|Check the service identity through both resolvers|Catches a name resolving to different numbers; trusting the name alone was possible.|
|Listed pairs are directed|Makes each permitted direction explicit; unordered pairs were possible.|
|Whole-file validation and unchanged configuration after invalid reload|Avoids partial edits becoming policy; suspension on every malformed edit was possible.|
|Retained roots remember withdrawn names|Avoids a lifetime ledger; retained registration rows were possible.|
|In-memory refusal state, cleared at startup and reload|Avoids repeated unchanged attempts without a persistent record; timestamp comparison alone was possible but unreliable.|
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
|``service.rs``, ``notify.rs``, ``retry.rs``, ``refusal.rs``|Reuse observation and bounded affected-work primitives; node reload, return and restart follow this record rather than host journal timers.|
|``entry_anchors.rs``, ``worker_anchors.rs``, ``birth.rs``, ``worker_provision.rs``|Host namespace and worker-lifetime machinery is not a node account allocator; retain the principle of checked descriptors without manufacturing host rows.|
|``steering.rs``, ``reply_entry.rs``|Host authority only; node receipt grants no authority and exposes no verifier.|
|``migration.rs`` and related modules|Do not import host mail history or run host conversion against node mailboxes.|

## Placement, folders and custody · `sec:publictools:node-mail-placement`

**Choice:** mailbox roots stand at ``/var/spool/superloop-node-mail/accounts/ACCOUNT``. A separate spool keeps homes private and isolates mail storage; placing mail inside homes was possible. Use one persistent ``mail_spool_t`` mapping for this separate tree, supported by the scoped readings below. It costs a local mapping to maintain; using a traditional mail subtree would first require checking its other owners and cleanup uses. There is no private letter-staging tree or delivery-record store.

The mailbox root belongs to the administrator. The service owns ``outbox``, ``inbox`` and ``sent``. The account owns ``draft`` and ``read``. No group is shared between accounts.

**Choice:** the administrator owns the spool and ``accounts`` directories at mode ``0711``. Someone who knows an account name can read the account's uid and whether its root is sealed from that root's access list; the account database and a refusal also expose those facts. Per-account traversal entries on both ancestors would conceal guesses but add grants to keep synchronized with registration.

The table gives the intended discretionary permissions. The mandatory policy and unit restrictions must also permit the service’s operations.

|Object|Owner and permissions|
|------|---------------------|
|Active mailbox root|Administrator-owned; owner ``rwx``, named service and account entries ``--x``, group and others ``---``.|
|``draft``, ``read``|Account-owned, mode ``0700``, no service ACL.|
|``outbox``, ``inbox``, ``sent``|Service-owned; owner ``rwx``, account ACL ``rwx``, group and others ``---``, sticky bit set. The ACL mask is ``rwx``.|
|New submission|Account-owned; owner ``rw-``, service ACL ``r--``, no other access.|
|Taken source|Service-owned, mode ``0600``; the submission ACL is masked until the second name check, then removed and synced.|
|Marker|Service-owned, mode ``0600``, no actor access.|
|Unfinished receiving file|Service-owned, mode ``0600``, no actor access.|
|Given inbox or sent letter|Recipient- or sender-owned respectively, mode ``0600``, no service-created grant to another account.|
|Reason file|Service-owned, owner ``rw-``, sender ACL ``r--``, no other access.|

The outbox has a default ACL giving new ordinary files service read access. A moved file keeps its own permissions, so the writer must preserve that read grant when preparing it. An unreadable submission is returned with an explanation.

The sticky exchange directories prevent an account from removing or replacing service-owned work. ACL masks affect the mode displayed by tools; the displayed group bits are not a grant to a shared group.

``CAP_CHOWN`` lets the service take ownership of a reachable file and give it to another uid; after taking it, the service can read or change it as owner. The unit limits writable paths to the mail storage and hides private homes; the implementation opens submissions through checked directory descriptors and requires their existing read grant before takeover. Mode ``0700`` alone does not protect a reachable ``draft`` or ``read`` directory from a service holding ``CAP_CHOWN``; making those directories inaccessible to the service requires an additional unit or mount restriction.

The service remains trusted. ``CAP_LEASE`` permits obtaining a lease on a file it does not own. It does not replace ordinary access checks.

## Sending, return and restart · `sec:publictools:node-mail-sending`

This design reads “any sending error” as an error **before delivery**. After delivery, an error cannot truthfully return the attempt as unsent.

The service first checks the address, policy, filename, file kind, owner, size and opened endpoint identities. A letter waits while ``sent/sending-NAME`` stands for its name. It refuses symlinks and additional hard links. It uses descriptors for the objects it checked and confirms that the source name still identifies the opened file.

Every sync below must succeed before the following transition is allowed. These syncs establish the required persistence order on storage that supports durable file and directory synchronization. Tests check that the implementation and storage honor it.

|Step|Action and persistence order|Failure|
|----|----------------------------|-------|
|1|Open the source and obtain an exclusive lease.|A held-open file, one whose size changed since it was checked, or a name whose ``sent/sending-NAME`` still stands waits. Other admission errors leave it unsent.|
|2|Take ownership, check the source name and size, set mode ``0600`` to mask the submission's access list, check the lease, then sync **the source file and outbox directory**.|Restore the source after safe cleanup. The directory sync preserves the source name before any marker can survive in ``sent``; otherwise power loss could leave the taken source back in ``draft`` and the marker mistaken for a moved empty letter.|
|3|Exclusively create service-owned empty ``outbox/sending-NAME``, then confirm the source name again: a rename the sender began before takeover has finished once this creation holds the outbox. Remove the source's access list and sync **the source file** before it can move to ``sent``.|Never overwrite an existing entry. Resolve existing work or return this submission.|
|4|Exclusively create the service-owned recipient file ``receiving-SENDER.SLUG.letter``, reserve its full size, then sync **the inbox directory**.|Remove the attempt’s work and return the source.|
|5|Move the marker to ``sent/sending-NAME`` without replacement; sync **sent, then outbox**.|Roll back before delivery.|
|6|Copy the exact source bytes. Sync **the receiving file** after the last byte. Read the lease again while still holding it.|If the lease is no longer exclusive, roll back.|
|7|Give the receiving file to the recipient. Sync **that same file**. Try to rename it to its final name without replacement, then sync **the inbox directory** before step 8.|Giving is delivery. Afterwards, finish the sender’s side. If the recipient has already moved the file, sync the inbox directory and continue. If the bounded name search is exhausted, leave the recipient-owned file under its ``receiving-`` name, continue sender completion and report the inbox naming as pending.|
|8|Move the source over its own sent marker. Sync **sent, then outbox**.|Leave completion pending; do not report the letter unsent.|
|9|Rename the sent letter to its final name without replacement. Sync **sent**.|Leave completion pending. A collision uses the next millisecond.|
|10|Give the sent letter to the sender and sync **that file**. Release the lease and close the descriptor.|Leave ownership completion pending if it fails.|

The directory syncs in steps 5, 8 and 9 preserve progress for restart; delivery has its own persistence boundary before step 8, so these syncs are not what establishes sent following delivery. Step 10 changes no directory entry, so it needs a file sync, not another directory sync.

The lease is held through copying and checked after copying, before giving. It remains held through sender-side completion. After delivery the service reads no more of the source, so a broken lease leaves nothing to protect and completion goes on. Lease-break handling before delivery must prevent further unchecked use of the source.

Rollback removes the marker and syncs **its directory**. It removes the unfinished receiving file and syncs **the inbox directory**. Only then does it return source ownership and sync **the source file**. A cleanup failure before ownership is given back leaves the source protected and reports the obstruction. If the source sync fails after ownership is given back, the letter stays returned with that failure reported; it is not taken from the sender again.

A recipient-owned file already occupying the receiving name is moved to a fresh final name without replacement. Then the service attempts delivery of the source. It does not infer that the source was delivered from that other file’s ownership. If moving the obstruction fails before delivery, this attempt returns the letter. After interrupted work, an earlier attempt may already have delivered it, and the best-effort reason then says so.

**Startup after interruption**

Startup reconciles service-owned work before admitting new submissions. Empty letters are distinguished from empty markers by the surviving source, not by size.

|State|Action|
|-----|------|
|Account-owned source, no service work|Admit it when closed and permitted.|
|Account-owned source, no marker, with a service-owned unfinished receiving file|Check and remove the unfinished file, sync its inbox removal, then admit the surviving source again.|
|Service-owned source, no marker|Remove any matching unfinished receiving work, sync its removal, return the source to account custody, then admit it again.|
|Service-owned source and marker in outbox|A service-owned marker not yet fully prepared is still work of the service. Remove unfinished receiving work and marker, sync their directories, return the source to account custody, then admit it again.|
|Service-owned source and marker in sent|Remove matching service-owned receiving work, return the source to account custody, then admit it again; a duplicate is possible.|
|Recipient-owned receiving file encountered during retry|Give it a final name without replacement, then attempt the source’s delivery.|
|Recipient-owned receiving file with nothing pending|Give it a final name without replacement and sync inbox. This is naming cleanup, not proof of a service delivery.|
|Service-owned ``sent/sending-NAME``, with no service-owned source of that name|Without an access ACL, it is the source already moved over the marker; finish naming and ownership. With the submission's service-read grant, whether or not mode ``0600`` has already masked it, the sender moved the letter before takeover completed; move it back to its outbox name without replacement, return it to account custody, without treating it as sent, then admit it again. An access ACL of any other shape is neither and falls to the last row. A new account-owned ``NAME`` waits.|
|Service-owned final sent letter|Finish giving it to the sender.|
|Account-owned final sent letter|No completion work remains.|
|Service-owned inbox file with its identifiable service-owned source|Remove the unfinished file and retry that source.|
|Service-owned inbox file without its source|Leave it inaccessible and log its location.|
|Conflicting markers, foreign owners or an unrecognised combination|Leave it for administrator reconciliation; do not guess.|

A withdrawn sender’s remaining files stay inside its sealed mailbox. Startup does not send them. A withdrawn recipient causes surviving submissions from active senders to be returned; matching service-owned unfinished work is cleaned up before source ownership returns. Recipient-owned mail in the withdrawn mailbox remains there.

If a stopped attempt and sender withdrawal coincide, a service-owned source in the sealed mailbox stays service-owned for administrator reconciliation. Startup removes and syncs only its matching unfinished receiving file in an active recipient's inbox. It does not infer the former sender's number from the sealed root or give that source to a new holder.

An administrator resolving an orphan withdraws the affected account through ``superloop-mail node apply FILE`` and confirms that the active registration omits it before inspecting the named files and retaining uncertain bytes. It does not turn an unexplained marker into a sent letter or grant a sealed mailbox to a new holder.

## Registration and recipient policy · `sec:publictools:node-mail-registration`

**Choice:** the file is ``/etc/superloop-node-mail.toml``, written by the administrator. It has no version field in this form. Only ``recipients``, ``accounts`` and, for listed policy, ``pairs`` are allowed.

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

Errors identify the file, location, offending value and remedy. For example: ``accounts[1].uid: "analysis-team" resolves to 24002, not 24001. Correct the uid before applying this file.``

The file is read at startup and ``systemctl reload``. An invalid replacement changes no registration or filesystem state. Reload fails with its diagnostic, and the old configuration continues. An already running attempt finishes with its original bindings. A file merely held open has not started and does not delay withdrawal.

## Provisioning, withdrawal and retained history · `sec:publictools:node-mail-lifecycle`

The administrator provisions, not the sending service. Resolve the service name through the user database and a manager-started identity probe before granting access; compare uid and primary gid, provision numeric ACLs and read back their effective masks. A mismatch diagnostic names the service name, both values and their resolvers. Validation and inspection of the whole candidate precede filesystem changes. A sealed root, changed uid or invalid row refuses the whole candidate.

**Procedure (Change node-mail registration)** · `alg:publictools:node-mail-registration-change`

1. For a change, the administrator prepares new mailboxes, puts the complete registration file in place, then asks for reload.
2. The service lets an attempt in flight finish with its original parties, validates the whole file, and reads active and retained mailbox roots without changing them (`rule:publictools:node-mail-identity-reuse`), (`rule:publictools:node-mail-registration-failures`).
3. The service then swaps a prepared snapshot and reconciles (`rule:publictools:node-mail-reload-pause`), (`rule:publictools:node-mail-paused-reload-report`).
4. Only after the new snapshot is active does the administrator seal removed roots.

**Rule (Identity reuse requires sealing)** · `rule:publictools:node-mail-identity-reuse`

A candidate identity still granted by another name's unsealed root pauses admission and names both roots; that identity can be allocated elsewhere only after the earlier root is sealed.

**Rule (Registration failures)** · `rule:publictools:node-mail-registration-failures`

An invalid file leaves the current snapshot unchanged with a diagnostic. An unreadable file, an unprepared root or a retained root whose grant cannot be read pauses admission with the failed place named, at reload and at startup alike. A filesystem failure is not reported as an unchanged successful reload.

**Rule (Work during a reload pause)** · `rule:publictools:node-mail-reload-pause`

A pass under a reload pause reconciles existing work but admits and retries no submission; only a reload whose activation and reconciliation succeed clears the pause.

**Rule (Report a pause after activation)** · `rule:publictools:node-mail-paused-reload-report`

If reconciliation fails after activation, the service reports the pause together with the active snapshot and, when they can be read, the roots awaiting sealing (`req:publictools:node-mail-retained-root-reading`).

**Requirement (Read retained roots once)** · `req:publictools:node-mail-retained-root-reading`

One read of checked roots supplies the names of roots awaiting sealing on reload, on a later request and after restart.

### Mailbox roots and retained history · `sec:publictools:node-mail-retained-roots`

**Choice:** A new mailbox root is made complete under an administrator-only preparation parent beside ``accounts`` on the same filesystem, read back and published by rename without replacement; an unfinished preparation holds nobody’s letter and is removed and begun again, while anything other than an identified unfinished preparation refuses the change. Preparing in place was possible, but a half-made root has no account grant yet and could not be told from a sealed one.

The root is administrator-owned both when active and when sealed. **The seal is the absence of the account’s traversal grant on that root.** The service’s necessary traversal grant may remain. Nothing inside the root is changed by sealing.

The withdrawn account’s untaken submissions remain inside, unsent. Its delivered letters and read history remain too. Their locator is the retained mailbox directory name.

A row over a sealed root refuses the complete file: ``Mailbox build-team contains retained mail for its previous holder. Choose another name, or ask the administrator to reopen it for that same holder.``

To reopen, the administrator establishes that this is the same holder, verifies the account mapping and restores that root’s traversal grant while the account remains absent from the active registration and the administrative lock excludes a concurrent change. It then reapplies the complete configuration. Reopening is not an automatic consequence of adding a row.

A changed uid for an active directory also refuses the complete file. It needs withdrawal and administrator reconciliation, not an ownership update in place.

Registration can rebuild structure and access, not letters or the history embodied in retained roots. A restore must preserve those roots and their seals rather than reconstructing history from current rows. This directory is the memory. Retaining even an empty sealed root prevents unnoticed reuse through ordinary provisioning. Deleting it, or recreating the same name and uid without withdrawal, defeats that memory. Open descriptors, surviving processes and aliases outside the root remain the administrator’s responsibility when reusing a uid.

Hand-carried correspondence remains separate history. Cutover stops manual carriage for new submissions after the service is ready; it neither resubmits old letters nor deletes old copies. Automated history conversion is not part of first delivery.

### Administrative operations · `sec:publictools:node-mail-administration`

**Decision (Administrative interface)** · `dec:publictools:node-mail-admin-interface`

These commands expose the registration-change outcomes without deciding them again (`rule:publictools:node-mail-registration-failures`), (`rule:publictools:node-mail-paused-reload-report`). One ``node`` family in ``superloop-mail`` serves the administrator. The account holder continues to use files, not a command client. A complete candidate file is the input to both registration and withdrawal; separate commands that edit individual rows were the alternative.

**Table (Administrative operations)** · `tab:publictools:node-mail-admin-operations`

|Administrator's act|Command and result|
|-------------------|------------------|
|Register or withdraw an account|Edit a complete candidate, then ``superloop-mail node apply FILE``. Validate and resolve the whole candidate, inspect custody, prepare missing roots, publish those exact candidate bytes atomically at ``/etc/superloop-node-mail.toml`` with its required custody, then request reload. Report preparation, file installation and activation separately.|
|Reload an installed file|``systemctl reload superloop-node-mail`` reloads the installed file through the administrative ``superloop-mail node reload`` helper; its job fails unless the helper confirms ``Active``, but the manager command’s success alone does not confirm the reload when a restart overtakes it. The direct helper confirms only the expected counter with outcome ``Active`` in the same service invocation; it prints its outcome, while ``journalctl -u superloop-node-mail`` supplies diagnostics and ``node status`` shows the current invocation’s last published state. A new invocation’s startup state does not establish the old reload’s outcome.|
|Ask what is happening|``superloop-mail node status`` reports the current invocation's last published admission state and reload outcome, whether installed and active registration agree, and a fresh reading of roots awaiting sealing when they agree. ``systemctl status superloop-node-mail`` reports process state; ``journalctl -u superloop-node-mail`` supplies diagnostics.|
|Seal a withdrawn mailbox|``superloop-mail node seal ACCOUNT`` checks the active registration and retained root under the administrative lock, then removes only that root's account traversal grant. It does not stop unrelated mail.|
|Reopen for the same holder|After establishing the holder, use ``superloop-mail node reopen ACCOUNT --registration FILE`` with the complete candidate. Verify the mapping and retained custody, reopen only the named root, then apply the candidate through ``apply``'s already-locked operation. The command cannot establish that two uses of a name are the same person.|
|Enable an accepted installation|After the acceptance below, ``systemctl enable --now superloop-node-mail``. Installation alone leaves the unit disabled.|

**Rule (Apply outcomes)** · `rule:publictools:node-mail-apply-outcomes`

``apply`` uses the existing parser, resolver and provisioner; it adds no second registration language. Invalid input changes nothing. A later preparation failure can leave completed new roots, which are reported rather than deleted; installation and activation have not thereby succeeded. For a stopped unit, report ``Installed, service stopped`` without starting it. For a running unit, return success only for confirmed active reload; unchanged or paused outcomes fail with the library's diagnostic, active revision when known and the next repair. A failed reload does not silently restore the installed file: show whether it differs from the active snapshot. Loss of confirmation is reported as unknown, not as unchanged or successful activation.

The helper uses the library's reload outcomes without reclassifying them (`def:publictools:node-mail-reload-outcomes`). A reload pause still permits reconciliation of existing work, not new admission or submission retries; only successful activation and reconciliation clear it (`rule:publictools:node-mail-reload-pause`).

**Rule (Administrative serialization)** · `rule:publictools:node-mail-admin-lock`

One administrator-owned exclusive lock serializes ``apply``, reload, ``seal`` and ``reopen`` (`rule:publictools:node-mail-admin-lock-wait`). Its file survives service restarts and is not removed with the unit's runtime directory (`alg:publictools:node-mail-prepare-admin-lock`). ``apply`` calls the reload helper's already-locked operation, not a second command that waits for the same lock. ``ExecReload`` acquires that lock through the helper; raw signals and edits outside this publication path are not an alternative administrative interface. Startup takes the same lock while selecting its initial file. The sending process does not acquire it during a reload for which the helper is waiting. The provisioner's existing spool lock is taken only while this lock is held, never before it.

**Rule (Administrative lock custody)** · `rule:publictools:node-mail-admin-lock-custody`

The administrative lock (`rule:publictools:node-mail-admin-lock`) is a regular, single-link file owned by the administrator; only the administrator and the dedicated service identity may open it, and only the administrator may write it. Read access is enough to take the lock, so granting it to another account would let that account stop registration changes and service startup. Its parent directory and pathname are controlled by the administrator and cannot be replaced by an account or the service. Open through the checked parent without following a symlink, validate the file’s type, owner, group, permissions and link count against (`dec:publictools:node-mail-admin-lock-storage`), then acquire the lock and check that its name still identifies the locked device and inode. If the name changed, release and reopen within the original acquisition deadline; unsafe custody refuses the operation (`rule:publictools:node-mail-admin-lock-wait`).

**Decision (Administrative lock storage)** · `dec:publictools:node-mail-admin-lock-storage`

Use ``/run/lock/superloop-node-mail.lock`` with mode ``0640``, owned by root and the service’s dedicated group, with no additional ACL grants or other account members in that group. A private administrator-owned directory with a service traversal grant was another possible form.

**Procedure (Prepare the administrative lock)** · `alg:publictools:node-mail-prepare-admin-lock`

1. Before the sending process starts, the unit runs ``superloop-mail node init-lock`` with administrator authority through ``ExecStartPre``’s ``+`` prefix; administrator commands use the same preparation operation before attempting to acquire the lock.
2. Check the parent’s custody and create a missing file exclusively, with the custody required by (`rule:publictools:node-mail-admin-lock-custody`) complete before its name appears.
3. If the file exists, validate it without replacing it, truncating it or clearing its outstanding-request marker; refuse unsafe custody rather than repairing it while another process may hold the file.
4. A preparation failure prevents the protected operation and names the failed check and path.

To resolve a custody refusal, the administrator stops the unit, ensures no administrator command is running, and repairs or removes the unsafe file. The next preparation validates the repaired file or creates the missing file afresh. The next service start has a new invocation, so an outstanding marker from the stopped invocation cannot acknowledge its requests.

This preparation recreates a missing lock after boot without a separate administrator action and preserves the same lock through service restarts. Using this one preparation operation avoids a second creation path through a tmpfiles rule.

**Rule (Bounded administrative lock acquisition)** · `rule:publictools:node-mail-admin-lock-wait`

Service startup and every administrator command use a finite monotonic deadline for acquiring the administrative lock; interrupted waits and reopening a replaced pathname do not restart that deadline (`rule:publictools:node-mail-startup-deadline-relation`). Expiry returns a nonzero result without performing the protected operation and reports the waiting operation, lock path and elapsed limit. A timeout neither takes the lock nor erases an outstanding-request marker. The diagnostic tells the administrator to inspect the running operation and outstanding-request state, not to delete the lock or its marker while either may still be in use; startup reports the same failure in the unit log.

**Rule (Bounded administrative lock hold)** · `rule:publictools:node-mail-admin-lock-hold`

Every administrator command bounds the interval for which it holds the administrative lock, including provisioning and any nested already-locked operation. On expiry it stops further work, releases the lock and returns a nonzero result naming the operation, elapsed limit, completed changes and any outcome it could not establish. Completed prepared roots are reported rather than deleted, and an installed registration is not silently restored (`rule:publictools:node-mail-apply-outcomes`). A timed-out seal or reopen reports the root’s last established custody and whether the custody change completed; it does not claim rollback or undo a completed change. An outstanding reload marker remains until the existing confirmation or new-invocation procedure resolves it (`rule:publictools:node-mail-outstanding-reload`).

**Rule (Startup deadline and restart allowance)** · `rule:publictools:node-mail-startup-deadline-relation`

The startup acquisition deadline exceeds the longest bounded interval for which an administrator command can hold the lock (`rule:publictools:node-mail-admin-lock-hold`). The startup failure bound, including preparation and reporting, together with the restart delay must be short enough that persistent lock contention exhausts the start allowance within its window (`dec:publictools:node-mail-restart-policy`). The unit’s numeric bounds and acceptance readings establish both relations; the manager’s start timeout is not a substitute for the startup acquisition deadline.

**Rule (Confirmed custody changes)** · `rule:publictools:node-mail-custody-confirmation`

Sealing and reopening require no outstanding reload, a current invocation's published active snapshot, and exact agreement between its registration bytes and the installed file, all checked under that lock (`rule:publictools:node-mail-admin-lock`). The account must be absent from that snapshot. A paused service whose candidate became active can satisfy this check; a desired file that never became active cannot. A restart cannot select another registration while the lock is held, and the same installed file still excludes the account afterwards. The provisioner must inspect and seal a retained root without requiring the withdrawn row in the active resolver or guessing its former holder from the current account database. Missing confirmation, unreadable custody or changed identity refuses the operation. For uid reuse under a new name, first apply withdrawal, seal the earlier root, then apply the new account (`alg:publictools:node-mail-registration-change`). No stop is needed for ordinary sealing; unexplained work keeps the existing reconciliation procedure.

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

After interrupted work, the best-effort reason written during recovery says that an earlier attempt may have delivered. A later refusal repeats that line only while the letter is unchanged since its return and the service has not restarted. After giving, errors are reported as completion pending, not as unsent.

**Choice:** writing the reason is best effort; failure is logged. This matches the reason beside a refused submission in (`[ORCHESTRATION-inv:nodemail:opaque-delivery]`). Requiring successful reason placement was the alternative.

The service remembers refused source identity and change observations in memory. It reconsiders changed submissions and affected configuration, and tries everything again at startup and reload. It uses bounded retries for failures whose repair may produce no useful notification. No delivery record is kept.

Comparing the source’s change time with the reason’s time is not sufficient. The clock can move, timestamps can compare equal, and takeover itself changes the source. The reason is an explanation, not a reliable retry record.

A held-open letter waits without an account-facing error. A writer's close, a move or any other change of the letter wakes another lease attempt. After an attempt waits, its read-close hints are ignored until its retry is due, so the service's own read-close cannot make it spin. A bounded retry of known waiting files covers those closes and missing hints. The lease decides whether all conflicting opens have gone.

## Service and access prerequisites · `sec:publictools:node-mail-service`

One systemd service runs under its dedicated account. Notifications identify changed folders. Startup, accepted registration changes and notification overflow inspect all relevant folders. Ordinary work follows changed and waiting letters.

**Choice:** use a persistent no-login service identity and system unit named ``superloop-node-mail``. A dynamic uid would invalidate durable numeric grants. The unit uses its own group and no supplementary account groups, ``CAP_CHOWN`` and ``CAP_LEASE``, ``NoNewPrivileges=yes``, ``UMask=0077``, ``ProtectSystem=strict``, ``ProtectHome=yes``, ``PrivateTmp=yes`` and ``PrivateDevices=yes``. Writable paths are limited to the mail tree and the unit's private runtime directory for state publication. The capability scope remains that stated under custody; no DAC-only claim hides drafts or read history from a capable trusted service.

Use the manager's normal executable transition, with no required new process domain or ``SELinuxContext`` override. The access measurements support their tested operations, not an unmeasured final unit. A failed prerequisite prevents enabling and names the operation and object class without printing payload bytes. Additional syscall restrictions need measurements of the actual operations rather than a speculative filter list.

There is no delivery journal, capacity allocation, lifetime ledger, evidence attribute or verification socket. There is no promise of exactly-once delivery, a deadline, a fair share or survival of storage failure.

**Decision (Unit service type)** · `dec:publictools:node-mail-unit-type`

Use ``Type=simple``; the process’s existence completes the manager’s start job, not registration validation or reconciliation. A readiness-notifying type was possible; administrative readiness is instead read from the current invocation’s published state.

**Decision (Unit restart policy)** · `dec:publictools:node-mail-restart-policy`

Restart after failure with a five-second delay, using ``Restart=on-failure`` and ``RestartSec=5s``, so one failure does not leave accounts without mail; use ``StartLimitIntervalSec=10min`` and ``StartLimitBurst=5`` so repeated failures that exhaust the window’s start allowance leave the unit failed and visible rather than restarting indefinitely (`rule:publictools:node-mail-startup-deadline-relation`). An administrator’s stop stays stopped, an admission pause is not a process failure, and the administrator’s commands never restart the unit to escape a refusal; the one restart the design names for an outstanding request is the administrator’s own.

A reload that reaches the manager’s timeout can also trigger a restart under this policy; the reload remains unconfirmed, and the administrator reads the unit log and current invocation’s status rather than treating startup as its acknowledgement.

**Decision (Reload acknowledgement without a listener)** · `dec:publictools:node-mail-reload-channel`

Use the manager's signal route and one atomically replaced state file in the unit's private runtime directory, not a listening control endpoint.

**Definition (Runtime observation)** · `def:publictools:node-mail-runtime-observation`

The runtime observation contains the manager's invocation identity, active revision, exact active registration bytes, admission state and pause reason, and the completed-reload counter with its last outcome and diagnostic. The active bytes are those accepted by the resolver, not a later reading of the installed file; a process-local revision number alone cannot identify them. This is transient administrative observation, not another registration authority or retained mail record.

**Rule (Publish runtime observation)** · `rule:publictools:node-mail-state-publication`

The service writes the runtime observation; outside that writer only the administrator can read it. Startup reads registration, never this observation. Publish after startup, every completed reload and any later admission-state change; the reload counter advances only for a completed reload. Report publication failure in the unit log; it supplies no acknowledgement.

**Procedure (Await initial runtime publication)** · `alg:publictools:node-mail-await-startup`

Before acquiring the administrative lock, a command that finds a live invocation without its first runtime publication waits within a separate finite monotonic bound, holding no lock. Queries and repeated polls consume that bound rather than extending it; expiry returns a nonzero result without changing registration or custody and directs the administrator to ``node status`` after startup publishes. Under the lock, the command performs the existing invocation, registration, state and outstanding-request checks; it never waits there for first publication. ``apply`` makes these checks first under the lock, before preparing roots or installing its file, so an unpublished invocation found there stops it with nothing changed. If these checks find the live invocation still unpublished, the command sends no signal and ends with a nonzero result, reporting activation not established. The diagnostic directs the administrator to ``node status`` to read whether installed and active registration agree once the service has published. The administrator repeats ``apply`` once ``node status`` shows the current invocation’s publication.

**Procedure (Request and await reload)** · `alg:publictools:node-mail-reload-handshake`

The administrative helper runs with root authority; the sending process keeps its dedicated identity. The unit invokes ``ExecReload`` with the ``+`` prefix so the helper has administrator authority despite the sending process’s dedicated identity. The helper treats both manager states ``active`` and ``reloading`` as live when the main process and invocation pass its identity checks; an invocation awaiting its first publication follows (`alg:publictools:node-mail-await-startup`), and a published observation must match that invocation. The helper checks the live manager invocation and published state, records the expected next counter under the lock, signals that main process and waits for the completed outcome from that same invocation (`rule:publictools:node-mail-admin-lock`), (`rule:publictools:node-mail-outstanding-reload`).

**Rule (Outstanding reload)** · `rule:publictools:node-mail-outstanding-reload`

Signals cannot coalesce two commands because only one reload is outstanding. The lock file retains only the outstanding invocation and counter so a helper timeout or death does not let the next command mistake a late reply for its own. Until that outcome is observed, another registration or custody change is refused; a confirmed new service invocation instead requires its fresh startup state before proceeding. The refusal names the outstanding request and both ways out: wait for its outcome, or restart the unit so that a new invocation publishes its startup state. No counter wraps within an invocation.

**Rule (Reload confirmation)** · `rule:publictools:node-mail-reload-confirmation`

The helper bounds the initial-publication wait, lock acquisition and all subsequent confirmation work separately; manager queries and repeated polls consume those bounds rather than extending them. Configure ``TimeoutStartSec`` above the sum of those bounds, with time remaining for the helper to report its outcome, and verify that reload timeout behaviour under the system manager during acceptance. The direct helper obeys the same bounds without relying on the manager to terminate it. When the helper observes a vanished process, changed invocation, malformed state, unexpected counter or timeout, it reports unconfirmed outcome with a nonzero exit; it never triggers an automatic replay or sealing. Missing state for an invocation whose publication this command has already observed, or for which the lock’s outstanding marker records a request, reports unconfirmed without that wait; otherwise an unpublished invocation follows (`alg:publictools:node-mail-await-startup`). If the helper is terminated before confirmation, the reload remains unconfirmed regardless of the manager command’s exit status. A state file left by a crashed process is not live evidence.

**Definition (Reload outcomes)** · `def:publictools:node-mail-reload-outcomes`

``Unchanged`` reports rejection and preserves the prior admission state, including an existing pause. ``Active`` reports the activated revision. ``Paused`` reports whether activation occurred before reconciliation failed; unreadable registration and failed preparation are not labelled successful unchanged reloads.

**Rule (Status and retained-root reading)** · `rule:publictools:node-mail-status-reading`

Status labels its state as the last published observation, not a promise that a running process is admitting mail. If installed and active bytes differ, it gives no sealing advice based on the installed rows. Otherwise the administrator's read-only retained-root inspection supplies the awaiting-seal list independently of unrelated active-root damage; an unreadable root is an error, not an empty result. No service request or cached list is needed for that reading (`req:publictools:node-mail-retained-root-reading`).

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

## Build slices and evidence still needed · `sec:publictools:node-mail-tests-and-decisions`

**Requirement (Acceptance evidence)** · `req:publictools:node-mail-acceptance-evidence`

Before enabling, test the actual unit with confined accounts, the full mode/ACL layout, root-only sealing and uid reuse, close notifications, a competing opener and forced lease breaks, final-name collisions and reachable full-storage failures. Read the library's stop fixtures at the candidate commit for every transition and named sync, and record their coverage, counts and results alongside the actual unit's arbitrary-time kills and abrupt storage-loss results. The final executable has no stop points or separate test variant. Power-loss tests check the synchronization protocol; they do not substitute for its orders. No host namespace observation establishes node deployment access. No general load benchmark, new checker or second parser is needed for these boundaries (`[ORCHESTRATION-prin:environment:testing-serves-the-product]`).

The focused unit case also exercises all three reload outcomes, a pause after activation, repair and successful reload, two close reload requests, helper death or timeout, service restart with stale state, installed/active disagreement, live sealing and reopening, held-open withdrawal, final-name collisions, close notifications and overflow. Check that unrelated active-root damage does not conceal retained roots awaiting sealing. The command uses the existing library outcomes; these cases test the real manager and command connection.

Under the system manager, read the helper’s authority and the unit’s ``active`` and ``reloading`` states, verify the lock and confirmation deadlines against ``TimeoutStartSec``, and overtake a reload with a restart. Record the manager command’s exit separately from the helper’s confirmation and the new invocation’s startup state; none may be substituted for another. With the complete unit restrictions, including ``ProtectSystem=strict``, read the pre-start initializer’s authority and demonstrate that ``ExecStartPre`` with the ``+`` prefix can create the missing lock in its directory; this access is acceptance evidence still to obtain, not a consequence established by the supplied probes.

Measure whether failed pre-start preparation triggers the configured restart policy. Read the longest bounded administrative lock hold and the startup failure bound, then hold the lock continuously and verify that startup failures exhaust the configured start allowance rather than restarting indefinitely.

Exercise ``apply`` immediately after process start and verify that waiting for initial publication holds no lock and remains bounded; an unpublished invocation found by the checks under the lock must stop ``apply`` before root preparation or file installation, send no signal and report that nothing changed. Exercise administrative hold expiry during root preparation, sealing and reopening, and verify that reports distinguish completed changes from unknown outcomes without deleting prepared roots or clearing an outstanding reload marker.

Under the configured restart policy, obtain refused reloads with both ``Unchanged`` and ``Paused`` outcomes and verify that the helper’s nonzero exit leaves the same service invocation running. Separately force a reload to reach the manager’s timeout and record the reload result, any restart and the resulting invocation; a new startup does not confirm the interrupted reload.

**Procedure (Run unit acceptance)** · `alg:publictools:node-mail-acceptance-run`

Acceptance runs the candidate executable, built from the unlanded last commit, and its unit restrictions on disposable storage with test accounts, from an operations script independently read before its root actions. For the acceptance, before any production use, mount that storage at the service's own spool path, ``/var/spool/superloop-node-mail``, so acceptance exercises its persistent label mapping; remove the disposable mount afterwards. Record the executable revision, unit configuration, numeric identities, kernel, policy, filesystem, the persistent mapping read and observed labels, commands, outcomes and walls. The supplied probes above are scoped evidence, not acceptance of the final unit. Controlled acceptance runs are permitted before acceptance; production activation and automatic enabling are not.

**Table (Deployment acceptance evidence)** · `tab:publictools:node-mail-deployment-evidence`

|Evidence|Smallest deployment reading|Acceptance result|
|--------|---------------------------|-----------------|
|Numeric identity|Compare the user database, a manager-started identity probe before grants, and the actual service process.|Uid and primary gid agree; a mismatch prevents grants and activation.|
|Labels|Read the persistent mapping for the service's own spool path with disposable storage mounted there; restore labels twice, inspect root, folders and new files, then use confined account logins and the actual unit.|The recorded mapping, effective labels and access agree with the design; the second restoration changes nothing. A hand-applied label or a spool mounted at another path is insufficient.|
|Capabilities and confinement|Read actual identities, groups and capabilities; send through the hardened unit and try a private-home read and an outside-tree write.|Only the planned powers and reach remain; no claim that mode bits hide reachable draft or read contents from the trusted capable service.|
|Administrative lock|Start with the lock absent, exercise repeated preparation with an outstanding marker, try opening and locking as an unrelated account, hold the lock through each caller’s deadline, and exercise pathname replacement during acquisition.|Startup needs no manual initialization; valid preparation preserves the inode and marker; unrelated accounts cannot open the file; every unmet acquisition ends with the named diagnostic; no caller proceeds while holding an inode different from the current lock.|
|Restart policy|Record the effective service type (`dec:publictools:node-mail-unit-type`), restart delay, start-limit values and startup acquisition deadline; fail pre-start preparation, hold the administrative lock continuously, and fail the candidate process once and then repeatedly with runs lasting thirty seconds. Separately stop it administratively and exercise a live admission pause and an outstanding reload across process death.|A failed preparation is retried under the restart policy; one process failure produces a delayed new invocation and reconciliation. Persistent lock contention and repeated process failures exhaust the ten-minute start allowance and reach a visible failed state; an administrative stop stays stopped; a live pause does not trigger restart; stale state acknowledges no reload and permits no sealing.|
|Repeated provisioning|Prepare two roots, add representative mail, prepare again and compare bytes, ownership and effective ACLs.|No lost mail, reset or widened grant.|
|Sealing and reuse|Withdraw and activate, seal while unrelated mail continues, try fresh access by the withdrawn uid and ordinary registration over the retained name.|Root traversal and ordinary name reuse are refused; contents remain. Open descriptors, surviving processes and external aliases remain the administrator's separate reuse responsibility.|
|Lease breaks|Hold conflicting opens and force lease breaks during real sending by the final unit; use the library stop fixtures for controlled transition coverage, not stop points in the executable.|Before giving, unchecked bytes do not proceed; afterwards completion follows the sending contract and is not reported unsent.|
|Full storage|Exhaust a bounded disposable filesystem at reservation and at reachable metadata operations, including reason placement and completion. A copy cannot exhaust space already fully reserved; completion exhaustion requires actual metadata exhaustion.|No false sent; pre-delivery failures return or retain protected work when cleanup fails, and post-delivery failures remain completion work. Reason failure is logged.|
|Persistence|Read and count the library stop fixtures at the candidate commit for interruption at every transition and failure at every named sync. Separately kill the final unit at arbitrary moments and abruptly remove its underlying storage on a disposable deployment-representative stack.|Restart follows the state table without false sent. Process killing alone does not establish power-loss durability; missing fixture or deployment evidence is not a pass.|

**Gate (Enable the accepted unit)** · `gate:publictools:node-mail-enable`

Enable only when every reading in (`tab:publictools:node-mail-deployment-evidence`) and every case in (`req:publictools:node-mail-acceptance-evidence`) passes for that candidate and deployment, with no unresolved boundary failure; otherwise report ``not yet`` with the failed operation and remedy. A successful start, green library tests or an old access probe is insufficient.

### Build slices · `sec:publictools:node-mail-build-slices`

The first builder can start from the schema, naming, custody and transition contracts above without choosing limits, generations or a journal. New module names below identify proposed owning surfaces within the existing mail library, not additional services. Test names describe focused cases to add, not tests claimed to exist. Host behavior remains unchanged until its separate contract and cutover are authorized.

|Commit|Files and owning boundary|Focused evidence and use of the existing library|
|------|-------------------------|------------------------------------------------|
|Define node registration and mailbox custody|Node parser/resolver and provisioner under ``packages/loop-home/src/mail/``, adjacent tests and ``mod.rs``; reuse ``names.rs``, ``io.rs`` and ACL operations where appropriate.|``node_registration_validates_complete_policy``; ``node_names_preserve_literal_accounts``; ``node_provisioning_seals_only_root``; ``node_registration_refuses_reused_root``. Cover missing/unknown fields, duplicate identities, directed pairs, reserved prefixes, complete-name limits, numeric mismatch, the custody table's modes and ACLs, sealed roots, changed uid and same-holder reopen. Use ``AddressDomain`` beside membership resolution; do not alter host registration or publication.|
|Implement exclusive sending|One sending owner in the mail library and its tests; extend reusable checked filesystem operations, not the host's journal sequence.|``sending_waits_for_open_source``; ``sending_rechecks_lease_after_copy``; ``sending_delivers_before_sent``; ``sending_orders_syncs``. Cover source substitution, racing opens, empty/binary/boundary bytes, reservation and no-replace collisions. Pinned endpoint access remains useful; the old eleven-method journal adapter need not constrain the new sequence.|
|Recover interrupted sends|Restart and rollback in that same sending owner; node reason projection beside ``refusal.rs``.|``sending_restart_interprets_each_folder_state``; ``sending_rollback_precedes_source_return``; ``sending_restart_handles_reused_submission_name``. Cover interruption at every transition and sync boundary, every state, empty source versus marker, recipient moves, withdrawn parties and partial cleanup. Duplicates are allowed; false sent is not. No node ``Journal`` is instantiated.|
|Connect service observation and reload|Node service integration as library code using ``notify.rs`` and ``retry.rs`` primitives, with its tests; no command runs it yet.|``node_reload_preserves_valid_snapshot_on_refusal``; ``node_reload_finishes_running_binding``; ``node_watch_reconciles_overflow``; ``node_retry_tracks_only_known_work``. Cover held-open withdrawal, startup/reload reconsideration, close hints and bounded retry. Keep host entry and its journal timers separate.|
|Enable the measured unit|The node entry through ``command.rs`` and ``packages/superloop/src/bin/superloop-mail.rs``, administrator provisioning and system-unit installation in the package's existing installation surfaces; package documentation, Meson inventory and installation ledger for new installed files. When the unit is accepted, state its lasting contract in ``docs/spec/``, including the administrator’s commands, administrative lock custody and reload confirmation.|``node_unit_preserves_two_account_boundary`` and deployment evidence for numeric identity, labels, capabilities, repeated provisioning, sealed access, forced lease breaks, full storage and persistence. This commit lands only after that acceptance. Controlled runs of the candidate unit, built from this unlanded commit, on disposable acceptance storage are allowed beforehand; production activation and automatic enabling are not.|

Retained structure and access can be reprovisioned from registration; letters and the history represented by sealed roots cannot. Existing hand-carried history stays separate. The record chooses a program shape and build order, not permission to erase correspondence, change host mail or enable an unverified service. Deployment waits for the measured unit's acceptance in the last build slice.
