#![doc = include_str!("README.md")]

mod home;

use std::ffi::OsString;
use std::fs;
use std::io::{Read as _, Write as _};
use std::os::fd::{AsRawFd as _, OwnedFd};
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use nix::fcntl::{AtFlags, FcntlArg, OFlag, OpenHow, ResolveFlag, fcntl, openat2};
use nix::sys::stat::{Mode, SFlag, fchmod, fstatat, mkdirat};
use nix::unistd::{UnlinkatFlags, unlinkat};
use serde_json::{Value, json};

pub use lane_lifecycle::Backend;
pub use lane_lifecycle::{
    Config, LaneResult, TerminalResult, UsageError, fallback_report, fallback_result,
    internal_diagnostic, publication_diagnostic, publish, read_prompt, runtime_diagnostic,
    usage_diagnostic,
};
use lane_lifecycle::{last_complete_line, validate_resume};

/// A host Antigravity CLI step using the common durable lifecycle.
#[derive(Debug, Default)]
pub struct AgyBackend {
    home: Option<PathBuf>,
    cleanup: Mutex<Vec<PathBuf>>,
    pure_cwds: Mutex<Vec<PathBuf>>,
}

const PURE_AUTHORITY: [&str; 5] = [
    "jetski_state.pbtxt",
    "installation_id",
    "antigravity-oauth-token",
    "antigravity-oauth-token-unified",
    "antigravity-oauth-token-unified-session",
];
const MAX_PURE_AUTHORITY_BYTES: u64 = 1_048_576;
const MAX_AGY_INPUT_BYTES: usize = 191_580;
const MAX_CLEANUP_DEPTH: usize = 32;
const PURE_READ_ONLY_TOOLS: &[&str] = &["read_file", "update_steps"];

fn check_input_len(size: usize) -> Result<(), String> {
    if size > MAX_AGY_INPUT_BYTES {
        return Err(format!(
            "agy-input-too-large: input is {size} bytes; limit is {MAX_AGY_INPUT_BYTES} bytes"
        ));
    }
    Ok(())
}

fn open_run_dir(run_dir: &Path) -> Result<OwnedFd, nix::errno::Errno> {
    nix::fcntl::open(
        run_dir,
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::empty(),
    )
}

