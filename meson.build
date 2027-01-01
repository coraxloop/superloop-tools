# The binary staging target collects its dependencies with dict.values(), new in Meson 1.10.
project('superloop-tools', version: '0.38.1', meson_version: '>=1.10.0')

# Cargo builds the workspace once. Meson stages each program with its build record.
programs = {
  'bin': [
    'superloop', 'superloop-capture-admit', 'superloop-chat-export', 'superloop-claude-desktop',
    'superloop-correspondence', 'superloop-credential-custody', 'superloop-gate-submit',
    'superloop-install', 'superloop-lane', 'superloop-node-status', 'superloop-pack',
    'superloop-runtime', 'superloop-steward', 'superloop-mail',
  ],
  'libexec': [
    'build-sync', 'gateway-service', 'worker-run', 'account', 'vendor-proxy', 'door-ssh',
    'door-service', 'superloop-lane-node-exec',
  ],
  'libexec-harness': [
    'permission-triage-assemble', 'permission-triage-topology', 'requests-helper',
  ],
  'hooks': [
    'superloop-antigravity-hook', 'superloop-claude-hook', 'permission-triage-hook',
  ],
  'build': [
    'superloop-run-report', 'credential-fixture',
  ],
}

# Installed name to package and, when different, Cargo binary.
program_owners = {
  'gateway-service': ['lane-gateway'],
  'permission-triage-assemble': ['permission-triage'],
  'permission-triage-topology': ['permission-triage'],
  'permission-triage-hook': ['permission-triage'],
  'requests-helper': ['permission-triage'],
  'worker-run': ['run-worker'],
  'account': ['staff-provision'],
  'credential-fixture': ['superloop-credential-custody'],
  'vendor-proxy': ['superloop-lane', 'superloop-lane-vendor-proxy'],
  'door-ssh': ['superloop-lane', 'superloop-lane-door-ssh'],
  'door-service': ['superloop-lane', 'superloop-lane-door-service'],
  'superloop-lane-node-exec': ['superloop-lane'],
  'superloop-mail': ['superloop'],
}

git = find_program('git')
release_tag = get_option('release_tag')
release_commit = ''
if release_tag != ''
  tag_lines = run_command(git, '-C', meson.project_source_root(), 'show-ref', '--verify', '-d', 'refs/tags/' + release_tag, check: true).stdout().strip().split('\n')
  tagged = tag_lines[tag_lines.length() - 1].split(' ')[0]
  release_commit = run_command(git, '-C', meson.project_source_root(), 'rev-parse', 'HEAD', check: true).stdout().strip()
  dirty = run_command(git, '-C', meson.project_source_root(), 'status', '--porcelain', '--untracked-files=all', check: true).stdout().strip()
  assert(tagged == release_commit and dirty == '', 'release_tag must name the clean checkout HEAD')
endif

cargo = find_program('cargo')
cargo_fmt = find_program('cargo-fmt')
bash = find_program('bash')
python = find_program('python3')
meson_program = find_program('meson')
fs = import('fs')
domain = get_option('domain')

if not fs.is_file('Cargo.lock')
  error('Missing Cargo.lock. Run python3 packages/build-sync/workspace.py resolve . in the workspace root with Cargo 1.100 or later and cargo-deny. For older Cargo, copy in a lock made and checked with current Cargo.')
