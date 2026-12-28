//! A hash for stored values, and for comparing texts on one page.

/// The FNV-1a hash. Article fingerprints and long item keys are stored with it, so it may never
/// change, and Rust's own hasher may. It does not resist forgery: a feed could only hide its own
/// edits or confuse its own items.
pub(crate) fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::fnv1a;

    #[test]
    fn stored_hashes_stay_valid() {
        // Published test values for 64-bit FNV-1a.
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"foobar"), 0x8594_4171_f739_67e8);
    }
}
