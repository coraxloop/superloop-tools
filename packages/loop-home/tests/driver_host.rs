//! Public owner-side driver entry with isolated executable stand-ins.

use std::ffi::OsString;
use std::fs::{self, Permissions};
use std::io::Write as _;
use std::os::unix::ffi::OsStringExt as _;
use std::os::unix::fs::{MetadataExt as _, PermissionsExt as _};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

static NEXT: AtomicU64 = AtomicU64::new(0);

/// # Panics
/// Panics if a host Agy request requires an Agy selector in workers settings.
/// ´claim:loophome:host-selector-preserves-boxed-two-vendor-boundary´
/// ´test:integration:host-selector-replaces-only-two-vendor-configured-values´
#[test]
fn host_selector_replaces_only_two_vendor_configured_values() {
    let fixture = Fixture::new();
    let accepted = fixture.run("agy", &[OsString::from("-nstep")]);
    assert_eq!(accepted.status.code(), Some(37), "{accepted:?}");
    assert!(
        fs::read_to_string(fixture.home.join("argv"))
            .expect("host argv")
            .contains("--backend\nagy\n")
    );

    let fixture = Fixture::new();
    fixture.write_settings(
        &fixture
            .standard_settings()
            .replace("--backend\", \"codex", "--backend\", \"agy"),
    );
    fixture.refused(
        fixture.command("agy", &[OsString::from("-nstep")]),
        "driver_argv backend selector must be codex or claude, not agy",
    );

    let fixture = Fixture::new();
    fixture.write_settings(
        &fixture
            .standard_settings()
            .replace("--backend\", \"codex", "--backend\", \"other"),
    );
    fixture.refused(
        fixture.command("agy", &[OsString::from("-nstep")]),
        "driver_argv backend selector must be codex or claude, not other",
    );
}

/// # Panics
/// Panics if loop settings admit the host-only Agy backend.
/// ´claim:loophome:agy-host-settings-do-not-expand-loop-worker-vendors´
/// ´test:integration:agy-host-settings-do-not-expand-loop-worker-vendors´
#[test]
fn agy_host_settings_do_not_expand_loop_worker_vendors() {
    for key in ["backend_argv", "vendor_hosts"] {
        let source = format!("{key}.agy = [\"/synthetic/agy\"]\n");
        let error = loop_home::workers_settings::validate_workers_settings(
            &source,
            std::path::Path::new("/synthetic/workers.toml"),
        )
        .expect_err("Agy belongs in owner host settings");
        assert!(error.message().contains("unknown vendor agy"));
    }
}

