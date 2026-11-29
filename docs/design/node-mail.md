# Mail among compute-node accounts · `rec:publictools:node-mail-design`

This is a design record, not an adopted contract, implementation or activation approval. It serves account holders exchanging local correspondence and administrators registering accounts and repairing delivery. It uses account names as mailbox addresses, ACL access for the service, a registration file under the node's system configuration directory and a systemd system service. Its engineering choices work under the adopted node-mail contract and require the access and acceptance evidence described below. Nothing relays between a host and a node or between nodes.

The six properties are adopted in (`[ORCHESTRATION-inv:nodemail:node-local]`), (`[ORCHESTRATION-inv:nodemail:account-provenance]`), (`[ORCHESTRATION-inv:nodemail:data-only]`), (`[ORCHESTRATION-inv:nodemail:private-correspondence]`), (`[ORCHESTRATION-inv:nodemail:opaque-delivery]`) and (`[ORCHESTRATION-inv:nodemail:resource-fairness]`). They bind a node providing the service; adoption requires no estate to provide one and approves no deployment (`[ORCHESTRATION-sec:nodemail:service-scope]`). This record develops their engineering design under (`[ORCHESTRATION-prin:oper:concept-before-constraints]`) and (`[ORCHESTRATION-prin:oper:tools-come-last]`). An account is a system identity, not an attestation of the person or process using it. Receipt supplies information, never task authority; a recipient may act on that information under its own authority.

An account holder should see a submitted letter, a verifiable delivery or a refusal beside the submission with a useful reason. An administrator should see which registration or access boundary prevents operation, without letter bodies in diagnostics. Configuration failure is not an empty registry and a failed read is not successful delivery. These choices apply (`prin:publictools:well-made-and-good-to-use`) to failure as well as success.

## 1. Reuse the transaction machinery, separate the node entry · `sec:publictools:node-mail-reuse`

The source basis is tools commit ``2b23856201f18de1e61de77b38a2f9ce4f9cfd18``. The existing executable cannot serve this node by substituting a configuration file. Its present host contract remains (`[ORCHESTRATION-spec:mail:superloop-mail-system]`); the following is a proposed node adaptation, not a claim of installed support.

|Source under ``packages/loop-home/src/mail/``|What is tied to the host|What the node design retains or adapts|
|-------------------------------------------|------------------------|--------------------------------------|
|``entry_anchors.rs``, ``command.rs``|Entry pins host configuration, enters a subordinate-identity namespace, reads host allocations and drops to a reserved uid with mailbox groups.|A node entry runs directly as the system service account. Retain descriptor custody and explicit durability checks; do not create a host namespace or manufacture loop rows.|
|``directory.rs``, ``configuration.rs``, ``names.rs``|Host registry plus per-loop worker files; loop/worker addresses, worker retirement and directed worker grants; configuration freshness at acceptance.|Supply one node snapshot, system-account lifetime bindings and the selected node recipient policy. Preserve validation and freshness before acceptance.|
|``provision.rs``, ``worker_provision.rs``, ``acl.rs``|Subordinate allocation, loop-private ancestors and exact host ACL forms. Some transport directories reject extended ACLs entirely.|Node administration provisions system identities and the ACL layout below. Node custody checks are explicit and do not relax host checks.|
|``publication.rs``, ``refusal.rs``|Endpoint constructors use loop roots, actor groups and group-based read grants; temporary files and sidecars use group changes.|Generalize the endpoint/custody adapter, including file publication and refusal permissions. Node publication uses named ACLs, not membership in every account's group. Keep the preparation, no-overwrite publication, witness, restoration and sync logic once.|
|``journal.rs``, ``instant.rs``, ``store.rs``|Records currently validate host addresses and retain registry/configuration digests.|Keep phases, watermark, checksums, exclusive writer, reservations and recovery. Give record validation an explicit address domain and retain node snapshot and lifetime bindings; never reinterpret host history as node history.|
|``service.rs``, ``notify.rs``, ``retry.rs``|Inventory and admission call host resolution; sender round-robin exists but shared staging accounting does not supply per-account storage fairness.|Retain the delivery loop, change hints, bounded retries and common scheduling machinery behind the node resolver. Add account resource accounting to that owner, not a second queue service.|
|``configuration_store.rs``|Configuration replacement is serialized against acceptance, but storage custody and entry assume the owning loop.|Retain serialization between a complete snapshot replacement and admission decisions; supply node administrator/service custody rather than invoking the loop entry.|
|``worker_anchors.rs``, ``birth.rs``|Host worker birth and retirement bind loop configuration, subordinate allocation and descriptor bundles.|Keep host lifecycle entry separate. Node registration binds real system-account lifetimes and its own provisioned endpoints.|
|``steering.rs``, ``reply_entry.rs``|Verified correspondence enters the host worker/own-loop steering and reply-session contracts.|Reuse only delivery-evidence primitives behind node verification; no node receipt invokes steering or a reply session.|
|``migration.rs`` and ``migration_*.rs``|Host migration inventories, holds and relocates loop correspondence under its existing layout and custody.|Do not apply this migration to node accounts. Keep hand-carried history separate; any later import needs its own provenance and disposition design.|

