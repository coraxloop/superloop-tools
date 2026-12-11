"""Verify the source archive and independently consume a scoped shared cut."""
import argparse
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import resource
import shutil
import subprocess
import tempfile
import time
import tomllib

parser = argparse.ArgumentParser()
parser.add_argument('--root', required=True, type=Path)
parser.add_argument('--pack', required=True)
parser.add_argument('--linter', required=True)
parser.add_argument('--cargo', required=True)
parser.add_argument('--lock', required=True, type=Path)
parser.add_argument('--shared-manifest', required=True)
args = parser.parse_args()
args.pack = str(Path(args.pack).resolve())
args.linter = str(Path(args.linter).resolve())
args.rustc = str(Path(args.cargo).absolute().with_name('rustc'))


def run(argv, cwd, env=None):
    argv = [str(value) for value in argv]
    started = time.monotonic()
    result = subprocess.run(argv, cwd=cwd, env=env, capture_output=True, text=True)
    print(json.dumps({'argv': argv, 'status': result.returncode,
                      'wall': time.monotonic() - started}), flush=True)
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


SHARED_MANIFEST = '''namespace = "org.superloop-tools.public-set"
version = [1, 0, 0]
[scope]
packages = ["packages/superloop-execwrap", "packages/superloop-test-support"]
inputs = ["public-set.shared.toml", "docs/shared.md", "CHANGELOG.md", "LICENSE-CODE", "LICENSE-DOCS", "rust-toolchain.toml", ".gitignore", ".linter/owners.toml", ".linter/environments.toml", ".linter/policies.toml", ".linter/lists.toml", ".linter/shape.toml"]
[[relocations]]
source = "public-set.shared.toml"
destination = "public-set.toml"
[[relocations]]
source = "docs/shared.md"
destination = "README.md"
[[include.rows]]
pattern = "packages/superloop-execwrap/Cargo.toml"
[[include.rows]]
pattern = "packages/superloop-execwrap/README.md"
[[include.rows]]
pattern = "packages/superloop-execwrap/src/"
[[include.rows]]
pattern = "packages/superloop-execwrap/tests/"
[[exclude.rows]]
pattern = "packages/superloop-execwrap/meson.build"
reason = "Meson belongs to the tools build"
[[include.rows]]
pattern = "packages/superloop-test-support/Cargo.toml"
[[include.rows]]
pattern = "packages/superloop-test-support/README.md"
[[include.rows]]
pattern = "packages/superloop-test-support/src/"
[[exclude.rows]]
pattern = "packages/superloop-test-support/meson.build"
reason = "Meson belongs to the tools build"
[public]
name = "shared-fixture"
readme = "README.md"
licence_code = "LICENSE-CODE"
licence_docs = "LICENSE-DOCS"
'''
SHARED_PACKAGES = ('superloop-execwrap', 'superloop-test-support')


