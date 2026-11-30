//! Interpret checked mailbox state and reuse sender transitions on restart.

use super::*;
use std::collections::BTreeSet;

fn recovery_root(
    accounts: &File,
    name: &str,
    service: Identity,
    account: Option<Identity>,
) -> Fallible<(File, bool)> {
    let root = mail_io::search_child(accounts, Path::new(name))?;
    let info = root.metadata()?;
    if !info.is_dir() || info.uid() != 0 || info.gid() != 0 || info.mode() & 0o7777 != 0o710 {
        return Err(io::Error::other(format!("{name}: mailbox root custody differs")).into());
    }
    acl::node_no_default(&root)?;
    let state = acl::node_root_state(&root, service.uid, account.map_or(service.uid, |id| id.uid))?;
    match (account, state) {
        (Some(_), NodeRootAcl::Active) => Ok((root, true)),
        (None, NodeRootAcl::Sealed) => Ok((root, false)),
        _ => {
            Err(io::Error::other(format!("{name}: root state does not match registration")).into())
        }
    }
}

fn recovery_folder(
    root: &File,
    name: &str,
    service: Identity,
    account: Option<Identity>,
) -> Fallible<File> {
    let folder = mail_io::child(root, Path::new(name), true)?;
    let info = folder.metadata()?;
    if !info.is_dir()
        || info.uid() != service.uid
        || info.gid() != service.gid
        || info.mode() & 0o7777 != 0o1770
    {
        return Err(io::Error::other(format!("{name}: mailbox folder custody differs")).into());
    }
    if let Some(account) = account {
        acl::node_exchange_verify(&folder, account.uid)?;
    }
    if name == "outbox" {
        acl::node_outbox_default_verify(&folder, service.uid)?;
    } else {
        acl::node_no_default(&folder)?;
    }
    Ok(folder)
}

fn candidate_names(outbox: &File, sent: &File) -> Fallible<BTreeSet<String>> {
    let mut found = BTreeSet::new();
    let domain = NodeAddressDomain;
    for entry in mail_io::names(outbox)? {
        if let Some(name) = entry.to_str() {
            if domain.submission(name).is_ok() {
                found.insert(name.to_owned());
            } else if let Some(source) = name.strip_prefix("sending-")
                && domain.submission(source).is_ok()
            {
                found.insert(source.to_owned());
            }
        }
    }
    for entry in mail_io::names(sent)? {
        if let Some(name) = entry
            .to_str()
            .and_then(|name| name.strip_prefix("sending-"))
            && domain.submission(name).is_ok()
        {
            found.insert(name.to_owned());
        }
    }
    Ok(found)
}

pub(super) fn final_delivery_name(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".letter") else {
        return false;
    };
    let Some((head, fraction)) = stem.rsplit_once('.') else {
        return false;
    };
    let Some((address, calendar)) = head.rsplit_once('.') else {
        return false;
    };
    NodeAddressDomain.address(address).is_ok()
        && Instant::parse(&format!("{calendar}.{fraction}")).is_ok()
}

fn recovery_inbox(accounts: &File, recipient: &str, resolver: &NodeResolver) -> Fallible<File> {
    let service = resolver.service();
    let account = resolver.identity(recipient);
    let (root, _) = recovery_root(accounts, recipient, service, account)?;
    recovery_folder(&root, "inbox", service, account)
}

fn recovered_parties(resolver: &NodeResolver, sender: &str, name: &str) -> Fallible<Parties> {
    let submission = NodeAddressDomain.submission(name)?;
    let sender_id = resolver
        .identity(sender)
        .ok_or_else(|| io::Error::other("sender withdrawn"))?;
    Ok(Parties {
        sender: sender.to_owned(),
        recipient_id: resolver
            .identity(&submission.recipient)
            .unwrap_or_else(|| resolver.service()),
        recipient: submission.recipient,
        source_name: name.to_owned(),
        slug: submission.slug,
        sender_id,
        service_id: resolver.service(),
    })
}