The recommended shape is an explicit node entry of ``superloop-mail``, built by package ``superloop`` at ``packages/superloop/src/bin/superloop-mail.rs``, over shared delivery and recovery code in the ``loop-home`` mail library. The executable already delegates its host entry to that library; the proposed node entry would select a separate domain there, not a second transaction implementation. A separate executable would still need the same adapters and would add packaging and entry maintenance; a second configuration alone would disguise incompatible identity and permission assumptions. The adaptation is more than an entry switch: address validation, endpoint custody, published ACLs and record validation must become explicit domain boundaries. A common transaction routine consumes validated endpoints and admission decisions, not an unchecked configurable path. The host domain keeps its existing grammar and grants. No new general transport framework or copied journal is proposed.

The node address is exactly the registered system account name (`[ORCHESTRATION-def:nodemail:address]`), without case folding, truncation, a loop prefix or a synthetic alias. A hyphen already passes the host identity grammar; an underscore, dot or other valid system-name character may not. The node resolver therefore checks exact membership in the validated account snapshot and the local user database, rather than calling the host ``Address::parse``. Names must be losslessly representable as a single filesystem component, distinct from dot and dot-dot and within the filesystem's complete-name limit; unsupported registrations fail before activation with the exact name and reason, not a replacement address. The existing dot-separated outgoing filename grammar cannot simply be reused for names containing dots. Recommend reversible encoding of the recipient component in the submission filename, with its decoded value exactly equal to the account name; the encoding is a transport spelling, not another address. The precise encoding and user-facing submission helper are deferred to interface design and its round-trip tests. Shell commands never interpolate an address as executable text.

## 2. Mailbox placement and supplied access evidence · `sec:publictools:node-mail-placement`

Recommend ``/var/spool/superloop-node-mail/accounts/ACCOUNT`` as each mailbox root, outside all homes. Its five user-facing children would be ``draft``, ``outbox``, ``inbox``, ``sent`` and ``read``. Protected staging would be a sibling tree outside account-controlled directories on the same filesystem; records would stand separately under ``/var/lib/superloop-node-mail``. These are proposed generic layout names, not an instance path or an installed arrangement. The node administrator owns stable ancestors; the service receives only the traversal and mailbox access it needs. No shared user group is introduced. This follows (`[ORCHESTRATION-inv:nodemail:node-local]`) and (`[ORCHESTRATION-inv:nodemail:private-correspondence]`).

