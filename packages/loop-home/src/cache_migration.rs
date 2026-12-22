//! Owner-started, descriptor-bound migration of the loop cache junction.

use std::ffi::{OsStr, OsString};
use std::fmt::{self, Write as _};
use std::fs::{self, File};
use std::io;
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use nix::errno::Errno;
use nix::fcntl::{OFlag, OpenHow, RenameFlags, ResolveFlag, open, openat2, renameat2};
use nix::sys::stat::{Mode, fchmod, fstat, mkdirat};

use crate::ensure::{StandardRoot, check_no_acl, require_root, standard_roots};
use crate::mail::worker_provision::count_uid_processes;
use crate::planner::{CommandSpec, IoMode, host_priority_prefixed};
use crate::registry::validate_name;
use crate::{Runner, load_registry, registry_path};

const USAGE: &str = "usage: superloop migrate-cache LOOP {--dry-run|--expect-digest HEX}";

#[derive(Debug)]
struct MigrationFailure {
    path: PathBuf,
    reason: String,
}

impl fmt::Display for MigrationFailure {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "migrate-cache refused: {}: {}",
            self.path.display(),
            self.reason
        )
    }
}

fn refused(path: &Path, reason: impl Into<String>) -> MigrationFailure {
    MigrationFailure {
        path: path.to_path_buf(),
        reason: reason.into(),
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    MoveOld,
    MakeJunction,
    ModeJunction,
    MakeTemporary,
    ModeTemporary,
    MoveFiles,
    MoveCache,
    Complete,
}

impl Phase {
    const fn name(self) -> &'static str {
        match self {
            Self::MoveOld => "move-old",
            Self::MakeJunction => "make-junction",
            Self::ModeJunction => "mode-junction",
            Self::MakeTemporary => "make-temporary",
            Self::ModeTemporary => "mode-temporary",
            Self::MoveFiles => "move-files",
            Self::MoveCache => "move-cache",
            Self::Complete => "complete",
        }
    }

    fn remaining(self) -> &'static [&'static str] {
        const ALL: &[&str] = &[
            "rename old junction to stage",
            "create owner junction",
            "set junction mode 0711",
            "create owner temporary junction",
            "set temporary junction mode 0711",
            "rename stage/tmp to tmp/files",
            "rename stage to cache",
        ];
        match self {
            Self::MoveOld => ALL,
            Self::MakeJunction => &ALL[1..],
            Self::ModeJunction => &ALL[2..],
            Self::MakeTemporary => &ALL[3..],
            Self::ModeTemporary => &ALL[4..],
            Self::MoveFiles => &ALL[5..],
            Self::MoveCache => &ALL[6..],
            Self::Complete => &[],
        }
    }
}

struct Observed {
    phase: Phase,
    partition: OwnedFd,
    junction: Option<OwnedFd>,
    temporary: Option<OwnedFd>,
    stage: Option<OwnedFd>,
    stage_path: PathBuf,
    digest: String,
}

fn directory(
    parent: &OwnedFd,
    name: &OsStr,
    path: &Path,
) -> Result<Option<OwnedFd>, MigrationFailure> {
    let how = OpenHow::new()
        .flags(OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
        .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS);
    match openat2(parent, Path::new(name), how) {
        Ok(fd) => Ok(Some(fd)),
        Err(Errno::ENOENT) => Ok(None),
        Err(error) => Err(refused(path, error.to_string())),
    }
}

fn required<'a>(fd: Option<&'a OwnedFd>, path: &Path) -> Result<&'a OwnedFd, MigrationFailure> {
    fd.ok_or_else(|| refused(path, "required migration stage is absent"))
}

fn owner_mode(fd: &OwnedFd, path: &Path, uid: u32, mode: u32) -> Result<(), MigrationFailure> {
    let stat = fstat(fd).map_err(|error| refused(path, error.to_string()))?;
    if stat.st_uid != uid || stat.st_gid != uid || stat.st_mode & 0o7777 != mode {
        return Err(refused(
            path,
            format!(
                "uid={} gid={} mode={:04o}; expected uid={uid} gid={uid} mode={mode:04o}",
                stat.st_uid,
                stat.st_gid,
                stat.st_mode & 0o7777
            ),
        ));
    }
    check_no_acl(fd, path).map_err(|failure| refused(&failure.path, failure.reason))?;
    Ok(())
}

fn row<'a>(rows: &'a [StandardRoot], path: &Path) -> Result<&'a StandardRoot, MigrationFailure> {
    rows.iter()
        .find(|row| row.path == path)
        .ok_or_else(|| refused(path, "undeclared root"))
}

fn exact(
    fd: &OwnedFd,
    rows: &[StandardRoot],
    path: &Path,
    uid: u32,
) -> Result<(), MigrationFailure> {
    require_root(fd, row(rows, path)?, (0, 0), (uid, uid))
        .map_err(|failure| refused(&failure.path, failure.reason))
}

fn fingerprint(fd: Option<&OwnedFd>) -> Result<String, MigrationFailure> {
    let Some(fd) = fd else {
        return Ok(String::from("absent"));
    };
    let stat = fstat(fd).map_err(|error| refused(Path::new("/proc/self/fd"), error.to_string()))?;
    Ok(format!(
        "{}:{}:{}:{}:{:04o}:{}:{}:{}:{}",
        stat.st_dev,
        stat.st_ino,
        stat.st_uid,
        stat.st_gid,
        stat.st_mode & 0o7777,
        stat.st_mtime,
        stat.st_mtime_nsec,
        stat.st_ctime,
        stat.st_ctime_nsec
    ))
}

fn digest(phase: Phase, fds: &[Option<&OwnedFd>]) -> Result<String, MigrationFailure> {
    let mut statement = phase.name().to_owned();
    for fd in fds {
        let _written = write!(statement, "|{}", fingerprint(*fd)?);
    }
    Ok(crate::mail::journal::digest(statement.as_bytes()))
}