def shared_source(proof, declarations):
    source = proof / 'shared-source'
    (source / 'docs').mkdir(parents=True)
    (source / 'docs/shared.md').write_text('# Shared projection fixture\n')
    for package in (*SHARED_PACKAGES, 'superloop-cli-common'):
        shutil.copytree(args.root / 'packages' / package,
                        source / 'packages' / package, symlinks=True)
    for name in ('Cargo.toml', 'LICENSE-CODE', 'LICENSE-DOCS',
                 'rust-toolchain.toml', '.gitignore'):
        shutil.copy2(args.root / name, source / name)
    (source / 'CHANGELOG.md').write_text('# Changelog\n\n## [Unreleased]\n')
    shutil.copy2(args.lock, source / 'Cargo.lock')
    shutil.copytree(declarations, source / '.linter')
    (source / '.linter/policy-public-pack-values.toml').unlink()
    (source / '.linter/policies.toml').write_text(
        'namespace = "org.example.linter.policies"\nversion = [1, 0, 0]\n'
        'policies = [{ owner = "PROJECTA", policy = "labels.mints-well-formed" }]\n')
    (source / '.linter/lists.toml').write_text(
        'namespace = "class.linter.lists"\nversion = [1, 0, 0]\n'
        '[PROJECTA."labels.mints-well-formed"]\nallowances = []\n')
    assert args.shared_manifest == 'public-set.shared.toml', args.shared_manifest
    (source / args.shared_manifest).write_text(SHARED_MANIFEST)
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
    source_paths = set(run(['git', 'ls-tree', '-r', '--name-only', 'HEAD', '--',
                            'packages'], source).splitlines())
    expected = {path for path in source_paths if
                path.startswith(tuple('packages/' + name + '/' for name in SHARED_PACKAGES))
                and not path.endswith('/meson.build')}
    actual = set(run(['git', 'ls-tree', '-r', '--name-only', 'HEAD', '--',
                      'packages'], published).splitlines())
    assert actual == expected, {'missing': sorted(expected - actual),
                                'unexpected': sorted(actual - expected)}
    for path in sorted(expected):
        assert run(['git', 'ls-tree', 'HEAD', '--', path], source) == run(
            ['git', 'ls-tree', 'HEAD', '--', path], published), path
    assert not (published / 'Cargo.lock').exists()
    assert not (published / 'packages/superloop-cli-common').exists()
    manifest = tomllib.loads((published / 'Cargo.toml').read_text())
    assert manifest['workspace']['members'] == sorted(
        'packages/' + name for name in SHARED_PACKAGES)
    assert set(manifest['workspace']['dependencies']) == {
        'textwrap', 'thiserror', 'tracing', 'tempfile'}
    assert (published / 'docs/shared-library-provenance.toml').is_file()
    assert (published / 'public-set.toml').is_file()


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


def record_toolchain(name, cwd, environment):
    rustc = run([args.rustc, '--version'], cwd, environment).strip()
    cargo = run([args.cargo, '--version'], cwd, environment).strip()
    channel = 'nightly' if name == 'nightly' else 'stable'
    assert rustc.startswith('rustc ') and (
        ('-nightly ' in rustc) == (channel == 'nightly')), (name, rustc)
    assert cargo.startswith('cargo ') and (
        ('-nightly ' in cargo) == (channel == 'nightly')), (name, cargo)
    print(json.dumps({'toolchain_leg': name, 'channel': channel,
                      'rustc': rustc, 'cargo': cargo}), flush=True)


def toolchain_workspace(proof, published, toolchain):
    workspace = proof / ('workspace-' + toolchain)
    run(['git', 'clone', '--no-hardlinks', '-q', published, workspace], proof)
    assert not (workspace / 'Cargo.lock').exists()
    environment = os.environ.copy()
    environment['RUSTUP_TOOLCHAIN'] = toolchain
    environment.pop('CARGO_TARGET_DIR', None)
    record_toolchain(toolchain, workspace, environment)
    print(f'CARGO_SOURCE {toolchain} registry=local-cache mode=offline '
          'git=none', flush=True)
    run([args.cargo, 'generate-lockfile', '--offline'], workspace, environment)
    lock = (workspace / 'Cargo.lock').read_bytes()
    print(json.dumps({'toolchain': toolchain,
                      'resolution_sha256': hashlib.sha256(lock).hexdigest(),
                      'resolved_packages': len(tomllib.loads(lock.decode())['package'])}), flush=True)
    run([args.cargo, 'build', '--all-targets', '--locked', '--offline'], workspace, environment)
    run([args.cargo, 'test', '--locked', '--no-fail-fast', '--offline'], workspace, environment)


