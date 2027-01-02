libexec = get_option('libexecdir') / 'superloop'
records = get_option('datadir') / 'superloop' / 'build-records'
harness = {'install_tag': 'harness-private'}
places = {
  'bin': {'install_dir': [get_option('bindir'), records]},
  'libexec': {'install_dir': [libexec, records]},
  'libexec-harness': {'install_dir': [libexec, records]} + harness,
  'hooks': {'install_dir': [libexec / 'hooks', records]} + harness,
  'build': {},
}
members = []
artifacts = {}
workspace_artifacts = []
installed_paths = {}
foreach place, names : programs
  foreach name : names
    owner = program_owners.get(name, [name])
    binary = owner.get(1, name)
    assert(binary not in artifacts, 'duplicate Cargo binary: ' + binary)
    artifacts += {binary: {'package': owner[0], 'name': name, 'place': place}}
    members += owner[0] + '/' + binary
    workspace_artifacts += 'cargo-' + binary
    if place != 'build'
      installed_paths += {name: get_option('prefix') / places[place]['install_dir'][0] / name}
    endif
  endforeach
endforeach

workspace_environment = environment()
program_paths = {
  'SUPERLOOP_ACCOUNT_BIN': 'account',
  'SUPERLOOP_GATEWAY_SERVICE_BIN': 'gateway-service',
  'SUPERLOOP_GATEWAY_REQUESTS_HELPER': 'requests-helper',
  'SUPERLOOP_WORKER_RUN_BIN': 'worker-run',
  'PERMISSION_TRIAGE_HOOK_BIN': 'permission-triage-hook',
  'PERMISSION_TRIAGE_ADAPTER_BIN': 'superloop-claude-hook',
  'RUN_WORKER_CLAUDE_HOOK_BIN': 'superloop-claude-hook',
  'SUPERLOOP_LANE_REQUESTS_HELPER': 'requests-helper',
  'SUPERLOOP_LANE_PROXY_BIN': 'vendor-proxy',
  'SUPERLOOP_LANE_DOOR_STUB_BIN': 'door-ssh',
  'SUPERLOOP_LANE_DOOR_SERVICE_BIN': 'door-service',
}
foreach variable, name : program_paths
  workspace_environment.set(variable, installed_paths[name])
endforeach
workspace_environment.set('SUPERLOOP_LANE_DATA_DIR', get_option('prefix') / get_option('datadir') / 'superloop' / 'lane')
workspace_build = custom_target(
  'workspace-release',
  input: workspace_builder + files('../Cargo.toml') + workspace_lock,
  output: ['workspace-build.json'] + workspace_artifacts,
  depfile: 'workspace-build.d',
  command: [python, workspace_builder, 'build', source_root, '@OUTPUT0@', cargo, get_option('tools_source_commit'), release_tag, resolution, members],
  env: workspace_environment,
  build_by_default: true,
  console: true,
)
workspace_sync = meson.current_build_dir() / 'cargo-build-sync'

staged = {}
program_manifests = {}
program_classes = {}
foreach binary, program : artifacts
  name = program['name']
  assert(name not in staged, 'duplicate staged name: ' + name)
  place = program['place']
  target = custom_target(
    'sync-' + binary,
    output: [name, name + '.build.json'],
    input: workspace_build,
    command: [
      find_program('env'), workspace_sync, '--artifact', meson.current_build_dir() / 'cargo-' + binary,
      build_identity_args, '--domain', domain, cargo.full_path(), root_manifest,
      program['package'], binary, '@OUTPUT0@',
    ],
    build_by_default: true,
    install: place != 'build',
    kwargs: places[place],
  )
  staged += {name: target}
  program_classes += {name: place in ['bin', 'build'] ? place : 'libexec'}
  program_manifests += {name: source_root / 'packages' / program['package'] / 'Cargo.toml'}
endforeach
