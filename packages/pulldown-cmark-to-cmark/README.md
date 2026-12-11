This package imports the writer source from a maintained downstream fork of [Byron's `pulldown-cmark-to-cmark`][upstream] 23.0.1, adapted for the tools workspace's Markdown formatter.

Upstream describes its library this way:

> A utility library which translates [`Event`][pdcm-event] back to markdown. It's the prerequisite for writing markdown filters which can work as [mdbook-preprocessors][mdbook-prep].

This copy differs from upstream as follows; the `divergences` list in ``packages/pulldown-cmark-to-cmark/meson.build`` is the complete record:

- It uses the workspace edition and Rust version.
- It follows workspace lints, with source changes they require.
- It omits upstream tests; the repository's formatter corpus supplies behavioural evidence.
- It writes unindented block-quote prefixes without forced separator padding.
- It trims blank-line padding inside quote and list prefixes.
- It retains authored code-span spelling only after exact parser-event validation.
- Complete-source footnote context permits independent block validation; without it, footnote-bearing runs defer writing, choose spelling per complete top-level block, and validate the whole run before writing.
- Refusal diagnostics expose the first differing input event kind, the buffered block's source offset and whether blocks were actually deferred.
- It adds local regression tests and tracing instrumentation.

The serializer receives the parser flags explicitly; it rejects invalid event streams or source ranges instead of silently changing their meaning. Source spellings are retained only when parsing them produces equivalent events. Inside a table, that comparison reads a code span's pipes as the caller's table-code adaptation does, literal and with their backslashes kept: the block validator reconciles each such span at the exact output range the renderer wrote it, masks its pipes before reparsing a synthesized block, and still validates every surrounding event. Complete-document callers supply `State::with_footnote_context` before processing events: it reads actual footnote definitions from the source and provides them only as validation context, whether definitions precede or follow uses. Each block chooses its spelling independently; only context events and their blank separators are excluded from the exact comparison, never content consumed across the boundary. Without supplied context, the writer retains a footnote-bearing run until its definitions are known, chooses spelling per complete top-level block, and compares the entire run before writing any bytes; a reference-dependent list and the blocks after it remain one rendering group. The linter supplies context and retains its final whole-document event guard. Lossless-spelling errors expose the first differing input event kind of the preferred rendering without source text. After a refusal, `State::pending_source_start` gives the source offset of the buffered block, so a caller can name its line. `State::has_deferred_blocks` reports whether output actually crossed block boundaries; with footnote context supplied this means a reference-dependent list, so the caller need not warn about that limitation on ordinary refusals.

### How to use · `sec:packagespulldowncmarktocmarkreadmemd:how-to-use`

The upstream [`stupicat` example][sc-example] and [API documentation][api] describe the original library.

This package is built in the tools Cargo workspace and released with that workspace under its `pulldown-cmark-to-cmark` release group.

### Supported Rust Versions · `sec:packagespulldowncmarktocmarkreadmemd:supported-rust-versions`

This adopted package uses the workspace Rust version and edition. Its release group remains independent at tier 1.

### Friends of the upstream project · `sec:packagespulldowncmarktocmarkreadmemd:friends-of-this-project`

- [**termbook**](https://github.com/Byron/termbook)
  - A runner for `mdbooks` to keep your documentation tested.
- [**Share Secrets Safely**](https://github.com/Byron/share-secrets-safely)
  - share secrets within teams to avoid plain-text secrets from day one

[upstream]: https://github.com/Byron/pulldown-cmark-to-cmark
[pdcm-event]: https://docs.rs/pulldown-cmark/latest/pulldown_cmark/enum.Event.html
[mdbook-prep]: https://rust-lang.github.io/mdBook/for_developers/preprocessors.html
[sc-example]: https://github.com/Byron/pulldown-cmark-to-cmark/blob/76667725b61be24890fbdfed5e7ecdb4c1ad1dc8/examples/stupicat.rs#L21
[api]: https://docs.rs/crate/pulldown-cmark-to-cmark