#[allow(clippy::too_many_lines)]
fn recover_candidate(
    accounts: &File,
    sender: &str,
    name: &str,
    resolver: &NodeResolver,
) -> RecoveryEvent {
    let service = resolver.service();
    let account = resolver.identity(sender);
    let result = (|| -> Fallible<(SendOutcome, bool, bool)> {
        let (root, active) = recovery_root(accounts, sender, service, account)?;
        let outbox = recovery_folder(&root, "outbox", service, account)?;
        let sent = recovery_folder(&root, "sent", service, account)?;
        let marker_name = format!("sending-{name}");
        let source = named_stat(&outbox, name)?;
        let outbox_marker = named_stat(&outbox, &marker_name)?;
        let sent_marker = named_stat(&sent, &marker_name)?;
        if outbox_marker.is_some() && sent_marker.is_some() {
            return Err(io::Error::other("conflicting outbox and sent markers").into());
        }
        let mut may_have_delivered = sent_marker.is_some();
        let submission = NodeAddressDomain.submission(name)?;
        let inbox = Some(recovery_inbox(accounts, &submission.recipient, resolver)?);
        let receiving_name = format!("receiving-{sender}.{}.letter", submission.slug);
        let receiving = inbox
            .as_ref()
            .map(|dir| named_stat(dir, &receiving_name))
            .transpose()?
            .flatten();
        if let Some(file) = receiving
            && let Some(recipient) = resolver.identity(&submission.recipient)
        {
            if file.st_uid == recipient.uid {
                let dir = inbox
                    .as_ref()
                    .ok_or_else(|| io::Error::other("recipient inbox unavailable"))?;
                move_recipient_obstruction(dir, &receiving_name, sender, recipient.uid)?;
                may_have_delivered = true;
            } else if file.st_uid != service.uid {
                return Err(io::Error::other("receiving file has a foreign owner").into());
            }
        }
        if !active {
            if let (Some(dir), Some(file)) = (inbox.as_ref(), receiving)
                && resolver.identity(&submission.recipient).is_some()
                && file.st_uid == service.uid
            {
                checked_recovery_file(dir, &receiving_name, service.uid)?;
                remove(
                    dir,
                    &receiving_name,
                    "recovery-receiving-removed",
                    "recovery-inbox",
                )?;
            }
            return Ok((
                SendOutcome::at(
                    Disposition::ProtectedForRepair,
                    Place::Admission,
                    "withdrawn sender: service-owned source remains protected for administrator reconciliation",
                ),
                may_have_delivered,
                false,
            ));
        }
        let parties = recovered_parties(resolver, sender, name)?;
        if source.is_none() {
            if sent_marker.is_some() {
                let held = checked_recovery_file(&sent, &marker_name, service.uid)?;
                let carries_grant = acl::submission_grant_present(&held, service.uid)?;
                if carries_grant {
                    if named_stat(&outbox, name)?.is_some() {
                        return Err(io::Error::other("sender's original name is occupied").into());
                    }
                    move_name(
                        &sent,
                        marker_name.as_str(),
                        &outbox,
                        name,
                        RenameFlags::RENAME_NOREPLACE,
                        "recovery-source-returned-name",
                    )?;
                    sync(&sent, "returned-sent-marker")?;
                    sync(&outbox, "returned-outbox-name")?;
                    match return_source(&held, parties.sender_id, service) {
                        Ok(()) => {}
                        Err(ReturnError::Returned(reason)) => {
                            return Ok((
                                SendOutcome::at(
                                    Disposition::Returned,
                                    Place::SentSource,
                                    format!("source returned but its sync failed: {reason}"),
                                ),
                                false,
                                false,
                            ));
                        }
                        Err(ReturnError::Protected(reason)) => {
                            return Err(io::Error::other(reason).into());
                        }
                    }
                    return Ok((
                        SendOutcome::at(
                            Disposition::Returned,
                            Place::SentSource,
                            "sender moved the granted source before takeover; returned for retry without sent",
                        ),
                        false,
                        true,
                    ));
                }
                rename_fresh(
                    &sent,
                    &marker_name,
                    &parties.recipient,
                    false,
                    "recovery-sent-final-named",
                )?;
                sync(&sent, "recovered-sent-name")?;
                give_sent(&held, parties.sender_id)?;
                return Ok((
                    SendOutcome::at(
                        Disposition::Complete,
                        Place::SenderCustody,
                        "sent completion finished",
                    ),
                    true,
                    false,
                ));
            }
            if outbox_marker.is_some() {
                checked_recovery_file(&outbox, &marker_name, service.uid)?;
                remove(
                    &outbox,
                    &marker_name,
                    "recovery-orphan-marker-removed",
                    "recovery-outbox",
                )?;
            }
            return Ok((
                SendOutcome::at(
                    Disposition::Complete,
                    Place::Admission,
                    "orphan marker removed; no source to retry",
                ),
                false,
                false,
            ));
        }
        let Some(source_info) = source else {
            return Err(io::Error::other("source vanished during recovery").into());
        };
        if source_info.st_uid != service.uid {
            if source_info.st_uid != parties.sender_id.uid {
                return Err(io::Error::other("source has a foreign owner").into());
            }
            if sent_marker.is_some() {
                let held = checked_recovery_file(&sent, &marker_name, service.uid)?;
                if acl::submission_grant_present(&held, service.uid)? {
                    return Err(io::Error::other(
                        "granted sent work conflicts with a reused source name",
                    )
                    .into());
                }
                rename_fresh(
                    &sent,
                    &marker_name,
                    &parties.recipient,
                    false,
                    "recovery-sent-final-named",
                )?;
                sync(&sent, "recovered-sent-name")?;
                give_sent(&held, parties.sender_id)?;
                return Ok((
                    SendOutcome::at(
                        Disposition::Waiting,
                        Place::Admission,
                        "earlier sent completion finished; reused submission waits for next admission",
                    ),
                    true,
                    false,
                ));
            }
            if outbox_marker.is_some() {
                return Ok((
                    SendOutcome::at(
                        Disposition::ProtectedForRepair,
                        Place::Admission,
                        "outbox marker conflicts with an account-owned source",
                    ),
                    may_have_delivered,
                    false,
                ));
            }
            if let (Some(dir), Some(file)) = (inbox.as_ref(), receiving)
                && file.st_uid == service.uid
            {
                checked_recovery_file(dir, &receiving_name, service.uid)?;
                remove(
                    dir,
                    &receiving_name,
                    "recovery-receiving-removed",
                    "recovery-inbox",
                )?;
                return Ok((
                    SendOutcome::at(
                        Disposition::Returned,
                        Place::Receiving,
                        "unfinished receiving work removed before retry",
                    ),
                    may_have_delivered,
                    true,
                ));
            }
            return Ok((
                SendOutcome::at(
                    Disposition::Waiting,
                    Place::Admission,
                    "ordinary submission awaits admission",
                ),
                false,
                false,
            ));
        }
        let held = checked_recovery_file(&outbox, name, service.uid)?;
        let endpoints = Endpoints {
            outbox,
            sent,
            inbox: inbox.ok_or_else(|| io::Error::other("recipient inbox unavailable"))?,
        };
        let mut work = Work {
            endpoints: &endpoints,
            source: &held,
            parties: &parties,
            marker: if sent_marker.is_some() {
                MarkerState::Sent
            } else if outbox_marker.is_some() {
                MarkerState::Outbox
            } else {
                MarkerState::Absent
            },
            receiving_created: receiving.is_some_and(|info| info.st_uid == service.uid),
            delivered: false,
            source_state: SourceState::Taken,
            size_changed: false,
            inbox_name: InboxNameState::Named,
        };
        if work.marker != MarkerState::Absent {
            let dir = if work.marker == MarkerState::Sent {
                &work.endpoints.sent
            } else {
                &work.endpoints.outbox
            };
            checked_recovery_file(dir, &marker_name, service.uid)?;
        }
        if work.receiving_created {
            checked_recovery_file(&work.endpoints.inbox, &receiving_name, service.uid)?;
        }
        match work.rollback() {
            Ok(()) => Ok((
                SendOutcome::at(
                    Disposition::Returned,
                    Place::Source,
                    "service work returned for retry",
                ),
                may_have_delivered,
                true,
            )),
            Err(ReturnError::Returned(reason)) => Ok((
                SendOutcome::at(
                    Disposition::Returned,
                    Place::Source,
                    format!("source returned but its sync failed: {reason}"),
                ),
                may_have_delivered,
                false,
            )),
            Err(ReturnError::Protected(reason)) => Err(io::Error::other(reason).into()),
        }
    })();
    match result {
        Ok((outcome, prior, retry)) => {
            let mut event = recovery_event(
                sender,
                name,
                outcome.disposition,
                outcome.place,
                outcome.reason,
                prior,
            );
            event.retry = retry;
            event
        }
        Err(error) => recovery_event(
            sender,
            name,
            Disposition::ProtectedForRepair,
            Place::Admission,
            error,
            false,
        ),
    }
}

