//! ASCII digit compaction: `src` with non-digit bytes dropped.

/// True iff every byte of `src` is an ASCII digit.
#[inline]
pub fn all_ascii_digits(src: &[u8]) -> bool {
    if src.len() <= 32 {
        // Phone numbers: eight bytes at a time beats calling the vector
        // kernel, which can't be inlined and only helps from 32 bytes.
        return all_ascii_digits_short(src);
    }
    count_digits(src) == src.len()
}

/// [`all_ascii_digits`] eight bytes at a time (SWAR), stopping at the
/// first word with a non-digit.
#[inline]
fn all_ascii_digits_short(src: &[u8]) -> bool {
    const HIGH: u64 = 0xF0F0_F0F0_F0F0_F0F0;
    const ZEROS: u64 = 0x3030_3030_3030_3030;
    const SIXES: u64 = 0x0606_0606_0606_0606;
    // A byte is a digit iff its high nibble is 3 and adding 6 leaves it 3
    // (0x3A..=0x3F carry into 0x4_). The first test passing bounds every
    // byte by 0x3F, so the addition can't carry between bytes.
    let is_digits = |w: u64| w & HIGH == ZEROS && w.wrapping_add(SIXES) & HIGH == ZEROS;
    let mut chunks = src.chunks_exact(8);
    for chunk in &mut chunks {
        if !is_digits(u64::from_le_bytes(chunk.try_into().expect("8 bytes"))) {
            return false;
        }
    }
    let rest = chunks.remainder();
    // Pad the tail with '0' bytes, which pass.
    let mut word = [b'0'; 8];
    word[..rest.len()].copy_from_slice(rest);
    is_digits(u64::from_le_bytes(word))
}

/// Number of ASCII digit bytes in `src`.
#[inline]
pub fn count_digits(src: &[u8]) -> usize {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") {
            // SAFETY: guarded by runtime feature detection.
            return unsafe { avx2::count_digits_avx2(src) };
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is baseline on aarch64.
        return unsafe { neon::count_digits_neon(src) };
    }
    #[allow(unreachable_code)]
    scalar::count_digits(src)
}

/// Copies the ASCII digit bytes of `src` into the front of `dst`, returning
/// how many were written. `dst` must be at least `src.len()` bytes long.
#[inline]
pub fn extract_digits(src: &[u8], dst: &mut [u8]) -> usize {
    debug_assert!(
        dst.len() >= src.len(),
        "extract_digits destination too small"
    );
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") {
            // SAFETY: guarded by runtime feature detection.
            return unsafe { avx2::extract_digits_avx2(src, dst) };
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        // SAFETY: NEON is baseline on aarch64.
        return unsafe { neon::extract_digits_neon(src, dst) };
    }
    #[allow(unreachable_code)]
    scalar::extract_digits(src, dst)
}

pub(crate) mod scalar {
    #[inline]
    pub fn count_digits(src: &[u8]) -> usize {
        src.iter().filter(|&&b| b.is_ascii_digit()).count()
    }

    pub fn extract_digits(src: &[u8], dst: &mut [u8]) -> usize {
        let mut w = 0usize;
        for &b in src {
            if b.is_ascii_digit() {
                if w < dst.len() {
                    dst[w] = b;
                }
                w += 1;
            }
        }
        w.min(dst.len())
    }
}

// ---------------------------------------------------------------------------
// AVX2

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_op_in_unsafe_fn)] // intrinsics are used freely below
mod avx2 {
    use core::arch::x86_64::*;

    /// Classifies 32 bytes into a digit bitmask: bit i set iff byte i is in
    /// `0x30..=0x39` (`b ^ 0x30 <=u 9`, unsigned <= via `min_epu8`).
    #[target_feature(enable = "avx2")]
    #[inline]
    unsafe fn digit_mask_32(v: __m256i) -> u32 {
        // `b ^ 0x30 <=u 9` iff `b` is an ASCII digit (xor is bijective, so
        // only the ten digits map into 0..=9).
        let x = _mm256_xor_si256(v, _mm256_set1_epi8(0x30));
        let le9 = _mm256_cmpeq_epi8(_mm256_min_epu8(x, _mm256_set1_epi8(9)), x);
        _mm256_movemask_epi8(le9) as u32
    }