struct Fixture {
    home: PathBuf,
    registry: PathBuf,
    settings: PathBuf,
    host: PathBuf,
    driver: PathBuf,
    codex: PathBuf,
    claude: PathBuf,
    agy: PathBuf,
    runs: PathBuf,
    marker: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let home = std::env::temp_dir().join(format!(
            "driver-host-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&home).expect("fixture root");
        fs::set_permissions(&home, Permissions::from_mode(0o700)).expect("private root");
        let config = home.join(".config/loops");
        let loop_config = config.join("alpha");
        fs::create_dir_all(&loop_config).expect("loop configuration");
        for directory in [home.join(".config"), config.clone(), loop_config.clone()] {
            fs::set_permissions(directory, Permissions::from_mode(0o700))
                .expect("private configuration");
        }
        for backend in ["codex", "claude", "agy"] {
            let path = loop_config.join(backend);
            fs::create_dir(&path).expect("vendor home");
            fs::set_permissions(path, Permissions::from_mode(0o700)).expect("vendor home mode");
        }
        let runs = home.join("runs");
        fs::create_dir(&runs).expect("runs root");
        let registry = home.join("registry.toml");
        fs::write(
            &registry,
            format!(
                "namespace = \"org.superloop-tools.loophome.registry\"\nversion = [1, 0, 0]\nloops = [{{ name = \"alpha\", uid = 41001, launch = \"src\", runs_root = \"{}\" }}]\n",
                runs.display()
            ),
        )
        .expect("registry");
        let driver = home.join("durable-driver");
        let codex = home.join("host-codex");
        let claude = home.join("host-claude");
        let agy = home.join("host-agy");
        superloop_test_support::publish_new(
            &driver,
            b"#!/bin/sh\nprintf 'called\\n' > \"$INVOCATION_MARKER\"\nprintf '%s\\n' \"$@\" > \"$ARGV_LOG\"\nprintf '%s\\n' \"$LANE_SETTINGS_EVIDENCE\" > \"$EVIDENCE_LOG\"\nprintf '%s\\n' \"${CODEX_HOME:-}\" \"${CLAUDE_CONFIG_DIR:-}\" \"$LANE_RUNS_ROOT\" \"$TMPDIR\" \"${AGY_HOME:-}\" > \"$ENV_LOG\"\nif [ -n \"${STDIN_LOG:-}\" ]; then cat > \"$STDIN_LOG\"; fi\nexec \"$BACKEND_PROGRAM\"\n",
            0o700,
        )
        .expect("publish driver stand-in");
        let child = b"#!/bin/sh\nprintf '%s\\n' \"${HOST_NICENESS_CHAIN:-}\" > \"$CHAIN_LOG\"\nprintf 'host stdout\\n'\nprintf 'host stderr\\n' >&2\nexit 37\n";
        superloop_test_support::publish_new(&codex, child, 0o700).expect("publish codex stand-in");
        superloop_test_support::publish_new(&claude, child, 0o700)
            .expect("publish claude stand-in");
        superloop_test_support::publish_new(&agy, child, 0o700).expect("publish agy stand-in");
        let settings = loop_config.join("workers.toml");
        let host = config.join("host-workers.toml");
        let fixture = Self {
            marker: home.join("invoked"),
            home,
            registry,
            settings,
            host,
            driver,
            codex,
            claude,
            agy,
            runs,
        };
        fixture.write_settings(&fixture.standard_settings());
        fixture.write_host(&fixture.standard_host());
        fixture
    }

    fn standard_settings(&self) -> String {
        format!(
            "driver_argv = [\"{}\", \"driver\", \"start\", \"--backend\", \"codex\", \"--ignore-pool\"]\nbackend_argv = {{ codex = [\"/image/codex\"], claude = [\"/image/claude\"] }}\nruns_root = \"{}\"\n",
            self.driver.display(),
            self.runs.display()
        )
    }

    fn standard_host(&self) -> String {
        format!(
            "backend_argv.codex = [\"{}\", \"host-fixed\"]\nbackend_argv.claude = [\"{}\", \"host-fixed\"]\nbackend_argv.agy = [\"{}\", \"host-fixed\"]\n",
            self.codex.display(),
            self.claude.display(),
            self.agy.display()
        )
    }

    fn write_settings(&self, source: &str) {
        fs::write(&self.settings, source).expect("loop settings");
        fs::set_permissions(&self.settings, Permissions::from_mode(0o600))
            .expect("loop settings mode");
    }

    fn write_host(&self, source: &str) {
        fs::write(&self.host, source).expect("host settings");
        fs::set_permissions(&self.host, Permissions::from_mode(0o600)).expect("host settings mode");
    }

    fn write_loop_host(&self, loop_name: &str, source: &str) {
        let path = self
            .home
            .join(format!(".config/loops/{loop_name}/host-workers.toml"));
        fs::write(&path, source).expect("loop host settings");
        fs::set_permissions(&path, Permissions::from_mode(0o600)).expect("loop host settings mode");
    }

    fn command(&self, backend: &str, arguments: &[OsString]) -> Command {
        self.command_with_prefix(
            backend,
            &[OsString::from("--backend"), OsString::from(backend)],
            arguments,
        )
    }

    fn command_with_prefix(
        &self,
        backend: &str,
        prefix: &[OsString],
        arguments: &[OsString],
    ) -> Command {
        self.command_for_loop("alpha", backend, prefix, arguments)
    }

    fn command_for_loop(
        &self,
        loop_name: &str,
        backend: &str,
        prefix: &[OsString],
        arguments: &[OsString],
    ) -> Command {
        let program = std::env::var_os("SUPERLOOP_TEST_BINARY")
            .expect("build the workspace binary and bind SUPERLOOP_TEST_BINARY");
        let mut command = Command::new(program);
        command
            .arg("driver-host")
            .arg(loop_name)
            .args(prefix)
            .arg("--")
            .args(arguments)
            .env("HOME", &self.home)
            .env("ENTER_LOOP_REGISTRY", &self.registry)
            .env("TMPDIR", &self.home)
            .env("LANE_RUNS_ROOT", &self.runs)
            .env("LANE_DRIVER_ARGV", "inherited")
            .env("LANE_BACKEND_ARGV", "inherited")
            .env("LANE_SETTINGS_EVIDENCE", "inherited")
            .env("CODEX_HOME", "/inherited/codex")
            .env("CLAUDE_CONFIG_DIR", "/inherited/claude")
            .env("AGY_HOME", "/inherited/agy")
            .env("INVOCATION_MARKER", &self.marker)
            .env("ARGV_LOG", self.home.join("argv"))
            .env("EVIDENCE_LOG", self.home.join("evidence"))
            .env("ENV_LOG", self.home.join("environment"))
            .env("STDIN_LOG", self.home.join("stdin"))
            .env("CHAIN_LOG", self.home.join("chain"))
            .env(
                "BACKEND_PROGRAM",
                match backend {
                    "codex" => &self.codex,
                    "claude" => &self.claude,
                    _ => &self.agy,
                },
            );
        command
    }

    fn run(&self, backend: &str, arguments: &[OsString]) -> Output {
        let _removed = fs::remove_file(&self.marker);
        let mut child = self
            .command(backend, arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("public entry start");
        child
            .stdin
            .take()
            .expect("prompt pipe")
            .write_all(b"fixture brief\n")
            .expect("prompt bytes");
        child.wait_with_output().expect("public entry result")
    }

    fn refused(&self, mut command: Command, reason: &str) {
        let _removed = fs::remove_file(&self.marker);
        let output = command.output().expect("public refusal");
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(reason),
            "{output:?}"
        );
        assert!(!self.marker.exists(), "driver started despite refusal");
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _removed = fs::remove_dir_all(&self.home);
    }
}

/// # Panics
/// Panics if the public entry changes a driver word, source, home, root,
/// stream, status or identity in a fixture that owns every input.
/// ´claim:loophome:driver-host-public-matrix-retains-source-and-words´
/// ´test:integration:driver-host-public-matrix-retains-source-and-words´
#[test]
fn driver_host_public_matrix_retains_source_and_words() {
    // A legacy Claude vector must take the same host route without an entry round.
    for backend in ["codex", "agy", "claude"] {
        for resume in [false, true] {
            let fixture = Fixture::new();
            let mut arguments = vec![OsString::from("-n"), OsString::from("step")];
            if resume {
                arguments.extend([
                    OsString::from("-r"),
                    OsString::from("thread"),
                    OsString::from("-d"),
                    fixture.runs.join("R").into_os_string(),
                ]);
            }
            arguments.extend([OsString::from("-t60"), OsString::from("-")]);
            let output = fixture.run(backend, &arguments);
            assert_eq!(output.status.code(), Some(37), "{output:?}");
            assert_eq!(output.stdout, b"host stdout\n");
            assert!(output.stderr.ends_with(b"host stderr\n"));
            assert_eq!(
                fs::read(fixture.home.join("stdin")).expect("stdin"),
                b"fixture brief\n"
            );
            assert_eq!(
                fs::metadata(&fixture.marker).expect("marker").uid(),
                nix::unistd::geteuid().as_raw()
            );
            let argv = fs::read_to_string(fixture.home.join("argv")).expect("argv");
            let continuation = if resume {
                format!("-r\nthread\n-d\n{}\n", fixture.runs.join("R").display())
            } else {
                String::new()
            };
            assert_eq!(
                argv,
                format!(
                    "driver\nstart\n--backend\n{backend}\n--ignore-pool\n-n\nstep\n{continuation}-t60\n-\n"
                )
            );
            let evidence: Value =
                serde_json::from_slice(&fs::read(fixture.home.join("evidence")).expect("evidence"))
                    .expect("evidence JSON");
            assert_eq!(
                evidence["path"],
                fixture.settings.to_string_lossy().as_ref()
            );
            assert_eq!(
                evidence["host_settings_path"],
                fixture.host.to_string_lossy().as_ref()
            );
            assert_eq!(
                evidence["backend_argv"][backend][0],
                fixture
                    .home
                    .join(format!("host-{backend}"))
                    .to_string_lossy()
                    .as_ref()
            );
            let environment =
                fs::read_to_string(fixture.home.join("environment")).expect("environment");
            let lines = environment.lines().collect::<Vec<_>>();
            assert_eq!(lines[2], fixture.runs.to_string_lossy());
            assert_eq!(lines[3], fixture.home.to_string_lossy());
            assert_eq!(!lines[4].is_empty(), backend == "agy");
            if backend == "agy" {
                assert_eq!(lines[0], "");
                assert_eq!(lines[1], "");
                assert_eq!(
                    lines[4],
                    fixture
                        .home
                        .join(".config/loops/alpha/agy")
                        .to_string_lossy()
                );
            } else {
                assert_eq!(
                    lines[usize::from(backend == "claude")],
                    fixture
                        .home
                        .join(format!(".config/loops/alpha/{backend}"))
                        .to_string_lossy()
                );
                assert_eq!(lines[usize::from(backend == "codex")], "");
            }
            let marker = fs::read_to_string(fixture.home.join("chain")).expect("child marker");
            assert!(marker.starts_with("1:alpha:"), "{marker:?}");
        }
    }
}

/// # Panics
/// Panics if one loop's private vector enters another loop or a legacy launch
/// enters the loop, or if a private vector fails to request private state.
/// ´claim:loophome:claude-private-vector-is-per-loop´
/// ´test:integration:claude-private-vector-is-per-loop-and-legacy-skips-entry´
#[test]
fn claude_private_vector_is_per_loop_and_legacy_skips_entry() {
    let fixture = Fixture::new();
    let beta_runs = fixture.home.join("beta-runs");
    fs::create_dir(&beta_runs).expect("beta runs");
    let beta_config = fixture.home.join(".config/loops/beta");
    fs::create_dir(&beta_config).expect("beta configuration");
    fs::set_permissions(&beta_config, Permissions::from_mode(0o700)).expect("beta mode");
    let beta_claude = beta_config.join("claude");
    fs::create_dir(&beta_claude).expect("beta Claude home");
    fs::set_permissions(&beta_claude, Permissions::from_mode(0o700)).expect("beta Claude mode");
    fs::write(
        beta_config.join("workers.toml"),
        fixture.standard_settings().replace(
            &fixture.runs.to_string_lossy().to_string(),
            &beta_runs.to_string_lossy(),
        ),
    )
    .expect("beta workers");
    fs::set_permissions(
        beta_config.join("workers.toml"),
        Permissions::from_mode(0o600),
    )
    .expect("beta workers mode");
    fs::write(
        &fixture.registry,
        format!(
            "namespace = \"org.superloop-tools.loophome.registry\"\nversion = [1, 0, 0]\nloops = [{{ name = \"alpha\", uid = 41001, launch = \"src\", runs_root = \"{}\" }}, {{ name = \"beta\", uid = 41002, launch = \"src\", runs_root = \"{}\" }}]\n",
            fixture.runs.display(), beta_runs.display()
        ),
    ).expect("two-loop registry");
    let private = fixture.home.join(".var/loops/alpha/private");
    let client = private.join(".local/lib/claude-pinned/2.1.355/claude");
    let socat = private.join(".local/lib/sandbox-pinned/socat-1.8.1.1");
    let alpha_host = fixture.standard_host().replace(
        &format!("backend_argv.claude = [\"{}\", \"host-fixed\"]", fixture.claude.display()),
        &format!(
            "backend_argv.claude = [\"/usr/bin/env\", \"PATH={}:/usr/bin:/bin\", \"CLAUDE_PIN_SHA256=74c5538dddbdbacc701f55ada9b49f5b28790929678fcefe7e2e0c0331e48eb2\", \"SOCAT_PIN_SHA256=e29926706abe1df3580a466eeb3712fdab2c5d77419051ca3166ec724d0c8764\", \"{}\"]",
            socat.display(), client.display()
        ),
    );
    fixture.write_loop_host("alpha", &alpha_host);
    let alpha = fixture.command("claude", &[OsString::from("-nstep")]);
    fixture.refused(alpha, "claude-custody-state");
    let alpha_codex = fixture
        .command("codex", &[OsString::from("-nstep")])
        .output()
        .expect("alpha Codex");
    assert_eq!(alpha_codex.status.code(), Some(37), "{alpha_codex:?}");
    let mut beta = fixture.command_for_loop(
        "beta",
        "claude",
        &[OsString::from("--backend"), OsString::from("claude")],
        &[OsString::from("-nstep")],
    );
    beta.env("LANE_RUNS_ROOT", &beta_runs);
    let output = beta.output().expect("beta legacy launch");
    assert_eq!(output.status.code(), Some(37), "{output:?}");
    let evidence: Value =
        serde_json::from_slice(&fs::read(fixture.home.join("evidence")).expect("evidence"))
            .expect("JSON evidence");
    assert_eq!(
        evidence["host_settings_path"],
        fixture.host.to_string_lossy().as_ref()
    );
}

/// # Panics
/// Panics if an operating-system argument after the separator is changed or rejected.
/// ´claim:loophome:driver-host-preserves-nontext-tail-word´
/// ´test:integration:driver-host-preserves-nontext-tail-word´
#[test]
fn driver_host_preserves_nontext_tail_word() {
    let fixture = Fixture::new();
    let word = OsString::from_vec(vec![b'x', 0xff, b'y']);
    let output = fixture.run("codex", &[word]);
    assert_eq!(output.status.code(), Some(37), "{output:?}");
    assert!(
        fs::read(fixture.home.join("argv"))
            .expect("argv")
            .windows(3)
            .any(|bytes| bytes == b"x\xffy")
    );
}

/// # Panics
/// Panics if explicit host selection merges a missing backend from the default
/// file or attributes the selected vector to the wrong source.
/// ´claim:loophome:driver-host-explicit-file-is-complete´
/// ´test:integration:driver-host-explicit-file-is-complete´
#[test]
fn driver_host_explicit_file_is_complete() {
    let fixture = Fixture::new();
    let selected = fixture.home.join("selected-host.toml");
    fs::write(
        &selected,
        format!(
            "backend_argv.codex = [\"{}\", \"selected\"]\n",
            fixture.codex.display()
        ),
    )
    .expect("selected file");
    fs::set_permissions(&selected, Permissions::from_mode(0o600)).expect("selected mode");
    let mut explicit =
        Command::new(std::env::var_os("SUPERLOOP_TEST_BINARY").expect("entry binary"));
    explicit
        .args([
            "driver-host",
            "alpha",
            "--backend",
            "codex",
            "--host-settings",
        ])
        .arg(&selected)
        .args(["--", "-nstep"])
        .env("HOME", &fixture.home)
        .env("ENTER_LOOP_REGISTRY", &fixture.registry)
        .env("TMPDIR", &fixture.home)
        .env("LANE_RUNS_ROOT", &fixture.runs)
        .env("INVOCATION_MARKER", &fixture.marker)
        .env("ARGV_LOG", fixture.home.join("argv"))
        .env("EVIDENCE_LOG", fixture.home.join("evidence"))
        .env("ENV_LOG", fixture.home.join("environment"))
        .env("CHAIN_LOG", fixture.home.join("chain"))
        .env("BACKEND_PROGRAM", &fixture.codex);
    let output = explicit.output().expect("explicit host entry");
    assert_eq!(output.status.code(), Some(37), "{output:?}");
    let evidence: Value =
        serde_json::from_slice(&fs::read(fixture.home.join("evidence")).expect("evidence"))
            .expect("evidence JSON");
    assert_eq!(
        evidence["host_settings_path"],
        selected.to_string_lossy().as_ref()
    );
    assert_eq!(evidence["backend_argv"]["codex"][1], "selected");
    fixture.refused(
        {
            let mut command =
                Command::new(std::env::var_os("SUPERLOOP_TEST_BINARY").expect("entry binary"));
            command
                .args([
                    "driver-host",
                    "alpha",
                    "--backend",
                    "claude",
                    "--host-settings",
                ])
                .arg(&selected)
                .args(["--", "-nstep"])
                .env("HOME", &fixture.home)
                .env("ENTER_LOOP_REGISTRY", &fixture.registry)
                .env("TMPDIR", &fixture.home);
            command
        },
        "backend_argv.claude is absent",
    );

    fs::set_permissions(&fixture.codex, Permissions::from_mode(0o600))
        .expect("remove selected backend executable bit");
    let prefix = [
        OsString::from("--backend"),
        OsString::from("codex"),
        OsString::from("--host-settings"),
        selected.clone().into_os_string(),
    ];
    fixture.refused(
        fixture.command_with_prefix("codex", &prefix, &[OsString::from("-nstep")]),
        &format!(
            "backend_argv.codex from owner host settings {}",
            selected.display()
        ),
    );
}

/// # Panics
/// Panics if a refused owner file or registry input starts the configured driver.
/// ´claim:loophome:driver-host-refusals-start-no-child´
/// ´test:integration:driver-host-refusals-start-no-child´
#[test]
fn driver_host_refusals_start_no_child() {
    let fixture = Fixture::new();
    fixture.write_host("backend_argv = [\n");
    fixture.refused(
        fixture.command("codex", &[OsString::from("-nstep")]),
        "malformed TOML",
    );

    let fixture = Fixture::new();
    fs::set_permissions(&fixture.host, Permissions::from_mode(0o644)).expect("unsafe host mode");
    fixture.refused(
        fixture.command("codex", &[OsString::from("-nstep")]),
        "owner host settings",
    );

    let fixture = Fixture::new();
    fs::remove_file(&fixture.host).expect("missing owner file");
    fixture.refused(
        fixture.command("codex", &[OsString::from("-nstep")]),
        "ask operations to supply",
    );

    let fixture = Fixture::new();
    fixture.write_host(&format!(
        "backend_argv.claude = [\"{}\"]\n",
        fixture.claude.display()
    ));
    fixture.refused(
        fixture.command("codex", &[OsString::from("-nstep")]),
        "backend_argv.codex is absent",
    );

    let fixture = Fixture::new();
    let mut relative =
        Command::new(std::env::var_os("SUPERLOOP_TEST_BINARY").expect("entry binary"));
    relative
        .args([
            "driver-host",
            "alpha",
            "--backend",
            "codex",
            "--host-settings",
            "relative.toml",
            "--",
            "-nstep",
        ])
        .env("HOME", &fixture.home);
    fixture.refused(relative, "absolute owner file path");

    let fixture = Fixture::new();
    fixture.refused(
        fixture.command(
            "codex",
            &[
                OsString::from("-d"),
                fixture.home.join("other/R").into_os_string(),
            ],
        ),
        "outside loop settings runs_root",
    );

    let fixture = Fixture::new();
    fs::write(
        &fixture.registry,
        format!(
            "namespace = \"org.superloop-tools.loophome.registry\"\nversion = [1, 0, 0]\nloops = [{{ name = \"alpha\", uid = 41001, launch = \"src\", runs_root = \"{}\" }}, {{ name = \"beta\", uid = 41002, launch = \"src\", runs_root = \"{}\" }}]\n",
            fixture.runs.display(),
            fixture.runs.display()
        ),
    )
    .expect("ambiguous registry");
    fixture.refused(
        fixture.command("codex", &[OsString::from("-nstep")]),
        "multiple loops for runs_root",
    );
}

/// # Panics
/// Panics if a refused session context or executable starts the configured driver.
/// ´claim:loophome:driver-host-session-refusals-start-no-child´
/// ´test:integration:driver-host-session-refusals-start-no-child´
#[test]
fn driver_host_session_refusals_start_no_child() {
    let fixture = Fixture::new();
    fs::remove_dir(fixture.home.join(".config/loops/alpha/codex")).expect("remove vendor home");
    fixture.refused(
        fixture.command("codex", &[OsString::from("-nstep")]),
        "owner vendor home",
    );

    let fixture = Fixture::new();
    fs::set_permissions(&fixture.codex, Permissions::from_mode(0o600))
        .expect("remove executable bit");
    fixture.refused(
        fixture.command("codex", &[OsString::from("-nstep")]),
        &format!(
            "backend_argv.codex from owner host settings {}",
            fixture.host.display()
        ),
    );

    let fixture = Fixture::new();
    fs::set_permissions(&fixture.driver, Permissions::from_mode(0o600))
        .expect("remove driver executable bit");
    fixture.refused(
        fixture.command("codex", &[OsString::from("-nstep")]),
        &format!(
            "driver_argv from loop settings {}",
            fixture.settings.display()
        ),
    );

    let fixture = Fixture::new();
    fixture.refused(
        {
            let mut command = fixture.command("codex", &[OsString::from("-nstep")]);
            command.env("TMPDIR", &fixture.host);
            command
        },
        &format!(
            "session TMPDIR {} must be a directory",
            fixture.host.display()
        ),
    );

    let fixture = Fixture::new();
    fixture.refused(
        {
            let mut command = fixture.command("codex", &[OsString::from("-nstep")]);
            command.env("LANE_BOXED_RUNTIME", "1");
            command
        },
        "driver-host is the host form",
    );

    let fixture = Fixture::new();
    fixture.write_settings(
        &fixture
            .standard_settings()
            .replace("\"driver\", \"start\"", "\"wrong\", \"start\""),
    );
    fixture.refused(
        fixture.command("codex", &[OsString::from("-nstep")]),
        "consolidated driver start form",
    );

    let fixture = Fixture::new();
    fixture.refused(
        {
            let mut command = fixture.command("codex", &[OsString::from("-nstep")]);
            command.env("LANE_RUNS_ROOT", fixture.home.join("other-runs"));
            command
        },
        "session LANE_RUNS_ROOT differs",
    );
}

/// # Panics
/// Panics if a missing selected file is attributed to the owner rather than
/// the session argument, or if its refusal starts the configured driver.
/// ´claim:loophome:driver-host-explicit-missing-file-names-session-argument´
/// ´test:integration:driver-host-explicit-missing-file-names-session-argument´
#[test]
fn driver_host_explicit_missing_file_names_session_argument() {
    for path in ["missing.toml", "missing-parent/host-workers.toml"] {
        let fixture = Fixture::new();
        let selected = fixture.home.join(".config/loops").join(path);
        let prefix = [
            OsString::from("--backend"),
            OsString::from("codex"),
            OsString::from("--host-settings"),
            selected.clone().into_os_string(),
        ];
        fixture.refused(
            fixture.command_with_prefix("codex", &prefix, &[OsString::from("-nstep")]),
            &format!("session --host-settings {} is missing", selected.display()),
        );
    }
}

/// # Panics
/// Panics if a repeated session option gets a generic usage refusal or starts
/// the configured driver.
/// ´claim:loophome:driver-host-repeated-selection-names-word´
/// ´test:integration:driver-host-repeated-selection-names-word´
#[test]
fn driver_host_repeated_selection_names_word() {
    let fixture = Fixture::new();
    let prefix = ["--backend", "codex", "--backend", "claude"].map(OsString::from);
    fixture.refused(
        fixture.command_with_prefix("codex", &prefix, &[OsString::from("-nstep")]),
        "session --backend is repeated before --",
    );

    let fixture = Fixture::new();
    let prefix = [
        OsString::from("--backend"),
        OsString::from("codex"),
        OsString::from("--host-settings"),
        fixture.host.clone().into_os_string(),
        OsString::from("--host-settings"),
        fixture.host.clone().into_os_string(),
    ];
    fixture.refused(
        fixture.command_with_prefix("codex", &prefix, &[OsString::from("-nstep")]),
        "session --host-settings is repeated before --",
    );
}
