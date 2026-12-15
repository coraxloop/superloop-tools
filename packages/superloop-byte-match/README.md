# Literal byte matching · `guide:bytematch:literal-byte-matching`

`superloop-byte-match` finds a byte slice in another byte slice without decoding text. `find_offsets(source, needle, identifier_boundary)` returns ascending byte offsets. Matching is literal and case-sensitive, and an empty needle yields no offsets. An accepted match resumes scanning after its own bytes, so accepted matches never overlap.

When `identifier_boundary` is true, the bytes immediately before and after a candidate must each be absent or outside the ASCII-letter ranges `A`–`Z` and `a`–`z`. Digits, underscore, punctuation and non-ASCII bytes satisfy the boundary. A candidate rejected by this rule advances scanning by one byte, so a later candidate that overlaps it remains eligible. When `identifier_boundary` is false, every exact candidate is accepted regardless of neighboring bytes.

The contract depends only on the supplied bytes and boundary choice. There are no filesystem, encoding, locale or ambient-state inputs. Each candidate start is examined at most once; matching takes at most O(source length × needle length) byte comparisons and uses no allocation proportional to the source. The crate has no dependencies.
