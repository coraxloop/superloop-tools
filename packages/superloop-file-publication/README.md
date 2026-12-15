# File publication · `guide:filepublication:file-publication`

`superloop-file-publication` publishes caller-supplied bytes to files. The caller chooses `PublicationMode::Public` (0644) or `PublicationMode::Executable` (0755). On Unix, all permission and special mode bits are compared and the requested mode is set exactly; on other systems mode comparison and repair are inert.

`publish_file` compares bytes and mode, leaves a current destination untouched, repairs a mode-only difference in place without replacing bytes or changing their modification time, and stages changed bytes in a sibling temporary before replacement. `publish_batch` validates lexical destination uniqueness, creates parent directories, stages every changed member before finalization, and returns changes in input order. A staging failure leaves final destinations untouched; a later finalization failure may leave earlier members changed. A subsequent successful batch repairs that partial result. Both operations sync staged files but do not sync directories.

Relative paths are resolved against the process working directory for lexical alias checks. A failure to read that directory is an error. Lexical normalization removes `.` and resolves `..` without accessing the filesystem. The crate does not check symlinks, hard links, mount identity or path custody. Replacing a symbolic link replaces the link itself and leaves its target alone; a mode-only repair follows the link and changes the target's mode. Replacing a file creates a new file, so its owner, ACLs and hard links are not kept. An unreadable destination is replaced through the same staging path.

Parent creation may survive staging failure. A process interrupted before a rename can leave a `.publication-staged-*` sibling, and later runs do not remove it. A multi-file batch is not a filesystem transaction, and no crash-durability guarantee is made. Callers must supply paths and bytes they trust and decide their own role and output policy.

The crate depends on `tempfile` and `thiserror` and emits no tracing events.
