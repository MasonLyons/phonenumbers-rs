//! Number-pattern matching — python `_match` / `_match_national_number`.

use pn_metadata::structs::NumberDesc;

use crate::engine;

/// python `_match(number, pattern, allow_prefix_match)`:
/// the pattern must match from the start of the (digit) string; a full match
/// is required unless prefix matches are allowed.
pub fn match_number_against_pattern(
    number: &str,
    pattern: &str,
    allow_prefix_match: bool,
) -> bool {
    if engine::match_here(pattern, number, false).is_none() {
        return false;
    }
    if engine::fullmatch(pattern, number, false) {
        return true;
    }
    allow_prefix_match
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
    match_number_against_pattern(number, pattern, allow_prefix_match)
}
