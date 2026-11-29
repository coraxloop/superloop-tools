# Mail among compute-node accounts · `rec:publictools:node-mail-design`

This is a design record, not an adopted contract, implementation or activation approval. It serves account holders exchanging local correspondence and administrators registering accounts and repairing delivery. It uses account names as mailbox addresses, ACL access for the service, a registration file under the node's system configuration directory and a systemd system service. Its engineering choices work under the adopted node-mail contract and require the access and acceptance evidence described below. Nothing relays between a host and a node or between nodes.

The six properties are adopted in (`[ORCHESTRATION-inv:nodemail:node-local]`), (`[ORCHESTRATION-inv:nodemail:account-provenance]`), (`[ORCHESTRATION-inv:nodemail:data-only]`), (`[ORCHESTRATION-inv:nodemail:private-correspondence]`), (`[ORCHESTRATION-inv:nodemail:opaque-delivery]`) and (`[ORCHESTRATION-inv:nodemail:resource-fairness]`). They bind a node providing the service; adoption requires no estate to provide one and approves no deployment (`[ORCHESTRATION-sec:nodemail:service-scope]`). This record develops their engineering design under (`[ORCHESTRATION-prin:oper:concept-before-constraints]`) and (`[ORCHESTRATION-prin:oper:tools-come-last]`). An account is a system identity, not an attestation of the person or process using it. Receipt supplies information, never task authority; a recipient may act on that information under its own authority.

An account holder should see a submitted letter, a verifiable delivery or a refusal beside the submission with a useful reason. An administrator should see which registration or access boundary prevents operation, without letter bodies in diagnostics. Configuration failure is not an empty registry and a failed read is not successful delivery. These choices apply (`prin:publictools:well-made-and-good-to-use`) to failure as well as success.

## 1. Reuse the transaction machinery, separate the node entry · `sec:publictools:node-mail-reuse`

The source basis is the mail library in this tree, with its address-domain, publication-endpoint and keyed-journal boundaries. The existing executable cannot serve this node by substituting a configuration file. Its present host contract remains (`[ORCHESTRATION-spec:mail:superloop-mail-system]`); the following is a proposed node adaptation, not a claim of installed support.

|Source under ``packages/loop-home/src/mail/``|What is tied to the host|What the node design retains or adapts|
|-------------------------------------------|------------------------|--------------------------------------|
|``entry_anchors.rs``, ``command.rs``|Entry pins host configuration, enters a subordinate-identity namespace, reads host allocations and drops to a reserved uid with mailbox groups.|A node entry runs directly as the system service account. Retain descriptor custody and explicit durability checks; do not create a host namespace or manufacture loop rows.|
|``directory.rs``, ``configuration.rs``, ``names.rs``|Host registry plus per-loop worker files; loop/worker addresses, worker retirement and directed worker grants; configuration freshness at acceptance.|Supply one node snapshot, system-account lifetime bindings and the selected node recipient policy. Preserve validation and freshness before acceptance.|
|``provision.rs``, ``worker_provision.rs``, ``acl.rs``|Subordinate allocation, loop-private ancestors and exact host ACL forms. Some transport directories reject extended ACLs entirely.|Node administration provisions system identities and the ACL layout below. Node custody checks are explicit and do not relax host checks.|
|``publication.rs``, ``refusal.rs``|Endpoint constructors use loop roots, actor groups and group-based read grants; temporary files and sidecars use group changes.|Generalize the endpoint/custody adapter, including file publication evidence and refusal permissions. Node publication uses named ACLs, not membership in every account's group. Keep the preparation, no-overwrite publication, witness, restoration and sync logic once.|
|``journal.rs``, ``instant.rs``, ``store.rs``|Records validate addresses through their domain and retain registry/configuration digests.|Keep phases, watermark, checksums, exclusive writer, reservations and recovery. Use the explicit address domain and add node snapshot and lifetime bindings; never reinterpret host history as node history.|
|``service.rs``, ``notify.rs``, ``retry.rs``|Inventory and admission call host resolution; sender round-robin exists but shared staging accounting does not supply per-account storage fairness.|Retain the delivery loop, change hints, bounded retries and common scheduling machinery behind the node resolver. Add account resource accounting to that owner, not a second queue service.|
|``configuration_store.rs``|Configuration replacement is serialized against acceptance, but storage custody and entry assume the owning loop.|Retain serialization between a complete snapshot replacement and admission decisions; supply node administrator/service custody rather than invoking the loop entry.|
|``worker_anchors.rs``, ``birth.rs``|Host worker birth and retirement bind loop configuration, subordinate allocation and descriptor bundles.|Keep host lifecycle entry separate. Node registration binds real system-account lifetimes and its own provisioned endpoints.|
|``steering.rs``, ``reply_entry.rs``|Verified correspondence enters the host worker/own-loop steering and reply-session contracts.|Keep host steering separate; node account attribution is checked locally from protected file evidence, never by exposing the steering API.|
|``migration.rs`` and ``migration_*.rs``|Host migration inventories, holds and relocates loop correspondence under its existing layout and custody.|Do not apply this migration to node accounts. Keep hand-carried history separate; any later import needs its own provenance and disposition design.|

The recommended shape is an explicit node entry of ``superloop-mail``, built by package ``superloop`` at ``packages/superloop/src/bin/superloop-mail.rs``, over shared delivery and recovery code in the ``loop-home`` mail library. The executable already delegates its host entry to that library; the proposed node entry would select a separate domain there, not a second transaction implementation. A separate executable would still need the same adapters and would add packaging and entry maintenance; a second configuration alone would disguise incompatible identity and permission assumptions. The adaptation is more than an entry switch: address validation, endpoint custody, published ACLs and record validation must become explicit domain boundaries. A common transaction routine consumes validated endpoints and admission decisions, not an unchecked configurable path. The host domain keeps its existing grammar and grants. No new general transport framework or copied journal is proposed.

The node address is exactly the registered system account name (`[ORCHESTRATION-def:nodemail:address]`), without case folding, Unicode normalization, truncation, a loop prefix or an alias. The lexical address domain knows spelling, not membership; the resolver checks membership and the local user database. Its three operations are address validity, submission recipient plus slug, and delivery basename. Read submissions from the right: remove the final ``.letter``, split at the last dot, and take the left part as the exact account name and the right part as a slug of 1–64 lowercase ASCII letters, digits or hyphens. Thus ``build-team.question-1.letter``, ``build.team.question-1.letter`` and ``build_team.question-1.letter`` need no encoding. The slug is mandatory: ``team.q1.letter`` addresses ``team`` with slug ``q1``; addressing ``team.q1`` requires a name such as ``team.q1.question.letter``. A percent sequence is literal account-name text, not an escape. There is one spelling for each name; different slugs distinguish submissions, not address aliases. This keeps the host's filename shape for dot-free names without importing its address grammar or its first-dot parser.

An inbox delivery is ``SENDER.UTC-INSTANT.letter`` and a sent copy is ``RECIPIENT.UTC-INSTANT.letter``. The instant has the existing exact 24-byte calendar-valid form, for example ``2026-11-29T18:00:00.123Z``; remove the fixed 32-byte suffix (a dot, the 24-byte instant and ``.letter``) from the right to find the complete account name, including any dots. This is the journaled delivery/acceptance instant, not a promise about the later inbox rename's time. The name is a locator, not proof of service delivery. Answer by using the sender's exact name as the next recipient and a new slug.

The node language admits only nonempty UTF-8 account names representable as one component, excluding NUL, slash, dot and dot-dot. It uses a 255-byte complete-basename ceiling; provisioning verifies that each relevant directory supports that ceiling. Address validity requires that the 32-byte delivery suffix fits, hence at most 223 account-name bytes; each submission must also fit its complete basename, so a long account name reduces the available slug length below 64. Unsupported registrations name the offending account and limit before any letter is staged. No spelling is shortened or repaired. This explicit language bound keeps stored-name validation independent of a live filesystem or registry. It is not a claim that every system account name can be represented.

No first-version helper is required: create a new regular file in draft, close it and move it without overwriting another submission into outbox under the chosen name. Shell quoting for an unusual literal name is shell syntax, not an address encoding; commands never interpolate it as executable text. A reversible escape scheme would add daily spelling work; right-side parsing already leaves no delimiter ambiguity. A helper may later provide convenience, but neither it nor a filename supplies sender authority.

## 2. Mailbox placement and supplied access evidence · `sec:publictools:node-mail-placement`

Recommend ``/var/spool/superloop-node-mail/accounts/ACCOUNT`` as each mailbox root, outside all homes. Its five user-facing children would be ``draft``, ``outbox``, ``inbox``, ``sent`` and ``read``. Protected staging would be a sibling tree outside account-controlled directories on the same filesystem; records would stand separately under ``/var/lib/superloop-node-mail``. These are proposed generic layout names, not an instance path or an installed arrangement. The node administrator owns stable ancestors; the service receives only the traversal and mailbox access it needs. No shared user group is introduced. This follows (`[ORCHESTRATION-inv:nodemail:node-local]`) and (`[ORCHESTRATION-inv:nodemail:private-correspondence]`).

Supplied observations between 15:20 and 15:23 UTC on 2026-11-29 used a confined account and disposable probe directories on one enforcing node. The administrator read ``selinux-policy-44.6-1.fc44`` at 15:47 UTC, not during that observation window; no intervening change was known, but the earlier policy version was not measured. That account could write an owned outside-home directory labelled ``mail_spool_t`` but not the same arrangement labelled ``var_lib_t``; it also wrote inside its home under ``user_home_t``. A default service ACL propagated to a newly created letter. Adding a service search ACL to a private home changed its displayed mode from 0700 to 0710: the group-position bits represented the ACL mask, not a grant to the owning group. A reader that insists on exactly 0700 would nevertheless reject it. The unit access, confined-account exchange and hardening readings in section 7 succeeded with matching numeric identities; they establish the stated operations on this node with the policy version read for those later runs, not a complete production service.

