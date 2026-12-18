//! # Machine-output tests
//!
//! | Test                                  | What it covers                                   |
//! |---------------------------------------|--------------------------------------------------|
//! | `emit_result_writes_one_json_line`           | `emit_result` produces compact JSON + trailing newline. |
//! | `emit_result_propagates_serialisation_error` | A non-`Serialize`-friendly value surfaces `Err`. |
//! | `emit_result_propagates_writer_error`        | A failing writer surfaces `Err` (broken pipe).   |
//! | `partial_stdout_write_during_emit_result_is_not_reverted` | A mid-write pipe break leaves a partial prefix. |
//! | `emit_result_to_real_stdout_succeeds`        | `emit_result` itself writes to the captured stdout.     |
//! | `debug_args_parses_default`            | `DebugArgs::debug` defaults to `false`.           |
//! | `debug_args_parses_long_flag`          | `--debug` flips `DebugArgs::debug` to `true`.     |
//! | `command_exit_codes_match_contract`   | Baseline process statuses are fixed.             |
//! | `control_record_serialises_shape`      | Shared stderr record shape is stable.            |
//! | `json_line_writer_appends_newline`      | JSON record helper writes one complete line.     |
//! | `usage_error_record_carries_fields`    | Usage records include exit code and clap kind.   |
//! | `tty_refusal_record_carries_fields`    | TTY refusal records identify stdout and code 2.  |
//! | `panic_record_suppresses_payload_and_location` | Panic records omit source paths and payloads. |
//! | `panic_hook_waits_for_busy_writer_and_first_publisher` | A busy writer and racing panic publish one complete record. |
//! | `parse_args_from_returns_help_record`  | Clap help becomes JSON stderr control data.      |
//! | `parse_args_from_returns_version_record` | Clap version becomes JSON stderr control data. |
//! | `sole_version_carries_caller_metadata` | Sole version uses entrypoint and manifest identity. |
//! | `sole_version_carries_compiled_commit` | A supplied commit is included. |
//! | `sole_version_leaves_other_arguments_alone` | Only the exact sole argument matches. |
//! | `sole_version_handles_non_utf8_arguments` | OS arguments need no Unicode conversion. |
//! | `parse_args_from_returns_usage_record` | Clap argv errors become JSON usage records.      |
//! | `tracing_filter_prefers_rust_log`      | `RUST_LOG` wins over `--debug`.                  |
//! | `tracing_filter_uses_debug_flag`       | `--debug` selects debug without `RUST_LOG`.      |
//! | `tracing_filter_uses_default_level`    | Default level is used last.                      |
//! | `json_diagnostic_layer_composes_with_another_layer` | Complete JSON lines match the prior formatter. |
//! | `json_diagnostic_filter_public_precedence` | Public filter behavior and independent layers. |
//! | `json_diagnostic_filter_public_precedence` | Initializer bytes match the prior subscriber. |
//! | `redacts_sensitive_field_values`       | Secret-like field names are hidden.              |
//! | `redacts_camel_case_key_names` | Camel-case secret keys are hidden while public keys remain readable. |
//! | `redacts_database_url_secrets`         | DB credentials and query secrets are removed.    |
//! | `redaction_surroundings` | Promised forms remain redacted in surrounding prose and punctuation. |
//! | `quoted_assignment_examples` | Quoted and spaced assignments retain their documented shape. |
//! | `redaction_short_sequences` | Short token sequences stay stable and hide promised forms. |
//! | `redacts_credentials_in_any_url_scheme` | HTTPS and custom-scheme credentials are removed. |
//! | `urls_are_redacted_before_assignment_separators` | URL credentials and query keys are hidden before assignment splitting. |
//! | `redacts_secrets_in_free_form_text`    | key=value and URL secrets scrubbed from text.    |
//! | `redacts_key_equals_credential_url_token` | `--key=credential-url` tokens are scrubbed.   |
//! | `redacts_credential_url_in_error_chain_text` | key=URL inside a longer sentence is scrubbed. |
//! | `redacts_sensitive_url_fragments`      | OAuth-style fragment secrets are dropped.        |
//! | `unparseable_url_ish_token_fails_closed` | Unparseable `://` tokens become `[redacted]`.  |
//! | `keeps_non_sensitive_key_value_tokens` | Safe key=value tokens survive untouched.         |
//! | `redacts_runner_style_error_display`   | Runner-shaped error text loses credential URLs.  |
//! | `usage_error_text_never_reproduces_secrets` | Usage records omit argument values.         |
//! | `keeps_public_key_fields_visible`      | Public key metadata is not treated as secret.    |
//!
//! `init_json_tracing` installs a global subscriber and is exercised only
//! by separate process tests; scoped registry tests stay in this binary.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{self, Write};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use clap::Parser;
use serde::Serialize;
use serde_json::json;
use tracing_subscriber::layer::{Layer, SubscriberExt};

struct WitnessLayer(Arc<AtomicUsize>);

impl<S: tracing::Subscriber> Layer<S> for WitnessLayer {
    fn on_event(
        &self,
        _event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        self.0.fetch_add(1, Ordering::Relaxed);
    }
}

use crate::{
    CONTROL_PLANE_SCHEMA, ControlPlaneFields, ControlPlaneRecord, ControlPlaneRecordKind,
    DebugArgs, ExitClass, REDACTED, StandardStream, TracingFilterSource, parse_args_from,
    redact_field_value, redact_url, tracing_filter_from_rust_log, write_json_line,
};

use crate::observation::{MAX_OBSERVATION_LINE, write_observation_line};

/// A bounded observation is a single identified JSON control record.
///
/// # Panics
/// Panics only if the fixed record violates its wire contract.
/// ´test:unit:observation-records-are-bounded-identified-and-classified´
#[test]
fn observation_records_are_bounded_identified_and_classified() {
    let record = ControlPlaneRecord::observation("example", json!({"value": 3}));
    let mut bytes = Vec::new();
    write_observation_line(&mut bytes, &record).expect("bounded observation");
    let value: serde_json::Value = serde_json::from_slice(&bytes).expect("one JSON record");
    assert_eq!(value["kind"], "observation");
    assert_eq!(value["schema"], super::OBSERVATION_CONTROL_SCHEMA);
    assert_eq!(value["fields"]["type"], "observation");
    assert_eq!(value["fields"]["observation"]["value"], 3);
    assert_eq!(bytes.last(), Some(&b'\n'));
    let too_large = ControlPlaneRecord::observation(
        "example",
        json!({"value": "x".repeat(MAX_OBSERVATION_LINE)}),
    );
    let mut refused = Vec::new();
    assert_eq!(
        write_observation_line(&mut refused, &too_large)
            .expect_err("oversized record")
            .kind(),
        io::ErrorKind::InvalidData
    );
    assert_eq!(refused, Vec::<u8>::new());
}

