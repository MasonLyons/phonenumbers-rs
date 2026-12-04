//! Number-pattern matching — python `_match` / `_match_national_number`.

use phonenumbers_rs_metadata::structs::{DigitLut, NumberDesc};

use crate::engine;

/// python `_match(number, pattern, allow_prefix_match)`:
/// the pattern must match from the start of the (digit) string; a full match
/// is required unless prefix matches are allowed.
pub fn match_number_against_pattern(number: &str, pattern: &str, allow_prefix_match: bool) -> bool {
    if allow_prefix_match {
        engine::is_match_here(pattern, number, false)
    } else {
        engine::fullmatch(pattern, number, false)
    }
}

/// python `_match_national_number`.
pub fn match_national_number(
    number: &str,
    desc: Option<&NumberDesc>,
    allow_prefix_match: bool,
) -> bool {
    let Some(desc) = desc else { return false };
    let Some(pattern) = desc.national_number_pattern else {
        return false;
    };
    if pattern.is_empty() {
        return false;
    }
    // Cheap per-position digit check before the regex. Only valid for full
    // matches: with `allow_prefix_match` the regex may match a prefix whose
    // continuation the LUT knows nothing about.
    if !allow_prefix_match {
        if let Some(lut) = desc.pattern_lut {
            if !lut_may_match(lut, number) {
                return false;
            }
        }
    }
    // Metadata patterns are `'static`: use the address-keyed cache.
    if allow_prefix_match {
        engine::is_match_here_static(pattern, number)
    } else {
        engine::fullmatch_static(pattern, number)
    }
}

/// `false` only when `lut` proves the desc's pattern cannot full-match
/// `number`. LUTs are supersets of their pattern's language over ASCII digit
/// strings (see `tests/lut_soundness.rs`), so any other input is passed
/// through to the regex.
#[inline]
fn lut_may_match(lut: &DigitLut, number: &str) -> bool {
    let bytes = number.as_bytes();
    if !phonenumbers_rs_simd::all_ascii_digits(bytes) {
        return true;
    }
    // LUTs are at most 16 positions deep; checking fewer positions than the
    // LUT has only weakens the filter, never makes it unsound.
    let mut values = [0u8; 16];
    let n = bytes.len().min(lut.masks.len()).min(values.len());
    for (v, &b) in values.iter_mut().zip(&bytes[..n]) {
        *v = b - b'0';
    }
    lut.accepts(&values[..n])
}
