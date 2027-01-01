"""Run the whole, text or page checks from a clean workspace and keep the evidence outside it."""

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
        outcomes.append(f"{test['name']} {test['result']}")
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


# These files name the root changelog for installation, packing or fixtures.
# Review new uses in these files too. A filename search only catches new files.
CHANGELOG_READERS = {
    "docs/meson.build", "meson.build", "public-set.shared.toml", "packages/build-sync/gate.py",
    "packages/superloop-pack/src/bin/superloop-pack.rs", "packages/superloop-pack/src/cut.rs",
    "packages/superloop-pack/tests/cut.rs", "packages/superloop-pack/tests/release.rs",
}


STAMP = ("Cargo.toml", "meson.build", "README.md")


def refuse(reason):
    if args.pages is None:
        raise ValueError(reason)
    (record / "verdict").write_text(f"RED PAGES {commit} over {args.pages} refused: {reason}\n")
    sys.exit("RED pages: " + reason)


def at(revision, path):
    return subprocess.check_output(["git", "show", f"{revision}:{path}"])


def release(revision):
    version = tomllib.loads(at(revision, "Cargo.toml").decode())["workspace"]["package"]["version"]
    if not re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+", version):
        raise ValueError(f"Cargo.toml: uncertain workspace version at {revision}")
    return version


def changes(base):
    # Disable rename detection so both ends of a move fail the ordinary-edit test.
    diff = subprocess.check_output([
        "git", "diff", "--raw", "--no-renames", "-z", base, commit, "--"
    ]).split(b"\0")
    if diff == [b""] and args.pages is not None:
        refuse("no changes")
    reasons, pages = [], []
    entries = iter(diff[:-1])
    for header, raw in zip(entries, entries, strict=True):
        old, new, _, _, status = header.decode().split()
        path = Path(os.fsdecode(raw))
        if (old, new, status) != (":100644", "100644", "M"):
            refuse(f"{path} needs the whole check ({os.fsdecode(header)})")
        if args.pages is None and str(path) in STAMP:
            before = at(base, path)
            version = release(base).encode()
            if before.count(version) != 1 or before.replace(version, release(commit).encode()) != at(commit, path):
                refuse(f"{path} changed beyond the version stamp")
            reasons.append(f"{path}: version stamp only")
            continue
        if path.suffix != ".md":
            refuse(f"{path} needs the whole check")
        if path.is_relative_to("docs/shared"):
            if args.pages is not None:
                refuse(f"{path} feeds the shared library via public-set.shared.toml")
            reasons.append(f"{path}: shared page")
            continue
        if args.pages is None and len(path.parts) == 3 and path.match("packages/*/README.md"):
            if not package_page(path):
                refuse(f"{path} has readers beyond rustdoc")
            pages.append(path)
            reasons.append(f"{path}: package documentation")
            continue
        named = readers(path)
        if path == Path("CHANGELOG.md"):
            extra = named - CHANGELOG_READERS
            if extra:
                refuse(f"{path} has new readers: " + ", ".join(sorted(extra)))
            if first_release(base) != first_release(commit):
                refuse(f"{path} section 0.1.0 changed; cut-tree-acceptance reads it")
            reasons.append("CHANGELOG.md: cut-tree-acceptance reads section 0.1.0, which is unchanged. "
                   "The packer checks the new section for a heading and body at release.")
        elif named:
            refuse(f"{path} named by " + ", ".join(sorted(named)))
        elif not path.is_relative_to("docs"):
            refuse(f"{path} outside docs/ (reader uncertain)")
        else:
            reasons.append(f"{path}: no named readers")
    return reasons, pages