/// A failed observation write leaves its already emitted bytes intact.
///
/// # Panics
/// Panics only if the fixed writer violates its delivery contract.
/// ´test:unit:observation-delivery-failure-does-not-repair-a-partial-record´
#[test]
fn observation_delivery_failure_does_not_repair_a_partial_record() {
    let record = ControlPlaneRecord::observation("example", json!({"value": 3}));
    let mut writer = PrefixThenFailWriter {
        written: Vec::new(),
        limit: 17,
    };
    assert_eq!(
        write_observation_line(&mut writer, &record)
            .expect_err("broken writer")
            .kind(),
        io::ErrorKind::BrokenPipe
    );
    assert_eq!(writer.written.len(), 17);
    assert_ne!(writer.written.last(), Some(&b'\n'));
}

/// A `Write` that fails every call with `BrokenPipe`.
///
/// Used to cover the `emit_result` error branch without actually
/// closing stdout.
struct FailingWriter;

impl Write for FailingWriter {
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "test: pipe closed",
        ))
    }

    fn flush(&mut self) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "test: pipe closed",
        ))
    }
}

/// A `Write` that accepts a bounded prefix of bytes and then fails —
/// modeling a stdout pipe that breaks partway through result emission.
struct PrefixThenFailWriter {
    written: Vec<u8>,
    limit: usize,
}

impl Write for PrefixThenFailWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.written.len() >= self.limit {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "test: pipe closed mid-write",
            ));
        }
        let take = buf.len().min(self.limit - self.written.len());
        self.written.extend_from_slice(&buf[..take]);
        Ok(take)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Parser)]
#[command(name = "fixture-helper", version = "1.2.3", about = "Fixture helper")]
#[allow(dead_code)]
struct FixtureCli {
    #[arg(long)]
    name: Option<String>,

    #[command(flatten)]
    base: DebugArgs,
}

/// Pure helper that mirrors `emit_result` but writes to an arbitrary
/// `Write`. Lets us assert the on-the-wire bytes without
/// touching the real `stdout()` lock (which would interleave
/// with cargo's own captured-output machinery).
fn emit_result_to<W: Write, T: Serialize>(mut w: W, value: &T) -> io::Result<()> {
    let json = serde_json::to_string(value)?;
    w.write_all(json.as_bytes())?;
    w.write_all(b"\n")?;
    w.flush()
}

/// ´test:unit:emit-result-writes-one-json-line´
#[test]
fn emit_result_writes_one_json_line() {
    // BTreeMap to fix key order so the assertion is stable.
    let mut value: BTreeMap<&str, u32> = BTreeMap::new();
    value.insert("a", 1);
    value.insert("b", 2);

    let mut buf = Vec::new();
    emit_result_to(&mut buf, &value).expect("emit must succeed for a writable buffer");

    assert_eq!(buf, b"{\"a\":1,\"b\":2}\n");
}

/// ´test:unit:emit-result-propagates-writer-error´
#[test]
fn emit_result_propagates_writer_error() {
    let value = serde_json::json!({"k": "v"});
    let err = emit_result_to(FailingWriter, &value).expect_err("emit must surface writer errors");
    assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
}

/// ´test:unit:partial-stdout-write-during-emit-result-is-not-reverted´
#[test]
fn partial_stdout_write_during_emit_result_is_not_reverted() {
    // A pipe that breaks partway through result emission: `emit_result` surfaces
    // the error, but the prefix it already wrote cannot be un-written.
    // The contract therefore promises empty stdout only *before* result
    // publication begins, never during it (the partial-write contract).
    let value = serde_json::json!({
        "key": "a moderately long value that exceeds the prefix limit"
    });

    let mut writer = PrefixThenFailWriter {
        written: Vec::new(),
        limit: 8,
    };
    let err =
        emit_result_to(&mut writer, &value).expect_err("a mid-write pipe break surfaces an error");

    assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
    assert_eq!(
        writer.written.len(),
        8,
        "the partial prefix was already published to stdout and cannot be reverted",
    );
}

/// ´test:unit:emit-result-propagates-serialisation-error´
#[test]
fn emit_result_propagates_serialisation_error() {
    // `serde_json::Map` keys must be strings; a map keyed by a
    // non-string serialises to an `io::Error` wrapped serde
    // failure when bridged through `serde_json::to_string`.
    //
    // Easier route: a custom `Serialize` impl that always errors.
    use serde::Serializer;

    struct AlwaysFails;
    impl Serialize for AlwaysFails {
        fn serialize<S: Serializer>(&self, _s: S) -> Result<S::Ok, S::Error> {
            Err(serde::ser::Error::custom("test: forced failure"))
        }
    }

    let mut buf = Vec::new();
    let err = emit_result_to(&mut buf, &AlwaysFails).expect_err("must surface ser error");
    // `serde_json::Error` converts to `io::Error` via `From`,
    // which preserves a non-Other kind only for IO sources;
    // for ser errors the kind is `InvalidData` or `Other`
    // depending on serde-json version. Don't pin the kind —
    // the contract is "an error is returned and nothing is
    // written".
    assert!(buf.is_empty(), "no bytes should be written on ser failure");
    drop(err); // kind not asserted, see comment above.
}

/// ´test:unit:emit-result-to-real-stdout-succeeds´
#[test]
fn emit_result_to_real_stdout_succeeds() {
    // Cover the real `emit_result` (which writes to `io::stdout`)
    // — under cargo test, stdout is captured and a write is
    // always allowed, so this just exercises the happy path.
    crate::emit_result(&serde_json::json!({"k": "v"}))
        .expect("emit must succeed under captured stdout");
}

/// ´test:unit:debug-args-parses-default´
#[test]
fn debug_args_parses_default() {
    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        base: DebugArgs,
    }

    let parsed = Cli::try_parse_from(["prog"]).expect("no args is valid");
    assert!(!parsed.base.debug);
}

/// ´test:unit:debug-args-parses-long-flag´
#[test]
fn debug_args_parses_long_flag() {
    #[derive(Parser)]
    struct Cli {
        #[command(flatten)]
        base: DebugArgs,
    }

    let parsed = Cli::try_parse_from(["prog", "--debug"]).expect("--debug is valid");
    assert!(parsed.base.debug);
}

/// ´test:unit:command-exit-codes-match-contract´
#[test]
fn command_exit_codes_match_contract() {
    assert_eq!(ExitClass::Success.code(), 0);
    assert_eq!(ExitClass::Failure.code(), 1);
    assert_eq!(ExitClass::Usage.code(), 2);
}