    /// # Safety
    /// Requires AVX2 support.
    #[target_feature(enable = "avx2")]
    pub unsafe fn count_digits_avx2(src: &[u8]) -> usize {
        let mut n = 0usize;
        let mut i = 0usize;
        while i + 32 <= src.len() {
            let v = _mm256_loadu_si256(src.as_ptr().add(i) as *const __m256i);
            n += digit_mask_32(v).count_ones() as usize;
            i += 32;
        }
        n + super::scalar::count_digits(&src[i..])
    }

    /// # Safety
    /// Requires AVX2 support.
    #[target_feature(enable = "avx2")]
    pub unsafe fn extract_digits_avx2(src: &[u8], dst: &mut [u8]) -> usize {
        let mut i = 0usize;
        let mut w = 0usize;
        while i + 32 <= src.len() {
            let v = _mm256_loadu_si256(src.as_ptr().add(i) as *const __m256i);
            let mut mask = digit_mask_32(v);
            while mask != 0 && w < dst.len() {
                let bit = mask.trailing_zeros();
                dst[w] = src[i + bit as usize];
                w += 1;
                mask &= mask - 1;
            }
            i += 32;
        }
        let w2 = w.min(dst.len());
        w += super::scalar::extract_digits(&src[i..], &mut dst[w2..]);
        w
    }
}

// ---------------------------------------------------------------------------
// NEON (aarch64 baseline)

#[cfg(target_arch = "aarch64")]
#[allow(unsafe_op_in_unsafe_fn)] // intrinsics are used freely below
mod neon {
    use core::arch::aarch64::*;

    #[target_feature(enable = "neon")]
    #[inline]
    unsafe fn digit_mask_16(v: uint8x16_t) -> u16 {
        // `b ^ 0x30 <=u 9` iff `b` is an ASCII digit.
        let x = veorq_u8(v, vdupq_n_u8(0x30));
        let digit = vcleq_u8(x, vdupq_n_u8(9));
        // Compress 16 predicate bytes to 16 bits.
        let magic_arr = [1u8, 2, 4, 8, 16, 32, 64, 128, 1, 2, 4, 8, 16, 32, 64, 128];
        let magic = vld1q_u8(magic_arr.as_ptr());
        let masked = vandq_u8(digit, magic);
        let pair16 = vpaddq_u8(masked, masked);
        let quad64 = vpaddq_u8(pair16, pair16);
        let octet = vpaddq_u8(quad64, quad64);
        let bytes = vget_low_u8(octet);
        let lo = vget_lane_u8(bytes, 0) as u16;
        let hi = vget_lane_u8(bytes, 1) as u16;
        lo | (hi << 8)
    }

    /// # Safety
    /// NEON is baseline on aarch64.
    #[target_feature(enable = "neon")]
    pub unsafe fn count_digits_neon(src: &[u8]) -> usize {
        let mut n = 0usize;
        let mut i = 0usize;
        while i + 16 <= src.len() {
            let v = vld1q_u8(src.as_ptr().add(i));
            n += digit_mask_16(v).count_ones() as usize;
            i += 16;
        }
        n + super::scalar::count_digits(&src[i..])
    }

    /// # Safety
    /// NEON is baseline on aarch64.
    #[target_feature(enable = "neon")]
    pub unsafe fn extract_digits_neon(src: &[u8], dst: &mut [u8]) -> usize {
        let mut i = 0usize;
        let mut w = 0usize;
        while i + 16 <= src.len() {
            let v = vld1q_u8(src.as_ptr().add(i));
            let mut mask = digit_mask_16(v);
            while mask != 0 && w < dst.len() {
                let bit = mask.trailing_zeros();
                dst[w] = src[i + bit as usize];
                w += 1;
                mask &= mask - 1;
            }
            i += 16;
        }
        let w2 = w.min(dst.len());
        w += super::scalar::extract_digits(&src[i..], &mut dst[w2..]);
        w
    }
}
