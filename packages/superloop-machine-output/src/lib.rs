#![doc = include_str!("../README.md")]

use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::io::{self, IsTerminal, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, TryLockError};
use std::time::{Duration, Instant};

use clap::{CommandFactory, Parser};
use serde::{Deserialize, Serialize};
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::layer::{Layer, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::util::SubscriberInitExt;

#[cfg(test)]
mod tests;

pub mod observation;

/// Current JSON control-record schema number.
pub const CONTROL_PLANE_SCHEMA: u32 = 1;
/// Control-record schema for the added observation kind.
pub const OBSERVATION_CONTROL_SCHEMA: u32 = 2;
/// Replacement for a secret value in free-text diagnostics.
pub const REDACTED: &str = "[redacted]";

static PANIC_REPORTED: AtomicBool = AtomicBool::new(false);
static PANIC_PUBLISHED: AtomicBool = AtomicBool::new(false);
static STDERR_WRITE_LOCK: Mutex<()> = Mutex::new(());

/// Baseline exit-code classes for machine-readable command-line programs.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ExitClass {
    /// Successful completion.
    Success,
    /// Runtime, startup, internal, or command execution failure.
    Failure,
    /// Command-line usage failure, including clap errors and TTY refusal.
    Usage,
}

impl ExitClass {
    /// Return the numeric process status for this exit class.
    #[must_use]
    pub const fn code(self) -> u8 {
        match self {
            Self::Success => 0,
            Self::Failure => 1,
            Self::Usage => 2,
        }
    }

    /// Return this class as a standard library [`ExitCode`].
    #[must_use = "return the exit code from the command entry point"]
    pub fn exit_code(self) -> ExitCode {
        ExitCode::from(self.code())
    }
}

/// JSON record kinds emitted on stderr as control-plane data.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ControlPlaneRecordKind {
    /// Help text requested by the caller.
    Help,
    /// Version information requested by the caller.
    Version,
    /// Command-line usage or argv parsing failure.
    UsageError,
    /// Refusal to write stdout result data directly to a terminal.
    TtyRefusal,
    /// Panic diagnostic emitted by the shared panic hook.
    Panic,
    /// Non-error status update.
    Status,
    /// Runtime diagnostic or error.
    Diagnostic,
    /// Bounded operation measurement.
    Observation,
}

/// Standard streams referenced by control-plane records.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum StandardStream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

/// Structured fields attached to a control-plane record.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ControlPlaneFields {
    /// Help text returned by clap or a command-specific renderer.
    Help { text: String },
    /// Version string returned by clap or the command.
    #[non_exhaustive]
    Version {
        version: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        source_commit: Option<String>,
    },
    /// Details for an argv parsing or usage error.
    UsageError {
        exit_code: u8,
        clap_error_kind: String,
    },
    /// Details for stdout TTY refusal.
    TtyRefusal {
        exit_code: u8,
        stream: StandardStream,
    },
    /// Details for a panic diagnostic. Source locations and payloads are omitted.
    #[non_exhaustive]
    Panic {
        exit_code: u8,
        thread: Option<String>,
    },
    /// Opaque operation measurement, separate from semantic output.
    #[non_exhaustive]
    Observation { observation: serde_json::Value },
}

/// Shared JSON control-plane record written to stderr.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[non_exhaustive]
pub struct ControlPlaneRecord {
    /// Record schema version.
    pub schema: u32,
    /// Binary or entrypoint name.
    pub command: String,
    /// Machine-readable record kind.
    pub kind: ControlPlaneRecordKind,
    /// Short human-readable message, still carried inside JSON.
    pub message: String,
    /// Kind-specific structured fields.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fields: Option<ControlPlaneFields>,
}

impl ControlPlaneRecord {
    /// Build a generic control-plane record.
    #[must_use]
    pub fn new(
        command: &str,
        kind: ControlPlaneRecordKind,
        message: &str,
        fields: Option<ControlPlaneFields>,
    ) -> Self {
        Self {
            schema: CONTROL_PLANE_SCHEMA,
            command: command.to_string(),
            kind,
            message: message.to_string(),
            fields,
        }
    }

    /// Build a help record.
    #[must_use]
    pub fn help(command: &str, text: &str) -> Self {
        Self::new(
            command,
            ControlPlaneRecordKind::Help,
            "help requested",
            Some(ControlPlaneFields::Help {
                text: text.to_string(),
            }),
        )
    }

    /// Build a version record.
    #[must_use]
    pub fn version(command: &str, version: &str) -> Self {
        Self::new(
            command,
            ControlPlaneRecordKind::Version,
            "version requested",
            Some(ControlPlaneFields::Version {
                version: version.to_string(),
                source_commit: None,
            }),
        )
    }