Supplied observations at 15:20 UTC on 2026-11-29 used a confined account and disposable probe directories on one enforcing node. The administrator read ``selinux-policy-44.6-1.fc44`` at 15:47 UTC, not at 15:20; no intervening change was known, but the earlier policy version was not measured. That account could write an owned outside-home directory labelled ``mail_spool_t`` but not the same arrangement labelled ``var_lib_t``; it also wrote inside its home under ``user_home_t``. A default service ACL propagated to a newly created letter. Adding a service search ACL to a private home changed its displayed mode from 0700 to 0710: the group-position bits represented the ACL mask, not a grant to the owning group. A reader that insists on exactly 0700 would nevertheless reject it. The unit access, confined-account exchange and hardening readings in section 7 succeeded with matching numeric identities; they establish the stated operations on this node with the policy version read for those later runs, not a complete production service.

Home placement keeps correspondence with the account but needs traversal ACLs on private ancestors and reconciliation with exact-mode home checks. An external root leaves those homes untouched and lets the unit hide them entirely, at the cost of a separate backup/cleanup domain and a persistent label both account and service can use. The supplied service probes succeeded with ACLs and the manager's default context; no special service domain or policy change was needed. An administrator-shell read alone is still not service-unit acceptance evidence: compare actual numeric identities and test the manager-started process. A matching account name in two commands is insufficient. In a measured resolver mismatch, the user database and ACL tools resolved a system name to uid 99, while the manager started it as uid 65534, which had no ACL grant; the refusal was discretionary. With a different existing no-login service identity, both resolved to uid 2 and the required operations succeeded.

Additional read-only observations supplied on 2026-11-29 for the same policy version found ``semanage``, ``restorecon``, ``matchpathcon`` and ``setfiles`` available, but no ``sesearch``. The installed policy maps ``/var/spool/mail`` and its descendants, and paths below ``/var/mail``, to ``mail_spool_t``; the proposed separately named spool and its descendants map to ``var_spool_t``. One state directory under ``/var/lib``, one runtime directory under ``/run``, one file under ``/etc`` and one program under ``/usr/local/bin`` map respectively to ``var_lib_t``, ``var_run_t``, ``etc_t`` and ``bin_t``; other paths of those trees were not read. A local mappings file exists and the policy store is writable. These are expected-label readings, not access tests. Confined-account write access under ``var_spool_t`` and the image's other uses of the traditional mail directory were not read.

Keep the separately named spool and recommend one local persistent ``mail_spool_t`` mapping for its subtree, including its protected staging. It preserves the service's separate storage and cleanup boundary while using the label with measured account access; its cost is one mapping to maintain with deployment. This choice does not depend on a new ``var_spool_t`` write probe. Placing the tree under the traditional mail location could avoid that mapping, but first requires reading its ownership, symlink resolution, other mail software and cleanup uses to establish that a dedicated subtree is available without interference. Do not label the entire spool parent or unrelated mail. Leave state, runtime, configuration and executable paths on their installed defaults unless the final unit's operations show a concrete need otherwise.

## 3. Registration, recipient policy and provisioning · `sec:publictools:node-mail-registration`

Recommend one root-owned TOML file, ``/etc/superloop-node-mail.toml``, writable only by the administrator and readable by the service through a named ACL. The node administrator maintains it and provisions the filesystem; this requires no new account-holder registration authority. A future administrative operation may join validation and provisioning, but this record defines no new command. The configuration describes membership, not a second system-account database. Under directed policy the node administrator maintains the grants in this file; who may authorize a grant follows the selected policy, not the maintainer's convenience.

|Field|Proposed meaning and validation|
|-----|-------------------------------|
|``version``|One exact supported schema version; unknown versions and fields refuse.|
|``recipient_policy``|Required enumeration: ``all-to-all`` or ``directed``. The recommended example selects ``all-to-all`` because the channel carries no steering authority. Missing or invalid values refuse; there is no silent permissive default. The node owner explicitly selects the policy under (`[ORCHESTRATION-rule:nodemail:recipient-policy]`); adoption of that rule does not select a value for every node.|
|``allow``|Directed pairs of exact registered account names. Required in directed mode, with an empty list allowing no pairs; omitted or empty in all-to-all mode. Duplicates and unknown endpoints refuse. Self-mail follows the same selected policy.|
|``accounts``|Rows with exact ``name``, numeric ``uid``, administrator-assigned nonreused ``generation`` and ``state`` (active or retired), plus the resource allocations below. Active names and uids are unique and must match the local account database. Reject the service identity itself and alias rows sharing an active uid.|
|``limits``|Explicit global and account admission allocations for record bytes, service-held payload bytes and pending transaction count, plus recipient backlog allocations and recovery headroom; durability declarations are separate storage claims. No measured capacity or safe numeric allocation is invented here.|