/// ´test:unit:control-record-serialises-shape´
#[test]
fn control_record_serialises_shape() {
    let record = ControlPlaneRecord::new("fixture", ControlPlaneRecordKind::Status, "ready", None);
    let value = serde_json::to_value(record).unwrap();

    assert_eq!(value["schema"], json!(CONTROL_PLANE_SCHEMA));
    assert_eq!(value["command"], json!("fixture"));
    assert_eq!(value["kind"], json!("status"));
    assert_eq!(value["message"], json!("ready"));
    assert!(value.get("fields").is_none());
}

/// ´test:unit:json-line-writer-appends-newline´
#[test]
fn json_line_writer_appends_newline() {
    let record = ControlPlaneRecord::status("fixture", "ready");
    let mut buf = Vec::new();

    write_json_line(&mut buf, &record).expect("record should serialize");

    assert!(buf.ends_with(b"\n"));
    let line = std::str::from_utf8(&buf).expect("JSON must be UTF-8");
    let value: serde_json::Value =
        serde_json::from_str(line).expect("record must be a JSON object");
    assert_eq!(value["schema"], json!(CONTROL_PLANE_SCHEMA));
    assert_eq!(value["kind"], json!("status"));
}

/// ´test:unit:usage-error-record-carries-fields´
#[test]
fn usage_error_record_carries_fields() {
    let record = ControlPlaneRecord::usage_error("fixture", "unknown_argument");

    assert_eq!(record.kind, ControlPlaneRecordKind::UsageError);
    assert_eq!(
        record.fields,
        Some(ControlPlaneFields::UsageError {
            exit_code: ExitClass::Usage.code(),
            clap_error_kind: "unknown_argument".to_string(),
        })
    );

    let value = serde_json::to_value(record).unwrap();
    assert_eq!(value["fields"]["type"], json!("usage_error"));
    assert_eq!(value["fields"]["exit_code"], json!(2));
}

/// ´test:unit:tty-refusal-record-carries-fields´
#[test]
fn tty_refusal_record_carries_fields() {
    let record = ControlPlaneRecord::tty_refusal("fixture");

    assert_eq!(record.kind, ControlPlaneRecordKind::TtyRefusal);
    assert_eq!(
        record.fields,
        Some(ControlPlaneFields::TtyRefusal {
            exit_code: ExitClass::Usage.code(),
            stream: StandardStream::Stdout,
        })
    );
}

/// ´test:unit:panic-record-suppresses-payload-and-location´
#[test]
fn panic_record_suppresses_payload_and_location() {
    let record = ControlPlaneRecord::panic("fixture", Some("main"));
    let value = serde_json::to_value(record).unwrap();

    assert_eq!(value["kind"], json!("panic"));
    assert_eq!(value["fields"]["type"], json!("panic"));
    assert_eq!(value["fields"]["exit_code"], json!(1));
    assert_eq!(value["fields"]["thread"], json!("main"));
    assert!(value["fields"].get("payload").is_none());
    assert!(value["fields"].get("location").is_none());
}

/// ´test:unit:parse-args-from-returns-help-record´
#[test]
fn parse_args_from_returns_help_record() {
    let Err(exit) = parse_args_from::<FixtureCli, _, _>(["fixture-helper", "--help"]) else {
        panic!("help should stop parsing");
    };

    assert_eq!(exit.exit, ExitClass::Success);
    assert_eq!(exit.record.command, "fixture-helper");
    assert_eq!(exit.record.kind, ControlPlaneRecordKind::Help);

    let Some(ControlPlaneFields::Help { text }) = exit.record.fields else {
        panic!("help record should carry help text");
    };
    assert!(text.contains("Fixture helper"));
    assert!(text.contains("--debug"));
}

/// ´test:unit:sole-version-carries-caller-metadata´
#[test]
fn sole_version_carries_caller_metadata() {
    let exit = crate::version_exit_from(["--version"], "entry", "1.2.3", None)
        .expect("sole version matches");
    assert_eq!(exit.exit, ExitClass::Success);
    assert_eq!(
        serde_json::to_value(exit.record).unwrap(),
        json!({
            "schema": 1,
            "command": "entry",
            "kind": "version",
            "message": "version requested",
            "fields": {"type": "version", "version": "entry 1.2.3"}
        })
    );
}

/// ´test:unit:sole-version-carries-compiled-commit´
#[test]
fn sole_version_carries_compiled_commit() {
    let exit = crate::version_exit_from(["--version"], "entry", "1.2.3", Some("abc123"))
        .expect("sole version matches");
    assert_eq!(
        serde_json::to_value(exit.record).unwrap(),
        json!({
            "schema": 1, "command": "entry", "kind": "version",
            "message": "version requested",
            "fields": {"type": "version", "version": "entry 1.2.3", "source_commit": "abc123"}
        })
    );
}

/// ´test:unit:sole-version-leaves-other-arguments-alone´
#[test]
fn sole_version_leaves_other_arguments_alone() {
    for args in [
        vec![],
        vec!["-V"],
        vec!["--vers"],
        vec!["--version=1"],
        vec!["--version-extra"],
        vec!["version"],
        vec!["--", "--version"],
        vec!["--version", "--"],
        vec!["extra", "--version"],
        vec!["--version", "extra"],
        vec!["--version", "--version"],
    ] {
        assert!(crate::version_exit_from(args, "entry", "1.2.3", None).is_none());
    }
}

/// ´test:unit:sole-version-handles-non-utf8-arguments´
#[cfg(unix)]
#[test]
fn sole_version_handles_non_utf8_arguments() {
    use std::os::unix::ffi::OsStrExt as _;

    let invalid = OsStr::from_bytes(b"\xff");
    let version = OsStr::new("--version");
    for args in [
        vec![invalid],
        vec![invalid, version],
        vec![version, invalid],
    ] {
        assert!(crate::version_exit_from(args, "entry", "1.2.3", None).is_none());
    }
}

/// ´test:unit:parse-args-from-returns-version-record´
#[test]
fn parse_args_from_returns_version_record() {
    let Err(exit) = parse_args_from::<FixtureCli, _, _>(["fixture-helper", "--version"]) else {
        panic!("version should stop parsing");
    };

    assert_eq!(exit.exit, ExitClass::Success);
    assert_eq!(exit.record.command, "fixture-helper");
    assert_eq!(exit.record.kind, ControlPlaneRecordKind::Version);

    let Some(ControlPlaneFields::Version { version, .. }) = exit.record.fields else {
        panic!("version record should carry version text");
    };
    assert_eq!(version, "fixture-helper 1.2.3");
}

/// ´test:unit:parse-args-from-returns-usage-record´
#[test]
fn parse_args_from_returns_usage_record() {
    let Err(exit) = parse_args_from::<FixtureCli, _, _>(["fixture-helper", "--no-such-flag"])
    else {
        panic!("unknown flags should stop parsing");
    };

    assert_eq!(exit.exit, ExitClass::Usage);
    assert_eq!(exit.record.command, "fixture-helper");
    assert_eq!(exit.record.kind, ControlPlaneRecordKind::UsageError);
    assert_eq!(exit.record.message, "invalid command-line arguments");

    let Some(ControlPlaneFields::UsageError {
        exit_code,
        clap_error_kind,
    }) = exit.record.fields
    else {
        panic!("usage record should carry usage fields");
    };
    assert_eq!(exit_code, ExitClass::Usage.code());
    assert_eq!(clap_error_kind, "unknown_argument");
}

