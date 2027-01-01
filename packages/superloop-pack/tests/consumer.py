"""Verify the source archive and independently consume a scoped shared cut."""
import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import re
import resource
import shutil
import subprocess
import tempfile
import textwrap
import time
import tomllib

parser = argparse.ArgumentParser()
parser.add_argument('--root', required=True, type=Path)
parser.add_argument('--pack', required=True)
parser.add_argument('--linter', required=True)
parser.add_argument('--cargo', required=True)
parser.add_argument('--lock', required=True, type=Path)
parser.add_argument('--shared-manifest', required=True)
parser.add_argument('--battery', required=True, choices=('archive', 'shared'))
args = parser.parse_args()
args.pack = str(Path(args.pack).resolve())
args.linter = str(Path(args.linter).resolve())
args.rustc = str(Path(args.cargo).absolute().with_name('rustc'))

# Every Git command in this fixture, including Git started by pack, inherits
# these settings. Detached automatic maintenance can remove a loose source
# object while a later --no-hardlinks clone is copying it.
git_config_count = int(os.environ.get('GIT_CONFIG_COUNT', '0'))
for key, value in (('gc.auto', '0'), ('maintenance.auto', 'false')):
    os.environ[f'GIT_CONFIG_KEY_{git_config_count}'] = key
    os.environ[f'GIT_CONFIG_VALUE_{git_config_count}'] = value
    git_config_count += 1
os.environ['GIT_CONFIG_COUNT'] = str(git_config_count)


def run(argv, cwd, env=None):
    argv = [str(value) for value in argv]
    started = time.monotonic()
    result = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, text=True)
    print(json.dumps({'argv': argv, 'status': result.returncode,
                      'wall': time.monotonic() - started}), flush=True)
    if (result.returncode and env and env.get('RUSTUP_TOOLCHAIN') == '1.90.0'
            and 'requires rustc' in result.stderr):
        raise SystemExit('A dependency in the shared lock requires a newer compiler than Rust 1.90.0.\n'
                         'Hold that crate in Cargo.toml as CONTRIBUTING.md describes, or raise '
                         'rust-version and this check together.\n' + result.stderr)
    assert result.returncode == 0, result.stdout + result.stderr
    return result.stdout


@contextmanager
def battery(name):
    """Report cgroup and process samples for one release acceptance leg."""
    before = sample(name, 'start')
    try:
        yield
    finally:
        report_battery(name, before)


def sample(name, edge):
    """Read the gate's cgroup fields; unknown counters stay unknown."""
    cgroup_name = 'unknown'
    for line in Path('/proc/self/cgroup').read_text().splitlines():
        hierarchy, controllers, path = line.split(':', 2)
        if hierarchy == '0' and not controllers:
            cgroup_name = path
            break
    cgroup = Path('/sys/fs/cgroup') / cgroup_name.lstrip('/')
    values = {'t': time.time()}
    own = resource.getrusage(resource.RUSAGE_SELF)
    children = resource.getrusage(resource.RUSAGE_CHILDREN)
    values['own_user_s'] = own.ru_utime
    values['own_system_s'] = own.ru_stime
    values['child_user_s'] = children.ru_utime
    values['child_system_s'] = children.ru_stime
    cpu = cgroup / 'cpu.stat'
    if cpu.is_file():
        for line in cpu.read_text().splitlines():
            key, value = line.split()[:2]
            values['cpu_' + key] = float(value)
    for name_part in ('memory.current', 'memory.peak'):
        path = cgroup / name_part
        if path.is_file():
            values[name_part.replace('.', '_')] = float(path.read_text().strip())
    for name_part in ('cpu', 'memory', 'io'):
        path = cgroup / (name_part + '.pressure')
        if path.is_file():
            for line in path.read_text().splitlines():
                level, *items = line.split()
                for item in items:
                    key, value = item.split('=', 1)
                    values['_'.join((name_part, level, key))] = float(value)
    keys = ['t', 'own_user_s', 'own_system_s', 'child_user_s', 'child_system_s',
            'cpu_usage_usec', 'cpu_user_usec', 'cpu_system_usec',
            'cpu_nr_throttled', 'memory_current', 'memory_peak']
    keys.extend('_'.join((part, level, item))
                for part in ('cpu', 'memory', 'io')
                for level in ('some', 'full')
                for item in ('avg10', 'avg60', 'avg300', 'total'))
    words = ' '.join(f'{key}={values.get(key, "?")}' for key in keys)
    print(f'SAMPLE {name} {edge} cgroup={cgroup_name} '
          f'scope=shared-or-unisolated {words}', flush=True)
    return cgroup_name, values, keys