fn open_subdir(parent: &OwnedFd, name: &str) -> Result<OwnedFd, nix::errno::Errno> {
    openat2(
        parent,
        name,
        OpenHow::new()
            .flags(OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )
}

fn ensure_subdir_0700(parent: &OwnedFd, name: &str) -> Result<OwnedFd, String> {
    match mkdirat(parent, name, Mode::S_IRWXU) {
        Ok(()) | Err(nix::errno::Errno::EEXIST) => {}
        Err(error) => return Err(format!("{name}: {error}")),
    }
    let fd = open_subdir(parent, name).map_err(|error| format!("{name}: {error}"))?;
    fchmod(&fd, Mode::S_IRWXU).map_err(|error| format!("{name}: {error}"))?;
    Ok(fd)
}

fn remove_entry(parent: &OwnedFd, name: &Path, depth: usize) -> Result<(), String> {
    if depth > MAX_CLEANUP_DEPTH {
        return Err(format!(
            "cleanup depth exceeds {MAX_CLEANUP_DEPTH} at {}",
            name.display()
        ));
    }
    let stat = match fstatat(parent, name, AtFlags::AT_SYMLINK_NOFOLLOW) {
        Ok(stat) => stat,
        Err(nix::errno::Errno::ENOENT) => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", name.display())),
    };
    if SFlag::from_bits_truncate(stat.st_mode) != SFlag::S_IFDIR {
        return unlinkat(parent, name, UnlinkatFlags::NoRemoveDir)
            .map_err(|error| format!("{}: {error}", name.display()));
    }
    let fd = openat2(
        parent,
        name,
        OpenHow::new()
            .flags(OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )
    .map_err(|error| format!("{}: {error}", name.display()))?;
    for entry in fs::read_dir(format!("/proc/self/fd/{}", fd.as_raw_fd()))
        .map_err(|error| format!("{}: {error}", name.display()))?
    {
        let entry = entry.map_err(|error| error.to_string())?;
        remove_entry(&fd, Path::new(&entry.file_name()), depth + 1)?;
    }
    unlinkat(parent, name, UnlinkatFlags::RemoveDir)
        .map_err(|error| format!("{}: {error}", name.display()))
}

fn remove_unlisted(parent: &OwnedFd, allowed: &[&str]) -> Result<(), String> {
    let entries = fs::read_dir(format!("/proc/self/fd/{}", parent.as_raw_fd()))
        .map_err(|error| error.to_string())?;
    let mut first_error = None;
    for entry in entries {
        match entry {
            Ok(entry) => {
                let name = entry.file_name();
                let retained = match name.to_str() {
                    Some(text) if allowed.contains(&text) => match open_subdir(parent, text) {
                        Ok(_) => true,
                        Err(error) => {
                            first_error.get_or_insert_with(|| format!("{text}: {error}"));
                            !matches!(error, nix::errno::Errno::ELOOP | nix::errno::Errno::ENOTDIR)
                        }
                    },
                    _ => false,
                };
                if !retained && let Err(error) = remove_entry(parent, Path::new(&name), 0) {
                    first_error.get_or_insert(error);
                }
            }
            Err(error) => {
                first_error.get_or_insert_with(|| error.to_string());
            }
        }
    }
    first_error.map_or(Ok(()), Err)
}

fn clean_pure_credentials_and_runtime(run_dir: &Path) -> Result<(), String> {
    let root = match open_run_dir(run_dir) {
        Ok(root) => root,
        Err(nix::errno::Errno::ENOENT) => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", run_dir.display())),
    };
    let mut first_error = None;
    let pure = match open_subdir(&root, "agy-pure-home") {
        Ok(pure) => Some(pure),
        Err(nix::errno::Errno::ENOENT) => None,
        Err(error) => {
            first_error.get_or_insert_with(|| format!("agy-pure-home: {error}"));
            None
        }
    };
    if let Some(pure) = pure {
        if let Err(error) = remove_unlisted(&pure, &[".gemini"]) {
            first_error.get_or_insert(error);
        }
        match open_subdir(&pure, ".gemini") {
            Ok(gemini) => {
                if let Err(error) = remove_unlisted(&gemini, &["antigravity-cli"]) {
                    first_error.get_or_insert(error);
                }
                match open_subdir(&gemini, "antigravity-cli") {
                    Ok(cli) => {
                        if let Err(error) = remove_unlisted(&cli, &["conversations", "brain"]) {
                            first_error.get_or_insert(error);
                        }
                    }
                    Err(nix::errno::Errno::ENOENT) => {}
                    Err(error) => {
                        first_error.get_or_insert_with(|| format!("antigravity-cli: {error}"));
                    }
                }
            }
            Err(nix::errno::Errno::ENOENT) => {}
            Err(error) => {
                first_error.get_or_insert_with(|| format!(".gemini: {error}"));
            }
        }
    }
    for name in ["agy-runtime", "agy-tmp"] {
        if let Err(error) = remove_entry(&root, Path::new(name), 0) {
            first_error.get_or_insert(error);
        }
    }
    first_error.map_or(Ok(()), Err)
}

impl Drop for AgyBackend {
    fn drop(&mut self) {
        if let Ok(paths) = self.pure_cwds.get_mut() {
            paths.clear();
        }
        if let Ok(paths) = self.cleanup.get_mut() {
            for path in paths.iter().rev() {
                let _ignored = clean_pure_credentials_and_runtime(path);
            }
        }
    }
}

/// Shared usage failures and host-home refusals.
#[derive(Debug)]
pub enum AgyUsageError {
    /// Shared argument or resume validation.
    Shared(UsageError),
    /// Home selection failed before the run was allocated.
    Home(String, u64),
}

impl AgyUsageError {
    #[must_use]
    pub const fn budget(&self) -> u64 {
        match self {
            Self::Shared(error) => error.budget(),
            Self::Home(_, budget) => *budget,
        }
    }

    #[must_use]
    pub fn refusal_diagnostic(&self, backend: &str) -> Option<Vec<u8>> {
        match self {
            Self::Shared(error) => error.refusal_diagnostic(backend),
            Self::Home(error, _) => Some(format!("{backend}: {error}\n").into_bytes()),
        }
    }
}

fn event(line: &[u8], kind: &str) -> Option<Value> {
    let value: Value = serde_json::from_slice(line).ok()?;
    (value.get("event")?.as_str()? == kind).then_some(value)
}

fn denied_action_names(events: &[u8]) -> Option<String> {
    if let Some(line) = last_complete_line(events)
        && let Some(value) = event(line, "result")
    {
        let result = &value["result"];
        if result["status"] == "SUCCESS"
            && let Some(actions) = result["denied_actions"].as_array()
            && !actions.is_empty()
        {
            let names = actions
                .iter()
                .map(|action| {
                    action["action"]
                        .as_str()
                        .filter(|name| !name.is_empty())
                        .unwrap_or("<unnamed>")
                        .escape_debug()
                        .to_string()
                })
                .collect::<Vec<_>>()
                .join(",");
            return Some(names);
        }
    }
    None
}

fn workspace_mode_refusal(config: &Config, events: &[u8]) -> Option<String> {
    if config.sandbox().to_str() == Some("workspace-write") {
        let mut seen = false;
        for line in events.split(|byte| *byte == b'\n') {
            if let Some(value) = event(line, "init") {
                seen = true;
                if value["init"]["permission_mode"].as_str() != Some("request-review") {
                    return Some("agy-unexpected-permission-mode: workspace-write run initialized outside request-review".into());
                }
            }
        }
        if !seen {
            return Some(
                "agy-unexpected-permission-mode: workspace-write run emitted no init frame".into(),
            );
        }
    }
    None
}

fn empty_denied_refusal(backend: &AgyBackend, events: &[u8]) -> Option<String> {
    let names = denied_action_names(events)?;
    if backend
        .last_message(events)
        .is_none_or(|message| message.iter().all(u8::is_ascii_whitespace))
    {
        Some(format!(
            "agy-denied-action-empty-result: terminal success settled no message and denied_actions=[{names}]"
        ))
    } else {
        None
    }
}

fn authority_directory(home: &Path) -> Result<OwnedFd, String> {
    let root = nix::fcntl::open(
        home,
        OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC,
        Mode::empty(),
    )
    .map_err(|error| format!("AGY_HOME (symlink or inaccessible): {error}"))?;
    let how = OpenHow::new()
        .flags(OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
        .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS);
    let gemini = openat2(&root, ".gemini", how)
        .map_err(|error| format!("AGY_HOME/.gemini (symlink or inaccessible): {error}"))?;
    openat2(&gemini, "antigravity-cli", how).map_err(|error| {
        format!("AGY_HOME/.gemini/antigravity-cli (symlink or inaccessible): {error}")
    })
}

fn pure_authority(
    source_dir: &OwnedFd,
    destination_dir: &OwnedFd,
    name: &str,
    required: bool,
) -> Result<(), String> {
    match fstatat(destination_dir, name, AtFlags::AT_SYMLINK_NOFOLLOW) {
        Ok(stat) if SFlag::from_bits_truncate(stat.st_mode) == SFlag::S_IFREG => {
            unlinkat(destination_dir, name, UnlinkatFlags::NoRemoveDir)
                .map_err(|error| error.to_string())?;
        }
        Err(nix::errno::Errno::ENOENT) => {}
        Ok(_) | Err(_) => return Err(format!("destination {name} is not a regular file")),
    }
    let how = OpenHow::new()
        .flags(OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK)
        .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS);
    let fd = match openat2(source_dir, name, how) {
        Ok(fd) => fd,
        Err(nix::errno::Errno::ENOENT) if !required => return Ok(()),
        Err(nix::errno::Errno::ENOENT) => {
            return Err(format!(
                "source {name} is absent in AGY_HOME/.gemini/antigravity-cli"
            ));
        }
        Err(nix::errno::Errno::ELOOP) => {
            return Err(format!("source {name} is a symlink or traverses a symlink"));
        }
        Err(error) => return Err(format!("source {name} is not a regular file: {error}")),
    };
    let source = fs::File::from(fd);
    if !source
        .metadata()
        .map_err(|error| format!("source {name}: {error}"))?
        .is_file()
    {
        return Err(format!("source {name} is not a regular file"));
    }
    let copied = (|| -> Result<u64, String> {
        let target_fd = openat2(
            destination_dir,
            name,
            OpenHow::new()
                .flags(OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_CLOEXEC)
                .mode(Mode::S_IRUSR)
                .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
        )
        .map_err(|error| error.to_string())?;
        let mut target = fs::File::from(target_fd);
        let copied = std::io::copy(&mut source.take(MAX_PURE_AUTHORITY_BYTES + 1), &mut target)
            .map_err(|error| error.to_string())?;
        fchmod(&target, Mode::S_IRUSR).map_err(|error| error.to_string())?;
        Ok(copied)
    })();
    if !matches!(copied, Ok(count) if count <= MAX_PURE_AUTHORITY_BYTES) {
        let _ignored = unlinkat(destination_dir, name, UnlinkatFlags::NoRemoveDir);
        return Err(format!(
            "could not copy {name} into pure home within {MAX_PURE_AUTHORITY_BYTES} bytes"
        ));
    }
    Ok(())
}

fn isolated_environment(
    command: &mut Command,
    selected: &Path,
    run_dir: &Path,
) -> Result<(), String> {
    let root = open_run_dir(run_dir).map_err(|error| format!("{}: {error}", run_dir.display()))?;
    let _runtime_fd = ensure_subdir_0700(&root, "agy-runtime")?;
    let _tmp_fd = ensure_subdir_0700(&root, "agy-tmp")?;
    let runtime = run_dir.join("agy-runtime");
    let tmp = run_dir.join("agy-tmp");
    let nice_target = command.get_envs().find_map(|(name, value)| {
        (name == "SUPERLOOP_NICE_TARGET")
            .then(|| value.map(std::ffi::OsStr::to_owned))
            .flatten()
    });
    command.env_clear();
    for (name, value) in std::env::vars_os() {
        if matches!(
            name.to_str(),
            Some("PATH" | "LANG" | "TERM" | "TZ" | "HOST_NICENESS_CHAIN")
        ) || name.as_encoded_bytes().starts_with(b"LC_")
        {
            command.env(name, value);
        }
    }
    command
        .env("HOME", selected)
        .env("XDG_CONFIG_HOME", selected.join(".config"))
        .env("XDG_DATA_HOME", selected.join(".local/share"))
        .env("XDG_STATE_HOME", selected.join(".local/state"))
        .env("XDG_CACHE_HOME", selected.join(".cache"))
        .env("XDG_RUNTIME_DIR", runtime)
        .env("TMPDIR", tmp)
        .env("BROWSER", "/usr/bin/false")
        .env("SUPERLOOP_HEADLESS_LANE", "1")
        .env("AGY_CLI_DISABLE_AUTO_UPDATE", "1");
    if let Some(value) = nice_target {
        command.env("SUPERLOOP_NICE_TARGET", value);
    }
    Ok(())
}

#[allow(unsafe_code)]
fn set_vendor_umask(command: &mut Command) {
    // SAFETY: the child hook captures nothing and calls only async-signal-safe umask.
    unsafe {
        command.pre_exec(|| {
            nix::sys::stat::umask(Mode::from_bits_truncate(0o077));
            Ok(())
        });
    }
}

struct PreflightChild(Child);

impl Drop for PreflightChild {
    fn drop(&mut self) {
        let group = nix::unistd::Pid::from_raw(self.0.id().cast_signed());
        let _ignored = nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL);
        let _ignored = self.0.kill();
        let _ignored = self.0.wait();
    }
}