    /// Build an argv usage-error record.
    ///
    /// The message is fixed here, not caller-supplied: a usage record
    /// carries no argument values because argument text may
    /// embed inline secrets. The machine-readable detail is the error
    /// class alone.
    #[must_use]
    pub fn usage_error(command: &str, clap_error_kind: &str) -> Self {
        Self::new(
            command,
            ControlPlaneRecordKind::UsageError,
            "invalid command-line arguments",
            Some(ControlPlaneFields::UsageError {
                exit_code: ExitClass::Usage.code(),
                clap_error_kind: clap_error_kind.to_string(),
            }),
        )
    }

    /// Build a stdout TTY-refusal record.
    #[must_use]
    pub fn tty_refusal(command: &str) -> Self {
        Self::new(
            command,
            ControlPlaneRecordKind::TtyRefusal,
            "stdout is a terminal; pipe to a file or another process",
            Some(ControlPlaneFields::TtyRefusal {
                exit_code: ExitClass::Usage.code(),
                stream: StandardStream::Stdout,
            }),
        )
    }

    /// Build a panic diagnostic record.
    #[must_use]
    pub fn panic(command: &str, thread: Option<&str>) -> Self {
        Self::new(
            command,
            ControlPlaneRecordKind::Panic,
            "unexpected panic",
            Some(ControlPlaneFields::Panic {
                exit_code: ExitClass::Failure.code(),
                thread: thread.map(str::to_string),
            }),
        )
    }

    /// Build a non-error status record.
    #[must_use]
    pub fn status(command: &str, message: &str) -> Self {
        Self::new(
            command,
            ControlPlaneRecordKind::Status,
            &redact_text(message),
            None,
        )
    }

    /// Build a runtime diagnostic record.
    #[must_use]
    pub fn diagnostic(command: &str, message: &str) -> Self {
        Self::new(
            command,
            ControlPlaneRecordKind::Diagnostic,
            &redact_text(message),
            None,
        )
    }

    /// Build an observation record with a caller-defined JSON payload.
    #[must_use]
    pub fn observation(command: &str, observation: serde_json::Value) -> Self {
        let mut record = Self::new(
            command,
            ControlPlaneRecordKind::Observation,
            "operation observation",
            Some(ControlPlaneFields::Observation { observation }),
        );
        record.schema = OBSERVATION_CONTROL_SCHEMA;
        record
    }
}

/// Control-plane record and exit class produced while parsing argv.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EarlyExit {
    /// Record to write to stderr.
    pub record: ControlPlaneRecord,
    /// Process exit class to use after writing the record.
    pub exit: ExitClass,
}

impl EarlyExit {
    /// Build a new parse-control exit value.
    #[must_use]
    pub const fn new(record: ControlPlaneRecord, exit: ExitClass) -> Self {
        Self { record, exit }
    }

    /// Return this exit class as a standard library [`ExitCode`].
    #[must_use = "return the exit code from the command entry point"]
    pub fn exit_code(&self) -> ExitCode {
        self.exit.exit_code()
    }
}

/// Source used to choose the JSON tracing filter directive.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum TracingFilterSource {
    /// The `RUST_LOG` environment variable supplied the directive.
    RustLog,
    /// The shared `--debug` flag selected debug logging.
    DebugFlag,
    /// The caller-supplied default level was used.
    DefaultLevel,
}

/// Resolved JSON tracing filter directive.
#[derive(Debug, Clone, PartialEq, Eq)]
struct TracingFilter {
    /// Directive passed to `tracing-subscriber`'s environment filter.
    directive: String,
    /// Input source that selected the directive.
    source: TracingFilterSource,
}

impl TracingFilter {
    /// Build a resolved tracing filter directive.
    #[must_use]
    fn new(directive: impl Into<String>, source: TracingFilterSource) -> Self {
        Self {
            directive: directive.into(),
            source,
        }
    }
}

/// Return true when a diagnostic field name is likely to contain a secret.
#[must_use]
fn is_sensitive_field_name(field_name: &str) -> bool {
    const SENSITIVE_MARKERS: &[&str] = &[
        "api_key",
        "apikey",
        "authorization",
        "cookie",
        "credential",
        "passphrase",
        "passwd",
        "password",
        "private_key",
        "privatekey",
        "pwd",
        "secret",
        "token",
    ];

    let normalized = normalize_name(field_name);
    if normalized == "public_key" {
        return false;
    }
    if normalized.ends_with("_key") {
        return true;
    }
    SENSITIVE_MARKERS
        .iter()
        .any(|marker| normalized.contains(marker))
}