def report_battery(name, before):
    cgroup_name, old, keys = before
    _, new, _ = sample(name, 'end')
    words = []
    for key in keys[1:]:
        if key in old and key in new:
            words.append(f'{key}={new[key] - old[key]:.6f}')
        else:
            words.append(f'{key}=?')
    print(f'DELTA {name} wall={new["t"] - old["t"]:.6f}s '
          f'cgroup={cgroup_name} scope=shared-or-unisolated '
          + ' '.join(words), flush=True)


SHARED_PACKAGES = ('superloop-byte-match', 'superloop-source-identity', 'superloop-file-publication',
                   'superloop-machine-output', 'superloop-publication-selection',
                   'superloop-execwrap', 'superloop-test-support')


def shared_source(proof):
    source = proof / 'shared-source'
    source.mkdir()
    assert args.shared_manifest == 'public-set.shared.toml', args.shared_manifest
    manifest = tomllib.loads((args.root / args.shared_manifest).read_text())
    assert manifest['scope']['packages'] == [
        'packages/' + name for name in SHARED_PACKAGES]
    tracked = run(['git', 'ls-files', '-z'], args.root).split('\0')
    for name in sorted(set(filter(None, tracked)) | set(manifest['scope']['inputs'])):
        destination = source / name
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(args.root / name, destination, follow_symlinks=False)
    shutil.copy2(args.lock, source / 'Cargo.lock')
    version = tomllib.loads((source / 'Cargo.toml').read_text())['workspace']['package']['version']
    tag = 'v' + version
    run(['git', 'init', '-q'], source)
    run(['git', 'add', '-A'], source)
    run(['git', '-c', 'commit.gpgsign=false', '-c', 'user.name=Fixture',
         '-c', 'user.email=fixture@example.invalid', 'commit', '-qm',
         'scoped shared source'], source)
    run(['git', '-c', 'tag.gpgsign=false', 'tag', tag], source)
    return source, tag


def cut_shared(source, tag, out, previous=None):
    argv = [args.pack, 'cut', '--tag', tag, '--manifest', args.shared_manifest,
            '--out', out, '--author', 'Fixture Author <fixture@example.invalid>',
            '--date', '2026-12-10T12:00:00Z']
    if previous is not None:
        argv.extend(['--previous', previous])
    return argv


def assert_shared_fidelity(source, published):
    selection = tomllib.loads((source / args.shared_manifest).read_text())
    source_paths = set(run(['git', 'ls-tree', '-r', '--name-only', 'HEAD'],
                           source).splitlines())
    includes = [row['pattern'] for row in selection['include']['rows']]
    excludes = [row['pattern'] for row in selection['exclude']['rows']]

    def matches(path, pattern):
        return path.startswith(pattern) if pattern.endswith('/') else path == pattern

    packages = set(selection['scope']['packages'])
    package_entries = {path for path in source_paths if
                       any(path.startswith(package + '/') for package in packages)
                       and any(matches(path, pattern) for pattern in includes)
                       and not any(matches(path, pattern) for pattern in excludes)}
    relocations = {row['source']: row['destination']
                   for row in selection['relocations']}
    inputs = {relocations.get(path, path): path
              for path in selection['scope']['inputs']}
    del inputs['public-set.toml']
    expected_sources = {**{path: path for path in package_entries}, **inputs}
    generated = {'Cargo.toml', 'public-set.toml',
                 'docs/shared-library-provenance.toml'}
    expected = set(expected_sources) | generated
    actual = set(run(['git', 'ls-tree', '-r', '--name-only', 'HEAD'],
                     published).splitlines())
    assert {'CONTRIBUTING.md', '.gitattributes'} <= actual
    assert (published / '.gitattributes').read_bytes() == b'* text=auto eol=lf\n'
    assert actual == expected, {'missing': sorted(expected - actual),
                                'unexpected': sorted(actual - expected)}
    for destination, source_path in sorted(expected_sources.items()):
        assert (source / source_path).read_bytes() == (
            published / destination).read_bytes(), destination
        source_entry = run(['git', 'ls-tree', 'HEAD', '--', source_path], source)
        published_entry = run(['git', 'ls-tree', 'HEAD', '--', destination],
                              published)
        assert source_entry.split('\t', 1)[0] == published_entry.split('\t', 1)[0], destination
    assert not (published / 'Cargo.lock').exists()
    assert not (published / 'packages/superloop-cli-common').exists()
    manifest = tomllib.loads((published / 'Cargo.toml').read_text())
    assert manifest['workspace']['members'] == sorted(
        'packages/' + name for name in SHARED_PACKAGES)
    assert set(manifest['workspace']['dependencies']) == {
        'clap', 'serde', 'serde_json', 'tempfile', 'textwrap', 'thiserror',
        'tracing', 'tracing-subscriber', 'url'}
    assert (published / 'docs/shared-library-provenance.toml').is_file()
    assert (published / 'public-set.toml').is_file()
    provenance = tomllib.loads(
        (published / 'docs/shared-library-provenance.toml').read_text())
    assert provenance == {
        'tools_tag': 'v' + tomllib.loads(
            (source / 'Cargo.toml').read_text())['workspace']['package']['version'],
        'source_commit': run(['git', 'rev-parse', 'HEAD'], source).strip(),
        'source_tree': run(['git', 'rev-parse', 'HEAD^{tree}'], source).strip(),
        'source_manifest_path': args.shared_manifest,
        'source_manifest_blob': run(
            ['git', 'rev-parse', 'HEAD:' + args.shared_manifest], source).strip(),
        'projection_definition': 'superloop-pack/shared-projection/2',
    }, provenance