The exact serialized forms of ``limits`` and the durability declarations are open engineering decisions for the registration slice, not a complete schema in this record. Limits must distinguish global caps, account reservations, recipient backlog bounds and recovery headroom, with explicit byte/count units and checked totals; operations supplies the numbers from measured capacity. Durability declarations identify the storage arrangement and the administrator's evidence for the file/directory synchronization and same-filesystem publication assumptions used by recovery. Engineering defines their fields and validation; the administrator establishes their truth on the deployed storage. A declaration alone proves no durability, and missing or unsupported claims refuse activation.

For example, this registration fragment illustrates exact naming and the recommended explicit recipient policy. It is not a complete installable configuration: the administrator supplies validated resource limits and durability declarations, and the numeric uid must match the registered account. Byte allocations are integer bytes and transaction allocations are integer counts; negative, overflowing or unreserved allocations refuse.

```toml
version = 1
recipient_policy = "all-to-all"
allow = []

[[accounts]]
name = "build-team"
uid = 24001
generation = 1
state = "active"
```

The file is bounded, read through a checked descriptor and parsed as one complete snapshot. Validate ownership, effective permissions, schema, uniqueness, account bindings, all edges and allocation totals before exposing it. Provisioned endpoint availability and custody are checked separately at each admission, so one missing mailbox is not a malformed registry. Replacement is atomic; acceptance rechecks freshness and records the snapshot identity. A malformed or replaced snapshot suspends new acceptance, leaves submissions in place and emits a configuration diagnostic. It does not merge a partly read file with the previous one or silently continue admitting under revoked grants. Already accepted transactions retain their durable bindings and follow recovery; configuration failure never licenses their deletion or reassignment. Missing endpoints receive visible endpoint refusals; startup reports each incomplete registration without pretending that endpoint has activated.

Registration would first reserve a new lifetime binding, verify service identity agreement, create and verify the mailbox and service-only staging, install effective numeric ACLs and the chosen persistent spool mapping, and only then publish the active row. Resolve the dedicated service name through the user database, start an identity-only probe through the manager with the intended ``User`` and ``Group``, and compare its actual uid and primary gid with those resolved values before granting access. On a mismatch, refuse activation and name the service name, the database's expected uid, the manager-started process's actual uid and each resolver; include both gids if they differ. Provision ACLs by number, read them back numerically including their masks, and retain the verified service uid for startup comparison. A name, successful unit launch or printed uid without its expected counterpart is not this check. The root owns the per-account mailbox root so that an account cannot replace the service's pinned child directories. The proposed discretionary layout is:

|Object|Custody and effective access|
|------|----------------------------|
|Shared ancestors and per-account root|Administrator-owned; traversal only as needed, no listing of peer contents and no account write to ancestors. Named search ACLs for the account and service.|
|``draft`` and ``outbox``|Account-owned; account read/write/search, service read/write/search on outbox. Default ACLs on draft and outbox make normally created submitted files readable to the service. Other group and other permissions are empty.|
|``inbox`` and ``sent``|Service-owned directories with account read/write/search ACLs so ordinary moves work. Delivered files remain service-owned with account read-only ACLs; an account's ability to insert or remove a directory entry grants no service provenance.|
|``read``|Account-owned history; delivery files moved here keep their read grants. Account-controlled history is not the journal.|
|Private staging and journal|Service-owned, mode 0700, no account ACL. Accounts cannot destroy publication witnesses merely by deleting a mailbox entry.|
|Refusal sidecar|Service-owned immutable bytes, readable by the submitting account; identified against the submission, not just a reassuring filename.|