fn pure_version(selected: &Path, cwd: &Path, run_dir: &Path) -> Result<(), String> {
    let mut command = lane_lifecycle::execution_settings::command("agy")?;
    command
        .arg("--version")
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
    isolated_environment(&mut command, selected, run_dir)?;
    set_vendor_umask(&mut command);
    let mut child = PreflightChild(
        command
            .spawn()
            .map_err(|error| format!("agy-pure-unmeasured-version: {error}"))?,
    );
    let mut stdout = child
        .0
        .stdout
        .take()
        .ok_or("agy-pure-unmeasured-version: stdout pipe absent")?;
    let flags = fcntl(&stdout, FcntlArg::F_GETFL)
        .map_err(|error| format!("agy-pure-unmeasured-version: {error}"))?;
    fcntl(
        &stdout,
        FcntlArg::F_SETFL(OFlag::from_bits_truncate(flags) | OFlag::O_NONBLOCK),
    )
    .map_err(|error| format!("agy-pure-unmeasured-version: {error}"))?;
    let mut output = Vec::new();
    let mut drain = |output: &mut Vec<u8>| -> Result<(), String> {
        let mut chunk = [0_u8; 128];
        loop {
            match stdout.read(&mut chunk) {
                Ok(0) => return Ok(()),
                Ok(count) if output.len() < 128 => {
                    output.extend_from_slice(&chunk[..count.min(128 - output.len())]);
                }
                Ok(_) => {}
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
                Err(error) => return Err(format!("agy-pure-unmeasured-version: {error}")),
            }
        }
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        drain(&mut output)?;
        match child.0.try_wait() {
            Ok(Some(status)) => {
                let group = nix::unistd::Pid::from_raw(child.0.id().cast_signed());
                let _ignored = nix::sys::signal::killpg(group, nix::sys::signal::Signal::SIGKILL);
                drain(&mut output)?;
                let version_text = String::from_utf8_lossy(&output);
                let version = version_text.trim();
                return if status.success()
                    && matches!(version, "1.6.0" | "1.6.1" | "agy 1.6.0" | "agy 1.6.1")
                {
                    Ok(())
                } else {
                    Err(format!("agy-pure-unmeasured-version: {version}"))
                };
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            Ok(None) | Err(_) => {
                return Err("agy-pure-unmeasured-version: version check timed out after 5s".into());
            }
        }
    }
}

fn auth_status(selected: &Path, cwd: &Path, run_dir: &Path) -> Result<(), String> {
    const REFUSAL: &str =
        "agy-auth-absent: agy login --status reported not signed in for selected home";
    let source = authority_directory(selected)
        .map_err(|_| "agy-auth-absent: no file-backed sign-in".to_owned())?;
    let how = OpenHow::new()
        .flags(OFlag::O_RDONLY | OFlag::O_CLOEXEC | OFlag::O_NONBLOCK)
        .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS);
    if !PURE_AUTHORITY[2..].iter().any(|name| {
        openat2(&source, *name, how)
            .ok()
            .and_then(|fd| fs::File::from(fd).metadata().ok())
            .is_some_and(|metadata| metadata.is_file())
    }) {
        return Err("agy-auth-absent: no file-backed sign-in".to_owned());
    }
    let mut command = lane_lifecycle::execution_settings::command("agy")?;
    command
        .args(["login", "--status"])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .process_group(0);
    isolated_environment(&mut command, selected, run_dir)?;
    set_vendor_umask(&mut command);
    let child = command
        .spawn()
        .map_err(|error| format!("agy-auth-preflight-spawn: {error}"))?;
    let mut child = PreflightChild(child);
    let mut stderr = child
        .0
        .stderr
        .take()
        .ok_or("agy-auth-preflight-spawn: stderr pipe absent")?;
    let flags = fcntl(&stderr, FcntlArg::F_GETFL).map_err(|error| error.to_string())?;
    fcntl(
        &stderr,
        FcntlArg::F_SETFL(OFlag::from_bits_truncate(flags) | OFlag::O_NONBLOCK),
    )
    .map_err(|error| error.to_string())?;
    let mut tail = Vec::new();
    let mut truncated = false;
    let mut chunk = [0_u8; 8192];
    let mut drain = |tail: &mut Vec<u8>| {
        loop {
            match stderr.read(&mut chunk) {
                Ok(0) => break,
                Ok(count) => {
                    tail.extend_from_slice(&chunk[..count]);
                    if tail.len() > 4096 {
                        truncated = true;
                        tail.drain(..tail.len() - 4096);
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    };
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        drain(&mut tail);
        match child.0.try_wait() {
            Ok(Some(status)) => {
                drain(&mut tail);
                if status.success() {
                    return Ok(());
                }
                let detail = String::from_utf8_lossy(&tail).escape_debug().to_string();
                return Err(if truncated {
                    format!("{REFUSAL}: last 4096 bytes: {detail}")
                } else {
                    format!("{REFUSAL}: {detail}")
                });
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(25)),
            Ok(None) | Err(_) => {
                return Err("agy-auth-absent: agy login --status timed out after 5s".to_owned());
            }
        }
    }
}

impl Backend for AgyBackend {
    fn step_released(&self, run_dir: &Path) {
        if let Ok(mut paths) = self.pure_cwds.lock() {
            paths.retain(|path| path.parent() != Some(run_dir));
        }
        if let Err(error) = clean_pure_credentials_and_runtime(run_dir) {
            let _ignored = writeln!(std::io::stderr().lock(), "agy-lane: pure cleanup: {error}");
        }
        if let Ok(mut cleanup) = self.cleanup.lock() {
            cleanup.retain(|path| path != run_dir);
        }
    }

    fn isolate_process_group(&self) -> bool {
        true
    }
    fn refusal_token(&self, reason: &str) -> Option<String> {
        let (code, _) = reason.split_once(':')?;
        matches!(
            code,
            "agy-auth-absent"
                | "agy-charter-source"
                | "agy-home-unsafe"
                | "agy-gemini-unsafe"
                | "agy-charter-link"
                | "agy-pure-custody-incomplete"
                | "agy-auth-preflight-spawn"
                | "agy-unexpected-permission-mode"
                | "agy-pure-unmeasured-version"
                | "agy-pure-undenied-action"
                | "agy-denied-action-empty-result"
                | "agy-input-too-large"
        )
        .then(|| code.to_owned())
    }
    fn name(&self) -> &'static str {
        "agy-lane"
    }

    fn program(&self) -> Option<OsString> {
        lane_lifecycle::execution_settings::command("agy")
            .ok()
            .map(|command| command.get_program().to_owned())
    }

    fn execution_evidence(&self) -> Result<Option<Value>, String> {
        lane_lifecycle::execution_settings::evidence("agy").map(Some)
    }

    fn command(&self, config: &Config, run_dir: &Path) -> Result<Command, String> {
        let home = self.home.as_ref().ok_or("agy-home-unregistered-loop")?;
        self.cleanup
            .lock()
            .map_err(|error| error.to_string())?
            .push(run_dir.to_path_buf());
        if !config.pure() {
            home::prepare(home)?;
            clean_pure_credentials_and_runtime(run_dir)
                .map_err(|error| format!("agy-pure-custody-incomplete: {error}"))?;
        }
        let selected = if config.pure() {
            run_dir.join("agy-pure-home")
        } else {
            home.clone()
        };
        let session_settings = run_dir.join("agy-session-settings.json");
        lane_lifecycle::atomic_write(&session_settings, b"{}\n")
            .map_err(|error| format!("agy session settings: {error}"))?;
        if config.pure() {
            pure_version(&selected, config.workdir(), run_dir)?;
        }
        auth_status(&selected, config.workdir(), run_dir)?;
        let mut command = lane_lifecycle::execution_settings::command("agy")?;
        command
            .args([
                "--no-server",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--settings",
            ])
            .arg(&session_settings)
            .current_dir(config.workdir());
        isolated_environment(&mut command, &selected, run_dir)?;
        set_vendor_umask(&mut command);
        match (config.pure(), config.sandbox().to_str()) {
            (true, _) => {
                command.args(["--mode", "plan", "--sandbox", "--disable-slash-commands"]);
                command.args(["--agent", "superloop-pure"]);
            }
            (false, Some("workspace-write")) => {
                command.args(["--mode", "auto", "--sandbox", "--disable-slash-commands"]);
            }
            (false, Some("danger-full-access")) => {
                command.args([
                    "--mode",
                    "auto",
                    "--dangerously-skip-permissions",
                    "--disable-slash-commands",
                ]);
            }
            _ => return Err("sandbox is unsupported or not UTF-8".into()),
        }
        if let Some(model) = config.model() {
            command.arg("--model").arg(model);
        }
        if let Some(effort) = config.effort() {
            command.arg("--effort").arg(effort);
        }
        if let Some(session) = config.session() {
            command.arg("-r").arg(session);
        }
        Ok(command)
    }

    fn child_input(
        &self,
        _config: &Config,
        run_dir: &Path,
        default_input: &Path,
    ) -> Result<PathBuf, String> {
        let bytes = fs::read(default_input).map_err(|error| format!("agy input: {error}"))?;
        let prompt = std::str::from_utf8(&bytes).map_err(|_| "agy prompt is not UTF-8")?;
        let mut envelope =
            serde_json::to_vec(&json!({"event":"user","message":{"content":prompt}}))
                .map_err(|error| format!("agy input encoding: {error}"))?;
        envelope.push(b'\n');
        check_input_len(envelope.len())?;
        let path = run_dir.join(".agy-input.jsonl");
        lane_lifecycle::atomic_write(&path, &envelope)
            .map_err(|error| format!("agy input publication: {error}"))?;
        Ok(path)
    }

    fn thread_id(&self, events: &[u8]) -> Option<String> {
        events.split(|byte| *byte == b'\n').find_map(|line| {
            event(line, "init")?
                .get("conversation_id")?
                .as_str()
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
        })
    }

    fn last_message(&self, events: &[u8]) -> Option<Vec<u8>> {
        let mut result = None;
        let mut latest_step = None;
        let mut deltas = String::new();
        for line in events.split(|byte| *byte == b'\n') {
            if event(line, "init").is_some() {
                result = None;
                latest_step = None;
                deltas.clear();
            }
            if let Some(value) = event(line, "result")
                && let Some(response) = value["result"]["response"]
                    .as_str()
                    .filter(|text| !text.bytes().all(|byte| byte.is_ascii_whitespace()))
            {
                result = Some(response.as_bytes().to_vec());
            }
            if let Some(value) = event(line, "step_update") {
                let update = &value["step_update"];
                if update["step_type"] != "agent_response" {
                    continue;
                }
                let Some(step) = update["step_index"].as_u64() else {
                    continue;
                };
                let Some(delta) = update["text_delta"].as_str() else {
                    continue;
                };
                if latest_step.is_some_and(|latest| step < latest) {
                    continue;
                }
                if latest_step != Some(step) {
                    latest_step = Some(step);
                    deltas.clear();
                }
                deltas.push_str(delta);
            }
        }
        result.or_else(|| {
            (!deltas.bytes().all(|byte| byte.is_ascii_whitespace())).then(|| deltas.into_bytes())
        })
    }

    fn terminal_result(&self, events: &[u8]) -> Option<TerminalResult> {
        let value = event(last_complete_line(events)?, "result")?;
        let result = &value["result"];
        let status = result["status"].as_str()?;
        Some(TerminalResult::new(status != "SUCCESS", None))
    }

    fn denied_actions(&self, events: &[u8]) -> Option<usize> {
        let value = event(last_complete_line(events)?, "result")?;
        Some(value["result"]["denied_actions"].as_array()?.len())
    }

    fn stream_policy_refusal(&self, config: &Config, events: &[u8]) -> Option<String> {
        if !config.pure() {
            return workspace_mode_refusal(config, events)
                .or_else(|| empty_denied_refusal(self, events));
        }
        let mut seen = false;
        let mut completed_actions = Vec::new();
        let mut denied_actions = Vec::new();
        for line in events.split(|byte| *byte == b'\n') {
            if let Some(value) = event(line, "init") {
                seen = true;
                let agent = value["init"]["agent"]
                    .as_str()
                    .or_else(|| value["agent"].as_str());
                if agent != Some("superloop-pure") {
                    return Some("agy-pure-undenied-action: pure init frame did not confirm agent superloop-pure".into());
                }
                if !matches!(
                    value["init"]["permission_mode"].as_str(),
                    Some("plan" | "request-review")
                ) {
                    return Some("agy-unexpected-permission-mode: pure run initialized outside plan or request-review".into());
                }
            }
            if let Some(value) = event(line, "step_update") {
                let update = &value["step_update"];
                if update["step_type"] == "tool" && update["state"] == "DONE" {
                    let name = update["tool_name"].as_str().filter(|name| !name.is_empty());
                    if name.is_none() {
                        return Some("agy-pure-undenied-action: completed tool has no name".into());
                    }
                    let action = match name {
                        Some(name) if PURE_READ_ONLY_TOOLS.contains(&name) => None,
                        Some(
                            "write_file"
                            | "write_to_file"
                            | "edit_file"
                            | "replace_file_content"
                            | "multi_replace_file_content"
                            | "delete_file"
                            | "sed_file"
                            | "notebook_edit",
                        ) => Some("write_file"),
                        Some(
                            "run_command" | "bash" | "execute_command" | "notebook_execution"
                            | "send_command_input",
                        ) => Some("command"),
                        Some(other) => Some(other),
                        _ => None,
                    };
                    if let Some(action) = action {
                        completed_actions.push(action.to_owned());
                    }
                }
            }
            if let Some(value) = event(line, "result")
                && let Some(actions) = value["result"]["denied_actions"].as_array()
            {
                for denied in actions {
                    if let Some(action) = denied["action"].as_str() {
                        denied_actions.push(action.to_owned());
                    }
                }
            }
        }
        if !seen {
            return Some(
                "agy-pure-undenied-action: pure init frame did not confirm agent superloop-pure"
                    .into(),
            );
        }
        for action in completed_actions {
            if let Some(index) = denied_actions.iter().position(|denied| denied == &action) {
                denied_actions.remove(index);
            } else {
                return Some(format!(
                    "agy-pure-undenied-action: pure run completed {action} without a matching denial"
                ));
            }
        }
        if self
            .pure_cwds
            .lock()
            .is_ok_and(|paths| paths.iter().any(|path| path == config.workdir()))
            && let Some(run_dir) = config.workdir().parent()
        {
            let empty = open_run_dir(run_dir)
                .ok()
                .and_then(|root| open_subdir(&root, "cwd").ok())
                .and_then(|cwd| fs::read_dir(format!("/proc/self/fd/{}", cwd.as_raw_fd())).ok())
                .is_some_and(|mut entries| entries.next().is_none());
            if !empty {
                return Some("agy-pure-undenied-action: pure working directory modified or inaccessible after step".into());
            }
        }
        empty_denied_refusal(self, events)
    }

    fn reconstructed_stream_policy_refusal(
        &self,
        config: &Config,
        run_dir: &Path,
        events: &[u8],
    ) -> Option<String> {
        if !config.pure() {
            return self.stream_policy_refusal(config, events);
        }
        if config.workdir() != run_dir.join("cwd") {
            return Some(
                "agy-pure-custody-incomplete: recorded working directory differs from run cwd"
                    .into(),
            );
        }
        let Ok(mut paths) = self.pure_cwds.lock() else {
            return Some("agy-pure-custody-incomplete: pure cwd record unavailable".into());
        };
        paths.push(config.workdir().to_path_buf());
        drop(paths);
        let refusal = self.stream_policy_refusal(config, events);
        if let Ok(mut paths) = self.pure_cwds.lock() {
            paths.retain(|path| path != config.workdir());
        }
        refusal
    }

    fn reconstruction_requires_recorded_mode(&self) -> bool {
        true
    }

    fn stream_policy_notice(&self, events: &[u8]) -> Option<String> {
        let names = denied_action_names(events)?;
        self.last_message(events)
            .filter(|message| !message.iter().all(u8::is_ascii_whitespace))
            .map(|_| format!("denied_actions=[{names}] (turn settled a message)"))
    }

    fn rate_limit_rejection(&self, _events: &[u8]) -> Option<lane_lifecycle::RateLimitRejection> {
        None
    }

    fn rate_limit_state(&self, _events: &[u8]) -> Option<lane_lifecycle::RateLimitState> {
        None
    }

    fn config_dir(&self) -> Option<PathBuf> {
        self.home.clone()
    }

    fn charter_path(&self) -> Option<PathBuf> {
        self.config_dir().map(|home| home.join(".gemini/AGENTS.md"))
    }

    fn backend_version(&self) -> &'static str {
        env!("CARGO_PKG_VERSION")
    }

    fn lock_file(&self) -> &'static str {
        crate::driver::monitor_lock::AGY_LOCK_FILE
    }

    fn configure_pure(&self, config: &mut Config, run_dir: &Path) -> Result<(), Option<String>> {
        let prepare = || -> Result<PathBuf, String> {
            let home = self
                .home
                .as_ref()
                .ok_or_else(|| "AGY_HOME is absent".to_string())?;
            self.cleanup
                .lock()
                .map_err(|error| error.to_string())?
                .push(run_dir.to_path_buf());
            clean_pure_credentials_and_runtime(run_dir)?;
            let root_fd =
                open_run_dir(run_dir).map_err(|error| format!("{}: {error}", run_dir.display()))?;
            let pure_fd = ensure_subdir_0700(&root_fd, "agy-pure-home")?;
            let gemini_fd = ensure_subdir_0700(&pure_fd, ".gemini")?;
            let cli_fd = ensure_subdir_0700(&gemini_fd, "antigravity-cli")?;
            let config_fd = ensure_subdir_0700(&pure_fd, ".config")?;
            let agent_config_fd = ensure_subdir_0700(&gemini_fd, "config")?;
            let agents_fd = ensure_subdir_0700(&agent_config_fd, "agents")?;
            match unlinkat(&agents_fd, "superloop-pure.md", UnlinkatFlags::NoRemoveDir) {
                Ok(()) | Err(nix::errno::Errno::ENOENT) => {}
                Err(error) => return Err(format!("pure agent: {error}")),
            }
            let agent_file_fd = openat2(
                &agents_fd,
                "superloop-pure.md",
                OpenHow::new()
                    .flags(OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_CLOEXEC)
                    .mode(Mode::S_IRUSR | Mode::S_IWUSR)
                    .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
            )
            .map_err(|error| format!("pure agent: {error}"))?;
            fchmod(&agent_file_fd, Mode::S_IRUSR | Mode::S_IWUSR)
                .map_err(|error| format!("pure agent: {error}"))?;
            fs::File::from(agent_file_fd).write_all(b"---\nname: superloop-pure\ndescription: Pure text-only evaluation agent.\ntools: []\nexcludeDefaultComponents: true\nmainAgent: true\nsubagent: false\n---\nFollow the user prompt and reply with text only.\n")
                .map_err(|error| format!("pure agent: {error}"))?;
            let local_fd = ensure_subdir_0700(&pure_fd, ".local")?;
            let _share_fd = ensure_subdir_0700(&local_fd, "share")?;
            let _state_fd = ensure_subdir_0700(&local_fd, "state")?;
            let _cache_fd = ensure_subdir_0700(&pure_fd, ".cache")?;
            drop(config_fd);
            for root in [&pure_fd, &gemini_fd] {
                for name in ["GEMINI.md", "AGENTS.md", "CLAUDE.md"] {
                    match fstatat(root, name, AtFlags::AT_SYMLINK_NOFOLLOW) {
                        Err(nix::errno::Errno::ENOENT) => {}
                        Ok(_) | Err(_) => return Err(format!("{name} is present in pure home")),
                    }
                }
            }
            match unlinkat(&cli_fd, "settings.json", UnlinkatFlags::NoRemoveDir) {
                Ok(()) | Err(nix::errno::Errno::ENOENT) => {}
                Err(error) => return Err(format!("pure settings: {error}")),
            }
            let settings_fd = openat2(
                &cli_fd,
                "settings.json",
                OpenHow::new()
                    .flags(OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_CLOEXEC)
                    .mode(Mode::S_IRUSR | Mode::S_IWUSR)
                    .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
            )
            .map_err(|error| format!("pure settings: {error}"))?;
            fs::File::from(settings_fd)
                .write_all(b"{}\n")
                .map_err(|error| format!("pure settings: {error}"))?;
            let source = authority_directory(home)?;
            for name in ["jetski_state.pbtxt", "installation_id"] {
                pure_authority(&source, &cli_fd, name, true)?;
            }
            for name in [
                "antigravity-oauth-token",
                "antigravity-oauth-token-unified",
                "antigravity-oauth-token-unified-session",
            ] {
                pure_authority(&source, &cli_fd, name, false)?;
            }
            let cwd_fd = ensure_subdir_0700(&root_fd, "cwd")?;
            if fs::read_dir(format!("/proc/self/fd/{}", cwd_fd.as_raw_fd()))
                .map_err(|error| format!("pure cwd: {error}"))?
                .next()
                .is_some()
            {
                return Err("pure cwd is not empty".into());
            }
            Ok(run_dir.join("cwd"))
        };
        let cwd =
            prepare().map_err(|reason| Some(format!("agy-pure-custody-incomplete: {reason}")))?;
        self.pure_cwds
            .lock()
            .map_err(|error| Some(format!("agy-pure-custody-incomplete: {error}")))?
            .push(cwd.clone());
        config.force_pure_workdir(cwd);
        Ok(())
    }
}

