//! Nibble/positional digit-LUT matching: for each position `k` of the digit
//! string, the LUT row `masks[k]` must have the bit for that digit set.
//!
//! A digit string beyond `masks.len()` positions is accepted (the LUT is a
//! prefix filter; the regex engine has the final say). Digits with value
//! `> 9` are always rejected.

/// LUT prefix validation with the same semantics as
/// `pn_metadata::structs::DigitLut::accepts`.
#[inline]
pub fn lut_accepts(masks: &[u16], digits: &[u8]) -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        if is_x86_feature_detected!("avx2") && digits.len().min(masks.len()) >= 8 {
            // SAFETY: guarded by runtime feature detection.
            return unsafe { avx2::lut_accepts_avx2(masks, digits) };
        }
    }
    #[allow(unreachable_code)]
    scalar::lut_accepts(masks, digits)
}

pub(crate) mod scalar {
    /// Branchless scalar reference (also the fallback).
    pub fn lut_accepts(masks: &[u16], digits: &[u8]) -> bool {
        let n = digits.len().min(masks.len());
        let mut ok = 1u32;
        for k in 0..n {
            let d = digits[k] as u32;
            // (mask >> d) & 1, guarded so that d > 9 fails.
            let bit = ((masks[k] as u32) >> (d & 31)) & 1;
            ok &= bit & ((d < 10) as u32);
        }
        ok == 1
    }
}

#[cfg(target_arch = "x86_64")]
#[allow(unsafe_op_in_unsafe_fn)] // intrinsics are used freely below
mod avx2 {
    use core::arch::x86_64::*;

    /// # Safety
    /// Requires AVX2 support.
    #[target_feature(enable = "avx2")]
    pub unsafe fn lut_accepts_avx2(masks: &[u16], digits: &[u8]) -> bool {
        let n = digits.len().min(masks.len());
        let ones = _mm256_set1_epi32(1);
        let ten = _mm256_set1_epi32(10);
        let mut acc = _mm256_set1_epi32(1);
        let mut k = 0usize;
        while k + 8 <= n {
            let m = _mm256_cvtepu16_epi32(_mm_loadu_si128(
                masks.as_ptr().add(k) as *const __m128i
            ));
            let d = _mm256_cvtepu8_epi32(_mm_loadl_epi8(digits.as_ptr().add(k)));
            // Variable per-lane *right* shift so bit `d` lands in bit 0.
            let bit = _mm256_and_si256(_mm256_srlv_epi32(m, d), ones);
            // Lanes with digit >= 10 must fail.
            let valid = _mm256_cmpgt_epi32(ten, d);
            acc = _mm256_and_si256(acc, _mm256_and_si256(bit, valid));
            k += 8;
        }
        // Every lane's bit 0 must still be set.
        let bits = _mm256_and_si256(acc, ones);
        let all = _mm256_cmpeq_epi32(bits, ones);
        if _mm256_movemask_ps(_mm256_castsi256_ps(all)) as u32 & 0xFF != 0xFF {
            return false;
        }
        super::scalar::lut_accepts(&masks[k..], &digits[k..])
    }

    #[target_feature(enable = "avx2")]
    #[inline]
    unsafe fn _mm_loadl_epi8(p: *const u8) -> __m128i {
        // 8-byte load; callers guarantee 8 readable bytes.
        _mm_loadl_epi64(p as *const __m128i)
    }
}
