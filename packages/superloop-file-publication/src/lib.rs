#![doc = include_str!("../README.md")]

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

/// Identity of one output destination for role-uniqueness validation.
///
/// One lexically normalized absolute path
/// for role-uniqueness validation. Deliberately *not* filesystem
/// canonicalization, symlink resolution, device/inode comparison,
/// hard-link detection, or mount identity: those establish no boundary
/// a caller can hold, because the host may replace or remount a
/// path at any time.
///
/// This is a correctness guard against configuration mistakes — two
/// roles spelled differently for one destination. Callers must not
/// alias distinct output roles through symlinks, hard links, mounts,
/// or namespaces; a hard link is not semantic identity, and
/// output roles are identified by their caller.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DestinationIdentity(std::path::PathBuf);

/// Compute the destination identity of a possibly not-yet-existing path.
///
/// A relative path is resolved against the process working directory,
/// its documented base. Normalization then removes `.` components and
/// resolves `..` components without consulting the filesystem, so the
/// result is defined for a destination that does not exist yet and is
/// unaffected by what the host has mounted beneath it.
///
/// # Errors
///
/// Returns the working-directory read failure for a relative path.
fn destination_identity(path: &std::path::Path) -> io::Result<DestinationIdentity> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };

    let mut normalized = std::path::PathBuf::new();
    for component in absolute.components() {
        match component {
            std::path::Component::CurDir => {}
            // `pop` on a root leaves the root in place, so a `..`
            // chain cannot escape above it.
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other),
        }
    }
    Ok(DestinationIdentity(normalized))
}

/// Two output roles named one destination.
#[derive(Debug, thiserror::Error)]
#[error("output roles {first} and {second} name the same destination")]
#[non_exhaustive]
pub struct AliasedOutputs {
    pub first: String,
    pub second: String,
}

/// Failure to validate output destination identities.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OutputValidationError {
    /// Two output roles have the same lexical identity.
    #[error(transparent)]
    AliasedOutputs(#[from] AliasedOutputs),
    /// The process working directory could not be read for a relative path.
    #[error("resolving the working directory failed")]
    WorkingDirectory(#[source] io::Error),
}

/// Reject duplicated destinations among a command's output roles
/// before any semantic work or file mutation: a multi-output command
/// must never exit success with one role's bytes overwriting
/// another's.
///
/// The comparison is lexical. It catches two roles naming one
/// destination — including through `.` and `..` spellings — and makes
/// no claim about host-level aliasing or about the destination staying
/// put afterwards.
///
/// # Errors
///
/// Returns an alias pair or a working-directory error before mutation.
pub fn ensure_distinct_outputs(
    roles: &[(&str, &std::path::Path)],
) -> Result<(), OutputValidationError> {
    let identities = roles
        .iter()
        .map(|(_, path)| destination_identity(path))
        .collect::<io::Result<Vec<_>>>()
        .map_err(OutputValidationError::WorkingDirectory)?;

    for (index, (first, _)) in roles.iter().enumerate() {
        for (offset, (second, _)) in roles.iter().enumerate().skip(index + 1) {
            if identities[index] == identities[offset] {
                return Err(OutputValidationError::AliasedOutputs(AliasedOutputs {
                    first: (*first).to_owned(),
                    second: (*second).to_owned(),
                }));
            }
        }
    }

    Ok(())
}

// Batch staging derives each output's bytes, stages every changed member,
// then finalizes in input order. See the crate contract for failure limits.

/// Intended final permission class of a published file.
///
/// Publication stages into an owner-only temporary, so the class is
/// applied explicitly rather than inherited from the umask.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PublicationMode {
    /// Public data such as generated text and reports.
    Public,
    /// A published executable.
    Executable,
}

impl PublicationMode {
    /// The Unix mode this publication class carries.
    #[must_use]
    pub const fn octal(self) -> u32 {
        match self {
            Self::Public => 0o644,
            Self::Executable => 0o755,
        }
    }
}

/// Set the intended publication mode on a staged file before it is
/// renamed into its final destination.
///
/// The mode is set exactly, not masked by the process umask: a
/// publication's readability is a property of the publication, not of
/// the environment that happened to produce it.
///
/// # Errors
///
/// Propagates the underlying `fchmod` failure.
fn set_publication_mode(file: &std::fs::File, mode: PublicationMode) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        file.set_permissions(std::fs::Permissions::from_mode(mode.octal()))
    }

    // Non-Unix hosts have no equivalent of these bits; the publication
    // discipline is otherwise unchanged.
    #[cfg(not(unix))]
    {
        let _ = (file, mode);
        Ok(())
    }
}

