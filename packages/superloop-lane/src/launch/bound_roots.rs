//! Measure recorded sandbox roots against the current driver locks without writes.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, IsTerminal as _, Write as _};
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
use std::process::ExitCode;

#[cfg(test)]
use crate::driver::monitor_lock;
use serde_json::{Value, json};
#[cfg(test)]
use superloop_cli_common::bound_roots::record_roots;

struct Request {
    runs_root: PathBuf,
    paths: Vec<PathBuf>,
}

impl Request {
    fn parse(args: &[OsString]) -> Result<Self, &'static str> {
        let [flag, root, paths @ ..] = args else {
            return Err("bound-roots-usage");
        };
        if flag != "--runs-root" || paths.is_empty() {
            return Err("bound-roots-usage");
        }
        let paths = paths.iter().map(PathBuf::from).collect::<Vec<_>>();
        if paths.iter().any(|path| {
            !path.is_absolute()
                || path.to_str().is_none()
                || fs::canonicalize(path)
                    .map_or(true, |canonical| canonical.as_os_str() != path.as_os_str())
        }) {
            return Err("bound-roots-path");
        }
        Ok(Self {
            runs_root: PathBuf::from(root),
            paths,
        })
    }
}

fn scan(request: &Request) -> Result<(Value, u8), &'static str> {
    scan_with_reader(request, &superloop_cli_common::bound_roots::read_proc_stat)
}

fn scan_with_reader(
    request: &Request,
    reader: &impl Fn(u32) -> io::Result<Vec<u8>>,
) -> Result<(Value, u8), &'static str> {
    let root = File::open(&request.runs_root).map_err(|_| "bound-roots-read")?;
    let result =
        superloop_cli_common::bound_roots::scan_with_reader(&root, &request.paths, None, reader)?;
    Ok((result.report, result.status))
}

fn diagnostic(kind: &str, status: u8) -> ExitCode {
    let report = json!({"schema": 1, "command": "superloop-lane bound-roots", "class": if status == 2 { "usage" } else { "runtime" }, "kind": kind});
    let _written = writeln!(std::io::stderr().lock(), "{report}");
    ExitCode::from(status)
}

