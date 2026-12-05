//! Skipping text that can't start a phone number: the matcher only tries
//! its pattern where a number could begin.

/// Index of the first byte in `src` that is an ASCII digit, `(`, `[`, `+`,
/// or the first byte of a multi-byte UTF-8 character (`0xC0..=0xFF`), or
/// `None` if there is none.
#[inline]
pub fn find_number_start(src: &[u8]) -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    {
        // SAFETY: SSE2 is part of the x86_64 baseline.
        return unsafe { sse2::find_number_start(src) };
    }
    #[allow(unreachable_code)]
    scalar::find_number_start(src)
}

#[inline]
fn is_start(b: u8) -> bool {
    matches!(b, b'0'..=b'9' | b'(' | b'[' | b'+' | 0xC0..)
}

pub(crate) mod scalar {
    /// Reference implementation (also the fallback).
    pub fn find_number_start(src: &[u8]) -> Option<usize> {
        src.iter().position(|&b| super::is_start(b))
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_op_in_unsafe_fn)] // intrinsics are used freely below
mod sse2 {
    use core::arch::x86_64::*;

    /// Bitmask of the start bytes among 16.
    #[inline]
    unsafe fn start_mask(v: __m128i) -> u32 {
        // Digits: `b ^ 0x30 <=u 9`; high bytes: `max(b, 0xC0) == b`.
        let x = _mm_xor_si128(v, _mm_set1_epi8(0x30));
        let digit = _mm_cmpeq_epi8(_mm_min_epu8(x, _mm_set1_epi8(9)), x);
        let high = _mm_cmpeq_epi8(_mm_max_epu8(v, _mm_set1_epi8(0xC0u8 as i8)), v);
        let paren = _mm_cmpeq_epi8(v, _mm_set1_epi8(b'(' as i8));
        let bracket = _mm_cmpeq_epi8(v, _mm_set1_epi8(b'[' as i8));
        let plus = _mm_cmpeq_epi8(v, _mm_set1_epi8(b'+' as i8));
        let any = _mm_or_si128(
            _mm_or_si128(digit, high),
            _mm_or_si128(paren, _mm_or_si128(bracket, plus)),
        );
        _mm_movemask_epi8(any) as u32
    }

    pub(super) unsafe fn find_number_start(src: &[u8]) -> Option<usize> {
        let mut i = 0usize;
        while i + 16 <= src.len() {
            let v = _mm_loadu_si128(src.as_ptr().add(i) as *const __m128i);
            let m = start_mask(v);
            if m != 0 {
                return Some(i + m.trailing_zeros() as usize);
            }
            i += 16;
        }
        super::scalar::find_number_start(&src[i..]).map(|j| i + j)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agrees_with_scalar() {
        // Every single byte value at every position of a 40-byte buffer of
        // non-start bytes, and random buffers.
        for b in 0..=255u8 {
            for pos in 0..40 {
                let mut buf = [b'a'; 40];
                buf[pos] = b;
                for len in [pos + 1, 40] {
                    assert_eq!(
                        find_number_start(&buf[..len]),
                        scalar::find_number_start(&buf[..len]),
                        "byte {b:#x} at {pos}, len {len}"
                    );
                }
            }
        }
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for len in 0..200 {
            for _ in 0..20 {
                let buf: Vec<u8> = (0..len)
                    .map(|_| {
                        seed ^= seed << 13;
                        seed ^= seed >> 7;
                        seed ^= seed << 17;
                        // Mostly non-start bytes, so the first start lands
                        // anywhere.
                        if seed.is_multiple_of(23) {
                            (seed >> 8) as u8
                        } else {
                            b"abc .,-xyz)]"[(seed >> 8) as usize % 12]
                        }
                    })
                    .collect();
                assert_eq!(find_number_start(&buf), scalar::find_number_start(&buf));
            }
        }
    }
}
