//! Best-effort explanations beside returned node submissions.

use std::fs::File;
use std::io::{self, Write as _};

use nix::errno::Errno;
use nix::sys::stat::{Mode, SFlag, fchmod};

use super::acl;
use super::journal::digest;
use super::node_resolver::Identity;
use super::node_sending::{
    Fallible, change_owner, checked_recovery_file, create, named_stat, remove, sync,
};

fn names(source: &str) -> Vec<String> {
    let mut names = Vec::with_capacity(17);
    let direct = format!("{source}.error");
    if direct.len() <= 255 {
        names.push(direct);
    }
    let hash = digest(source.as_bytes());
    for index in 0..16 {
        names.push(format!("reason-{hash}-{index}.error"));
    }
    names
}

/// Remove only service-owned reason entries for this submission.
pub(super) fn clear(outbox: &File, source: &str, service: Identity) -> Fallible<()> {
    for name in names(source) {
        let Some(info) = named_stat(outbox, &name)? else {
            continue;
        };
        if info.st_uid != service.uid {
            continue;
        }
        checked_recovery_file(outbox, &name, service.uid)?;
        remove(outbox, &name, "reason-removed", "reason-outbox")?;
    }
    Ok(())
}

/// Put a readable, service-owned reason beside a returned source without replacing an actor file.
pub(super) fn write(
    outbox: &File,
    source: &str,
    sender: Identity,
    service: Identity,
    reason: &str,
    may_have_delivered: bool,
) -> Fallible<String> {
    let source_info =
        named_stat(outbox, source)?.ok_or_else(|| io::Error::other("returned source absent"))?;
    if source_info.st_uid != sender.uid
        || source_info.st_nlink != 1
        || SFlag::from_bits_truncate(source_info.st_mode) & SFlag::S_IFMT != SFlag::S_IFREG
    {
        return Err(
            io::Error::other("returned source is not the sender's single regular file").into(),
        );
    }
    clear(outbox, source, service)?;
    for name in names(source) {
        let mut file = match create(outbox, &name, 0o600, "reason-created") {
            Ok(file) => file,
            Err(Errno::EEXIST) => continue,
            Err(error) => return Err(error.into()),
        };
        change_owner(&file, service, "reason-owned")?;
        fchmod(&file, Mode::from_bits_truncate(0o600))?;
        acl::install(&file, sender.uid, false)?;
        file.write_all(
            format!(
                "{source:?}: {reason}\nThis attempt was not delivered.\n{}",
                if may_have_delivered {
                    "An earlier attempt may have delivered this letter.\n"
                } else {
                    ""
                }
            )
            .as_bytes(),
        )?;
        sync(&file, "reason-file")?;
        sync(outbox, "reason-directory")?;
        return Ok(name);
    }
    Err(io::Error::other("no free service reason name among 16 candidates").into())
}