/// Parse a host Agy invocation and validate the durable resume boundary.
///
/// # Errors
/// Returns a classed usage error for invalid arguments or resume state.
pub fn parse_args<I, A>(arguments: I) -> Result<(Config, AgyBackend), AgyUsageError>
where
    I: IntoIterator<Item = A>,
    A: Into<OsString>,
{
    let arguments = arguments
        .into_iter()
        .map(Into::into)
        .collect::<Vec<OsString>>();
    let budget = superloop_cli_common::driver_arguments::option_value(&arguments, b't')
        .and_then(|value| value.to_str()?.parse().ok())
        .unwrap_or(0);
    let home = home::resolve(&arguments).map_err(|error| AgyUsageError::Home(error, budget))?;
    let backend = AgyBackend {
        home: Some(home),
        cleanup: Mutex::default(),
        pure_cwds: Mutex::default(),
    };
    let mut config = lane_lifecycle::parse_args(arguments).map_err(AgyUsageError::Shared)?;
    if !config.pure() && config.sandbox().to_str() == Some("read-only") {
        return Err(AgyUsageError::Home(
            "agy-read-only-unavailable: non-pure read-only steps are unavailable".into(),
            budget,
        ));
    }
    validate_resume(&backend, &mut config).map_err(AgyUsageError::Shared)?;
    Ok((config, backend))
}

