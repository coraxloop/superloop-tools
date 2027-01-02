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

release_tag = get_option('release_tag')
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
source_checker = files('packages/build-sync/source.py')
source_root = meson.project_source_root()
inspection = run_command(python, '-I', '-B', source_checker, source_root,
  release_tag, get_option('tools_source_commit'), cargo,
  files('Cargo.toml', 'Cargo.lock', 'public-set.toml'), check: false)
if inspection.returncode() != 0
  error(inspection.stderr().strip())
endif

facts = {}
versions = {}
source_paths = []
public_paths = []
# The first nine columns identify the fact. Paths may themselves contain colons.
foreach row : inspection.stdout().split('\n')
  if row == ''
    continue
  endif
  key = row.substring(0, 8).strip()
  value = row.substring(9)
  if key in ['include', 'exclude', 'reserved']
    source_paths += value
    if key == 'include'
      public_paths += value
    endif
  elif key == 'version'
    package = value.split(':')
    versions += {package[0]: package[1]}
  else
    facts += {key: value}
  endif
endforeach

pinned_linter = find_program(facts['linter'])
# Meson sets up again when a program it ran is replaced.
run_command(pinned_linter, '--version', check: true)
tools_source_commit = facts['commit']
test_target = facts['target']
foreach watch : ['head', 'ref']
  if watch in facts
    configure_file(input: facts[watch], output: 'workspace-source-' + watch, copy: true)
  endif
endforeach

root_manifest = source_root / 'Cargo.toml'
build_identity_args = ['--source-root', meson.project_source_root(), '--source-repository', meson.project_name(), '--source-commit', tools_source_commit]

# One compile environment for every deployed binary; staging never invokes Cargo.
workspace_builder = files('packages/build-sync/workspace.py')
# Defines staged: installed name to program and build record.
subdir('programs')

excluded_pattern = '(^|/)meson[.](build|options)$'
excluded_paths = []
prose_files = []
check_inputs = []
install_inputs = []
foreach path : source_paths
  if path.endswith('/meson.build') or path in ['meson.build', 'meson.options']
    continue
  endif
  package = path.startswith('packages/')
  fixture = path.contains('/tests/fixtures/') or path.contains('/tests/topology/')
  driver_fixture = path.contains('/tests/driver_') and path.contains('/fixtures/')
  if path.endswith('.md')
    prose_files += files(path)
  elif path.endswith('.rs')
    check_inputs += files(path)
  elif package and (fixture or driver_fixture)
    excluded_paths += path
  elif package
    check_inputs += files(path)
  elif path.endswith('.toml') or path.startswith('.linter/') or path.startswith('docs/shared/') or not path.contains('/')
    check_inputs += files(path)
  elif path.startswith('ci/') or path == 'tests/meson-paths.in'
    check_inputs += files(path)
  endif
endforeach

subdir('docs')
foreach document : docs_prose
  relative = fs.relative_to(document, meson.project_source_root())
  if public_paths.contains(relative)
    install_data(document, install_dir: get_option('datadir') / 'superloop-tools' / fs.parent(relative))
  endif
endforeach

subdir('infra')
install_inputs += infra_kits

foreach path : source_paths
  parts = path.split('/')
  if parts.length() == 3 and parts[0] == 'packages' and parts[2] == 'meson.build'
    subdir('packages' / parts[1])
  endif
endforeach

# Staging targets share one workspace build and retain the declared installed names.
alias_target('binary-syncs', staged.values())

subdir('tests')
# The installation audit reads the evaluated inventory at the build root.
configure_file(input: declared_list, output: 'declared-paths.txt', copy: true)