def package_page(path):
    # A bare README.md normally refers to the reader's own package.
    library = path.parent / "src/lib.rs"
    include = b'#![doc = include_str!("../README.md")]'
    if not library.is_file() or library.read_bytes().splitlines()[:1] != [include]:
        return False
    for name in readers(path):
        reader = Path(name)
        data = reader.read_bytes()
        if reader == library:
            data = data.removeprefix(include)
        # The shared projection lists pages for publication alongside the root inventory.
        if reader == Path("public-set.shared.toml"):
            row = b'[[include.rows]]\npattern = "' + os.fsencode(path) + b'"\n'
            data = data.replace(row, b"", 1)
        if os.fsencode(path.parent.name + "/README.md") in data:
            return False
        # Exempt the installation inventory alone. A second use still counts.
        if reader == path.parent / "meson.build":
            key = os.fsencode(path.parent.name.replace("-", "_"))
            inventory = rb"(?m)^pkg_" + key + rb"_prose \+?= files\((?:\s*'[^']+',?)*\s*\)$"
            data = re.sub(inventory, b"", data)
        # A module's own page resolves beside its source, below the package root.
        if (reader.suffix == ".rs" and reader.is_relative_to(path.parent / "src")
                and (reader.parent / "README.md").is_file()):
            data = re.sub(rb'(?m)^#!\[doc = include_str!\("README\.md"\)\]$', b"", data)
        if reader.is_relative_to(path.parent) and b"README.md" in data:
            return False
    return True


def readers(page):
    # Match the leaf even when a reader constructs the directory at run time.
    # Prose links, publication inventories and linter declarations describe pages.
    hits = subprocess.run([
        "git", "grep", "--cached", "-l", "-z", "-F", "-e", page.name, "--", ".",
        ":!*.md", ":!.linter/", ":!docs/shared/linter/", ":!public-set.toml", ":!programs/installed.txt",
    ], stdout=subprocess.PIPE)
    if hits.returncode not in (0, 1):
        refuse(f"reader search failed for {page}")
    return set(os.fsdecode(hits.stdout).split("\0")[:-1])


def first_release(revision):
    # The packer ignores link definitions after the last release notes.
    text = subprocess.check_output(["git", "show", revision + ":CHANGELOG.md"])
    headings = list(re.finditer(rb"^## \[0\.1\.0\] - \d{4}-\d{2}-\d{2}$", text, re.M))
    if len(headings) != 1:
        refuse(f"CHANGELOG.md needs one dated 0.1.0 heading at {revision}")
    section = text[headings[0].start():].partition(b"\n## ")[0]
    return re.sub(rb"(?m)^[ \t]*\[[^]\n]+\]:[ \t]*\S.*$", b"", section).rstrip()


def check_pages():
    found = subprocess.run([
        "git", "rev-parse", "--verify", "--quiet", "--end-of-options", args.pages + "^{commit}"
    ], stdout=subprocess.PIPE, text=True)
    base = found.stdout.strip()
    if found.returncode or subprocess.run(["git", "merge-base", "--is-ancestor", base, commit]).returncode:
        refuse(f"{args.pages} must resolve to an ancestor of {commit}")
    identity = f"PAGES {commit} over {base}"
    verdict = record / "verdict"
    verdict.write_text(f"RED {identity} incomplete\n")
    reasons, _ = changes(base)
    plan = (f"PLAN {identity}: clean checkout and selection complete. Verify linter, check, project, "
            "fmt --check, git diff --check and recheck checkout. Skip resolution, build, docs and "
            "all suites because this check covers prose landings only.")
    coverage = "\n".join([plan, *reasons])
    (record / "coverage").write_text(coverage + "\n")
    print(coverage, flush=True)
    prose = subprocess.check_output(["git", "ls-files", "-z", "*.md"])
    pages = os.fsdecode(prose).split("\0")[:-1]
    if run("version", linter, "--version"):
        refuse("cannot identify linter")
    with Path("Cargo.toml").open("rb") as manifest:
        dependencies = tomllib.load(manifest)["workspace"]["dependencies"]
    pin = dependencies["superloop-lint"]
    revision = pin.get("rev")
    if not revision:
        refuse(f"expected a commit pin for superloop-lint, found {pin.get('tag')}")
    info = json.loads((record / "version.log").read_text())["identity"]
    if (info["repository"], info["source_state"], info["source_commit"]) != ("superloop-lint", "release", revision):
        refuse("expected superloop-lint release at " + revision)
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
    outcome = f"{identity} {result}"
    if red:
        outcome = "RED " + outcome
    verdict.write_text(outcome + "\n")
    print(outcome, record, *red)
    print(coverage.replace("PLAN", "COVERAGE", 1))
    sys.exit(bool(red))


def resolved(lock, version):
    data = tomllib.loads(lock.read_text())
    for package in data["package"]:
        if "source" not in package and package["version"] == version:
            package["version"] = ""
    return data