Home placement keeps correspondence with the account but needs traversal ACLs on private ancestors and reconciliation with exact-mode home checks. An external root leaves those homes untouched and lets the unit hide them entirely, at the cost of a separate backup/cleanup domain and a persistent label both account and service can use. The supplied service probes succeeded with ACLs and the manager's default context; no special service domain or policy change was needed. An administrator-shell read alone is still not service-unit acceptance evidence: compare actual numeric identities and test the manager-started process. A matching account name in two commands is insufficient. In a measured resolver mismatch, the user database and ACL tools resolved a system name to uid 99, while the manager started it as uid 65534, which had no ACL grant; the refusal was discretionary. With a different existing no-login service identity, both resolved to uid 2 and the required operations succeeded.

Additional read-only observations supplied on 2026-11-29 for the same policy version found ``semanage``, ``restorecon``, ``matchpathcon`` and ``setfiles`` available, but no ``sesearch``. The installed policy maps ``/var/spool/mail`` and its descendants, and paths below ``/var/mail``, to ``mail_spool_t``; the proposed separately named spool and its descendants map to ``var_spool_t``. One state directory under ``/var/lib``, one runtime directory under ``/run``, one file under ``/etc`` and one program under ``/usr/local/bin`` map respectively to ``var_lib_t``, ``var_run_t``, ``etc_t`` and ``bin_t``; other paths of those trees were not read. A local mappings file exists and the policy store is writable. These are expected-label readings, not access tests. Confined-account write access under ``var_spool_t`` and the image's other uses of the traditional mail directory were not read.

Keep the separately named spool and recommend one local persistent ``mail_spool_t`` mapping for its subtree, including its protected staging. It preserves the service's separate storage and cleanup boundary while using the label with measured account access; its cost is one mapping to maintain with deployment. This choice does not depend on a new ``var_spool_t`` write probe. Placing the tree under the traditional mail location could avoid that mapping, but first requires reading its ownership, symlink resolution, other mail software and cleanup uses to establish that a dedicated subtree is available without interference. Do not label the entire spool parent or unrelated mail. Leave state, runtime, configuration and executable paths on their installed defaults unless the final unit's operations show a concrete need otherwise.

## 3. Registration, recipient policy and provisioning · `sec:publictools:node-mail-registration`

Recommend one root-owned TOML file, ``/etc/superloop-node-mail.toml``, writable only by the administrator and readable by the service through a named ACL. The node administrator maintains it and provisions the filesystem; this requires no new account-holder registration authority. A future administrative operation may join validation and provisioning, but this record defines no new command. The configuration describes membership, not a second system-account database. Under directed policy the node administrator maintains the grants in this file; who may authorize a grant follows the selected policy, not the maintainer's convenience.

The file is a version-one TOML snapshot. Unknown fields, duplicate keys, wrong types and unsupported versions refuse the whole candidate; no partly parsed registration becomes active. The administrator selects capacities, not internal recovery scratch sizes.

|Field|Meaning and validation|
|-----|----------------------|
|``version``|Required integer ``1``.|
|``recipient_policy``|Required ``all-to-all`` or ``directed``; no silent default. The node owner selects it under (`[ORCHESTRATION-rule:nodemail:recipient-policy]`), and the administrator records it.|
|``allow``|In directed mode, a required array of two-string arrays ``[sender, recipient]`` using exact active account names; an empty array permits no pairs. Omitted or empty in all-to-all mode. Duplicate or unknown edges refuse. Self-mail follows the same rule.|
|``accounts``|Array of rows with required string ``name`` and nonnegative integer ``uid`` representable by the system uid type; ``state`` defaults to ``active``, ``generation`` to ``1``. State is ``active`` or ``retired``; generation is a positive integer. Active names and uids are unique, match the user database, and exclude the service identity. A snapshot has at most one row per name; retained lifetime history is separate below.|
|``limits.journal_bytes``, ``limits.payload_bytes``|Required positive integer node ceilings, in bytes, for service metadata and service-held payload storage respectively.|
|``limits.account_defaults``|Required positive integers ``journal_bytes``, ``payload_bytes`` and ``pending_transactions``: each account's metadata and payload allocation and outstanding-transaction count.|
|``accounts.limits``|Optional table overriding any of the three account defaults; omitted fields inherit. There is no unlimited value, implicit borrowing or silent rescaling on adding an account.|
|``durability``|Required booleans ``crash_consistent_rename`` and ``durable_sync``, both true for readiness; they have the meanings of the existing publication ``Durability`` type.|

An ordinary first-lifetime row is name and uid alone. Defaulting state and generation saves repeated declarations without permitting reuse: effective values are checked against durable lifetime history on installation, not merely against the rows in this file. An existing generation 2 does not silently become generation 1 when the field is omitted; that replacement refuses with the account and both values. Retirement is always explicit, and changing an active uid or generation is not retirement.

Keep a small service-private lifetime ledger in the existing service state, independent of delivery-record compaction and the administrator's editable file. It records admitted name/uid/generation tuples, active or retired status and per-name generation high-water marks; retired uid associations remain evidence of their former lifetimes. Retain each archived root's locator against its name/uid/generation in this ledger, so that retained correspondence remains findable without granting the retired uid access or recreating a mailbox for it. An active ledger entry missing from a replacement refuses that replacement and names the account: the administrator must first publish its explicit retirement. After that retirement is durably installed, the row may be omitted, but the ledger retains it; reusing the name requires a strictly greater generation, and reusing a uid requires retirement of its prior binding and the removal of that binding's access (section 6); registration of a reused uid refuses while any retained mailbox root still grants that uid traversal, naming the root. Every new lifetime, whether of a new name, a reused name or a reused uid, receives a mailbox root that its own registration creates: provisioning refuses an existing root that the ledger does not record as that same active lifetime's, naming the account and the root, so that neither a restored older ledger nor a newly created one can hand an earlier holder's mailbox to a later one. Generation 1 is a per-name first lifetime, not a globally unique number. Retired rows may remain for readability but are not the history's sole copy. Journal records alone are insufficient because a registered account may never have sent mail and old records may be compacted.

Snapshot installation and ledger transition share admission serialization and a recoverable durable commit boundary: persist the new binding history and its configuration identity before exposing new acceptance. A crash or configuration/ledger disagreement suspends acceptance until their consistent state is recovered; it never initializes history from whichever file happens to remain. At startup, a candidate file whose identity differs from the ledger's recorded configuration identity is a pending replacement: validate it against retained history and live obligations, and durably install its ledger transition before accepting under it. File timestamps alone neither establish that ordering nor authorize replacement. Initial empty-ledger creation is explicit provisioning of a new service, not normal startup fallback; it refuses while the journal holds records or any mailbox root exists, since only the ledger records which lifetimes those belonged to. Missing or corrupt history refuses readiness, identifying affected accounts where recoverable. This is lifetime evidence, not another delivery journal; the registration slice owns its transition contract and persistence before any active binding is exposed.

Limits are plain TOML integers in bytes or counts; underscores improve readability, with no unit suffixes, percentages or guessed capacity defaults. Validate arithmetic without overflow, require each active share to hold at least the worst-case reservation that admission makes for one transaction, three letter-sized payload copies with their bounded record, refusal and preparation metadata, computed by the same function as admission, and check the sum of active account byte allocations plus outstanding retired-lifetime liabilities and computed service headroom against each node ceiling. Do not double-count an active lifetime's usage already covered by its allocation. The implementation derives headroom from bounded record, refusal, preparation, checkpoint and recovery work and displays its breakdown; it is not an extra administrator-supplied number. Pending count is independently bounded even for empty letters; its global upper bound follows from the account bounds and outstanding retired work. A replacement also checks current reservations and usage before lowering a share or ceiling. Parsing validates the plan; installation validates those live obligations.

Keep five numeric settings in the first version, not a separate ``inbox_letters`` field. (`[ORCHESTRATION-inv:nodemail:resource-fairness]`) requires that one account's offered mail cannot monopolize other accounts' admission and that accounts of different owners keep a usable correspondence channel even when another account submits more mail or leaves correspondence unread; it prescribes no particular recipient-inbox quota. Nonborrowable sender allocations charge that sender for its private staging, records, refusals and preparation work from reservation until the transaction is terminal and its record has passed the history interval (`[ORCHESTRATION-def:mail:retention-constants]`); a delivered copy is then the recipient's correspondence and a sent copy the sender's, outside service-held payload. An unread inbox entry does not keep a node record beyond that interval: the host keeps such a record for recovery and provenance while a round can still be steered through the entry (`[ORCHESTRATION-rule:mail:retention]`), and node receipt steers nothing (`[ORCHESTRATION-inv:nodemail:data-only]`). A letter left unread therefore costs its sender nothing after the history interval and its recipient nothing at admission, so no recipient's silence closes a sender's channel to other accounts. Journal compaction does not end recipient verification: the delivered file retains its protected account binding for as long as that file is kept (section 5). The node ceilings and recovery headroom remain binding. Account-controlled files and node-wide disk exhaustion retain the limitations stated in section 6. Removing the recipient field avoids a second admission counter whose truth would depend on arbitrary account-made inbox renames: normal admission does not enumerate the recipient inbox. Node retention probes no inbox either. If a future policy needs recipient-specific backlog isolation, its counting and reconciliation cost must be designed with that policy.

Adding an account can exceed the totals although no number was edited. The refusal identifies the added account, inherited or overridden allocation, active account count, previous and proposed totals, retained liabilities, computed headroom, ceiling and shortfall for each failing resource. It offers choices rather than making one: provide measured extra capacity, deliberately rebalance shares without invalidating retained work, or leave the account unregistered. It neither silently divides everybody's share nor treats retiring a busy account as freeing its storage.

This is a complete minimal-shape example, with fictional identity and illustrative numbers measured by nobody; it is not a deployment recommendation. It assigns 8 MiB of metadata, 24 MiB of payload and 16 pending transactions per account under 128 MiB and 512 MiB node ceilings. Twelve equal accounts reserve 96 MiB and 288 MiB before computed headroom and retired liabilities; a thirteenth reserves 104 MiB and 312 MiB, so its acceptance still depends on those remaining obligations. The example makes inheritance and totals visible without claiming the numbers fit any machine. The actual uid, capacities and durability declarations must be established by administration and operations; a schema-complete example cannot establish those facts.

```toml
version = 1
recipient_policy = "all-to-all"

[limits]
journal_bytes = 134_217_728
payload_bytes = 536_870_912

[limits.account_defaults]
journal_bytes = 8_388_608
payload_bytes = 25_165_824
pending_transactions = 16

[durability]
crash_consistent_rename = true
durable_sync = true

[[accounts]]
name = "build-team"
uid = 24001
```

