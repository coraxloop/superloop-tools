# Generate and install the document index.
page_dir = get_option('datadir') / 'superloop-tools' / 'docs'
page_release = release_tag == '' ? 'unreleased' : release_tag
page_state = 'unknown'
if fs.exists(meson.project_source_root() / '.git')
  page_status = run_command(git, '-C', meson.project_source_root(), 'status', '--porcelain', '--untracked-files=all', check: true)
  page_state = page_status.stdout() == '' ? 'clean' : 'dirty'
endif
installed_pages = custom_target(
  'installed-pages',
  output: 'INDEX.md',
  depends: staged['superloop-install'],
  command: [find_program('env'), staged['superloop-install'][0].full_path(), 'pages',
    '--installed', meson.project_build_root() / 'meson-info' / 'intro-installed.json',
    '--source-root', meson.project_source_root(),
    '--directory', get_option('prefix') / page_dir,
    '--output', meson.current_build_dir() / 'INDEX.md',
    '--repository', meson.project_name(), '--release', page_release,
    '--commit', tools_source_commit, '--state', page_state],
  build_always_stale: true,
  install: true,
  install_dir: page_dir,
  install_mode: 'rw-r--r--',
)