def shared_refusals(proof, source, tag, published):
    original_head = run(['git', 'rev-parse', 'HEAD'], published).strip()
    original_refs = run(['git', 'show-ref', '--heads'], published)
    changes = (
        ('unselected-dependency', 'packages/superloop-execwrap/Cargo.toml',
         'textwrap = { workspace = true }',
         'textwrap = { path = "../superloop-cli-common" }',
         'dependencies.textwrap.path'),
        ('missing-manifest-path', 'packages/superloop-execwrap/Cargo.toml',
         'name = "superloop-execwrap"',
         'name = "superloop-execwrap"\nreadme = "missing.md"',
         'package.readme'),
        ('extra-cargo-manifest', args.shared_manifest,
         '[[exclude.rows]]\npattern = "packages/superloop-execwrap/meson.build"',
         '[[include.rows]]\npattern = "packages/superloop-execwrap/fixture/"\n'
         '[[exclude.rows]]\npattern = "packages/superloop-execwrap/meson.build"',
         'workspace.members'),
    )
    for name, path, old, new, field in changes:
        negative = proof / ('refusal-' + name)
        run(['git', 'clone', '--no-hardlinks', '-q', source, negative], proof)
        file = negative / path
        content = file.read_text()
        assert old in content, (name, old)
        file.write_text(content.replace(old, new, 1))
        if name == 'extra-cargo-manifest':
            nested = negative / 'packages/superloop-execwrap/fixture/Cargo.toml'
            nested.parent.mkdir()
            nested.write_text('[package]\nname = "fixture"\nversion = "0.1.0"\n')
        run(['git', 'add', '-A'], negative)
        run(['git', '-c', 'commit.gpgsign=false', '-c', 'user.name=Fixture',
             '-c', 'user.email=fixture@example.invalid', 'commit', '-qm',
             name], negative)
        run(['git', '-c', 'tag.gpgsign=false', 'tag', '-f', tag], negative)
        argv = [str(value) for value in cut_shared(negative, tag, published, published)]
        start = time.monotonic()
        result = subprocess.run(argv, cwd=negative, capture_output=True, text=True)
        print(json.dumps({'refusal': name, 'status': result.returncode,
                          'wall': time.monotonic() - start}), flush=True)
        assert result.returncode == 3, result.stdout + result.stderr
        assert field in result.stdout, (name, result.stdout)
        assert run(['git', 'rev-parse', 'HEAD'], published).strip() == original_head
        assert run(['git', 'show-ref', '--heads'], published) == original_refs


def version_pattern(program, channel):
    suffix = (r'-nightly' if channel == 'nightly' else
              r'(?:-[A-Za-z0-9.]+)?' if channel == 'installed' else '')
    pattern = program + r' \d+\.\d+\.\d+' + suffix + r' \([^)]*\)'
    if channel == 'installed':
        pattern += r'(?: \([^)]*\))*'
    return pattern