def comparison(directory):
    verdict = (directory / "verdict").read_text().split()
    if len(verdict) != 2 or verdict[0] != "GREEN" or not re.fullmatch("[0-9a-f]{40}", verdict[1]):
        sys.exit("RED supply a GREEN whole record")
    base = verdict[1]
    reasons, pages = changes(base)
    lock = directory / "Cargo.lock"
    checksum = hashlib.sha256(lock.read_bytes()).hexdigest()
    if (directory / "lock.sha256").read_text().split()[:1] != [checksum]:
        raise ValueError("invalid record lock digest")
    if resolved(lock, release(base)) != resolved(record / "Cargo.lock", release(commit)):
        raise ValueError("resolution changed")
    for tool in ("rustc", "cargo", "meson"):
        if (directory / (tool + ".log")).read_bytes() != (record / (tool + ".log")).read_bytes():
            raise ValueError(tool + " changed")

    def identity(folder):
        log, = folder.glob("superloop-lint*.log")
        return json.loads(log.read_text())["identity"]

    if identity(directory) != identity(record):
        raise ValueError("linter changed")
    return base, reasons, pages


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("record", type=Path)
mode = parser.add_mutually_exclusive_group()
mode.add_argument("--known", type=Path)
mode.add_argument("--pages", metavar="BASE", help="check edits to existing pages for landing only")
parser.add_argument("--since", type=Path, help="directory of a GREEN whole check")
args = parser.parse_args()
if args.since and not (args.since / "verdict").is_file():
    parser.error(f"RED no whole record at {args.since}")
if args.pages is not None and args.since is not None:
    parser.error("choose either --pages or --since")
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
initial = source()
if not initial:
    sys.exit("RED run the check in a Git checkout with a commit")
if subprocess.check_output(["git", "rev-parse", "--show-prefix"]).strip():
    sys.exit("RED start at the checkout root")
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
red, seen, outcomes = [], set(), []
linter = os.environ.get("SUPERLOOP_LINTER_BINARY", "superloop-lint")
os.environ.setdefault("SUPERLOOP_LINTER_BINARY", linter)
if args.pages is not None:
    check_pages()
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
base, reasons, pages = None, ["whole requested"], []
if args.since:
    try:
        base, reasons, pages = comparison(args.since)
    except (OSError, ValueError, KeyError, TypeError, subprocess.CalledProcessError) as error:
        reasons = ["Whole check required: " + str(error)]
all_suites = ("lint", "cargo", "release", "shared-release", "slow")
suites = ("lint", "release", "shared-release") if base else all_suites
plan = [f"PLAN TEXT {commit} over {base}" if base else f"PLAN WHOLE {commit}", *reasons,
        "Run the locked build and " + ", ".join(suites)]
if base:
    plan.append("Omit the cargo and slow suites because only text or the stamp changed.")
    plan.append("Run Clippy, rustdoc and doctests for package pages." if pages else
                "Omit Clippy, rustdoc and doctests because no package page changed.")
(record / "coverage").write_text("\n".join(plan) + "\n")
print("\n".join(plan), flush=True)
check("setup", "meson", "setup", "-Ddomain=server", str(build), ".")
check("build", "ninja", "-k0", "-j4", "-C", str(build))
if not base or pages:
    check("docs", "cargo", "doc", "--locked", "--workspace", "--no-deps")
if pages:
    check("clippy", "cargo", "clippy", "--locked", "--workspace", "--all-targets", "--", "-D", "warnings")
    check("doctests", "cargo", "test", "--locked", "--workspace", "--doc")
inventory = build / "meson-info/intro-tests.json"
if inventory.is_file():
    for test in json.loads(inventory.read_text()):
        if not any(group.split(":")[-1] in all_suites for group in test["suite"]):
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
status = "Outside test coverage:" if base else "No longer failing or absent:"
with (record / "coverage").open("a") as report:
    print("COVERAGE", commit, file=report)
    print(*outcomes, sep="\n", file=report)
    for case in sorted(known - seen):
        print(status, case, file=report)
    for error in red:
        print("RED", error, file=report)
verdict = "RED" if red else "TEXT" if base else "GREEN"
identity = f"{commit} over {base}" if base else commit
(record / "verdict").write_text(f"{verdict} {identity}\n")
for case in sorted(known - seen):
    print(status, case)
for case in sorted(seen & known):
    print("Recorded failure:", case)
for error in red:
    print("RED", error)
print(verdict, identity, record)
sys.exit(bool(red))
