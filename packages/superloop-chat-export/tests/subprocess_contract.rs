use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BINARY: &str = env!("CARGO_BIN_EXE_superloop-chat-export");

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn run_into(chats: &Path, registry: &Path, projects: &Path, args: &[&str]) -> Output {
    Command::new(BINARY)
        .arg("--registry")
        .arg(registry)
        .arg("--projects")
        .arg(projects)
        .arg("--chats")
        .arg(chats)
        .args(args)
        .env_remove("HOME")
        .output()
        .expect("run superloop-chat-export")
}

fn run_in(registry: &Path, projects: &Path, args: &[&str]) -> Output {
    let chats = tempfile::tempdir().expect("temporary directory");
    run_into(chats.path(), registry, projects, args)
}

fn run(args: &[&str]) -> Output {
    let fixtures = fixtures();
    run_in(&fixtures.join("registry"), &fixtures.join("projects"), args)
}

fn stdout_lines(output: &Output) -> Vec<String> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_owned)
        .collect()
}

fn without_wall(line: &str) -> &str {
    line.split_once(" wall_ms=")
        .map_or(line, |(fields, _)| fields)
}

/// ´test:integration:version-names-the-program-and-its-version´
#[test]
fn version_names_the_program_and_its_version() {
    let output = Command::new(BINARY)
        .arg("--version")
        .output()
        .expect("run superloop-chat-export");
    assert!(output.status.success());
    assert_eq!(output.stdout, [] as [u8; 0]);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&output.stderr).expect("version record"),
        serde_json::json!({
            "schema": 1,
            "command": "superloop-chat-export",
            "kind": "version",
            "message": "version requested",
            "fields": {
                "type": "version",
                "version": format!("superloop-chat-export {}", env!("CARGO_PKG_VERSION")),
            },
        })
    );
}

/// ´test:integration:the-least-block-limit-renders-and-counts-what-it-cuts´
#[test]
fn the_least_block_limit_renders_and_counts_what_it_cuts() {
    let chats = tempfile::tempdir().expect("temporary directory");
    let fixtures = fixtures();
    let output = run_into(
        chats.path(),
        &fixtures.join("registry"),
        &fixtures.join("projects"),
        &["--loop", "gamma", "--max-block-bytes", "64"],
    );
    assert!(output.status.success(), "{output:?}");
    let cut = std::fs::read_dir(chats.path().join("gamma"))
        .expect("the loop's folder")
        .flatten()
        .filter_map(|entry| std::fs::read_to_string(entry.path()).ok())
        .any(|page| page.contains(" bytes omitted]</span>"));
    assert!(cut);
}

/// ´test:integration:a-registered-loop-prints-its-report-line´
#[test]
fn a_registered_loop_prints_its_report_line() {
    let output = run(&["--loop", "alpha"]);
    assert!(output.status.success(), "{output:?}");
    let lines = stdout_lines(&output);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert_eq!(without_wall(&lines[0]), ALPHA);
    assert_eq!(without_wall(&lines[1]), "loops=1");
    assert!(lines.iter().all(|line| line.contains(" wall_ms=")));
}

const ALPHA: &str = "loop=alpha folders=1 files=4 records=28 copies_dropped=4 malformed=5 oversized=0 ignored=0 skipped=0 meta_skipped=0 conversations=5 segments=5 turns=8 prompts=6 pages=5 branches=0 agents=0 agents_nested=0 agents_unattached=0 held_back=1 missing_logical_parents=0 links=parent:23,logical:0,tail:0,previous:0,root:5,dangling:0 exchanges=3 groups=2 unanswered=0 pages_rendered=5 files_written=15 files_unchanged=0 files_removed=0 files_foreign=0";

const GAMMA_TREE: &str = "loop=gamma folders=1 files=5 records=31 copies_dropped=11 malformed=0 oversized=0 ignored=0 skipped=0 meta_skipped=0 conversations=2 segments=5 turns=10 prompts=7 pages=9 branches=1 agents=3 agents_nested=1 agents_unattached=1 held_back=0 missing_logical_parents=2 links=parent:26,logical:1,tail:1,previous:1,root:2,dangling:0 exchanges=4 groups=3 unanswered=1";

const GAMMA: &str = "loop=gamma folders=1 files=5 records=31 copies_dropped=11 malformed=0 oversized=0 ignored=0 skipped=0 meta_skipped=0 conversations=2 segments=5 turns=10 prompts=7 pages=9 branches=1 agents=3 agents_nested=1 agents_unattached=1 held_back=0 missing_logical_parents=2 links=parent:26,logical:1,tail:1,previous:1,root:2,dangling:0 exchanges=4 groups=3 unanswered=1 pages_rendered=9 files_written=16 files_unchanged=0 files_removed=0 files_foreign=0";