/// Publish one clearance result, or a classed diagnostic, without changing runs.
pub fn command(args: &[OsString]) -> ExitCode {
    superloop_machine_output::install_json_panic_hook("superloop-lane bound-roots");
    if std::io::stdout().is_terminal() {
        return diagnostic("bound-roots-terminal", 2);
    }
    let request = match Request::parse(args) {
        Ok(request) => request,
        Err(kind) => return diagnostic(kind, 2),
    };
    let (report, status) = match scan(&request) {
        Ok(result) => result,
        Err(kind) => return diagnostic(kind, 1),
    };
    let published = if status == 1 {
        writeln!(std::io::stderr().lock(), "{report}")
    } else {
        writeln!(std::io::stdout().lock(), "{report}")
    };
    if published.is_err() {
        return diagnostic("bound-roots-publication", 1);
    }
    ExitCode::from(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> tempfile::TempDir {
        tempfile::tempdir().expect("fixture")
    }

    fn run(root: &Path, name: &str, record: Option<Value>, pid: Option<u32>) {
        let directory = root.join(name);
        fs::create_dir(&directory).expect("run directory");
        if let Some(record) = record {
            fs::write(directory.join("bound-roots.json"), record.to_string()).expect("record");
        }
        if let Some(pid) = pid {
            fs::write(directory.join(".codex-lane.lock"), format!("{pid}\n")).expect("lock");
        }
    }

    fn dead_pid() -> u32 {
        let mut child = std::process::Command::new("/usr/bin/true")
            .spawn()
            .expect("child");
        let pid = child.id();
        assert!(child.wait().expect("reap").success());
        assert!(!monitor_lock::pid_live_from_proc(pid));
        pid
    }

    fn inspect(root: &Path) -> (Value, u8) {
        scan(&Request {
            runs_root: root.into(),
            paths: vec!["/clone".into(), "/clon".into()],
        })
        .expect("scan")
    }

    fn stat(state: &str) -> Vec<u8> {
        let mut fields = vec!["0"; 20];
        fields[0] = state;
        fields[19] = "42";
        format!("123 (fixture) {}", fields.join(" ")).into_bytes()
    }

    /// The clearance caller distinguishes live, dead and unreadable process evidence.
    ///
    /// # Panics
    /// Panics only if fixture setup or the scan's three verdicts differ.
    ///
    /// ´test:unit:bound-roots-proc-evidence-has-three-verdicts´
    #[test]
    fn bound_roots_proc_evidence_has_three_verdicts() {
        let root = fixture();
        run(
            root.path(),
            "recorded",
            Some(json!({"schema":1,"roots":["/clone"]})),
            Some(123),
        );
        let request = Request {
            runs_root: root.path().into(),
            paths: vec!["/clone".into()],
        };
        let (alive, status) = scan_with_reader(&request, &|_| Ok(stat("R"))).expect("alive");
        assert_eq!(status, 3);
        assert_eq!(alive["refusal"]["kind"], "bound-roots-live");
        let (dead, status) = scan_with_reader(&request, &|_| Ok(stat("Z"))).expect("dead");
        assert_eq!(status, 0);
        assert_eq!(dead["verdict"], "clear");
        for (unknown, status, cause) in [
            {
                let (report, status) = scan_with_reader(&request, &|_| {
                    Err(io::Error::from(io::ErrorKind::PermissionDenied))
                })
                .expect("unreadable");
                (report, status, "stat read")
            },
            {
                let (report, status) =
                    scan_with_reader(&request, &|_| Ok(b"malformed".to_vec())).expect("malformed");
                (report, status, "malformed stat")
            },
        ] {
            assert_eq!(status, 1);
            assert_eq!(unknown["kind"], "bound-roots-process");
            assert_eq!(unknown["failures"][0]["pid"], 123);
            assert!(
                unknown["failures"][0]["cause"]
                    .as_str()
                    .is_some_and(|text| text.contains(cause))
            );
        }
    }

    /// A live driver blocks an ancestor of its recorded root, without matching a string prefix.
    ///
    /// # Panics
    /// Panics only if fixture setup or the clearance assertions fail.
    ///
    /// ´test:unit:bound-roots-live-driver-blocks-ancestor´
    #[test]
    fn bound_roots_live_driver_blocks_ancestor() {
        let root = fixture();
        run(
            root.path(),
            "live",
            Some(json!({"schema":1,"roots":["/clone/.git"]})),
            Some(std::process::id()),
        );
        let (report, status) = inspect(root.path());
        assert_eq!(status, 3);
        assert_eq!(
            report["refusal"],
            json!({"kind":"bound-roots-live","runs":["live"]})
        );
        assert_eq!(
            report["paths"][0]["runs"],
            json!([{"run":"live","lock":".codex-lane.lock","driver_pid":std::process::id(),"child_pid":null,"live":true}])
        );
        assert_eq!(report["paths"][1]["runs"], json!([]));
        assert_eq!(report["unrecorded_live_runs"], json!([]));
    }

    /// Dead and absent driver locks retain matching evidence but permit clearance.
    ///
    /// # Panics
    /// Panics only if fixture setup, child reaping or the clearance assertions fail.
    ///
    /// ´test:unit:bound-roots-dead-and-absent-locks-clear´
    #[test]
    fn bound_roots_dead_and_absent_locks_clear() {
        let root = fixture();
        let pid = dead_pid();
        for (name, pid) in [("dead", Some(pid)), ("no-lock", None)] {
            run(
                root.path(),
                name,
                Some(json!({"schema":1,"roots":["/clone"]})),
                pid,
            );
        }
        run(root.path(), "empty", None, None);
        let (report, status) = inspect(root.path());
        assert_eq!(status, 0);
        assert_eq!(report["verdict"], "clear");
        assert_eq!(report["refusal"], Value::Null);
        assert_eq!(
            report["paths"][0]["runs"],
            json!([
                {"run":"dead","lock":".codex-lane.lock","driver_pid":pid,"child_pid":null,"live":false},
                {"run":"no-lock","lock":null,"driver_pid":null,"child_pid":null,"live":false}
            ])
        );
        assert_eq!(report["unrecorded_live_runs"], json!([]));
    }

    /// Unrecorded live drivers prevent clearance even when matching evidence also exists.
    ///
    /// # Panics
    /// Panics only if fixture setup or the refusal assertions fail.
    ///
    /// ´test:unit:bound-roots-unrecorded-live-driver-refuses´
    #[test]
    fn bound_roots_unrecorded_live_driver_refuses() {
        let root = fixture();
        run(root.path(), "unknown", None, Some(std::process::id()));
        run(
            root.path(),
            "known",
            Some(json!({"schema":1,"roots":["/clone"]})),
            Some(std::process::id()),
        );
        let (report, status) = inspect(root.path());
        assert_eq!(status, 3);
        assert_eq!(
            report["refusal"],
            json!({"kind":"bound-roots-unrecorded","runs":["unknown"]})
        );
        assert_eq!(
            report["unrecorded_live_runs"],
            json!([{"run":"unknown","lock":".codex-lane.lock","driver_pid":std::process::id(),"child_pid":null,"live":true}])
        );
        assert_eq!(report["paths"][0]["runs"][0]["run"], "known");
    }

    /// Invalid record syntax and every driver shape violation prevent clearance without losing evidence.
    ///
    /// # Panics
    /// Panics only if fixture setup or the validation assertions fail.
    ///
    /// ´test:unit:bound-roots-malformed-record-preserves-evidence´
    #[test]
    fn bound_roots_malformed_record_preserves_evidence() {
        for bytes in [
            "{",
            "[]",
            r#"{"schema":2,"roots":[]}"#,
            r#"{"schema":1}"#,
            r#"{"schema":1,"roots":[],"extra":0}"#,
            r#"{"schema":1,"roots":null}"#,
            r#"{"schema":1,"roots":[1]}"#,
            r#"{"schema":1,"roots":["relative"]}"#,
        ] {
            assert_eq!(
                record_roots(bytes.as_bytes()).expect_err("invalid record"),
                "bound-roots-shape"
            );
        }
        let root = fixture();
        run(
            root.path(),
            "malformed",
            Some(json!({"schema":1,"roots":["relative"]})),
            None,
        );
        run(
            root.path(),
            "known",
            Some(json!({"schema":1,"roots":["/clone"]})),
            Some(std::process::id()),
        );
        let (report, status) = inspect(root.path());
        assert_eq!(status, 1);
        assert_eq!(report["kind"], "bound-roots-shape");
        assert_eq!(
            report["failures"],
            json!([{"kind":"bound-roots-shape","run":"malformed"}])
        );
        assert_eq!(report["evidence"]["verdict"], "refused");
        assert_eq!(report["evidence"]["paths"][0]["runs"][0]["run"], "known");
    }

    /// A surviving sandbox child blocks clearance even after its driver dies.
    ///
    /// # Panics
    /// Panics only if fixture setup or liveness assertions fail.
    ///
    /// ´test:unit:bound-roots-live-child-under-dead-driver-refuses´
    #[test]
    fn bound_roots_live_child_under_dead_driver_refuses() {
        let root = fixture();
        let dead = dead_pid();
        let live = std::process::id();
        run(
            root.path(),
            "orphan",
            Some(json!({"schema":1,"roots":["/clone"]})),
            Some(dead),
        );
        fs::write(
            root.path().join("orphan/.codex-lane.lock"),
            format!("{dead}\n{live}\n"),
        )
        .expect("child lock");
        // A competing dead lock must not hide the live sandbox child.
        fs::write(
            root.path().join("orphan/.claude-lane.lock"),
            format!("{dead}\n"),
        )
        .expect("dead lock");
        let (report, status) = inspect(root.path());
        assert_eq!(status, 3);
        assert_eq!(
            report["refusal"],
            json!({"kind":"bound-roots-live","runs":["orphan"]})
        );
        assert_eq!(
            report["paths"][0]["runs"][0],
            json!({"run":"orphan","lock":".codex-lane.lock","driver_pid":dead,"child_pid":live,"live":true})
        );
    }

    /// Empty, malformed and unreadable locks refuse while valid matching evidence survives.
    ///
    /// # Panics
    /// Panics only if fixture setup or refusal assertions fail.
    ///
    /// ´test:unit:bound-roots-unmeasured-lock-refuses´
    #[test]
    fn bound_roots_unmeasured_lock_refuses() {
        for bytes in ["", "garbage\n"] {
            let root = fixture();
            run(
                root.path(),
                "uncertain",
                Some(json!({"schema":1,"roots":["/clone"]})),
                Some(std::process::id()),
            );
            fs::write(root.path().join("uncertain/.claude-lane.lock"), bytes)
                .expect("invalid lock");
            let (report, status) = inspect(root.path());
            assert_eq!(status, 1);
            assert_eq!(report["kind"], "bound-roots-lock");
            assert_eq!(
                report["failures"],
                json!([{"kind":"bound-roots-lock","run":"uncertain"}])
            );
            assert_eq!(report["evidence"]["paths"][0]["runs"][0]["live"], true);
        }
        let root = fixture();
        run(root.path(), "unreadable", None, None);
        std::os::unix::fs::symlink(
            root.path().join("missing"),
            root.path().join("unreadable/.codex-lane.lock"),
        )
        .expect("dangling lock");
        let (report, status) = inspect(root.path());
        assert_eq!(status, 1);
        assert_eq!(
            report["failures"],
            json!([{"kind":"bound-roots-lock","run":"unreadable"}])
        );
    }

    /// An unreadable run retains both named per-run failures and other evidence.
    ///
    /// # Panics
    /// Panics only if fixture setup or the refusal assertions fail.
    ///
    /// ´test:unit:bound-roots-unopenable-run-names-both-failures´
    #[test]
    fn bound_roots_unopenable_run_names_both_failures() {
        use std::os::unix::fs::PermissionsExt as _;

        let root = fixture();
        run(root.path(), "sealed", None, None);
        run(
            root.path(),
            "readable",
            Some(json!({"schema":1,"roots":["/clone"]})),
            None,
        );
        let sealed = root.path().join("sealed");
        fs::set_permissions(&sealed, fs::Permissions::from_mode(0o000)).expect("sealed run");
        let (report, status) = inspect(root.path());
        assert_eq!(status, 1);
        assert_eq!(report["kind"], "bound-roots-lock");
        assert_eq!(
            report["failures"],
            json!([
                {"kind":"bound-roots-lock","run":"sealed"},
                {"kind":"bound-roots-read","run":"sealed"}
            ])
        );
        assert_eq!(report["evidence"]["paths"][0]["runs"][0]["run"], "readable");
    }

    /// A FIFO lock and oversized records refuse promptly by run and evidence kind.
    ///
    /// # Panics
    /// Panics only if fixture setup or the refusal assertions fail.
    ///
    /// ´test:unit:bound-roots-nonregular-and-oversized-evidence-refuses´
    #[test]
    fn bound_roots_nonregular_and_oversized_evidence_refuses() {
        let root = fixture();
        run(root.path(), "fifo", None, None);
        nix::unistd::mkfifo(
            &root.path().join("fifo/.codex-lane.lock"),
            nix::sys::stat::Mode::S_IRUSR | nix::sys::stat::Mode::S_IWUSR,
        )
        .expect("FIFO lock");
        run(root.path(), "large-lock", None, None);
        fs::write(
            root.path().join("large-lock/.codex-lane.lock"),
            vec![b'0'; 4097],
        )
        .expect("oversized lock");
        run(root.path(), "large-record", None, None);
        fs::write(
            root.path().join("large-record/bound-roots.json"),
            vec![b'0'; 1_048_577],
        )
        .expect("oversized record");
        let (report, status) = inspect(root.path());
        assert_eq!(status, 1);
        assert_eq!(report["kind"], "bound-roots-lock");
        assert_eq!(
            report["failures"],
            json!([
                {"kind":"bound-roots-lock","run":"fifo"},
                {"kind":"bound-roots-lock","run":"large-lock"},
                {"kind":"bound-roots-read","run":"large-record"}
            ])
        );
    }

    /// Only an existing canonical spelling is admitted as a clearance path.
    ///
    /// # Panics
    /// Panics only if fixture setup or path validation assertions fail.
    ///
    /// ´test:unit:bound-roots-noncanonical-path-refuses´
    #[test]
    fn bound_roots_noncanonical_path_refuses() {
        let root = fixture();
        let canonical = fs::canonicalize(root.path()).expect("canonical fixture");
        let alias = root.path().join("alias");
        std::os::unix::fs::symlink(&canonical, &alias).expect("symlink");
        for path in [
            alias,
            canonical
                .join("..")
                .join(canonical.file_name().expect("name")),
            canonical.join("missing"),
        ] {
            let args = [
                OsString::from("--runs-root"),
                canonical.clone().into_os_string(),
                path.into_os_string(),
            ];
            assert_eq!(Request::parse(&args).err(), Some("bound-roots-path"));
        }
        let args = [
            OsString::from("--runs-root"),
            canonical.clone().into_os_string(),
            canonical.into_os_string(),
        ];
        assert!(Request::parse(&args).is_ok());
    }
}