/// ´test:unit:tracing-filter-prefers-rust-log´
#[test]
fn tracing_filter_prefers_rust_log() {
    let filter = tracing_filter_from_rust_log(
        Some(OsStr::new("warn,tower_http=debug")),
        true,
        tracing::Level::INFO,
    );

    assert_eq!(filter.directive, "warn,tower_http=debug");
    assert_eq!(filter.source, TracingFilterSource::RustLog);
}

/// ´test:unit:tracing-filter-uses-debug-flag´
#[test]
fn tracing_filter_uses_debug_flag() {
    let filter = tracing_filter_from_rust_log(Some(OsStr::new("   ")), true, tracing::Level::INFO);

    assert_eq!(filter.directive, "debug");
    assert_eq!(filter.source, TracingFilterSource::DebugFlag);
}

/// ´test:unit:tracing-filter-uses-default-level´
#[test]
fn tracing_filter_uses_default_level() {
    let filter = tracing_filter_from_rust_log(None, false, tracing::Level::WARN);

    assert_eq!(filter.directive, "warn");
    assert_eq!(filter.source, TracingFilterSource::DefaultLevel);
}

/// ´test:unit:redacts-sensitive-field-values´
#[test]
fn redacts_sensitive_field_values() {
    assert_eq!(
        redact_field_value("tracker.token", "MyAccessToken"),
        REDACTED
    );
    assert_eq!(redact_field_value("smtp_password", "secret"), REDACTED);
    assert_eq!(redact_field_value("auth.private_key_pem", "PEM"), REDACTED);
}

/// ´test:unit:redacts-camel-case-key-names´
#[test]
fn redacts_camel_case_key_names() {
    for name in [
        "AccountKey",
        "SharedAccessKey",
        "signingKey",
        "encryptionKey",
    ] {
        let input = format!("{name}=PW");
        assert_eq!(crate::redact_text(&input), format!("{name}=[redacted]"));
    }
    assert_eq!(crate::redact_text("publicKey=visible"), "publicKey=visible");
}

/// ´test:unit:redacts-database-url-secrets´
#[test]
fn redacts_database_url_secrets() {
    let redacted =
        redact_url("mysql://user:pass@example.test/db?ssl-mode=required&token=abc&password=def");

    assert_eq!(redacted, "mysql://example.test/db?ssl-mode=required");
}

/// Every row of the review's redaction table is either replaced here or
/// explicitly shown to remain caller-controlled.
/// ´test:unit:redaction-contract-table´
#[test]
fn redaction_contract_table() {
    // Unparseable URL forms fail closed through both URL and field paths.
    for value in [
        "postgresql://app:PW@h1:5432,h2:5432/app",
        "postgres://app:PW@/app?host=/run/postgresql",
        "postgres://app:p/w@host/app",
    ] {
        assert_eq!(redact_url(value), REDACTED);
        assert_eq!(redact_field_value("endpoint", value), REDACTED);
    }

    // Parsed URLs: nested URLs, adjacent URLs and marked path segments
    // are replaced whole; secret query parameters are dropped.
    for value in [
        "https://a.test/?next=https://u:PW@b.test/",
        "http://a.test/,http://u:PW@b.test/",
        "https://a.test/token/PW",
    ] {
        assert_eq!(redact_url(value), REDACTED);
    }
    for key in ["sig", "X-Amz-Signature", "code"] {
        assert_eq!(
            redact_url(&format!("https://a.test/?{key}=PW&safe=ok")),
            "https://a.test/?safe=ok"
        );
    }

    // Assignment text splits on semicolons, commas and ampersands;
    // quoted values are held through the closing quote.
    for (input, expected) in [
        (
            "Server=db;User=sa;Password=PW",
            "Server=db;User=sa;Password=[redacted]",
        ),
        ("host=db,password=PW", "host=db,password=[redacted]"),
        ("password=PW&safe=ok", "password=[redacted]"),
        ("password=\"two words\"", "password=[redacted]"),
    ] {
        assert_eq!(crate::redact_text(input), expected);
        assert_eq!(crate::redact_text(expected), expected);
    }
    assert_eq!(crate::redact_text("token=[redacted]"), "token=[redacted]");
    assert_eq!(crate::redact_text("token=PW[redacted]"), "token=[redacted]");

    // Colon fields retain a useful prefix and replace the remainder.
    for (input, expected) in [
        ("Authorization: Bearer PW", "Authorization: [redacted]"),
        ("password: PW", "password: [redacted]"),
        ("{\"password\":\"PW\"}", "{\"password\": [redacted]"),
        (
            "unexpected token: expected a digit at line 4 of workers.toml",
            "unexpected token: [redacted]",
        ),
        (
            "cannot read credential: permission denied",
            "cannot read credential: [redacted]",
        ),
    ] {
        assert_eq!(crate::redact_text(input), expected);
        assert_eq!(crate::redact_text(expected), expected);
    }
    for name in [
        "authorization",
        "cookie",
        "passphrase",
        "privateKey",
        "signing_key",
    ] {
        assert_eq!(redact_field_value(name, "PW"), REDACTED);
    }
    assert_eq!(redact_field_value("public_key", "visible"), "visible");
    assert_eq!(
        redact_url("https://a.test/?public_key=visible"),
        "https://a.test/?public_key=visible"
    );

    // Record messages through status/diagnostic are replaced centrally.
    assert_eq!(
        ControlPlaneRecord::status("cmd", "password=PW").message,
        "password=[redacted]"
    );
    assert_eq!(
        ControlPlaneRecord::diagnostic("cmd", "Authorization: Bearer PW").message,
        "Authorization: [redacted]"
    );

    // Generic `new`, help, generic JSON values and tracing fields/spans
    // remain caller-controlled; the README documents these limits.
    assert_eq!(
        ControlPlaneRecord::new("cmd", ControlPlaneRecordKind::Status, "password=PW", None).message,
        "password=PW"
    );
    assert_eq!(
        ControlPlaneRecord::help("cmd", "[env: API_TOKEN=PW]").fields,
        Some(ControlPlaneFields::Help {
            text: "[env: API_TOKEN=PW]".to_string()
        })
    );
    let mut generic = Vec::new();
    write_json_line(&mut generic, &json!({"password": "PW"})).expect("generic JSON");
    assert!(String::from_utf8(generic).expect("UTF-8").contains("PW"));
}

