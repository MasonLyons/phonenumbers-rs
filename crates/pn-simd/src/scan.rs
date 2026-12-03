//! Free-text digit-run scanner: the low-level half of the
//! `PhoneNumberMatcher` candidate search.

/// Invokes `f(start, end)` for every maximal run of ASCII digits in `src`,
/// in order; stops early when `f` returns `false`.
#[inline]
pub fn digit_runs<F: FnMut(usize, usize) -> bool>(src: &[u8], f: F) {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") {
            // SAFETY: guarded by runtime feature detection.
            return unsafe { avx2::digit_runs_avx2(src, f) };
        }
    }
    #[allow(unreachable_code)]
    scalar::digit_runs(src, f)
}

pub(crate) mod scalar {
    /// Reference implementation (also the fallback).
    pub fn digit_runs<F: FnMut(usize, usize) -> bool>(src: &[u8], mut f: F) {
        let mut i = 0usize;
        while i < src.len() {
            if src[i].is_ascii_digit() {
                let start = i;
                i += 1;
                while i < src.len() && src[i].is_ascii_digit() {
                    i += 1;
                }
                if !f(start, i) {
                    return;
                }
            } else {
                i += 1;
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_op_in_unsafe_fn)] // intrinsics are used freely below
mod avx2 {
    use core::arch::x86_64::*;

    /// Bitmask of which of 32 bytes are ASCII digits (`'0'..='9'`), computed
    /// as `b ^ 0x30 <=u 9` (unsigned <= via `min_epu8`).
    #[target_feature(enable = "avx2")]
    #[inline]
    unsafe fn digit_mask_32(v: __m256i) -> u32 {
        let x = _mm256_xor_si256(v, _mm256_set1_epi8(0x30));
        let le9 = _mm256_cmpeq_epi8(_mm256_min_epu8(x, _mm256_set1_epi8(9)), x);
        _mm256_movemask_epi8(le9) as u32
    }

    /// Number of consecutive 1-bits in `m` starting at bit `i` (`i < 32`).
    #[inline]
    fn ones_from(m: u32, i: u32) -> u32 {
        let rest = m >> i;
        if rest == u32::MAX >> i {
            32 - i
        } else {
            (!rest).trailing_zeros().min(32 - i)
        }
    }

    /// Index of the next 1-bit in `m` at or after bit `i`, or 32.
    #[inline]
    fn next_one_from(m: u32, i: u32) -> u32 {
        let rest = m >> i;
        if rest == 0 {
            32
        } else {
            i + rest.trailing_zeros()
        }
    }

    /// # Safety
    /// Requires AVX2 support.
    #[target_feature(enable = "avx2")]
    pub unsafe fn digit_runs_avx2<F: FnMut(usize, usize) -> bool>(src: &[u8], mut f: F) {
        // `open` is the start of a digit run that has not been reported yet
        // because it may still continue across the block boundary.
        let mut open: Option<usize> = None;
        let mut base = 0usize;
        while base + 32 <= src.len() {
            let v = _mm256_loadu_si256(src.as_ptr().add(base) as *const __m256i);
            let m = digit_mask_32(v);
            let mut i = 0u32;
            while i < 32 {
                if m & (1 << i) != 0 {
                    if open.is_none() {
                        open = Some(base + i as usize);
                    }
                    i += ones_from(m, i).max(1);
                    if i < 32 {
                        // The run ended inside this block.
                        let s = open.take().expect("run open");
                        if !f(s, base + i as usize) {
                            return;
                        }
                    }
                } else {
                    if let Some(s) = open.take() {
                        if !f(s, base + i as usize) {
                            return;
                        }
                    }
                    i = next_one_from(m, i);
                }
            }
            base += 32;
        }
        // Tail: close a run continuing into the tail, then finish scalar.
        if let Some(s) = open.take() {
            let mut j = base;
            while j < src.len() && src[j].is_ascii_digit() {
                j += 1;
            }
            if !f(s, j) {
                return;
            }
            base = j;
        }
        super::scalar::digit_runs(&src[base..], |a, b| f(a + base, b + base));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(src: &[u8]) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        digit_runs(src, |s, e| {
            out.push((s, e));
            true
        });
        out
    }

    fn collect_from(src: &[u8], stop_after: usize) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        digit_runs(src, |s, e| {
            out.push((s, e));
            out.len() < stop_after
        });
        out
    }

    #[test]
    fn basic_runs() {
        assert_eq!(collect(b"no digits here"), vec![]);
        assert_eq!(collect(b"12"), vec![(0, 2)]);
        assert_eq!(collect(b"a1b22c333"), vec![(1, 2), (3, 5), (6, 9)]);
        assert_eq!(collect(b"1a"), vec![(0, 1)]);
        assert_eq!(collect(b"a1"), vec![(1, 2)]);
    }

    #[test]
    fn early_stop() {
        assert_eq!(collect_from(b"1 2 3 4 5", 2), vec![(0, 1), (2, 3)]);
    }
}
