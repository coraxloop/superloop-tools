# superloop-source-identity

This library observes a Git checkout's commit, tree and worktree state. A caller may name a public commit and declare which paths a local overlay may add or modify, and which paths a public commit must not contain. The library checks those declarations against Git objects and the checkout; it does not infer a public commit from merge parents. A release qualifies only when an explicit tag resolves to the clean checkout HEAD and the requested commit.

`observe` returns `candidate`, `release`, `dirty` or `unknown` with the verified commit and tree when available. It refuses an invalid explicit commit, a forbidden public path, an undeclared overlay change or a mismatched release request. `watch_paths` lists indexed and existing nonignored source paths and Git metadata that can invalidate a build-time observation. Both functions require Git when inspecting a repository; an archive without repository history has unknown identity.

The caller owns the names and meaning of overlay paths. The library's behavior for any declared paths is the same. It uses the standard library at runtime; its Git fixtures use `tempfile` for tests.