A rebuilt node reprovisions mailbox structure and access from its retained registration and the verified system-account bindings, rather than remembered manual folders. Registration can bring back the structure and access; it cannot bring back letters, records or account-lifetime history. Those need their own retained evidence or restoration. A missing lifetime or recovery history is not permission to initialize a reused name as fresh or to declare an uncertain delivery resolved.

The service installs explicit account read grants on every copy it leaves for an account, including refusal sidecars and any service-created source-restoration file; it needs neither account-group membership nor a chown capability. In the supplied reading a service-created outbox file was unreadable to the account despite being inside its own outbox, because the file had no account entry. Preserve the ACL mask when setting modes: another measured file retained ``user:2:r--`` after mode 0600 was applied, but its empty mask made the entry ineffective. Default ACLs alone are insufficient for files explicitly created with restrictive modes or moved from another directory: rename does not reapply inheritance. The user guidance therefore prepares new letters in draft, closes them and moves them to outbox; admission still checks effective service readability and refuses unreadable or changing sources. It does not silently broaden an account's permissions. Repeated provisioning preserves letters, rejects unsafe symlinks or peer grants and never treats mode bits alone as the whole ACL. Mandatory labels, including create and rename transitions, are verified independently.

## 4. System service and access prerequisites · `sec:publictools:node-mail-service`

Recommend a persistent no-login system identity named ``superloop-node-mail`` and a system unit of the same name, with database and manager resolution checked as above. The measured uid 2 is a probe identity, not a proposed production uid or permission to reuse that account. Registration and labels are administrator work; delivery runs as the dedicated identity without supplementary account groups, namespace entry, root or discretionary-access bypass capabilities. A dynamic uid is unsuitable for durable ACL grants and journal custody. The cost is one additional system account whose database and service-manager numbers must remain in agreement. The process watches registered outboxes and configuration, reconciles on startup and retries unfinished transactions; a timer alone would not provide the proposed interactive delivery. Installation would not enable the service before provisioning, persistent labelling and final-unit access are verified.

The proposed unit sets ``User`` and ``Group`` to its own identity, an empty supplementary-group list and capability bounding set, ``NoNewPrivileges=yes``, ``UMask=0077``, ``ProtectSystem=strict``, ``ProtectHome=yes``, ``PrivateTmp=yes`` and ``PrivateDevices=yes``. Only the chosen spool and state roots are writable via ``ReadWritePaths``; a systemd-managed runtime directory would additionally hold the verification socket, reachable by accounts without traversing the private journal. No IP transport is needed; permit only local sockets for verification. Restricting address families is not a substitute for the local-only endpoint resolver. Apply syscall filters or additional namespace restrictions only after the required openat2, ACL xattr, inotify, locking, sync and rename operations are rehearsed; no speculative filter list is part of this design.

Use the service manager's default executable transition, without a required ``SELinuxContext`` override or a new process domain. On the measured policy the default shell context and the explicitly requested service context both permitted the tested operations. Discretionary ACL grants were sufficient within those permitted contexts; this does not make mandatory policy irrelevant or prove every executable enters the same domain. No narrow policy amendment is currently justified. The separately named spool needs the proposed persistent ``mail_spool_t`` mapping; state, runtime, configuration and executable defaults remain subject to final-unit acceptance rather than speculative relabelling. The final program still needs its actual transition, configuration and state access, verification-socket permissions and unmeasured filesystem operations checked. With a failed prerequisite it refuses readiness and identifies the operation and object class without printing payloads. An unavailable outbox uses the administrative diagnostic fallback, not success; the account holder sees the untouched submission and can report its name.

## 5. Delivery evidence and recipient verification · `sec:publictools:node-mail-evidence`

To implement (`[ORCHESTRATION-inv:nodemail:account-provenance]`), this design makes the service's private journal authoritative for delivery attribution. A record binds node-local delivery identity, exact payload length and digest, sender and recipient name/uid/generation, accepted configuration identity, source submission, durable phase and publication witness. Identity comes from the checked registered outbox, not a header or claimed sender. The existing host precedents are (`[ORCHESTRATION-def:mail:records]`), (`[ORCHESTRATION-rule:mail:ownership]`) and (`[ORCHESTRATION-inv:mail:delivery-recovery]`). The package's literal ``spec:loophome:delivery-record-submission-identity`` describes its current representation; this design does not extend that host address schema without a domain distinction.