/// Whether a destination already carries the required bytes and mode.
///
/// Read by the compare-if-changed paths before anything is staged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DestinationState {
    /// Absent, unreadable, or carrying different bytes: republish.
    StaleBytes,
    /// Bytes already current, mode wrong: repair the mode only.
    ModeOnly,
    /// Bytes and mode both current: leave completely untouched.
    Current,
}

/// Compare a destination against the bytes and mode a publication
/// requires.
///
/// An unreadable destination is reported as [`DestinationState::StaleBytes`]
/// so the caller republishes it through the ordinary staged path and
/// surfaces any real failure there.
#[must_use]
fn inspect_destination(path: &Path, bytes: &[u8], mode: PublicationMode) -> DestinationState {
    if !std::fs::read(path).is_ok_and(|current| current == bytes) {
        return DestinationState::StaleBytes;
    }

    if destination_mode_matches(path, mode) {
        DestinationState::Current
    } else {
        DestinationState::ModeOnly
    }
}

/// Whether the destination's permission bits already equal `mode`.
#[cfg(unix)]
fn destination_mode_matches(path: &Path, mode: PublicationMode) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.permissions().mode() & 0o7777 == mode.octal())
}

/// Non-Unix hosts carry no equivalent bits, so mode never differs.
#[cfg(not(unix))]
fn destination_mode_matches(_path: &Path, _mode: PublicationMode) -> bool {
    true
}

/// Repair a byte-current destination's mode without touching its bytes.
///
/// Applied to the destination itself rather than through a staged
/// rename: the published bytes and their modification time must not
/// change.
///
/// # Errors
///
/// Propagates the underlying `chmod` failure.
#[cfg(unix)]
fn repair_publication_mode(path: &Path, mode: PublicationMode) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode.octal()))
}

/// Non-Unix hosts have nothing to repair.
///
/// # Errors
///
/// Never fails on these hosts.
#[cfg(not(unix))]
fn repair_publication_mode(_path: &Path, _mode: PublicationMode) -> io::Result<()> {
    Ok(())
}

/// One output of a multi-output generation command.
pub struct PublicationAsset<'a> {
    /// Stable diagnostic role of this output (never file contents).
    pub role: &'a str,
    pub path: &'a Path,
    pub bytes: &'a [u8],
}

/// What a compare-if-changed publication actually altered.
///
/// The two components are reported separately so a mode repair is
/// never read as new content.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct PublicationChange {
    /// The destination received new bytes, staged with the required
    /// mode already applied.
    pub bytes_changed: bool,
    /// A byte-current destination's mode was repaired in place; its
    /// bytes and their modification time were not touched.
    pub mode_changed: bool,
}

impl PublicationChange {
    /// A destination that already carried the required bytes and mode.
    #[must_use]
    pub const fn unchanged(self) -> bool {
        !self.bytes_changed && !self.mode_changed
    }
}

/// Publication outcome for one asset, in input order.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct PublicationResult {
    pub role: String,
    pub path: PathBuf,
    /// Empty when the destination already carried the expected bytes
    /// and mode and was deliberately left untouched.
    pub change: PublicationChange,
}