endif
workspace_lock = files('Cargo.lock')
resolution = fs.hash('Cargo.lock', 'sha256')
linter_selection = run_command(python, '-c', '''
import pathlib, sys, tomllib
with open(sys.argv[1], 'rb') as source:
    dependencies = tomllib.load(source)['workspace']['dependencies']
dependency = dependencies['superloop-publication-profile']
revision = dependency['rev']
assert len(revision) == 40 and all(c in '0123456789abcdef' for c in revision), 'select a full linter commit'
assert all(item.get('rev') == revision for item in dependencies.values() if isinstance(item, dict) and item.get('git') == dependency['git']), 'all linter repository dependencies must select the same commit'
with open(sys.argv[2], 'rb') as source:
    packages = tomllib.load(source)['package']
prefix = 'git+' + dependency['git'] + '?rev=' + revision + '#'
matches = [package['source'] for package in packages if package['name'] == 'superloop-publication-profile' and package.get('source', '').startswith(prefix)]
assert matches == [prefix + revision], 'the linter revision must resolve once to the reviewed commit'
repository_sources = [package['source'] for package in packages if package.get('source', '').startswith('git+' + dependency['git'])]
assert repository_sources and all(source == prefix + revision for source in repository_sources), 'linter repository lock sources must all name the selected commit'
print(revision)
''', meson.project_source_root() / 'Cargo.toml', meson.project_source_root() / 'Cargo.lock', check: true).stdout().strip()
linter_binary = run_command(python, '-c', 'import os; print(os.environ.get("SUPERLOOP_LINTER_BINARY", ""))', check: true).stdout().strip()
assert(linter_binary != '', 'set SUPERLOOP_LINTER_BINARY to the checker built from the pinned linter repository')
pinned_linter = find_program(linter_binary)
linter_identity = run_command(pinned_linter, '--version', check: true).stderr()
run_command(python, '-c', '''
import json, sys
report = json.loads(sys.argv[1])
identity = report['identity']
assert identity['repository'] == 'superloop-lint'
assert identity['source_state'] == 'release', 'build the checker from a signed release'
assert identity['source_commit'] == sys.argv[2], 'checker source commit differs from the locked revision'
''', linter_identity, linter_selection, check: true)

# Classify the index once. Every downstream file list uses this same inventory;
# missing tracked inputs still fail files(), including source-only inputs.
publication = run_command(python, '-c', '''
import os, pathlib, re, subprocess, sys, tomllib
root = pathlib.Path(sys.argv[1])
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
    encoded = path.encode()
    classes = [kind for kind, pattern, prefix in selectors if (path.startswith(pattern) if prefix else pattern.fullmatch(encoded) is not None)]
    if len(classes) != 1:
        sys.exit('public-set classification must resolve once: ' + path)
    print(classes[0] + ':' + path)
''', meson.project_source_root(), check: true).stdout().strip().split('\n')
source_paths = []
public_paths = []
foreach entry : publication
  parts = entry.split(':')
  source_paths += parts[1]
  if parts[0] == 'include'
    public_paths += parts[1]
  endif
endforeach

root_manifest = meson.project_source_root() / 'Cargo.toml'

tools_source_commit = get_option('tools_source_commit')
if tools_source_commit == ''
  if not fs.exists(meson.project_source_root() / '.git')
    error('set -Dtools_source_commit to the reviewed source commit when building without Git history')
  endif
  tools_source_commit = run_command(git, '-C', meson.project_source_root(), 'rev-parse', 'HEAD', check: true).stdout().strip()
endif
build_identity_args = ['--source-root', meson.project_source_root(), '--source-repository', meson.project_name(), '--source-commit', tools_source_commit]

# One compile environment for every deployed binary; staging never invokes Cargo.
workspace_builder = files('packages/build-sync/workspace.py')
# A new checkout commit changes the embedded version even when Rust sources are identical.
if fs.exists(meson.project_source_root() / '.git')
  source_head = run_command(git, '-C', meson.project_source_root(), 'rev-parse', '--path-format=absolute', '--git-path', 'HEAD', check: true).stdout().strip()
  configure_file(input: source_head, output: 'workspace-source-head', copy: true)
  source_ref = run_command(git, '-C', meson.project_source_root(), 'symbolic-ref', '-q', 'HEAD', check: false)
  if source_ref.returncode() == 0
    source_ref_path = run_command(git, '-C', meson.project_source_root(), 'rev-parse', '--path-format=absolute', '--git-path', source_ref.stdout().strip(), check: true).stdout().strip()
    if fs.exists(source_ref_path)
      configure_file(input: source_ref_path, output: 'workspace-source-ref', copy: true)
    endif
  endif
endif
# Defines staged: installed name to program and build record.
subdir('programs')

excluded_pattern = '(^|/)meson[.](build|options)$|^packages/[^/]+/(src/)?tests/(driver_(claude|codex|follow|status)/)?(fixtures|topology)/(.*/)?([^./]+|[^/]*[.]([^mrt./][^./]*|m|m[^d./][^./]*|md[^./]+|r|r[^s./][^./]*|rs[^./]+|t|t[^o./][^./]*|to|to[^m./][^./]*|tom|tom[^l./][^./]*|toml[^./]+))$'

