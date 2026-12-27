//! Number parsing — faithful port of the parse pipeline in
//! `phonenumbers.phonenumberutil` (python-phonenumbers 9.0.44).

use phonenumbers_rs_metadata::structs::RegionMetadata;

use crate::engine;
use crate::normalize::{normalize, normalize_digits_only};
use crate::region_meta::{
    is_valid_region_code, metadata_for_region, metadata_for_region_or_calling_code,
    region_code_for_country_code, test_number_length, ValidationResult,
};
use crate::unicode::unicode_digit;
use crate::{CountryCodeSource, ErrorType, NumberParseException, PhoneNumber};

const MIN_LENGTH_FOR_NSN: usize = 2;
pub(crate) const MAX_LENGTH_FOR_NSN: usize = 17;
pub(crate) const MAX_LENGTH_COUNTRY_CODE: usize = 3;
pub const MAX_INPUT_STRING_LENGTH: usize = 250;

const PLUS_SIGN: char = '+';
const STAR_SIGN: char = '*';
const RFC3966_EXTN_PREFIX: &str = ";ext=";
const RFC3966_PREFIX: &str = "tel:";
const RFC3966_PHONE_CONTEXT: &str = ";phone-context=";
const RFC3966_ISDN_SUBADDRESS: &str = ";isub=";

// --- character classes (verbatim from python) ------------------------------

pub(crate) const PLUS_CHARS: &str = "+\u{FF0B}";
/// Replaced by [`leading_plus_len`]; kept to test it against.
#[cfg(test)]
const PLUS_CHARS_PATTERN: &str = "[+\u{FF0B}]+";

// --- plain-code equivalents of small regexes --------------------------------
//
// Each is exactly the regex's result, or falls back to the regex; the
// `prechecks_agree_with_regexes` test checks them against the regexes.

/// `re.match(PLUS_CHARS_PATTERN, s)`: byte length of the leading run of
/// plus signs, if there is one.
pub(crate) fn leading_plus_len(s: &str) -> Option<usize> {
    const FULLWIDTH_PLUS: &[u8] = "\u{FF0B}".as_bytes();
    let bytes = s.as_bytes();
    let mut n = 0;
    loop {
        if bytes.get(n) == Some(&b'+') {
            n += 1;
        } else if bytes[n..].starts_with(FULLWIDTH_PLUS) {
            n += FULLWIDTH_PLUS.len();
        } else {
            break;
        }
    }
    (n > 0).then_some(n)
}

/// Byte classes for the scans below, one table lookup per byte.
const EXT: u8 = 1 << 0;
const SIMPLE: u8 = 1 << 1;
const DIGIT: u8 = 1 << 2;
const SLASH: u8 = 1 << 3;

static BYTE_CLASS: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut b = 0usize;
    while b < 256 {
        let c = b as u8;
        let mut class = 0;
        // See `may_contain_extension`.
        if c >= 0x80
            || matches!(
                c.to_ascii_lowercase(),
                b';' | b',' | b'#' | b'~' | b'x' | b'e' | b'a' | b'i'
            )
        {
            class |= EXT;
        }
        // See `valid_phone_number_simple`.
        if c.is_ascii_digit()
            || matches!(
                c,
                b'*' | b'-' | b' ' | b'(' | b')' | b'.' | b'[' | b']' | b'/' | b'~'
            )
        {
            class |= SIMPLE;
        }
        if c.is_ascii_digit() {
            class |= DIGIT;
        }
        if c == b'/' || c == b'\\' {
            class |= SLASH;
        }
        t[b] = class;
        b += 1;
    }
    t
};

#[inline]
fn any_byte_in(s: &str, class: u8) -> bool {
    s.bytes().any(|b| BYTE_CLASS[usize::from(b)] & class != 0)
}

/// `re.search(VALID_START_CHAR_PATTERN, s)`: start of the first plus sign
/// or digit. `\d` includes non-ASCII digits, so non-ASCII text uses the
/// regex.
fn valid_start_char(s: &str) -> Option<usize> {
    // ASCII up to the first plus sign or digit: that is the first match.
    // A non-ASCII character before it could be a plus sign or digit too.
    match s
        .bytes()
        .position(|b| b == b'+' || b.is_ascii_digit() || !b.is_ascii())
    {
        Some(i) if s.as_bytes()[i].is_ascii() => Some(i),
        None => None,
        Some(_) => regex_search(VALID_START_CHAR_PATTERN, s, false).map(|m| m.start),
    }
}

/// `re.search(SECOND_NUMBER_START_PATTERN, s)`: start of a `/ x` or `\ x`
/// marking a second number. Needs a slash or backslash to match.
pub(crate) fn second_number_start(s: &str) -> Option<usize> {
    if !any_byte_in(s, SLASH) {
        return None;
    }
    regex_search(SECOND_NUMBER_START_PATTERN, s, false).map(|m| m.start)
}

/// `false` only when the (case-insensitive) extension pattern cannot match
/// `s`: each of its alternatives needs `;`, `,`, `#`, `~`, an `x`, `e`, `a`
/// or `i` (any case), or a non-ASCII character.
fn may_contain_extension(s: &str) -> bool {
    any_byte_in(s, EXT)
}

pub(crate) const VALID_PUNCTUATION: &str = "-x\u{2010}-\u{2015}\u{2212}\u{30FC}\u{FF0D}-\u{FF0F} \u{00A0}\u{00AD}\u{200B}\u{2060}\u{3000}()\u{FF08}\u{FF09}\u{FF3B}\u{FF3D}.\\[\\]/~\u{2053}\u{223C}\u{FF5E}";

const DIGITS: &str = r"\d";

const VALID_ALPHA: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