/// ´test:integration:a-second-run-writes-nothing-and-leaves-foreign-files´
#[test]
fn a_second_run_writes_nothing_and_leaves_foreign_files() {
    let chats = tempfile::tempdir().expect("temporary directory");
    let fixtures = fixtures();
    let (registry, projects) = (fixtures.join("registry"), fixtures.join("projects"));
    let again = || run_into(chats.path(), &registry, &projects, &["--loop", "gamma"]);
    let first = again();
    assert_eq!(without_wall(&stdout_lines(&first)[0]), GAMMA);
    let second = again();
    assert_eq!(
        without_wall(&stdout_lines(&second)[0]),
        format!(
            "{GAMMA_TREE} pages_rendered=0 files_written=0 files_unchanged=16 files_removed=0 files_foreign=0"
        )
    );
    std::fs::write(chats.path().join("gamma/SESSION-ID-OLD.html"), "old").expect("foreign page");
    std::fs::write(chats.path().join("kept.html"), "kept").expect("outside file");
    let third = again();
    assert!(third.status.success(), "{third:?}");
    assert_eq!(
        without_wall(&stdout_lines(&third)[0]),
        format!(
            "{GAMMA_TREE} pages_rendered=0 files_written=0 files_unchanged=16 files_removed=0 files_foreign=1"
        )
    );
    let told = String::from_utf8_lossy(&third.stderr);
    assert!(told.contains("loop gamma: left 1 files in "), "{told}");
    assert!(
        told.contains("that the program does not own: \"SESSION-ID-OLD.html\"\n"),
        "{told}"
    );
    assert!(chats.path().join("gamma/SESSION-ID-OLD.html").exists());
    assert!(chats.path().join("kept.html").exists());
    let loops = std::fs::read_to_string(chats.path().join("index.html")).expect("loops index");
    assert!(loops.contains(r#"<a href="gamma&#x2f;index.html">gamma</a>"#));
    assert!(!loops.contains("alpha&#x2f;index.html"));
    assert!(loops.contains(r#"<link rel="stylesheet" href="chat-export.css">"#));
    assert!(!loops.contains("<style"));
    let shared = std::fs::read(chats.path().join("chat-export.css")).expect("shared stylesheet");
    let own = std::fs::read(chats.path().join("gamma/chat-export.css")).expect("loop stylesheet");
    assert_eq!(shared, own);
}

/// ´test:integration:a-foreign-file-in-the-way-refuses-its-loop-and-the-run-goes-on´
#[test]
fn a_foreign_file_in_the_way_refuses_its_loop_and_the_run_goes_on() {
    let chats = tempfile::tempdir().expect("temporary directory");
    let fixtures = fixtures();
    std::fs::create_dir_all(chats.path().join("alpha")).expect("loop folder");
    std::fs::write(chats.path().join("alpha/index.html"), "mine").expect("foreign index");
    let output = run_into(
        chats.path(),
        &fixtures.join("registry"),
        &fixtures.join("projects"),
        &["--loop", "alpha", "--loop", "gamma"],
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let lines = stdout_lines(&output);
    let fields: Vec<_> = lines.iter().map(|line| without_wall(line)).collect();
    assert_eq!(
        fields,
        ["loop=alpha folders=1 status=refused", GAMMA, "loops=2"]
    );
    let told = String::from_utf8_lossy(&output.stderr);
    assert!(
        told.contains("superloop-chat-export: refused loop alpha: "),
        "{told}"
    );
    assert!(
        told.contains("alpha/index.html\" stands where the run writes"),
        "{told}"
    );
    assert!(
        told.contains("refused 1 loops, 0 files at the output root and 0 registered names"),
        "{told}"
    );
    assert_eq!(
        std::fs::read_to_string(chats.path().join("alpha/index.html")).expect("kept"),
        "mine"
    );
    assert!(!chats.path().join("alpha/p0001.html").exists());
}

/// ´test:integration:a-registered-name-outside-the-grammar-is-left-out´
#[test]
fn a_registered_name_outside_the_grammar_is_left_out() {
    let registry = tempfile::tempdir().expect("temporary directory");
    let fixtures = fixtures();
    std::fs::copy(
        fixtures.join("registry/alpha.env"),
        registry.path().join("alpha.env"),
    )
    .expect("alpha");
    for (file, name) in [
        ("scheme", "javascript:alert(1)"),
        ("parent", ".."),
        ("separator", "a/b"),
        ("query", "q?x"),
    ] {
        std::fs::write(
            registry.path().join(format!("{file}.env")),
            format!("LOOP_NAME={name}\nLOOP_CWD=/home/alpha/dev/gamma\n"),
        )
        .expect("registry entry");
    }
    let chats = tempfile::tempdir().expect("temporary directory");
    let output = run_into(
        chats.path(),
        registry.path(),
        &fixtures.join("projects"),
        &["--all"],
    );
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let lines = stdout_lines(&output);
    let fields: Vec<_> = lines.iter().map(|line| without_wall(line)).collect();
    assert_eq!(fields, [ALPHA, "loops=1"]);
    let told = String::from_utf8_lossy(&output.stderr);
    for name in ["\"javascript:alert(1)\"", "\"..\"", "\"a/b\"", "\"q?x\""] {
        assert!(
            told.contains(&format!("left out registered loop {name}")),
            "{told}"
        );
    }
    assert!(told.contains("and 4 registered names"), "{told}");
    let loops = std::fs::read_to_string(chats.path().join("index.html")).expect("loops index");
    let hrefs: Vec<&str> = loops
        .split("href=\"")
        .skip(1)
        .filter_map(|rest| rest.split_once('"').map(|(href, _)| href))
        .collect();
    assert_eq!(
        hrefs,
        [
            "chat-export.css",
            "alpha&#x2f;index.html",
            "alpha&#x2f;latest.html"
        ]
    );
    assert!(!loops.contains("javascript"));
    let entries: Vec<String> = std::fs::read_dir(chats.path())
        .expect("chats")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        entries
            .iter()
            .all(|entry| !entry.contains(':') && !entry.contains('?')),
        "{entries:?}"
    );
}

/// ´test:integration:the-plan-dump-refuses-an-input-path-and-an-existing-file´
#[test]
fn the_plan_dump_refuses_an_input_path_and_an_existing_file() {
    let root = tempfile::tempdir().expect("temporary directory");
    let fixtures = fixtures();
    let projects = root.path().join("projects");
    let gamma = projects.join("-home-alpha-dev-gamma");
    std::fs::create_dir_all(&gamma).expect("project");
    let session = gamma.join("SESSION-ID-A.jsonl");
    std::fs::copy(
        fixtures.join("projects/-home-alpha-dev-gamma/SESSION-ID-A.jsonl"),
        &session,
    )
    .expect("session");
    let before = std::fs::read(&session).expect("session bytes");
    let existing = root.path().join("existing.jsonl");
    std::fs::write(&existing, "keep").expect("existing file");
    let chats = root.path().join("chats");
    for target in [&session, &existing] {
        let output = run_into(
            &chats,
            &fixtures.join("registry"),
            &projects,
            &[
                "--loop",
                "gamma",
                "--dump-plan",
                target.to_str().expect("UTF-8 path"),
            ],
        );
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("refused plan dump"),
            "{output:?}"
        );
    }
    assert_eq!(std::fs::read(&session).expect("session bytes"), before);
    assert_eq!(std::fs::read_to_string(&existing).expect("kept"), "keep");
}

/// ´test:integration:the-plan-dump-lists-every-page-of-the-loop´
#[test]
fn the_plan_dump_lists_every_page_of_the_loop() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let dump = directory.path().join("plan.jsonl");
    let output = run(&[
        "--loop",
        "gamma",
        "--dump-plan",
        dump.to_str().expect("UTF-8 path"),
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(without_wall(&stdout_lines(&output)[0]), GAMMA);
    let text = std::fs::read_to_string(&dump).expect("plan dump");
    let pages: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("JSON line"))
        .collect();
    let kinds: Vec<_> = pages
        .iter()
        .map(|page| page["kind"].as_str().unwrap_or_default().to_owned())
        .collect();
    assert_eq!(
        kinds,
        [
            "main", "main", "main", "main", "branch", "main", "agent", "agent", "agent"
        ]
    );
    let help = Command::new(BINARY)
        .arg("--help")
        .output()
        .expect("run superloop-chat-export");
    assert!(!String::from_utf8_lossy(&help.stdout).contains("dump-plan"));
}

/// ´test:integration:every-loop-reports-and-a-loop-without-sessions-says-so´
#[test]
fn every_loop_reports_and_a_loop_without_sessions_says_so() {
    let output = run(&["--all"]);
    assert!(output.status.success(), "{output:?}");
    let lines = stdout_lines(&output);
    let fields: Vec<_> = lines.iter().map(|line| without_wall(line)).collect();
    assert_eq!(fields.len(), 5, "{fields:?}");
    assert_eq!(fields[0], ALPHA);
    assert_eq!(
        fields[1],
        "loop=beta folders=0 files=0 status=no-projects-directory"
    );
    assert_eq!(fields[2], GAMMA);
    assert!(
        fields[3]
            .starts_with("loop=hostile folders=1 files=1 records=13 copies_dropped=0 malformed=0 ")
    );
    assert_eq!(fields[4], "loops=4");
}

/// ´test:integration:an-unknown-or-invalid-selection-is-a-usage-error´
#[test]
fn an_unknown_or_invalid_selection_is_a_usage_error() {
    for (args, message) in [
        (&["--loop", "delta"][..], "unknown loop: delta"),
        (&[][..], "--loop"),
        (&["--all", "--loop", "alpha"][..], "cannot be used with"),
        (
            &["--all", "--max-block-bytes", "0"][..],
            "--max-block-bytes",
        ),
        (
            &["--all", "--max-block-bytes", "63"][..],
            "63 is below the least block limit, 64 bytes",
        ),
    ] {
        let output = run(args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(message),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// ´test:integration:an-unreadable-directory-fails-with-status-one´
#[test]
fn an_unreadable_directory_fails_with_status_one() {
    let missing = tempfile::tempdir().expect("temporary directory");
    let absent = missing.path().join("absent");
    let fixtures = fixtures();
    let (registry, projects) = (fixtures.join("registry"), fixtures.join("projects"));
    for (role, registry, projects) in [
        ("registry", absent.as_path(), projects.as_path()),
        ("projects", registry.as_path(), absent.as_path()),
    ] {
        let output = run_in(registry, projects, &["--all"]);
        assert_eq!(output.status.code(), Some(1), "{role}");
        assert_eq!(
            String::from_utf8_lossy(&output.stderr),
            format!(
                "superloop-chat-export: unreadable {role} directory: {}\n",
                absent.display()
            )
        );
    }
}

/// ´test:integration:the-home-defaults-need-home´
#[test]
fn the_home_defaults_need_home() {
    let output = Command::new(BINARY)
        .args(["--all"])
        .env_remove("HOME")
        .output()
        .expect("run superloop-chat-export");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("HOME is unset"));
}

/// A registry naming the loop `delta` and a projects folder holding its one
/// session of a prompt and a response.
fn delta(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let registry = root.join("registry");
    let projects = root.join("projects");
    let project = projects.join("-home-alpha-dev-delta");
    std::fs::create_dir_all(&registry).expect("registry");
    std::fs::create_dir_all(&project).expect("project");
    std::fs::write(
        registry.join("delta.env"),
        "LOOP_NAME=delta\nLOOP_CWD=/home/alpha/dev/delta\n",
    )
    .expect("registry entry");
    std::fs::write(
        project.join("SESSION-ID.jsonl"),
        concat!(
            r#"{"type":"user","uuid":"00000000-0000-4000-8000-000000000001","parentUuid":null,"message":{"content":"Hello."},"timestamp":"2026-01-01T00:00:00Z"}"#,
            "\n",
            r#"{"type":"assistant","uuid":"00000000-0000-4000-8000-000000000002","parentUuid":"00000000-0000-4000-8000-000000000001","message":{"id":"MESSAGE-ID-1","content":[{"type":"text","text":"Hello back."}]},"timestamp":"2026-01-01T00:00:01Z"}"#,
            "\n"
        ),
    )
    .expect("session");
    (registry, projects, project)
}

fn invented_record(number: u64, parent: Option<u64>, text: &str) -> String {
    let uuid = |number| format!("00000000-0000-4000-8000-{number:012x}");
    let record = serde_json::json!({
        "type": "user",
        "uuid": uuid(number),
        "parentUuid": parent.map(uuid),
        "message": {"content": text},
        "timestamp": format!("2026-01-01T00:00:{number:02}Z"),
    });
    format!("{record}\n")
}

fn invented_call(number: u64, parent: u64) -> String {
    let uuid = |number| format!("00000000-0000-4000-8000-{number:012x}");
    let record = serde_json::json!({
        "type": "assistant",
        "uuid": uuid(number),
        "parentUuid": uuid(parent),
        "message": {"id": "MESSAGE-X", "content": [{"type": "tool_use", "id": "CALL-X", "name": "Read", "input": {}}]},
        "timestamp": format!("2026-01-01T00:00:{number:02}Z"),
    });
    format!("{record}\n")
}

fn invented_result(number: u64, parent: u64) -> String {
    let uuid = |number| format!("00000000-0000-4000-8000-{number:012x}");
    let record = serde_json::json!({
        "type": "user",
        "uuid": uuid(number),
        "parentUuid": uuid(parent),
        "sourceToolAssistantUUID": uuid(parent),
        "message": {"content": [{"type": "tool_result", "tool_use_id": "CALL-X", "content": "Result X"}]},
        "timestamp": format!("2026-01-01T00:00:{number:02}Z"),
    });
    format!("{record}\n")
}

/// ´test:integration:a-worktree-resume-joins-session-and-agent-records-once´
#[test]
fn a_worktree_resume_joins_session_and_agent_records_once() {
    let root = tempfile::tempdir().expect("temporary directory");
    let (registry, projects, base) = delta(root.path());
    let worktree = projects.join("-home-alpha-dev-delta--claude-worktrees-topic");
    for folder in [&base, &worktree] {
        std::fs::create_dir_all(folder.join("SESSION-ID/subagents")).expect("agents folder");
    }
    std::fs::write(
        base.join("SESSION-ID.jsonl"),
        invented_record(1, None, "Opening"),
    )
    .expect("base session");
    std::fs::write(
        worktree.join("SESSION-ID.jsonl"),
        invented_record(2, Some(1), "Resumed"),
    )
    .expect("resumed session");
    std::fs::write(
        base.join("SESSION-ID/subagents/agent-a.jsonl"),
        invented_record(3, None, "Agent first"),
    )
    .expect("base agent");
    let base_meta = base.join("SESSION-ID/subagents/agent-a.meta.json");
    std::fs::write(&base_meta, r#"{"agentType":"Explore"}"#).expect("base meta");
    std::fs::write(
        worktree.join("SESSION-ID/subagents/agent-a.jsonl"),
        invented_record(4, Some(3), "Agent resumed"),
    )
    .expect("resumed agent");
    std::os::unix::fs::symlink(
        &base_meta,
        worktree.join("SESSION-ID/subagents/agent-a.meta.json"),
    )
    .expect("linked second meta");
    let chats = root.path().join("chats");
    let output = run_into(&chats, &registry, &projects, &["--loop", "delta"]);
    assert!(output.status.success(), "{output:?}");
    let report = &stdout_lines(&output)[0];
    assert!(
        report.contains(" folders=2 files=2 records=2 copies_dropped=0 "),
        "{report}"
    );
    assert!(report.contains(" meta_skipped=1 "), "{report}");
    let main = std::fs::read_to_string(chats.join("delta/p0001.html")).expect("main page");
    assert_eq!(
        main.matches("id=\"r-00000000-0000-4000-8000-000000000001\"")
            .count(),
        1
    );
    assert!(main.contains("Resumed"));
    let agent = std::fs::read_to_string(chats.join("delta/agents/a-01.html")).expect("agent page");
    assert_eq!(
        agent
            .matches("id=\"r-00000000-0000-4000-8000-000000000003\"")
            .count(),
        1
    );
    assert!(agent.contains("Agent resumed"));
    let manifest: serde_json::Value = serde_json::from_slice(
        &std::fs::read(chats.join("delta/chat-export-manifest.json")).expect("manifest"),
    )
    .expect("manifest JSON");
    let paths: Vec<&str> = manifest["sources"]
        .as_array()
        .expect("sources")
        .iter()
        .map(|source| source["path"].as_str().expect("source path"))
        .collect();
    assert_eq!(paths.len(), 4);
    assert!(
        paths
            .iter()
            .any(|path| path.starts_with("-home-alpha-dev-delta/"))
    );
    assert!(
        paths
            .iter()
            .any(|path| path.starts_with("-home-alpha-dev-delta--claude-worktrees-topic/"))
    );
}

/// ´test:integration:a-base-only-loop-keeps-its-pages-byte-for-byte´
#[test]
fn a_base_only_loop_keeps_its_pages_byte_for_byte() {
    let root = tempfile::tempdir().expect("temporary directory");
    let (registry, projects, _) = delta(root.path());
    let chats = root.path().join("chats");
    let run_delta = || run_into(&chats, &registry, &projects, &["--loop", "delta"]);
    assert!(run_delta().status.success());
    let paths = ["p0001.html", "index.html", "pages.html", "latest.html"];
    let original: Vec<_> = paths
        .iter()
        .map(|path| std::fs::read(chats.join("delta").join(path)).expect("original page"))
        .collect();
    std::fs::create_dir_all(projects.join("-home-alpha-dev-delta-other--claude-worktrees-topic"))
        .expect("other loop's worktree");
    let output = run_delta();
    assert!(output.status.success(), "{output:?}");
    assert!(stdout_lines(&output)[0].contains(" folders=1 "));
    for (path, old) in paths.iter().zip(original) {
        assert_eq!(
            std::fs::read(chats.join("delta").join(path)).expect("page"),
            old
        );
    }
}

// Page bytes written by 4afa15fb for the invented alpha fixture.
const OLD_ALPHA_PAGE: &str = concat!(
    "<!doctype html>\n",
    "<html lang=\"en\">\n",
    "<head>\n",
    "<meta charset=\"utf-8\">\n",
    "<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n",
    "<title>alpha · 2026-01-01 09:00 UTC – 09:02 UTC</title>\n",
    "<link rel=\"stylesheet\" href=\"chat-export.css\">\n",
    "<script src=\"chat-export.js\"></script>\n",
    "</head>\n",
    "<body>\n",
    "\n",
    "<header class=\"site\">\n",
    "<h1>alpha · 2026-01-01 09:00 UTC – 09:02 UTC</h1>\n",
    "<p class=\"span\">Conversation 1 · page 1</p>\n",
    "<nav class=\"pager\">\n",
    "<a href=\"..&#x2f;index.html\">All loops</a>\n",
    "<a href=\"index.html\">Loop index</a>\n",
    "<span class=\"disabled\">Previous</span>\n",
    "<span class=\"disabled\">Next</span>\n",
    "<a href=\"latest.html\">Latest</a>\n",
    "<button type=\"button\" class=\"mode\" hidden>Prompts only</button>\n",
    "<details class=\"pages\" open><summary>Pages · Current page 1</summary><iframe src=\"pages.html\" name=\"page-1\" title=\"Pages of this conversation, current page 1\" loading=\"lazy\"></iframe></details>\n",
    "</nav>\n",
    "</header>\n",
    "<details class=\"prompts\" open>\n",
    "<summary>4 prompts on this page</summary>\n",
    "<ol>\n",
    "<li><a href=\"#r-00000000-0000-4000-8000-000000000001\"><time>09:00:00 UTC</time> List the files.</a></li>\n",
    "<li><a href=\"#r-00000000-0000-4000-8000-000000000007\"><time>09:00:01 UTC</time> Also count them.</a></li>\n",
    "<li><a href=\"#r-00000000-0000-4000-8000-000000000012\"><time>09:01:00 UTC</time> &#x2f;compact</a></li>\n",
    "<li><a href=\"#r-00000000-0000-4000-8000-000000000014\"><time>09:02:00 UTC</time> Thanks.</a></li>\n",
    "</ol>\n",
    "</details>\n",
    "<main>\n",
    "\n",
    "<section class=\"turn\">\n",
    "<article class=\"record owner typed\" id=\"r-00000000-0000-4000-8000-000000000001\">\n",
    "<header><strong>Owner</strong> <time datetime=\"2026-01-01T09:00:00.500Z\">2026-01-01 09:00:00 UTC</time></header>\n",
    "<div class=\"text\">List the files.</div>\n",
    "</article>\n",
    "<details class=\"run\">\n",
    "<summary>2 calls · Bash, Read · 1 note · 09:00:01 UTC – 09:00:02 UTC</summary>\n",
    "<article class=\"record note\" id=\"r-00000000-0000-4000-8000-000000000002\">\n",
    "<header><strong>thinking</strong> <time datetime=\"2026-01-01T09:00:01.000Z\">2026-01-01 09:00:01 UTC</time></header>\n",
    "<div class=\"text\">Two reads at once.</div>\n",
    "</article>\n",
    "<div class=\"group\">\n",
    "<article class=\"record exchange\" id=\"r-00000000-0000-4000-8000-000000000003\">\n",
    "<div class=\"call\" id=\"call-00000000-0000-4000-8000-000000000003-0\">\n",
    "<header><strong>Bash</strong> <time datetime=\"2026-01-01T09:00:01.100Z\">2026-01-01 09:00:01 UTC</time></header>\n",
    "<div class=\"text input\">{\n",
    "  &quot;command&quot;: &quot;ls&quot;\n",
    "}</div>\n",
    "</div>\n",
    "<div class=\"result\" id=\"result-00000000-0000-4000-8000-000000000005-0\">\n",
    "<header id=\"r-00000000-0000-4000-8000-000000000005\"><strong>Result</strong> <time datetime=\"2026-01-01T09:00:02.000Z\">2026-01-01 09:00:02 UTC</time></header>\n",
    "<div class=\"text\">README.md\n",
    "src</div>\n",
    "</div>\n",
    "</article>\n",
    "<article class=\"record exchange\" id=\"r-00000000-0000-4000-8000-000000000004\">\n",
    "<div class=\"call\" id=\"call-00000000-0000-4000-8000-000000000004-0\">\n",
    "<header><strong>Read</strong> <time datetime=\"2026-01-01T09:00:01.200Z\">2026-01-01 09:00:01 UTC</time></header>\n",
    "<div class=\"text input\">{\n",
    "  &quot;file_path&quot;: &quot;~&#x2f;dev&#x2f;alpha&#x2f;README.md&quot;\n",
    "}</div>\n",
    "</div>\n",
    "<div class=\"result\" id=\"result-00000000-0000-4000-8000-000000000006-0\">\n",
    "<header id=\"r-00000000-0000-4000-8000-000000000006\"><strong>Result</strong> <time datetime=\"2026-01-01T09:00:02.100Z\">2026-01-01 09:00:02 UTC</time></header>\n",
    "<div class=\"text\"># alpha</div>\n",
    "</div>\n",
    "</article>\n",
    "</div>\n",
    "\n",
    "</details>\n",
    "</section>\n",
    "<section class=\"turn\">\n",
    "<article class=\"record owner queued\" id=\"r-00000000-0000-4000-8000-000000000007\">\n",
    "<header><strong>Owner, queued</strong> <time datetime=\"2026-01-01T09:00:01.500Z\">2026-01-01 09:00:01 UTC</time> <span class=\"marker\">Sent while the agent was working</span></header>\n",
    "<div class=\"text\">Also count them.</div>\n",
    "</article>\n",
    "<article class=\"record peer\" id=\"r-00000000-0000-4000-8000-000000000008\">\n",
    "<header><strong>From another session</strong> <time datetime=\"2026-01-01T09:00:02.200Z\">2026-01-01 09:00:02 UTC</time></header>\n",
    "<div class=\"text\">A note from another session.</div>\n",
    "</article>\n",
    "<details class=\"run notes\">\n",
    "<summary>1 note · task notification · 09:00:02 UTC</summary>\n",
    "<article class=\"record note\" id=\"r-00000000-0000-4000-8000-000000000009\">\n",
    "<header><strong>task notification</strong> <time datetime=\"2026-01-01T09:00:02.300Z\">2026-01-01 09:00:02 UTC</time></header>\n",
    "<div class=\"text\">&lt;status&gt;completed&lt;&#x2f;status&gt;</div>\n",
    "</article>\n",
    "\n",
    "</details>\n",
    "<details class=\"response\" open>\n",
    "<summary>Two entries: README.md and src.</summary>\n",
    "\n",
    "<article class=\"record response\" id=\"r-00000000-0000-4000-8000-000000000010\">\n",
    "<header><strong>Agent</strong> <time datetime=\"2026-01-01T09:00:03.000Z\">2026-01-01 09:00:03 UTC</time></header>\n",
    "\n",
    "<div class=\"markdown\"><p>Two entries: README.md and src.</p>\n",
    "</div>\n",
    "</article>\n",
    "\n",
    "</details>\n",
    "<details class=\"run notes\">\n",
    "<summary>1 note · system · stop_hook_summary · 09:00:03 UTC</summary>\n",
    "<article class=\"record note\" id=\"r-00000000-0000-4000-8000-000000000011\">\n",
    "<header><strong>system · stop_hook_summary</strong> <time datetime=\"2026-01-01T09:00:03.100Z\">2026-01-01 09:00:03 UTC</time></header>\n",
    "<div class=\"text\">{\n",
    "  &quot;hookCount&quot;: 1,\n",
    "  &quot;subtype&quot;: &quot;stop_hook_summary&quot;\n",
    "}</div>\n",
    "</article>\n",
    "\n",
    "</details>\n",
    "<article class=\"record owner command\" id=\"r-00000000-0000-4000-8000-000000000012\">\n",
    "<header><strong>Owner, command</strong> <time datetime=\"2026-01-01T09:01:00.000Z\">2026-01-01 09:01:00 UTC</time></header>\n",
    "<div class=\"text\">&#x2f;compact</div>\n",
    "</article>\n",
    "<details class=\"run notes\">\n",
    "<summary>1 note · harness message · 09:01:00 UTC</summary>\n",
    "<article class=\"record note\" id=\"r-00000000-0000-4000-8000-000000000013\">\n",
    "<header><strong>harness message</strong> <time datetime=\"2026-01-01T09:01:00.100Z\">2026-01-01 09:01:00 UTC</time></header>\n",
    "<div class=\"text\">Caveat: the messages below were generated by a local command.</div>\n",
    "</article>\n",
    "\n",
    "</details>\n",
    "</section>\n",
    "<section class=\"turn\">\n",
    "<article class=\"record owner typed\" id=\"r-00000000-0000-4000-8000-000000000014\">\n",
    "<header><strong>Owner</strong> <time datetime=\"2026-01-01T09:02:00.000Z\">2026-01-01 09:02:00 UTC</time></header>\n",
    "<div class=\"text\">Thanks.</div>\n",
    "</article>\n",
    "</section>\n",
    "\n",
    "</main>\n",
    "<footer class=\"site\">\n",
    "<nav class=\"pager\">\n",
    "<a href=\"..&#x2f;index.html\">All loops</a>\n",
    "<a href=\"index.html\">Loop index</a>\n",
    "<span class=\"disabled\">Previous</span>\n",
    "<span class=\"disabled\">Next</span>\n",
    "<a href=\"latest.html\">Latest</a>\n",
    "<button type=\"button\" class=\"mode\" hidden>Prompts only</button>\n",
    "<details class=\"pages\" open><summary>Pages · Current page 1</summary><iframe src=\"pages.html\" name=\"page-1\" title=\"Pages of this conversation, current page 1\" loading=\"lazy\"></iframe></details>\n",
    "</nav>\n",
    "</footer>\n",
    "\n",
    "</body>\n",
    "</html>",
);

/// ´test:integration:a-base-only-page-matches-the-earlier-exporter´
#[test]
fn a_base_only_page_matches_the_earlier_exporter() {
    let root = tempfile::tempdir().expect("temporary directory");
    let fixture = fixtures();
    let output = run_into(
        root.path(),
        &fixture.join("registry"),
        &fixture.join("projects"),
        &["--loop", "alpha"],
    );
    assert!(output.status.success(), "{output:?}");
    let page = std::fs::read(root.path().join("alpha/p0001.html")).expect("page");
    assert_eq!(page, OLD_ALPHA_PAGE.as_bytes());
}

/// ´test:integration:an-empty-folder-and-an-absent-folder-have-different-reports´
#[test]
fn an_empty_folder_and_an_absent_folder_have_different_reports() {
    let root = tempfile::tempdir().expect("temporary directory");
    let (registry, projects, base) = delta(root.path());
    let chats = root.path().join("chats");
    assert!(
        run_into(&chats, &registry, &projects, &["--loop", "delta"])
            .status
            .success()
    );
    std::fs::remove_file(base.join("SESSION-ID.jsonl")).expect("remove invented session");
    let empty = run_into(&chats, &registry, &projects, &["--loop", "delta"]);
    assert!(empty.status.success(), "{empty:?}");
    let empty_report = without_wall(&stdout_lines(&empty)[0]).to_owned();
    assert!(empty_report.starts_with("loop=delta folders=1 files=0 records=0 "));
    assert!(empty_report.ends_with(" status=no-transcripts"));
    let removed = empty_report
        .split_whitespace()
        .find_map(|field| field.strip_prefix("files_removed="))
        .expect("removed count")
        .parse::<usize>()
        .expect("numeric count");
    assert!(removed > 0);
    std::fs::remove_dir(base).expect("remove empty folder");
    let absent = run_in(&registry, &projects, &["--loop", "delta"]);
    assert!(absent.status.success(), "{absent:?}");
    assert_eq!(
        without_wall(&stdout_lines(&absent)[0]),
        "loop=delta folders=0 files=0 status=no-projects-directory"
    );
}

/// ´test:integration:a-worktree-alone-is-read-without-borrowing-a-prefix-neighbour´
#[test]
fn a_worktree_alone_is_read_without_borrowing_a_prefix_neighbour() {
    let root = tempfile::tempdir().expect("temporary directory");
    let (registry, projects, base) = delta(root.path());
    std::fs::remove_file(base.join("SESSION-ID.jsonl")).expect("remove invented session");
    std::fs::remove_dir(base).expect("remove base folder");
    std::fs::write(
        registry.join("delta-other.env"),
        "LOOP_NAME=delta-other\nLOOP_CWD=/home/alpha/dev/delta-other\n",
    )
    .expect("neighbour registry entry");
    let worktree = projects.join("-home-alpha-dev-delta--claude-worktrees-topic");
    std::fs::create_dir_all(&worktree).expect("worktree folder");
    std::fs::write(
        worktree.join("SESSION-ID.jsonl"),
        invented_record(1, None, "Only in worktree"),
    )
    .expect("invented session");
    let output = run_in(&registry, &projects, &["--all"]);
    assert!(output.status.success(), "{output:?}");
    let lines = stdout_lines(&output);
    assert!(
        lines[0].contains("loop=delta folders=1 files=1 "),
        "{lines:?}"
    );
    assert_eq!(
        without_wall(&lines[1]),
        "loop=delta-other folders=0 files=0 status=no-projects-directory"
    );
}

/// ´test:integration:a-linked-worktree-folder-is-named-without-being-read´
#[test]
fn a_linked_worktree_folder_is_named_without_being_read() {
    let root = tempfile::tempdir().expect("temporary directory");
    let (registry, projects, base) = delta(root.path());
    std::fs::remove_file(base.join("SESSION-ID.jsonl")).expect("remove invented session");
    std::fs::remove_dir(base).expect("remove base folder");
    let target = root.path().join("outside");
    std::fs::create_dir(&target).expect("outside folder");
    std::fs::write(
        target.join("SESSION-ID.jsonl"),
        invented_record(1, None, "Outside"),
    )
    .expect("outside session");
    std::os::unix::fs::symlink(
        &target,
        projects.join("-home-alpha-dev-delta--claude-worktrees-linked"),
    )
    .expect("linked worktree");
    let output = run_in(&registry, &projects, &["--loop", "delta"]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        without_wall(&stdout_lines(&output)[0]),
        "loop=delta folders=0 files=0 status=no-projects-directory"
    );
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(errors.contains("-home-alpha-dev-delta--claude-worktrees-linked"));
}

/// ´test:integration:a-longer-registered-loop-owns-its-project-folders´
#[test]
fn a_longer_registered_loop_owns_its_project_folders() {
    let root = tempfile::tempdir().expect("temporary directory");
    let (registry, projects, _) = delta(root.path());
    std::fs::write(
        registry.join("nested.env"),
        "LOOP_NAME=nested\nLOOP_CWD=/home/alpha/dev/delta/.claude/worktrees/topic\n",
    )
    .expect("nested registry entry");
    let nested = projects.join("-home-alpha-dev-delta--claude-worktrees-topic");
    let nested_worktree =
        projects.join("-home-alpha-dev-delta--claude-worktrees-topic--claude-worktrees-next");
    for folder in [&nested, &nested_worktree] {
        std::fs::create_dir_all(folder).expect("nested project folder");
        std::fs::write(
            folder.join("SESSION-ID.jsonl"),
            invented_record(9, None, "Nested loop only"),
        )
        .expect("nested session");
    }
    let chats = root.path().join("chats");
    let output = run_into(&chats, &registry, &projects, &["--loop", "delta"]);
    assert!(output.status.success(), "{output:?}");
    let report = &stdout_lines(&output)[0];
    assert!(report.contains(" folders=1 files=1 "), "{report}");
    let page = std::fs::read_to_string(chats.join("delta/p0001.html")).expect("delta page");
    assert!(!page.contains("Nested loop only"));
}

/// ´test:integration:two-branches-of-one-session-do-not-stop-later-loops´
#[test]
fn two_branches_of_one_session_do_not_stop_later_loops() {
    let root = tempfile::tempdir().expect("temporary directory");
    let (registry, projects, base) = delta(root.path());
    std::fs::write(
        base.join("SESSION-ID.jsonl"),
        invented_record(1, None, "Root"),
    )
    .expect("base session");
    std::fs::write(
        base.join("LONG.jsonl"),
        invented_record(5, Some(1), "Main continuation"),
    )
    .expect("longest continuation");
    for (name, number) in [("first", 3), ("second", 4)] {
        let folder = projects.join(format!("-home-alpha-dev-delta--claude-worktrees-{name}"));
        std::fs::create_dir(&folder).expect("worktree folder");
        std::fs::write(
            folder.join("SESSION-ID.jsonl"),
            invented_record(number, Some(1), "Branch continuation"),
        )
        .expect("branch session");
    }
    std::fs::write(
        registry.join("epsilon.env"),
        "LOOP_NAME=epsilon\nLOOP_CWD=/home/alpha/dev/epsilon\n",
    )
    .expect("later registry entry");
    let epsilon = projects.join("-home-alpha-dev-epsilon");
    std::fs::create_dir(&epsilon).expect("later project folder");
    std::fs::write(
        epsilon.join("SESSION-ID.jsonl"),
        invented_record(8, None, "Later loop"),
    )
    .expect("later session");
    let chats = root.path().join("chats");
    let output = run_into(&chats, &registry, &projects, &["--all"]);
    assert!(output.status.success(), "{output:?}");
    assert!(chats.join("delta/branches/SESSION-ID-01.html").is_file());
    assert!(chats.join("delta/branches/SESSION-ID-02.html").is_file());
    assert!(chats.join("epsilon/p0001.html").is_file());
}

/// ´test:integration:a-render-error-still-exports-later-loops´
#[test]
fn a_render_error_still_exports_later_loops() {
    use std::os::unix::fs::PermissionsExt as _;

    let root = tempfile::tempdir().expect("temporary directory");
    let (registry, projects, _) = delta(root.path());
    std::fs::write(
        registry.join("epsilon.env"),
        "LOOP_NAME=epsilon\nLOOP_CWD=/home/alpha/dev/epsilon\n",
    )
    .expect("later registry entry");
    let epsilon = projects.join("-home-alpha-dev-epsilon");
    std::fs::create_dir(&epsilon).expect("later project folder");
    std::fs::write(
        epsilon.join("SESSION-ID.jsonl"),
        invented_record(8, None, "Later loop"),
    )
    .expect("later session");
    let chats = root.path().join("chats");
    let blocked = chats.join("delta");
    std::fs::create_dir_all(&blocked).expect("blocked output folder");
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o500))
        .expect("block writing");
    let output = run_into(&chats, &registry, &projects, &["--all"]);
    std::fs::set_permissions(&blocked, std::fs::Permissions::from_mode(0o700))
        .expect("restore permissions");
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let lines = stdout_lines(&output);
    assert!(without_wall(&lines[0]).starts_with("loop=delta folders=1 status=failed"));
    assert!(lines[1].starts_with("loop=epsilon folders=1 files=1 "));
    assert!(chats.join("epsilon/p0001.html").is_file());
}

/// ´test:integration:a-result-after-a-worktree-call-is-paired´
#[test]
fn a_result_after_a_worktree_call_is_paired() {
    let root = tempfile::tempdir().expect("temporary directory");
    let (registry, projects, base) = delta(root.path());
    std::fs::write(
        base.join("SESSION-ID.jsonl"),
        invented_record(1, None, "Opening") + &invented_result(3, 2),
    )
    .expect("base session");
    let worktree = projects.join("-home-alpha-dev-delta--claude-worktrees-topic");
    std::fs::create_dir(&worktree).expect("worktree folder");
    std::fs::write(worktree.join("SESSION-ID.jsonl"), invented_call(2, 1)).expect("worktree call");
    let chats = root.path().join("chats");
    let output = run_into(&chats, &registry, &projects, &["--loop", "delta"]);
    assert!(output.status.success(), "{output:?}");
    let report = &stdout_lines(&output)[0];
    assert!(report.contains(" unanswered=0 "), "{report}");
    let page = std::fs::read_to_string(chats.join("delta/p0001.html")).expect("page");
    assert!(page.contains("Result X"));
    assert!(!page.contains("No result was recorded"));
}

/// ´test:integration:an-agent-id-in-another-session-stays-separate´
#[test]
fn an_agent_id_in_another_session_stays_separate() {
    let root = tempfile::tempdir().expect("temporary directory");
    let (registry, projects, base) = delta(root.path());
    std::fs::create_dir_all(base.join("SESSION-ID/subagents")).expect("base agent folder");
    std::fs::write(
        base.join("SESSION-ID/subagents/agent-a.jsonl"),
        invented_record(3, None, "Base agent"),
    )
    .expect("base agent");
    let worktree = projects.join("-home-alpha-dev-delta--claude-worktrees-topic");
    std::fs::create_dir_all(worktree.join("OTHER/subagents")).expect("other agent folder");
    std::fs::write(
        worktree.join("OTHER.jsonl"),
        invented_record(8, None, "Other session"),
    )
    .expect("other session");
    let repeated = worktree.join("OTHER/subagents/agent-a.jsonl");
    std::fs::write(&repeated, invented_record(4, None, "Other agent")).expect("other agent");
    let chats = root.path().join("chats");
    let output = run_into(&chats, &registry, &projects, &["--loop", "delta"]);
    assert!(output.status.success(), "{output:?}");
    let report = &stdout_lines(&output)[0];
    assert!(report.contains(" ignored=1 "), "{report}");
    assert!(report.contains(" agents=1 "), "{report}");
    assert!(String::from_utf8_lossy(&output.stderr).contains(&repeated.display().to_string()));
    let agent =
        std::fs::read_to_string(chats.join("delta/agents/a-01.html")).expect("base agent page");
    assert!(agent.contains("Base agent"));
    assert!(!agent.contains("Other agent"));
}

/// ´test:integration:a-long-worktree-remainder-is-still-read´
#[test]
fn a_long_worktree_remainder_is_still_read() {
    let root = tempfile::tempdir().expect("temporary directory");
    let (registry, projects, base) = delta(root.path());
    std::fs::remove_file(base.join("SESSION-ID.jsonl")).expect("remove base session");
    std::fs::remove_dir(base).expect("remove base folder");
    let worktree = projects.join(format!(
        "-home-alpha-dev-delta--claude-worktrees-_{}",
        "x".repeat(70)
    ));
    std::fs::create_dir(&worktree).expect("worktree folder");
    std::fs::write(
        worktree.join("SESSION-ID.jsonl"),
        invented_record(1, None, "Long remainder"),
    )
    .expect("worktree session");
    let output = run_in(&registry, &projects, &["--loop", "delta"]);
    assert!(output.status.success(), "{output:?}");
    assert!(stdout_lines(&output)[0].contains(" folders=1 files=1 "));
}

/// ´test:integration:links-and-pipes-in-a-project-are-named-counted-and-left-unread´
#[test]
fn links_and_pipes_in_a_project_are_named_counted_and_left_unread() {
    let root = tempfile::tempdir().expect("temporary directory");
    let (registry, projects, project) = delta(root.path());
    let gamma = fixtures().join("projects/-home-alpha-dev-gamma");
    std::os::unix::fs::symlink(
        gamma.join("SESSION-ID-A.jsonl"),
        project.join("LINKED.jsonl"),
    )
    .expect("linked transcript");
    nix::unistd::mkfifo(
        &project.join("PIPE.jsonl"),
        nix::sys::stat::Mode::S_IRUSR | nix::sys::stat::Mode::S_IWUSR,
    )
    .expect("pipe");
    std::fs::create_dir_all(project.join("SESSION-ID")).expect("session folder");
    std::os::unix::fs::symlink(
        gamma.join("SESSION-ID-A/subagents"),
        project.join("SESSION-ID/subagents"),
    )
    .expect("linked agents' folder");
    let output = run_into(
        &root.path().join("chats"),
        &registry,
        &projects,
        &["--loop", "delta"],
    );
    assert!(output.status.success(), "{output:?}");
    let line = &stdout_lines(&output)[0];
    for field in [" files=1 ", " skipped=3 ", " agents=0 "] {
        assert!(line.contains(field), "{line}");
    }
    let errors = String::from_utf8_lossy(&output.stderr);
    for name in ["LINKED.jsonl", "PIPE.jsonl", "SESSION-ID/subagents"] {
        assert!(errors.contains(name), "{errors}");
    }
}

/// ´test:integration:a-run-under-a-umask-of-0777-leaves-no-staging-folder´
#[test]
fn a_run_under_a_umask_of_0777_leaves_no_staging_folder() {
    use std::os::unix::fs::PermissionsExt as _;
    let root = tempfile::tempdir().expect("temporary directory");
    let (registry, projects, _) = delta(root.path());
    let chats = root.path().join("chats");
    std::fs::create_dir_all(chats.join("delta")).expect("output folders");
    let output = Command::new("sh")
        .arg("-c")
        .arg(r#"umask 0777 && exec "$0" "$@""#)
        .arg(BINARY)
        .arg("--registry")
        .arg(&registry)
        .arg("--projects")
        .arg(&projects)
        .arg("--chats")
        .arg(&chats)
        .args(["--loop", "delta"])
        .env_remove("HOME")
        .output()
        .expect("run superloop-chat-export under sh");
    assert!(output.status.success(), "{output:?}");
    let page = std::fs::metadata(chats.join("delta/p0001.html")).expect("page");
    assert_eq!(page.permissions().mode() & 0o777, 0, "the umask applied");
    for folder in [chats.clone(), chats.join("delta")] {
        let staged = std::fs::read_dir(&folder)
            .expect("folder")
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".chat-export-")
            })
            .count();
        assert_eq!(staged, 0, "{}", folder.display());
    }
}