/// Each promised form loses its invented secret across fixed prose and
/// punctuation surroundings, and the result is stable on a second pass.
/// ´test:unit:redaction-surroundings´
#[test]
fn redaction_surroundings() {
    const SECRET: &str = "D28INVENTEDSECRET";
    let mut forms = vec![
        "password=\"D28INVENTEDSECRET with spaces\"".to_string(),
        "password='D28INVENTEDSECRET with spaces'".to_string(),
        "password='D28INVENTEDSECRET it's D28INVENTEDSECRET' y".to_string(),
        "password=\"D28INVENTEDSECRET D28INVENTEDSECRET".to_string(),
        "password='D28INVENTEDSECRET\" D28INVENTEDSECRET' x".to_string(),
        "msg=\"can't password=D28INVENTEDSECRET\"".to_string(),
        "note='it password=D28INVENTEDSECRET it'".to_string(),
        "password = D28INVENTEDSECRET".to_string(),
        "password =D28INVENTEDSECRET".to_string(),
        "password= D28INVENTEDSECRET".to_string(),
        "--password=D28INVENTEDSECRET".to_string(),
        "Server=db;User=sa;Password=D28INVENTEDSECRET".to_string(),
        "host=db,password=D28INVENTEDSECRET".to_string(),
        "password=D28INVENTEDSECRET&safe=ok".to_string(),
        "--endpoint=https://user:D28INVENTEDSECRET@example.test/".to_string(),
        "https://user:D28INVENTEDSECRET@example.test/".to_string(),
        "https://example.test/#access_token=D28INVENTEDSECRET".to_string(),
        "https://example.test/token/D28INVENTEDSECRET".to_string(),
        "https://a.test/?next=https://user:D28INVENTEDSECRET@b.test/".to_string(),
        "https://a.test/,https://user:D28INVENTEDSECRET@b.test/".to_string(),
        "postgresql://app:D28INVENTEDSECRET@h1:5432,h2:5432/app".to_string(),
        "postgres://app:D28INVENTEDSECRET@/app?host=/run/postgresql".to_string(),
        "postgres://app:D28INVENTEDSECRET/w@host/app".to_string(),
        "{\"password\":\"D28INVENTEDSECRET\"}".to_string(),
    ];
    for name in [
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
        "signing_key",
    ] {
        forms.push(format!("{name}={SECRET}"));
        forms.push(format!("{name}: {SECRET}"));
    }
    for key in ["sig", "signature", "X-Amz-Signature", "code", "api_key"] {
        forms.push(format!("https://example.test/?{key}={SECRET}"));
        forms.push(format!("https://example.test/#{key}={SECRET}"));
    }
    let surroundings = [
        ("", ""),
        ("can't open ", " now"),
        ("'can't open ", " after"),
        ("\"unclosed ", ""),
        ("[", "]"),
        (",", ","),
        ("before\n", "\nafter"),
        ("before ", " api_key=D28INVENTEDSECRET"),
        ("before api_key=D28INVENTEDSECRET ", " after"),
        ("prefix '", "' suffix"),
        ("prefix (", ") suffix"),
        ("prefix [", " suffix"),
        ("msg=\"", "\""),
        ("note='", "'"),
    ];
    let mut leaks = Vec::new();
    let mut unstable = Vec::new();
    for form in forms {
        for (prefix, suffix) in surroundings {
            let input = format!("{prefix}{form}{suffix}");
            let redacted = crate::redact_text(&input);
            if redacted.contains(SECRET) {
                leaks.push(format!("{input:?} -> {redacted:?}"));
            }
            if crate::redact_text(&redacted) != redacted {
                unstable.push(format!("{input:?} -> {redacted:?}"));
            }
        }
    }
    assert!(leaks.is_empty(), "secrets survived: {leaks:?}");
    assert!(unstable.is_empty(), "second pass changed: {unstable:?}");
}

/// Quotations around ordinary names do not conceal nested sensitive names;
/// an unquoted value's second word remains outside the recognized form.
/// ´test:unit:quoted-assignment-examples´
#[test]
fn quoted_assignment_examples() {
    assert_eq!(
        crate::redact_text("can't open host=db password=D28INVENTEDSECRET"),
        "can't open host=db password=[redacted]"
    );
    for (input, expected) in [
        (
            "msg=\"can't password=PW\"",
            "msg=\"can't password=[redacted]\"",
        ),
        (
            "note='it password=PW it'",
            "note='it password=[redacted] it'",
        ),
        ("password='PW it's PW' y", "password=[redacted] y"),
        ("password=\"PW PW", "password=[redacted]"),
        ("password = PW", "password = [redacted]"),
        ("password =PW", "password = [redacted]"),
        ("password= PW", "password= [redacted]"),
    ] {
        assert_eq!(crate::redact_text(input), expected);
        assert_eq!(crate::redact_text(expected), expected);
    }
    assert_eq!(
        crate::redact_text("password=PW PW"),
        "password=[redacted] PW"
    );
    assert_eq!(crate::redact_text("password=P'W"), "password=[redacted]");
    let url = crate::redact_text("https://u:P'W@h/");
    assert!(!url.contains("P'W"));
    assert_eq!(crate::redact_text(&url), url);
}

/// Short combinations of delimiters and secret forms stay stable.
/// ´test:unit:redaction-short-sequences´
#[test]
fn redaction_short_sequences() {
    const PIECES: &[&str] = &[
        "password=",
        "password: ",
        "msg=",
        "https://u:",
        "@h/",
        "SECRET",
        "x",
        " ",
        "'",
        "\"",
        ",",
        ";",
        "&",
        "&safe=ok",
        "https://h/?q=1&sig=",
        "=",
        "(",
        "]",
    ];
    let mut frontier = vec![String::new()];
    for depth in 0..=3 {
        for text in &frontier {
            let redacted = crate::redact_text(text);
            assert_eq!(crate::redact_text(&redacted), redacted, "{text:?}");
            let assigned_secret = text.strip_prefix("password=").is_some_and(|value| {
                value.split_once("SECRET").is_some_and(|(before, _)| {
                    before == " " || before.chars().all(|ch| !ch.is_whitespace())
                })
            });
            let url_secret = text.strip_prefix("https://u:").is_some_and(|value| {
                value
                    .split_once("SECRET")
                    .is_some_and(|(before, _)| before.chars().all(|ch| !ch.is_whitespace()))
            });
            let signed_url_secret = text
                .strip_prefix("https://h/?q=1&sig=")
                .is_some_and(|value| value.starts_with("SECRET"));
            if text.contains("SECRET")
                && (assigned_secret
                    || text.starts_with("password: ")
                    || url_secret
                    || signed_url_secret)
            {
                assert!(!redacted.contains("SECRET"), "{text:?} -> {redacted:?}");
            }
        }
        if depth < 3 {
            frontier = frontier
                .iter()
                .flat_map(|prefix| PIECES.iter().map(move |piece| format!("{prefix}{piece}")))
                .collect();
        }
    }
}