const VALID_START_CHAR_PATTERN: &str = "[+\u{FF0B}\\d]";

pub(crate) const SECOND_NUMBER_START_PATTERN: &str = "[\\\\/] *x";

/// python `_VALID_PHONE_NUMBER`.
fn valid_phone_number_pattern() -> &'static str {
    static P: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(build_valid_phone_number_pattern);
    &P
}

fn build_valid_phone_number_pattern() -> String {
    format!(
        "{DIGITS}{{2}}|[{PLUS_CHARS}]*(?:[{VALID_PUNCTUATION}{STAR_SIGN}]*{DIGITS}){{3,}}[{VALID_PUNCTUATION}{STAR_SIGN}{VALID_ALPHA}{DIGITS}]*"
    )
}

// --- extension patterns (verbatim port of `_create_extn_pattern`) ----------

fn extn_digits(max_length: usize) -> String {
    format!("({DIGITS}{{1,{max_length}}})")
}

pub(crate) fn create_extn_pattern(for_parsing: bool) -> String {
    let possible_separators = "[ \u{00A0}\\t,]*";
    let chars_after_label = "[:\\.\u{FF0E}]?[ \u{00A0}\\t,-]*";
    let extn_suffix = "#?";
    let explicit_labels =
        "(?:e?xt(?:ensi(?:o\u{0301}?|\u{00F3}))?n?|\u{FF45}?\u{FF58}\u{FF54}\u{FF4E}?|\u{0434}\u{043E}\u{0431}|anexo)";
    let ambiguous_labels = "(?:[x\u{FF58}#\u{FF03}~\u{FF5E}]|int|\u{FF49}\u{FF4E}\u{FF54})";
    let ambiguous_separator = "[- ]+";

    let rfc_extn = format!("{RFC3966_EXTN_PREFIX}{}", extn_digits(20));
    let explicit_extn = format!(
        "{possible_separators}{explicit_labels}{chars_after_label}{}{extn_suffix}",
        extn_digits(20)
    );
    let ambiguous_extn = format!(
        "{possible_separators}{ambiguous_labels}{chars_after_label}{}{extn_suffix}",
        extn_digits(9)
    );
    let american_style = format!("{ambiguous_separator}{}#", extn_digits(6));

    let mut pattern = format!("{rfc_extn}|{explicit_extn}|{ambiguous_extn}|{american_style}");
    if for_parsing {
        let sep_no_comma = "[ \u{00A0}\\t]*";
        let auto_dialling_label = "(?:,{2}|;)";
        let auto_dialling_extn = format!(
            "{sep_no_comma}{auto_dialling_label}{chars_after_label}{}{extn_suffix}",
            extn_digits(15)
        );
        let only_commas_extn = format!(
            "{sep_no_comma}(?:,)+{chars_after_label}{}{extn_suffix}",
            extn_digits(9)
        );
        pattern = format!("{pattern}|{auto_dialling_extn}|{only_commas_extn}");
    }
    pattern
}

fn extn_pattern_for_parsing() -> &'static str {
    static P: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(build_extn_pattern_for_parsing);
    &P
}

fn build_extn_pattern_for_parsing() -> String {
    format!("(?:{})$", create_extn_pattern(true))
}

fn valid_phone_number_pattern_full() -> &'static str {
    static P: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(build_valid_phone_number_pattern_full);
    &P
}

fn build_valid_phone_number_pattern_full() -> String {
    format!(
        "{}(?:{})?",
        valid_phone_number_pattern(),
        create_extn_pattern(true)
    )
}

// --- python `re` helpers with the right flags ------------------------------

fn regex_search(pattern: &str, text: &str, ci: bool) -> Option<engine::PyMatch> {
    engine::search(pattern, text, ci)
}

#[cfg(test)]
fn regex_match(pattern: &str, text: &str, ci: bool) -> Option<engine::PyMatch> {
    engine::match_here(pattern, text, ci)
}

/// python `re.fullmatch(_VALID_PHONE_NUMBER_PATTERN, number)` — pattern is
/// compiled with IGNORECASE.
fn valid_phone_number_fullmatch(text: &str) -> bool {
    if let Some(viable) = valid_phone_number_simple(text) {
        return viable;
    }
    engine::fullmatch_static_ci(valid_phone_number_pattern_full(), text, true)
}

/// [`valid_phone_number_fullmatch`] in closed form for the common case: ASCII
/// text that, after any leading `+`, is only digits, `*` and the ASCII
/// punctuation `-` ` ` `(` `)` `.` `[` `]` `/` `~` (no letters, so case
/// folding plays no part). On such text the pattern
/// `\d{2}|[+＋]*(?:[punct*]*\d){3,}[punct*alpha\d]*(?:ext)?` matches
/// exactly when the text is two digits, or has at least three digits: the
/// first alternative is only two digits, and the second needs three digits
/// before anything else, the extension included. `None` for other text.
#[inline]
fn valid_phone_number_simple(text: &str) -> Option<bool> {
    let bytes = text.as_bytes();
    let rest = &bytes[bytes.iter().take_while(|&&b| b == b'+').count()..];
    let mut digits = 0usize;
    for &b in rest {
        let class = BYTE_CLASS[usize::from(b)];
        if class & SIMPLE == 0 {
            return None;
        }
        digits += usize::from(class & DIGIT != 0);
    }
    let two_digits = bytes.len() == 2 && digits == 2 && rest.len() == 2;
    Some(two_digits || digits >= 3)
}

/// python `len(number)`: the number of characters.
#[inline]
pub(crate) fn chlen(s: &str) -> usize {
    // Numbers are short. A byte loop beats `chars().count()`, which only
    // gets fast on long strings.
    let bytes = s.as_bytes();
    if bytes.len() <= 64 {
        // Every byte that isn't a UTF-8 continuation byte starts a char.
        bytes.iter().filter(|&&b| (b as i8) >= -0x40).count()
    } else {
        s.chars().count()
    }
}

