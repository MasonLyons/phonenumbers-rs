//! Number string normalization — port of the `_normalize*` family in
//! `phonenumbers.phonenumberutil`.

use crate::engine;
use crate::unicode::unicode_digit;

/// `(?:.*?[A-Za-z]){3}.*` — python `_VALID_ALPHA_PHONE_PATTERN`.
const VALID_ALPHA_PHONE_PATTERN: &str = "(?:.*?[A-Za-z]){3}.*";

/// python `_ALPHA_MAPPINGS` (A-Z → keypad digit).
#[inline]
fn alpha_digit_upper(c: char) -> Option<char> {
    match c {
        'A'..='C' => Some('2'),
        'D'..='F' => Some('3'),
        'G'..='I' => Some('4'),
        'J'..='L' => Some('5'),
        'M'..='O' => Some('6'),
        'P'..='S' => Some('7'),
        'T'..='V' => Some('8'),
        'W'..='Z' => Some('9'),
        _ => None,
    }
}

fn alpha_phone_lookup(c: char) -> Option<char> {
    if c.is_ascii_digit() {
        return Some(c);
    }
    if c.is_ascii() {
        return alpha_digit_upper(c.to_ascii_uppercase());
    }
    // python looks up `char.upper()`: single-char Unicode upper results do
    // map (e.g. 'ı'.upper() == 'I'), multi-char expansions (ß → SS) miss.
    let mut upper = c.to_uppercase();
    let first = upper.next()?;
    if upper.next().is_some() {
        return None;
    }
    alpha_digit_upper(first)
}

fn diallable_lookup(c: char) -> Option<char> {
    if c.is_ascii_digit() || c == '+' || c == '*' || c == '#' {
        Some(c)
    } else {
        None
    }
}

/// python `_normalize_helper`.
fn normalize_helper(
    number: &str,
    map: impl Fn(char) -> Option<char>,
    remove_non_matches: bool,
) -> String {
    let mut out = String::with_capacity(number.len());
    for c in number.chars() {
        if let Some(rep) = map(c) {
            out.push(rep);
        } else if !remove_non_matches {
            out.push(c);
        }
    }
    out
}

/// python `normalize_digits_only`: Nd digits map to their ASCII digit value,
/// everything else is stripped (or kept with `keep_non_digits`).
// Inlined because the out-of-line copy is sensitive to surrounding code
// layout: an unrelated edit to `normalize` made it 35% slower on short input.
#[inline]
pub fn normalize_digits_only(number: &str, keep_non_digits: bool) -> String {
    if number.is_ascii() {
        // ASCII fast path: the only ASCII Nd characters are '0'..='9', which
        // map to themselves, so keeping non-digits is the identity and
        // dropping them is a plain digit compaction.
        if keep_non_digits {
            return number.to_owned();
        }
        if number.len() <= 32 {
            // Below the vector kernel's width (phone numbers): a plain loop.
            let mut digits = Vec::with_capacity(number.len());
            digits.extend(number.bytes().filter(u8::is_ascii_digit));
            // SAFETY: ASCII digits.
            return unsafe { String::from_utf8_unchecked(digits) };
        }
        let mut buf = vec![0u8; number.len()];
        let n = phonenumbers_rs_simd::extract_digits(number.as_bytes(), &mut buf);
        buf.truncate(n);
        return String::from_utf8(buf).expect("ASCII digits are valid UTF-8");
    }
    let mut out = String::with_capacity(number.len());
    for c in number.chars() {
        match unicode_digit(c) {
            Some(v) => out.push((b'0' + v) as char),
            None => {
                if keep_non_digits {
                    out.push(c);
                }
            }
        }
    }
    out
}

/// python `normalize_diallable_chars_only`.
pub fn normalize_diallable_chars_only(number: &str) -> String {
    normalize_helper(number, diallable_lookup, true)
}

/// python `convert_alpha_characters_in_number` (keeps formatting chars).
pub fn convert_alpha_characters_in_number(number: &str) -> String {
    normalize_helper(number, alpha_phone_lookup, false)
}

/// `false` only when `VALID_ALPHA_PHONE_PATTERN` cannot match: it needs
/// three letters, so ASCII text with fewer cannot. (Case-insensitively
/// `[A-Za-z]` also matches U+017F and U+212A, hence the ASCII condition.)
pub(crate) fn may_be_alpha_phone(number: &str) -> bool {
    !number.is_ascii()
        || number
            .bytes()
            .filter(u8::is_ascii_alphabetic)
            .nth(2)
            .is_some()
}

/// python `_normalize`: converts alpha-vanity numbers (3+ letters) via the
/// keypad map, otherwise keeps digits only.
pub fn normalize(number: &str) -> String {
    if may_be_alpha_phone(number) && engine::fullmatch(VALID_ALPHA_PHONE_PATTERN, number, true) {
        normalize_helper(number, alpha_phone_lookup, true)
    } else {
        normalize_digits_only(number, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alpha_vanity() {
        assert_eq!(normalize("1-800-GOOG-411"), "18004664411");
        assert_eq!(normalize("CALL-GOOG"), "22554664");
        // Fewer than three letters: letters are stripped, not converted.
        assert_eq!(normalize("1-800-G411"), "1800411");
    }

    #[test]
    fn digits_only() {
        assert_eq!(normalize("+1 (555) 123-4567"), "15551234567");
        // full-width and arabic-indic digits normalise to ASCII.
        assert_eq!(normalize("\u{FF11}\u{FF12}\u{0660}\u{0669}"), "1209");
        assert_eq!(normalize_digits_only("ab1c2", false), "12");
    }

    #[test]
    fn diallable() {
        assert_eq!(normalize_diallable_chars_only("+1 (555) *3#"), "+1555*3#");
    }

    #[test]
    fn convert_alpha_keeps_format() {
        assert_eq!(
            convert_alpha_characters_in_number("1-800-GOOG"),
            "1-800-4664"
        );
        assert_eq!(convert_alpha_characters_in_number("ı"), "4");
        assert_eq!(convert_alpha_characters_in_number("ß"), "ß");
    }
}