#[derive(Clone)]
struct CapturedWriter(Arc<Mutex<Vec<u8>>>);

impl Write for CapturedWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// ´test:unit:tracing-fields-and-spans-remain-caller-controlled´
#[test]
fn tracing_fields_and_spans_remain_caller_controlled() {
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let captured = CapturedWriter(Arc::clone(&bytes));
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_writer(move || captured.clone())
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let span = tracing::info_span!("request", password = "SPAN_PW");
        let _entered = span.enter();
        tracing::info!(authorization = "EVENT_PW", "event");
    });
    let output = String::from_utf8(
        bytes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone(),
    )
    .expect("tracing JSON");
    assert!(output.contains("SPAN_PW"), "{output}");
    assert!(output.contains("EVENT_PW"), "{output}");
}

/// ´test:unit:json-diagnostic-layer-composes-with-another-layer´
#[test]
fn json_diagnostic_layer_composes_with_another_layer() {
    let composed = Arc::new(Mutex::new(Vec::new()));
    let published = Arc::clone(&composed);
    let seen = Arc::new(AtomicUsize::new(0));
    let diagnostic = crate::json_diagnostic_layer(move |line: &[u8]| {
        published
            .lock()
            .expect("capture lock")
            .extend_from_slice(line);
    });
    let registry = tracing_subscriber::registry()
        .with(diagnostic.with_filter(tracing_subscriber::EnvFilter::new("info")))
        .with(WitnessLayer(Arc::clone(&seen)));
    tracing::subscriber::with_default(registry, || {
        let span = tracing::info_span!("request", request_id = 7);
        let _entered = span.enter();
        tracing::info!(answer = 42, "composition witness");
    });
    assert_eq!(seen.load(Ordering::Relaxed), 1);
    let actual = composed.lock().expect("capture lock").clone();
    let legacy = Arc::new(Mutex::new(Vec::new()));
    let legacy_writer = Arc::clone(&legacy);
    let subscriber = tracing_subscriber::fmt()
        .json()
        .with_env_filter(tracing_subscriber::EnvFilter::new("info"))
        .with_writer(move || CapturedWriter(Arc::clone(&legacy_writer)))
        .finish();
    tracing::subscriber::with_default(subscriber, || {
        let span = tracing::info_span!("request", request_id = 7);
        let _entered = span.enter();
        tracing::info!(answer = 42, "composition witness");
    });
    let expected = legacy.lock().expect("capture lock").clone();
    let actual = String::from_utf8(actual).expect("composed JSON");
    let expected = String::from_utf8(expected).expect("legacy JSON");
    assert!(actual.contains("\"spans\""), "{actual}");
    assert_eq!(mask_json_timestamp(&actual), mask_json_timestamp(&expected));
}

fn mask_json_timestamp(line: &str) -> String {
    let start = line.find("\"timestamp\":\"").expect("timestamp field") + "\"timestamp\":\"".len();
    let end = start + line[start..].find('"').expect("timestamp end");
    format!("{}<timestamp>{}", &line[..start], &line[end..])
}

/// ´test:unit:json-diagnostic-filter-public-precedence´
#[test]
fn json_diagnostic_filter_public_precedence() {
    if std::env::var_os("MACHINE_OUTPUT_INIT_CHILD").is_some() {
        emit_initializer_child();
        return;
    }
    if std::env::var_os("MACHINE_OUTPUT_FILTER_CHILD").is_some() {
        let debug = std::env::var_os("MACHINE_OUTPUT_FILTER_DEBUG").is_some();
        let filter = crate::json_diagnostic_filter(debug, tracing::Level::WARN);
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let published = Arc::clone(&bytes);
        let seen = Arc::new(AtomicUsize::new(0));
        let subscriber = tracing_subscriber::registry()
            .with(
                crate::json_diagnostic_layer(move |line: &[u8]| {
                    published
                        .lock()
                        .expect("capture lock")
                        .extend_from_slice(line);
                })
                .with_filter(filter),
            )
            .with(WitnessLayer(Arc::clone(&seen)));
        tracing::subscriber::with_default(subscriber, || {
            tracing::error!("error witness");
            tracing::warn!("warn witness");
            tracing::info!("info witness");
            tracing::debug!("debug witness");
            tracing::trace!("trace witness");
        });
        let lines =
            String::from_utf8(bytes.lock().expect("capture lock").clone()).expect("JSON lines");
        let levels: Vec<_> = lines
            .lines()
            .map(|line| {
                let value: serde_json::Value = serde_json::from_str(line).expect("event JSON");
                value["level"].as_str().expect("level").to_owned()
            })
            .collect();
        writeln!(
            io::stdout(),
            "LEVELS={levels:?} COUNT={}",
            seen.load(Ordering::Relaxed)
        )
        .expect("filter output");
        return;
    }
    let executable = std::env::current_exe().expect("test executable");
    for (rust_log, debug, expected, initializer) in [
        (Some("error"), true, "[\"ERROR\"]", false),
        (
            Some("  "),
            true,
            "[\"ERROR\", \"WARN\", \"INFO\", \"DEBUG\"]",
            false,
        ),
        (None, false, "[\"ERROR\", \"WARN\"]", false),
        (
            Some("foo=notalevel"),
            true,
            "[\"ERROR\", \"WARN\", \"INFO\"]",
            false,
        ),
        (Some("off"), true, "[]", false),
        (None, false, "", true),
    ] {
        let mut command = Command::new(&executable);
        command.args([
            "--exact",
            "tests::json_diagnostic_filter_public_precedence",
            "--nocapture",
        ]);
        if initializer {
            command.env("MACHINE_OUTPUT_INIT_CHILD", "1");
        } else {
            command.env("MACHINE_OUTPUT_FILTER_CHILD", "1");
        }
        if debug {
            command.env("MACHINE_OUTPUT_FILTER_DEBUG", "1");
        }
        if let Some(value) = rust_log {
            command.env("RUST_LOG", value);
        } else {
            command.env_remove("RUST_LOG");
        }
        let output = command.output().expect("filter child");
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8(output.stdout).expect("filter output");
        if initializer {
            assert_initializer_matches_prior(&stdout);
            continue;
        }
        assert!(
            stdout.contains(&format!("LEVELS={expected} COUNT=5")),
            "{stdout}"
        );
    }
}

fn emit_initializer_child() {
    assert!(crate::init_json_tracing_with(
        false,
        tracing::Level::INFO,
        |line| {
            io::stdout().write_all(line).expect("initializer line");
        }
    ));
    let span = tracing::info_span!("request", request_id = 7);
    let _entered = span.enter();
    tracing::info!(answer = 42, "composition witness");
}