/// `chlen(s) < n`, counting only when the byte length leaves it open (a
/// char is 1 to 4 bytes).
#[inline]
fn chlen_lt(s: &str, n: usize) -> bool {
    if s.len() < n {
        true
    } else if s.len() >= 4 * n {
        false
    } else {
        chlen(s) < n
    }
}

/// `chlen(s) > n`; see [`chlen_lt`].
#[inline]
fn chlen_gt(s: &str, n: usize) -> bool {
    if s.len() <= n {
        false
    } else if s.len() > 4 * n {
        true
    } else {
        chlen(s) > n
    }
}

// --- pipeline stages --------------------------------------------------------

/// python `_UNWANTED_END_CHAR_PATTERN` search + trim: removes the maximal
/// trailing run of `_` or non-word (non-`#`) characters (`$` additionally
/// permitting a single trailing newline).
pub(crate) fn trim_unwanted_end(number: &str) -> &str {
    // python `(?:_|[^#\w])+$` — `\n` is just another non-word char.
    number.trim_end_matches(|c: char| c != '#' && (c == '_' || !crate::unicode::is_word_char(c)))
}

pub(crate) fn extract_possible_number(number: &str) -> String {
    extract_possible_number_ref(number).to_string()
}

/// [`extract_possible_number`], as a slice of `number`.
fn extract_possible_number_ref(number: &str) -> &str {
    let Some(start) = valid_start_char(number) else {
        return "";
    };
    let mut number = &number[start..];
    // Remove trailing non-alpha non-numerical characters (python
    // `_UNWANTED_END_CHAR_PATTERN`, implemented directly): the match is the
    // maximal run of non-word, non-# characters ending the string (python
    // `$` also permits a single trailing newline).
    // python pattern `(?:_|[^#\w])+$`
    number = trim_unwanted_end(number);
    // Check for extra numbers at the end.
    if let Some(second) = second_number_start(number) {
        number = &number[..second];
    }
    number
}

pub(crate) fn is_viable_phone_number(number: &str) -> bool {
    if chlen_lt(number, MIN_LENGTH_FOR_NSN) {
        return false;
    }
    valid_phone_number_fullmatch(number)
}

pub(crate) fn maybe_strip_extension(number: &str) -> (String, String) {
    let (extension, rest) = maybe_strip_extension_ref(number);
    (extension.to_string(), rest.to_string())
}

/// [`maybe_strip_extension`], as slices of `number`: the extension (empty
/// if none) and the number before it.
fn maybe_strip_extension_ref(number: &str) -> (&str, &str) {
    if !may_contain_extension(number) {
        return ("", number);
    }
    if let Some(m) = regex_search(extn_pattern_for_parsing(), number, true) {
        let before = &number[..m.start];
        if is_viable_phone_number(before) {
            // python: first capturing group that captured digits.
            if let Some((s, e)) = m.groups.iter().skip(1).flatten().next() {
                return (&number[*s..*e], before);
            }
        }
    }
    ("", number)
}

fn check_region_for_parsing(number: &str, default_region: Option<&str>) -> bool {
    if default_region.map(is_valid_region_code) != Some(true) {
        if number.is_empty() {
            return false;
        }
        if leading_plus_len(number).is_none() {
            return false;
        }
    }
    true
}

/// `value.to_string()`, written into `buf`.
fn format_u32(mut value: u32, buf: &mut [u8; 10]) -> &str {
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    std::str::from_utf8(&buf[i..]).expect("ASCII digits")
}

/// [`extract_country_code`] on `number` in place: removes the calling code
/// (if one is found) and returns it, or 0.
fn extract_country_code_in_place(number: &mut String) -> u32 {
    let bytes = number.as_bytes();
    let prefix = bytes.len().min(MAX_LENGTH_COUNTRY_CODE);
    if bytes[..prefix].iter().all(u8::is_ascii_digit) {
        // The ASCII fast path of `extract_country_code`.
        if prefix == 0 || bytes[0] == b'0' {
            return 0;
        }
        let mut value = 0u32;
        let mut code_len = None;
        for (ii, &b) in bytes[..prefix].iter().enumerate() {
            value = value * 10 + u32::from(b - b'0');
            if !phonenumbers_rs_metadata::regions_by_country_code(value).is_empty() {
                code_len = Some(ii + 1);
                break;
            }
        }
        return match code_len {
            Some(n) => {
                number.drain(..n);
                value
            }
            None => 0,
        };
    }
    let (value, rest) = extract_country_code(number);
    if value != 0 {
        *number = rest;
    }
    value
}

/// python `_extract_country_code`: tries prefixes of length 1..=3. python's
/// `int()` also accepts unicode Nd digits.
pub(crate) fn extract_country_code(number: &str) -> (u32, String) {
    // Fast path: callers pass normalised numbers, which are ASCII digits.
    // For an ASCII-digit prefix, chars are bytes and `unicode_digit` is the
    // byte's value, so this is the loop below without collecting chars.
    let bytes = number.as_bytes();
    let prefix = bytes.len().min(MAX_LENGTH_COUNTRY_CODE);
    if bytes[..prefix].iter().all(u8::is_ascii_digit) {
        if prefix == 0 || bytes[0] == b'0' {
            return (0, number.to_string());
        }
        let mut value = 0u32;
        for (ii, &b) in bytes[..prefix].iter().enumerate() {
            value = value * 10 + u32::from(b - b'0');
            if !phonenumbers_rs_metadata::regions_by_country_code(value).is_empty() {
                return (value, number[ii + 1..].to_string());
            }
        }
        return (0, number.to_string());
    }
    let chars: Vec<char> = number.chars().collect();
    if chars.is_empty() || unicode_digit(chars[0]) == Some(0) {
        return (0, number.to_string());
    }
    for ii in 1..=chars.len().min(MAX_LENGTH_COUNTRY_CODE) {
        let mut value: u32 = 0;
        let mut ok = true;
        for &c in &chars[..ii] {
            match unicode_digit(c) {
                Some(d) => value = value * 10 + d as u32,
                None => {
                    ok = false;
                    break;
                }
            }
        }
        if ok && !phonenumbers_rs_metadata::regions_by_country_code(value).is_empty() {
            let rest: String = chars[ii..].iter().collect();
            return (value, rest);
        }
    }
    (0, number.to_string())
}