excluded_paths = [
  'packages/superloop-install/tests/fixtures/maps/charter.toml',
  'packages/superloop-install/tests/fixtures/maps/copy.toml',
  'packages/superloop-install/tests/fixtures/maps/render.toml',
  'packages/superloop-install/tests/fixtures/registry.toml',
]

prose_files = []
package_documents = []
rust_files = []
declaration_files = []
install_inputs = []
foreach path : source_paths
  if path.endswith('/meson.build') or path in ['meson.build', 'meson.options']
    continue
  endif
  if path.endswith('.rs')
    rust_files += files(path)
  elif path.endswith('.md')
    prose_files += files(path)
    if path.startswith('packages/') and path != 'packages/README.md'
      package_documents += files(path)
    endif
  elif path.endswith('.toml')
    if path not in excluded_paths
      declaration_files += files(path)
    endif
  elif path.startswith('.linter/') or path.startswith('docs/shared/') or not path.contains('/')
    declaration_files += files(path)
  elif path.startswith('packages/')
    # Untyped fixtures are covered by the census pattern.
    if path.contains('/tests/fixtures/') or path.contains('/tests/topology/')
      continue
    endif
    if path.contains('/tests/driver_') and path.contains('/fixtures/')
      continue
    endif

    # Keep launch and node probes with the test inputs.
    probe = path.contains('/src/launch/') or path.contains('/src/door/compute_') or path.contains('/src/door/retire_')
    source = path.endswith('/gate.py') or (path.contains('/src/') and path.endswith('.py'))
    support = path.contains('/tests/support/') or path.contains('/tests/claude_pool_')
    if (source or support) and not probe
      declaration_files += files(path)
    elif path != 'packages/build-sync/workspace.py'
      install_inputs += files(path)
    endif
  elif path.startswith('ci/') or path == 'tests/meson-paths.in'
    declaration_files += files(path)
  endif
endforeach

subdir('docs')
foreach document : docs_prose
  relative = fs.relative_to(document, meson.project_source_root())
  if public_paths.contains(relative)
    install_data(document, install_dir: get_option('datadir') / 'superloop-tools' / fs.parent(relative))
  endif
endforeach

subdir('tests')
install_inputs += harnesses
install_inputs += version_smoke_checker

subdir('infra')
install_inputs += infra_kits

foreach path : source_paths
  parts = path.split('/')
  if parts.length() == 3 and parts[0] == 'packages' and parts[2] == 'meson.build'
    subdir('packages' / parts[1])
  endif
endforeach

install_inputs += files('programs/installed.txt')
declared_files = prose_files + rust_files + declaration_files + install_inputs + workspace_builder

declared_paths = []
foreach subject : declared_files
  declared_paths += fs.relative_to(subject, meson.project_source_root())
endforeach
declared_configuration = configuration_data()
declared_configuration.set('PATHS', '\n'.join(declared_paths))
excluded_configuration = configuration_data()
excluded_configuration.set('PATHS', '\n'.join(excluded_paths))
declared_list = configure_file(input: 'tests/meson-paths.in', output: 'declared-paths.txt', configuration: declared_configuration)
excluded_list = configure_file(input: 'tests/meson-paths.in', output: 'excluded-paths.txt', configuration: excluded_configuration)