The durability table covers every backing store used by this service: atomic rename is crash consistent, and file/directory synchronization establishes durable publication ordering. The administrator supplies the evidence for those two claims; successful syscalls alone do not prove power-loss behaviour. The service checks actual sync/rename results and same-filesystem publication relationships itself, so discovered paths, mount identifiers and device numbers are not duplicated as configuration claims. Omitted, false or unsupported declarations refuse readiness. Mixed storage is permitted only when both claims hold wherever required. This retains the existing two-boolean contract instead of asking for an extensible assertion schema or an unverifiable certificate.

Read a bounded, safely owned file through a checked descriptor and validate one complete snapshot, including exact account bindings, all policy edges and allocation totals. Install it atomically with admission serialization; do not expose a partial merge. A malformed or unavailable replacement suspends new acceptance for all accounts until corrected, while already accepted transactions keep their durable bindings and recover. Keep this refusal rather than silently using the last valid grants: a misspelled revocation must not leave the revoked reach active indefinitely. The administrator sees a persistent configuration-error status and a diagnostic in the system unit's standard error/service log, with file, field or account, source location where available and repair action; no reading of the private delivery journal is required. Report recovery to a valid configuration too, and avoid repeating the same unchanged error for every letter. Submission bytes remain in place; an account sees a configuration-unavailable reason when a safe refusal route is available, otherwise the administrative diagnostic is the fallback.

The resolver answers an exact name with an active name/uid/generation binding, and a pair with a policy decision or a specific refusal from one immutable snapshot. Its decision carries that snapshot's identity and both endpoint lifetimes. Immediately before acceptance, revalidate the file's checked identity and content and the selected names' database uid mappings, together with endpoint freshness, under the configuration/admission serialization; a changed source refuses or retries without accepting under mixed snapshots. A user database is not part of that lock: administration must retire before changing accounts, as section 6 requires. No repeated lookup can detect delete-and-recreate with an identical mapping behind the service's back. Unavailable endpoints fail for themselves, not as malformed registry syntax. Historical recovery uses recorded lifetimes and never resolves an old record into the current occupant of a name.

Place this resolver beside the host directory, not inside the lexical ``AddressDomain``. The delivery loop's service in ``service.rs`` holds a concrete host ``Directory`` even where its journal and publication are keyed by the address domain; the node integration must provide equivalent inventory, decision and freshness operations while retaining that host adapter. Node retention needs no active-inbox projection, since an inbox entry pins no node record (section 3). Refusal-read custody comes from the snapshot without opening an endpoint or walking all accounts per notification. The registration slice fixes these values and refusal contracts without enabling delivery; endpoint and publication integration remain with the later slices. A read-only check of a candidate file against the live ledger is a convenience the same parser makes cheap, not a second validator: it reports prospective refusals without installing the snapshot or promising that later live obligations will be unchanged. The parser slice may expose it; installation always revalidates.

|Audience and refusal|Diagnostic and effect|
|--------------------|---------------------|
|Administrator: syntax, unknown field or version|File and line/column where available, table/key, expected form and safely displayed actual value; no candidate snapshot installed.|
|Administrator: duplicate or changed binding|Account name, configured and observed uid/generation, conflicting row or retained lifetime, and whether explicit retirement or history recovery is needed.|
|Administrator: absent row or rollback|Name the active account missing from the file, or the supplied generation and retained high-water mark; require explicit retirement or the correct generation, never recreate silently.|
|Administrator: allocation failure|Account, inherited values, counts, totals, headroom, liabilities and shortfall; no silent rescaling or eviction.|
|Administrator: custody, storage or account database unavailable|Failed object/operation and prerequisite; false durability is not a successful storage probe.|
|Account holder: invalid name|Exact source basename safely escaped, expected right-parsed form and the bad suffix, slug, UTF-8 or length condition; do not guess or repair a recipient.|
|Account holder: recipient/policy refusal|Distinguish unknown name, retired binding and directed grant absent; identify the intended recipient without disclosing other correspondence.|
|Account holder: capacity or source failure|Distinguish account allocation, node capacity, unreadable/changing source and unavailable endpoint/configuration; preserve the submission and state what can be corrected or retried.|

Reuse the protected refusal-sidecar mechanism and its bounded-name fallback, binding the reason to the submission rather than trusting its suffix. Diagnostics contain no payload quotation and escape control characters. The unit ``NameError`` and generic outgoing-name message need a structured lexical reason at the node boundary; extend that parser's result rather than add a second explanatory parser. Root-caused configuration errors remain visible in the unit's administrative log even when no safe outbox projection is possible.

Registration would first reserve a new lifetime binding, verify service identity agreement, create and verify the mailbox and service-only staging, install effective numeric ACLs and the chosen persistent spool mapping, and only then publish the active row. Resolve the dedicated service name through the user database, start an identity-only probe through the manager with the intended ``User`` and ``Group``, and compare its actual uid and primary gid with those resolved values before granting access. On a mismatch, refuse activation and name the service name, the database's expected uid, the manager-started process's actual uid and each resolver; include both gids if they differ. Provision ACLs by number, read them back numerically including their masks, and retain the verified service uid for startup comparison. A name, successful unit launch or printed uid without its expected counterpart is not this check. The root owns the per-account mailbox root so that an account cannot replace the service's pinned child directories. The proposed discretionary layout is:

|Object|Custody and effective access|
|------|----------------------------|
|Shared ancestors and per-account root|Administrator-owned; traversal only as needed, no listing of peer contents and no account write to ancestors. Named search ACLs for the account and service.|
|``draft`` and ``outbox``|Account-owned; account read/write/search, service read/write/search on outbox. Default ACLs on draft and outbox make normally created submitted files readable to the service. Other group and other permissions are empty.|
|``inbox`` and ``sent``|Service-owned directories with account read/write/search ACLs so ordinary moves work. Delivered files remain service-owned with account read-only ACLs and the protected evidence attribute of section 5; an account's ability to insert, rename or remove a directory entry grants no service provenance.|
|``read``|Account-owned history; delivery files moved here keep their read grants. Account-controlled history is not the journal.|
|Private staging and journal|Service-owned, mode 0700, no account ACL. Accounts cannot destroy publication witnesses merely by deleting a mailbox entry.|
|Refusal sidecar|Service-owned immutable bytes, readable by the submitting account; identified against the submission, not just a reassuring filename.|

A rebuilt node reprovisions mailbox structure and access from its retained registration and the verified system-account bindings, rather than remembered manual folders. Registration can bring back the structure and access; it cannot bring back letters, records or account-lifetime history. Those need their own retained evidence or restoration. A missing lifetime or recovery history is not permission to initialize a reused name as fresh or to declare an uncertain delivery resolved.

The service installs explicit account read grants on every copy it leaves for an account, including refusal sidecars and any service-created source-restoration file; it needs neither account-group membership nor a chown capability. In the supplied reading a service-created outbox file was unreadable to the account despite being inside its own outbox, because the file had no account entry. Preserve the ACL mask when setting modes: another measured file retained ``user:2:r--`` after mode 0600 was applied, but its empty mask made the entry ineffective. Default ACLs alone are insufficient for files explicitly created with restrictive modes or moved from another directory: rename does not reapply inheritance. The user guidance therefore prepares new letters in draft, closes them and moves them to outbox; admission still checks effective service readability and refuses unreadable or changing sources. It does not silently broaden an account's permissions. Repeated provisioning preserves letters only for the same recorded lifetime, never adopts an existing root into a new lifetime, rejects unsafe symlinks or peer grants and never treats mode bits alone as the whole ACL. Mandatory labels, including create and rename transitions, are verified independently.

## 4. System service and access prerequisites · `sec:publictools:node-mail-service`

Recommend a persistent no-login system identity named ``superloop-node-mail`` and a system unit of the same name, with database and manager resolution checked as above. The measured uid 2 is a probe identity, not a proposed production uid or permission to reuse that account. Registration and labels are administrator work; delivery runs as the dedicated identity without supplementary account groups, namespace entry, root or discretionary-access bypass capabilities. A dynamic uid is unsuitable for durable ACL grants and journal custody. The cost is one additional system account whose database and service-manager numbers must remain in agreement. The process watches registered outboxes and configuration, reconciles on startup and retries unfinished transactions; a timer alone would not provide the proposed interactive delivery. Installation would not enable the service before provisioning, persistent labelling and final-unit access are verified.

The proposed unit sets ``User`` and ``Group`` to its own identity, an empty supplementary-group list and capability bounding set, ``NoNewPrivileges=yes``, ``UMask=0077``, ``ProtectSystem=strict``, ``ProtectHome=yes``, ``PrivateTmp=yes`` and ``PrivateDevices=yes``. Only the chosen spool and state roots are writable via ``ReadWritePaths``. Recipient verification reads files locally and needs no verification socket or answering service process. No mail transport socket or IP transport is needed; the unit needs only the facilities its system-service operation uses, and network restrictions do not replace the node-local endpoint resolver. Apply syscall filters or additional namespace restrictions only after the required openat2, ACL xattr, inotify, locking, sync and rename operations are rehearsed; no speculative filter list is part of this design.

Use the service manager's default executable transition, without a required ``SELinuxContext`` override or a new process domain. On the measured policy the default shell context and the explicitly requested service context both permitted the tested operations. Discretionary ACL grants were sufficient within those permitted contexts; this does not make mandatory policy irrelevant or prove every executable enters the same domain. These access readings justify no narrow policy amendment. The separately named spool needs the proposed persistent ``mail_spool_t`` mapping; state, runtime, configuration and executable defaults remain subject to final-unit acceptance rather than speculative relabelling. The final program still needs its actual transition, configuration and state access, protected-attribute operations and unmeasured filesystem operations checked. With a failed prerequisite it refuses readiness and identifies the operation and object class without printing payloads. An unavailable outbox uses the administrative diagnostic fallback, not success; the account holder sees the untouched submission and can report its name.

## 5. Delivery evidence and recipient verification · `sec:publictools:node-mail-evidence`