/// python `_parse_prefix_as_idd`, on `number` in place: strips the
/// international prefix and returns whether it did.
fn parse_prefix_as_idd(idd_pattern: &'static str, number: &mut String) -> bool {
    // Only where the match ends is needed, so no capture groups.
    if let Some(match_end) = engine::match_end_static(idd_pattern, number) {
        // Only strip this if the first digit after the match is not a 0,
        // since country calling codes cannot begin with 0.
        if first_digit_is_zero(&number[match_end..]) {
            return false;
        }
        number.drain(..match_end);
        return true;
    }
    false
}

/// python: the first digit `_CAPTURING_DIGIT_PATTERN` finds in `rest`
/// normalises to `"0"`. When `rest` starts with an ASCII digit, that digit
/// is the first match (`\d` covers every ASCII digit); anything else goes
/// through the regex.
fn first_digit_is_zero(rest: &str) -> bool {
    match rest.as_bytes().first() {
        Some(b) if b.is_ascii_digit() => *b == b'0',
        _ => regex_search(r"(\d)", rest, true).is_some_and(|digit_match| {
            let group = &rest[digit_match.start..digit_match.end];
            normalize_digits_only(group, false) == "0"
        }),
    }
}

fn maybe_strip_i18n_prefix_and_normalize(
    number: &str,
    possible_idd_prefix: &'static str,
) -> (CountryCodeSource, String) {
    if number.is_empty() {
        return (CountryCodeSource::FromDefaultCountry, number.to_string());
    }
    // Check to see if the number begins with one or more plus signs.
    if let Some(end) = leading_plus_len(number) {
        let number = &number[end..];
        return (CountryCodeSource::FromNumberWithPlusSign, normalize(number));
    }
    // Attempt to parse the first digits as an international prefix.
    let mut number = normalize(number);
    if parse_prefix_as_idd(possible_idd_prefix, &mut number) {
        (CountryCodeSource::FromNumberWithIdd, number)
    } else {
        (CountryCodeSource::FromDefaultCountry, number)
    }
}

fn match_national_number(
    number: &str,
    desc: Option<&phonenumbers_rs_metadata::structs::NumberDesc>,
) -> bool {
    // python `_match_national_number` with allow_prefix_match = false.
    crate::matching::match_national_number(number, desc, false)
}

/// python `_maybe_strip_national_prefix_carrier_code`.
pub(crate) fn maybe_strip_national_prefix_carrier_code(
    number: &str,
    metadata: &RegionMetadata,
) -> (String, String, bool) {
    let strip = strip_national_prefix_carrier_code_ref(number, metadata);
    (
        strip.carrier.to_string(),
        strip.national.into_owned(),
        strip.stripped,
    )
}

/// [`maybe_strip_national_prefix_carrier_code`] without copying: the
/// carrier code and the national number are slices of `number` unless the
/// region's transform rule rewrote it.
struct NationalPrefixStrip<'a> {
    carrier: &'a str,
    national: std::borrow::Cow<'a, str>,
    stripped: bool,
}

/// How to turn the number a [`NationalPrefixStrip`] came from into its
/// national number.
enum Replacement {
    /// Drop this many leading bytes.
    DropPrefix(usize),
    /// Replace it outright (the transform rule rewrote it).
    With(String),
}

impl NationalPrefixStrip<'_> {
    /// `number` must be the string this strip was computed from.
    fn into_replacement(self, number: &str) -> Replacement {
        match self.national {
            // Always a suffix of `number` (the part after the prefix).
            std::borrow::Cow::Borrowed(rest) => Replacement::DropPrefix(number.len() - rest.len()),
            std::borrow::Cow::Owned(rewritten) => Replacement::With(rewritten),
        }
    }
}

impl Replacement {
    fn apply(self, number: &mut String) {
        match self {
            Replacement::DropPrefix(n) => {
                number.drain(..n);
            }
            Replacement::With(rewritten) => *number = rewritten,
        }
    }
}