linter_check = custom_target(
  'linter-check',
  input: prose_files + rust_files + declaration_files + install_inputs,
  output: ['linter-check.stamp', 'linter-check.json'],
  command: [pinned_linter, 'check', '--root', meson.project_source_root(), '--write-report', '@OUTPUT1@', '--write-stamp', '@OUTPUT0@'],
  build_by_default: true,
)
linter_project = custom_target(
  'linter-project',
  input: rust_files + package_documents + declaration_files,
  output: ['linter-project.stamp', 'linter-project.json'],
  command: [pinned_linter, 'project', '--root', meson.project_source_root(), '--write-report', '@OUTPUT1@', '--write-stamp', '@OUTPUT0@'],
  build_by_default: true,
)
linter_fmt = custom_target(
  'linter-fmt',
  input: prose_files,
  output: ['linter-fmt.stamp', 'linter-fmt.json'],
  command: [pinned_linter, 'fmt', '--check'] + prose_files + ['--write-report', '@OUTPUT1@', '--write-stamp', '@OUTPUT0@'],
  build_by_default: true,
)
meson_census = custom_target(
  'census',
  input: [declared_list, excluded_list],
  output: ['census.stamp', 'census.json'],
  command: [pinned_linter, 'census', '--root', meson.project_source_root(), '--declared', declared_list, '--excluded', excluded_list, '--pattern', excluded_pattern, '--write-report', '@OUTPUT1@', '--write-stamp', '@OUTPUT0@'],
  build_always_stale: true,
  build_by_default: true,
)

run_target('linter-project-write', command: [pinned_linter, 'project', '--root', meson.project_source_root(), '--write'])
run_target('linter-fmt-write', command: [pinned_linter, 'fmt'] + prose_files)

foreach name, stamp : {'linter-check': linter_check, 'linter-project': linter_project, 'linter-fmt': linter_fmt, 'census': meson_census}
  # These bounds end hangs rather than deciding a check under gate load.
  # Parallel work can exceed the observed 40.6-second check wall.
  test(name, find_program('env'), args: [workspace_sync, '--probe', stamp[0]], depends: [stamp, workspace_build], suite: 'lint', workdir: meson.project_source_root(), timeout: 1800)
endforeach

syntax_scripts = harnesses + infra_shell_scripts
test('slow-route-transfer', cargo,
  args: ['test', '--profile', 'gate', '--locked', '-p', 'superloop-lane', '--lib', 'door::transport::tests::route_tests::door_upload_large_mirror_through_route', '--', '--ignored', '--exact'],
  suite: 'slow', workdir: meson.project_source_root(), timeout: 1800)

foreach script : syntax_scripts
  relative = fs.relative_to(script, meson.project_source_root())
  test('syntax-' + relative.replace('/', '-').replace('.', '-'), bash, args: ['-n', script], suite: 'lint', timeout: 120)
endforeach

server_kit_test_env = [
  'SIGNIN_TEST_BINARY=' + staged['superloop-lane'][0].full_path(),
  'SUPERLOOP_TEST_BINARY=' + staged['superloop'][0].full_path(),
  'RUNTIME_TEST_BINARY=' + staged['superloop-runtime'][0].full_path(),
  'STEWARD_TEST_EXPORTER=' + meson.project_build_root() / 'versioned-infra-steward-transcript-export',
  'STEWARD_TEST_RUNNER=' + meson.project_build_root() / 'versioned-infra-steward-steward-runner',
  'GATEWAY_RUNNER_TEST_BINARY=' + meson.project_build_root() / 'versioned-libexec-gateway-runner',
  'STEWARD_TEST_APPEND=' + meson.project_build_root() / 'versioned-infra-steward-steward-spool-append',
  'STEWARD_TEST_SERVICE=' + meson.project_build_root() / 'superloop-steward.service',
  'STEWARD_TEST_TIMER=' + meson.project_build_root() / 'superloop-steward.timer',
  'CORRESPONDENCE_TEST_SCAN=' + meson.project_build_root() / 'versioned-infra-correspondence-watch-correspondence-scan',
  'TARGET_CLEAN_TEST_BINARY=' + meson.project_build_root() / 'versioned-infra-cargo-clean-target-clean',
  'SERVER_KIT_PRIVATE_DIR=' + get_option('prefix') / get_option('libexecdir') / 'superloop',
]

foreach script : harness_runs
  relative = fs.relative_to(script, meson.project_source_root())
  test('release-harness-' + relative.replace('/', '-').replace('.', '-'), bash,
    args: [script], env: server_kit_test_env + ['CORRESPONDENCE_TEST_BINARY=' + staged['superloop-correspondence'][0].full_path(), 'STEWARD_TEST_BINARY=' + staged['superloop-steward'][0].full_path()], depends: [staged['superloop-correspondence'], staged['superloop-steward'], staged['superloop-runtime'], staged['superloop'], staged['superloop-lane']], suite: 'release', workdir: meson.project_source_root(), timeout: 900)
