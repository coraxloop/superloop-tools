version_smoke_checker = files('../tests/version-smoke.py')

infra_kits = files(
  'gate/run-slot.sh',
  'cargo-clean/target-clean',
  'cargo-clean/superloop-target-clean@.service',
  'cargo-clean/superloop-target-clean@.timer',
  'codex-publish/superloop-codex-publish@.service.in',
  'codex-publish/superloop-codex-publish@.timer',
  'codex-publish/superloop-codex-publish-notice@.service.in',
  'correspondence-watch/correspondence-scan',
  'correspondence-watch/superloop-correspondence-scan.service',
  'correspondence-watch/superloop-correspondence-scan.timer',
  'steward/steward-runner',
  'steward/transcript-export',
  'steward/steward-spool-append',
  'steward/superloop-steward.service',
  'steward/superloop-steward.timer',
)

infra_shell_scripts = files(
  'gate/run-slot.sh',
  'cargo-clean/target-clean',
  'correspondence-watch/correspondence-scan',
  'steward/steward-runner',
  'steward/transcript-export',
  'steward/steward-spool-append',
)

private_install_dir = get_option('libexecdir') / 'superloop'
private_dir = get_option('prefix') / private_install_dir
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
configured_scripts = {}
script_records = []
foreach identity, script : scripts
  source = script.get('source', identity)
  input_path = '../' / source
  package = script['package']
  release_group = script['release_group']
  script_version = script.get('version', versions.get(package, ''))
  tag = script.get('tag', '')
  assert(script_version != '', 'Give ' + package + ' a script or Cargo version')
  config = configuration_data()
  config.set('VERSION', script_version)
  config.set('STEWARD_PROJECTS_ROOT', steward_projects_root_shell)
  config.set('CHARTER_FILE', get_option('prefix') / get_option('sysconfdir') / 'steward' / 'charter.md')
  config.set('PRIVATE_DIR', private_dir)
  output_name = 'versioned-' + identity.replace('/', '-')
  program = configure_file(input: input_path, output: output_name, configuration: config)
  configured_scripts += {identity: program.full_path()}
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
    install_data(program, install_dir: private_install_dir,
      rename: fs.name(source), install_mode: 'rwxr-xr-x', install_tag: tag)
  endif
  test('version-' + source.replace('/', '-'), python,
    args: [version_smoke_checker[0], '--binary', program, '--installed-name', fs.name(source), '--expected-version', script_version, '--release-group', release_group, '--record', record, '--record-commit', tools_source_commit, '--repository', meson.project_name()],
    depends: record, suite: 'release', timeout: 900)
endforeach

server_kit_units = {
  'steward/superloop-steward.service': 'server-steward',
  'steward/superloop-steward.timer': 'server-steward',
  'correspondence-watch/superloop-correspondence-scan.service': 'server-correspondence',
  'correspondence-watch/superloop-correspondence-scan.timer': 'server-correspondence',
  'cargo-clean/superloop-target-clean@.service': 'server-target-clean',
  'cargo-clean/superloop-target-clean@.timer': 'server-target-clean',
}
kit_configuration = configuration_data()
kit_configuration.set('PRIVATE_DIR', private_dir)
configured_units = {}
foreach source, tag : server_kit_units
  unit = configure_file(input: source, output: fs.name(source), configuration: kit_configuration,
    install: get_option('server_kits'), install_dir: get_option('system_unitdir'), install_tag: tag)
  configured_units += {fs.name(source): unit.full_path()}
endforeach

if get_option('server_kits')
  install_data('steward/charter.md', install_dir: get_option('sysconfdir') / 'steward', install_tag: 'server-steward')
endif

publish_dir = get_option('datadir') / 'superloop-tools' / 'systemd' / 'user'
codex_publish_config = configuration_data()
codex_publish_config.set('BINDIR', get_option('prefix') / get_option('bindir'))
configure_file(input: 'codex-publish/superloop-codex-publish@.service.in',
  output: 'superloop-codex-publish@.service', configuration: codex_publish_config,
  install: true, install_dir: publish_dir, install_tag: 'runtime')
configure_file(input: 'codex-publish/superloop-codex-publish-notice@.service.in',
  output: 'superloop-codex-publish-notice@.service', configuration: codex_publish_config,
  install: true, install_dir: publish_dir, install_tag: 'runtime')
install_data('codex-publish/superloop-codex-publish@.timer',
  install_dir: publish_dir, install_tag: 'runtime')