fn strip_national_prefix_carrier_code_ref<'a>(
    number: &'a str,
    metadata: &RegionMetadata,
) -> NationalPrefixStrip<'a> {
    let unchanged = NationalPrefixStrip {
        carrier: "",
        national: number.into(),
        stripped: false,
    };
    let possible_national_prefix = metadata.national_prefix_for_parsing;
    if number.is_empty() || possible_national_prefix.is_none_or(|p| p.is_empty()) {
        return unchanged;
    }
    let npfp = possible_national_prefix.unwrap();
    let general_desc = Some(metadata.general_desc);
    let transform_rule = metadata.national_prefix_transform_rule.unwrap_or("");
    if transform_rule.is_empty() && npfp.bytes().all(|b| b.is_ascii_digit()) {
        // A literal digit prefix has no capture groups or transform rule, so
        // it can be stripped directly without compiling or running a regex.
        let Some(rest) = number.strip_prefix(npfp) else {
            return unchanged;
        };
        let is_viable_original_number = match_national_number(number, general_desc);
        let national_number_match = match_national_number(rest, general_desc);
        if is_viable_original_number && !national_number_match {
            return unchanged;
        }
        return NationalPrefixStrip {
            carrier: "",
            national: rest.into(),
            stripped: true,
        };
    }
    let Some(prefix_match) = engine::match_here_static(npfp, number, false) else {
        return unchanged;
    };
    let is_viable_original_number = match_national_number(number, general_desc);
    let num_groups = prefix_match.groups.len() - 1;
    let last_group_idx = prefix_match.groups.len() - 1;
    if transform_rule.is_empty() || prefix_match.groups[last_group_idx].is_none() {
        let rest = &number[prefix_match.end..];
        let national_number_match = match_national_number(rest, general_desc);
        if is_viable_original_number && !national_number_match {
            return unchanged;
        }
        let mut carrier = "";
        if num_groups > 0 && prefix_match.groups[last_group_idx].is_some() {
            if let Some((s, e)) = prefix_match.groups[1] {
                carrier = &number[s..e];
            }
        }
        return NationalPrefixStrip {
            carrier,
            national: rest.into(),
            stripped: true,
        };
    }
    // Transformation branch.
    let transformed = engine::sub_static(npfp, transform_rule, number, false, Some(1))
        .unwrap_or_else(|| number.to_string());
    let national_number_match = match_national_number(&transformed, general_desc);
    if is_viable_original_number && !national_number_match {
        return unchanged;
    }
    let mut carrier = "";
    if num_groups > 1 {
        if let Some((s, e)) = prefix_match.groups[1] {
            carrier = &number[s..e];
        }
    }
    NationalPrefixStrip {
        carrier,
        national: transformed.into(),
        stripped: true,
    }
}

/// python `_maybe_extract_country_code`.
fn maybe_extract_country_code(
    number: &str,
    metadata: Option<&RegionMetadata>,
    keep_raw_input: bool,
    numobj: &mut PhoneNumber,
) -> Result<(u32, String), NumberParseException> {
    if number.is_empty() {
        return Ok((0, String::new()));
    }
    let possible_country_idd_prefix = metadata
        .and_then(|m| m.international_prefix)
        .unwrap_or("NonMatch");
    let (country_code_source, mut full_number) =
        maybe_strip_i18n_prefix_and_normalize(number, possible_country_idd_prefix);
    if keep_raw_input {
        numobj.country_code_source = country_code_source;
    }
    if country_code_source != CountryCodeSource::FromDefaultCountry {
        if !chlen_gt(&full_number, MIN_LENGTH_FOR_NSN) {
            return Err(NumberParseException::new(
                ErrorType::TooShortAfterIdd,
                "Phone number had an IDD, but after this was not long enough to be a viable phone number.",
            ));
        }
        let potential_country_code = extract_country_code_in_place(&mut full_number);
        if potential_country_code != 0 {
            numobj.country_code = Some(potential_country_code);
            return Ok((potential_country_code, full_number));
        }
        return Err(NumberParseException::new(
            ErrorType::InvalidCountryCode,
            "Country calling code supplied was not recognised.",
        ));
    } else if let Some(metadata) = metadata {
        let default_country_code = metadata.country_code;
        let mut cc_buf = [0u8; 10];
        let default_country_code_str = format_u32(default_country_code, &mut cc_buf);
        if full_number.starts_with(default_country_code_str) {
            let general_desc = metadata.general_desc;
            let after_code = &full_number[default_country_code_str.len()..];
            let strip = strip_national_prefix_carrier_code_ref(after_code, metadata);
            if (!match_national_number(&full_number, Some(general_desc))
                && match_national_number(&strip.national, Some(general_desc)))
                || test_number_length(
                    &full_number,
                    metadata,
                    crate::region_meta::PhoneNumberType::Unknown,
                ) == ValidationResult::TooLong
            {
                let replacement = strip.into_replacement(after_code);
                let code_len = default_country_code_str.len();
                full_number.drain(..code_len);
                replacement.apply(&mut full_number);
                if keep_raw_input {
                    numobj.country_code_source = CountryCodeSource::FromNumberWithoutPlusSign;
                }
                numobj.country_code = Some(default_country_code);
                return Ok((default_country_code, full_number));
            }
        }
    }
    numobj.country_code = Some(0);
    Ok((0, full_number))
}

fn set_italian_leading_zeros_for_phone_number(national_number: &str, numobj: &mut PhoneNumber) {
    if national_number.starts_with('0') && chlen_gt(national_number, 1) {
        let len = chlen(national_number);
        numobj.italian_leading_zero = Some(true);
        // python: count zeros from index 1, stopping before the last digit.
        let number_of_leading_zeros = 1 + national_number
            .chars()
            .skip(1)
            .take(len - 2)
            .take_while(|&c| c == '0')
            .count();
        if number_of_leading_zeros != 1 {
            numobj.number_of_leading_zeros = Some(number_of_leading_zeros as u32);
        }
    }
}

// --- RFC3966 ---------------------------------------------------------------

const RFC3966_VISUAL_SEPARATOR: &str = r"[\-\.\(\)]?";

fn rfc3966_global_number_digits() -> String {
    let phone_digit = format!("({DIGITS}|{RFC3966_VISUAL_SEPARATOR})");
    format!("\\+{phone_digit}*{DIGITS}{phone_digit}*")
}

fn rfc3966_domainname() -> String {
    let alphanum = format!("{VALID_ALPHA}{DIGITS}");
    let domain_label = format!("[{alphanum}]+(\\-+[{alphanum}]+)*");
    let top_label = format!("[{VALID_ALPHA}][{alphanum}]*(\\-+[{alphanum}]+)*");
    format!("({domain_label}\\.)*{top_label}\\.?")
}