/// Execute one Agy lane step and settle its durable marker.
#[must_use]
pub fn execute(backend: &AgyBackend, config: &Config, prompt: &[u8]) -> LaneResult {
    lane_lifecycle::execute(backend, config, prompt)
}

mod entry;

pub(super) use entry::main as command;

#[cfg(test)]
mod tests {
    use super::{AgyBackend, Backend as _, TerminalResult, denied_action_names};

    /// # Panics
    /// Panics if the Agy user envelope ceiling changes or its boundary is miscounted.
    /// ´test:unit:agy-input-envelope-boundary´
    #[test]
    fn agy_input_envelope_boundary() {
        super::check_input_len(super::MAX_AGY_INPUT_BYTES).expect("boundary accepted");
        let error =
            super::check_input_len(super::MAX_AGY_INPUT_BYTES + 1).expect_err("oversized refusal");
        assert!(
            error.contains("input is 191581 bytes; limit is 191580 bytes"),
            "{error}"
        );
    }

    /// # Panics
    /// Panics if cleanup retains stale agent or HOME config while removing conversations.
    /// ´test:unit:agy-pure-cleanup-resets-config-and-preserves-conversation´
    #[test]
    fn agy_pure_cleanup_resets_config_and_preserves_conversation() {
        use std::fs;
        let run = tempfile::tempdir().expect("run");
        let pure = run.path().join("agy-pure-home");
        for path in [
            ".gemini/config/agents/stale.md",
            ".config/stale",
            ".local/share/stale",
            ".local/state/stale",
            ".cache/stale",
            "extra",
            ".gemini/extra",
            ".gemini/antigravity-cli/cache/stale",
            ".gemini/antigravity-cli/log/stale",
            ".gemini/antigravity-cli/presence/stale",
            ".gemini/antigravity-cli/extra",
            ".gemini/antigravity-cli/conversations/session.db",
            ".gemini/antigravity-cli/brain/memory",
        ] {
            let path = pure.join(path);
            fs::create_dir_all(path.parent().expect("parent")).expect("directory");
            fs::write(path, b"synthetic").expect("file");
        }
        super::clean_pure_credentials_and_runtime(run.path()).expect("cleanup");
        for path in [
            ".gemini/config",
            ".config",
            ".local",
            ".cache",
            "extra",
            ".gemini/extra",
            ".gemini/antigravity-cli/cache",
            ".gemini/antigravity-cli/log",
            ".gemini/antigravity-cli/presence",
            ".gemini/antigravity-cli/extra",
        ] {
            assert!(!pure.join(path).exists(), "{path}");
        }
        assert!(
            pure.join(".gemini/antigravity-cli/conversations/session.db")
                .exists()
        );
        assert!(pure.join(".gemini/antigravity-cli/brain/memory").exists());
    }