/// Redact a diagnostic field value according to its name and URL content.
#[must_use]
#[cfg(test)]
fn redact_field_value<'a>(field_name: &str, value: &'a str) -> Cow<'a, str> {
    if is_sensitive_field_name(field_name) {
        Cow::Borrowed(REDACTED)
    } else {
        redact_url(value)
    }
}

/// Redact userinfo credentials and secret query parameters from a URL
/// of any scheme. Non-URL values are returned unchanged; safe host,
/// path, and query data are preserved.
///
/// An HTTPS endpoint or custom RPC URL can carry secrets exactly like a
/// database URL, so this applies to every scheme.
///
/// Fragments are treated like query strings: OAuth-style fragments
/// (`#access_token=...&state=...`) are split on `&` and any piece
/// whose key is sensitive is dropped, keeping the safe pieces.
#[must_use]
fn redact_url(value: &str) -> Cow<'_, str> {
    if value.matches("://").count() > 1 {
        return Cow::Borrowed(REDACTED);
    }
    let Ok(mut url) = url::Url::parse(value) else {
        return if value.contains("://") {
            Cow::Borrowed(REDACTED)
        } else {
            Cow::Borrowed(value)
        };
    };

    if url
        .path_segments()
        .is_some_and(|segments| segments.into_iter().any(is_sensitive_field_name))
    {
        return Cow::Borrowed(REDACTED);
    }

    let username_changed = !url.username().is_empty() && url.set_username("").is_ok();
    let password_changed = url.password().is_some() && url.set_password(None).is_ok();

    let mut safe_query_pairs = Vec::new();
    let mut removed_query_pair = false;
    for (key, query_value) in url.query_pairs() {
        // A decoded URL in a query value can carry credentials of its own.
        // Replacing the enclosing URL avoids publishing that nested value.
        if query_value.contains("://") {
            return Cow::Borrowed(REDACTED);
        }
        if is_sensitive_query_key(&key) {
            removed_query_pair = true;
        } else {
            safe_query_pairs.push((key.into_owned(), query_value.into_owned()));
        }
    }

    if removed_query_pair {
        url.set_query(None);
        if !safe_query_pairs.is_empty() {
            let mut query_pairs = url.query_pairs_mut();
            for (key, query_value) in safe_query_pairs {
                query_pairs.append_pair(&key, &query_value);
            }
        }
    }

    // OAuth-style implicit-grant responses put credentials in the
    // fragment (`#access_token=...`), which `query_pairs` never sees.
    let mut removed_fragment_piece = false;
    if let Some(fragment) = url.fragment().map(str::to_owned)
        && !fragment.is_empty()
    {
        let mut pieces: Vec<&str> = fragment.split('&').collect();
        let original_piece_count = pieces.len();
        pieces.retain(|piece| {
            let key = piece.split_once('=').map_or(*piece, |(key, _value)| key);
            !is_sensitive_query_key(key)
        });
        if pieces.len() < original_piece_count {
            removed_fragment_piece = true;
            if pieces.is_empty() {
                url.set_fragment(None);
            } else {
                url.set_fragment(Some(&pieces.join("&")));
            }
        }
    }

    let changed =
        username_changed || password_changed || removed_query_pair || removed_fragment_piece;

    if changed {
        Cow::Owned(url.to_string())
    } else {
        Cow::Borrowed(value)
    }
}

/// Redact secrets from free-form diagnostic text (for example a clap
/// error message that reproduces the offending argument).
///
/// Delimited assignment tokens are scrubbed, with whitespace preserved:
///
/// - `key=value` tokens (including `--key=value`) whose key is
///   sensitive according to the private field-name matcher have the value
///   replaced; non-sensitive keys with URL-shaped values (such as
///   `--endpoint=https://user:pw@host/`) have the value redacted;
/// - URL-shaped tokens (containing `://`) have their URL substring
///   passed through URL redaction, failing closed to `[redacted]`
///   when the substring does not parse as a URL.
///
/// A sensitive colon field or spaced assignment keeps the text through its
/// separator and replaces the remainder. This is conservative sanitization
/// of untrusted echo text. Structured records should still prefer known-safe
/// fields over free text.
#[must_use]
pub fn redact_text(text: &str) -> String {
    let url_redacted = redact_url_runs(text);
    let text = url_redacted.as_str();
    if let Some(separator) = sensitive_tail_separator(text) {
        let before = redact_text(&text[..separator]);
        return format!("{before}{} {REDACTED}", &text[separator..=separator]);
    }
    let mut out = String::with_capacity(text.len());
    let mut token = String::new();
    let mut quoted_value_end = None;

    for (index, character) in text.char_indices() {
        if let Some(end) = quoted_value_end {
            token.push(character);
            if index == end {
                quoted_value_end = None;
            }
        } else if matches!(character, '\'' | '"')
            && !token.contains("://")
            && sensitive_assignment_prefix(&token)
        {
            let rest_start = index + character.len_utf8();
            quoted_value_end = Some(
                closing_quote_index(&text[rest_start..], character)
                    .map_or(text.len(), |offset| rest_start + offset),
            );
            token.push(character);
        } else if matches!(character, ';' | ',' | '&')
            && (sensitive_assignment_token(&token) || token.contains("://"))
        {
            // The whole token may be an echoed credential or malformed URL.
            token.push(character);
        } else if character.is_whitespace()
            || matches!(character, ';' | ',' | '&')
            || (matches!(character, '\'' | '"')
                && (token.is_empty() || token.ends_with('=') && !token.contains("://")))
        {
            if !token.is_empty() {
                out.push_str(&redact_text_token(&token));
                token.clear();
            }
            out.push(character);
        } else {
            token.push(character);
        }
    }

    if !token.is_empty() {
        out.push_str(&redact_text_token(&token));
    }

    out
}