Do not make the whole journal readable to accounts. Recommend a bounded read-only local verification operation served by the same identity, authenticated by the requesting process's kernel uid. It admits only the caller's own lifetime and inbox/read-history record, opens the registered file through checked descriptors, and compares its bytes, provenance and retained record. It returns a delivery attestation or a distinct unrecorded, altered, pending, retired-lifetime or compacted-history result; it grants no task authority and no peer metadata. Its command and socket protocol remain interface engineering, not a second transport or mail channel. It is necessary new access to the existing journal verification logic: the host steering API assumes a worker and its loop and must not be exposed as general node authority. Bound request size and work so this read path cannot exhaust delivery resources.

Moving a delivered file to read history retains its evidence while the record is retained; a local copy may show matching historical content but is not proof of another delivery. A forged inbox entry, even one with a familiar name, is not attested. Neither signatures nor uid checks resist the trusted administrator, a compromised service, or another process legitimately using the same account. The service and administrator can read plaintext; unrelated accounts cannot. These limits follow (`[ORCHESTRATION-inv:nodemail:account-provenance]`) and (`[ORCHESTRATION-inv:nodemail:private-correspondence]`) rather than promising person-level authentication.

## 6. Lifetime, recovery, resources and transition · `sec:publictools:node-mail-lifecycle`

Retire an account binding before its uid or name is reassigned. New use receives a new generation and a new empty mailbox after old history is secured; old records retain the old tuple and never acquire the new owner. A changed name/uid mapping without retirement refuses new acceptance. An external account administrator can delete and recreate the identical mapping without changing the mail file; the service cannot detect that history from a uid alone. Coordinating account deletion with registration is therefore an administrative prerequisite, not a claimed kernel guarantee. Account renaming follows retirement and fresh registration rather than silently renaming record identities.

Reuse the shared accepted/sent/inbox/complete phases, private witness and durable restoration logic. Before acceptance, refusal leaves the original outgoing letter; after acceptance, temporary uncertainty retains the payload and record until publication or safe restoration is established. A lost recipient does not turn uncertainty into successful delivery or permit resubmission. Same-filesystem protected staging prevents an account removing its mailbox entry from erasing the rename witness; actual filesystem failure remains a recovery fault. Refusal projection, source permissions on restoration, account retirement during recovery and the ACL adapter belong in the same transaction tests. A delivered copy later removed by its recipient is not owed another delivery. The host's precise recovery contract is a precedent to implement deliberately, not evidence that a node adapter is already safe.

For (`[ORCHESTRATION-inv:nodemail:resource-fairness]`), recommend per-account outstanding transaction and byte reservations, charged to the sender for payload copies and journal work, plus recipient backlog admission limits. Include refusal metadata and preparation scratch; reserve the worst case before accepting. Use round-robin admission with a bounded amount of work per account per pass. A full account allocation causes a visible account-capacity refusal, not borrowing another account's reserved share; a full recipient backlog refuses further traffic to that recipient without stopping other recipients. Registration validates that guaranteed active shares and recovery headroom fit the global caps, and refuses an additional registration or a limit reduction that would invalidate outstanding reservations. Numerical limits are capacity choices that operations supplies from the node's measured capacity under (`[ORCHESTRATION-rule:oper:owner-and-operations]`), not inferred from the host constants; a choice that limits who can continue sending needs an explicit policy, and permanent deletion of accepted correspondence stays with the owner as below. Scheduling fairness alone does not establish this storage property.