fn assert_initializer_matches_prior(stdout: &str) {
    let actual = stdout
        .lines()
        .find_map(|line| line.find('{').map(|start| &line[start..]))
        .expect("initializer JSON line");
    let bytes = Arc::new(Mutex::new(Vec::new()));
    let writer = CapturedWriter(Arc::clone(&bytes));
    let prior = tracing_subscriber::fmt()
        .json()
        .with_env_filter(tracing_subscriber::EnvFilter::new("info"))
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::with_default(prior, || {
        let span = tracing::info_span!("request", request_id = 7);
        let _entered = span.enter();
        tracing::info!(answer = 42, "composition witness");
    });
    let expected =
        String::from_utf8(bytes.lock().expect("capture lock").clone()).expect("prior JSON line");
    assert_eq!(
        format!("{}\n", mask_json_timestamp(actual)),
        mask_json_timestamp(&expected)
    );
}

struct PanickingSerializer;

impl Serialize for PanickingSerializer {
    fn serialize<S>(&self, _serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        panic!("SECRET_SERIALIZER_PAYLOAD");
    }
}

/// ´test:unit:panic-hook-child-entry´
#[test]
fn panic_hook_child_entry() {
    let Ok(mode) = std::env::var("MACHINE_OUTPUT_PANIC_CHILD") else {
        return;
    };
    match mode.as_str() {
        "named-thread" => {
            crate::install_json_panic_hook("fixture");
            let _installed = crate::init_json_tracing(true, tracing::Level::INFO);
            let thread = std::thread::Builder::new()
                .name("named-worker".to_string())
                .spawn(|| panic!("SECRET_THREAD_PAYLOAD"))
                .expect("spawn named thread");
            let _ignored = thread.join();
        }
        "serialize" => {
            crate::install_json_panic_hook("fixture");
            let _ignored = crate::emit_stderr_json(&PanickingSerializer);
        }
        "publisher" => {
            crate::install_json_panic_hook_with("fixture", |_record| {
                panic!("publisher exploded");
            });
            panic!("original panic");
        }
        "busy-writer" => {
            let (ready, held) = std::sync::mpsc::channel();
            let _holder = std::thread::spawn(move || {
                let _guard = crate::STDERR_WRITE_LOCK.lock().expect("stderr mutex");
                ready.send(()).expect("signal holder");
                std::thread::sleep(Duration::from_millis(25));
            });
            held.recv().expect("wait for holder");
            crate::install_json_panic_hook("fixture");
            panic!("BUSY_WRITER_PAYLOAD");
        }
        "racing-panic" => {
            let entered = Arc::new(AtomicBool::new(false));
            let publisher_entered = Arc::clone(&entered);
            crate::install_json_panic_hook_with("fixture", move |record| {
                publisher_entered.store(true, Ordering::Release);
                std::thread::sleep(Duration::from_millis(80));
                let _ignored = crate::try_emit_stderr_json(record);
            });
            let _first = std::thread::spawn(|| panic!("FIRST_THREAD_PAYLOAD"));
            while !entered.load(Ordering::Acquire) {
                std::thread::yield_now();
            }
            panic!("SECOND_THREAD_PAYLOAD");
        }
        "generic-json" => {
            crate::emit_stderr_json(&json!({"password": "PW"})).expect("generic stderr");
        }
        _ => panic!("unknown child mode"),
    }
}

/// ´test:unit:panic-hook-suppresses-named-thread-and-serializer-payloads´
#[test]
fn panic_hook_suppresses_named_thread_and_serializer_payloads() {
    let executable = std::env::current_exe().expect("test executable");
    for (mode, forbidden) in [
        ("named-thread", "SECRET_THREAD_PAYLOAD"),
        ("serialize", "SECRET_SERIALIZER_PAYLOAD"),
    ] {
        let output = Command::new(&executable)
            .args(["--exact", "tests::panic_hook_child_entry", "--nocapture"])
            .env("MACHINE_OUTPUT_PANIC_CHILD", mode)
            .env_remove("RUST_LOG")
            .output()
            .expect("child process");
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let stderr = String::from_utf8(output.stderr).expect("JSON stderr");
        assert_eq!(stderr.lines().count(), 1, "{stderr}");
        assert!(!stderr.contains(forbidden), "{stderr}");
        assert!(!stderr.contains("src/tests.rs"), "{stderr}");
        assert!(!stderr.contains("location"), "{stderr}");
        assert!(!stderr.contains("payload"), "{stderr}");
        let record: serde_json::Value = serde_json::from_str(&stderr).expect("panic record");
        assert_eq!(record["kind"], "panic");
        if mode == "named-thread" {
            assert_eq!(record["fields"]["thread"], "named-worker");
        }
    }
}

/// A busy writer and racing panic leave one complete record.
///
/// # Panics
/// Panics only if a child process cannot start or its panic record is incomplete.
///
/// ´test:unit:panic-hook-waits-for-busy-writer-and-first-publisher´
#[test]
fn panic_hook_waits_for_busy_writer_and_first_publisher() {
    let executable = std::env::current_exe().expect("test executable");
    for mode in ["busy-writer", "racing-panic"] {
        let output = Command::new(&executable)
            .args(["--exact", "tests::panic_hook_child_entry", "--nocapture"])
            .env("MACHINE_OUTPUT_PANIC_CHILD", mode)
            .output()
            .expect("child process");
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let stderr = String::from_utf8(output.stderr).expect("JSON stderr");
        assert_eq!(stderr.lines().count(), 1, "{mode}: {stderr}");
        let record: serde_json::Value = serde_json::from_str(&stderr).expect("panic record");
        assert_eq!(record["kind"], "panic");
        assert!(!stderr.contains("PAYLOAD"));
    }
}

/// ´test:unit:panicking-publisher-is-not-a-supported-panic-hook´
#[test]
fn panicking_publisher_is_not_a_supported_panic_hook() {
    let output = Command::new(std::env::current_exe().expect("test executable"))
        .args(["--exact", "tests::panic_hook_child_entry", "--nocapture"])
        .env("MACHINE_OUTPUT_PANIC_CHILD", "publisher")
        .output()
        .expect("child process");
    assert!(!output.status.success());
    assert_ne!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("publisher exploded"));
}

/// ´test:unit:generic-stderr-json-remains-caller-controlled´
#[test]
fn generic_stderr_json_remains_caller_controlled() {
    let output = Command::new(std::env::current_exe().expect("test executable"))
        .args(["--exact", "tests::panic_hook_child_entry", "--nocapture"])
        .env("MACHINE_OUTPUT_PANIC_CHILD", "generic-json")
        .output()
        .expect("child process");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stderr, b"{\"password\":\"PW\"}\n");
}