fn redact_url_runs(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for run in text.split_inclusive(char::is_whitespace) {
        let value = run.trim_end_matches(char::is_whitespace);
        if value.contains("://") {
            out.push_str(&redact_url_occurrence(value));
        } else {
            out.push_str(value);
        }
        out.push_str(&run[value.len()..]);
    }
    out
}

fn sensitive_assignment_prefix(token: &str) -> bool {
    token.ends_with('=') && sensitive_assignment_token(token)
}

fn sensitive_assignment_token(token: &str) -> bool {
    let Some((key, _value)) = token.split_once('=') else {
        return false;
    };
    let key = key.trim_start_matches(['\'', '"', '`', '(', '[', '{', '<']);
    is_sensitive_field_name(key.trim_start_matches('-'))
}

fn closing_quote_index(rest: &str, quote: char) -> Option<usize> {
    rest.char_indices().find_map(|(index, character)| {
        (character == quote
            && rest[index + character.len_utf8()..]
                .chars()
                .next()
                .is_none_or(|next| {
                    next.is_whitespace() || matches!(next, ';' | ',' | '&' | ')' | ']' | '}')
                }))
        .then_some(index)
    })
}

fn redact_text_token(token: &str) -> Cow<'_, str> {
    // Peel surrounding quotes/brackets that clap and error chains wrap
    // around echoed values, so the inner value is still recognized.
    const WRAPPERS: &[char] = &['\'', '"', '`', '(', ')', '<', '>', '[', ']', ',', ';'];

    let trimmed = token.trim_matches(WRAPPERS);
    if trimmed.is_empty() {
        return Cow::Borrowed(token);
    }

    let prefix_len = token.find(trimmed).unwrap_or(0);
    let prefix = &token[..prefix_len];
    let suffix = &token[prefix_len + trimmed.len()..];

    let scheme_separator = trimmed.find("://");

    // `key=value` tokens are recognised only when the '=' sits left of
    // any "://", so a URL query string (`?a=b`) is not mistaken for a
    // key=value token, while `--endpoint=https://user:pw@host/` is.
    if let Some((key, value)) = trimmed.split_once('=')
        && scheme_separator.is_none_or(|separator| key.len() < separator)
    {
        let name = key.trim_start_matches('-');
        if !value.is_empty() && is_sensitive_field_name(name) {
            if value == REDACTED
                || value
                    .strip_prefix(REDACTED)
                    .is_some_and(|tail| tail.chars().all(|ch| matches!(ch, ':' | '=')))
                || (value == "[redacted" && suffix.starts_with(']'))
            {
                return Cow::Borrowed(token);
            }
            let suffix = if suffix == "]" && value.contains('[') {
                ""
            } else if value.starts_with('"') && suffix.starts_with('"')
                || value.starts_with('\'') && suffix.starts_with('\'')
            {
                &suffix[1..]
            } else {
                suffix
            };
            return Cow::Owned(format!("{prefix}{key}={REDACTED}{suffix}"));
        }
        if let Cow::Owned(redacted) = redact_url_occurrence(value) {
            return Cow::Owned(format!("{prefix}{key}={redacted}{suffix}"));
        }
        return Cow::Borrowed(token);
    }

    if scheme_separator.is_some()
        && let Cow::Owned(redacted) = redact_url_occurrence(trimmed)
    {
        return Cow::Owned(format!("{prefix}{redacted}{suffix}"));
    }

    Cow::Borrowed(token)
}