An unread inbox may pin a record; the design does not evade that pin by erasing accepted correspondence. Retention releases terminal records only when their policy permits, and it leaves compacted history explicitly unverifiable as an individual delivery. Permanent deletion of a possibly unique accepted letter remains an owner decision under (`[ORCHESTRATION-rule:dispatch:host-removal-authority]`) and (`[ORCHESTRATION-rule:dispatch:owner-desk-boundary]`). No expiry-and-drop default is proposed. Ordinary account-written draft/outbox bytes can fill the underlying filesystem outside service admission: an administrator must provide filesystem quota or reserved service storage if stronger isolation is wanted. Otherwise the design claims bounded service consumption, not immunity to node-wide disk exhaustion. Quota placement and notification delivery rates are deferred until the measured filesystem and capacity policy are known.

The initial user interface is ordinary listing, reading and moving within the mailbox, with optional directory watching for a presence hint. No letter body is injected into a session and no receipt starts work. Richer logged-out notifications are deferred because their delivery channel and consent have not been selected. Migration keeps administrator-carried correspondence as separate existing history, not new outbox submissions; import neither invents service provenance nor deletes old copies. The administrator announces readiness, verifies the new empty registration, and stops manual carriage for new submissions at an explicit cutover. Automated history conversion is deferred because it provides no benefit to first delivery and needs a separate disposition policy.

## 7. Measurements for the node administrator · `sec:publictools:node-mail-measurements`

M1–M3 are repeatable procedures with supplied results from one enforcing node on 2026-11-29, policy ``selinux-policy-44.6-1.fc44``. They were run by the node administrator, not by the author of this record. The measured procedure used a fixed disposable tree name instead of ``mktemp``, captured unit output to a file instead of ``--pipe``, tested two M1 contexts, and included the additional M2/M3 observations below. The recipes below remove NUL bytes only from the displayed process-context value. The supplied M1–M3 runs predate these guards: matching identity was established by separate readings in which the user database and a transient service unit started with the stand-in's name both gave uid 2; ``runuser`` was read only for the name that resolved to 99. M4 executed the guards and compared both uid and gid. Each runnable service command retains its own comparison so that it does not rely on an earlier check having passed.

On another node or policy version, use only the administrator's own confined account, a distinct existing no-login service identity and disposable directories. Record date, policy version, enforcing state, expected and actual numeric identities, contexts, labels, effective ACLs, exit and diagnostic. No live mailbox or private home is modified. Failure to launch is not a file-access observation. The supplied times are walls of the shell probes, not delivery-cost measurements. Not measured were openat2, watches, locks, file and directory sync, no-replace rename, a verification socket or the final program's unit. Those remain build/deployment acceptance work. The setup, M4 and cleanup blocks begin with ``set -eu`` and carry their variables from block to block, so run them in a root shell started for the probe alone and keep its printed lines: in an interactive shell ``set -eu`` stays in force, and any later failing command, a failed reading included, ends that shell and its variables. M4 records persistent labelling and access on a restored tree, with a repeatable procedure below.

### M1: service-manager context and label · `sec:publictools:node-mail-measure-service`

As administrator, set ``PROBE_ACCOUNT`` to the own confined account's name and ``PROBE_SERVICE`` to the distinct existing no-login service account. Start with ``PROBE_TYPE=mail_spool_t``. The default test specifies no process context override; an optional comparison may add ``SELinuxContext`` for an installed context and must record what was actually entered. First compare database and manager numeric identities, then prepare numeric grants. Do not diagnose a context failure from two different identities or add a policy rule to repair a missing discretionary grant. The setup prints the disposable path for the account-side readings.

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
printf '%s\n' "$PROBE_ROOT"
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

## 8. Build evidence and decisions left · `sec:publictools:node-mail-tests-and-decisions`

