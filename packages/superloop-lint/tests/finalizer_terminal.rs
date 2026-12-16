//! # Test index
//!
//! | Test | Area | Claim |
//! |------|------|-------|
//! | [`citation_sites_terminal_refusal_exits_usage`] | checkeroutput | The CLI refuses terminal stdout before a citation-sites run starts. |
//! | [`export_terminal_refusal_exits_usage`] | checkeroutput | The CLI refuses terminal stdout before an export run starts. |

use std::process::{Command, Stdio};

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(std::path::Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

/// The CLI refuses terminal stdout before a citation-sites run starts.
///
/// ´claim:checkeroutput:citation-sites-terminal-refusal-exits-usage´
/// ´test:integration:citation-sites-terminal-refusal-exits-usage´
#[cfg(unix)]
#[test]
fn citation_sites_terminal_refusal_exits_usage() {
    let pty = nix::pty::openpty(None, None).expect("pseudo-terminal");
    let output = Command::new(env!("CARGO_BIN_EXE_superloop-lint"))
        .arg("citation-sites")
        .arg("--root")
        .arg(root())
        .stdout(Stdio::from(pty.slave))
        .output()
        .expect("citation-sites child");
    assert_eq!(
        output.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// The CLI refuses terminal stdout before an export run starts.
///
/// ´claim:checkeroutput:export-terminal-refusal-exits-usage´
/// ´test:integration:export-terminal-refusal-exits-usage´
#[cfg(unix)]
#[test]
fn export_terminal_refusal_exits_usage() {
    let dir = tempfile::tempdir().expect("temporary export");
    let pty = nix::pty::openpty(None, None).expect("pseudo-terminal");
    let output = Command::new(env!("CARGO_BIN_EXE_superloop-lint"))
        .arg("export")
        .arg("--root")
        .arg(root())
        .arg("--owner")
        .arg("SUPERLOOPLINT")
        .arg("--out")
        .arg(dir.path().join("registry.toml"))
        .stdout(Stdio::from(pty.slave))
        .output()
        .expect("export child");
    assert_eq!(
        output.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!dir.path().join("registry.toml").exists());
}