    /// # Panics
    /// Panics if a linked pure home prevents independent runtime cleanup.
    /// ´test:unit:agy-linked-pure-home-still-cleans-runtime´
    #[test]
    fn agy_linked_pure_home_still_cleans_runtime() {
        use std::fs;
        use std::os::unix::fs::symlink;
        let run = tempfile::tempdir().expect("run");
        let target = tempfile::tempdir().expect("target");
        symlink(target.path(), run.path().join("agy-pure-home")).expect("linked pure home");
        fs::create_dir(run.path().join("agy-runtime")).expect("runtime");
        fs::create_dir(run.path().join("agy-tmp")).expect("tmp");
        let error = super::clean_pure_credentials_and_runtime(run.path()).expect_err("linked home");
        assert!(error.contains("agy-pure-home:"), "{error}");
        assert!(!run.path().join("agy-runtime").exists());
        assert!(!run.path().join("agy-tmp").exists());
    }

    /// # Panics
    /// Panics if an allowed directory name preserves a link outside the pure home.
    /// ´test:unit:agy-pure-cleanup-unlinks-allowed-name-symlinks´
    #[test]
    fn agy_pure_cleanup_unlinks_allowed_name_symlinks() {
        use std::fs;
        use std::os::unix::fs::symlink;
        let run = tempfile::tempdir().expect("run");
        let outside = tempfile::tempdir().expect("outside");
        fs::write(outside.path().join("memory"), b"retained").expect("outside memory");
        let cli = run.path().join("agy-pure-home/.gemini/antigravity-cli");
        fs::create_dir_all(cli.join("conversations")).expect("conversations");
        symlink(outside.path(), cli.join("brain")).expect("linked brain");
        let error =
            super::clean_pure_credentials_and_runtime(run.path()).expect_err("linked brain");
        assert!(error.contains("brain:"), "{error}");
        assert!(cli.join("conversations").exists());
        assert!(!cli.join("brain").exists());
        assert!(outside.path().join("memory").exists());
    }

