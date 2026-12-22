//! Linux descriptor ACLs keep service access scoped to one configuration file.

use super::journal::{MailError, Result};
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd as _;

const XATTR: &[u8] = b"system.posix_acl_access\0";
const UNDEFINED: u32 = u32::MAX;

#[allow(unsafe_code)]
fn read_attribute(file: &impl std::os::fd::AsRawFd, attribute: &[u8]) -> Result<Vec<u8>> {
    let mut bytes = vec![0_u8; 4096];
    // The descriptor remains live; both slices cover the supplied lengths.
    let mut length = unsafe {
        libc::fgetxattr(
            file.as_raw_fd(),
            attribute.as_ptr().cast(),
            bytes.as_mut_ptr().cast(),
            bytes.len(),
        )
    };
    if length < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EBADF) {
        // O_PATH permits search-only ancestor inspection. Linux rejects fgetxattr
        // on it; the live proc descriptor link resolves the pinned inode instead.
        let path = std::ffi::CString::new(format!("/proc/self/fd/{}", file.as_raw_fd()))
            .map_err(|_| MailError::Invalid("descriptor spelling"))?;
        length = unsafe {
            libc::getxattr(
                path.as_ptr(),
                attribute.as_ptr().cast(),
                bytes.as_mut_ptr().cast(),
                bytes.len(),
            )
        };
    }
    let length = usize::try_from(length).map_err(|_| MailError::Io(io::Error::last_os_error()))?;
    bytes.truncate(length);
    Ok(bytes)
}

fn read(file: &impl std::os::fd::AsRawFd) -> Result<Vec<u8>> {
    read_attribute(file, XATTR)
}

