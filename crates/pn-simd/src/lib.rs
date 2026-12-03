//! `pn-simd` — runtime-dispatched SIMD kernels used by the phonenumbers-rs
//! hot paths.
//!
//! Kernels (implemented in milestone 2, each with an exact scalar reference
//! implementation and proptest-based differential equivalence tests):
//!
//! * [`extract_digits_simd`] — ASCII digit compaction (AVX2 `pshufb`+`pmovmskb`
//!   / NEON `vqtbl1q_u8`, BMI2 `pext` fast path).
//! * [`ascii_digits_to_u64_simd`] — parallel multiply-add integer parse.
//! * [`scan_candidates_simd`] — free-text phone-number candidate scanner for
//!   `PhoneNumberMatcher`.
//! * [`match_nibble_lut`] — branchless nibble-LUT prefix validation against
//!   compiled `PhoneNumberDesc` masks.
//!
//! [macro@std::arch::is_x86_feature_detected] / `std::arch::new_streaming`
//! style runtime detection selects the widest available instruction set at
//! process start; the scalar fallbacks are bit-for-bit identical.