def test_version_patterns():
    assert re.fullmatch(version_pattern('rustc', 'installed'),
                        'rustc 1.98.1 (48a229cea 2026-09-01) (Fedora 1.98.1-1.fc45)')
    assert re.fullmatch(version_pattern('rustc', 'installed'),
                        'rustc 1.102.0-nightly (e25a27c33 2026-12-10)')
    assert re.fullmatch(version_pattern('cargo', 'installed'),
                        'cargo 1.98.1 (e25a27c33 2026-09-01) (Fedora 1.98.1-1.fc45)')
    assert not re.fullmatch(version_pattern('rustc', 'nightly'),
                            'rustc 1.100.1 (abcdef 2026-11-25)')
    assert not re.fullmatch(version_pattern('cargo', 'nightly'),
                            'cargo 1.100.1 (abcdef 2026-11-25)')
    assert not re.fullmatch(version_pattern('rustc', 'stable'),
                            'rustc 1.100.1-beta.1 (abcdef 2026-11-25)')
    assert not re.fullmatch(version_pattern('rustc', 'stable'),
                            'rustc 1.100.1-nightly (abcdef 2026-11-25)')


def record_toolchain(name, cwd, environment, channel=None):
    rustc = run([args.rustc, '--version'], cwd, environment).strip()
    cargo = run([args.cargo, '--version'], cwd, environment).strip()
    channel = channel or ('nightly' if name == 'nightly' else 'stable')
    assert re.fullmatch(version_pattern('rustc', channel), rustc), (name, rustc)
    assert re.fullmatch(version_pattern('cargo', channel), cargo), (name, cargo)
    if environment.get('RUSTUP_TOOLCHAIN') == '1.90.0':
        assert rustc.startswith('rustc 1.90.0 '), (name, rustc)
        assert cargo.startswith('cargo 1.90.0 '), (name, cargo)
    print(json.dumps({'toolchain_leg': name, 'channel': channel,
                      'rustc': rustc, 'cargo': cargo}), flush=True)


def fresh_lock(project, fixture=None, *, minimum=False, floors=False):
    environment = dict(os.environ, RUSTUP_TOOLCHAIN="nightly",
                       CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS="fallback" if minimum else "allow",
                       CARGO_REGISTRY_GLOBAL_MIN_PUBLISH_AGE="7 days",
                       CARGO_RESOLVER_INCOMPATIBLE_PUBLISH_AGE="deny")
    version = run([args.cargo, '--version'], project, environment)
    assert tuple(map(int, version.split()[1].split('.')[:2])) >= (1, 100), version
    flags = ['-Z', 'direct-minimal-versions'] if floors else []
    run([args.cargo, 'generate-lockfile', *flags], project, environment)
    if floors:
        direct = tomllib.loads((project / 'Cargo.toml').read_text())['workspace']['dependencies']
        packages = tomllib.loads((project / 'Cargo.lock').read_text())['package']
        for name, spec in sorted(direct.items()):
            requirement = spec if isinstance(spec, str) else spec['version']
            parts = requirement.removeprefix('=').split('.')
            floor = '.'.join(parts + ['0'] * (3 - len(parts)))
            versions = [p['version'] for p in packages if p['name'] == name]
            print(f'{name} floor={floor} locked={versions}', flush=True)
            if versions != [floor]:
                raise SystemExit(f'{name}: expected floor {floor}, resolved {versions}')
    checks = ['advisories', 'sources']
    if fixture:
        # cargo-deny cannot match file URLs in allow-git. Only the local cut
        # and the default registry can supply these disposable consumers.
        checks.remove('sources')
        for package in tomllib.loads((project / 'Cargo.lock').read_text())['package']:
            if 'source' in package:
                assert package['source'] in (fixture, 'registry+https://github.com/rust-lang/crates.io-index'), package
    audit = run([args.cargo, 'deny', '--locked', '--workspace',
                 '--config', args.root / 'deny.toml', 'check', *checks], project, environment)
    print(audit, flush=True)
    run([args.cargo, 'fetch', '--locked'], project, environment)
    lock = (project / 'Cargo.lock').read_bytes()
    print(lock.decode(), flush=True)
    return lock


