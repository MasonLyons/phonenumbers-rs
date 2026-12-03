//! Parallel multiply-add ASCII digit integer parsing.

/// Parses `src` as an unsigned decimal integer, `None` if `src` is empty,
/// contains a non-ASCII-digit byte, or overflows `u64`.
#[inline]
pub fn ascii_digits_to_u64(src: &[u8]) -> Option<u64> {
    // Any 19-digit-or-shorter value fits in u64 (u64::MAX has 20 digits and
    // is the only 20-digit window that partially fits; simply reject > 19).
    if src.is_empty() || src.len() > 19 || !crate::digits::all_ascii_digits(src) {
        return None;
    }
    Some(scalar::fold_u64(src))
}

pub(crate) mod scalar {
    /// Independent naive reference used by the differential tests.
    pub fn ascii_digits_to_u64_ref(src: &[u8]) -> Option<u64> {
        if src.is_empty() || src.len() > 19 {
            return None;
        }
        let mut acc: u64 = 0;
        for &b in src {
            if !b.is_ascii_digit() {
                return None;
            }
            acc = acc.checked_mul(10)?.checked_add(u64::from(b - b'0'))?;
        }
        Some(acc)
    }

    /// SWAR fold of exactly 8 ASCII-digit bytes (first byte is most
    /// significant). No branches: two multiply-shift folds, like std's
    /// internal 8-digit fast path.
    ///
    /// # Panics
    /// If `digits.len() != 8` or any byte is not an ASCII digit.
    #[inline]
    pub fn fold8(digits: &[u8]) -> u64 {
        debug_assert_eq!(digits.len(), 8);
        debug_assert!(digits.iter().all(u8::is_ascii_digit));
        let chunk = u64::from_le_bytes(digits[..8].try_into().expect("8 bytes"));
        // Remove the ASCII bias from all 8 lanes at once.
        let val = chunk - 0x3030303030303030;
        // Pairwise fold: value of 2 digits = d0*10 + d1, lane-wise.
        let val = (val * 10 + (val >> 8)) & 0x00FF_00FF_00FF_00FF;
        // 4-digit fold, then the final 4x fold into 32 bits.
        let val = (val * 100 + (val >> 16)) & 0x0000_FFFF_0000_FFFF;
        let val = (val * 10000 + (val >> 32)) & 0x0000_0000_FFFF_FFFF;
        // (10000 * x + y) folds with multiplier 10^4; the remaining fold to
        // the full 8-digit value already happened in the last step.
        val
    }

    /// Exact fold of an all-digit slice, first byte most significant.
    /// Cannot overflow for `digits.len() <= 19`.
    pub fn fold_u64(digits: &[u8]) -> u64 {
        debug_assert!(
            !digits.is_empty() && digits.len() <= 19
                && digits.iter().all(u8::is_ascii_digit)
        );
        let mut acc: u64 = 0;
        let mut i = 0usize;
        // Head: bring the length to a multiple of 8 cheaply.
        let head = digits.len() % 8;
        while i < head {
            acc = acc * 10 + u64::from(digits[i] - b'0');
            i += 1;
        }
        while i < digits.len() {
            acc = acc * 100_000_000 + fold8(&digits[i..i + 8]);
            i += 8;
        }
        acc
    }
}