/// Redact a URL embedded at any position inside `text`.
///
/// Locates the first `://`, scans backward over scheme characters to
/// the scheme start, and applies [`redact_url`] to the substring from
/// there to the end of `text`, splicing any prefix back on. If the
/// substring does not parse as a URL this fails closed and
/// replaces it with [`REDACTED`]: an unparseable URL-shaped value may
/// still embed credentials verbatim.
fn redact_url_occurrence(text: &str) -> Cow<'_, str> {
    let Some(separator) = text.find("://") else {
        return Cow::Borrowed(text);
    };

    // Scheme characters are ASCII (RFC 3986: ALPHA / DIGIT / "+" /
    // "-" / "."), so a byte-wise backward scan stays on UTF-8
    // boundaries.
    let bytes = text.as_bytes();
    let mut scheme_start = separator;
    while scheme_start > 0 {
        let byte = bytes[scheme_start - 1];
        if byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.') {
            scheme_start -= 1;
        } else {
            break;
        }
    }

    let prefix = &text[..scheme_start];
    let candidate = &text[scheme_start..];

    if url::Url::parse(candidate).is_err() {
        return Cow::Owned(format!("{prefix}{REDACTED}"));
    }

    let redacted = redact_url(candidate);
    if redacted == candidate {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(format!("{prefix}{redacted}"))
    }
}

fn normalize_name(name: &str) -> String {
    let mut normalized = String::with_capacity(name.len());
    let mut previous_lowercase = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            if previous_lowercase && ch.is_ascii_uppercase() {
                normalized.push('_');
            }
            normalized.push(ch.to_ascii_lowercase());
            previous_lowercase = ch.is_ascii_lowercase();
        } else {
            normalized.push('_');
            previous_lowercase = false;
        }
    }
    normalized
}

fn is_sensitive_query_key(key: &str) -> bool {
    let normalized = normalize_name(key);
    if normalized == "public_key" {
        return false;
    }
    matches!(
        normalized.as_str(),
        "key" | "sig" | "signature" | "x_amz_signature" | "code"
    ) || normalized.ends_with("_key")
        || is_sensitive_field_name(key)
}

fn sensitive_tail_separator(text: &str) -> Option<usize> {
    let mut skip_through = None;
    for (index, character) in text.char_indices() {
        if skip_through.is_some_and(|end| index <= end) {
            continue;
        }
        if character != ':' && character != '=' {
            continue;
        }
        if character == ':' && text[index + 1..].starts_with("//") {
            // A scheme delimiter does not start a diagnostic field.
            continue;
        }
        let before = text[..index].trim_end_matches([' ', '\'', '"']);
        let start = before
            .rfind(|ch: char| {
                ch.is_whitespace() || matches!(ch, '{' | ',' | ';' | '[' | '\'' | '"')
            })
            .map_or(0, |position| position + 1);
        let name = before[start..].trim_matches(['\'', '"', '`', '(', '[', '{', '<']);
        let sensitive = name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
            && is_sensitive_field_name(name);
        if !sensitive {
            continue;
        }
        if character == ':'
            || text[..index].ends_with(char::is_whitespace)
            || text[index + 1..].starts_with(char::is_whitespace)
        {
            return Some(index);
        }
        if let Some(quote @ ('\'' | '"')) = text[index + 1..].chars().next() {
            let rest_start = index + 1 + quote.len_utf8();
            skip_through = Some(
                closing_quote_index(&text[rest_start..], quote)
                    .map_or(text.len(), |offset| rest_start + offset),
            );
        }
    }
    None
}

/// Resolve the JSON tracing filter with environment, debug and default precedence.
///
/// `RUST_LOG` wins when set and non-empty. Otherwise `--debug` selects `debug`,
/// and the caller-supplied default level is used last.
#[must_use]
fn tracing_filter(debug: bool, default_level: tracing::Level) -> TracingFilter {
    tracing_filter_from_rust_log(
        std::env::var_os("RUST_LOG").as_deref(),
        debug,
        default_level,
    )
}

fn tracing_filter_from_rust_log(
    rust_log: Option<&OsStr>,
    debug: bool,
    default_level: tracing::Level,
) -> TracingFilter {
    if let Some(value) = rust_log {
        let directive = value.to_string_lossy();
        let trimmed = directive.trim();
        if !trimmed.is_empty() {
            return TracingFilter::new(trimmed, TracingFilterSource::RustLog);
        }
    }

    if debug {
        TracingFilter::new("debug", TracingFilterSource::DebugFlag)
    } else {
        TracingFilter::new(
            level_directive(default_level),
            TracingFilterSource::DefaultLevel,
        )
    }
}

fn level_directive(level: tracing::Level) -> String {
    level.as_str().to_ascii_lowercase()
}