To implement (`[ORCHESTRATION-inv:nodemail:account-provenance]`), distinguish transaction recovery from lasting account attribution. The private journal retains the delivery identity, exact payload length and digest, sender and recipient name/uid/generation, accepted configuration identity, source submission, durable phase and publication witness for recovery and exactly-once publication. Each published inode carries its own protected evidence for recipient verification after journal compaction, unread or read, for as long as that inode is retained. Identity comes from the checked registered outbox, never a header or filename. The existing host precedents remain (`[ORCHESTRATION-def:mail:records]`), (`[ORCHESTRATION-rule:mail:ownership]`) and (`[ORCHESTRATION-inv:mail:delivery-recovery]`); their steering and active-inbox retention do not become node policy.

A node record retains the sender and recipient names already in the common record and adds a mandatory node binding containing ``sender_uid``, ``sender_generation``, ``recipient_uid`` and ``recipient_generation``, plus the accepted snapshot identity. These are acceptance facts, not current lookup results. Host records forbid the node binding and preserve their existing serialized form. Node validation requires it and checks agreement with accepted endpoint bindings before persistence; historical validation does not depend on active membership. The registration slice defines these values; the third slice owns their serialization, recovery and file evidence before any node publication.

Persist an explicit node language/schema identity in journal state at creation and verify it at open, independently of whether its account strings also fit the host grammar. A host opener rejects node-tagged state, and a node opener rejects untagged host state or another language; never infer the language from a sample of names or the root path. Keep host state unchanged. The third slice owns that representation and node-only record validation, not an expansion of the address trait into a membership service.

