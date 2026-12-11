# Executable fixture support · `guide:testsupport:executable-fixture-support`

This development-only library publishes fixture images for tests that later execute them. Callers own private fixture directories and use `publish_new` for an absent destination or `modify_existing` for an existing regular destination. The two operations stage bytes in a nonexecutable file, run the declared `/usr/bin/cp` writer and verify the result. They do not serve as a generic command runner or a hostile-path custody API.

The implementation uses Unix file modes and requires executable `/usr/bin/cp`. The tools' release battery exercises its publication fixture and an independent Git consumer on Linux; other Unix platforms and Rust 1.90 are unverified.

**Specification (Isolated executable publication)** · `spec:testsupport:isolated-executable-publication`

The executable publisher stages input bytes in a nonexecutable file whose inode is never used as the executable destination. It opens executable destinations for content writes only in the selected writer process after that process has executed its image; that writer starts no descendants while holding a destination writer. Publication returns success only after the writer has exited successfully and been reaped, and read-only checks establish the requested destination bytes and mode. Fresh publication requires an absent destination. Modification requires an existing regular, non-symlink destination and preserves its device and inode identity. The caller receives no writable destination descriptor. Failure is reported as fixture preparation failure and does not promise restoration of a partially modified destination.