/// Read a sole `--version` argument without adopting or changing a parser.
///
/// `args` excludes the executable name. Metadata belongs to the caller: pass
/// its installed name and manifest version, and its compiled source commit if present.
/// Other argument shapes return `None` without emitting output.
#[must_use]
pub fn version_exit_from<I, A>(
    args: I,
    command: &str,
    version: &str,
    commit: Option<&str>,
) -> Option<EarlyExit>
where
    I: IntoIterator<Item = A>,
    A: AsRef<OsStr>,
{
    let mut args = args.into_iter();
    if args.next()?.as_ref() != OsStr::new("--version") || args.next().is_some() {
        return None;
    }
    let record = ControlPlaneRecord::new(
        command,
        ControlPlaneRecordKind::Version,
        "version requested",
        Some(ControlPlaneFields::Version {
            version: format!("{command} {version}"),
            source_commit: commit.map(str::to_owned),
        }),
    );
    Some(EarlyExit::new(record, ExitClass::Success))
}

/// Answer a sole process `--version` argument on stderr and exit successfully.
///
/// Call before startup work or other argv reading. Callers with argv0-based
/// forwarding must classify that mode first and leave forwarded argv alone.
/// Nonmatching argv returns normally; failure to emit the record exits 1.
pub fn version_or_exit(command: &str, version: &str, commit: Option<&str>) {
    if let Some(exit) = version_exit_from(std::env::args_os().skip(1), command, version, commit) {
        let status = if emit_control_plane_record(&exit.record).is_ok() {
            exit.exit
        } else {
            ExitClass::Failure
        };
        exit_process(status);
    }
}

/// Parse argv with `clap`, converting help, version, and usage errors into
/// JSON control-plane records.
///
/// # Errors
///
/// Returns [`EarlyExit`] when parsing should stop and the caller should write the
/// enclosed record to stderr before exiting with the enclosed exit class.
/// The error value is intentionally returned by value because this path is only
/// used when parsing stops, and boxing it would complicate the public helper API.
#[allow(clippy::result_large_err)]
pub fn parse_args_from<T, I, A>(args: I) -> Result<T, EarlyExit>
where
    T: Parser,
    I: IntoIterator<Item = A>,
    A: Into<OsString> + Clone,
{
    T::try_parse_from(args).map_err(|clap_error| cli_exit_from_clap_error::<T>(&clap_error))
}

/// Parse process argv with `clap`, writing JSON control-plane records and
/// exiting when parsing is a help, version, or usage-control path.
///
/// Install [`install_json_panic_hook`] first in `main`, before this fallible
/// argument handling, so parser panics do not use Rust's default hook.
#[must_use]
pub fn parse_args_or_exit<T>() -> T
where
    T: Parser,
{
    match parse_args_from::<T, _, _>(std::env::args_os()) {
        Ok(args) => args,
        Err(exit) => {
            let _ignored = emit_control_plane_record(&exit.record);
            exit_process(exit.exit);
        }
    }
}

fn cli_exit_from_clap_error<T>(clap_error: &clap::Error) -> EarlyExit
where
    T: CommandFactory,
{
    let command_name = T::command().get_name().to_string();
    let text = clap_error.to_string().trim_end().to_string();

    match clap_error.kind() {
        clap::error::ErrorKind::DisplayHelp => EarlyExit::new(
            ControlPlaneRecord::help(&command_name, &text),
            ExitClass::Success,
        ),
        clap::error::ErrorKind::DisplayVersion => EarlyExit::new(
            ControlPlaneRecord::version(&command_name, &text),
            ExitClass::Success,
        ),
        // Usage errors happen before the early-startup boundary, so the
        // record omits argument values wholesale instead of relying on
        // heuristic redaction: clap's rendered text reproduces the
        // offending argument, which may embed an inline secret
        // (`--api-token=...`, a credential URL). Help/version text stays
        // verbatim and may include environment option values.
        _ => EarlyExit::new(
            ControlPlaneRecord::usage_error(
                &command_name,
                &clap_error_kind_name(clap_error.kind()),
            ),
            ExitClass::Usage,
        ),
    }
}

fn clap_error_kind_name(kind: clap::error::ErrorKind) -> String {
    debug_name_to_snake_case(&format!("{kind:?}"))
}

fn debug_name_to_snake_case(name: &str) -> String {
    let mut normalized = String::with_capacity(name.len());
    let mut previous_was_lower_or_digit = false;

    for character in name.chars() {
        if character.is_ascii_uppercase() {
            if !normalized.is_empty() && previous_was_lower_or_digit {
                normalized.push('_');
            }
            normalized.push(character.to_ascii_lowercase());
            previous_was_lower_or_digit = false;
        } else {
            normalized.push(character);
            previous_was_lower_or_digit =
                character.is_ascii_lowercase() || character.is_ascii_digit();
        }
    }

    normalized
}