#[allow(clippy::too_many_lines)]
fn observe(home: &Path, name: &str, uid: u32) -> Result<Observed, MigrationFailure> {
    let rows = standard_roots(home, name);
    let partition_path = home.join(".cache/loops");
    let junction_path = partition_path.join(name);
    let stage_path = partition_path.join(format!(".cache-migrate-{name}"));
    let temporary_path = junction_path.join("tmp");
    let cache_path = junction_path.join("cache");
    let files_path = temporary_path.join("files");
    let root = open(
        Path::new("/"),
        OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
        Mode::empty(),
    )
    .map_err(|error| refused(Path::new("/"), error.to_string()))?;
    let relative = partition_path
        .strip_prefix("/")
        .map_err(|error| refused(&partition_path, error.to_string()))?;
    let partition = openat2(
        &root,
        relative,
        OpenHow::new()
            .flags(OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )
    .map_err(|error| refused(&partition_path, error.to_string()))?;
    exact(&partition, &rows, &partition_path, uid)?;
    let junction = directory(&partition, OsStr::new(name), &junction_path)?;
    let stage = directory(
        &partition,
        OsStr::new(&format!(".cache-migrate-{name}")),
        &stage_path,
    )?;
    if let Some(fd) = &stage {
        owner_mode(fd, &stage_path, uid, 0o700)?;
    }
    let old = stage.is_none()
        && junction.as_ref().is_some_and(|fd| {
            fstat(fd).is_ok_and(|stat| stat.st_uid == uid && stat.st_mode & 0o7777 == 0o700)
        });
    if old {
        owner_mode(
            required(junction.as_ref(), &junction_path)?,
            &junction_path,
            uid,
            0o700,
        )?;
    }
    let active_old = if old {
        junction.as_ref()
    } else {
        stage.as_ref()
    };
    let old_files = active_old
        .map(|fd| directory(fd, OsStr::new("tmp"), &stage_path.join("tmp")))
        .transpose()?
        .flatten();
    if let Some(fd) = &old_files {
        owner_mode(fd, &stage_path.join("tmp"), uid, 0o700)?;
    }
    let new_junction = if old { None } else { junction.as_ref() };
    let temporary = new_junction
        .map(|fd| directory(fd, OsStr::new("tmp"), &temporary_path))
        .transpose()?
        .flatten();
    let cache = new_junction
        .map(|fd| directory(fd, OsStr::new("cache"), &cache_path))
        .transpose()?
        .flatten();
    let new_files = temporary
        .as_ref()
        .map(|fd| directory(fd, OsStr::new("files"), &files_path))
        .transpose()?
        .flatten();
    if let Some(fd) = &cache {
        exact(fd, &rows, &cache_path, uid)?;
    }
    if let Some(fd) = &new_files {
        exact(fd, &rows, &files_path, uid)?;
    }
    let phase = if old {
        if old_files.is_none() {
            return Err(refused(
                &junction_path.join("tmp"),
                "old temporary tree is absent",
            ));
        }
        Phase::MoveOld
    } else if stage.is_some() {
        if old_files.is_none() && new_files.is_none() {
            return Err(refused(
                &stage_path.join("tmp"),
                "staged temporary tree is absent",
            ));
        }
        if new_junction.is_none() {
            Phase::MakeJunction
        } else {
            let junction_fd = required(junction.as_ref(), &junction_path)?;
            let stat =
                fstat(junction_fd).map_err(|error| refused(&junction_path, error.to_string()))?;
            if stat.st_uid != 0
                || stat.st_gid != 0
                || !matches!(stat.st_mode & 0o7777, 0o700 | 0o711)
            {
                return Err(refused(
                    &junction_path,
                    "staged junction has wrong owner, group or mode",
                ));
            }
            if stat.st_mode & 0o7777 == 0o700 {
                Phase::ModeJunction
            } else {
                exact(junction_fd, &rows, &junction_path, uid)?;
                if temporary.is_none() {
                    Phase::MakeTemporary
                } else {
                    let temporary_fd = required(temporary.as_ref(), &temporary_path)?;
                    let stat = fstat(temporary_fd)
                        .map_err(|error| refused(&temporary_path, error.to_string()))?;
                    if stat.st_uid != 0
                        || stat.st_gid != 0
                        || !matches!(stat.st_mode & 0o7777, 0o700 | 0o711)
                    {
                        return Err(refused(
                            &temporary_path,
                            "staged temporary junction has wrong owner, group or mode",
                        ));
                    }
                    if stat.st_mode & 0o7777 == 0o700 {
                        Phase::ModeTemporary
                    } else {
                        exact(temporary_fd, &rows, &temporary_path, uid)?;
                        if old_files.is_some() && new_files.is_none() && cache.is_none() {
                            Phase::MoveFiles
                        } else if old_files.is_none() && new_files.is_some() && cache.is_none() {
                            Phase::MoveCache
                        } else {
                            return Err(refused(
                                &stage_path,
                                "stage contents disagree with declared move sequence",
                            ));
                        }
                    }
                }
            }
        }
    } else if let Some(junction_fd) = new_junction {
        exact(junction_fd, &rows, &junction_path, uid)?;
        let temporary_fd = required(temporary.as_ref(), &temporary_path)?;
        exact(temporary_fd, &rows, &temporary_path, uid)?;
        if cache.is_none() || new_files.is_none() {
            return Err(refused(
                &junction_path,
                "stage is absent but migrated children are missing",
            ));
        }
        Phase::Complete
    } else {
        return Err(refused(
            &junction_path,
            "old junction and migration stage are absent",
        ));
    };
    let digest = digest(
        phase,
        &[
            Some(&partition),
            junction.as_ref(),
            stage.as_ref(),
            temporary.as_ref(),
            old_files.as_ref(),
            new_files.as_ref(),
            cache.as_ref(),
        ],
    )?;
    Ok(Observed {
        phase,
        partition,
        junction,
        temporary,
        stage,
        stage_path,
        digest,
    })
}

fn sync(fd: &OwnedFd, path: &Path) -> Result<(), MigrationFailure> {
    nix::unistd::fsync(fd).map_err(|error| refused(path, format!("directory sync failed: {error}")))
}

fn apply_once(seen: &Observed, home: &Path, name: &str) -> Result<(), MigrationFailure> {
    let partition_path = home.join(".cache/loops");
    let junction_path = partition_path.join(name);
    let temporary_path = junction_path.join("tmp");
    let stage_name = seen
        .stage_path
        .file_name()
        .ok_or_else(|| refused(&seen.stage_path, "stage name is absent"))?;
    match seen.phase {
        Phase::MoveOld => {
            renameat2(
                &seen.partition,
                name,
                &seen.partition,
                stage_name,
                RenameFlags::RENAME_NOREPLACE,
            )
            .map_err(|error| refused(&seen.stage_path, error.to_string()))?;
            sync(&seen.partition, &partition_path)
        }
        Phase::MakeJunction => {
            mkdirat(&seen.partition, name, Mode::from_bits_truncate(0o700))
                .map_err(|error| refused(&junction_path, error.to_string()))?;
            sync(&seen.partition, &partition_path)
        }
        Phase::ModeJunction => {
            fchmod(
                required(seen.junction.as_ref(), &junction_path)?,
                Mode::from_bits_truncate(0o711),
            )
            .map_err(|error| refused(&junction_path, error.to_string()))?;
            sync(
                required(seen.junction.as_ref(), &junction_path)?,
                &junction_path,
            )
        }
        Phase::MakeTemporary => {
            mkdirat(
                required(seen.junction.as_ref(), &junction_path)?,
                "tmp",
                Mode::from_bits_truncate(0o700),
            )
            .map_err(|error| refused(&temporary_path, error.to_string()))?;
            sync(
                required(seen.junction.as_ref(), &junction_path)?,
                &junction_path,
            )
        }
        Phase::ModeTemporary => {
            fchmod(
                required(seen.temporary.as_ref(), &temporary_path)?,
                Mode::from_bits_truncate(0o711),
            )
            .map_err(|error| refused(&temporary_path, error.to_string()))?;
            sync(
                required(seen.temporary.as_ref(), &temporary_path)?,
                &temporary_path,
            )
        }
        Phase::MoveFiles => {
            renameat2(
                required(seen.stage.as_ref(), &seen.stage_path)?,
                "tmp",
                required(seen.temporary.as_ref(), &temporary_path)?,
                "files",
                RenameFlags::RENAME_NOREPLACE,
            )
            .map_err(|error| refused(&temporary_path.join("files"), error.to_string()))?;
            sync(
                required(seen.stage.as_ref(), &seen.stage_path)?,
                &seen.stage_path,
            )?;
            sync(
                required(seen.temporary.as_ref(), &temporary_path)?,
                &temporary_path,
            )
        }
        Phase::MoveCache => {
            renameat2(
                &seen.partition,
                stage_name,
                required(seen.junction.as_ref(), &junction_path)?,
                "cache",
                RenameFlags::RENAME_NOREPLACE,
            )
            .map_err(|error| refused(&junction_path.join("cache"), error.to_string()))?;
            sync(&seen.partition, &partition_path)?;
            sync(
                required(seen.junction.as_ref(), &junction_path)?,
                &junction_path,
            )
        }
        Phase::Complete => Ok(()),
    }
}

fn preview(seen: &Observed, home: &Path, name: &str, dry_run: bool) -> serde_json::Value {
    let junction = home.join(".cache/loops").join(name);
    let stage = &seen.stage_path;
    let mut renames = Vec::new();
    if seen.phase == Phase::MoveOld {
        renames.push(serde_json::json!({"from":junction,"to":stage}));
    }
    if matches!(
        seen.phase,
        Phase::MoveOld
            | Phase::MakeJunction
            | Phase::ModeJunction
            | Phase::MakeTemporary
            | Phase::ModeTemporary
            | Phase::MoveFiles
    ) {
        renames.push(serde_json::json!({"from":stage.join("tmp"),"to":junction.join("tmp/files")}));
    }
    if seen.phase != Phase::Complete {
        renames.push(serde_json::json!({"from":stage,"to":junction.join("cache")}));
    }
    serde_json::json!({
        "schema":1,
        "command":"migrate-cache",
        "loop":name,
        "dry_run":dry_run,
        "phase":seen.phase.name(),
        "stage":stage,
        "steps":seen.phase.remaining(),
        "renames":renames,
        "preview_sha256":seen.digest,
    })
}

fn held_runs_root(path: &Path) -> Result<File, MigrationFailure> {
    let root = open(
        Path::new("/"),
        OFlag::O_PATH | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC,
        Mode::empty(),
    )
    .map_err(|error| refused(Path::new("/"), error.to_string()))?;
    let relative = path
        .strip_prefix("/")
        .map_err(|error| refused(path, error.to_string()))?;
    let held = openat2(
        &root,
        relative,
        OpenHow::new()
            .flags(OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC)
            .resolve(ResolveFlag::RESOLVE_BENEATH | ResolveFlag::RESOLVE_NO_SYMLINKS),
    )
    .map_err(|error| refused(path, format!("runs-root open: {error}")))?;
    owner_mode(&held, path, 0, 0o711)?;
    Ok(File::from(held))
}

fn quiescence(runs_root: &Path, uid: u32) -> Result<serde_json::Value, MigrationFailure> {
    let held = held_runs_root(runs_root)?;
    quiescence_with_reader(
        &held,
        runs_root,
        uid,
        &superloop_cli_common::bound_roots::read_proc_stat,
    )
}

fn quiescence_with_reader(
    held: &File,
    runs_root: &Path,
    uid: u32,
    reader: &impl Fn(u32) -> io::Result<Vec<u8>>,
) -> Result<serde_json::Value, MigrationFailure> {
    let scan = superloop_cli_common::bound_roots::scan_with_reader(
        held,
        &[PathBuf::from("/")],
        Some(uid),
        reader,
    )
    .map_err(|kind| {
        refused(
            runs_root,
            format!("lane-driver measurement refused: {kind}"),
        )
    })?;
    if scan.status != 0 {
        let refusal = if scan.status == 1 {
            &scan.report["failures"]
        } else {
            &scan.report["refusal"]
        };
        return Err(refused(
            runs_root,
            format!("lane-driver measurement refused: {refusal}"),
        ));
    }
    let processes = count_uid_processes(Path::new("/proc"), uid).map_err(|error| {
        refused(
            Path::new("/proc"),
            format!("loop process census failed: {error}"),
        )
    })?;
    if processes > 0 {
        return Err(refused(
            Path::new("/proc"),
            format!("quiescence failed: loop-uid-processes={processes}"),
        ));
    }
    Ok(serde_json::json!({
        "runs_scanned": scan.counts.runs_scanned,
        "loop_owned_runs_scanned": scan.counts.loop_owned_runs_scanned,
        "lane_drivers": scan.counts.lane_drivers,
        "loop_uid_processes": processes,
    }))
}

fn migrate(
    home: &Path,
    name: &str,
    uid: u32,
    runs_root: &Path,
    expected: Option<&str>,
) -> Result<serde_json::Value, MigrationFailure> {
    let first = observe(home, name, uid)?;
    let mut report = preview(&first, home, name, expected.is_none());
    let Some(expected) = expected else {
        report["quiescence"] = quiescence(runs_root, uid)?;
        return Ok(report);
    };
    if expected != first.digest {
        return Err(refused(
            &first.stage_path,
            "preview_sha256 differs; repeat --dry-run",
        ));
    }
    // Re-measure immediately before the first rename, after digest validation.
    let measured = quiescence(runs_root, uid)?;
    let mut seen = first;
    for _step in 0..7 {
        if seen.phase == Phase::Complete {
            report = preview(&seen, home, name, false);
            report["quiescence"] = measured;
            return Ok(report);
        }
        apply_once(&seen, home, name)?;
        seen = observe(home, name, uid)?;
    }
    if seen.phase == Phase::Complete {
        report = preview(&seen, home, name, false);
        report["quiescence"] = measured;
        Ok(report)
    } else {
        Err(refused(
            &seen.stage_path,
            "migration stage did not reach completion",
        ))
    }
}

fn valid_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

/// Run the owner-side migration command through the same namespace-root route as ensure.
#[allow(clippy::too_many_lines)]
pub(crate) fn public_entry<R: Runner, W: io::Write, E: io::Write>(
    arguments: &[OsString],
    runner: &mut R,
    output: &mut W,
    error: &mut E,
) -> u8 {
    let (name, expected) = match arguments {
        [name, flag] if flag == "--dry-run" => (name, None),
        [name, flag, digest]
            if flag == "--expect-digest" && digest.to_str().is_some_and(valid_digest) =>
        {
            (name, digest.to_str())
        }
        _ => {
            let _written = writeln!(error, "{USAGE}");
            return 2;
        }
    };
    let Some(name) = name.to_str() else {
        let _written = writeln!(error, "{USAGE}");
        return 2;
    };
    if let Err(failure) = validate_name(name) {
        let _written = writeln!(error, "migrate-cache refused: {failure}");
        return 2;
    }
    let caller = nix::unistd::Uid::effective().as_raw();
    if crate::ancestor::Owners::current(0).is_ok_and(|owners| !owners.is_initial() && caller != 0) {
        let _written = writeln!(
            error,
            "migrate-cache refused: run this command as the host owner, outside the loop entry"
        );
        return 2;
    }
    let home = match crate::app::caller_home(std::env::var_os("HOME").as_deref()) {
        Ok(home) => home,
        Err(failure) => {
            let _written = writeln!(error, "migrate-cache refused: {failure}");
            return 2;
        }
    };
    match fs::symlink_metadata(&home) {
        Ok(metadata) if metadata.uid() == caller => {}
        Ok(_) => {
            let _written = writeln!(
                error,
                "migrate-cache refused: {}: run this command as the host owner, outside the loop entry",
                home.display()
            );
            return 2;
        }
        Err(failure) => {
            let _written = writeln!(
                error,
                "migrate-cache refused: {}: {failure}",
                home.display()
            );
            return 2;
        }
    }
    let registry = match load_registry(&registry_path(
        std::env::var_os("ENTER_LOOP_REGISTRY").as_deref(),
        &home,
    )) {
        Ok(registry) => registry,
        Err(failure) => {
            let _written = writeln!(error, "migrate-cache refused: {failure}");
            return 2;
        }
    };
    let record = match registry.row(name, &home) {
        Ok(record) => record,
        Err(failure) => {
            let _written = writeln!(error, "migrate-cache refused: {failure}");
            return 2;
        }
    };
    let default_runs = home.join(".var/loops").join(name).join("runs");
    let runs_root = registry.runs_root(name).unwrap_or(&default_runs);
    if registry
        .matching_runs_root(&home, runs_root)
        .ok()
        .as_deref()
        != Some(name)
    {
        let _written = writeln!(
            error,
            "migrate-cache refused: {}: runs root does not identify this loop alone",
            runs_root.display()
        );
        return 2;
    }
    let executable = match crate::app::entry_executable() {
        Ok(executable) => executable,
        Err(failure) => {
            let _written = writeln!(error, "migrate-cache refused: {failure}");
            return 1;
        }
    };
    let podman = match crate::app::resolve_podman(
        std::env::var_os("ENTER_LOOP_PODMAN"),
        std::env::var_os("PATH").as_deref(),
    ) {
        Ok(podman) => podman,
        Err(failure) => {
            let _written = writeln!(error, "migrate-cache refused: {failure}");
            return 1;
        }
    };
    let mut args = vec![
        String::from("unshare"),
        executable.to_string_lossy().into_owned(),
        String::from("_migrate-cache"),
        record.uid.to_string(),
        record.name.clone(),
        home.to_string_lossy().into_owned(),
        runs_root.to_string_lossy().into_owned(),
    ];
    match expected {
        None => args.push(String::from("--dry-run")),
        Some(digest) => {
            args.push(String::from("--expect-digest"));
            args.push(digest.to_owned());
        }
    }
    let plan = CommandSpec::new(
        "migrate-cache",
        host_priority_prefixed(&record, &executable, &podman, args),
        IoMode::Capture,
    );
    let execution = runner.run(&plan);
    match execution {
        Ok(result) => {
            let _written = output.write_all(&result.stdout);
            let _written = error.write_all(&result.stderr);
            u8::try_from(result.status).unwrap_or(1)
        }
        Err(failure) => {
            let _written = writeln!(
                error,
                "migrate-cache refused: {}: {}",
                home.display(),
                failure.detail
            );
            1
        }
    }
}

/// Private namespace-root migration step; direct loop-UID invocation refuses.
pub(crate) fn private_entry<W: io::Write, E: io::Write>(
    arguments: &[OsString],
    output: &mut W,
    error: &mut E,
) -> u8 {
    let [uid, name, home, runs_root, flag, tail @ ..] = arguments else {
        let _written = writeln!(error, "{USAGE}");
        return 2;
    };
    let parsed = uid.to_str().and_then(|value| value.parse::<u32>().ok());
    let name = name.to_str();
    let expected = match (flag.to_str(), tail) {
        (Some("--dry-run"), []) => Some(None),
        (Some("--expect-digest"), [digest]) => digest
            .to_str()
            .filter(|value| valid_digest(value))
            .map(Some),
        _ => None,
    };
    let (Some(uid), Some(name), Some(expected)) = (parsed, name, expected) else {
        let _written = writeln!(error, "{USAGE}");
        return 2;
    };
    if nix::unistd::Uid::effective().as_raw() != 0 {
        let _written = writeln!(
            error,
            "migrate-cache refused: namespace root required before identity drop"
        );
        return 1;
    }
    let home = PathBuf::from(home);
    let runs_root = PathBuf::from(runs_root);
    if validate_name(name).is_err() || !home.is_absolute() || !runs_root.is_absolute() {
        let _written = writeln!(error, "{USAGE}");
        return 2;
    }
    match migrate(&home, name, uid, &runs_root, expected) {
        Ok(report) => match writeln!(output, "{report}") {
            Ok(()) => 0,
            Err(failure) => {
                let _written = writeln!(error, "migrate-cache refused: output: {failure}");
                1
            }
        },
        Err(failure) => {
            let _written = writeln!(error, "{failure}");
            1
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write as _;
    use std::os::fd::AsRawFd as _;
    use std::os::unix::fs::{PermissionsExt as _, chown};
    use std::process::Command;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT: AtomicU64 = AtomicU64::new(0);
    const CHILD: &str = "LOOP_CACHE_MIGRATION_FIXTURE";
    const BUSY_CHILD: &str = "LOOP_CACHE_MIGRATION_BUSY_FIXTURE";
    const PUBLIC_CHILD: &str = "LOOP_CACHE_MIGRATION_PUBLIC_FIXTURE";
    const PREP_CHILD: &str = "LOOP_CACHE_MIGRATION_PREP_FIXTURE";
    const LOCK_CHILD: &str = "LOOP_CACHE_MIGRATION_LOCK_FIXTURE";
    const LOOP_UID: u32 = 41001;

    struct NoRunner;

    fn proc_stat(state: &str) -> Vec<u8> {
        let mut fields = vec!["0"; 20];
        fields[0] = state;
        fields[19] = "42";
        format!("123 (fixture) {}", fields.join(" ")).into_bytes()
    }

    /// Migration accepts a dead holder, refuses a live one, and names uncertain proc evidence.
    ///
    /// # Panics
    /// Panics only if fixture setup or one of the three migration verdicts fails.
    ///
    /// ´claim:loophome:migration-proc-evidence-has-three-verdicts´
    /// ´test:unit:migration-proc-evidence-has-three-verdicts´
    #[test]
    fn migration_proc_evidence_has_three_verdicts() {
        let root = std::env::temp_dir().join(format!(
            "migration-proc-evidence-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let run = root.join("recorded");
        fs::create_dir_all(&run).expect("run directory");
        fs::write(run.join(".codex-lane.lock"), b"123\n").expect("driver lock");
        fs::write(
            run.join("bound-roots.json"),
            br#"{"schema":1,"roots":["/clone"]}"#,
        )
        .expect("bound roots");
        let held = File::open(&root).expect("held runs root");
        let alive = quiescence_with_reader(&held, &root, u32::MAX, &|_| Ok(proc_stat("R")))
            .expect_err("live holder refuses migration");
        assert!(alive.to_string().contains("bound-roots-live"));
        let dead = quiescence_with_reader(&held, &root, u32::MAX, &|_| Ok(proc_stat("Z")))
            .expect("dead holder permits migration measurement");
        assert_eq!(dead["lane_drivers"], 0);
        let unknown = quiescence_with_reader(&held, &root, u32::MAX, &|_| {
            Err(io::Error::from(io::ErrorKind::PermissionDenied))
        })
        .expect_err("unreadable process refuses migration");
        assert!(unknown.to_string().contains("bound-roots-process"));
        assert!(unknown.to_string().contains("123"));
        assert!(unknown.to_string().contains("stat read"));
        fs::remove_dir_all(&root).expect("fixture cleanup");
    }

    impl Runner for NoRunner {
        fn run(
            &mut self,
            _command: &CommandSpec,
        ) -> Result<crate::runner::CommandOutput, crate::runner::RunError> {
            panic!("a refused public migration must not launch a child")
        }
    }

    fn mode(path: &Path, value: u32) {
        fs::set_permissions(path, fs::Permissions::from_mode(value)).expect("fixture mode");
    }

    fn loop_owner(path: &Path) {
        chown(path, Some(LOOP_UID), Some(LOOP_UID)).expect("fixture loop owner");
    }

    fn fixture(home: &Path) -> Vec<StandardRoot> {
        for (name, value) in [(".var", 0o711), (".cache", 0o711), (".config", 0o700)] {
            let path = home.join(name);
            fs::create_dir(&path).expect("class root");
            mode(&path, value);
        }
        let rows = standard_roots(home, "alpha");
        crate::ensure::ensure_roots(&rows, (0, 0), (LOOP_UID, LOOP_UID), &mut Vec::new())
            .expect("new layout fixture");
        let junction = home.join(".cache/loops/alpha");
        fs::remove_dir_all(junction.join("cache")).expect("remove new cache");
        fs::remove_dir_all(junction.join("tmp")).expect("remove new temporary junction");
        loop_owner(&junction);
        mode(&junction, 0o700);
        let temporary = junction.join("tmp");
        fs::create_dir(&temporary).expect("old temporary root");
        loop_owner(&temporary);
        mode(&temporary, 0o700);
        let checkout = junction.join("checkout");
        fs::create_dir(&checkout).expect("old checkout");
        loop_owner(&checkout);
        mode(&checkout, 0o755);
        let object = checkout.join("object");
        fs::write(&object, b"private bare object").expect("old object");
        loop_owner(&object);
        mode(&object, 0o644);
        let bundle = temporary.join("bundle");
        fs::write(&bundle, b"selected bundle").expect("old bundle");
        loop_owner(&bundle);
        mode(&bundle, 0o644);
        rows
    }

    fn assert_stage_blocks_entry(home: &Path, rows: &[StandardRoot], stage: &Path) {
        let inspection = crate::ensure::inspect_roots(rows, (0, 0), (LOOP_UID, LOOP_UID));
        assert_eq!(inspection.status(), 4);
        let json = inspection.to_json();
        assert!(json.contains(&stage.to_string_lossy().to_string()));
        assert!(json.contains("superloop migrate-cache alpha --dry-run"));

        let report_path = home.join("stage-inspection-report");
        fs::write(&report_path, b"").expect("inspection report fixture");
        let arguments = [
            OsString::from(LOOP_UID.to_string()),
            OsString::from("alpha"),
            home.as_os_str().to_os_string(),
            report_path.as_os_str().to_os_string(),
        ];
        assert_eq!(
            crate::ensure::inspect_roots_entry(arguments, &mut Vec::new()),
            4
        );
        let audit = crate::verify::RootAudit::parse(&fs::read(&report_path).expect("report bytes"))
            .expect("verify reads inspection status");
        assert_eq!(audit.status, 4);
        assert!(
            audit
                .rows_json
                .contains(&stage.to_string_lossy().to_string())
        );
        assert!(
            audit
                .rows_json
                .contains("superloop migrate-cache alpha --dry-run")
        );

        let junction = home.join(".cache/loops/alpha");
        let before = [
            junction.exists(),
            junction.join("cache").exists(),
            junction.join("tmp/files").exists(),
            junction.join("tmp/lanes").exists(),
            junction.join("tmp/session").exists(),
        ];
        let mut report = Vec::new();
        let refusal = crate::ensure::ensure_roots(rows, (0, 0), (LOOP_UID, LOOP_UID), &mut report)
            .expect_err("stage blocks preparation");
        assert_eq!(refusal.path, stage);
        assert!(
            refusal
                .reason
                .contains("superloop migrate-cache alpha --dry-run")
        );
        assert!(report.is_empty(), "stage refusal made no correction report");
        let inspection_bytes = fs::read(&report_path).expect("inspection bytes");
        let mut entry_error = Vec::new();
        assert_eq!(
            crate::ensure::ensure_roots_entry(
                [
                    OsString::from(LOOP_UID.to_string()),
                    OsString::from("alpha"),
                    home.as_os_str().to_os_string(),
                    report_path.as_os_str().to_os_string(),
                ],
                &mut entry_error,
            ),
            2
        );
        assert!(
            String::from_utf8_lossy(&entry_error)
                .contains("superloop migrate-cache alpha --dry-run")
        );
        assert_eq!(
            fs::read(&report_path).expect("unmodified report"),
            inspection_bytes
        );
        assert_eq!(
            before,
            [
                junction.exists(),
                junction.join("cache").exists(),
                junction.join("tmp/files").exists(),
                junction.join("tmp/lanes").exists(),
                junction.join("tmp/session").exists(),
            ],
            "stage refusal created no root"
        );
        assert!(stage.exists(), "stage survives entry refusal");
    }

    #[allow(clippy::too_many_lines, unsafe_code)]
    fn inside(home: &Path) {
        let rows = fixture(home);
        let runs_root = home.join(".var/loops/alpha/runs");
        if std::env::var_os(PREP_CHILD).is_some() {
            let owner_run = runs_root.join("owner-readable");
            fs::create_dir(&owner_run).expect("owner-readable run");
            fs::write(
                owner_run.join("bound-roots.json"),
                br#"{"schema":1,"roots":["/"]}"#,
            )
            .expect("owner run record");
            let boxed_run = runs_root.join("boxed");
            fs::create_dir(&boxed_run).expect("boxed run");
            fs::write(
                boxed_run.join("bound-roots.json"),
                br#"{"schema":1,"roots":["/"]}"#,
            )
            .expect("boxed run record");
            let lock = boxed_run.join(".codex-lane.lock");
            fs::write(
                &lock,
                std::env::var_os(LOCK_CHILD)
                    .expect("lock bytes")
                    .as_encoded_bytes(),
            )
            .expect("boxed lock");
            loop_owner(&lock);
            loop_owner(&boxed_run);
            mode(&boxed_run, 0o700);
            return;
        }
        let image = fs::File::open(std::env::current_exe().expect("test image path"))
            .expect("open test image before identity drop");
        // SAFETY: this test-owned image descriptor is deliberately inherited by the one child.
        assert_eq!(
            unsafe { libc::fcntl(image.as_raw_fd(), libc::F_SETFD, 0) },
            0
        );
        let public_child = Command::new("/usr/bin/setpriv")
            .args([
                "--reuid=41001",
                "--regid=41001",
                "--clear-groups",
                &format!("/proc/self/fd/{}", image.as_raw_fd()),
                "--exact",
                "tests::standard_roots_pin_all_table_rows",
                "--nocapture",
            ])
            .env(PUBLIC_CHILD, "1")
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .expect("public migration under loop identity");
        // SAFETY: restore close-on-exec on the test-owned descriptor before later children start.
        assert_eq!(
            unsafe { libc::fcntl(image.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) },
            0
        );
        let public_child = public_child
            .wait_with_output()
            .expect("public refusal output");
        assert!(
            public_child.status.success(),
            "stdout: {} stderr: {}",
            String::from_utf8_lossy(&public_child.stdout),
            String::from_utf8_lossy(&public_child.stderr)
        );
        let old = home.join(".cache/loops/alpha");
        let stage = home.join(".cache/loops/.cache-migrate-alpha");
        let before = fs::metadata(&old).expect("old root");
        let inspected = crate::ensure::inspect_roots(&rows, (0, 0), (LOOP_UID, LOOP_UID));
        assert_eq!(inspected.status(), 4);
        assert!(
            inspected
                .to_json()
                .contains("superloop migrate-cache alpha --dry-run")
        );
        assert_eq!(
            fs::metadata(&old)
                .expect("unchanged inspection")
                .ctime_nsec(),
            before.ctime_nsec()
        );

        if std::env::var_os(BUSY_CHILD).is_some() {
            let mut output = Vec::new();
            let mut error = Vec::new();
            assert_eq!(
                private_entry(
                    &[
                        OsString::from(LOOP_UID.to_string()),
                        OsString::from("alpha"),
                        home.as_os_str().to_os_string(),
                        runs_root.as_os_str().to_os_string(),
                        OsString::from("--dry-run"),
                    ],
                    &mut output,
                    &mut error,
                ),
                1
            );
            let reason = String::from_utf8_lossy(&error);
            assert!(reason.contains("loop-uid-processes="), "{reason}");
            assert!(!reason.contains("loop-uid-processes=0"), "{reason}");
            assert!(!stage.exists());
            return;
        }
        let owner_run = runs_root.join("owner-readable");
        fs::create_dir(&owner_run).expect("owner-readable run");
        fs::write(
            owner_run.join("bound-roots.json"),
            br#"{"schema":1,"roots":["/"]}"#,
        )
        .expect("owner run record");
        let boxed_run = runs_root.join("boxed");
        fs::create_dir(&boxed_run).expect("boxed run");
        fs::write(
            boxed_run.join("bound-roots.json"),
            br#"{"schema":1,"roots":["/"]}"#,
        )
        .expect("boxed run record");
        let lock = boxed_run.join(".codex-lane.lock");
        fs::write(&lock, format!("{}\n", std::process::id())).expect("live driver lock");
        loop_owner(&lock);
        loop_owner(&boxed_run);
        mode(&boxed_run, 0o700);
        let live = migrate(home, "alpha", LOOP_UID, &runs_root, None)
            .expect_err("live boxed driver refuses before rename");
        assert!(live.reason.contains("boxed"), "{live}");
        assert!(!stage.exists());
        fs::write(&lock, format!("{}\n", u32::MAX)).expect("dead driver lock");
        let clear =
            migrate(home, "alpha", LOOP_UID, &runs_root, None).expect("dead driver previews");
        assert_eq!(clear["quiescence"]["runs_scanned"], 2);
        assert_eq!(clear["quiescence"]["loop_owned_runs_scanned"], 1);
        fs::write(&lock, format!("{}\n{}\n", u32::MAX, std::process::id()))
            .expect("live child lock");
        let child = migrate(home, "alpha", LOOP_UID, &runs_root, None)
            .expect_err("live child under dead driver refuses");
        assert!(child.reason.contains("boxed"), "{child}");
        assert!(!stage.exists());
        fs::write(&lock, b"invalid lock").expect("malformed lock");
        let malformed = migrate(home, "alpha", LOOP_UID, &runs_root, None)
            .expect_err("malformed evidence refuses");
        assert!(malformed.reason.contains("bound-roots-lock"), "{malformed}");
        assert!(malformed.reason.contains("boxed"), "{malformed}");
        assert!(!stage.exists());
        fs::write(&lock, format!("{}\n", u32::MAX)).expect("restore dead lock");
        let private_arguments = vec![
            OsString::from(LOOP_UID.to_string()),
            OsString::from("alpha"),
            home.as_os_str().to_os_string(),
            runs_root.as_os_str().to_os_string(),
            OsString::from("--dry-run"),
        ];
        let mut private_output = Vec::new();
        let mut private_error = Vec::new();
        assert_eq!(
            private_entry(&private_arguments, &mut private_output, &mut private_error),
            0
        );
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&private_output).expect("owner preview")["phase"],
            "move-old"
        );
        assert!(!stage.exists());

        let first = migrate(home, "alpha", LOOP_UID, &runs_root, None).expect("preview");
        assert_eq!(first["phase"], "move-old");
        assert_eq!(first["renames"].as_array().expect("renames").len(), 3);
        let preview_digest = first["preview_sha256"].as_str().expect("digest");
        fs::write(old.join("added"), b"new top-level entry").expect("drift");
        assert!(migrate(home, "alpha", LOOP_UID, &runs_root, Some(preview_digest)).is_err());
        assert!(!stage.exists(), "stale preview made no rename");
        fs::remove_file(old.join("added")).expect("restore old tree");

        let seen = observe(home, "alpha", LOOP_UID).expect("initial phase");
        apply_once(&seen, home, "alpha").expect("move old root into named stage");
        assert!(stage.is_dir());
        assert_stage_blocks_entry(home, &rows, &stage);
        let resumed = migrate(home, "alpha", LOOP_UID, &runs_root, None).expect("stage preview");
        assert_eq!(resumed["phase"], "make-junction");
        assert_eq!(resumed["stage"], stage.to_string_lossy().as_ref());
        let stage_refusal = migrate(home, "alpha", LOOP_UID, &runs_root, Some(preview_digest))
            .expect_err("pre-stage digest cannot authorize a resumed stage");
        assert_eq!(stage_refusal.path, stage);
        assert!(
            stage.join("checkout/object").is_file(),
            "refused stage retains material"
        );
        let digest = resumed["preview_sha256"].as_str().expect("stage digest");
        let done =
            migrate(home, "alpha", LOOP_UID, &runs_root, Some(digest)).expect("resume stage");
        assert_eq!(done["phase"], "complete");
        assert!(!stage.exists());
        assert_eq!(
            fs::read(old.join("cache/checkout/object")).expect("moved object"),
            b"private bare object"
        );
        assert_eq!(
            fs::read(old.join("tmp/files/bundle")).expect("moved bundle"),
            b"selected bundle"
        );
        assert_eq!(
            fs::metadata(old.join("cache")).expect("cache").mode() & 0o7777,
            0o700
        );
        assert_eq!(
            fs::metadata(old.join("tmp/files")).expect("files").mode() & 0o7777,
            0o700
        );
        let fresh_cache = old.join("cache/fresh");
        let fresh_files = old.join("tmp/files/fresh");
        for parent in [old.join("cache"), old.join("tmp/files")] {
            let made = Command::new("/usr/bin/setpriv")
                .current_dir(parent)
                .args([
                    "--reuid=41001",
                    "--regid=41001",
                    "--clear-groups",
                    "/bin/sh",
                    "-c",
                    "umask 0022; mkdir fresh; printf bytes > fresh/file",
                ])
                .output()
                .expect("loop writes beneath private child");
            assert!(
                made.status.success(),
                "{}",
                String::from_utf8_lossy(&made.stderr)
            );
        }
        for path in [&fresh_cache, &fresh_files] {
            assert_eq!(
                fs::metadata(path).expect("fresh directory").mode() & 0o7777,
                0o755
            );
            assert_eq!(
                fs::metadata(path.join("file")).expect("fresh file").mode() & 0o7777,
                0o644
            );
        }
        for (private_root, relative) in [
            (old.join("cache"), PathBuf::from("checkout/object")),
            (old.join("tmp/files"), PathBuf::from("bundle")),
            (old.join("cache"), PathBuf::from("fresh/file")),
            (old.join("tmp/files"), PathBuf::from("fresh/file")),
        ] {
            let loop_read = Command::new("/usr/bin/setpriv")
                .current_dir(&private_root)
                .args([
                    "--reuid=41001",
                    "--regid=41001",
                    "--clear-groups",
                    "/usr/bin/cat",
                ])
                .arg(&relative)
                .output()
                .expect("loop identity read");
            assert!(
                loop_read.status.success(),
                "{}",
                String::from_utf8_lossy(&loop_read.stderr)
            );
            let other_read = Command::new("/usr/bin/setpriv")
                .current_dir(&old)
                .args([
                    "--reuid=41002",
                    "--regid=41002",
                    "--clear-groups",
                    "/usr/bin/cat",
                ])
                .arg(
                    private_root
                        .strip_prefix(&old)
                        .expect("private child")
                        .join(&relative),
                )
                .output()
                .expect("third identity read");
            assert!(
                !other_read.status.success(),
                "third identity traversed {}",
                private_root.join(relative).display()
            );
        }

        let after_move = crate::ensure::inspect_roots(&rows, (0, 0), (LOOP_UID, LOOP_UID));
        assert_eq!(after_move.status(), 3);
        assert_eq!(after_move.would_counts().created, 2);
        let counts =
            crate::ensure::ensure_roots(&rows, (0, 0), (LOOP_UID, LOOP_UID), &mut Vec::new())
                .expect("create lane and session leaves");
        assert_eq!((counts.created, counts.corrected), (2, 0));
        assert_eq!(
            crate::ensure::inspect_roots(&rows, (0, 0), (LOOP_UID, LOOP_UID)).status(),
            0
        );
        let session = old.join("tmp/session");
        fs::remove_dir(&session).expect("replace empty session tier");
        fs::create_dir(&session).expect("hand-made session tier");
        mode(&session, 0o755);
        let session_file = session.join("owner-written");
        fs::write(&session_file, b"host session").expect("host writes session file");
        assert_eq!(
            crate::ensure::inspect_roots(&rows, (0, 0), (LOOP_UID, LOOP_UID)).status(),
            3,
            "inspection predicts correction without changing the hand-made tier"
        );
        assert_eq!(
            fs::metadata(&session).expect("session mode").mode() & 0o7777,
            0o755
        );
        let corrected =
            crate::ensure::ensure_roots(&rows, (0, 0), (LOOP_UID, LOOP_UID), &mut Vec::new())
                .expect("correct hand-made session tier");
        assert_eq!((corrected.created, corrected.corrected), (0, 1));
        let metadata = fs::metadata(&session).expect("corrected session tier");
        assert_eq!(
            (metadata.uid(), metadata.gid(), metadata.mode() & 0o7777),
            (0, 0, 0o700)
        );
        assert_eq!(
            fs::read(&session_file).expect("preserved session content"),
            b"host session"
        );
        for uid in [41001, 41002] {
            let attempt = Command::new("/usr/bin/setpriv")
                .args([
                    format!("--reuid={uid}"),
                    format!("--regid={uid}"),
                    String::from("--clear-groups"),
                    String::from("/bin/sh"),
                    String::from("-c"),
                    String::from("printf bytes > \"$1\""),
                    String::from("fixture"),
                    session
                        .join(format!("uid-{uid}"))
                        .to_string_lossy()
                        .into_owned(),
                ])
                .output()
                .expect("non-owner write attempt");
            assert!(
                !attempt.status.success(),
                "uid {uid} wrote host session tier"
            );
        }
        let near_miss = old.join("tmp/sessions");
        fs::create_dir(&near_miss).expect("near-miss junction child");
        assert_eq!(
            crate::ensure::inspect_roots(&rows, (0, 0), (LOOP_UID, LOOP_UID)).status(),
            4,
            "unknown child still refuses inspection"
        );
        fs::remove_dir(&near_miss).expect("remove near-miss fixture");
        let junction = old.join("tmp");
        crate::mail::acl::install(
            &fs::File::open(&junction).expect("junction"),
            LOOP_UID,
            true,
        )
        .expect("inject named ACL");
        assert_eq!(
            crate::ensure::inspect_roots(&rows, (0, 0), (LOOP_UID, LOOP_UID)).status(),
            4,
            "read-only inspection refuses a junction ACL"
        );
        assert!(
            crate::ensure::ensure_roots(&rows, (0, 0), (LOOP_UID, LOOP_UID), &mut Vec::new())
                .is_err()
        );
        let held = fs::File::open(&junction).expect("junction");
        // SAFETY: the fixed NUL-terminated attribute is removed from this held fixture directory.
        assert_eq!(
            unsafe { libc::fremovexattr(held.as_raw_fd(), c"system.posix_acl_access".as_ptr()) },
            0,
            "remove fixture grant"
        );
        mode(&junction, 0o711);
        assert_eq!(
            crate::ensure::inspect_roots(&rows, (0, 0), (LOOP_UID, LOOP_UID)).status(),
            0
        );

        let second_home = home.parent().expect("fixture parent").join("second-home");
        fs::create_dir(&second_home).expect("second home");
        let second_rows = fixture(&second_home);
        let second_runs_root = second_home.join(".var/loops/alpha/runs");
        let second_stage = second_home.join(".cache/loops/.cache-migrate-alpha");
        let mut seen = observe(&second_home, "alpha", LOOP_UID).expect("second old layout");
        for _step in 0..5 {
            apply_once(&seen, &second_home, "alpha").expect("advance staged move");
            seen = observe(&second_home, "alpha", LOOP_UID).expect("reobserve staged move");
        }
        assert_eq!(seen.phase, Phase::MoveFiles);
        apply_once(&seen, &second_home, "alpha").expect("move temporary files");
        assert_eq!(
            observe(&second_home, "alpha", LOOP_UID)
                .expect("moved files")
                .phase,
            Phase::MoveCache
        );
        assert_stage_blocks_entry(&second_home, &second_rows, &second_stage);
        let resumed = migrate(&second_home, "alpha", LOOP_UID, &second_runs_root, None)
            .expect("preview after files move");
        let digest = resumed["preview_sha256"].as_str().expect("stage digest");
        assert_eq!(
            migrate(
                &second_home,
                "alpha",
                LOOP_UID,
                &second_runs_root,
                Some(digest)
            )
            .expect("finish after files move")["phase"],
            "complete"
        );
        assert!(!second_stage.exists());
        assert_eq!(
            fs::read(second_home.join(".cache/loops/alpha/cache/checkout/object"))
                .expect("second moved object"),
            b"private bare object"
        );
        assert_eq!(
            fs::read(second_home.join(".cache/loops/alpha/tmp/files/bundle"))
                .expect("second moved bundle"),
            b"selected bundle"
        );
    }

    pub fn exercise_public_child() -> bool {
        if std::env::var_os(PUBLIC_CHILD).is_none() {
            return false;
        }
        let mut error = Vec::new();
        let status = public_entry(
            &[OsString::from("alpha"), OsString::from("--dry-run")],
            &mut NoRunner,
            &mut Vec::new(),
            &mut error,
        );
        assert_eq!(status, 2);
        assert!(String::from_utf8_lossy(&error).contains("run this command as the host owner"));
        true
    }

    /// The namespace fixture runs inside the existing table-row test's selected image.
    fn run_namespace_fixture(home: &Path, busy: bool, lock: Option<&str>) -> std::process::Output {
        let test_image = std::env::current_exe().expect("built test image");
        let mut command = Command::new("/usr/bin/podman");
        command
            .arg("unshare")
            .arg(test_image)
            .args([
                "--exact",
                "tests::standard_roots_pin_all_table_rows",
                "--nocapture",
            ])
            .env(CHILD, home);
        if busy {
            command.env(BUSY_CHILD, "1");
        }
        if let Some(lock) = lock {
            command.env(PREP_CHILD, "1").env(LOCK_CHILD, lock);
        }
        command.output().expect("namespace fixture")
    }

    fn exercise_parent_quiescence(root: &Path) {
        let busy_home = root.join("busy-home");
        fs::create_dir(&busy_home).expect("busy fixture home");
        let mut busy_process = Command::new("/usr/bin/podman")
            .args([
                "unshare",
                "/usr/bin/setpriv",
                "--reuid=41001",
                "--regid=41001",
                "--clear-groups",
                "/bin/sh",
                "-c",
                "printf 'ready\\n'; read marker",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("live loop process from host");
        let mut ready = String::new();
        std::io::BufRead::read_line(
            &mut std::io::BufReader::new(busy_process.stdout.take().expect("ready pipe")),
            &mut ready,
        )
        .expect("ready handshake");
        assert_eq!(ready, "ready\n");
        assert!(busy_process.try_wait().expect("process status").is_none());
        let busy_run = run_namespace_fixture(&busy_home, true, None);
        std::io::Write::write_all(&mut busy_process.stdin.take().expect("release pipe"), b"\n")
            .expect("release busy fixture");
        assert!(
            busy_process.wait().expect("reap loop process").success(),
            "live process fixture completed"
        );
        assert!(
            busy_run.status.success(),
            "{}",
            String::from_utf8_lossy(&busy_run.stderr)
        );
        assert!(!busy_home.join(".cache/loops/.cache-migrate-alpha").exists());
    }

    fn exercise_public_scan(root: &Path) {
        let binary = std::env::var_os("SUPERLOOP_TEST_BINARY")
            .expect("build the workspace binary and bind SUPERLOOP_TEST_BINARY");
        let registry = root.join("migration-registry.toml");
        fs::write(
            &registry,
            "namespace = \"org.superloop-tools.loophome.registry\"\nversion = [1, 0, 0]\nloops = [{ name = \"alpha\", uid = 41001, launch = \"dev/alpha\" }]\n",
        )
        .expect("migration registry");
        mode(&registry, 0o600);
        let parent = std::process::id();
        for (case, lock, expected_status, needle) in [
            ("live-driver", format!("{parent}\n"), 1, "boxed"),
            ("dead-driver", format!("{}\n", u32::MAX), 0, "quiescence"),
            (
                "live-child",
                format!("{}\n{parent}\n", u32::MAX),
                1,
                "boxed",
            ),
            (
                "malformed",
                String::from("invalid lock"),
                1,
                "bound-roots-lock",
            ),
        ] {
            let home = root.join(case);
            fs::create_dir(&home).expect("public fixture home");
            let prepared = run_namespace_fixture(&home, false, Some(&lock));
            assert!(
                prepared.status.success(),
                "{}: {}",
                case,
                String::from_utf8_lossy(&prepared.stderr)
            );
            let result = Command::new(&binary)
                .args(["migrate-cache", "alpha", "--dry-run"])
                .env("HOME", &home)
                .env("ENTER_LOOP_REGISTRY", &registry)
                .output()
                .expect("public migration preview");
            assert_eq!(
                result.status.code(),
                Some(expected_status),
                "{case}: stdout={} stderr={}",
                String::from_utf8_lossy(&result.stdout),
                String::from_utf8_lossy(&result.stderr)
            );
            let report = if expected_status == 0 {
                String::from_utf8_lossy(&result.stdout)
            } else {
                String::from_utf8_lossy(&result.stderr)
            };
            assert!(report.contains(needle), "{case}: {report}");
            if expected_status == 0 {
                let report: serde_json::Value =
                    serde_json::from_slice(&result.stdout).expect("preview JSON");
                assert_eq!(report["quiescence"]["runs_scanned"], 2);
                assert_eq!(report["quiescence"]["loop_owned_runs_scanned"], 1);
                assert_eq!(report["quiescence"]["lane_drivers"], 0);
                assert_eq!(report["quiescence"]["loop_uid_processes"], 0);
            }
            assert!(!home.join(".cache/loops/.cache-migrate-alpha").exists());
        }
    }

    struct NamespaceFixtureCleanup(PathBuf);

    impl Drop for NamespaceFixtureCleanup {
        fn drop(&mut self) {
            let result = Command::new("/usr/bin/podman")
                .args(["unshare", "/usr/bin/rm", "-rf"])
                .arg(&self.0)
                .output();
            if std::thread::panicking() {
                match result {
                    Ok(output) if output.status.success() => {}
                    Ok(output) => {
                        drop(writeln!(
                            std::io::stderr().lock(),
                            "namespace fixture cleanup failed: {}",
                            String::from_utf8_lossy(&output.stderr)
                        ));
                    }
                    Err(error) => {
                        drop(writeln!(
                            std::io::stderr().lock(),
                            "namespace fixture cleanup failed: {error}"
                        ));
                    }
                }
            } else {
                let result = result.expect("namespace fixture cleanup");
                assert!(
                    result.status.success(),
                    "{}",
                    String::from_utf8_lossy(&result.stderr)
                );
            }
        }
    }

    pub fn exercise_migration_fixture() {
        if let Some(home) = std::env::var_os(CHILD) {
            assert_eq!(
                nix::unistd::Uid::effective().as_raw(),
                0,
                "namespace root prerequisite"
            );
            inside(Path::new(&home));
            return;
        }
        let root = std::env::temp_dir().join(format!(
            "loop-cache-migration-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).expect("fixture root");
        let _cleanup = NamespaceFixtureCleanup(root.clone());
        exercise_parent_quiescence(&root);
        exercise_public_scan(&root);
        let home = root.join("home");
        fs::create_dir(&home).expect("fixture home");
        let run = run_namespace_fixture(&home, false, None);
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stderr)
        );
        assert!(
            fs::read(home.join(".cache/loops/alpha/cache/checkout/object")).is_err(),
            "host owner cannot traverse cache"
        );
        assert!(
            fs::read(home.join(".cache/loops/alpha/tmp/files/bundle")).is_err(),
            "host owner cannot traverse temporary files"
        );
        assert!(fs::read(home.join(".cache/loops/alpha/cache/fresh/file")).is_err());
        assert!(fs::read(home.join(".cache/loops/alpha/tmp/files/fresh/file")).is_err());
        let (leaf, _mapped_uid) = crate::custody::pin_mapped_lane_scratch(&home, "alpha")
            .expect("owner can open the mapped scratch leaf");
        let file = nix::fcntl::openat(
            &leaf.leaf,
            "owner-written",
            OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_EXCL | OFlag::O_CLOEXEC,
            Mode::from_bits_truncate(0o600),
        )
        .expect("host writes through held scratch descriptor");
        nix::unistd::write(&file, b"owner scratch").expect("scratch bytes");
    }
}