The minimal build suite exercises the adopted properties through the design's six distinctions: **registered source versus claimed sender**, including same-uid processes, local insertion and name/uid reuse; **participants versus unrelated accounts**, including ACL masks, published copies and mandatory-policy access; **exact payload versus transformation**, including empty, binary and boundary-size letters and address encoding; **refusal versus delivery**, including malformed policy, revoked grants, missing endpoints and unreadable outboxes; **one account's excess demand versus other admissions**, including pinned history and no accepted-byte eviction; and **one resolved delivery versus loss or duplication**, interrupting each shared publication/recovery boundary and moving inbox entries before recovery. Also prove that a database/manager identity mismatch refuses activation before access grants, and that configuration replacement is serialized with acceptance so no partly replaced or revoked snapshot authorizes a transaction. Separately prove that receipt and presence hints execute no task. Extend the existing journal, publication and service fixtures rather than mirror the implementation in a new checker. Full load studies, notification variants and automated legacy migration wait for their corresponding decisions.

|Decision|Disposition and responsible party|
|--------|---------------------------------|
|Adopted service properties and recipient-policy selection|The six invariants govern nodes providing the service (`[ORCHESTRATION-spec:nodemail:node-mail-system]`). The node owner explicitly selects the policy value under (`[ORCHESTRATION-rule:nodemail:recipient-policy]`), and the administrator records it in the registration file; this design recommends all-to-all explicitly configured, with no silent default. Adoption approves no deployment.|
|Program shape, external root, ACL adapter, protected verification and snapshot model|Engineering recommendations in this record implement the adopted contract and remain subject to access and acceptance evidence.|
|Registration file maintenance and filesystem provisioning|Node administrator, including complete account lifetime coordination and deployment readiness. The administrator maintains directed grants; who authorizes them follows the selected policy, not the maintainer's convenience.|
|Default process context and persistent spool label|Use the manager's ordinary transition and the installed policy; no special domain or policy amendment is justified by these readings. The supplied local-mapping rehearsal passed on one policy version; the administrator verifies it on deployment and verifies final-unit access.|
|Resource allocations and admission limits|Operations supplies them from measured capacity; engineering validates and accounts them. A choice that limits who can continue sending needs an explicit policy, not an accidental consequence of exhaustion.|
|Retention that would permanently delete possibly unique correspondence|Owner decision (`[ORCHESTRATION-rule:dispatch:host-removal-authority]`), (`[ORCHESTRATION-rule:dispatch:owner-desk-boundary]`); engineering accounts it. No drop-on-overload rule.|
|Encoding/interface, immutable-copy ACLs, verification protocol and notification details|Engineering, tested at the stated boundaries. No separate mail channel or host relay.|
|Limits and durability declaration schemas|Engineering defines the serialized fields and validation before the registration slice lands; operations supplies capacity values and the administrator supplies storage evidence. No field can substitute for measured durability.|
|Filesystem durability and quotas|Administrator establishes the storage contract; engineering verifies required operations and recovery. Node-wide exhaustion is not concealed by the fairness claim.|

The first buildable slices are ordered by dependency, each independently reviewable and retaining host behaviour wherever it does not introduce a node path:

1. Make address domain, endpoint/custody adapter and record validation explicit in the mail library, keeping the host path and its tests unchanged. No node service is exposed by this slice.
2. Add the node registration parser and resolver, with exact account/lifetime bindings, explicit recipient policy, limits and durability schema validation, and snapshot replacement serialized with admission. Test their refusals without enabling delivery.
3. Carry node ACL endpoints through the shared transaction, including publication, refusal, source restoration and resource reservations. Exercise interruption/recovery and custody through the existing fixtures; do not expose a partially safe node service.
4. Add the node entry and recipient verification operation to ``superloop-mail`` in package ``superloop``, delegating to the ``loop-home`` library. Keep host entry semantics and steering separate, and test the complete node path before the unit enables it.
5. Add administrator provisioning and the system unit, then verify persistent labels, actual identity/transition, hardening and the unmeasured final-program operations on the deployment node. Only this complete acceptance supports enabling service.

A unit that merely moves files is not a smaller delivery implementation satisfying (`[ORCHESTRATION-inv:nodemail:account-provenance]`) and the design's recovery obligations. This record supplies the ordered implementation design under the adopted contract. The supplied access and mapping readings support those engineering slices but do not authorize deployment or activation; enabling service requires the complete acceptance in the final slice.
