#![doc = include_str!("../README.md")]

/// Return offsets of accepted, non-overlapping byte-literal matches.
///
/// Matching is case-sensitive. An empty needle has no matches. With
/// `identifier_boundary` enabled, a candidate is accepted only when each
/// adjacent byte is absent or is not an ASCII letter (`A`–`Z`, `a`–`z`).
/// Rejected candidates advance the search by one byte; accepted matches
/// advance it by the needle length.
pub fn find_offsets<'a>(
    source: &'a [u8],
    needle: &'a [u8],
    identifier_boundary: bool,
) -> impl Iterator<Item = usize> + 'a {
    let mut cursor = 0;
    std::iter::from_fn(move || {
        if needle.is_empty() {
            return None;
        }
        while cursor + needle.len() <= source.len() {
            let relative = source[cursor..]
                .windows(needle.len())
                .position(|window| window == needle)?;
            let offset = cursor + relative;
            let after = offset + needle.len();
            if !identifier_boundary
                || (source
                    .get(offset.wrapping_sub(1))
                    .is_none_or(|byte| !byte.is_ascii_alphabetic())
                    && source
                        .get(after)
                        .is_none_or(|byte| !byte.is_ascii_alphabetic()))
            {
                cursor = after;
                return Some(offset);
            }
            cursor = offset + 1;
        }
        None
    })
}

#[cfg(test)]
mod tests {
    use super::find_offsets;

    fn offsets(source: &[u8], needle: &[u8], boundary: bool) -> Vec<usize> {
        find_offsets(source, needle, boundary).collect()
    }

    /// ´test:unit:empty-needle-and-empty-source´
    #[test]
    fn empty_needle_and_empty_source() {
        assert_eq!(offsets(b"abc", b"", false), Vec::<usize>::new());
        assert_eq!(offsets(b"abc", b"", true), Vec::<usize>::new());
        assert_eq!(offsets(b"", b"a", false), Vec::<usize>::new());
        assert_eq!(offsets(b"ab", b"abc", false), Vec::<usize>::new());
    }

    /// ´test:unit:literal-bytes-and-case´
    #[test]
    fn literal_bytes_and_case() {
        assert_eq!(offsets(b"AaA", b"a", false), vec![1]);
        assert_eq!(offsets(&[0, 0xff, 0, 0xff], &[0, 0xff], false), vec![0, 2]);
        assert_eq!(offsets(b"aaaa", b"aa", false), vec![0, 2]);
    }

    /// ´test:unit:boundaries-at-ends-and-adjacent-bytes´
    #[test]
    fn boundaries_at_ends_and_adjacent_bytes() {
        assert_eq!(offsets(b"ab", b"ab", true), vec![0]);
        assert_eq!(offsets(b"ab ab", b"ab", true), vec![0, 3]);
        assert_eq!(offsets(b"xabx", b"ab", true), Vec::<usize>::new());
        assert_eq!(offsets(b"abx", b"ab", true), Vec::<usize>::new());
        assert_eq!(offsets(b"1ab_ab2", b"ab", true), vec![1, 4]);
        assert_eq!(offsets(&[0xff, b'a', b'b', 0x80], b"ab", true), vec![1]);
    }

    /// ´test:unit:rejected-overlapping-candidates´
    #[test]
    fn rejected_overlapping_candidates() {
        assert_eq!(offsets(b"xab-ab-ab", b"ab-ab", true), vec![4]);
        assert_eq!(offsets(b"a1-1-1", b"1-1", true), vec![3]);
    }

    /// ´test:unit:rejected-candidate-can-shift-the-accepted-offset´
    #[test]
    fn rejected_candidate_can_shift_the_accepted_offset() {
        assert_eq!(offsets(b"xab-ab-ab-ab", b"ab-ab", true), vec![4]);
    }
}