/// Write one control-plane JSON record to stderr.
///
/// This helper does not depend on `tracing`, so it is safe for clap help,
/// clap parse errors, early startup failures, TTY refusal, and panic hooks.
///
/// # Errors
///
/// Returns an error if serialisation or writing to stderr fails.
pub fn emit_control_plane_record(record: &ControlPlaneRecord) -> io::Result<()> {
    emit_stderr_json(record)
}

/// Write a caller-supplied JSON value as one locked stderr line.
///
/// # Errors
/// Returns an error if serialisation or stderr writing fails.
pub fn emit_stderr_json<T: Serialize>(value: &T) -> io::Result<()> {
    let json = serde_json::to_string(value)?;
    let mut writer = LockedStderrWriter::new();
    write_prepared_json_line(&mut writer, &json)
}

fn try_emit_control_plane_record(record: &ControlPlaneRecord) -> io::Result<bool> {
    try_emit_stderr_json_with_retry(record)
}

/// Try the stderr writer for up to 100 ms while another writer holds it.
///
/// Returns `Ok(false)` if that deadline expires before the writer is available.
/// The underlying stderr writer may still block after the crate mutex is acquired.
///
/// # Errors
/// Returns an error if serialisation or stderr writing fails.
pub fn try_emit_stderr_json_with_retry<T: Serialize>(value: &T) -> io::Result<bool> {
    let deadline = Instant::now() + Duration::from_millis(100);
    loop {
        match try_emit_stderr_json(value) {
            Ok(false) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(1));
            }
            result => return result,
        }
    }
}

/// Try to acquire the crate's stderr mutex without waiting for it.
///
/// The underlying stderr writer may still block after the mutex is acquired.
/// A panic hook can use this to avoid deadlock if a panic interrupted a write.
///
/// # Errors
/// Returns an error if serialisation or stderr writing fails.
pub fn try_emit_stderr_json<T: Serialize>(value: &T) -> io::Result<bool> {
    let json = serde_json::to_string(value)?;
    let Some(mut writer) = LockedStderrWriter::try_new() else {
        return Ok(false);
    };

    write_prepared_json_line(&mut writer, &json)?;
    Ok(true)
}

fn write_json_line<W: Write, T: serde::Serialize>(writer: &mut W, value: &T) -> io::Result<()> {
    let json = serde_json::to_string(value)?;
    write_prepared_json_line(writer, &json)
}

fn write_prepared_json_line<W: Write>(writer: &mut W, json: &str) -> io::Result<()> {
    let mut line = Vec::with_capacity(json.len() + 1);
    line.extend_from_slice(json.as_bytes());
    line.push(b'\n');
    writer.write_all(&line)?;
    writer.flush()
}

/// Install a JSON-only panic hook for machine-readable command-line entrypoints.
///
/// The hook emits one best-effort control-plane record on stderr and terminates
/// the process with exit code 1 without invoking Rust's default text panic hook.
pub fn install_json_panic_hook(command_name: &str) {
    install_json_panic_hook_with(command_name, |record| {
        let _ignored = try_emit_control_plane_record(record);
    });
}

/// Install the panic hook with a caller-provided record publisher.
///
/// The publisher can add caller metadata while panic payloads and source paths
/// remain suppressed by the record constructor. `publish` must not panic:
/// Rust aborts after a panic inside a panic hook and can print its payload.
pub fn install_json_panic_hook_with(
    command_name: &str,
    publish: impl Fn(&ControlPlaneRecord) + Send + Sync + 'static,
) {
    let command_name = command_name.to_string();
    std::panic::set_hook(Box::new(move |_panic_info| {
        if PANIC_REPORTED.swap(true, Ordering::SeqCst) {
            let deadline = Instant::now() + Duration::from_secs(1);
            while !PANIC_PUBLISHED.load(Ordering::Acquire) && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(1));
            }
        } else {
            let current_thread = std::thread::current();
            let thread_name = current_thread.name();
            let record = ControlPlaneRecord::panic(&command_name, thread_name);
            publish(&record);
            PANIC_PUBLISHED.store(true, Ordering::Release);
        }

        exit_process(ExitClass::Failure);
    }));
}

/// Exit the current process with a baseline exit class.
#[allow(clippy::exit)]
fn exit_process(exit: ExitClass) -> ! {
    std::process::exit(i32::from(exit.code()));
}

