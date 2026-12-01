//! Isolated publication of executable fixtures in private test directories.

use std::fs::{self, File, Permissions};
use std::io::{self, Write};
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::Path;
use std::process::Command;

use tempfile::NamedTempFile;

/// Publish a previously absent executable from bytes.
///
/// # Errors
/// Returns a preparation error if the destination exists, or when staging, the copy or
/// verification fails. A failure after the copy starts may leave a file at the destination.
pub fn publish_new(destination: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    match fs::symlink_metadata(destination) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "fixture exists",
            ));
        }
    }
    publish(destination, bytes, mode, None, |_| Ok(()))
}

/// Change a published executable's bytes while retaining its device and inode.
///
/// # Errors
/// Returns a preparation error for a missing, linked, nonregular or changed destination,
/// or when the copy or verification fails. A failed copy may leave partial contents.
pub fn modify_existing(destination: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    let metadata = regular_metadata(destination)?;
    let held = File::open(destination)?;
    if identity(&metadata) != identity(&held.metadata()?) {
        return Err(io::Error::other("fixture changed before opening"));
    }
    publish(destination, bytes, mode, Some(&held), |_| Ok(()))
}

fn regular_metadata(path: &Path) -> io::Result<fs::Metadata> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.file_type().is_file() {
        return Err(io::Error::other(
            "fixture must be a regular, non-symlink file",
        ));
    }
    Ok(metadata)
}

fn identity(metadata: &fs::Metadata) -> (u64, u64) {
    (metadata.dev(), metadata.ino())
}

fn publish(
    destination: &Path,
    bytes: &[u8],
    mode: u32,
    held: Option<&File>,
    before_copy: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let parent = destination
        .parent()
        .ok_or_else(|| io::Error::other("fixture has no parent"))?;
    let mut stage = NamedTempFile::new_in(parent)?;
    stage.write_all(bytes)?;
    stage.flush()?;
    before_copy(stage.path())?;

    if let Some(file) = held {
        let current = regular_metadata(destination)?;
        if identity(&current) != identity(&file.metadata()?) {
            return Err(io::Error::other("fixture changed before copy"));
        }
        if current.permissions().mode() & 0o200 == 0 {
            fs::set_permissions(
                destination,
                Permissions::from_mode(current.permissions().mode() | 0o200),
            )?;
        }
    }

    let status = Command::new("/usr/bin/cp")
        .args(["--no-target-directory", "--reflink=never", "--"])
        .arg(stage.path())
        .arg(destination)
        .status()?;
    if !status.success() {
        return Err(io::Error::other(format!("fixture copy failed: {status}")));
    }
    let current = regular_metadata(destination)?;
    if let Some(file) = held {
        if identity(&current) != identity(&file.metadata()?) {
            return Err(io::Error::other("fixture inode changed"));
        }
    } else if identity(&current) == identity(&stage.as_file().metadata()?) {
        return Err(io::Error::other(
            "staging inode became executable destination",
        ));
    }
    if fs::read(destination)? != bytes {
        return Err(io::Error::other("fixture bytes differ"));
    }
    fs::set_permissions(destination, Permissions::from_mode(mode))?;
    if regular_metadata(destination)?.permissions().mode() & 0o7777 != mode & 0o7777 {
        return Err(io::Error::other("fixture mode differs"));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