def toolchain_workspace(proof, published, toolchain, lock):
    workspace = proof / ('workspace-' + (toolchain if lock is not None else 'floors'))
    run(['git', 'clone', '--no-hardlinks', '-q', published, workspace], proof)
    assert not (workspace / 'Cargo.lock').exists()
    environment = os.environ.copy()
    environment['RUSTUP_TOOLCHAIN'] = toolchain
    environment.pop('CARGO_TARGET_DIR', None)
    record_toolchain(toolchain, workspace, environment)
    print(f'CARGO_SOURCE {toolchain} registry=local-cache mode=offline '
          'git=none', flush=True)
    if lock is None:
        lock = fresh_lock(workspace, floors=True)
    elif toolchain == '1.90.0':
        lock = fresh_lock(workspace, minimum=True)
    (workspace / 'Cargo.lock').write_bytes(lock)
    print(json.dumps({'toolchain': toolchain,
                      'resolution_sha256': hashlib.sha256(lock).hexdigest(),
                      'resolved_packages': len(tomllib.loads(lock.decode())['package'])}), flush=True)
    run([args.cargo, 'build', '--all-targets', '--locked', '--offline'], workspace, environment)
    run([args.cargo, 'test', '--locked', '--no-fail-fast', '--offline'], workspace, environment)


def git_consumer(proof, published, name, dependency_kind, rust_source, toolchain):
    project = proof / (name + '-' + toolchain)
    (project / 'src').mkdir(parents=True)
    commit = run(['git', 'rev-parse', 'HEAD'], published).strip()
    dependency = {'byte-match-consumer': 'superloop-byte-match',
                  'source-identity-consumer': 'superloop-source-identity',
                  'file-publication-consumer': 'superloop-file-publication',
                  'machine-output-consumer': 'superloop-machine-output',
                  'publication-selection-consumer': 'superloop-publication-selection',
                  'execwrap-consumer': 'superloop-execwrap',
                  'test-support-consumer': 'superloop-test-support'}[name]
    (project / 'Cargo.toml').write_text(
        '[package]\nname = ' + json.dumps(name) + '\nversion = "0.1.0"\n'
        'edition = "2024"\nrust-version = "1.90"\n[workspace]\nresolver = "3"\n[' + dependency_kind + ']\n'
        + dependency + ' = { git = ' + json.dumps(published.resolve().as_uri())
        + ', rev = ' + json.dumps(commit) + ' }\n')
    (project / 'src' / ('lib.rs' if name == 'test-support-consumer' else 'main.rs')).write_text(rust_source)
    environment = os.environ.copy()
    environment['RUSTUP_TOOLCHAIN'] = toolchain
    environment.pop('CARGO_TARGET_DIR', None)
    record_toolchain(name + '-' + toolchain, project, environment)
    print(f'CARGO_SOURCE {name} registry=reachable-index mode=online '
          'git=file-url', flush=True)
    fixture = f'git+{published.resolve().as_uri()}?rev={commit}#{commit}'
    lock = fresh_lock(project, fixture, minimum=toolchain == '1.90.0')
    print(json.dumps({'consumer': name, 'rev': commit,
                      'resolution_sha256': hashlib.sha256(lock).hexdigest(),
                      'resolved_packages': len(tomllib.loads(lock.decode())['package'])}), flush=True)
    run([args.cargo, 'test', '--locked', '--no-fail-fast', '--offline'], project, environment)


