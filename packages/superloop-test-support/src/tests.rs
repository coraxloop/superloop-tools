use super::*;
use std::fs::OpenOptions;
use std::process::{Child, Stdio};

struct Holder(Option<Child>);

impl Holder {
    fn release(&mut self) {
        if let Some(mut child) = self.0.take() {
            drop(child.kill());
            child.wait().expect("reap holder");
        }
    }
}

impl Drop for Holder {
    fn drop(&mut self) {
        self.release();
    }
}

fn hold_writer(path: &Path) -> Holder {
    let writer = OpenOptions::new()
        .write(true)
        .open(path)
        .expect("open writer");
    let metadata = writer.metadata().expect("writer identity");
    let child = Command::new("/bin/sleep")
        .arg("30")
        .stdin(Stdio::from(writer))
        .spawn()
        .expect("start holder");
    let inherited = fs::metadata(format!("/proc/{}/fd/0", child.id())).expect("held descriptor");
    assert_eq!(identity(&metadata), identity(&inherited));
    Holder(Some(child))
}

/// ´test:unit:staged-writer-does-not-block-published-executable´
#[test]
fn staged_writer_does_not_block_published_executable() {
    let directory = tempfile::tempdir().expect("fixture directory");
    let published = directory.path().join("published");
    let mut holder = None;
    publish(&published, b"#!/bin/sh\nexit 0\n", 0o700, None, |stage| {
        holder = Some(hold_writer(stage));
        Ok(())
    })
    .expect("publish while staging writer is held");
    assert!(
        Command::new(&published)
            .status()
            .expect("start published fixture")
            .success()
    );
    holder.as_mut().expect("stage holder").release();

    // This control intentionally holds a published inode open for writing.
    let control = directory.path().join("writable-control");
    publish_new(&control, b"#!/bin/sh\nexit 0\n", 0o700).expect("control fixture");
    let mut control_holder = hold_writer(&control);
    assert_eq!(
        Command::new(&control)
            .status()
            .expect_err("writable image must refuse execution")
            .raw_os_error(),
        Some(26)
    );
    control_holder.release();
    assert!(
        Command::new(&control)
            .status()
            .expect("start released control")
            .success()
    );
}

/// ´test:unit:publication-checks-bytes-mode-and-rewrite-identity´
#[test]
fn publication_checks_bytes_mode_and_rewrite_identity() {
    let directory = tempfile::tempdir().expect("fixture directory");
    let destination = directory.path().join("fixture");
    publish_new(&destination, b"first", 0o700).expect("fresh publication");
    assert_eq!(fs::read(&destination).expect("fresh bytes"), b"first");
    assert_eq!(
        regular_metadata(&destination)
            .expect("fresh metadata")
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    assert_eq!(
        publish_new(&destination, b"second", 0o700)
            .expect_err("existing fixture")
            .kind(),
        io::ErrorKind::AlreadyExists
    );

    let held = File::open(&destination).expect("hold existing inode");
    let before = identity(&held.metadata().expect("original identity"));
    modify_existing(&destination, b"different bytes", 0o500).expect("in-place modification");
    assert_eq!(identity(&held.metadata().expect("held identity")), before);
    assert_eq!(
        identity(&regular_metadata(&destination).expect("new metadata")),
        before
    );
    assert_eq!(
        fs::read(&destination).expect("new bytes"),
        b"different bytes"
    );
    assert_eq!(
        regular_metadata(&destination)
            .expect("new mode")
            .permissions()
            .mode()
            & 0o777,
        0o500
    );

    let invalid = directory.path().join("invalid");
    fs::create_dir(&invalid).expect("directory fixture");
    assert!(modify_existing(&invalid, b"bad", 0o700).is_err());
    let linked = directory.path().join("linked");
    std::os::unix::fs::symlink(&destination, &linked).expect("symlink fixture");
    assert!(modify_existing(&linked, b"bad", 0o700).is_err());
    assert!(modify_existing(&directory.path().join("absent"), b"bad", 0o700).is_err());

    let failed = directory.path().join("copy-failure");
    let error = publish(&failed, b"bytes", 0o700, None, |stage| {
        fs::remove_file(stage)
    })
    .expect_err("missing staging source must fail");
    assert!(error.to_string().contains("fixture copy failed"));
    assert!(!failed.exists());
}
