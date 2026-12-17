pkg_superloop_source_identity_rust = files('src/lib.rs')
pkg_superloop_source_identity_prose = files('README.md')
pkg_superloop_source_identity_toml = []
pkg_superloop_source_identity_install = []
pkg_superloop_source_identity_excluded_rust = []
pkg_superloop_source_identity_excluded_prose = []
pkg_superloop_source_identity_excluded_toml = []
pkg_superloop_source_identity_sync_outputs = []

dependency_ledger += ['''
{"kind":"package","name":"superloop-source-identity","manifest":"packages/superloop-source-identity/Cargo.toml","tier":0,"release_group":"superloop-source-identity","version_authority":"packages/superloop-source-identity/Cargo.toml"}
''']

dependency_ledger += ['''
{"kind":"call","site":"packages/superloop-source-identity/src/lib.rs:\"git\"#1","caller":"superloop-source-identity","owner":"SUPERLOOPSOURCEIDENTITY","selector":"\"git\"","callee":"external:git","lookup":"public-command","contract":"Observe Git source identity under caller-declared overlay paths and verify explicit clean-HEAD release identity"}
''']