Use one attribute, ``user.superloop.node-mail``, containing compact UTF-8 JSON, at most 3,072 bytes, with the following fixed field order and no whitespace outside strings: ``version`` (integer 1), ``delivery`` (the journal's 24-byte instant string), ``role`` (``inbox`` or ``sent``), ``sender`` and ``recipient`` (each an object ordered ``name``, ``uid``, ``generation``), ``length`` (the payload byte count) and ``sha256`` (64 lowercase hexadecimal digits). Names are the exact registered UTF-8 strings; JSON uses its two-character escapes for quote and backslash and lowercase six-character Unicode escapes for every control from U+0000 through U+001F; it neither normalizes names nor escapes other Unicode. Integers use unsigned decimal spelling without leading zeros; uid fits the system uid type and generation is positive within the registration integer range. No duplicate or unknown field, alternate version, trailing data, extra member or alternate spelling is accepted. This is readable text, not a binary envelope: an ordinary attribute reader displays printable ASCII names without a mail-specific tool; names outside printable ASCII can appear as escaped bytes in that display. The bound is the smallest round figure above the format's worst case, about 3,000 bytes with both 223-byte names fully escaped and every numeric field at its maximum, so that storage able to hold every valid value is not refused for a larger probe; a 3,072-byte value was set, published and read back complete on the node measured (M5).

For example, an inbox copy may carry the following value; the names, numbers, instant and empty-payload value illustrate the form, not a registration or a measured delivery.

```json
{"version":1,"delivery":"2026-11-29T18:00:00.123Z","role":"inbox","sender":{"name":"build-team","uid":24001,"generation":1},"recipient":{"name":"docs-team","uid":24002,"generation":1},"length":0,"sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"}
```

The full SHA-256 binds exactly the uninterpreted payload bytes, with no header, filename or normalization, to the service-written reference (`def:digests:binding`), (`rule:digests:full-digest-justification`). An account can supply arbitrary bytes and a forged attribute on its own file, and can rename files, but cannot set the reference on a service-owned read-only inode under the verified custody arrangement. Ownership and effective ACL checks establish that independent reference; a digest supplied by an account proves nothing. Reuse the journal's payload hashing and exact length check, not a second digest convention. The attribute's account tuples and role share that protected custody; the digest alone authenticates none of them.

Local verification opens the selected regular file once without following a symlink, keeps that descriptor, and never interprets its filename. First establish that its numeric owner is the administrator-provisioned service uid and that its effective mode/ACL grants no account or unrelated identity write access. Then read the attribute through that descriptor with the byte bound, parse and validate its complete schema, role, lifetime tuples and byte-length bound, and read and hash the bytes through the same descriptor. Recheck metadata, effective custody and attribute through that descriptor before returning; a change or failed read is an inconclusive check, not success. A pathname replacement during the check does not change which opened inode was checked. Service-uid allocation and custody must remain valid while these files are retained, because ownership by that uid supplies half the evidence and reassignment could let its new holder forge it; current account-name lookup never replaces a historical tuple.

The answers distinguish verified inbox-copy attribution, verified sent-copy attribution, non-service-owned copy or local insertion, service-owned non-delivery (no attribute), malformed or unsupported evidence, unsafe custody, mismatched bytes, and unavailable or changed-during-check evidence. A sent copy attests the sender's copy of the accepted transaction, not that recipient publication has completed. The result names both historical name/uid/generation tuples and the role; it never asserts a new delivery from a rename or copy. Retirement does not invalidate that attribution or give it to a name's new holder. Where trusted retained lifetime status is supplied, report a retired sender or recipient explicitly by its old tuple; without that status report historical binding with current lifetime status unknown, not active. The immutable attribute cannot report a later retirement by itself, and the private lifetime ledger remains the administrator's source for that status; the first version does not add a status-discovery protocol merely to display it.

The first version needs no service verification socket, privileged answering process, request protocol or request-rate budget: the account can read the protected attribute and payload itself, and a local verifier can automate the descriptor checks. It loses live transaction-phase queries and automatic lookup of private retirement status, neither of which is needed to attribute the retained file. Transaction diagnosis remains administrative journal work. A plain attribute display helps a person read printable names, with escaped bytes possible for other names, but is not by itself the descriptor-based custody and byte check. Service-owned refusals and source restorations carry no delivery attribute and remain non-deliveries even when renamed into inbox. Copies, including ones preserving the attribute, are not service-owned deliveries; no mail signature or body transformation is introduced.

The third slice extends the existing publication owner rather than moving its sequence into an endpoint. The eleven required ``PublicationEndpoint`` methods supply pinned directories, endpoint identity/freshness and custody/grant operations; none receives the delivery identity or per-copy role. Keep those methods' host behavior, and add an explicit node evidence adapter alongside them, supplied with the validated record, role and open file: it sets or validates the bounded attribute and effective node custody. Shared free functions own ordering, byte validation, synchronization, no-overwrite publication, witnesses and recovery. Do not smuggle the new facts into ``grant_payload`` or give an endpoint control over the transaction sequence.

Preparation already writes and syncs payloads before ``Prepared::accept`` reserves the delivery identity and persists the accepted record. Once that record exists, and before either copy is published, the shared node path sets and reads back each role's attribute on its private inode, grants and verifies its final read-only access, and syncs that file and the relevant private directory before any publication operation. This is an additional pre-publication synchronization, not a claim that the earlier preparation sync included an identity not yet assigned. A refusal to store the attribute after acceptance holds the transaction pending with the administrative diagnostic; it does not authorize a discard or publication without evidence. Reserve its bounded metadata work before acceptance. Inbox and sent roles need separate node inodes even for self-mail: the host's same-custody hard-link optimization would give one inode two incompatible roles. The shared preparation choice must account for evidence compatibility as well as reader custody, while preserving the host optimization.

Recovery never publishes a private inode lacking valid evidence. If an accepted record and its pinned private bytes and custody validate, recovery may idempotently create a missing attribute from that record, read it back and sync before publication; an existing conflicting value refuses recovery for diagnosis rather than being overwritten. A preparation without accepted metadata follows the existing unaccepted-source recovery and cannot invent a delivery identity. Any file restored to outbox has no delivery attribute; remove any private delivery attribute and sync before restoration, or restore a fresh byte copy without it, under the shared recovery sequence. An already published inode missing evidence is inconsistent, not permission to synthesize attribution from its filename or publish again. The protected witness and durable journal still decide recovery when an account has moved or removed an entry.

Provisioning and readiness use disposable private files on the actual publication storage to set and read back a full-bound attribute through descriptors, exercise the final ACL, rename and read-back, and remove only those probes. Unsupported size, namespace, access or read-back refuses readiness with the operation and object named; it is checkable service behavior, not a third administrator durability boolean. The administrator also verifies the unprivileged denial boundary and persistent identity on the deployment node. Successful attribute syscalls do not establish power-loss durability; the two storage declarations and interruption tests still apply. The supplied measurement supports one node's custody arrangement, not backup restoration or every filesystem.

The evidence attributes an account, not a person or process, and resists neither the trusted administrator nor a compromised service. A same-filesystem rename preserves attribution irrespective of its new filename; a copy is not another delivery. Cross-filesystem moves, backups and restores must not be treated as preservation of service evidence without their own custody reading. No proof is obtained from ownership alone, an attribute alone, a claimed sender or a current name/uid mapping. These limits follow (`[ORCHESTRATION-inv:nodemail:account-provenance]`) and (`[ORCHESTRATION-inv:nodemail:private-correspondence]`).

## 6. Lifetime, recovery, resources and transition · `sec:publictools:node-mail-lifecycle`

Retire an account binding before its uid or name is reassigned. New use receives a new generation and a new empty mailbox after old history is secured: because grants name the uid by number, securing it moves the retired lifetime's root beneath an archive ancestor that grants no account traversal, or removes that uid's entries from the root, its directories and its delivered files, before the uid is bound to any lifetime again; old records retain the old tuple and never acquire the new owner. A changed name/uid mapping without retirement refuses new acceptance. An external account administrator can delete and recreate the identical mapping without changing the mail file; the service cannot detect that history from a uid alone. Coordinating account deletion with registration is therefore an administrative prerequisite, not a claimed kernel guarantee. Account renaming follows retirement and fresh registration rather than silently renaming record identities. Securing a retained root revokes access through that root, not an already-open descriptor or an alias outside it. Surviving processes, aliases and delivered files moved into the account's own storage remain part of the administrator's coordination of uid reuse, not a new mail-service search or revocation mechanism. The trusted service retains the access its recovery needs; no ordinary account gains access to retired correspondence by inheriting a uid. The administrator locates retained correspondence through the archived-root ledger entry and decides any disclosure under the existing authority; asking for a letter grants no access by itself.

Reuse the shared accepted/sent/inbox/complete phases, private witness and durable restoration logic. Before acceptance, refusal leaves the original outgoing letter; after acceptance, temporary uncertainty retains the payload and record until publication or safe restoration is established. A lost recipient does not turn uncertainty into successful delivery or permit resubmission. Same-filesystem protected staging prevents an account removing its mailbox entry from erasing the rename witness; actual filesystem failure remains a recovery fault. Refusal projection, source permissions on restoration, account retirement during recovery and the ACL adapter belong in the same transaction tests. A delivered copy later removed by its recipient is not owed another delivery. The host's precise recovery contract is a precedent to implement deliberately, not evidence that a node adapter is already safe.

For (`[ORCHESTRATION-inv:nodemail:resource-fairness]`), use the sender allocations and node ceilings in section 3, charged to the sender for private staging and journal work until each record passes the history interval. Include refusal metadata and preparation scratch; reserve the worst case before accepting. Use round-robin admission with a bounded amount of work per account per pass. A full account allocation causes a visible account-capacity refusal, not borrowing another account's reserved share; there is no independent recipient-inbox count in the first version. Registration validates that active shares, outstanding retired-lifetime liabilities and computed recovery headroom fit the node ceilings, and refuses an additional registration or a limit reduction that would invalidate outstanding reservations. Numerical limits are capacity choices that operations supplies from the node's measured capacity under (`[ORCHESTRATION-rule:oper:owner-and-operations]`), not inferred from the host constants; a choice that limits who can continue sending needs an explicit policy, and permanent deletion of accepted correspondence stays with the owner as below. Scheduling fairness alone does not establish this storage property.

An unread inbox entry pins no node record beyond the history interval (section 3); compaction removes the record, never the letter, so no accepted correspondence is erased. Retention releases terminal records only when their policy permits; the protected file evidence remains verifiable independently of the compacted journal. Permanent deletion of a possibly unique accepted letter remains an owner decision under (`[ORCHESTRATION-rule:dispatch:host-removal-authority]`) and (`[ORCHESTRATION-rule:dispatch:owner-desk-boundary]`). No expiry-and-drop default is proposed. Ordinary account-written draft/outbox bytes can fill the underlying filesystem outside service admission: an administrator must provide filesystem quota or reserved service storage if stronger isolation is wanted. Otherwise the design claims bounded service consumption, not immunity to node-wide disk exhaustion. Quota placement must separate private staging and journal storage from published copies: a quota on the service uid spanning both would charge unread, service-owned deliveries to delivery capacity again. The filesystem mechanism and notification delivery rates remain subject to measured storage and capacity policy.

The initial user interface is ordinary listing, reading and moving within the mailbox, with optional directory watching for a presence hint. No letter body is injected into a session and no receipt starts work. Richer logged-out notifications are deferred because their delivery channel and consent have not been selected. Migration keeps administrator-carried correspondence as separate existing history, not new outbox submissions; import neither invents service provenance nor deletes old copies. The administrator announces readiness, verifies the new empty registration, and stops manual carriage for new submissions at an explicit cutover. Automated history conversion is deferred because it provides no benefit to first delivery and needs a separate disposition policy.

## 7. Measurements for the node administrator · `sec:publictools:node-mail-measurements`

M1–M3 are repeatable procedures with supplied results from one enforcing node on 2026-11-29, policy ``selinux-policy-44.6-1.fc44``. They were run by the node administrator, not by the author of this record. The measured procedure used a fixed disposable tree name instead of ``mktemp``, captured unit output to a file instead of ``--pipe``, tested two M1 contexts, and included the additional M2/M3 observations below. The recipes below remove NUL bytes only from the displayed process-context value. The supplied M1–M3 runs predate these guards: matching identity was established by separate readings in which the user database and a transient service unit started with the stand-in's name both gave uid 2; ``runuser`` was read only for the name that resolved to 99. M4 executed the guards and compared both uid and gid. Each runnable service command retains its own comparison so that it does not rely on an earlier check having passed.

On another node or policy version, use only the administrator's own confined account, a distinct existing no-login service identity and disposable directories. Record date, policy version, enforcing state, expected and actual numeric identities, contexts, labels, effective ACLs, exit and diagnostic. No live mailbox or private home is modified. Failure to launch is not a file-access observation. The supplied times are walls of the shell probes, not delivery-cost measurements. These first three runs did not measure openat2, watches, locks, file and directory sync, no-replace rename or the final program's unit. M5 adds the stated attribute and file-sync readings, not power-loss or final-program acceptance; the remaining operations still need build/deployment evidence. The setup, M4 and cleanup blocks begin with ``set -eu`` and carry their variables from block to block, so run them in a root shell started for the probe alone and keep its printed lines: in an interactive shell ``set -eu`` stays in force, and any later failing command, a failed reading included, ends that shell and its variables. M4 records persistent labelling and access on a restored tree, with a repeatable procedure below.

### M1: service-manager context and label · `sec:publictools:node-mail-measure-service`

As administrator, set ``PROBE_ACCOUNT`` to the own confined account's name and ``PROBE_SERVICE`` to the distinct existing no-login service account. Start with ``PROBE_TYPE=mail_spool_t``. The default test specifies no process context override; an optional comparison may add ``SELinuxContext`` for an installed context and must record what was actually entered. First compare database and manager numeric identities, then prepare numeric grants. Do not diagnose a context failure from two different identities or add a policy rule to repair a missing discretionary grant. The setup prints the disposable path and expected numeric identities for the account-side readings.

```sh
set -eu
: "${PROBE_ACCOUNT:?}" "${PROBE_SERVICE:?}"
PROBE_TYPE=${PROBE_TYPE:-mail_spool_t}
PROBE_UID=$(id -u "$PROBE_ACCOUNT")
PROBE_SUID=$(id -u "$PROBE_SERVICE")
PROBE_SGID=$(id -g "$PROBE_SERVICE")
test "$PROBE_UID" -ne 0 && test "$PROBE_SUID" -ne 0 || exit 1
test "$PROBE_UID" != "$PROBE_SUID" || exit 1
systemd-run --wait --pipe --collect --property="User=$PROBE_SERVICE" --property="Group=$(id -gn "$PROBE_SERVICE")" --property=SupplementaryGroups= --property=CapabilityBoundingSet= --property=NoNewPrivileges=yes /bin/sh -eu -c 'actual_uid=$(id -u); actual_gid=$(id -g); printf "identity name=%s database_uid=%s manager_uid=%s database_gid=%s manager_gid=%s\n" "$4" "$2" "$actual_uid" "$3" "$actual_gid"; test "$actual_uid" = "$2" && test "$actual_gid" = "$3" || exit 93; ' probe unused "$PROBE_SUID" "$PROBE_SGID" "$PROBE_SERVICE"
PROBE_ROOT=$(mktemp -d /var/spool/node-mail-probe.XXXXXXXX)
printf 'root=%s account_uid=%s service_uid=%s service_gid=%s\n' "$PROBE_ROOT" "$PROBE_UID" "$PROBE_SUID" "$PROBE_SGID"
PROBE_MAPPING_ADDED=0
PROBE_EVIDENCE=
chmod 0700 "$PROBE_ROOT"
mkdir "$PROBE_ROOT/outbox" "$PROBE_ROOT/staging" "$PROBE_ROOT/inbox" "$PROBE_ROOT/read" "$PROBE_ROOT/denied"
chown "$PROBE_UID" "$PROBE_ROOT/outbox" "$PROBE_ROOT/read"
chown "$PROBE_SUID" "$PROBE_ROOT/staging" "$PROBE_ROOT/inbox"
chmod 0700 "$PROBE_ROOT/"*
setfacl -m "u:$PROBE_UID:--x,u:$PROBE_SUID:--x,m::--x" "$PROBE_ROOT"
setfacl -m "u:$PROBE_SUID:rwx,m::rwx" "$PROBE_ROOT/outbox"
setfacl -m "d:u::rwx,d:u:$PROBE_SUID:r--,d:g::---,d:m::r--,d:o::---" "$PROBE_ROOT/outbox"
setfacl -m "u:$PROBE_UID:rwx,m::rwx" "$PROBE_ROOT/inbox"
printf 'probe\n' > "$PROBE_ROOT/outbox/source"
chown "$PROBE_UID" "$PROBE_ROOT/outbox/source"
setfacl -m "u:$PROBE_SUID:r--,g::---,m::r--,o::---" "$PROBE_ROOT/outbox/source"
printf 'private probe\n' > "$PROBE_ROOT/denied/source"
chcon -R -t "$PROBE_TYPE" "$PROBE_ROOT"
getfacl -n "$PROBE_ROOT" "$PROBE_ROOT/outbox" "$PROBE_ROOT/outbox/source"
ls -Zd "$PROBE_ROOT" "$PROBE_ROOT/outbox"
```

The following command checks access in the default context. It compares numeric identities again, prints the actual context, reads and writes outbox, writes private staging, publishes into inbox and requires denial on the control directory. Exit 93 reports identity disagreement before file access; exit zero requires the expected identity and the negative control. An optional repeat with a requested context is evidence only for the context actually printed.

```sh
systemd-run --wait --pipe --collect --property="User=$PROBE_SERVICE" --property="Group=$(id -gn "$PROBE_SERVICE")" --property=SupplementaryGroups= --property=CapabilityBoundingSet= --property=NoNewPrivileges=yes --property=UMask=0077 /bin/sh -eu -c 'actual_uid=$(id -u); actual_gid=$(id -g); printf "identity name=%s database_uid=%s manager_uid=%s database_gid=%s manager_gid=%s\n" "$4" "$2" "$actual_uid" "$3" "$actual_gid"; test "$actual_uid" = "$2" && test "$actual_gid" = "$3" || exit 93; id; tr -d "\000" < /proc/self/attr/current; cat "$1/outbox/source"; printf "reply\n" > "$1/outbox/reply"; printf "published\n" > "$1/staging/item"; mv "$1/staging/item" "$1/inbox/item"; if cat "$1/denied/source"; then exit 90; fi' probe "$PROBE_ROOT" "$PROBE_SUID" "$PROBE_SGID" "$PROBE_SERVICE"
```

Supplied M1 result: service uid 2 read outbox, wrote there and in staging, renamed into inbox and was refused the root-owned control directory. Exit 0 and wall 0.04 s in each of ``system_u:system_r:initrc_t:s0`` (manager-selected for the shell) and ``system_u:system_r:unconfined_service_t:s0`` (explicitly requested and entered). The latter was also manager-selected for the ordinary program used to print identity; that identity reading alone is not a mail-access probe for the final executable. No special process domain or policy change was needed for the measured operations.

A future access failure leaves that tested arrangement unproved. Compare actual and expected numeric identities, effective groups, ACL masks, labels, context and unit restrictions before attributing it to policy. Keep the transient unit identity and scoped diagnostics; an absent AVC does not identify a future failure's cause. Do not replace a failing unprivileged service with root. Leave the disposable tree for M2 and M3, then clean it up even after failure.

### M2: confined writer and published read grant · `sec:publictools:node-mail-measure-account`

In that account's existing confined login, set ``PROBE_ROOT`` and ``PROBE_UID`` to the path and expected account uid supplied by the administrator. Use the same tree, not a live home. The deciding command records the actual login context, creates a letter under the default ACL and proves denial of service-private staging. A success in an administrator's context is not this measurement.

```sh
sh -eu -c 'id; test "$(id -u)" = "$2" || exit 94; tr -d "\000" < /proc/self/attr/current; umask 077; printf "account probe\n" > "$1/outbox/from-account"; getfacl -n "$1/outbox/from-account"; if ls "$1/staging"; then exit 91; fi' probe "$PROBE_ROOT" "$PROBE_UID"
```

Supplied M2 result: in ``staff_u:staff_r:staff_t:s0-s0:c0.c1023`` as the account's uid with ``umask 077``, a new outbox letter inherited ``user:2:r--`` with mask ``r--``, shown mode 640 and label ``staff_u:object_r:mail_spool_t:s0``. Listing staging was refused. The service in ``unconfined_service_t`` read the letter and set a named read-only ACL for the account's uid on its own inbox file, exit 0 and wall 0.05 s. The account read it, could not append, moved it to read history and read it there; owner, ACL entry and label survived the move. Repeat the service-copy operation below when testing another environment.

```sh
systemd-run --wait --pipe --collect --property="User=$PROBE_SERVICE" --property="Group=$(id -gn "$PROBE_SERVICE")" --property=SupplementaryGroups= --property=CapabilityBoundingSet= --property=NoNewPrivileges=yes --property=UMask=0077 /bin/sh -eu -c 'actual_uid=$(id -u); actual_gid=$(id -g); printf "identity name=%s database_uid=%s manager_uid=%s database_gid=%s manager_gid=%s\n" "$4" "$2" "$actual_uid" "$3" "$actual_gid"; test "$actual_uid" = "$2" && test "$actual_gid" = "$3" || exit 93; id; tr -d "\000" < /proc/self/attr/current; cat "$1/outbox/from-account"; setfacl -m "u:$5:r--,g::---,m::r--,o::---" "$1/inbox/item"; getfacl -n "$1/inbox/item"' probe "$PROBE_ROOT" "$PROBE_SUID" "$PROBE_SGID" "$PROBE_SERVICE" "$PROBE_UID"
```

The adjacent readings found that applying mode 0600 preserved the service entry but emptied its effective mask, and that a service-written outbox file without an account read entry was unreadable by that account. These support explicit read grants and effective-mask verification, not bypass privileges. Finally, in the confined login, repeat the following read, denied-write and history-move command. A failure in a future repetition leaves that arrangement unproved; retain the effective ACL and actual context.

```sh
sh -eu -c 'cat "$1/inbox/item"; if printf "changed\n" >> "$1/inbox/item"; then exit 92; fi; mv "$1/inbox/item" "$1/read/item"; cat "$1/read/item"' probe "$PROBE_ROOT"
```

### M3: hardening preserves the measured access · `sec:publictools:node-mail-measure-hardening`

Supplied M3 result: the M1 operations passed under ``ProtectSystem=strict``, ``ProtectHome=yes``, ``PrivateTmp=yes``, ``PrivateDevices=yes`` and ``ReadWritePaths`` limited to the tree, exit 0 and wall 0.08 s, in the service context reported for the reading. The control directory remained inaccessible; additional observations found homes hidden and a write outside the tree refused. These support the proposed hardening for the measured operations. Repeat below on another environment; the final program must still exercise the unmeasured operations under its actual unit, and no crash guarantee follows from this probe.

```sh
systemd-run --wait --pipe --collect --property="User=$PROBE_SERVICE" --property="Group=$(id -gn "$PROBE_SERVICE")" --property=SupplementaryGroups= --property=CapabilityBoundingSet= --property=NoNewPrivileges=yes --property=UMask=0077 --property=ProtectSystem=strict --property=ProtectHome=yes --property=PrivateTmp=yes --property=PrivateDevices=yes --property="ReadWritePaths=$PROBE_ROOT" /bin/sh -eu -c 'actual_uid=$(id -u); actual_gid=$(id -g); printf "identity name=%s database_uid=%s manager_uid=%s database_gid=%s manager_gid=%s\n" "$4" "$2" "$actual_uid" "$3" "$actual_gid"; test "$actual_uid" = "$2" && test "$actual_gid" = "$3" || exit 93; id; tr -d "\000" < /proc/self/attr/current; cat "$1/outbox/source"; printf "reply\n" > "$1/outbox/reply"; printf "published\n" > "$1/staging/item"; mv "$1/staging/item" "$1/inbox/item"; if cat "$1/denied/source"; then exit 90; fi' probe "$PROBE_ROOT" "$PROBE_SUID" "$PROBE_SGID" "$PROBE_SERVICE"
```

### M4: persistent mapping for a separate spool · `sec:publictools:node-mail-measure-persistence`

The administrator supplied a successful run on 2026-11-29 between 16:04:53 and 16:05:07 UTC on the same enforcing node with ``selinux-policy-44.6-1.fc44``. The procedure remains repeatable on another node or policy version. The supplied image has the required mapping tools and a writable policy store. Use a fresh M1 setup and retain its variables; it gives the tree known ownership and ACLs but hand-applies a label. The first command below restores the installed defaults, removing that hand-applied label, before adding one temporary local mapping for exactly this generated tree. No ``var_spool_t`` access test is needed to choose this arrangement: it deliberately uses the type with measured confined-account access. Do not use the real spool or replace an existing local rule. Keep this administrator shell and the printed path/rule until cleanup; if adding the rule fails, stop and do not delete somebody else's rule.

The measured run used a fixed disposable tree name with an eight-character suffix, captured unit output to a file, added and removed the rule with ``-N``, and compared the local mapping list before and after. Use ``-N`` for both operations: it commits the store and rebuilds file-context files without reloading kernel policy, and the supplied restoration/access readings succeeded in that form. This avoids an unnecessary node-wide reload. Keep the before/after lists outside the tree in the printed evidence directory, including after cleanup; compare them byte-for-byte. A concurrent mapping change makes that comparison inconclusive and is not permission to revert someone else's rule.

```sh
set -eu
PROBE_SUFFIX=${PROBE_ROOT##*.}
case "$PROBE_SUFFIX" in
  ''|*[!a-zA-Z0-9]*) printf 'unexpected probe suffix\n' >&2; exit 1 ;;
esac
test "${#PROBE_SUFFIX}" -eq 8 || exit 1
test "$PROBE_ROOT" = "/var/spool/node-mail-probe.$PROBE_SUFFIX" || exit 1
PROBE_RULE="/var/spool/node-mail-probe[.]$PROBE_SUFFIX(/.*)?"
test "${PROBE_MAPPING_ADDED:-0}" -eq 0 || exit 1
printf 'tree=%s\nrule=%s\n' "$PROBE_ROOT" "$PROBE_RULE"
restorecon -RFv "$PROBE_ROOT"
matchpathcon "$PROBE_ROOT" "$PROBE_ROOT/outbox"
PROBE_EVIDENCE=$(mktemp -d /var/tmp/node-mail-evidence.XXXXXXXX)
printf 'evidence=%s\n' "$PROBE_EVIDENCE"
semanage fcontext -l -C > "$PROBE_EVIDENCE/before"
semanage fcontext -a -N -t mail_spool_t "$PROBE_RULE"
PROBE_MAPPING_ADDED=1
printf 'temporary mapping added: %s\n' "$PROBE_RULE"
```

The deciding relabelling command below restores from persistent policy, verifies the resulting labels and requires the mailbox root and outbox to have ``mail_spool_t``. It runs twice so the second pass reads an already restored tree. Exit zero establishes that this local rule restores the wanted type; any failure leaves persistent labelling unproved and calls for cleanup of the temporary rule, not a broad relabel of the spool parent. Then repeat the M1 default-context command and M2 exchange against this restored tree before cleanup: both must still succeed, including the negative controls. This distinguishes a stored mapping from both a hand-applied label and a working access arrangement.

```sh
sh -eu -c 'for pass in 1 2; do restorecon -RFv "$1"; matchpathcon -V "$1" "$1/outbox" "$1/staging" "$1/inbox"; for path in "$1" "$1/outbox"; do case "$(stat -c %C "$path")" in *:mail_spool_t:*) ;; *) exit 95 ;; esac; done; done' probe "$PROBE_ROOT"
```

Supplied M4 result: restoring the hand-labelled tree returned it to ``var_spool_t``, matching the installed default. Adding one local rule exited 0 in 1 s; the local list grew from 6 lines to 7. The first restoration relabelled eight objects to ``mail_spool_t`` and verified the root, outbox, staging and inbox; the second changed nothing and verified the same four. Service access in ``system_u:system_r:initrc_t:s0`` printed database and manager uid 2 and gid 2, passed the four operations and denied the control, exit 0 in 0.05 s; its two new files inherited ``mail_spool_t``. In the confined login the account created a letter with the effective service read grant, could not list staging, and read, failed to append to, moved and reread the service's copy. The service copy-grant operation exited 0 in 0.05 s. Deleting the rule exited 0 in 1 s; the local list equalled the before-list byte-for-byte, the tree returned to ``var_spool_t`` and was removed. These are supplied probe walls, not delivery costs.

This reading does not show survival across a system or policy update, a whole-filesystem relabel, access to state, runtime or configuration paths, or the final-program operations listed above. Those remain deployment/build evidence; no wider guarantee follows from one local mapping rehearsal.

Successful restoration and access support one equivalent deployment mapping restricted to the proposed dedicated spool subtree. They do not select a custom process domain, prove the state/runtime paths or authorize deployment. For the alternative under the policy's traditional mail location, first read that location's real path, ownership, package/service use and cleanup rules to establish that the proposed subtree will not interfere with another mail system; expected labels alone cannot decide that.

When all readings and their outputs have been retained outside the probe, stop any still-running probe unit before cleanup. M1–M3 create no persistent unit, account or label mapping; M4 adds exactly the temporary rule recorded above. Remove that rule only if its addition succeeded, restore and verify the installed default labels, then remove only the generated tree. A failed rule removal, relabelling or list comparison stops cleanup for diagnosis before the tree is removed, rather than being hidden; after a differing comparison the rule is already gone and the tree remains until the difference has been read. No other local mapping is modified. If the probe shell has ended after M4 printed its ``temporary mapping added`` line, start a new root shell, set ``PROBE_ROOT``, ``PROBE_RULE`` and ``PROBE_EVIDENCE`` to the printed values and ``PROBE_MAPPING_ADDED=1``, and then run the block below; with ``PROBE_ROOT`` set but without ``PROBE_MAPPING_ADDED=1`` the block removes the tree and leaves the rule installed.

```sh
set -eu
if test "${PROBE_MAPPING_ADDED:-0}" -eq 1; then
  semanage fcontext -d -N "$PROBE_RULE"
  PROBE_MAPPING_ADDED=0
  restorecon -RFv "$PROBE_ROOT"
  matchpathcon -V "$PROBE_ROOT" "$PROBE_ROOT/outbox"
fi
if test -n "${PROBE_EVIDENCE:-}"; then
  semanage fcontext -l -C > "$PROBE_EVIDENCE/after"
  cmp "$PROBE_EVIDENCE/before" "$PROBE_EVIDENCE/after"
fi
case "$PROBE_ROOT" in
  /var/spool/node-mail-probe.*) test -d "$PROBE_ROOT" && rm -rf -- "$PROBE_ROOT" ;;
  *) printf 'unexpected probe root; not removing\n' >&2; exit 1 ;;
esac
```

### M5: protected evidence on a published inode · `sec:publictools:node-mail-measure-file-evidence`

Supplied reading on 2026-11-29, 21:13:28Z–21:13:31Z: one enforcing node, ``selinux-policy-44.6-1.fc44.noarch``, kernel ``7.2.11-300.fc45.x86_64``, xfs and ``fs.protected_hardlinks=1``. A disposable section-3 layout, including sent, was hand-labelled ``mail_spool_t``. The service stand-in resolved to uid 2 in database and manager; the unit printed uid 2, gid 2 and ``system_u:system_r:unconfined_service_t:s0``, with no capabilities or supplementary groups, ``NoNewPrivileges``, ``ProtectSystem=strict``, ``ProtectHome``, ``PrivateTmp``, ``PrivateDevices`` and only the probe tree writable. The receiving account ran in its own confined login, uid 2004 in ``staff_u:staff_r:staff_t:s0-s0:c0.c1023``. These numeric identities describe this reading, not deployment allocations.

The service wrote mode-0600 private files, set a ``user.`` attribute through each open descriptor, synced, granted account read access and renamed them into inbox. Its unit exited 0. Both service and account printed each complete value's length and the first sixteen hexadecimal digits of its SHA-256, as compared below; these prefixes are diagnostic comparisons of probe values, not the full payload binding of section 5. Attribute plus sync timings are individual probe timings, not delivery costs. The 66-byte value survived a service mode/ACL change. A separate sent copy carried a sent-role probe value; a service-owned refusal in outbox had no evidence attribute. The measured name was ``user.superloop.node-mail.delivery`` and the values were probe data, not the design's canonical JSON; this establishes the stated storage and custody operations, not parser acceptance.

|Attribute bytes|Service and account SHA-256 prefix|Attribute plus sync|
|---------------|----------------------------------|-------------------|
|66|``0d8958de5824468c``|0.41 ms|
|1,024|``9b6ce55f379e9771``|0.34 ms|
|3,072|``0bcbbc9b893a7d9c``|0.36 ms|
|66, replacement probe|``3ef6dcc4099a1cfe``|0.22 ms|

|Receiving account's attempt|Supplied result|
|---------------------------|---------------|
|Read bytes and each attribute|Allowed; complete lengths and matching prefixes printed on both sides.|
|Change or remove the attribute; add another ``user.`` attribute|Each refused, errno 13.|
|Open for writing; truncate|Each refused, errno 13.|
|Set the attribute through a read descriptor; reopen its ``/proc`` descriptor path for writing|Each refused, errno 13.|
|Change mode; change owner to itself; hard-link into its own directory|Each refused, errno 1.|
|Change ACL|Refused, exit 1.|
|Rename into read under another sender's name|Allowed; uid 2, bytes and 66-byte attribute unchanged.|
|Copy normally; copy preserving attributes|Allowed; both account-owned. The preserving copy carried the attribute; the ordinary copy did not.|
|Create its own inbox file with the identical 66-byte attribute value|Allowed; identical value, account-owned file.|
|Rename its own file with that value over a delivered file|Allowed; resulting file account-owned.|
|Move a delivered file into outbox|Allowed; still uid 2. Admission refusal of a service-owned submission follows the library code and was not exercised by this probe.|
|Read the sent copy's attribute; change it|Read allowed; change refused, errno 13.|
|Move the sent copy into inbox|Allowed; service owner and sent-role attribute retained.|
|Move the service-owned refusal into inbox; set evidence on it|Move allowed, attribute absent; setting refused, errno 13.|
|Remove a delivered letter|Allowed.|

Repeat with a fresh disposable M1 setup and its printed path and expected identities. Add the sent directory as below. The recipe uses the design's attribute name and opaque probe values of the measured lengths; their printed prefixes will differ from the supplied values, but must agree between the service and account readings. Record the environment and ``fs.protected_hardlinks`` without changing it. Its value of 1 explains the measured hard-link refusal; the design does not require that refusal, since an allowed hard link names the same genuine inode and confers no new role or delivery. A failed expected access or custody check leaves the arrangement unproved and calls for diagnosis, not relaxed verification.

```sh
mkdir "$PROBE_ROOT/sent"
chown "$PROBE_SUID" "$PROBE_ROOT/sent"
chmod 0700 "$PROBE_ROOT/sent"
setfacl -m "u:$PROBE_UID:rwx,m::rwx" "$PROBE_ROOT/sent"
chcon -t "$PROBE_TYPE" "$PROBE_ROOT/sent"
printf 'account_uid=%s service_uid=%s service_gid=%s\n' "$PROBE_UID" "$PROBE_SUID" "$PROBE_SGID"
sysctl fs.protected_hardlinks
systemd-run --wait --pipe --collect --property="User=$PROBE_SERVICE" --property="Group=$(id -gn "$PROBE_SERVICE")" --property=SupplementaryGroups= --property=CapabilityBoundingSet= --property=NoNewPrivileges=yes --property=UMask=0077 --property=ProtectSystem=strict --property=ProtectHome=yes --property=PrivateTmp=yes --property=PrivateDevices=yes --property="ReadWritePaths=$PROBE_ROOT" python3 - "$PROBE_ROOT" "$PROBE_SUID" "$PROBE_SGID" "$PROBE_SERVICE" "$PROBE_UID" <<'PY'
import hashlib, os, subprocess, sys
root, expected_uid, expected_gid, name, reader = sys.argv[1:]
print('identity', name, 'database', expected_uid, expected_gid, 'manager', os.getuid(), os.getgid(), flush=True)
assert (os.getuid(), os.getgid()) == (int(expected_uid), int(expected_gid))
print(open('/proc/self/attr/current').read(), flush=True)
key = 'user.superloop.node-mail'
values = [('evidence-' + str(n), b'E' * n, 'inbox') for n in (66, 1024, 3072)]
values += [('replace', b'R' * 66, 'inbox'), ('sent-copy', b'role=sent', 'sent')]
for basename, value, destination in values:
    path = root + '/staging/' + basename
    fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_RDWR, 0o600)
    os.write(fd, b'payload\n')
    os.setxattr(fd, key, value)
    assert os.getxattr(fd, key) == value
    subprocess.run(['setfacl', '-m', 'u:' + reader + ':r--,g::---,m::r--,o::---', path], check=True)
    os.fsync(fd)
    os.rename(path, root + '/' + destination + '/' + basename)
    readback = os.getxattr(fd, key)
    assert readback == value
    print(basename, 'bytes', len(readback), 'sha16', hashlib.sha256(readback).hexdigest()[:16], 'owner', os.fstat(fd).st_uid, flush=True)
    os.close(fd)
path = root + '/outbox/refusal-probe'
fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_RDWR, 0o600)
os.write(fd, b'not a delivery\n')
subprocess.run(['setfacl', '-m', 'u:' + reader + ':r--,g::---,m::r--,o::---', path], check=True)
os.fsync(fd)
os.close(fd)
PY
```

In the account's own confined login, set ``PROBE_ROOT``, ``PROBE_UID`` and ``PROBE_SUID`` to the printed values. Run the account command, compare every printed length and prefix with the service output, and retain both outputs. This guard checks the actual account uid before any file operation; the service command independently checks its uid and gid. The recipe asserts the complete known probe values as well as printing the comparisons.

```sh
python3 - "$PROBE_ROOT" "$PROBE_UID" "$PROBE_SUID" <<'PY'
import hashlib, os, subprocess, sys
root, account, service = sys.argv[1:]
assert os.getuid() == int(account)
print('account', os.getuid(), open('/proc/self/attr/current').read(), flush=True)
key = 'user.superloop.node-mail'
def show(path, expected):
    fd = os.open(path, os.O_RDONLY)
    try:
        value = os.getxattr(fd, key)
        assert value == expected and os.fstat(fd).st_uid == int(service)
        print(path.rsplit('/', 1)[-1], 'bytes', len(value), 'sha16', hashlib.sha256(value).hexdigest()[:16], 'owner', os.fstat(fd).st_uid, flush=True)
    finally:
        os.close(fd)
for size in (66, 1024, 3072):
    show(root + '/inbox/evidence-' + str(size), b'E' * size)
show(root + '/inbox/replace', b'R' * 66)
show(root + '/sent/sent-copy', b'role=sent')
path = root + '/inbox/evidence-66'
fd = os.open(path, os.O_RDONLY)
value = os.getxattr(fd, key)
assert os.read(fd, 64) == b'payload\n'
def denied(label, operation):
    try:
        result = operation()
    except OSError as error:
        print(label, 'refused', error.errno, flush=True)
    else:
        if label in ('write-open', 'proc-write-open'): os.close(result)
        raise AssertionError(label + ' unexpectedly allowed')
denied('change', lambda: os.setxattr(path, key, b'forged'))
denied('remove', lambda: os.removexattr(path, key))
denied('add', lambda: os.setxattr(path, 'user.other', b'forged'))
denied('read-descriptor set', lambda: os.setxattr(fd, key, b'forged'))
denied('write-open', lambda: os.open(path, os.O_WRONLY))
denied('proc-write-open', lambda: os.open('/proc/self/fd/' + str(fd), os.O_WRONLY))
denied('truncate', lambda: os.truncate(path, 0))
denied('chmod', lambda: os.chmod(path, 0o600))
denied('chown', lambda: os.chown(path, os.getuid(), -1))
assert subprocess.run(['setfacl', '-m', 'u::rw-', path]).returncode != 0
hardlinks = int(open('/proc/sys/fs/protected_hardlinks').read())
print('fs.protected_hardlinks', hardlinks, flush=True)
linked = root + '/read/linked'
if hardlinks == 1:
    denied('hard-link', lambda: os.link(path, linked))
else:
    try:
        os.link(path, linked)
    except OSError as error:
        print('hard-link refused by this arrangement', error.errno, flush=True)
    else:
        assert os.stat(linked).st_ino == os.fstat(fd).st_ino and os.stat(linked).st_dev == os.fstat(fd).st_dev
        show(linked, value)
        os.unlink(linked)
renamed = root + '/read/another-sender.letter'
os.rename(path, renamed)
assert os.fstat(fd).st_uid == int(service) and os.getxattr(fd, key) == value
os.lseek(fd, 0, os.SEEK_SET)
assert os.read(fd, 64) == b'payload\n'
os.close(fd)
show(renamed, value)
for args, target in (([], 'plain-copy'), (['-a'], 'preserving-copy')):
    copy = root + '/read/' + target
    subprocess.run(['cp'] + args + [renamed, copy], check=True)
    assert os.stat(copy).st_uid == os.getuid()
    print(target, 'owner', os.stat(copy).st_uid, 'attributes', os.listxattr(copy), flush=True)
forged = root + '/inbox/forged'
with open(forged, 'xb') as file:
    file.write(b'payload\n')
    os.setxattr(file.fileno(), key, value)
    assert os.fstat(file.fileno()).st_uid == os.getuid() and os.getxattr(file.fileno(), key) == value
print('forged', 'bytes', len(value), 'sha16', hashlib.sha256(value).hexdigest()[:16], 'owner', os.stat(forged).st_uid, flush=True)
os.rename(forged, root + '/inbox/replace')
assert os.stat(root + '/inbox/replace').st_uid == os.getuid()
os.rename(root + '/inbox/evidence-3072', root + '/outbox/moved.probe.letter')
show(root + '/outbox/moved.probe.letter', b'E' * 3072)
denied('sent change', lambda: os.setxattr(root + '/sent/sent-copy', key, b'role=inbox'))
os.rename(root + '/sent/sent-copy', root + '/inbox/from-sent')
show(root + '/inbox/from-sent', b'role=sent')
refusal = root + '/inbox/moved-refusal'
os.rename(root + '/outbox/refusal-probe', refusal)
assert key not in os.listxattr(refusal) and os.stat(refusal).st_uid == int(service)
denied('refusal evidence', lambda: os.setxattr(refusal, key, value))
os.unlink(renamed)
print('rename, copies, replacement, outbox, sent, refusal and removal checked', flush=True)
PY
```

After retaining the outputs, the administrator removes only this fresh probe tree using the M1–M3 cleanup, after any transient unit ends; M5 creates no persistent mapping or account. The supplied reading did not test a cross-filesystem move, backup/restore, quotas, power loss, another node or policy, or a value above 3,072 bytes. It did not execute service admission or restoration. The repeated custody operations establish neither power-loss durability nor correctness of the eventual parser, transaction or verifier; those remain build/deployment evidence.

## 8. Build evidence and decisions left · `sec:publictools:node-mail-tests-and-decisions`

The minimal build suite exercises the adopted properties through the design's six distinctions: **registered source versus claimed sender**, including same-uid processes, local insertion and name/uid reuse; **participants versus unrelated accounts**, including ACL masks, published copies and mandatory-policy access; **exact payload versus transformation**, including empty, binary and boundary-size letters and literal right-parsed names; **refusal versus delivery**, including malformed policy, revoked grants, missing endpoints and unreadable outboxes; **one account's excess demand versus other admissions**, including a recipient that leaves letters unread past the history interval and no accepted-byte eviction; and **one resolved delivery versus loss or duplication**, interrupting each shared publication/recovery boundary and moving inbox entries before recovery. Also prove that a database/manager identity mismatch refuses activation before access grants, and that configuration replacement is serialized with acceptance so no partly replaced or revoked snapshot authorizes a transaction. In the third slice, test evidence installation and read-back before each publication boundary, recovery of missing or conflicting private evidence, attribute-free restoration, separate self-mail roles, full-bound escaped names, altered or missing evidence, forged account-owned copies, filename changes and verification after journal compaction. Keep these operations out of the registration parser slice. Separately prove that receipt and presence hints execute no task. Extend the existing journal, publication and service fixtures rather than mirror the implementation in a new checker. Full load studies, notification variants and automated legacy migration wait for their corresponding decisions.

|Decision|Disposition and responsible party|
|--------|---------------------------------|
|Adopted service properties and recipient-policy selection|The six invariants govern nodes providing the service (`[ORCHESTRATION-spec:nodemail:node-mail-system]`). The node owner explicitly selects the policy value under (`[ORCHESTRATION-rule:nodemail:recipient-policy]`), and the administrator records it in the registration file; this design recommends all-to-all explicitly configured, with no silent default. Adoption approves no deployment.|
|Program shape, external root, ACL adapter, protected file evidence and snapshot model|Engineering recommendations in this record implement the adopted contract and remain subject to access and acceptance evidence.|
|Registration file maintenance and filesystem provisioning|Node administrator, including complete account lifetime coordination and deployment readiness. The administrator maintains directed grants; who authorizes them follows the selected policy, not the maintainer's convenience.|
|Default process context and persistent spool label|Use the manager's ordinary transition and the installed policy; no special domain or policy amendment is justified by these readings. The supplied local-mapping rehearsal passed on one policy version; the administrator verifies it on deployment and verifies final-unit access.|
|Resource allocations and admission limits|Operations supplies them from measured capacity; engineering validates and accounts them. A choice that limits who can continue sending needs an explicit policy, not an accidental consequence of exhaustion.|
|Retention that would permanently delete possibly unique correspondence|Owner decision (`[ORCHESTRATION-rule:dispatch:host-removal-authority]`), (`[ORCHESTRATION-rule:dispatch:owner-desk-boundary]`); engineering accounts it. No drop-on-overload rule.|
|Literal filename interface, immutable-copy ACLs, local verification and notification details|Filename spelling is specified in section 1, with no required helper. Section 5 fixes protected evidence and local verification; their implementation and richer notification remain engineering, tested at their boundaries. No separate mail channel or host relay.|
|Limits and durability declarations|Section 3 fixes the serialized fields and inheritance; operations supplies capacities, engineering computes reservation headroom, and the administrator establishes the two storage claims. No field substitutes for durability evidence.|
|Filesystem durability and quotas|Administrator establishes the storage contract; engineering verifies required operations and recovery. Node-wide exhaustion is not concealed by the fairness claim.|

The registration slice's basic confidence is narrower than full delivery acceptance: test ordinary, dotted and unusual literal names, exact right-side parsing, invalid suffixes/slugs/calendar instants and complete-name boundaries; complete TOML parsing, default/override equivalence, unknown fields, duplicate identities and directed edges; overflow, insufficient shares, the additional-account totals failure and limits below live liabilities; omission of an active row, generation rollback, reuse, ledger-loss refusal, a new lifetime refused an existing mailbox root and a reused uid refused while a retained root still grants it; and snapshot/database changes between resolution and simulated acceptance. Exercise recoverable ledger/configuration installation boundaries without enabling delivery. Assert useful field/account diagnostics without payload disclosure and unchanged host parsing. Node-record binding and cross-language journal tests belong to the slice that persists them, including plain names valid in both languages. No load benchmark, helper or second validation framework is needed to establish these boundaries.

The first buildable slices are ordered by dependency, each independently reviewable and retaining host behaviour wherever it does not introduce a node path:

1. Make address domain, endpoint/custody adapter and record validation explicit in the mail library, keeping the host path and its tests unchanged. No node service is exposed by this slice.
2. Add the node registration parser and resolver, with exact account/lifetime bindings, explicit recipient policy, limits and durability schema validation, and snapshot replacement serialized with admission. Test their refusals without enabling delivery.
3. Carry node ACL endpoints and protected per-copy evidence through the shared transaction, including distinct role inodes, pre-publication sync, refusal, attribute-free source restoration and resource reservations. Exercise interruption/recovery and custody through the existing fixtures; do not expose a partially safe node service.
4. Add the node entry and local descriptor-based file verification to ``superloop-mail`` in package ``superloop``, delegating to the ``loop-home`` library; no answering verification service is needed. Keep host entry semantics and steering separate, and test the complete node path before the unit enables it.
5. Add administrator provisioning and the system unit, then verify persistent labels, actual identity/transition, hardening and the unmeasured final-program operations on the deployment node. Only this complete acceptance supports enabling service.

A unit that merely moves files is not a smaller delivery implementation satisfying (`[ORCHESTRATION-inv:nodemail:account-provenance]`) and the design's recovery obligations. This record supplies the ordered implementation design under the adopted contract. The supplied access and mapping readings support those engineering slices but do not authorize deployment or activation; enabling service requires the complete acceptance in the final slice.
