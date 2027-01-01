# Install lane data and check release binaries for test fixtures.
lane_data = []
foreach path : source_paths
  if path.startswith('packages/superloop-lane/data/')
    assert(fs.parent(path) == 'packages/superloop-lane/data', 'Choose an installation directory for ' + path)
    lane_data += files('data' / fs.name(path))
  endif
endforeach

install_data(lane_data, install_dir: get_option('datadir') / 'superloop' / 'lane')

# Scan the entire workspace release inventory, a superset of lane-linked binaries.
# The program table supplies both this inventory and the staging targets.
# Allow time for Cargo to rebuild the unit-test positive control under load.
test('lane-release-fixture-admission-absent', python,
  args: ['-I', files('tests/test_release_admission.py'), '--root', meson.project_source_root(),
    '--cargo', cargo.full_path(), '--build', meson.project_build_root() / 'programs'] + workspace_artifacts,
  depends: workspace_build, suite: 'release', timeout: 3600, is_parallel: false)
