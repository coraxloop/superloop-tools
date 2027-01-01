# Install the storage service and timer.
storage_units = []
foreach path : source_paths
  if path.startswith('packages/superloop-node-status/data/')
    assert(fs.parent(path) == 'packages/superloop-node-status/data', 'Choose an installation directory for ' + path)
    storage_units += files('data' / fs.name(path))
  endif
endforeach

install_data(storage_units,
  install_dir: get_option('datadir') / 'superloop' / 'node-status')
