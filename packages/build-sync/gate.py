"""Run the whole or page checks from a clean workspace and keep the evidence outside it."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time
import tomllib
from datetime import datetime, timezone


def counters():
    values = {}
    for file in ("cpu.stat", "cpu.pressure", "memory.pressure", "io.pressure",
                 "memory.current", "memory.peak"):
        try:
            for line in (group / file).read_text().splitlines():
                fields = line.split()
                if file.endswith(".pressure"):
                    values[file + "." + fields[0] + ".us"] = int(fields[-1].split("=")[1])
                elif file == "cpu.stat":
                    values["cpu." + fields[0]] = int(fields[1])
                else:
                    values[file] = int(fields[0])
        except OSError:
            continue
    return values


def run(name, *command):
    log = record / (name + ".log")
    start = time.monotonic()
    cpu = os.times()
    before = counters()
    report = dict(name=name, command=command, start=datetime.now(timezone.utc).isoformat(),
                  scope=str(group), shared=True, before=before)
    if name not in ("cargo", "rustc"):
        print("START", name, log, flush=True)
    with log.open("wb") as stream:
        status = subprocess.run(command, stdout=stream, stderr=subprocess.STDOUT).returncode
    after = counters()
    end = os.times()
    report.update(exit=status, wall_s=time.monotonic() - start,
                  user_s=end.children_user - cpu.children_user,
                  system_s=end.children_system - cpu.children_system, after=after,
                  delta={k: after[k] - before[k] for k in before.keys() & after.keys()})
    print(json.dumps(report), file=summary, flush=True)
    if name in ("cargo", "rustc"):
        print(log.read_text().strip(), flush=True)
    else:
        print(f"END {name} exit={status} wall={report['wall_s']:.2f}s", flush=True)
    if status:
        print("\n".join(log.read_text(errors="replace").splitlines()[-5:])[-900:])
    return status


def failures(test):
    """Cargo reports targets in execution order on stderr, libtest names on stdout."""
    groups, names, targets = [], [], []
    for line in test["stdout"].splitlines():
        if match := re.fullmatch(r"test (\S+) \.\.\. FAILED", line):
            names.append(match[1])
        elif match := re.match(r"test result: FAILED\. \d+ passed; (\d+) failed;", line):
            if not names or len(names) != len(set(names)) or len(names) != int(match[1]):
                return set()
            groups.append(names)
            names = []
    for line in (test.get("stderr") or "").splitlines():
        if match := re.fullmatch(r"error: test failed, to rerun pass `(-p \S+ --(?:lib|(?:bin|test) \S+))`", line):
            targets.append(match[1])
        elif line.startswith("error:") and not re.fullmatch(rf"error: {len(targets)} targets? failed:", line):
            return set()
    if names or len(groups) != len(set(targets)) or len(groups) != len(targets):
        return set()
    return {f"{target} {name}" for target, cases in zip(targets, groups) for name in cases}


def check(name, *command):
    if digest() != selected:
        raise SystemExit("RED Cargo.lock changed before " + name)
    status = run(name, *command)
    if digest() != selected:
        sys.exit("RED Cargo.lock changed during " + name)
    tests = []
    if name.startswith("suite-"):
        log = build / "meson-logs/testlog.json"
        try:
            tests = [json.loads(line) for line in log.read_text().splitlines()] if log.is_file() else []
        except ValueError:
            red.append(name + " invalid testlog.json")
        if not tests:
            red.append(name + " ran no tests")
    for test in tests:
        for field in ("stdout", "stderr"):
            red.extend(test["name"] + " " + line for line in (test.get(field) or "").splitlines()
                       if line.startswith("SKIP "))
    bad = [test for test in tests if test["result"] != "OK"]
    for test in bad:
        cases = set()
        if test["name"].endswith(":cargo-test") and (test["result"], test["returncode"]) == ("FAIL", 101):
            cases = failures(test)
        seen.update(cases)
        red.extend(sorted(cases - known) if cases else [f"{test['name']} {test['result']}"])
    if status != sum(test["result"] != "SKIP" for test in bad):
        red.append(f"{name} exit {status}")


def source():
    try:
        return [subprocess.check_output(["git", *words], text=True, stderr=subprocess.PIPE).rstrip() for words in
                (("rev-parse", "HEAD"), ("status", "--porcelain", "--untracked-files=all"))]
    except (subprocess.CalledProcessError, FileNotFoundError):
        return None


def digest():
    lock = Path("Cargo.lock")
    if not lock.is_file():
        sys.exit("RED missing Cargo.lock")
    return hashlib.sha256(lock.read_bytes()).hexdigest()


def page_changes(base):
    # Disable rename detection so both ends of a move fail the ordinary-edit test.
    changes = subprocess.check_output([
        "git", "diff", "--raw", "--no-renames", "-z", base, commit, "--"
    ]).split(b"\0")
    if changes == [b""]:
        sys.exit("RED pages: no changes")
    changed = []
    entries = iter(changes[:-1])
    for header, raw in zip(entries, entries, strict=True):
        old, new, _, _, status = header.decode().split()
        path = Path(os.fsdecode(raw))
        if (old, new, status, path.suffix) != (":100644", "100644", "M", ".md"):
            sys.exit(f"RED pages: {path} needs the whole check ({os.fsdecode(header)})")
        if path.is_relative_to("docs/shared"):
            sys.exit(f"RED pages: {path} feeds the shared library via public-set.shared.toml")
        changed.append(path)

    # Look for the leaf even when a reader constructs the directory at run time.
    # Prose links, publication inventories and linter declarations describe pages.
    for page in changed:
        hits = subprocess.run([
            "git", "grep", "--cached", "-l", "-z", "-F", "-e", page.name, "--", ".",
            ":!*.md", ":!.linter/", ":!docs/shared/linter/", ":!public-set.toml", ":!programs/installed.txt",
        ], stdout=subprocess.PIPE)
        if hits.returncode == 0:
            readers = os.fsdecode(hits.stdout).rstrip("\0").split("\0")
            sys.exit(f"RED pages: {page} named by " + ", ".join(readers))
        if hits.returncode != 1:
            sys.exit(f"RED pages: reader search failed for {page}")
        # Package and installation inputs can be selected by directory alone.
        if not page.is_relative_to("docs"):
            sys.exit(f"RED pages: {page} outside docs/ (reader uncertain)")
    prose = subprocess.check_output(["git", "ls-files", "-z", "*.md"])
    return os.fsdecode(prose).split("\0")[:-1]


def check_pages():
    base = subprocess.check_output(
        ["git", "rev-parse", "--verify", "--end-of-options", args.pages + "^{commit}"],
        text=True).strip()
    identity = f"PAGES {commit} over {base}"
    verdict = record / "verdict"
    verdict.write_text(f"RED {identity} incomplete\n")
    print("PLAN", identity, "select pages, verify linter, check, project, fmt --check,",
          "git diff --check, recheck checkout", flush=True)
    pages = page_changes(base)
    if run("version", linter, "--version"):
        sys.exit("RED pages: cannot identify linter")
    with Path("Cargo.toml").open("rb") as manifest:
        dependencies = tomllib.load(manifest)["workspace"]["dependencies"]
    pin = dependencies["superloop-lint"]
    revision = pin.get("rev")
    if not revision:
        sys.exit(f"RED pages: expected a commit pin for superloop-lint, found {pin.get('tag')}")
    info = json.loads((record / "version.log").read_text())["identity"]
    if (info["repository"], info["source_state"], info["source_commit"]) != ("superloop-lint", "release", revision):
        sys.exit("RED pages: expected superloop-lint release at " + revision)
    for action in ("check", "project"):
        if run(action, linter, action, "--root", str(Path.cwd())):
            red.append(action)
    if run("fmt", linter, "fmt", "--check", *pages):
        red.append("fmt")
    if run("diff", "git", "diff", "--check", base, commit, "--"):
        red.append("diff")
    if source() != [commit, ""]:
        red.append("checkout changed")
    result = "FAIL" if red else "PASS"
    verdict.write_text(f"{identity} {result}\n")
    print(identity, result, record, *red)
    sys.exit(bool(red))


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("record", type=Path)
mode = parser.add_mutually_exclusive_group()
mode.add_argument("--known", type=Path)
mode.add_argument("--pages", metavar="BASE", help="check edits to existing pages for landing only")
args = parser.parse_args()
record = args.record.resolve()
if record.is_relative_to(Path.cwd()):
    parser.error("choose a new record directory outside the checkout")
known = set(args.known.read_text().splitlines()) if args.known else set()
if any(not re.fullmatch(r"-p \S+ --(?:lib|(?:bin|test) \S+) \S+", row) for row in known):
    parser.error("expected -p PACKAGE --lib NAME or -p PACKAGE --test TARGET NAME")
if record.exists():
    parser.error("choose a record directory that does not exist yet")
# Meson writes its environment into its reports, and a stray variable can weaken a check.
for name in set(os.environ) - set("""PATH HOME USER LOGNAME SHELL LANG TERM TMPDIR XDG_RUNTIME_DIR
        DBUS_SESSION_BUS_ADDRESS CARGO_BUILD_JOBS CARGO_HOME CARGO_TARGET_DIR RUSTUP_HOME RUSTUP_AUTO_INSTALL RUST_TEST_THREADS
        SUPERLOOP_LINTER_BINARY""".split()):
    del os.environ[name]
os.environ["RUSTUP_AUTO_INSTALL"] = "0"
if not shutil.which("git"):
    sys.exit("RED missing git")
if args.pages is not None:
    print("PAGES checking clean checkout against", args.pages, flush=True)
    if subprocess.check_output(["git", "rev-parse", "--show-prefix"]).strip():
        sys.exit("RED pages: start at the checkout root")
initial = source()
if not initial:
    sys.exit("RED run the check in a Git checkout with a commit")
commit, state = initial
if state:
    sys.exit("RED the checkout is not clean:\n" + state)
record.mkdir(mode=0o700, parents=True)
(record / "verdict").write_text(f"RED {commit} incomplete\n")
if not os.environ.get("SUPERLOOP_LINTER_BINARY") and not shutil.which("superloop-lint"):
    sys.exit("RED set SUPERLOOP_LINTER_BINARY to the pinned linter")
summary = (record / "batteries.jsonl").open("x")
(record / "known").write_text("".join(row + "\n" for row in sorted(known)))
group = Path("/sys/fs/cgroup") / Path("/proc/self/cgroup").read_text().split("0::")[-1].strip().lstrip("/")
build = record / "build"
red, seen = [], set()
linter = os.environ.get("SUPERLOOP_LINTER_BINARY", "superloop-lint")
os.environ.setdefault("SUPERLOOP_LINTER_BINARY", linter)
if args.pages is not None:
    try:
        check_pages()
    except SystemExit as failure:
        if isinstance(failure.code, str):
            (record / "verdict").write_text(f"PAGES {commit} refused {failure.code}\n")
        raise
    finally:
        ran = [json.loads(line)["name"] for line in (record / "batteries.jsonl").read_text().splitlines()]
        account = ("PAGES ran clean-tree check and attempted page selection. Commands run: "
                   + ", ".join(ran) + ". Skipped resolution, build, docs and all suites "
                   "because this check covers prose landings only.")
        (record / "coverage").write_text(account + "\n")
        print(account)
os.environ["RUSTDOCFLAGS"] = "-D warnings"
for tool in ("rustc", "cargo", "git", "rustup", "cargo-deny", "cargo-fmt", "cargo-clippy", "rustdoc",
             "meson", "ninja", "unzip", "/usr/bin/podman", "gpg", "cc", "setpriv", "unshare", linter):
    if not shutil.which(tool):
        sys.exit("RED missing " + tool)
    if run(Path(tool).name, tool, {"unzip": "-v", "rustc": "-Vv"}.get(tool, "--version")):
        sys.exit("RED cannot run " + tool)
for channel in ("nightly", "stable", "1.90.0"):
    if run(channel, "rustup", "run", channel, "cargo", "-V"):
        sys.exit("RED missing toolchain " + channel)
if run("namespace", "/usr/bin/podman", "unshare", "true"):
    sys.exit("RED podman unshare failed")
if run("resolve", sys.executable, "packages/build-sync/workspace.py", "resolve", "."):
    sys.exit(f"RED resolution or audit failed, see {record / 'resolve.log'}")
selected = digest()
shutil.copyfile("Cargo.lock", record / "Cargo.lock")
(record / "lock.sha256").write_text(selected + "  Cargo.lock\n")
check("setup", "meson", "setup", "-Ddomain=server", str(build), ".")
check("build", "ninja", "-k0", "-j4", "-C", str(build))
check("docs", "cargo", "doc", "--locked", "--workspace", "--no-deps")
suites = ("lint", "cargo", "release", "shared-release", "slow")
inventory = build / "meson-info/intro-tests.json"
if inventory.is_file():
    for test in json.loads(inventory.read_text()):
        if not any(group.split(":")[-1] in suites for group in test["suite"]):
            red.append("no gate suite covers " + test["name"])
else:
    red.append("missing Meson test inventory")
for suite in suites:
    logs = build / "meson-logs"
    (logs / "testlog.json").unlink(missing_ok=True)
    check("suite-" + suite, "meson", "test", "--no-rebuild", "-j4", "-C", str(build),
          "--suite", suite, "--print-errorlogs")
    if logs.exists():
        shutil.copytree(logs, record / suite)
(record / "failures").write_text("".join(row + "\n" for row in sorted(seen)))
if source() != [commit, ""]:
    red.append("the checkout changed during the check")
(record / "verdict").write_text(f"{'RED' if red else 'GREEN'} {commit}\n")
for case in sorted(known - seen):
    print("No longer failing or absent:", case)
for case in sorted(seen & known):
    print("Recorded failure:", case)
for error in red:
    print("RED", error)
print("RED" if red else "GREEN", record)
sys.exit(bool(red))