/// Reconcile checked service work before accepting ordinary submissions.
///
/// # Errors
/// Refuses an unreadable or unsafe spool; uncertain individual entries remain protected.
#[allow(clippy::too_many_lines)]
pub fn recover(spool: &Path, resolver: &NodeResolver) -> Fallible<Vec<RecoveryEvent>> {
    let accounts =
        mail_io::search_child(&mail_io::search_directory(spool)?, Path::new("accounts"))?;
    let mut events = Vec::new();
    for entry in mail_io::names(&accounts)? {
        let Some(sender) = entry.to_str() else {
            continue;
        };
        let account = resolver.identity(sender);
        let (root, _) = match recovery_root(&accounts, sender, resolver.service(), account) {
            Ok(value) => value,
            Err(error) => {
                events.push(recovery_event(
                    sender,
                    "",
                    Disposition::ProtectedForRepair,
                    Place::Admission,
                    error,
                    false,
                ));
                continue;
            }
        };
        let outbox = recovery_folder(&root, "outbox", resolver.service(), account)?;
        let sent = recovery_folder(&root, "sent", resolver.service(), account)?;
        for name in candidate_names(&outbox, &sent)? {
            events.push(recover_candidate(&accounts, sender, &name, resolver));
        }
        for entry in mail_io::names(&sent)? {
            let Some(name) = entry.to_str() else { continue };
            if !final_delivery_name(name) {
                continue;
            }
            let Some(info) = named_stat(&sent, name)? else {
                continue;
            };
            if info.st_uid != resolver.service().uid {
                continue;
            }
            let outcome = account.map_or_else(
                || {
                    Err(io::Error::other(
                        "withdrawn sender: final sent file remains protected for administrator",
                    )
                    .into())
                },
                |sender_id| {
                    (|| -> Fallible<SendOutcome> {
                        let held = checked_recovery_file(&sent, name, resolver.service().uid)?;
                        give_sent(&held, sender_id)?;
                        Ok(SendOutcome::at(
                            Disposition::Complete,
                            Place::SenderCustody,
                            "sent ownership finished",
                        ))
                    })()
                },
            );
            let event = match outcome {
                Ok(outcome) => recovery_event(
                    sender,
                    name,
                    outcome.disposition,
                    outcome.place,
                    outcome.reason,
                    true,
                ),
                Err(error) => recovery_event(
                    sender,
                    name,
                    Disposition::ProtectedForRepair,
                    Place::SenderCustody,
                    error,
                    true,
                ),
            };
            events.push(event);
        }
    }
    // A remaining receiving entry had no checked service-owned source in the pass.
    for entry in mail_io::names(&accounts)? {
        let Some(recipient) = entry.to_str() else {
            continue;
        };
        let account = resolver.identity(recipient);
        let Ok((root, _)) = recovery_root(&accounts, recipient, resolver.service(), account) else {
            continue;
        };
        let Ok(inbox) = recovery_folder(&root, "inbox", resolver.service(), account) else {
            continue;
        };
        for entry in mail_io::names(&inbox)? {
            let Some(name) = entry.to_str() else { continue };
            let Some(stem) = name
                .strip_prefix("receiving-")
                .and_then(|v| v.strip_suffix(".letter"))
            else {
                continue;
            };
            let Some((sender, slug)) = stem.rsplit_once('.') else {
                continue;
            };
            if NodeAddressDomain.address(sender).is_err() || slug.is_empty() {
                continue;
            }
            let Some(info) = named_stat(&inbox, name)? else {
                continue;
            };
            let outcome = if account.is_some_and(|id| info.st_uid == id.uid) {
                move_recipient_obstruction(&inbox, name, sender, info.st_uid).map(|()| {
                    SendOutcome::at(
                        Disposition::Complete,
                        Place::Delivery,
                        "receiving name finished as naming cleanup; not proof of a delivery",
                    )
                })
            } else if info.st_uid == resolver.service().uid {
                Err(io::Error::other("service-owned receiving file has no checked source").into())
            } else {
                Err(io::Error::other("receiving file owner is not registered here").into())
            };
            events.push(match outcome {
                Ok(outcome) => recovery_event(
                    sender,
                    name,
                    outcome.disposition,
                    outcome.place,
                    outcome.reason,
                    true,
                ),
                Err(error) => recovery_event(
                    sender,
                    name,
                    Disposition::ProtectedForRepair,
                    Place::Receiving,
                    error,
                    true,
                ),
            });
        }
    }
    // Reconciliation ends before the first ordinary admission begins.
    for event in &mut events {
        if event.retry {
            match Parties::new(resolver, &event.sender, &event.name) {
                Ok(parties) => event.outcome = send(spool, &parties),
                Err(error) => {
                    event.outcome = SendOutcome::at(
                        Disposition::Returned,
                        Place::Admission,
                        format!(
                            "source returned; current registration does not admit retry: {error}"
                        ),
                    );
                }
            }
        }
    }
    for event in &events {
        if event.outcome.disposition != Disposition::Returned {
            continue;
        }
        let Some(sender_id) = resolver.identity(&event.sender) else {
            continue;
        };
        let result = (|| -> Fallible<()> {
            let (root, _) = recovery_root(
                &accounts,
                &event.sender,
                resolver.service(),
                Some(sender_id),
            )?;
            let outbox = recovery_folder(&root, "outbox", resolver.service(), Some(sender_id))?;
            super::super::node_reason::write(
                &outbox,
                &event.name,
                sender_id,
                resolver.service(),
                &event.outcome.reason,
                event.may_have_delivered,
            )?;
            Ok(())
        })();
        if let Err(error) = result {
            tracing::warn!(sender = %event.sender, name = %event.name, reason = %error,
                "node mail reason projection failed");
        }
    }
    Ok(events)
}