def shared_acceptance(proof):
    with battery('shared-compiler-refusal'):
        probe = proof / 'newer'
        (probe / 'src').mkdir(parents=True)
        (probe / 'src/lib.rs').touch()
        (probe / 'Cargo.toml').write_text(
            '[package]\nname = "newer"\nversion = "0.1.0"\nedition = "2024"\n'
            'rust-version = "1.91"\n[workspace]\n')
        try:
            run([args.cargo, 'build', '--offline'], probe, dict(os.environ, RUSTUP_TOOLCHAIN='1.90.0'))
        except SystemExit as error:
            assert 'newer compiler' in str(error) and 'requires rustc 1.91' in str(error), error
        else:
            raise AssertionError('Rust 1.90.0 accepted a package that needs 1.91')
    with battery('shared-cut-and-fidelity'):
        source, tag = shared_source(proof)
        first, second = proof / 'shared-first', proof / 'shared-second'
        run(cut_shared(source, tag, first), source)
        run(cut_shared(source, tag, second), source)
        assert run(['git', 'rev-parse', 'HEAD^{tree}'], first) == run(
            ['git', 'rev-parse', 'HEAD^{tree}'], second)
        assert_shared_fidelity(source, first)
        checkout = proof / 'autocrlf'
        run(['git', 'clone', '-q', '-c', 'core.autocrlf=true', first, checkout], proof)
        for name in run(['git', 'ls-files', '-z'], first).split('\0'):
            if name:
                assert (checkout / name).read_bytes() == (first / name).read_bytes(), name
    with battery('shared-refusals'):
        shared_refusals(proof, source, tag, first)
    with battery('shared-emitted-linter'):
        run([args.linter, 'check', '--root', first], first)
    lock = fresh_lock(first)
    for toolchain in ('nightly', 'stable', '1.90.0'):
        with battery('shared-' + toolchain + '-workspace'):
            toolchain_workspace(proof, first, toolchain, lock)
    consumers = (
        ('execwrap-consumer', 'dependencies',
         '#[test] fn published_api() { let _ = superloop_execwrap::Stream::Stdout; }\n'
         'fn main() {}\n'),
        ('byte-match-consumer', 'dependencies',
         '#[test] fn overlapping_boundary() { '
         'assert_eq!(superloop_byte_match::find_offsets('
         'b"xab-ab-ab", b"ab-ab", true).collect::<Vec<_>>(), vec![4]); }\n'
         'fn main() {}\n'),
        ('source-identity-consumer', 'dependencies',
         '''#[test] fn caller_owned_overlay() {
let root = std::env::temp_dir().join(format!("source-consumer-{}", std::process::id()));
std::fs::create_dir_all(&root).unwrap();
let git = |args: &[&str]| { assert!(std::process::Command::new("git").arg("-C").arg(&root).args(args).status().unwrap().success()); };
git(&["init", "-b", "public"]);
std::fs::write(root.join("selection.txt"), "public").unwrap();
git(&["add", "."]);
git(&["-c", "commit.gpgsign=false", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "-m", "public"]);
let policy = superloop_source_identity::OverlayPolicy::new(&["local.inputs"], &["selection.txt"]).unwrap();
assert_eq!(superloop_source_identity::observe(&root, None, None, policy).unwrap().state, superloop_source_identity::SourceState::Candidate);
std::fs::write(root.join("local.inputs"), "private").unwrap();
git(&["add", "."]);
git(&["-c", "commit.gpgsign=false", "-c", "user.name=Fixture", "-c", "user.email=fixture@example.invalid", "commit", "-m", "private"]);
assert_eq!(superloop_source_identity::observe(&root, None, None, policy).unwrap().state, superloop_source_identity::SourceState::Unknown);
std::fs::remove_dir_all(&root).unwrap();
}
fn main() {}
'''),
        ('file-publication-consumer', 'dependencies',
         '#[test] fn publishes_bytes_and_mode() { '
         'let dir = std::env::temp_dir().join(format!("file-publication-{}", std::process::id())); '
         'std::fs::create_dir_all(&dir).unwrap(); '
         'let path = dir.join("out"); '
         'let change = superloop_file_publication::publish_file('
         '&path, b"published", superloop_file_publication::PublicationMode::Public).unwrap(); '
         'assert!(change.bytes_changed); '
         'assert_eq!(std::fs::read(&path).unwrap(), b"published"); '
         '#[cfg(unix)] { use std::os::unix::fs::PermissionsExt as _; '
         'assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o7777, 0o644); } '
         'std::fs::remove_file(&path).unwrap(); '
         'std::fs::remove_dir(&dir).unwrap(); }\n'
         'fn main() {}\n'),
        ('machine-output-consumer', 'dependencies',
         '#[test] fn panic_record_omits_sensitive_details() { '
         'let record = superloop_machine_output::ControlPlaneRecord::panic('
         '"fixture", Some("main")); '
         'assert_eq!(record.kind, '
         'superloop_machine_output::ControlPlaneRecordKind::Panic); '
         'assert!(matches!(record.fields, '
         'Some(superloop_machine_output::ControlPlaneFields::Panic '
         '{ exit_code: 1, thread: Some(_), .. }))); }\n'
         'fn main() {}\n'),
        ('publication-selection-consumer', 'dependencies',
         'use superloop_publication_selection::{Class, Plan, RelPath, Relocation, Rule, Spec};\n'
         '#[test] fn selected_destination() {\n'
         '  let path = |value| RelPath::new(value).unwrap();\n'
         '  let plan = Plan::new(Spec {\n'
         '    rules: vec![Rule { pattern: "src/".into(), class: Class::Include, reserved: false },\n'
         '                Rule { pattern: "private.txt".into(), class: Class::Exclude, reserved: false }],\n'
         '    must_exist: vec![path("private.txt")],\n'
         '    relocations: vec![Relocation { source: path("src/lib.rs"), destination: path("lib.rs") }],\n'
         '    ..Spec::default()\n'
         '  }).unwrap();\n'
         '  let selected = plan.select(&[path("src/lib.rs"), path("private.txt")]).unwrap();\n'
         '  assert_eq!(selected.excluded, 1);\n'
         '  assert_eq!(selected.mappings.len(), 1);\n'
         '  assert_eq!(selected.mappings[0].destination.as_str(), "lib.rs");\n'
         '}\n'
         'fn main() {}\n'),
        ('test-support-consumer', 'dev-dependencies',
         '#[cfg(test)] mod tests { #[test] fn publish() { '
         'let path = std::env::temp_dir().join(format!("shared-test-{}", std::process::id())); '
         'let _ = std::fs::remove_file(&path); '
         'superloop_test_support::publish_new(&path, b"fixture", 0o700).unwrap(); '
         'assert_eq!(std::fs::read(&path).unwrap(), b"fixture"); '
         'std::fs::remove_file(path).unwrap(); } }\n'),
    )
    for toolchain in ('stable', '1.90.0'):
        for name, dependency_kind, rust_source in consumers:
            with battery('shared-' + name + '-' + toolchain):
                git_consumer(proof, first, name, dependency_kind, rust_source, toolchain)
    with battery('shared-nightly-floors'):
        toolchain_workspace(proof, first, 'nightly', None)