fn extract_phone_context(number: &str, index_of_phone_context: Option<usize>) -> Option<String> {
    let index = index_of_phone_context?;
    let start = index + RFC3966_PHONE_CONTEXT.len();
    if start >= number.len() {
        return Some(String::new());
    }
    let rest = &number[start..];
    match rest.find(';') {
        Some(end) => Some(rest[..end].to_string()),
        None => Some(rest.to_string()),
    }
}

fn is_phone_context_valid(phone_context: Option<&str>) -> bool {
    match phone_context {
        None => true,
        Some(c) => {
            if c.is_empty() {
                return false;
            }
            engine::fullmatch(&rfc3966_global_number_digits(), c, false)
                || engine::fullmatch(&rfc3966_domainname(), c, false)
        }
    }
}

/// `text.find(needle)` for a needle starting with `;`: most numbers have no
/// `;` at all, which a byte scan finds out faster than a substring search.
#[inline]
fn find_semicolon_param(text: &str, needle: &str) -> Option<usize> {
    debug_assert!(needle.starts_with(';'));
    if text.as_bytes().contains(&b';') {
        text.find(needle)
    } else {
        None
    }
}

fn build_national_number_for_parsing(
    number: &str,
) -> Result<std::borrow::Cow<'_, str>, NumberParseException> {
    use std::borrow::Cow;
    let index_of_phone_context = find_semicolon_param(number, RFC3966_PHONE_CONTEXT);
    let phone_context = extract_phone_context(number, index_of_phone_context);
    if !is_phone_context_valid(phone_context.as_deref()) {
        return Err(NumberParseException::new(
            ErrorType::NotANumber,
            "The phone-context value is invalid",
        ));
    }
    let mut national_number: Cow<'_, str>;
    if let Some(ctx) = phone_context {
        let mut owned = String::new();
        if ctx.starts_with(PLUS_SIGN) {
            owned = ctx;
        }
        let index_of_rfc3966_prefix = number.find(RFC3966_PREFIX);
        let index_of_national_number = index_of_rfc3966_prefix
            .map(|i| i + RFC3966_PREFIX.len())
            .unwrap_or(0);
        let ctx_index = index_of_phone_context.unwrap();
        if index_of_national_number < ctx_index {
            owned.push_str(&number[index_of_national_number..ctx_index]);
        }
        national_number = Cow::Owned(owned);
    } else {
        national_number = Cow::Borrowed(extract_possible_number_ref(number));
    }
    if let Some(index_of_isdn) = find_semicolon_param(&national_number, RFC3966_ISDN_SUBADDRESS) {
        if index_of_isdn > 0 {
            national_number = match national_number {
                Cow::Borrowed(s) => Cow::Borrowed(&s[..index_of_isdn]),
                Cow::Owned(mut s) => {
                    s.truncate(index_of_isdn);
                    Cow::Owned(s)
                }
            };
        }
    }
    Ok(national_number)
}

// --- public entry point ------------------------------------------------------

/// python `parse(number, region, keep_raw_input)`.
pub fn parse(
    number: &str,
    region: Option<&str>,
    keep_raw_input: bool,
) -> Result<PhoneNumber, NumberParseException> {
    parse_inner(number, region, keep_raw_input, true)
}

/// python `parse(..., _check_region=False)` used by the matcher.
pub fn parse_without_region_check(
    number: &str,
    region: Option<&str>,
    keep_raw_input: bool,
) -> Result<PhoneNumber, NumberParseException> {
    parse_inner(number, region, keep_raw_input, false)
}

