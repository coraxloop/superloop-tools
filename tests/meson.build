harness_runs = files(
  '../infra/cargo-clean/tests/run.sh',
  '../infra/correspondence-watch/tests/run.sh',
  '../infra/steward/tests/run.sh',
  'gateway-runner-run.sh',
  'gate-slot-run.sh',
  'gate-sample-run.sh',
  'loop-codex-home-run.sh',
  'run.sh',
  'steward-run.sh',
)

harnesses = harness_runs + files(
  'conductor-fake-notify',
  'fake-ssh',
  'steward-fake-claude',
  'steward-fake-exporter',
  'steward-fake-ssh',
)

install_inputs += harnesses + version_smoke_checker
install_inputs += files('../programs/installed.txt')
linter_inputs = prose_files + check_inputs + install_inputs

declared_paths = []
foreach subject : linter_inputs
  declared_paths += fs.relative_to(subject, meson.project_source_root())
endforeach
declared_configuration = configuration_data()
declared_configuration.set('PATHS', '\n'.join(declared_paths))
excluded_configuration = configuration_data()
excluded_configuration.set('PATHS', '\n'.join(excluded_paths))
declared_list = configure_file(input: 'meson-paths.in', output: 'declared-paths.txt', configuration: declared_configuration)
excluded_list = configure_file(input: 'meson-paths.in', output: 'excluded-paths.txt', configuration: excluded_configuration)

linter_check = custom_target(
  'linter-check',
  input: linter_inputs,
  output: ['linter-check.stamp', 'linter-check.json'],
  command: [pinned_linter, 'check', '--root', meson.project_source_root(), '--write-report', '@OUTPUT1@', '--write-stamp', '@OUTPUT0@'],
  build_by_default: true,
)
linter_project = custom_target(
  'linter-project',
  input: linter_inputs,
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
  'STEWARD_TEST_EXPORTER=' + configured_scripts['infra/steward/transcript-export'],
  'STEWARD_TEST_RUNNER=' + configured_scripts['infra/steward/steward-runner'],
  'GATEWAY_RUNNER_TEST_BINARY=' + configured_scripts['libexec/gateway-runner'],
  'STEWARD_TEST_APPEND=' + configured_scripts['infra/steward/steward-spool-append'],
  'STEWARD_TEST_SERVICE=' + configured_units['superloop-steward.service'],
  'STEWARD_TEST_TIMER=' + configured_units['superloop-steward.timer'],
  'CORRESPONDENCE_TEST_SCAN=' + configured_scripts['infra/correspondence-watch/correspondence-scan'],
  'TARGET_CLEAN_TEST_BINARY=' + configured_scripts['infra/cargo-clean/target-clean'],
  'SERVER_KIT_PRIVATE_DIR=' + private_dir,
]

foreach script : harness_runs
  relative = fs.relative_to(script, meson.project_source_root())
  test('release-harness-' + relative.replace('/', '-').replace('.', '-'), bash,
    args: [script], env: server_kit_test_env + ['CORRESPONDENCE_TEST_BINARY=' + staged['superloop-correspondence'][0].full_path(), 'STEWARD_TEST_BINARY=' + staged['superloop-steward'][0].full_path()], depends: [staged['superloop-correspondence'], staged['superloop-steward'], staged['superloop-runtime'], staged['superloop'], staged['superloop-lane']], suite: 'release', workdir: meson.project_source_root(), timeout: 900)
endforeach

test('release-linter-check', pinned_linter, args: ['check', '--root', meson.project_source_root()], suite: 'release', timeout: 900)
test('release-source-facts', python,
  args: ['-I', '-B', files('../packages/build-sync/tests/test_source.py')],
  suite: 'release', timeout: 120)
test('release-python-docstring-carrier', python,
  args: ['-I', '-B', '-m', 'unittest', 'discover', '-s', meson.project_source_root() / 'ci', '-p', 'test_*.py'],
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

test('cargo-fmt', cargo_fmt, args: ['--all', '--check'], suite: 'cargo', workdir: meson.project_source_root(), timeout: 900, is_parallel: false)
test('cargo-clippy', cargo, args: ['clippy', '--workspace', '--all-targets', '--locked', '--', '-D', 'warnings'], suite: 'cargo', workdir: meson.project_source_root(), timeout: 3600, is_parallel: false)
# The test executables and their fixture programs must share the same Cargo profile.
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
    'STEWARD_TEST_EXPORTER': configured_scripts['infra/steward/transcript-export'],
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

test('release-pack-archive-consumer', python, args: [files('../packages/superloop-pack/tests/consumer.py'), '--root', meson.project_source_root(), '--pack', staged['superloop-pack'][0], '--linter', pinned_linter, '--cargo', cargo.full_path(), '--lock', meson.project_source_root() / 'Cargo.lock', '--shared-manifest', 'public-set.shared.toml', '--battery', 'archive'], depends: staged['superloop-pack'], suite: 'release', timeout: 1800)
test('shared-release-pack-consumer', python, args: [files('../packages/superloop-pack/tests/consumer.py'), '--root', meson.project_source_root(), '--pack', staged['superloop-pack'][0], '--linter', pinned_linter, '--cargo', cargo.full_path(), '--lock', meson.project_source_root() / 'Cargo.lock', '--shared-manifest', 'public-set.shared.toml', '--battery', 'shared'], depends: staged['superloop-pack'], suite: 'shared-release', timeout: 1800)

test('cut-tree-acceptance', python,
  args: [files('../packages/superloop-pack/tests/cut_acceptance.py'), '--work-root', meson.project_build_root() / 'cut-acceptance', '--root', meson.project_source_root(), '--pack', staged['superloop-pack'][0], '--linter', pinned_linter],
  depends: staged['superloop-pack'],
  suite: 'slow', timeout: 7200, is_parallel: false)
