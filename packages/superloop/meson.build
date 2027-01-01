# Configure the mail service, install site bridges and test migration.
mail_unit_configuration = configuration_data()
mail_unit_configuration.set('MAIL_PROGRAM', get_option('prefix') / get_option('bindir') / 'superloop-mail')
configure_file(input: 'data/superloop-mail.service.in', output: 'superloop-mail.service', configuration: mail_unit_configuration, install_dir: get_option('datadir') / 'systemd/user')

if get_option('loop_registry') != ''
  meson.add_install_script('env', staged['superloop'][0].full_path(), '_install-bridges', get_option('loop_registry'), get_option('prefix') / get_option('libexecdir') / 'superloop')
endif

test('mail-migration-controller-option', python,
  args: [files('tests/mail_migration.py'), '--binary', staged['superloop-mail'][0],
    '--controller', staged['superloop-mail'][0]],
  suite: 'release', timeout: 30)