/// Return a TTY-refusal record when stdout is attached to a terminal.
#[must_use]
pub fn stdout_tty_refusal_record(command_name: &str) -> Option<ControlPlaneRecord> {
    if io::stdout().is_terminal() {
        Some(ControlPlaneRecord::tty_refusal(command_name))
    } else {
        None
    }
}

/// Initialise JSON stderr tracing with `RUST_LOG` / `--debug` precedence.
/// Returns `false` if another subscriber is already installed.
#[must_use]
pub fn init_json_tracing(debug: bool, default_level: tracing::Level) -> bool {
    init_json_tracing_with(debug, default_level, publish_diagnostic_stderr)
}

/// Initialise JSON tracing with a caller-supplied complete-event publisher.
/// The publisher receives one JSON event's bytes and must not panic.
/// Returns `false` if another subscriber is already installed.
#[must_use]
pub fn init_json_tracing_with(
    debug: bool,
    default_level: tracing::Level,
    publish: impl Fn(&[u8]) + Send + Sync + 'static,
) -> bool {
    tracing_subscriber::registry()
        .with(
            json_diagnostic_layer(publish)
                .with_filter(json_diagnostic_filter(debug, default_level)),
        )
        .try_init()
        .is_ok()
}

/// Build the JSON diagnostic layer for a caller-owned tracing registry.
/// The publisher receives one complete JSON event's bytes and must not panic.
#[must_use]
pub fn json_diagnostic_layer<S>(publish: impl Fn(&[u8]) + Send + Sync + 'static) -> impl Layer<S>
where
    S: tracing::Subscriber + for<'span> LookupSpan<'span>,
{
    tracing_subscriber::fmt::layer()
        .json()
        .with_writer(DiagnosticPublisher(publish))
}

/// Resolve the JSON diagnostic filter using nonempty `RUST_LOG`, then `--debug`,
/// then the caller's default level. Invalid directives fall back to info.
#[must_use]
pub fn json_diagnostic_filter(
    debug: bool,
    default_level: tracing::Level,
) -> tracing_subscriber::EnvFilter {
    let directive = tracing_filter(debug, default_level).directive;
    tracing_subscriber::EnvFilter::try_new(directive).unwrap_or_else(|_error| {
        tracing_subscriber::EnvFilter::new(level_directive(tracing::Level::INFO))
    })
}

/// Serialise `value` as one JSON object + trailing newline to stdout.
///
/// # Errors
///
/// Returns an error if serialisation or writing to stdout fails.
pub fn emit_result<T: serde::Serialize>(value: &T) -> io::Result<()> {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    write_json_line(&mut out, value)
}

struct DiagnosticPublisher<F>(F);

impl<'writer, F> MakeWriter<'writer> for DiagnosticPublisher<F>
where
    F: Fn(&[u8]) + Send + Sync + 'static,
{
    type Writer = JsonDiagnostic<'writer, F>;

    fn make_writer(&'writer self) -> Self::Writer {
        JsonDiagnostic(Vec::new(), &self.0)
    }
}

// Tracing may write a record in fragments. Buffer exactly this writer's event
// before adding metadata, without rewriting or reparsing corpus result objects.
struct JsonDiagnostic<'a, F: Fn(&[u8])>(Vec<u8>, &'a F);

impl<F: Fn(&[u8])> Write for JsonDiagnostic<'_, F> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<F: Fn(&[u8])> Drop for JsonDiagnostic<'_, F> {
    fn drop(&mut self) {
        (self.1)(&self.0);
    }
}

fn publish_diagnostic_stderr(bytes: &[u8]) {
    let mut writer = LockedStderrWriter::new();
    let _ignored = writer.write_all(bytes);
}

struct LockedStderrWriter {
    _guard: MutexGuard<'static, ()>,
    stderr: io::Stderr,
}

impl LockedStderrWriter {
    fn new() -> Self {
        Self {
            _guard: STDERR_WRITE_LOCK
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
            stderr: io::stderr(),
        }
    }

    fn try_new() -> Option<Self> {
        match STDERR_WRITE_LOCK.try_lock() {
            Ok(guard) => Some(Self {
                _guard: guard,
                stderr: io::stderr(),
            }),
            Err(TryLockError::Poisoned(poisoned)) => Some(Self {
                _guard: poisoned.into_inner(),
                stderr: io::stderr(),
            }),
            Err(TryLockError::WouldBlock) => None,
        }
    }
}

impl Write for LockedStderrWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.stderr.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stderr.flush()
    }
}

/// Common `--debug` flag for all helpers. Flatten into each
/// binary's `Args` struct via `#[command(flatten)]`.
#[derive(Debug, Clone, clap::Args)]
pub struct DebugArgs {
    /// Enable debug-level logging on stderr.
    #[arg(long)]
    pub debug: bool,
}
