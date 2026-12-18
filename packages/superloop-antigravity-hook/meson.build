pkg_superloop_antigravity_hook_rust = files(
  'src/lib.rs',
  'src/main.rs',
  'src/observations.rs',
  'tests/contract.rs',
)
pkg_superloop_antigravity_hook_prose = files(
  'README.md',
  'docs/heartbeat.md',
)
pkg_superloop_antigravity_hook_toml = []
pkg_superloop_antigravity_hook_install = []
pkg_superloop_antigravity_hook_excluded_rust = []
pkg_superloop_antigravity_hook_excluded_prose = []
pkg_superloop_antigravity_hook_excluded_toml = []
pkg_superloop_antigravity_hook_sync_outputs = []

pkg_superloop_antigravity_hook_sync_adapter = custom_target(
  'sync-superloop-antigravity-hook',
  output: ['superloop-antigravity-hook', 'superloop-antigravity-hook.build.json'],
  input: workspace_build,
  command: [find_program('env'), workspace_sync, '--artifact', meson.project_build_root() / 'cargo-superloop-antigravity-hook', build_identity_args, '--domain', domain, cargo.full_path(), root_manifest, 'superloop-antigravity-hook', 'superloop-antigravity-hook', '@OUTPUT0@'],
  build_by_default: true,
  install: true,
  install_tag: 'harness-private',
  install_dir: [get_option('libexecdir') / 'superloop' / 'hooks', get_option('datadir') / 'superloop' / 'build-records'],
)
pkg_superloop_antigravity_hook_sync_outputs += pkg_superloop_antigravity_hook_sync_adapter

dependency_ledger += ['''
{"kind":"package","name":"superloop-antigravity-hook","manifest":"packages/superloop-antigravity-hook/Cargo.toml","tier":3,"release_group":"antigravity-hook","version_authority":"packages/superloop-antigravity-hook/Cargo.toml"}
{"kind":"program","identity":"libexec/superloop-antigravity-hook","output":"packages/superloop-antigravity-hook/superloop-antigravity-hook","package":"superloop-antigravity-hook","version_authority":"packages/superloop-antigravity-hook/Cargo.toml","form":"rust","installation_class":"libexec","cargo_binary":"superloop-antigravity-hook","callers":["release-suite","superloop-antigravity-hook"]}
{"kind":"meson-call","site":"packages/superloop-antigravity-hook/meson.build:custom_target#1","sha256":"a7c09e8aa77e0e89510b0f2d2552ed517b22c6c43454eadc978f2688511d7aee","scope_sha256":"f913579ecec6933d6c2ff67cefd5ab023c7c1cdd0c61347931edbd8bdf6170f4","caller":"meson:superloop-antigravity-hook","owner":"superloop-antigravity-hook","callees":["external:env","libexec/build-sync"],"lookup":"build-artifact","contract":"Stage the private adapter and its build record from the shared workspace artifact"}
{"kind":"meson-call","site":"packages/superloop-antigravity-hook/meson.build:find_program#1","sha256":"b62d20523b3020eda924514b28e44088ad53c63f5119c0cbe311ef37a405f3ac","scope_sha256":"f913579ecec6933d6c2ff67cefd5ab023c7c1cdd0c61347931edbd8bdf6170f4","caller":"meson:superloop-antigravity-hook","owner":"superloop-antigravity-hook","callees":["external:env"],"lookup":"public-command","contract":"Resolve the env executable for artifact staging"}
{"kind":"call","site":"packages/superloop-antigravity-hook/tests/contract.rs:env ! (\"CARGO_BIN_EXE_superloop-antigravity-hook\")#1","caller":"superloop-antigravity-hook","owner":"SUPERLOOPANTIGRAVITYHOOK","selector":"env ! (\"CARGO_BIN_EXE_superloop-antigravity-hook\")","callee":"libexec/superloop-antigravity-hook","lookup":"test-executable","binding":"CARGO_BIN_EXE_superloop-antigravity-hook","contract":"Exercise protojson responses through the built private adapter"}
{"kind":"call","site":"packages/superloop-antigravity-hook/tests/contract.rs:env ! (\"CARGO_BIN_EXE_superloop-antigravity-hook\")#2","caller":"superloop-antigravity-hook","owner":"SUPERLOOPANTIGRAVITYHOOK","selector":"env ! (\"CARGO_BIN_EXE_superloop-antigravity-hook\")","callee":"libexec/superloop-antigravity-hook","lookup":"test-executable","binding":"CARGO_BIN_EXE_superloop-antigravity-hook","contract":"Exercise the debug fail-open response through the built private adapter"}
{"kind":"call","site":"packages/superloop-antigravity-hook/src/observations.rs:entry (home)#1","caller":"superloop-antigravity-hook","owner":"SUPERLOOPANTIGRAVITYHOOK","selector":"entry (home)","callee":"bin/superloop","lookup":"configured-external","setting":"home-local ordinary entry or PATH","contract":"Check mail inbox presence through a bounded ordinary entry invocation"}
{"kind":"call","site":"packages/superloop-antigravity-hook/tests/contract.rs:adapter#1","caller":"superloop-antigravity-hook","owner":"SUPERLOOPANTIGRAVITYHOOK","selector":"adapter","callee":"libexec/superloop-antigravity-hook","lookup":"test-executable","binding":"SUPERLOOP_TEST_ANTIGRAVITY_HOOK","contract":"Exercise the Meson-bound private adapter through an isolated hook fixture"}
{"kind":"delegated-call","identity":"antigravity-hook-mail-presence-shell","caller":"superloop-antigravity-hook","callee":"external:/bin/sh","selector":"/bin/sh","lookup":"public-command","execution_host":"entered loop identity","path":"packages/superloop-antigravity-hook/src/observations.rs","anchor":"\"/bin/sh\"","contract":"Check inbox entry presence through the ordinary entry with a five-second process-group deadline"}
''']
