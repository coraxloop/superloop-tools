# Machine output for command-line programs

`superloop-machine-output` provides a JSON output contract for programs called by other programs. A successful result is one JSON object and a newline on stdout. Control records, help, version, usage errors and tracing events are written as JSON on stderr. The crate provides a terminal check; a caller that wants to refuse terminal stdout must call `stdout_tty_refusal_record`, write the record and exit with usage status 2 before producing a result. `emit_result` itself writes to stdout without checking the terminal.

The baseline exit classes are success 0, failure 1 and usage 2. A command may define further statuses without this crate assigning their meanings. `ExitClass` gives those three classes and their numeric and standard-library exit codes. `EarlyExit` pairs an early control record with an exit class.

Control records carry a schema number for their kind, a command name, a kind, a message and optional kind-specific fields. The existing kinds use `CONTROL_PLANE_SCHEMA` (currently 1); a new kind starts at the next number, while existing kinds keep their number and bytes. Adding an optional field keeps that kind's number. Renaming, removing or changing the meaning of a field raises the affected kind's number. The kinds are help, version, usage error, terminal refusal, panic, status, diagnostic and observation. `clap_error_kind` is clap's parser error category, not its rendered text or an argument value. Help and version text is preserved as supplied; callers must make that text safe to publish.

`ControlPlaneRecord::observation` carries caller-defined JSON measurement data. Its envelope uses schema 2 for the added kind while existing record kinds retain schema 1 and their bytes. The caller owns its payload vocabulary and validation. An observation record is bounded when published with `observation::emit_observation_line`, which encodes the complete line before writing any byte through the locked stderr writer; the generic `emit_control_plane_record` does not apply that bound. `observation::write_observation_line` provides the same bound for a supplied writer. A caller supplies its own identity envelope and decides when to capture. The bounded writers return delivery errors without changing a caller's selected operation result or repairing partial stderr output.

`version_exit_from` recognizes only a sole `--version` argument. `version_or_exit` applies that check to process arguments and writes the record before exiting. `parse_args_from` returns either parsed arguments or an `EarlyExit`; `parse_args_or_exit` writes the early record and exits. `DebugArgs` supplies a `--debug` flag for callers using clap. The caller supplies command name, version and optional source commit.

Install `install_json_panic_hook` before fallible argument handling. It emits at most one best-effort JSON panic record, then exits 1. The record may contain a thread name and contains neither the panic payload nor raw source location, including with debug enabled. `install_json_panic_hook_with` accepts a caller's publisher; that publisher must not panic. Rust can print the publisher's payload and abort if it panics. A busy crate stderr writer is retried briefly; the underlying stderr stream can still block or fail.

`init_json_tracing` selects a filter from nonempty `RUST_LOG`, then `--debug`, then the caller's default level. Invalid directives fall back to info. `init_json_tracing_with` accepts a caller's complete-event byte publisher. Callers composing their own tracing registry can use `json_diagnostic_layer(publish)` for the same JSON event writer and `json_diagnostic_filter(debug, default_level)` for the same filter resolution. Attach the returned filter to the JSON layer with `Layer::with_filter`, never to the registry: a registry-level `EnvFilter` would let `RUST_LOG=off` silence the caller's other layers. The publisher must not panic. The signatures expose `tracing-subscriber` 0.3 types (`Layer`, `LookupSpan`, `EnvFilter`), so callers need the same 0.3 API and a move to 0.4 would be breaking. `emit_control_plane_record` and `emit_stderr_json` write one locked JSON line to stderr; `try_emit_stderr_json` tries the crate's lock once, while `try_emit_stderr_json_with_retry` retries a busy crate writer for up to 100 ms. `emit_result` writes a JSON result to stdout. Callers own their metadata, version presentation and any checks required before a successful result. A failed check can still be described with `ControlPlaneRecord::diagnostic` and published on stderr.

The private field-name matcher recognizes any name containing `api_key`, `apikey`, `authorization`, `cookie`, `credential`, `passphrase`, `passwd`, `password`, `private_key`, `privatekey`, `pwd`, `secret` or `token`, and names ending in `_key`, except `public_key` and `publicKey`. For example, `max_tokens`, `AccountKey`, `SharedAccessKey`, `signingKey` and `encryptionKey` are hidden. URL redaction removes userinfo and sensitive query and fragment fields, including `sig`, `signature`, `X-Amz-Signature` and `code`. A URL with a decoded query value containing `://`, an unparseable shape, a nested or adjacent URL, or a marked path segment is replaced whole. `https://app:12/PW@host/` remains visible because it parses as a port and path rather than a password.

`redact_text` processes each whitespace-delimited URL-shaped run before splitting assignments. It recognizes sensitive `key=value` assignments across whitespace, semicolons, commas and ampersands, including a quoted value. Those separators inside a sensitive assignment remain part of the hidden value. A quotation mark separates only at the start of a token or directly after `=`; inside a token it is ordinary text. For a sensitive colon field or assignment with space on either side of `=`, it keeps text through the first separator and replaces the rest. An unquoted value containing spaces, such as `password=PW PW`, can leave the second word visible. `ControlPlaneRecord::status` and `ControlPlaneRecord::diagnostic` apply redaction to their messages. Reapplying `redact_text` leaves its output unchanged.

Generic record construction, generic JSON values, tracing event and span fields, and help text are written as supplied. Clap users who expose environment-backed options should set `hide_env_values`. Redaction does not prove free text to be free of secrets; prefer structured, known-safe fields when possible.

This crate has no internal crate dependencies. It reads `RUST_LOG`, process arguments and terminal status. It writes stdout and stderr, and does not inspect a caller's files or runtime.

This complete entry point shows the publication order. The example is compiled as a documentation test.

```no_run
use clap::Parser;
use superloop_machine_output::{
    DebugArgs, ExitClass, emit_result, emit_control_plane_record, init_json_tracing,
    install_json_panic_hook, parse_args_or_exit, stdout_tty_refusal_record,
};

#[derive(Debug, Parser)]
struct Args {
    #[command(flatten)]
    base: DebugArgs,
}

fn main() -> std::io::Result<()> {
    install_json_panic_hook("example");
    let args: Args = parse_args_or_exit();
    let _installed = init_json_tracing(args.base.debug, tracing::Level::INFO);
    if let Some(record) = stdout_tty_refusal_record("example") {
        emit_control_plane_record(&record)?;
        std::process::exit(i32::from(ExitClass::Usage.code()));
    }
    emit_result(&serde_json::json!({"ok": true}))
}
```
