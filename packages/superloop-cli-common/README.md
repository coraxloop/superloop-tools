# `superloop-cli-common` · `guide:clicommon:superloop-cli-common`

This tools-only tier-0 crate groups four helpers used by several commands:

- `bound_roots` reads run records beneath a held directory descriptor and process state from `/proc`. Callers supply the runs-root capability; the module does no root-path discovery.
- `driver_arguments` interprets explicit driver option words and candidate paths. It handles clustered short options, attached values, the shared argument boundary and effective runs-root selection. Registry matching and settings custody remain with callers.
- `host_priority` reads and applies the inherited host-priority marker for entry and descendant processes.
- `source_identity` observes the checked public commit and tree, and verifies an installer release against an explicit tag and commit. It does not infer a public commit from private history.

The machine JSON record and command runners are specified by `superloop-machine-output`. Staged file writes are specified by `superloop-file-publication`. The tools publication manifest reader is owned by `superloop-publication-profile`, and the pure selection plan by `superloop-publication-selection`.
