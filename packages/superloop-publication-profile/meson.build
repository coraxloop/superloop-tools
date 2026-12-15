pkg_superloop_publication_profile_rust = files('src/lib.rs', 'tests/public_api.rs')
pkg_superloop_publication_profile_prose = files('README.md')
pkg_superloop_publication_profile_toml = []
pkg_superloop_publication_profile_install = []
pkg_superloop_publication_profile_excluded_rust = []
pkg_superloop_publication_profile_excluded_prose = []
pkg_superloop_publication_profile_excluded_toml = []
pkg_superloop_publication_profile_sync_outputs = []

dependency_ledger += ['''
{"kind":"package","name":"superloop-publication-profile","manifest":"packages/superloop-publication-profile/Cargo.toml","tier":1,"release_group":"tools","version_authority":"packages/superloop-publication-profile/Cargo.toml"}
{"kind":"call","site":"packages/superloop-publication-profile/src/lib.rs:\"git\"#1","caller":"superloop-publication-profile","owner":"SUPERLOOPPUBLICATIONPROFILE","selector":"\"git\"","callee":"external:git","lookup":"public-command","contract":"Enumerate the complete tracked publication set without ignore-policy filtering"}
''']
