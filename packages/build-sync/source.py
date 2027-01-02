"""Inspect setup inputs and judge checks. Meson owns the build and installation graph."""

import json
import os
import pathlib
import re
import subprocess
import sys
import tomllib


def revision(root):
    with open(root / 'Cargo.toml', 'rb') as source:
        dependencies = tomllib.load(source)['workspace']['dependencies']
    dependency = dependencies['superloop-publication-profile']
    revision = dependency['rev']
    if not re.fullmatch('[0-9a-f]{40}', revision):
        raise SystemExit('select a full linter commit')
    siblings = [item for item in dependencies.values()
                if isinstance(item, dict) and item.get('git') == dependency['git']]
    if any(item.get('rev') != revision for item in siblings):
        raise SystemExit('all linter repository dependencies must select the same commit')
    with open(root / 'Cargo.lock', 'rb') as source:
        packages = tomllib.load(source)['package']
    prefix = 'git+' + dependency['git'] + '?rev=' + revision + '#'
    matches = [package['source'] for package in packages if package['name'] == 'superloop-publication-profile' and package.get('source', '').startswith(prefix)]
    if matches != [prefix + revision]:
        raise SystemExit('the linter revision must resolve once to the reviewed commit')
    repository_sources = [package['source'] for package in packages if package.get('source', '').startswith('git+' + dependency['git'])]
    if set(repository_sources) != {prefix + revision}:
        raise SystemExit('linter repository lock sources must all name the selected commit')
    return revision


def check_identity(report, commit):
    identity = report.get("identity", {})
    expected = {"repository": "superloop-lint", "source_state": "release", "source_commit": commit}
    for key, value in expected.items():
        if identity.get(key) != value:
            sys.exit(f"Checker reports {key}={identity.get(key)!r}, expected {value!r}. "
                     "Set SUPERLOOP_LINTER_BINARY to the checker built from the reviewed release.")


def publication(root):
    manifest = tomllib.loads((root / 'public-set.toml').read_text())

    def selector(pattern):
        if pattern.endswith('/'):
            return pattern, True
        expression = b''.join(b'[^/]*' if c == 42 else b'[^/]' if c == 63 else re.escape(bytes([c])) for c in pattern.encode())
        return re.compile(expression), False

    selectors = [(kind, *selector(row['pattern'])) for kind in ('include', 'exclude', 'reserved') for row in manifest.get(kind, {}).get('rows', [])]
    if (root / '.git').exists():
        paths = subprocess.check_output(['git', '-C', str(root), 'ls-files', '-z']).decode().split('\0')
    else:
        paths = []
        for directory, children, files in os.walk(root):
            base = pathlib.Path(directory)
            children[:] = [name for name in children if name != '.git' and base / name != root / 'target' and not (base / name / 'meson-private').is_dir()]
            paths.extend(str((base / name).relative_to(root)) for name in children if (base / name).is_symlink())
            children[:] = [name for name in children if not (base / name).is_symlink()]
            # An archive consumer supplies the lock after extraction. Git also omits it.
            paths.extend(str((base / name).relative_to(root)) for name in files
                         if base / name != root / 'Cargo.lock')
    for path in sorted(set(paths) - {''}):
        if '\n' in path or '\r' in path:
            sys.exit(f'Rename {path!r} to remove the line break.')
        encoded = path.encode()
        classes = [kind for kind, pattern, prefix in selectors if (path.startswith(pattern) if prefix else pattern.fullmatch(encoded) is not None)]
        if len(classes) != 1:
            sys.exit(f'Give {path!r} exactly one classification in public-set.toml, found {classes}.')
        yield classes[0], path


def checkout(root, tag, supplied):
    if not (root / ".git").exists():
        if tag:
            sys.exit("Use a clean Git checkout for -Drelease_tag.")
        if not supplied:
            sys.exit("Set -Dtools_source_commit to the reviewed source commit when building without Git history.")
        yield "commit", supplied
        yield "state", "unknown"
        return

    def git(*args):
        return subprocess.check_output(["git", "-C", root, *args]).decode().removesuffix("\n")

    head = git("rev-parse", "HEAD")
    dirty = git("status", "--porcelain", "--untracked-files=all")
    if tag:
        try:
            tagged = git("show-ref", "--verify", "-d", "refs/tags/" + tag).splitlines()[-1].split()[0]
        except subprocess.CalledProcessError:
            sys.exit(f"Fetch the release tag {tag!r} before configuring this checkout.")
        if tagged != head or dirty:
            sys.exit(f"Check out {tag!r} in a clean tree. -Drelease_tag must name the clean checkout HEAD.")
    yield "commit", supplied or head
    yield "state", "dirty" if dirty else "clean"
    yield "head", git("rev-parse", "--path-format=absolute", "--git-path", "HEAD")
    ref = subprocess.run(["git", "-C", root, "symbolic-ref", "-q", "HEAD"], capture_output=True, text=True)
    if ref.returncode == 0:
        path = git("rev-parse", "--path-format=absolute", "--git-path", ref.stdout.rstrip("\n"))
        if pathlib.Path(path).exists():
            yield "ref", path


def cargo_facts(metadata):
    yield "target", metadata["target_directory"]
    for package in metadata["packages"]:
        directory = pathlib.Path(package["manifest_path"]).parent
        yield "version", directory.name + ":" + package["version"]


def facts(root, tag, supplied, cargo):
    yield from checkout(root, tag, supplied)
    checker = os.environ.get("SUPERLOOP_LINTER_BINARY")
    if not checker:
        sys.exit("Set SUPERLOOP_LINTER_BINARY to the checker built from the pinned linter repository.")
    commit = revision(root)
    report = subprocess.run([checker, "--version"], check=True, capture_output=True)
    try:
        version = json.loads(report.stderr)
    except json.JSONDecodeError:
        sys.exit("Expected a JSON identity on the checker's standard error. "
                 "Set SUPERLOOP_LINTER_BINARY to the checker built from the reviewed release.")
    check_identity(version, commit)
    yield "linter", checker
    metadata = subprocess.check_output([cargo, "metadata", "--locked", "--no-deps", "--format-version", "1"], cwd=root)
    yield from cargo_facts(json.loads(metadata))
    yield from publication(root)


def emit(rows):
    # Eight columns and a colon leave the value intact, even with colons in a file name.
    for key, value in rows:
        if "\n" in value or "\r" in value:
            sys.exit(f"Remove the line break from {key} {value!r}.")
        print(f"{key:8}:{value}")


if __name__ == "__main__":
    directory, tag, supplied, cargo, *_ = sys.argv[1:]
    try:
        emit(facts(pathlib.Path(directory), tag, supplied, cargo))
    except subprocess.CalledProcessError as error:
        sys.exit(f"Check the setup command {error.cmd!r}, which exited with {error.returncode}.")
    except OSError as error:
        sys.exit(f"Check the setup input or program: {error}")