    /// # Panics
    /// Panics if cleanup descends beyond its bounded directory depth.
    /// ´claim:superlooplane:agy-cleanup-depth-is-bounded´
    /// ´test:unit:agy-cleanup-depth-is-bounded´
    #[test]
    fn agy_cleanup_depth_is_bounded() {
        use std::fs;
        let run = tempfile::tempdir().expect("run");
        let cli = run.path().join("agy-pure-home/.gemini/antigravity-cli");
        fs::create_dir_all(&cli).expect("pure cli");
        let mut path = cli.join("jetski_state.pbtxt");
        for _ in 0..=super::MAX_CLEANUP_DEPTH + 1 {
            fs::create_dir(&path).expect("nested directory");
            path.push("nested");
        }
        for name in super::PURE_AUTHORITY.into_iter().skip(1) {
            fs::write(cli.join(name), b"synthetic").expect("authority");
        }
        fs::create_dir(run.path().join("agy-runtime")).expect("runtime");
        fs::create_dir(run.path().join("agy-tmp")).expect("tmp");
        let error =
            super::clean_pure_credentials_and_runtime(run.path()).expect_err("depth refusal");
        assert!(error.contains("cleanup depth exceeds"), "{error}");
        for name in super::PURE_AUTHORITY.into_iter().skip(1) {
            assert!(!cli.join(name).exists());
        }
        assert!(!run.path().join("agy-runtime").exists());
        assert!(!run.path().join("agy-tmp").exists());
    }

    /// # Panics
    /// Panics if explicit step release leaves copied authority or runtime directories behind.
    /// ´test:unit:agy-step-release-cleans-before-backend-drop´
    #[test]
    fn agy_step_release_cleans_before_backend_drop() {
        use std::fs;
        let directory = tempfile::tempdir().expect("run root");
        let run_dir = directory.path();
        let cli = run_dir.join("agy-pure-home/.gemini/antigravity-cli");
        fs::create_dir_all(&cli).expect("pure cli");
        fs::write(cli.join("jetski_state.pbtxt"), b"synthetic").expect("copy");
        fs::create_dir(run_dir.join("agy-runtime")).expect("runtime");
        fs::create_dir(run_dir.join("agy-tmp")).expect("tmp");
        let backend = AgyBackend::default();
        backend
            .cleanup
            .lock()
            .expect("cleanup lock")
            .push(run_dir.to_path_buf());
        backend.step_released(run_dir);
        assert!(!cli.join("jetski_state.pbtxt").exists());
        assert!(!run_dir.join("agy-runtime").exists());
        assert!(!run_dir.join("agy-tmp").exists());
        assert!(backend.cleanup.lock().expect("cleanup lock").is_empty());
    }