/// Failure publishing a batch of generated outputs.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum BatchPublicationError {
    /// Two output roles resolve to one destination; refused before any
    /// derivation-visible effect.
    #[error(transparent)]
    AliasedOutputs(#[from] AliasedOutputs),

    /// A relative destination could not be resolved against the working directory.
    #[error("resolving the working directory failed")]
    WorkingDirectory(#[source] io::Error),

    /// Comparing or staging one output failed; no final destination
    /// was changed and removal of staged temporaries was attempted.
    #[error("staging output {role} failed")]
    Stage {
        role: String,
        #[source]
        source: io::Error,
    },

    /// A final rename failed after staging succeeded; earlier members
    /// of this batch may already carry new bytes. The publication set
    /// is repaired by the next successful run.
    #[error("publishing output {role} failed")]
    Publish {
        role: String,
        #[source]
        source: io::Error,
    },
}

/// What phase 2 decided to do with one destination.
enum PlannedPublication {
    /// Bytes and mode already current: touch nothing.
    Current,
    /// Bytes current, mode wrong: repair the mode in place.
    ModeOnly,
    /// Republish these staged bytes over the destination.
    Stage(tempfile::NamedTempFile),
}

/// Publish `assets` with all-staged-before-first-rename discipline and caller-selected mode.
///
/// Results are returned in input order; callers wanting deterministic
/// publication order sort their asset list before calling.
///
/// # Errors
///
/// [`BatchPublicationError::AliasedOutputs`] or [`BatchPublicationError::WorkingDirectory`] before any filesystem
/// effect when two roles share one destination;
/// [`BatchPublicationError::Stage`] with every final destination
/// untouched; [`BatchPublicationError::Publish`] when a final rename
/// fails after staging (earlier members may already be published).
pub fn publish_batch(
    assets: &[PublicationAsset<'_>],
    mode: PublicationMode,
) -> Result<Vec<PublicationResult>, BatchPublicationError> {
    // Phase 1 — validate: lexically distinct destinations and usable
    // parent directories before anything is derived on disk.
    let roles = assets
        .iter()
        .map(|asset| (asset.role, asset.path))
        .collect::<Vec<_>>();
    ensure_distinct_outputs(&roles).map_err(|error| match error {
        OutputValidationError::AliasedOutputs(alias) => {
            BatchPublicationError::AliasedOutputs(alias)
        }
        OutputValidationError::WorkingDirectory(source) => {
            BatchPublicationError::WorkingDirectory(source)
        }
    })?;

    let stage_error = |role: &str, source: io::Error| BatchPublicationError::Stage {
        role: role.to_owned(),
        source,
    };

    for asset in assets {
        let directory = asset.path.parent().unwrap_or_else(|| Path::new("."));
        std::fs::create_dir_all(directory).map_err(|error| stage_error(asset.role, error))?;
    }

    // Phase 2 — compare and stage every changed member. Temporaries
    // stay in memory; dropping them on any failure removes every
    // staged file while all final destinations remain untouched. A
    // byte-current member whose mode is wrong is planned as a mode-only
    // repair: nothing is staged, because its bytes must not move.
    let mut staged = Vec::new();

    for asset in assets {
        match inspect_destination(asset.path, asset.bytes, mode) {
            DestinationState::Current => {
                staged.push(PlannedPublication::Current);
                continue;
            }
            DestinationState::ModeOnly => {
                staged.push(PlannedPublication::ModeOnly);
                continue;
            }
            DestinationState::StaleBytes => {}
        }

        let directory = asset.path.parent().unwrap_or_else(|| Path::new("."));
        let mut temporary = tempfile::Builder::new()
            .prefix(".publication-staged-")
            .tempfile_in(directory)
            .map_err(|error| stage_error(asset.role, error))?;
        temporary
            .write_all(asset.bytes)
            .and_then(|()| temporary.flush())
            .and_then(|()| set_publication_mode(temporary.as_file(), mode))
            .and_then(|()| temporary.as_file().sync_all())
            .map_err(|error| stage_error(asset.role, error))?;

        staged.push(PlannedPublication::Stage(temporary));
    }

    // Phase 3 — publish. Only rename and mode-repair steps remain; see
    // the module documentation for the residual multi-rename window.
    let mut results = Vec::new();

    for (asset, planned) in assets.iter().zip(staged) {
        let publish_error = |error: io::Error| BatchPublicationError::Publish {
            role: asset.role.to_owned(),
            source: error,
        };

        let change = match planned {
            PlannedPublication::Current => PublicationChange::default(),
            PlannedPublication::ModeOnly => {
                repair_publication_mode(asset.path, mode).map_err(publish_error)?;
                PublicationChange {
                    bytes_changed: false,
                    mode_changed: true,
                }
            }
            PlannedPublication::Stage(temporary) => {
                temporary
                    .persist(asset.path)
                    .map_err(|error| publish_error(error.error))?;
                PublicationChange {
                    bytes_changed: true,
                    mode_changed: false,
                }
            }
        };

        results.push(PublicationResult {
            role: asset.role.to_owned(),
            path: asset.path.to_path_buf(),
            change,
        });
    }

    Ok(results)
}

/// Stage and publish one file while preserving current bytes and mtime when possible.
///
/// Parent directories may be created before staging fails. A mode-only repair
/// updates permissions in place without replacing file bytes.
///
/// # Errors
/// Returns the underlying directory, staging, mode or final persistence error.
pub fn publish_file(
    path: &Path,
    bytes: &[u8],
    mode: PublicationMode,
) -> io::Result<PublicationChange> {
    match inspect_destination(path, bytes, mode) {
        DestinationState::Current => return Ok(PublicationChange::default()),
        DestinationState::ModeOnly => {
            repair_publication_mode(path, mode)?;
            return Ok(PublicationChange {
                bytes_changed: false,
                mode_changed: true,
            });
        }
        DestinationState::StaleBytes => {}
    }
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(directory)?;
    let mut staged = tempfile::Builder::new()
        .prefix(".publication-staged-")
        .tempfile_in(directory)?;
    staged.write_all(bytes)?;
    staged.flush()?;
    set_publication_mode(staged.as_file(), mode)?;
    staged.as_file().sync_all()?;
    staged.persist(path).map_err(|error| error.error)?;
    Ok(PublicationChange {
        bytes_changed: true,
        mode_changed: false,
    })
}

#[cfg(test)]
mod tests;