endforeach

test('release-linter-check', pinned_linter, args: ['check', '--root', meson.project_source_root()], suite: 'release', timeout: 900)
test('release-python-docstring-carrier', python,
  args: ['-I', '-B', '-m', 'unittest', 'discover', '-s', meson.project_source_root() / 'ci', '-p', 'test_docstring_carrier.py'],
  suite: 'release', timeout: 900)
test('release-census', pinned_linter, args: ['census', '--root', meson.project_source_root(), '--declared', declared_list, '--excluded', excluded_list, '--pattern', excluded_pattern], suite: 'release', timeout: 900)
foreach name, synced : staged
  class = program_classes[name]
  version_args = [
    version_smoke_checker[0], '--manifest', program_manifests[name], '--installed-name', name,
    '--binary', synced[0], '--record', synced[1], '--record-commit', tools_source_commit,
    '--repository', meson.project_name(),
  ]
  if name == 'superloop-lane'
    version_args += ['--commit', tools_source_commit]
  endif
  test('version-' + class + '-' + name, python, args: version_args, depends: synced, suite: 'release', timeout: 900)
endforeach

steward_projects_root = get_option('steward_projects_root')
assert(not get_option('server_kits') or steward_projects_root != '', 'server_kits requires -Dsteward_projects_root=PATH')
if steward_projects_root != ''
  assert(steward_projects_root.startswith('/') and steward_projects_root != '/', 'steward_projects_root must be an absolute projects directory, not /')
  assert(not steward_projects_root.contains('\n') and not steward_projects_root.contains('\r'), 'steward_projects_root must be a single line')
endif
# Escape the configured path for the exporter's double-quoted shell literal.
steward_projects_root_shell = steward_projects_root.replace('\\', '\\\\').replace('"', '\\"').replace('$', '\\$').replace('`', '\\`')

# The installed identity names the build record. A package supplies the version
# unless the script has its own release. An empty tag means build only.
scripts = {
  'libexec/gateway-runner': {'package': 'lane-gateway', 'release_group': 'lane-gateway', 'source': 'packages/lane-gateway/gateway-runner', 'tag': 'runtime'},
  'infra/steward/transcript-export': {'package': 'superloop-steward', 'release_group': 'steward', 'tag': 'server-steward'},
  'infra/cargo-clean/target-clean': {'package': 'cargo-clean', 'release_group': 'cargo-clean', 'version': '0.1.0', 'tag': 'server-target-clean'},
  'infra/correspondence-watch/correspondence-scan': {'package': 'superloop-correspondence', 'release_group': 'correspondence', 'tag': 'server-correspondence'},
  'infra/steward/steward-runner': {'package': 'superloop-steward', 'release_group': 'steward', 'tag': 'server-steward'},
  'infra/steward/steward-spool-append': {'package': 'superloop-steward', 'release_group': 'steward', 'tag': 'server-steward'},
  'infra/gate/run-slot.sh': {'package': 'gate-slot', 'release_group': 'gate-slot', 'version': '0.1.0'},
}
script_records = []
foreach identity, script : scripts
  source = script.get('source', identity)
  package = script['package']
  release_group = script['release_group']
  script_version = script.get('version', '')
  tag = script.get('tag', '')
  if script_version == ''
    manifest = files('packages' / package / 'Cargo.toml')
    script_version = run_command(python, '-c', 'import sys,tomllib; v=tomllib.load(open(sys.argv[1], "rb"))["package"]["version"]; print(tomllib.load(open(sys.argv[2], "rb"))["workspace"]["package"]["version"] if v == {"workspace": True} else v)', manifest, root_manifest, check: true).stdout().strip()
  endif
  config = configuration_data()
  config.set('VERSION', script_version)
  config.set('STEWARD_PROJECTS_ROOT', steward_projects_root_shell)
  config.set('CHARTER_FILE', get_option('prefix') / get_option('sysconfdir') / 'steward' / 'charter.md')
  config.set('PRIVATE_DIR', get_option('prefix') / get_option('libexecdir') / 'superloop')
  output_name = 'versioned-' + identity.replace('/', '-')
  program = configure_file(input: source, output: output_name, configuration: config)
  installed = tag == 'runtime' or (tag != '' and get_option('server_kits'))
  record = custom_target('record-' + output_name,
    input: program, output: output_name + '.build.json',
    command: [find_program('env'), staged['build-sync'][0].full_path(), build_identity_args, '--domain', domain, '--record', '@INPUT@',
      '--owner', package, '--release-group', release_group, '--program-version', script_version,
      '--installed-name', fs.name(source), '--producer', meson_program.full_path()],
    depends: staged['build-sync'], build_by_default: true,
    install: installed,
    install_dir: get_option('datadir') / 'superloop' / 'build-records',
    install_tag: tag)
  if installed
    script_records += [record]
    install_data(program, install_dir: get_option('libexecdir') / 'superloop',
      rename: fs.name(source), install_mode: 'rwxr-xr-x', install_tag: tag)
  endif
  test('version-' + source.replace('/', '-'), python,
    args: [version_smoke_checker[0], '--binary', program, '--installed-name', fs.name(source), '--expected-version', script_version, '--release-group', release_group, '--record', record, '--record-commit', tools_source_commit, '--repository', meson.project_name()],
    depends: record, suite: 'release', timeout: 900)