test_version_patterns()

if args.battery == 'archive':
    with tempfile.TemporaryDirectory(prefix='pack-consumer-') as temporary:
        proof = Path(temporary)
        archive_before = sample('archive', 'start')
        source = proof / 'source'
        source.mkdir()
        for name in ['superloop-cli-common']:
            shutil.copytree(args.root / 'packages' / name, source / 'packages' / name)
        manifest = (args.root / 'Cargo.toml').read_text()
        start = manifest.index('members = [')
        end = manifest.index(']', start) + 1
        manifest = manifest[:start] + 'members = ["packages/superloop-cli-common"]' + manifest[end:]
        (source / 'Cargo.toml').write_text(manifest)
        shutil.copyfile(args.root / 'Cargo.lock', source / 'Cargo.lock')
        (source / 'public-set.toml').write_text(textwrap.dedent('''\
            namespace = "org.superloop-tools.public-set"
            version = [1, 0, 0]
            [include]
            rows = [{ pattern = "Cargo.*" }, { pattern = "packages/" }, { pattern = "public-set.toml" }]
            [exclude]
            rows = [{ pattern = ".linter/", reason = "Fixture policy declarations." }]
            [reserved]
            rows = [{ pattern = "docs/public-pack-provenance.toml", reason = "Generated archive provenance." }]
            [public]
            name = "fixture-repository"
            readme = "README.md"
            licence_code = "LICENSE-CODE"
            licence_docs = "LICENSE-DOCS"
            '''))
        declaration = source / '.linter'
        declaration.mkdir()
        bodies = {
            'owners': 'root_owner = "PROJECTA"\nowners = ["PROJECTA"]\npartitions = [{ name = "fixture", owner = "PROJECTA", pattern = "*VCHAR" }]\nmay_cite = []\n',
            'environments': 'environments = []\n',
            'policies': '''policies = [
  { owner = "PROJECTA", policy = "public-pack.values-absent" },
  { owner = "PROJECTA", policy = "labels.mints-well-formed" },
  { owner = "PROJECTA", policy = "labels.mints-kind-conform" },
  { owner = "PROJECTA", policy = "labels.mints-unique" },
  { owner = "PROJECTA", policy = "labels.citations-local-resolve" },
  { owner = "PROJECTA", policy = "labels.citations-import-form" },
  { owner = "PROJECTA", policy = "labels.citations-imported-resolve" },
  { owner = "PROJECTA", policy = "labels.citations-layer-conform" },
  { owner = "PROJECTA", policy = "labels.generated-regions-conform" },
  { owner = "PROJECTA", policy = "owners.reach-conform" },
]
''',
            'lists': '''[PROJECTA."public-pack.values-absent"]
path_counts = []
[PROJECTA."labels.mints-well-formed"]
allowances = []
[PROJECTA."labels.mints-kind-conform"]
allowances = []
[PROJECTA."labels.mints-unique"]
allowances = []
[PROJECTA."labels.citations-local-resolve"]
allowances = []
[PROJECTA."labels.citations-import-form"]
allowances = []
[PROJECTA."labels.citations-imported-resolve"]
allowances = []
[PROJECTA."labels.citations-layer-conform"]
allowances = []
[PROJECTA."labels.generated-regions-conform"]
allowances = []
[PROJECTA."owners.reach-conform"]
allowances = []
''',
            'shape': 'universe = "git-tracked"\nignore = []\n',
            'policy-public-pack-values': '[owners.PROJECTA]\nsurface = "*VCHAR"\nvalues = "local/burn-register.toml"\nexclude = \'%s"local" [ "/" *VCHAR ]\'\n',
        }
        for name, body in bodies.items():
            namespace = ('class.linter.policy.public-pack.values-absent' if name.startswith('policy-')
                         else ('class.linter.' if name == 'lists' else 'org.example.linter.') + name)
            (declaration / (name + '.toml')).write_text('namespace = ' + json.dumps(namespace) + '\nversion = [1, 0, 0]\n' + body)
        burn = proof / 'burn.toml'
        burn.write_text('values = [{ value = "fixture-private-absent-value", match = "substring" }]\n')
        run(['git', 'init', '-q'], source)
        run(['git', 'add', '-A'], source)
        run(['git', '-c', 'commit.gpgsign=false', '-c', 'user.name=Fixture', '-c',
             'user.email=fixture@example.invalid', 'commit', '-qm', 'consumer source'], source)
        run(['git', '-c', 'tag.gpgsign=false', 'tag', 'fixture-release'], source)
        run([args.linter, "check", "--root", str(source), "--public-pack", "--burn-input", str(burn)], source)
        archive = proof / 'source.zip'
        run([args.pack, 'build', '--tag', 'fixture-release', '--out', str(archive),
             '--burn-register', str(burn), '--linter-version', 'fixture'], source)
        stage = proof / 'stage'
        stage.mkdir()
        missing_tools = proof / 'missing-tools'
        missing_tools.mkdir()
        environment = dict(os.environ, PATH=str(missing_tools))
        before = time.monotonic()
        refused = subprocess.run(
            [args.pack, 'stage-verify', '--pack', str(archive), '--burn-register', str(burn),
             '--linter', args.linter, '--staging', str(stage)],
            cwd=source, env=environment, capture_output=True, text=True)
        print(json.dumps({'probe': 'missing-unzip', 'status': refused.returncode,
                          'wall': time.monotonic() - before}), flush=True)
        print(refused.stdout, end='', flush=True)
        assert refused.returncode == 5, refused.stdout + refused.stderr
        assert 'reason=unzip_unavailable' in refused.stdout, refused.stdout
        assert 'check name=archive_members outcome=passed' in refused.stdout, refused.stdout
        assert 'check name=extraction outcome=refused' in refused.stdout, refused.stdout
        assert 'check name=manifest outcome=skipped' in refused.stdout, refused.stdout
        assert not list(stage.iterdir()), 'missing unzip must leave staging empty'
        run([args.pack, 'stage-verify', '--pack', str(archive), '--burn-register', str(burn),
             '--linter', args.linter, '--staging', str(stage)], source)
        assert (stage / 'public-set.toml').is_file()
        assert (stage / 'docs/public-pack-provenance.toml').is_file()
        product = proof / 'product'
        (product / 'src').mkdir(parents=True)
        dependencies = ''
        for name in ['superloop-cli-common']:
            library = next(stage.rglob(name + '/Cargo.toml')).parent
            dependencies += name + ' = { path = ' + json.dumps(str(library)) + ' }\n'
        (product / 'Cargo.toml').write_text('[package]\nname="consumer"\nversion="0.1.0"\nedition="2024"\n[dependencies]\n' + dependencies)
        (product / 'src/main.rs').write_text('fn main() { let _ = superloop_cli_common::host_priority::MARKER_ENV; }\n')
        shutil.copyfile(args.lock, product / 'Cargo.lock')
        environment = os.environ.copy()
        environment['CARGO_HOME'] = environment.get('CARGO_HOME', str(Path.home() / '.cargo'))
        environment.pop('HOME', None)
        record_toolchain('installation', product, environment, channel='installed')
        run([args.cargo, 'build', '--offline'], product, environment)
        report_battery('archive', archive_before)

if args.battery == 'shared':
    with tempfile.TemporaryDirectory(prefix='pack-shared-consumer-') as temporary:
        shared_acceptance(Path(temporary))