fn entries(owner: u16, service: u32, access: u16) -> Vec<u8> {
    let mut bytes = 2_u32.to_le_bytes().to_vec();
    for (tag, permissions, id) in [
        (1_u16, owner, UNDEFINED),
        (2, access, service),
        (4, 0, UNDEFINED),
        (16, access, UNDEFINED),
        (32, 0, UNDEFINED),
    ] {
        bytes.extend(tag.to_le_bytes());
        bytes.extend(permissions.to_le_bytes());
        bytes.extend(id.to_le_bytes());
    }
    bytes
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum NodeRootAcl {
    Active,
    Sealed,
    DifferentAccount(u32),
}

fn node_root_entries(service: u32, account: u32) -> Vec<u8> {
    let mut bytes = 2_u32.to_le_bytes().to_vec();
    let (first, second) = if service < account {
        (service, account)
    } else {
        (account, service)
    };
    for (tag, permissions, id) in [
        (1_u16, 7_u16, UNDEFINED),
        (2, 1, first),
        (2, 1, second),
        (4, 0, UNDEFINED),
        (16, 1, UNDEFINED),
        (32, 0, UNDEFINED),
    ] {
        bytes.extend(tag.to_le_bytes());
        bytes.extend(permissions.to_le_bytes());
        bytes.extend(id.to_le_bytes());
    }
    bytes
}

pub(super) fn node_root_state(file: &File, service: u32, account: u32) -> Result<NodeRootAcl> {
    match node_root_grantee(file, service)? {
        Some(grantee) if grantee == account => Ok(NodeRootAcl::Active),
        Some(grantee) => Ok(NodeRootAcl::DifferentAccount(grantee)),
        None => Ok(NodeRootAcl::Sealed),
    }
}

/// Read the one account traversal grant from a checked root ACL, if present.
pub(super) fn node_root_grantee(file: &File, service: u32) -> Result<Option<u32>> {
    let bytes = read(file)?;
    if bytes == entries(7, service, 1) {
        return Ok(None);
    }
    if bytes.len() == 52 {
        let first = u32::from_le_bytes(bytes[16..20].try_into().unwrap_or_default());
        let second = u32::from_le_bytes(bytes[24..28].try_into().unwrap_or_default());
        if first == service && bytes == node_root_entries(service, second) {
            return Ok(Some(second));
        }
        if second == service && bytes == node_root_entries(service, first) {
            return Ok(Some(first));
        }
    }
    Err(MailError::Invalid(
        "unsafe-storage: node mailbox root ACL differs",
    ))
}

pub(super) fn node_root_grant(file: &File, service: u32, account: u32) -> Result<()> {
    write_acl(file, XATTR, &node_root_entries(service, account))?;
    if node_root_state(file, service, account)? != NodeRootAcl::Active {
        return Err(MailError::Invalid(
            "unsafe-storage: node root grant readback",
        ));
    }
    Ok(())
}

pub(super) fn node_root_seal(file: &File, service: u32, account: u32) -> Result<()> {
    if node_root_state(file, service, account)? != NodeRootAcl::Active {
        return Err(MailError::Invalid(
            "unsafe-storage: active node root required to seal",
        ));
    }
    write_acl(file, XATTR, &entries(7, service, 1))?;
    if node_root_state(file, service, account)? != NodeRootAcl::Sealed {
        return Err(MailError::Invalid(
            "unsafe-storage: node root seal readback",
        ));
    }
    Ok(())
}

pub(super) fn node_exchange_grant(file: &File, account: u32) -> Result<()> {
    write_acl(file, XATTR, &entries(7, account, 7))?;
    node_exchange_verify(file, account)
}

pub(super) fn node_exchange_verify(file: &File, account: u32) -> Result<()> {
    if read(file)? != entries(7, account, 7) {
        return Err(MailError::Invalid(
            "unsafe-storage: node exchange ACL differs",
        ));
    }
    Ok(())
}

pub(super) fn node_outbox_default_grant(file: &File, service: u32) -> Result<()> {
    let attribute = b"system.posix_acl_default\0";
    write_acl(file, attribute, &entries(7, service, 4))?;
    node_outbox_default_verify(file, service)
}

pub(super) fn node_outbox_default_verify(file: &File, service: u32) -> Result<()> {
    if read_attribute(file, b"system.posix_acl_default\0")? != entries(7, service, 4) {
        return Err(MailError::Invalid(
            "unsafe-storage: node outbox default ACL differs",
        ));
    }
    Ok(())
}

pub(super) fn node_no_acl(file: &File) -> Result<()> {
    for attribute in [XATTR, b"system.posix_acl_default\0".as_slice()] {
        match read_attribute(file, attribute) {
            Err(MailError::Io(error)) if error.raw_os_error() == Some(libc::ENODATA) => {}
            Ok(_) => return Err(MailError::Invalid("unsafe-storage: unexpected node ACL")),
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

pub(crate) fn node_no_default(file: &File) -> Result<()> {
    match read_attribute(file, b"system.posix_acl_default\0") {
        Err(MailError::Io(error)) if error.raw_os_error() == Some(libc::ENODATA) => Ok(()),
        Ok(_) => Err(MailError::Invalid(
            "unsafe-storage: unexpected node default ACL",
        )),
        Err(error) => Err(error),
    }
}

/// Verify the exact file-only read or directory-only search grant, including mask.
///
/// # Errors
/// Refuses an absent grant, widened access, peers, or an ineffective ACL mask.
pub fn verify(file: &File, service: u32, directory: bool) -> Result<()> {
    let expected = entries(
        if directory { 7 } else { 6 },
        service,
        if directory { 1 } else { 4 },
    );
    if read(file)? != expected {
        return Err(MailError::Invalid(
            "unsafe-storage: exact service ACL required",
        ));
    }
    Ok(())
}

/// Whether the raw ACL still carries the submission's service-read entry.
/// The effective mask may be zero after takeover changes the mode to 0600.
pub(super) fn submission_grant_present(file: &File, service: u32) -> Result<bool> {
    let actual = match read(file) {
        Ok(bytes) => bytes,
        Err(MailError::Io(error)) if error.raw_os_error() == Some(libc::ENODATA) => {
            return Ok(false);
        }
        Err(error) => return Err(error),
    };
    // The mask changes with chmod, but the named service-read entry is the
    // evidence. Normalize only that mask before checking every other field.
    let expected = entries(6, service, 4);
    let mut without_mask = actual;
    if without_mask.len() == expected.len() {
        without_mask[30..32].copy_from_slice(&4_u16.to_le_bytes());
    }
    if without_mask == expected {
        return Ok(true);
    }
    Err(MailError::Invalid(
        "unsafe-storage: unrecognized submission ACL",
    ))
}

/// Install a named ACL without sharing private siblings or future files.
///
/// # Errors
/// Refuses an unsupported filesystem or insufficient ownership privileges.
#[allow(unsafe_code)]
pub fn install(file: &File, service: u32, directory: bool) -> Result<()> {
    let bytes = entries(
        if directory { 7 } else { 6 },
        service,
        if directory { 1 } else { 4 },
    );
    // The file descriptor and both buffers remain live for the syscall.
    if unsafe {
        libc::fsetxattr(
            file.as_raw_fd(),
            XATTR.as_ptr().cast(),
            bytes.as_ptr().cast(),
            bytes.len(),
            0,
        )
    } != 0
    {
        return Err(io::Error::last_os_error().into());
    }
    file.sync_all()?;
    verify(file, service, directory)
}

/// Reject extended grants on a service-owned transport directory.
///
/// # Errors
/// Refuses peer ACLs; the actor-specific owning group is the sole reader grant.
pub(super) fn transport(file: &File) -> Result<()> {
    match read(file) {
        Err(MailError::Io(error)) if error.raw_os_error() == Some(libc::ENODATA) => Ok(()),
        Ok(_) => Err(MailError::Invalid(
            "unsafe-storage: transport directory has extra ACL grants",
        )),
        Err(error) => Err(error),
    }
}

pub(super) fn outbox(file: &File, service: u32) -> Result<()> {
    if read(file)? != entries(7, service, 7) {
        return Err(MailError::Invalid(
            "unsafe-storage: outbox service ACL or peer grant",
        ));
    }
    Ok(())
}
/// Preserve a named read/search grant's mask across a nominal mode correction.
///
/// The descriptor's owner supplies the grant; service activation separately
/// verifies its mapped identity. Copying raw ACL IDs preserves namespace mapping.
pub fn preserved_mode(file: &impl std::os::fd::AsRawFd, nominal: u32) -> u32 {
    let Ok(bytes) = read(file) else {
        return nominal;
    };
    if bytes.len() != 44 {
        return nominal;
    }
    let service = u32::from_le_bytes(bytes[16..20].try_into().unwrap_or_default());
    let access = u16::from_le_bytes(bytes[14..16].try_into().unwrap_or_default());
    if ![1, 4, 5].contains(&access) {
        return nominal;
    }
    let mut expected = entries((nominal >> 6 & 7) as u16, service, access);
    expected[22..24].copy_from_slice(&((nominal >> 3 & 7) as u16).to_le_bytes());
    expected[38..40].copy_from_slice(&((nominal & 7) as u16).to_le_bytes());
    let mut observed = bytes;
    observed[6..8].copy_from_slice(&expected[6..8]);
    observed[38..40].copy_from_slice(&expected[38..40]);
    observed[30..32].copy_from_slice(&access.to_le_bytes());
    if observed != expected {
        return nominal;
    }
    nominal | (u32::from(access) << 3)
}

/// Grant only service search on private ancestors or read on the one mail file.
///
/// # Errors
/// Refuses unrelated named grants or widened base permissions instead of erasing them.
pub fn ensure_private(file: &File, service: u32, directory: bool) -> Result<()> {
    use std::os::unix::fs::MetadataExt as _;
    let access = if directory { 1_u16 } else { 4_u16 };
    let expected = entries(if directory { 7 } else { 6 }, service, access);
    match read(file) {
        Ok(mut observed) => {
            if observed.len() != expected.len() {
                return Err(MailError::Invalid(
                    "unsafe-storage: extra private ACL grants",
                ));
            }
            observed[30..32].copy_from_slice(&access.to_le_bytes());
            if observed != expected {
                return Err(MailError::Invalid(
                    "unsafe-storage: private ACL identity or permissions",
                ));
            }
        }
        Err(MailError::Io(error)) if error.raw_os_error() == Some(libc::ENODATA) => {
            if file.metadata()?.mode() & 0o777 != if directory { 0o700 } else { 0o600 } {
                return Err(MailError::Invalid(
                    "unsafe-storage: private configuration mode",
                ));
            }
        }
        Err(error) => return Err(error),
    }
    install(file, service, directory)
}

/// Retain an existing owner-authorized service read grant on atomic replacement.
///
/// # Errors
/// Refuses unexpected ACLs instead of widening a replacement's readers.
pub fn copy_private_read(previous: &File, replacement: &File) -> Result<()> {
    match read(previous) {
        Err(MailError::Io(error)) if error.raw_os_error() == Some(libc::ENODATA) => Ok(()),
        Err(error) => Err(error),
        Ok(bytes) => {
            if preserved_mode(previous, 0o600) != 0o640 {
                return Err(MailError::Invalid("unsafe-storage: allocation read ACL"));
            }
            write_acl(replacement, XATTR, &bytes)
        }
    }
}

#[allow(unsafe_code)]
fn write_acl(file: &File, attribute: &[u8], bytes: &[u8]) -> Result<()> {
    // Both buffers are live and attribute is a NUL-terminated constant.
    if unsafe {
        libc::fsetxattr(
            file.as_raw_fd(),
            attribute.as_ptr().cast(),
            bytes.as_ptr().cast(),
            bytes.len(),
            0,
        )
    } != 0
    {
        return Err(io::Error::last_os_error().into());
    }
    file.sync_all()?;
    Ok(())
}

pub(super) fn grant_outbox(file: &File, service: u32) -> Result<()> {
    write_acl(file, XATTR, &entries(7, service, 7))
}
pub(super) fn verify_draft_default(file: &File, service: u32) -> Result<()> {
    if read_attribute(file, b"system.posix_acl_default\0")? != entries(7, service, 4) {
        return Err(MailError::Invalid(
            "unsafe-storage: draft default ACL differs",
        ));
    }
    Ok(())
}
pub(super) fn grant_draft_default(file: &File, service: u32) -> Result<()> {
    let attribute = b"system.posix_acl_default\0";
    let expected = entries(7, service, 4);
    match read_attribute(file, attribute) {
        Ok(bytes) if bytes == expected => Ok(()),
        Ok(_) => Err(MailError::Invalid(
            "unsafe-storage: draft default ACL differs",
        )),
        Err(MailError::Io(error)) if error.raw_os_error() == Some(libc::ENODATA) => {
            write_acl(file, attribute, &expected)
        }
        Err(error) => Err(error),
    }
}
fn ancestor_entries(service: u32, access: u16, nominal: u32) -> Vec<u8> {
    let mut bytes = entries((nominal >> 6 & 7) as u16, service, access);
    bytes[22..24].copy_from_slice(&((nominal >> 3 & 7) as u16).to_le_bytes());
    bytes[38..40].copy_from_slice(&((nominal & 7) as u16).to_le_bytes());
    bytes[30..32].copy_from_slice(&(access | ((nominal >> 3 & 7) as u16)).to_le_bytes());
    bytes
}

pub(crate) fn verify_ancestor(file: &File, service: u32, access: u16, nominal: u32) -> Result<()> {
    if read(file)? != ancestor_entries(service, access, nominal) {
        return Err(MailError::Invalid("unsafe-storage: ancestor ACL differs"));
    }
    Ok(())
}

/// A checked ancestor has either the exact search grant or no access ACL yet.
pub(crate) fn ancestor_search_pending(file: &File, account: u32) -> Result<bool> {
    match read(file) {
        Ok(bytes) if bytes == ancestor_entries(account, 1, 0o700) => Ok(false),
        Ok(_) => Err(MailError::Invalid(
            "unsafe-storage: lane ancestor ACL differs",
        )),
        Err(MailError::Io(error)) if error.raw_os_error() == Some(libc::ENODATA) => Ok(true),
        Err(error) => Err(error),
    }
}

/// Read the sole search grantee as seen by this process's UID namespace.
///
/// # Errors
/// Refuses a missing, widened, or otherwise different lane ancestor ACL.
pub fn ancestor_search_grantee(file: &File) -> Result<u32> {
    let bytes = read(file)?;
    if bytes.len() != 44 {
        return Err(MailError::Invalid(
            "unsafe-storage: lane ancestor ACL differs",
        ));
    }
    let uid = u32::from_le_bytes(bytes[16..20].try_into().unwrap_or_default());
    if bytes != ancestor_entries(uid, 1, 0o700) {
        return Err(MailError::Invalid(
            "unsafe-storage: lane ancestor ACL differs",
        ));
    }
    node_no_default(file)?;
    Ok(uid)
}

pub(crate) fn grant_ancestor(file: &File, service: u32, access: u16, nominal: u32) -> Result<()> {
    let bytes = ancestor_entries(service, access, nominal);
    match read(file) {
        Ok(mut previous) => {
            if previous == bytes {
                return Ok(());
            }
            if previous.len() != bytes.len() {
                return Err(MailError::Invalid(
                    "unsafe-storage: unrelated ancestor ACL grants",
                ));
            }
            previous[30..32].copy_from_slice(&bytes[30..32]);
            if previous != bytes {
                return Err(MailError::Invalid("unsafe-storage: ancestor ACL differs"));
            }
        }
        Err(MailError::Io(error)) if error.raw_os_error() == Some(libc::ENODATA) => {}
        Err(error) => return Err(error),
    }
    write_acl(file, XATTR, &bytes)
}

pub(crate) fn root_mode(path: &std::path::Path, nominal: u32) -> u32 {
    super::io::search_directory(path).map_or(nominal, |file| preserved_mode(&file, nominal))
}

pub(super) fn base_mode(file: &File) -> Result<u32> {
    use std::os::unix::fs::MetadataExt as _;
    let mode = file.metadata()?.mode() & 0o777;
    match read(file) {
        Err(MailError::Io(error)) if error.raw_os_error() == Some(libc::ENODATA) => Ok(mode),
        Err(error) => Err(error),
        Ok(bytes) if bytes.len() == 44 => {
            let group = u16::from_le_bytes(bytes[22..24].try_into().unwrap_or_default());
            Ok((mode & !0o070) | (u32::from(group) << 3))
        }
        Ok(_) => Err(MailError::Invalid(
            "unsafe-storage: unrelated ancestor ACL grants",
        )),
    }
}

/// Remove inherited and named grants before terminal service custody.
#[allow(unsafe_code)]
pub(super) fn remove_grants(file: &File) -> Result<()> {
    for attribute in [XATTR, b"system.posix_acl_default\0".as_slice()] {
        // The live descriptor and NUL-terminated attribute survive the syscall.
        if unsafe { libc::fremovexattr(file.as_raw_fd(), attribute.as_ptr().cast()) } != 0 {
            let error = io::Error::last_os_error();
            if error.raw_os_error() != Some(libc::ENODATA) {
                return Err(error.into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};

    /// ´claim:loophome:mail-ancestor-verification-never-repairs-drift´
    /// ´test:unit:mail-ancestor-verification-never-repairs-drift´
    #[test]
    fn mail_ancestor_verification_never_repairs_drift() {
        let path = std::env::temp_dir().join(format!("mail-ancestor-{}", std::process::id()));
        std::fs::create_dir(&path).expect("fixture");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o711)).expect("mode");
        let file = File::open(&path).expect("ancestor");
        let service = nix::unistd::geteuid().as_raw() + 1;
        let before = file.metadata().expect("metadata");
        assert!(verify_ancestor(&file, service, 5, 0o711).is_err());
        let after = file.metadata().expect("metadata");
        assert_eq!(
            (before.ctime(), before.ctime_nsec(), before.mode()),
            (after.ctime(), after.ctime_nsec(), after.mode())
        );
        assert!(read(&file).is_err());
        grant_ancestor(&file, service, 5, 0o711).expect("install grant");
        verify_ancestor(&file, service, 5, 0o711).expect("positive verification");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o711))
            .expect("drift mask");
        let bytes = read(&file).expect("drifted ACL");
        let before = file.metadata().expect("metadata");
        assert!(verify_ancestor(&file, service, 5, 0o711).is_err());
        assert_eq!(read(&file).expect("retained ACL"), bytes);
        let after = file.metadata().expect("metadata");
        assert_eq!(
            (before.ctime(), before.ctime_nsec(), before.mode()),
            (after.ctime(), after.ctime_nsec(), after.mode())
        );
        std::fs::remove_dir(path).expect("cleanup");
    }
}