endforeach

server_kit_units = {
  'infra/steward/superloop-steward.service': 'server-steward',
  'infra/steward/superloop-steward.timer': 'server-steward',
  'infra/correspondence-watch/superloop-correspondence-scan.service': 'server-correspondence',
  'infra/correspondence-watch/superloop-correspondence-scan.timer': 'server-correspondence',
  'infra/cargo-clean/superloop-target-clean@.service': 'server-target-clean',
  'infra/cargo-clean/superloop-target-clean@.timer': 'server-target-clean',
}
kit_configuration = configuration_data()
kit_configuration.set('PRIVATE_DIR', get_option('prefix') / get_option('libexecdir') / 'superloop')
foreach source, tag : server_kit_units
  configure_file(input: source, output: fs.name(source), configuration: kit_configuration,
    install: get_option('server_kits'), install_dir: get_option('system_unitdir'), install_tag: tag)
endforeach

if get_option('server_kits')
  install_data('infra/steward/charter.md', install_dir: get_option('sysconfdir') / 'steward', install_tag: 'server-steward')
endif

codex_publish_config = configuration_data()
codex_publish_config.set('BINDIR', get_option('prefix') / get_option('bindir'))
configure_file(input: 'infra/codex-publish/superloop-codex-publish@.service.in',
  output: 'superloop-codex-publish@.service', configuration: codex_publish_config,
  install: true, install_dir: get_option('datadir') / 'superloop-tools' / 'systemd' / 'user', install_tag: 'runtime')
configure_file(input: 'infra/codex-publish/superloop-codex-publish-notice@.service.in',
  output: 'superloop-codex-publish-notice@.service', configuration: codex_publish_config,
  install: true, install_dir: get_option('datadir') / 'superloop-tools' / 'systemd' / 'user', install_tag: 'runtime')
install_data('infra/codex-publish/superloop-codex-publish@.timer',
  install_dir: get_option('datadir') / 'superloop-tools' / 'systemd' / 'user', install_tag: 'runtime')

# Staging targets share one workspace build and retain the declared installed names.
alias_target('binary-syncs', staged.values())

test('cargo-fmt', cargo_fmt, args: ['--all', '--check'], suite: 'cargo', workdir: meson.project_source_root(), timeout: 900, is_parallel: false)
test('cargo-clippy', cargo, args: ['clippy', '--workspace', '--all-targets', '--locked', '--', '-D', 'warnings'], suite: 'cargo', workdir: meson.project_source_root(), timeout: 3600, is_parallel: false)
# The test executables and their fixture programs must share the same Cargo profile.
test_target = run_command(python, '-c', '''
import json, subprocess, sys
print(json.loads(subprocess.check_output([sys.argv[1], 'metadata', '--locked', '--no-deps', '--format-version', '1'], cwd=sys.argv[2]))['target_directory'])
''', cargo, meson.project_source_root(), check: true).stdout().strip()
test_bin = test_target / 'gate'
test('cargo-fixtures', cargo,
  args: ['build', '--profile', 'gate', '--workspace', '--bins', '--locked', '--target-dir', test_target],
  priority: 1, suite: 'cargo', workdir: meson.project_source_root(), timeout: 3600, is_parallel: false)