fn parse_inner(
    number: &str,
    region: Option<&str>,
    keep_raw_input: bool,
    check_region: bool,
) -> Result<PhoneNumber, NumberParseException> {
    let mut numobj = PhoneNumber::new();
    // python raises "The phone number supplied was None." only for `None`
    // (see the Python binding); an empty string fails the viability check.
    if chlen_gt(number, MAX_INPUT_STRING_LENGTH) {
        return Err(NumberParseException::new(
            ErrorType::TooLong,
            "The string supplied was too long to parse.",
        ));
    }

    let national_number_buf = build_national_number_for_parsing(number)?;
    let national_number: &str = &national_number_buf;

    if !is_viable_phone_number(national_number) {
        return Err(NumberParseException::new(
            ErrorType::NotANumber,
            "The string supplied did not seem to be a phone number.",
        ));
    }

    if check_region && !check_region_for_parsing(national_number, region) {
        return Err(NumberParseException::new(
            ErrorType::InvalidCountryCode,
            "Missing or invalid default region.",
        ));
    }
    if keep_raw_input {
        numobj.raw_input = Some(number.to_string());
    }

    let (extension, national_number) = maybe_strip_extension_ref(national_number);
    if !extension.is_empty() {
        numobj.extension = Some(extension.to_string());
    }

    // `region.upper()`, copying only when it changes anything.
    let region_upper = region.map(|r| -> std::borrow::Cow<'_, str> {
        if r.bytes().any(|b| !b.is_ascii() || b.is_ascii_lowercase()) {
            r.to_uppercase().into()
        } else {
            r.into()
        }
    });
    let region = region_upper.as_deref();
    let mut metadata: Option<&'static RegionMetadata> = region.and_then(metadata_for_region);

    let country_code: u32;
    let mut normalized_national_number: String;
    let extraction =
        maybe_extract_country_code(national_number, metadata, keep_raw_input, &mut numobj);
    if let Err(e) = extraction {
        if e.error_type == ErrorType::InvalidCountryCode {
            if let Some(end) = leading_plus_len(national_number) {
                // Strip the plus-char, and try again.
                let retry = maybe_extract_country_code(
                    &national_number[end..],
                    metadata,
                    keep_raw_input,
                    &mut numobj,
                )?;
                country_code = retry.0;
                normalized_national_number = retry.1;
                if country_code == 0 {
                    return Err(NumberParseException::new(
                        ErrorType::InvalidCountryCode,
                        "Could not interpret numbers after plus-sign.",
                    ));
                }
            } else {
                return Err(e);
            }
        } else {
            return Err(e);
        }
    } else {
        let (cc, norm) = extraction.unwrap();
        country_code = cc;
        normalized_national_number = norm;
    }

    if country_code != 0 {
        let number_region = region_code_for_country_code(country_code);
        if Some(number_region) != region {
            metadata = metadata_for_region_or_calling_code(country_code, number_region);
        }
    } else {
        // The default-country path returns the normalized number it already
        // computed. Only an empty extraction result needs the fallback.
        if normalized_national_number.is_empty() {
            normalized_national_number = normalize(national_number);
        }
        if let Some(md) = metadata {
            let cc = md.country_code;
            numobj.country_code = Some(cc);
        } else if keep_raw_input {
            numobj.country_code_source = CountryCodeSource::Unspecified;
        }
    }

    if chlen_lt(&normalized_national_number, MIN_LENGTH_FOR_NSN) {
        return Err(NumberParseException::new(
            ErrorType::TooShortNsn,
            "The string supplied is too short to be a phone number.",
        ));
    }
    if let Some(md) = metadata {
        let strip = strip_national_prefix_carrier_code_ref(&normalized_national_number, md);
        let validation_result = test_number_length(
            &strip.national,
            md,
            crate::region_meta::PhoneNumberType::Unknown,
        );
        if !matches!(
            validation_result,
            ValidationResult::TooShort
                | ValidationResult::IsPossibleLocalOnly
                | ValidationResult::InvalidLength
        ) {
            if keep_raw_input && !strip.carrier.is_empty() {
                numobj.preferred_domestic_carrier_code = Some(strip.carrier.to_string());
            }
            let replacement = strip.into_replacement(&normalized_national_number);
            replacement.apply(&mut normalized_national_number);
        }
    }
    let len_national_number = chlen(&normalized_national_number);
    if len_national_number < MIN_LENGTH_FOR_NSN {
        return Err(NumberParseException::new(
            ErrorType::TooShortNsn,
            "The string supplied is too short to be a phone number.",
        ));
    }
    if len_national_number > MAX_LENGTH_FOR_NSN {
        return Err(NumberParseException::new(
            ErrorType::TooLong,
            "The string supplied is too long to be a phone number.",
        ));
    }
    set_italian_leading_zeros_for_phone_number(&normalized_national_number, &mut numobj);
    // Digits-only and at most MAX_LENGTH_FOR_NSN long here, so the SWAR
    // kernel always applies; `str::parse` keeps the exact old semantics for
    // anything it rejects.
    numobj.national_number = Some(
        phonenumbers_rs_simd::ascii_digits_to_u64(normalized_national_number.as_bytes())
            .or_else(|| normalized_national_number.parse::<u64>().ok())
            .unwrap_or(0),
    );
    Ok(numobj)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pn(num: &str, region: Option<&str>) -> PhoneNumber {
        parse(num, region, true).expect("parse ok")
    }

    /// The general (char-by-char) form of `extract_country_code`.
    fn extract_country_code_reference(number: &str) -> (u32, String) {
        let chars: Vec<char> = number.chars().collect();
        if chars.is_empty() || unicode_digit(chars[0]) == Some(0) {
            return (0, number.to_string());
        }
        for ii in 1..=chars.len().min(MAX_LENGTH_COUNTRY_CODE) {
            let mut value: u32 = 0;
            let mut ok = true;
            for &c in &chars[..ii] {
                match unicode_digit(c) {
                    Some(d) => value = value * 10 + d as u32,
                    None => {
                        ok = false;
                        break;
                    }
                }
            }
            if ok && !phonenumbers_rs_metadata::regions_by_country_code(value).is_empty() {
                return (value, chars[ii..].iter().collect());
            }
        }
        (0, number.to_string())
    }

    #[test]
    fn extract_country_code_fast_path_agrees() {
        // Every digit string up to 4 long, then longer ones and ones mixing
        // in non-ASCII digits and other characters.
        let mut cases: Vec<String> = Vec::new();
        for len in 0..=4u32 {
            for n in 0..10u32.pow(len) {
                cases.push(format!("{n:0w$}", w = len as usize));
            }
        }
        for s in [
            "16502530000",
            "4420718827",
            "8801234",
            "\u{0661}\u{0662}3",
            "1\u{0662}34",
            "12a45",
            "+44",
            "",
            "0",
        ] {
            cases.push(s.to_string());
        }
        for s in &cases {
            assert_eq!(
                extract_country_code(s),
                extract_country_code_reference(s),
                "{s:?}"
            );
        }
    }

    #[test]
    fn simple_viability_agrees_with_regex() {
        // Random strings mostly from the closed form's alphabet, with a few
        // characters it must leave to the regex.
        const ALPHABET: &[char] = &[
            '+', '+', '0', '1', '5', '9', '9', '*', '-', ' ', '(', ')', '.', '[', ']', '/', '~',
            'x', 'X', 'e', ';', '#', '\u{FF0B}', '\u{0661}', '\u{00A0}', ',', '\n',
        ];
        let mut state = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let (mut simple, mut viable) = (0, 0);
        for i in 0..200_000 {
            // Short strings from the first 17 characters only, which the
            // closed form always answers; then longer, mixed ones.
            let (len, alphabet) = if i < 100_000 {
                ((next() % 10) as usize, &ALPHABET[..17])
            } else {
                ((next() % 16) as usize, ALPHABET)
            };
            let s: String = (0..len)
                .map(|_| alphabet[(next() % alphabet.len() as u64) as usize])
                .collect();
            let expected = engine::fullmatch_static_ci(valid_phone_number_pattern_full(), &s, true);
            if let Some(got) = valid_phone_number_simple(&s) {
                simple += 1;
                viable += usize::from(got);
                assert_eq!(got, expected, "{s:?}");
            }
        }
        assert!(
            simple > 70_000 && viable > 10_000,
            "{simple} simple, {viable} viable"
        );
    }

    #[test]
    fn prechecks_agree_with_regexes() {
        // Random strings over an alphabet with every character the
        // prechecks special-case, plus ones that only match via Unicode
        // rules: non-ASCII digits, and U+017F / U+212A, which match
        // `[A-Za-z]` case-insensitively.
        const ALPHABET: &[char] = &[
            '+', '\u{FF0B}', '0', '7', '\u{0661}', '\u{FF13}', ' ', '/', '\\', 'x', 'X', ';', ',',
            '#', '~', 'e', 'E', 'a', 'i', 'n', 't', 'b', 'Z', '\u{017F}', '\u{212A}', '\u{00E1}',
            '\u{FF58}', '\u{0434}', '-', '(', ')', '.', '=', '\n', '\u{00A0}',
        ];
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut checked_ext = 0;
        for _ in 0..50_000 {
            let len = (next() % 14) as usize;
            let s: String = (0..len)
                .map(|_| ALPHABET[(next() % ALPHABET.len() as u64) as usize])
                .collect();
            assert_eq!(
                leading_plus_len(&s),
                regex_match(PLUS_CHARS_PATTERN, &s, false).map(|m| m.end),
                "plus {s:?}"
            );
            assert_eq!(
                valid_start_char(&s),
                regex_search(VALID_START_CHAR_PATTERN, &s, false).map(|m| m.start),
                "start {s:?}"
            );
            assert_eq!(
                second_number_start(&s),
                regex_search(SECOND_NUMBER_START_PATTERN, &s, false).map(|m| m.start),
                "second {s:?}"
            );
            let ext = regex_search(extn_pattern_for_parsing(), &s, true);
            if ext.is_some() {
                checked_ext += 1;
                assert!(may_contain_extension(&s), "extension {s:?}");
            }
            if engine::fullmatch("(?:.*?[A-Za-z]){3}.*", &s, true) {
                assert!(crate::normalize::may_be_alpha_phone(&s), "alpha {s:?}");
            }
            assert_eq!(
                valid_phone_number_fullmatch(&s),
                engine::fullmatch_static_ci(valid_phone_number_pattern_full(), &s, true),
                "viable {s:?}"
            );
        }
        assert!(checked_ext > 1000, "only {checked_ext} extension matches");
    }

    #[test]
    fn us_parse() {
        let n = pn("6502530000", Some("US"));
        assert_eq!(n.country_code, Some(1));
        assert_eq!(n.national_number, Some(6502530000));
        assert_eq!(n.country_code_source, CountryCodeSource::FromDefaultCountry);
        assert_eq!(n.raw_input.as_deref(), Some("6502530000"));

        let n = pn("+1 650 253 0000", None);
        assert_eq!(n.country_code, Some(1));
        assert_eq!(n.national_number, Some(6502530000));
        assert_eq!(
            n.country_code_source,
            CountryCodeSource::FromNumberWithPlusSign
        );
    }

    #[test]
    fn italy_leading_zero() {
        let n = pn("+3902123456789", None);
        assert_eq!(n.country_code, Some(39));
        assert_eq!(n.national_number, Some(2123456789));
        assert_eq!(n.italian_leading_zero, Some(true));
    }

    #[test]
    fn extension_and_carrier() {
        let n = pn("1-800-FOO-BAR-1234 ext. 5678", Some("US"));
        assert_eq!(n.extension.as_deref(), Some("5678"));
        assert_eq!(n.national_number, Some(8003662271234));
    }

    #[test]
    fn full_width_extension_labels() {
        // python's label is `ｅ?ｘｔｎ?`: the `ｎ` is optional too.
        for text in [
            "650-253-0000 \u{FF58}\u{FF54} 123",
            "650-253-0000 \u{FF45}\u{FF58}\u{FF54}123",
            "650-253-0000 \u{FF45}\u{FF58}\u{FF54}\u{FF4E}123",
        ] {
            let n = parse(text, Some("US"), false).unwrap();
            assert_eq!(n.national_number, Some(6_502_530_000), "{text:?}");
            assert_eq!(n.extension.as_deref(), Some("123"), "{text:?}");
        }
    }

    #[test]
    fn german_national_prefix_strip() {
        let n = pn("030 123456", Some("DE"));
        assert_eq!(n.country_code, Some(49));
        assert_eq!(n.national_number, Some(30123456));
    }

    #[test]
    fn error_cases() {
        assert_eq!(
            parse("", Some("US"), false).unwrap_err().error_type,
            ErrorType::NotANumber
        );
        // "12" matches the two-digit alternative of VALID_PHONE_NUMBER and is
        // accepted against the US default country code (parity-checked).
        let n = parse("12", Some("US"), false).unwrap();
        assert_eq!((n.country_code, n.national_number), (Some(1), Some(12)));
        assert!(parse("1", Some("US"), false).is_err());
        assert_eq!(
            parse("0011", None, false).unwrap_err().error_type,
            ErrorType::InvalidCountryCode
        );
        assert_eq!(
            parse("+0011", None, false).unwrap_err().error_type,
            ErrorType::InvalidCountryCode
        );
        assert!(parse("6502530000", None, false).is_err());
    }
}
