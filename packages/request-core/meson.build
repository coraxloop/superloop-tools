pkg_request_core_rust = files(
  'src/lib.rs',
  'src/gateway.rs',
  'src/model.rs',
  'src/publication.rs',
  'src/review.rs',
  'src/serial/mod.rs',
  'src/serial/accounting.rs',
  'src/serial/initial.rs',
  'src/serial/indexes.rs',
  'src/serial/key.rs',
  'src/serial/mutation.rs',
  'src/serial/object.rs',
  'src/serial/open.rs',
  'src/serial/read.rs',
  'src/serial/schema.rs',
  'src/transaction.rs',
  'tests/transaction.rs',
  'tests/gateway.rs',
  'tests/transitions.rs',
)

pkg_request_core_prose = files('README.md')
pkg_request_core_toml = []
pkg_request_core_install = []
pkg_request_core_excluded_rust = []
pkg_request_core_excluded_prose = []
pkg_request_core_excluded_toml = []
pkg_request_core_sync_outputs = []

# Machine-readable Meson ledger rows; build-sync checks their measured identities.
dependency_ledger += ['''
{"kind":"package","name":"request-core","manifest":"packages/request-core/Cargo.toml","tier":1,"release_group":"request-core","version_authority":"packages/request-core/Cargo.toml"}
{"kind":"call","site":"packages/request-core/src/serial/open.rs:std :: env :: current_exe () . expect (\"request-core test image\")#1","caller":"request-core","owner":"PERMISSIONTRIAGE","selector":"std :: env :: current_exe () . expect (\"request-core test image\")","callee":"fixture:request-core:self","lookup":"test-executable","binding":"current_exe","contract":"Reexecute the same test binary to show separate file descriptions, stable commit exclusion, committed visibility, damage refusal and read-diagnostics capture isolated from other test subscribers"}
''']