def git_consumer(proof, published, name, dependency_kind, rust_source):
    project = proof / name
    (project / 'src').mkdir(parents=True)
    commit = run(['git', 'rev-parse', 'HEAD'], published).strip()
    dependency = ('superloop-execwrap' if name == 'execwrap-consumer'
                  else 'superloop-test-support')
    (project / 'Cargo.toml').write_text(
        '[package]\nname = ' + json.dumps(name) + '\nversion = "0.1.0"\n'
        'edition = "2024"\n[workspace]\nresolver = "3"\n[' + dependency_kind + ']\n'
        + dependency + ' = { git = ' + json.dumps(published.resolve().as_uri())
        + ', rev = ' + json.dumps(commit) + ' }\n')
    (project / 'src' / ('main.rs' if name == 'execwrap-consumer' else 'lib.rs')).write_text(rust_source)
    environment = os.environ.copy()
    environment['RUSTUP_TOOLCHAIN'] = 'stable'
    environment.pop('CARGO_TARGET_DIR', None)
    record_toolchain(name, project, environment)
    print(f'CARGO_SOURCE {name} registry=reachable-index mode=online '
          'git=file-url', flush=True)
    run([args.cargo, 'generate-lockfile'], project, environment)
    lock = (project / 'Cargo.lock').read_bytes()
    print(json.dumps({'consumer': name, 'rev': commit,
                      'resolution_sha256': hashlib.sha256(lock).hexdigest(),
                      'resolved_packages': len(tomllib.loads(lock.decode())['package'])}), flush=True)
    run([args.cargo, 'test', '--locked', '--no-fail-fast'], project, environment)


def shared_acceptance(proof, declarations):
    with battery('shared-cut-and-fidelity'):
        source, tag = shared_source(proof, declarations)
        first, second = proof / 'shared-first', proof / 'shared-second'
        run(cut_shared(source, tag, first), source)
        run(cut_shared(source, tag, second), source)
        assert run(['git', 'rev-parse', 'HEAD^{tree}'], first) == run(
            ['git', 'rev-parse', 'HEAD^{tree}'], second)
        assert_shared_fidelity(source, first)
    with battery('shared-refusals'):
        shared_refusals(proof, source, tag, first)
    with battery('shared-emitted-linter'):
        run([args.linter, 'check', '--root', first], first)
    for toolchain in ('nightly', 'stable'):
        with battery('shared-' + toolchain + '-workspace'):
            toolchain_workspace(proof, first, toolchain)
    with battery('shared-execwrap-git-consumer'):
        git_consumer(proof, first, 'execwrap-consumer', 'dependencies',
                     'fn main() { let _ = superloop_execwrap::Stream::Stdout; }\n')
    with battery('shared-test-support-git-consumer'):
        git_consumer(proof, first, 'test-support-consumer', 'dev-dependencies',
                     '#[cfg(test)] mod tests { #[test] fn publish() { '
                     'let path = std::env::temp_dir().join(format!("shared-test-{}", std::process::id())); '
                     'let _ = std::fs::remove_file(&path); '
                     'superloop_test_support::publish_new(&path, b"fixture", 0o700).unwrap(); '
                     'assert_eq!(std::fs::read(&path).unwrap(), b"fixture"); '
                     'std::fs::remove_file(path).unwrap(); } }\n')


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
    (source / 'public-set.toml').write_text('''namespace = "org.superloop-tools.public-set"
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
''')
    declaration = source / '.linter'
    declaration.mkdir()
    bodies = {
        'owners': 'root_owner = "PROJECTA"\nowners = ["PROJECTA"]\npartitions = [{ name = "fixture", owner = "PROJECTA", pattern = "*VCHAR" }]\nmay_cite = []\n',
        'environments': 'environments = []\n',
        'policies': 'policies = [{ owner = "PROJECTA", policy = "public-pack.values-absent" }, { owner = "PROJECTA", policy = "labels.mints-well-formed" }]\n',
        'lists': '[PROJECTA."public-pack.values-absent"]\npath_counts = []\n[PROJECTA."labels.mints-well-formed"]\nallowances = []\n',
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
    (product / 'src/main.rs').write_text('fn main() { let _ = superloop_cli_common::CommandExit::Success; }\n')
    shutil.copyfile(args.lock, product / 'Cargo.lock')
    environment = os.environ.copy()
    environment['CARGO_HOME'] = environment.get('CARGO_HOME', str(Path.home() / '.cargo'))
    environment.pop('HOME', None)
    run([args.cargo, 'build', '--offline'], product, environment)
    report_battery('archive', archive_before)
    shared_acceptance(proof, declaration)