/// ´test:unit:keeps-public-key-fields-visible´
#[test]
fn keeps_public_key_fields_visible() {
    assert_eq!(
        redact_field_value("auth.public_key_path", "/etc/app/public.pem"),
        "/etc/app/public.pem"
    );
}

/// ´test:unit:redacts-credentials-in-any-url-scheme´
#[test]
fn redacts_credentials_in_any_url_scheme() {
    assert_eq!(
        crate::redact_url("https://user:password@example.test/path?api_key=secret&page=2"),
        "https://example.test/path?page=2"
    );

    assert_eq!(
        crate::redact_url("rpc://alice:hunter2@node.test:7041/"),
        "rpc://node.test:7041/"
    );

    // A safe public URL is returned unchanged (borrowed).
    assert_eq!(
        crate::redact_url("https://example.test/docs?page=2"),
        "https://example.test/docs?page=2"
    );

    // A non-URL value is untouched.
    assert_eq!(crate::redact_url("not a url"), "not a url");

    // A non-database field value carrying a credential URL is
    // scrubbed on the generic field path too.
    assert_eq!(
        redact_field_value("endpoint", "https://user:password@example.test/?api_key=x"),
        "https://example.test/"
    );
}

/// ´test:unit:urls-are-redacted-before-assignment-separators´
#[test]
fn urls_are_redacted_before_assignment_separators() {
    for separator in ['&', ',', ';'] {
        let input = format!("postgres://app:a{separator}PW@host/db");
        let redacted = crate::redact_text(&input);
        assert!(!redacted.contains("PW"), "{input:?} -> {redacted:?}");
        assert_eq!(crate::redact_text(&redacted), redacted);
    }
    for input in [
        "https://app:12&PW@host/",
        "https://maps.test/api?q=1&key=PW",
        "https://b.test/o?sv=1&sig=PW",
        "https://b.test/o?sv=1&code=PW",
        "https://b.test/o?sv=1&X-Amz-Signature=PW",
        "https://b.test/o?next=https%3A%2F%2Fapp%3APW%40b.test%2F",
    ] {
        let redacted = crate::redact_text(input);
        assert!(!redacted.contains("PW"), "{input:?} -> {redacted:?}");
        assert_eq!(crate::redact_text(&redacted), redacted);
    }
    assert_eq!(
        crate::redact_text("https://app:12/PW@host/"),
        "https://app:12/PW@host/"
    );
}

/// ´test:unit:redacts-secrets-in-free-form-text´
#[test]
fn redacts_secrets_in_free_form_text() {
    let text = "error: unexpected argument '--api-token=SHOULD_NOT_APPEAR' found\n\
                endpoint https://user:pw@example.test/ retried";

    let redacted = crate::redact_text(text);

    assert!(!redacted.contains("SHOULD_NOT_APPEAR"));
    assert!(!redacted.contains("user:pw"));
    assert!(redacted.contains(&format!("--api-token={REDACTED}")));
    assert!(redacted.contains("https://example.test/"));
    assert!(redacted.contains("error: unexpected argument"));
    // Whitespace and safe text survive untouched.
    assert!(redacted.contains('\n'));
}

/// ´test:unit:redacts-key-equals-credential-url-token´
#[test]
fn redacts_key_equals_credential_url_token() {
    // The whole token fails `Url::parse` (the `--endpoint=` prefix is
    // not a scheme), so the value side must be redacted on its own.
    let redacted =
        crate::redact_text("--endpoint=https://user:password@example.test/path?api_key=secret");

    assert_eq!(redacted, "--endpoint=https://example.test/path");
    assert!(!redacted.contains("password"));
    assert!(!redacted.contains("secret"));
}

/// ´test:unit:redacts-credential-url-in-error-chain-text´
#[test]
fn redacts_credential_url_in_error_chain_text() {
    let text = "request failed: endpoint=https://user:pw@example.test/ (attempt 2 of 3)";

    let redacted = crate::redact_text(text);

    assert!(!redacted.contains("user:pw"));
    assert!(redacted.contains("endpoint=https://example.test/"));
    assert!(redacted.contains("request failed:"));
    assert!(redacted.contains("(attempt 2 of 3)"));
}

/// ´test:unit:redacts-sensitive-url-fragments´
#[test]
fn redacts_sensitive_url_fragments() {
    // OAuth implicit-grant style: the secret rides in the fragment,
    // which query-pair scrubbing never sees. Safe pieces survive.
    assert_eq!(
        crate::redact_url("https://example.test/cb#access_token=abc&state=xyz"),
        "https://example.test/cb#state=xyz"
    );

    // A fully sensitive fragment is cleared outright.
    assert_eq!(
        crate::redact_url("https://example.test/cb#access_token=abc"),
        "https://example.test/cb"
    );

    // Fragment secrets are also caught on the free-text path.
    let redacted = crate::redact_text("redirected to https://example.test/cb#id_token=SECRET");
    assert!(!redacted.contains("SECRET"));
}

/// ´test:unit:unparseable-url-ish-token-fails-closed´
#[test]
fn unparseable_url_ish_token_fails_closed() {
    // "://user:pw@" has no scheme, so `Url::parse` fails even after
    // substring extraction; the token must not be echoed verbatim.
    assert_eq!(
        crate::redact_text("connect to ://user:pw@ failed"),
        format!("connect to {REDACTED} failed")
    );

    // "https://" alone fails parsing too (empty host).
    assert_eq!(crate::redact_text("https://"), REDACTED);
}

/// ´test:unit:keeps-non-sensitive-key-value-tokens´
#[test]
fn keeps_non_sensitive_key_value_tokens() {
    let text = "--retries=5 mode=fast";

    assert_eq!(crate::redact_text(text), text);
}

/// ´test:unit:redacts-runner-style-error-display´
#[test]
fn redacts_runner_style_error_display() {
    // The generic runners pass arbitrary `Display` error text through
    // `redact_text` before logging; this covers that text shape.
    let error_display =
        "command failed: error connecting to https://svc:token123@api.example.test/v1: timeout";

    let redacted = crate::redact_text(error_display);

    assert!(!redacted.contains("token123"));
    assert!(redacted.contains("https://api.example.test/v1"));
    assert!(redacted.contains("command failed:"));
    assert!(redacted.contains("timeout"));
}

/// ´test:unit:usage-error-text-never-reproduces-secrets´
#[test]
fn usage_error_text_never_reproduces_secrets() {
    let Err(exit) =
        parse_args_from::<FixtureCli, _, _>(["fixture-helper", "--api-token=SHOULD_NOT_APPEAR"])
    else {
        panic!("unknown secret-bearing argument must fail parsing");
    };

    assert_eq!(exit.exit, ExitClass::Usage);

    let rendered = serde_json::to_string(&exit.record).unwrap();

    assert!(
        !rendered.contains("SHOULD_NOT_APPEAR"),
        "usage record leaked the secret: {rendered}"
    );
}
