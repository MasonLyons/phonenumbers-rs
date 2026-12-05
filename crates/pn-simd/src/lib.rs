//! `pn-simd` — runtime-dispatched SIMD kernels used by the phonenumbers-rs
//! hot paths.
//!
//! Every kernel has an exact scalar reference implementation (also used as
//! the fallback when no SIMD extension is available) and differential
//! proptests tying the SIMD variants to the reference:
//!
//! * [`extract_digits`] / [`count_digits`] — ASCII digit compaction
//!   (AVX2 range-classify + bitmask walk / NEON, scalar fallback).
//! * [`ascii_digits_to_u64`] — parallel multiply-add integer parse
//!   (SWAR `fold8`).
//! * [`digit_runs`] — free-text phone-number candidate scanner for
//!   `PhoneNumberMatcher`.
//! * [`lut_accepts`] — branchless nibble-LUT prefix validation against
//!   compiled `PhoneNumberDesc` masks (AVX2 variable-shift variant).
//! * [`find_number_start`] — the next byte that could start a phone number
//!   in free text (SSE2).
//!
//! Runtime detection (`is_x86_feature_detected!`) selects the widest
//! available instruction set; the scalar fallbacks are bit-for-bit identical
//! to the SIMD variants.

mod digits;
mod lut;
mod parse;
mod scan;
mod start;

pub use digits::{all_ascii_digits, count_digits, extract_digits};
pub use lut::lut_accepts;
pub use parse::ascii_digits_to_u64;
pub use scan::digit_runs;
pub use start::find_number_start;

/// Exact scalar references, re-exported so differential tests (and
/// benchmarks) can pin against them.
pub mod reference {
    pub use crate::digits::scalar::extract_digits;
    pub use crate::lut::scalar::lut_accepts;
    pub use crate::parse::scalar::{ascii_digits_to_u64_ref, fold_u64};
    pub use crate::scan::scalar::digit_runs;
    pub use crate::start::scalar::find_number_start;
}
