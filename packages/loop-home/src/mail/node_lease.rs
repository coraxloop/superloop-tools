//! Exclusive source leases for the node sender.
//!
//! A later service that handles SIGURG must preserve this descriptor's break
//! notification. This module installs no handler and changes no signal mask.

use std::fs::File;
use std::io;
use std::os::fd::AsRawFd as _;

// Linux fcntl command numbers; libc exposes F_SETLEASE but not these two.
const F_SETSIG: libc::c_int = 10;
const F_GETSIG: libc::c_int = 11;

/// Whether a source can be taken now or must wait for another open to close.
pub enum LeaseAttempt<'a> {
    Waiting,
    Acquired(WriteLease<'a>),
}

/// A write lease on the same open file description as the held source.
pub struct WriteLease<'a> {
    source: &'a File,
    held: bool,
}

#[allow(unsafe_code)]
fn command(
    source: &File,
    operation: libc::c_int,
    argument: libc::c_int,
) -> io::Result<libc::c_int> {
    // SAFETY: the live File supplies a valid descriptor and these operations
    // take integer arguments. No pointer crosses this call.
    let result = unsafe { libc::fcntl(source.as_raw_fd(), operation, argument) };
    if result < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

/// Try a write lease after selecting a break signal ignored by default.
///
/// # Errors
/// Refuses an unsettable signal or a lease error other than an open conflict.
pub fn try_acquire(source: &File) -> io::Result<LeaseAttempt<'_>> {
    command(source, F_SETSIG, libc::SIGURG)?;
    if command(source, F_GETSIG, 0)? != libc::SIGURG {
        return Err(io::Error::other("source lease break signal differs"));
    }
    match command(source, libc::F_SETLEASE, libc::F_WRLCK) {
        Ok(_) => Ok(LeaseAttempt::Acquired(WriteLease { source, held: true })),
        Err(error) if error.raw_os_error() == Some(libc::EAGAIN) => Ok(LeaseAttempt::Waiting),
        Err(error) => Err(error),
    }
}

impl WriteLease<'_> {
    /// A pending break already reads as the target lease type, not write.
    ///
    /// # Errors
    /// Reports a failed kernel lease query.
    pub fn intact(&self) -> io::Result<bool> {
        Ok(command(self.source, libc::F_GETLEASE, 0)? == libc::F_WRLCK)
    }

    /// Release before closing the held source.
    ///
    /// # Errors
    /// Reports a failed lease release; Drop still tries to release it.
    pub fn release(mut self) -> io::Result<()> {
        command(self.source, libc::F_SETLEASE, libc::F_UNLCK)?;
        self.held = false;
        Ok(())
    }
}

impl Drop for WriteLease<'_> {
    fn drop(&mut self) {
        if self.held {
            let _release = command(self.source, libc::F_SETLEASE, libc::F_UNLCK);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An already open source waits for that open to close before takeover.
    /// ´claim:loophome:sending-waits-for-open-source´
    /// ´test:unit:sending-waits-for-open-source´
    #[test]
    fn sending_waits_for_open_source() {
        let path = std::env::temp_dir().join(format!(
            "node-lease-{}-{}.letter",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        std::fs::write(&path, b"closed letter").expect("source");
        let source = File::open(&path).expect("held source");
        let other_open = File::open(&path).expect("second open");
        assert!(matches!(
            try_acquire(&source).expect("lease attempt"),
            LeaseAttempt::Waiting
        ));
        drop(other_open);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let lease = loop {
            match try_acquire(&source).expect("retry lease after closing second open") {
                LeaseAttempt::Acquired(lease) => break lease,
                LeaseAttempt::Waiting if std::time::Instant::now() < deadline => {
                    // A concurrent test fork can briefly inherit the closed open.
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                LeaseAttempt::Waiting => panic!("closed source did not admit lease within 5 s"),
            }
        };
        assert!(lease.intact().expect("lease query"));
        lease.release().expect("release");
        std::fs::remove_file(path).expect("remove source");
    }
}