test('cargo-test', cargo,
  args: ['test', '--profile', 'gate', '--workspace', '--locked', '--no-fail-fast', '--target-dir', test_target],
  env: {
    'SUPERLOOP_TEST_BINARY': test_bin / 'superloop',
    'SUPERLOOP_TEST_CLAUDE_HOOK': test_bin / 'superloop-claude-hook',
    'SUPERLOOP_TEST_ANTIGRAVITY_HOOK': test_bin / 'superloop-antigravity-hook',
    'RUNTIME_TEST_BINARY': test_bin / 'superloop-runtime',
    'STEWARD_TEST_EXPORTER': meson.project_build_root() / 'versioned-infra-steward-transcript-export',
    'PUBLIC_PACK_TEST_LINTER': pinned_linter.full_path(),
    'SUPERLOOP_TEST_REQUESTS_HELPER': test_bin / 'requests-helper',
  },
  depends: [staged['requests-helper'], staged['superloop'], staged['superloop-claude-hook'], staged['superloop-antigravity-hook'], staged['superloop-runtime'], staged['superloop-lane']], suite: 'cargo', workdir: meson.project_source_root(), timeout: 7200, is_parallel: false)

test('release-dependency-audit', cargo,
  args: ['deny', '--locked', '--workspace', 'check', 'advisories', 'sources'],
  suite: 'release', workdir: meson.project_source_root(), timeout: 900)
# The registry adds private links chosen by the deploying site.
if get_option('loop_registry') == ''
  installation_args = [
    'install-list', '--build', meson.project_build_root(), '--root', meson.project_source_root(),
    '--list', meson.project_source_root() / 'programs/installed.txt',
    '--meson', meson_program.full_path(), '--documents', 'docs/spec',
  ]
  run_target('update-installed', command: [staged['build-sync'][0], installation_args, '--write'],
    depends: staged.values() + script_records + [installed_pages])
  test('release-installed-files', staged['build-sync'][0], args: installation_args,
    depends: staged.values() + script_records + [installed_pages], suite: 'release', timeout: 900,
    is_parallel: false)
else
  test('release-installed-files', find_program('sh'), args: ['-c', 'echo "loop_registry adds site links" && exit 77'], suite: 'release')
endif

test('release-dependency-census', staged['build-sync'][0], args: ['census', '--root', meson.project_source_root(), '--report', meson.project_build_root() / 'dependency-census.json'], depends: staged['build-sync'], suite: 'release', timeout: 1200)

test('release-pack-archive-consumer', python, args: [files('packages/superloop-pack/tests/consumer.py'), '--root', meson.project_source_root(), '--pack', staged['superloop-pack'][0], '--linter', pinned_linter, '--cargo', cargo.full_path(), '--lock', meson.project_source_root() / 'Cargo.lock', '--shared-manifest', 'public-set.shared.toml', '--battery', 'archive'], depends: staged['superloop-pack'], suite: 'release', timeout: 1800)
test('shared-release-pack-consumer', python, args: [files('packages/superloop-pack/tests/consumer.py'), '--root', meson.project_source_root(), '--pack', staged['superloop-pack'][0], '--linter', pinned_linter, '--cargo', cargo.full_path(), '--lock', meson.project_source_root() / 'Cargo.lock', '--shared-manifest', 'public-set.shared.toml', '--battery', 'shared'], depends: staged['superloop-pack'], suite: 'shared-release', timeout: 1800)

test('cut-tree-acceptance', python,
  args: [files('packages/superloop-pack/tests/cut_acceptance.py'), '--work-root', meson.project_build_root() / 'cut-acceptance', '--root', meson.project_source_root(), '--pack', staged['superloop-pack'][0], '--linter', pinned_linter],
  depends: staged['superloop-pack'],
  suite: 'slow', timeout: 7200, is_parallel: false)