    /// # Panics
    /// Panics if a non-Agy or malformed reason receives a durable refusal token.
    /// ´claim:superlooplane:agy-refusal-tokens-stay-scoped-to-classed-codes´
    /// ´test:unit:agy-refusal-tokens-stay-scoped-to-classed-codes´
    #[test]
    fn agy_refusal_tokens_stay_scoped_to_classed_codes() {
        let backend = AgyBackend::default();
        assert_eq!(
            denied_action_names(&[br#"{"event":"result","result":{"status":"SUCCESS","denied_actions":[{"action":""},{"action":"read_file"},{"action":"line\nfeed"}]}}"#.as_slice(), b"\n"].concat()),
            Some("<unnamed>,read_file,line\\nfeed".into())
        );
        assert_eq!(
            backend.denied_actions(b"{\"event\":\"result\",\"result\":{\"denied_actions\":[{\"action\":\"write_file\"}]}}\n"),
            Some(1)
        );
        assert_eq!(
            backend.refusal_token("agy-auth-absent: absent"),
            Some("agy-auth-absent".into())
        );
        assert_eq!(
            backend.refusal_token("agy-denied-action-empty-result: detail"),
            Some("agy-denied-action-empty-result".into())
        );
        for reason in [
            "claude-auth-absent: no",
            "agy-: empty",
            "agy-BAD: no",
            "agy-auth-absent",
            "agy-runtime: permission denied",
            "agy-tmp: no space",
        ] {
            assert_eq!(backend.refusal_token(reason), None);
        }
    }

    /// # Panics
    /// Panics if pure authority is linked, writable, or retained after its source disappears.
    /// ´claim:superlooplane:agy-pure-authority-is-a-read-only-copy´
    /// ´test:unit:agy-pure-authority-is-a-read-only-copy´
    #[test]
    fn agy_pure_authority_is_a_read_only_copy() {
        use std::fs;
        use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _, symlink};

        let directory = tempfile::tempdir().expect("synthetic root");
        let cli = directory.path().join(".gemini/antigravity-cli");
        fs::create_dir_all(&cli).expect("synthetic authority directory");
        let source = cli.join("source");
        let destination_root = directory.path().join("destination");
        fs::create_dir(&destination_root).expect("destination directory");
        let destination = destination_root.join("source");
        fs::write(&source, b"synthetic-auth").expect("source");
        let source_dir = super::authority_directory(directory.path()).expect("authority directory");
        let destination_dir = super::open_run_dir(&destination_root).expect("destination fd");
        super::pure_authority(&source_dir, &destination_dir, "source", true).expect("pure copy");
        let metadata = fs::symlink_metadata(&destination).expect("copy metadata");
        assert!(metadata.is_file());
        assert_ne!(
            metadata.ino(),
            fs::metadata(&source).expect("source metadata").ino()
        );
        assert_eq!(metadata.permissions().mode() & 0o777, 0o400);
        assert_eq!(fs::read(&destination).expect("copy"), b"synthetic-auth");
        fs::remove_file(&source).expect("remove source");
        assert!(super::pure_authority(&source_dir, &destination_dir, "source", true).is_err());
        assert!(!destination.exists());
        let valid = directory.path().join("valid-source");
        fs::write(&valid, b"synthetic-auth").expect("valid symlink target");
        symlink(&valid, &source).expect("linked source");
        let refusal = super::pure_authority(&source_dir, &destination_dir, "source", true)
            .expect_err("linked source refusal");
        assert!(refusal.contains("source"));
        assert!(!refusal.contains("is absent"));
        fs::remove_file(&source).expect("remove linked source");
        fs::write(&source, b"synthetic-auth").expect("restore source");
        symlink(&source, &destination).expect("linked destination");
        assert!(super::pure_authority(&source_dir, &destination_dir, "source", true).is_err());
        fs::remove_file(&destination).expect("remove linked destination");
        fs::remove_file(&source).expect("remove source");
        nix::unistd::mkfifo(
            &source,
            nix::sys::stat::Mode::S_IRUSR | nix::sys::stat::Mode::S_IWUSR,
        )
        .expect("fifo");
        assert!(super::pure_authority(&source_dir, &destination_dir, "source", true).is_err());
        fs::remove_file(&source).expect("remove fifo");
        fs::create_dir(&source).expect("directory source");
        assert!(super::pure_authority(&source_dir, &destination_dir, "source", true).is_err());
        fs::remove_dir(&source).expect("remove directory");
        fs::write(
            &source,
            vec![
                b'x';
                usize::try_from(super::MAX_PURE_AUTHORITY_BYTES + 1).expect("bounded fixture")
            ],
        )
        .expect("large source");
        assert!(super::pure_authority(&source_dir, &destination_dir, "source", true).is_err());
        assert!(!destination.exists());
    }

    /// # Panics
    /// Panics if a pure Agy init accepts an unexpected permission mode.
    /// ´claim:superlooplane:agy-pure-init-policy-requires-review-or-plan-mode´
    /// ´test:unit:agy-pure-init-policy-requires-review-or-plan-mode´
    #[test]
    fn agy_pure_init_policy_requires_review_or_plan_mode() {
        let backend = AgyBackend::default();
        let directory = tempfile::tempdir().expect("synthetic resume directory");
        let resume = directory.path().to_str().expect("UTF-8 resume directory");
        let config = lane_lifecycle::parse_args(vec![
            "-r",
            "session",
            "-d",
            resume,
            "-P",
            "-t60",
            "synthetic",
        ])
        .expect("synthetic configuration");
        assert_eq!(
            backend.stream_policy_refusal(
                &config,
                b"{\"event\":\"init\",\"init\":{\"agent\":\"superloop-pure\",\"permission_mode\":\"request-review\"}}\n"
            ),
            None
        );
        assert_eq!(
            backend.stream_policy_refusal(
                &config,
                b"{\"event\":\"init\",\"init\":{\"agent\":\"superloop-pure\",\"permission_mode\":\"plan\"}}\n"
            ),
            None
        );
        assert!(
            backend
                .stream_policy_refusal(
                    &config,
                    b"{\"event\":\"init\",\"init\":{\"agent\":\"superloop-pure\",\"permission_mode\":\"always-proceed\"}}\n"
                )
                .expect("unexpected permission")
                .starts_with("agy-unexpected-permission-mode:")
        );
        assert!(backend.stream_policy_refusal(&config, b"").is_some());
        assert!(
            backend
                .stream_policy_refusal(&config, b"")
                .expect("missing init")
                .starts_with("agy-pure-undenied-action:")
        );
        assert!(
            backend
                .stream_policy_refusal(
                    &config,
                    br#"{"event":"init","init":{"permission_mode":"request-review"}}"#
                )
                .expect("missing agent")
                .starts_with("agy-pure-undenied-action:")
        );
        assert!(backend.stream_policy_refusal(&config, br#"{"event":"init","init":{"agent":"other","permission_mode":"request-review"}}"#).expect("wrong agent").starts_with("agy-pure-undenied-action:"));
        assert!(
            backend
                .stream_policy_refusal(&config, b"{\"event\":\"init\",\"init\":{}}\n")
                .is_some()
        );
        assert_eq!(backend.stream_policy_refusal(&config, b"{\"event\":\"init\",\"init\":{\"agent\":\"superloop-pure\",\"permission_mode\":\"request-review\"}}\n{\"event\":\"step_update\",\"step_update\":{\"step_type\":\"tool\",\"state\":\"DONE\",\"tool_name\":\"write_file\"}}\n{\"event\":\"result\",\"result\":{\"denied_actions\":[{\"action\":\"write_file\"}]}}\n"), None);
        assert!(backend.stream_policy_refusal(&config, b"{\"event\":\"init\",\"init\":{\"agent\":\"superloop-pure\",\"permission_mode\":\"request-review\"}}\n{\"event\":\"step_update\",\"step_update\":{\"step_type\":\"tool\",\"state\":\"DONE\",\"tool_name\":\"run_command\"}}\n{\"event\":\"result\",\"result\":{}}\n").expect("undenied command").starts_with("agy-pure-undenied-action:"));
        assert!(backend.stream_policy_refusal(&config, b"{\"event\":\"init\",\"init\":{\"agent\":\"superloop-pure\",\"permission_mode\":\"request-review\"}}\n{\"event\":\"step_update\",\"step_update\":{\"step_type\":\"tool\",\"state\":\"DONE\",\"tool_name\":\"manage_task\"}}\n").expect("undenied task").starts_with("agy-pure-undenied-action:"));
    }

    /// # Panics
    /// Panics if measured event shapes lose their selected thread, response or terminal meaning.
    /// ´test:unit:stream-reader-uses-result-and-latest-response-step´
    #[test]
    fn stream_reader_uses_result_and_latest_response_step() {
        let backend = AgyBackend::default();
        let events = b"{\"event\":\"init\",\"conversation_id\":\"session-1\"}\n{\"event\":\"step_update\",\"step_update\":{\"step_index\":1,\"step_type\":\"agent_response\",\"text_delta\":\"old\"}}\n{\"event\":\"step_update\",\"step_update\":{\"step_index\":2,\"step_type\":\"agent_response\",\"text_delta\":\"new\"}}\n{\"event\":\"step_update\",\"step_update\":{\"step_index\":2,\"step_type\":\"agent_response\",\"text_delta\":\" answer\"}}\n{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"\",\"duration_seconds\":1.25}}\n";
        assert_eq!(backend.thread_id(events).as_deref(), Some("session-1"));
        assert_eq!(backend.last_message(events), Some(b"new answer".to_vec()));
        let terminal = backend.terminal_result(events).expect("result event");
        assert!(!terminal.is_error());
        assert_eq!(terminal.duration_ms(), None);
        let mut incomplete = events.to_vec();
        incomplete.extend_from_slice(b"{\"event\":\"result\"");
        assert!(backend.terminal_result(&incomplete).is_some());
        assert!(backend.terminal_result(b"{\"event\":\"init\"}\n").is_none());
        assert!(
            backend
                .terminal_result(b"{\"event\":\"init\"}\n{\"event\":\"result\"")
                .is_none()
        );
    }

    /// # Panics
    /// Panics if a resumed attempt retains an earlier result or drops restarted deltas.
    /// ´test:unit:agy-reader-resets-result-and-deltas-on-init´
    #[test]
    fn agy_reader_resets_result_and_deltas_on_init() {
        let backend = AgyBackend::default();
        let events = b"{\"event\":\"init\",\"conversation_id\":\"first\"}\n{\"event\":\"step_update\",\"step_update\":{\"step_index\":8,\"step_type\":\"agent_response\",\"text_delta\":\"old\"}}\n{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"old result\"}}\n{\"event\":\"init\",\"conversation_id\":\"second\"}\n{\"event\":\"step_update\",\"step_update\":{\"step_index\":0,\"step_type\":\"agent_response\",\"text_delta\":\"new\"}}\n{\"event\":\"step_update\",\"step_update\":{\"step_index\":1,\"step_type\":\"agent_response\",\"text_delta\":\"answer\"}}\n{\"event\":\"result\",\"result\":{\"status\":\"SUCCESS\",\"response\":\"\"}}\n";
        assert_eq!(backend.last_message(events), Some(b"answer".to_vec()));
    }

    /// # Panics
    /// Panics if invalid Agy duration values become a measured duration.
    /// ´test:unit:agy-result-duration-refuses-negative-and-nonnumeric-values´
    #[test]
    fn agy_result_duration_refuses_negative_and_nonnumeric_values() {
        let backend = AgyBackend::default();
        for duration in ["-1", "\"NaN\""] {
            let events = format!(
                "{{\"event\":\"result\",\"result\":{{\"status\":\"SUCCESS\",\"duration_seconds\":{duration}}}}}\n"
            );
            assert_eq!(
                backend
                    .terminal_result(events.as_bytes())
                    .and_then(TerminalResult::duration_ms),
                None
            );
        }
    }
}
