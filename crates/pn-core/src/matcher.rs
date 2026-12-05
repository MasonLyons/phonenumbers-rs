//! Number matching (`find_numbers`) — port of `phonenumbers.phonenumbermatcher`.

use phonenumbers_rs_metadata::structs::NumberFormat;

use crate::engine;
use crate::format::{format_nsn_using_pattern, format_number, PhoneNumberFormat};
use crate::normalize::normalize_digits_only;
use crate::number::PhoneNumber;
use crate::parse::{
    create_extn_pattern, maybe_strip_national_prefix_carrier_code, trim_unwanted_end,
    MAX_LENGTH_COUNTRY_CODE, MAX_LENGTH_FOR_NSN, VALID_PUNCTUATION,
};
use crate::region_meta::region_code_for_country_code;
use crate::unicode;
use crate::validation::{
    is_number_match, is_possible_number, is_valid_number, national_significant_number,
    ndd_prefix_for_region, MatchType,
};
use crate::CountryCodeSource;

pub const DEFAULT_LENIENCY: Leniency = Leniency::Valid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhoneNumberMatcherError {
    NegativeTries,
}

/// python `Leniency`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum Leniency {
    Possible = 0,
    Valid = 1,
    StrictGrouping = 2,
    ExactGrouping = 3,
}

// --- pattern construction (verbatim from python) ---------------------------

const OPENING_PARENS: &str = "(\\[\u{FF08}\u{FF3B}";
const CLOSING_PARENS: &str = ")\\]\u{FF09}\u{FF3D}";

fn non_parens() -> &'static str {
    static P: std::sync::LazyLock<String> = std::sync::LazyLock::new(build_non_parens);
    &P
}

fn build_non_parens() -> String {
    format!("[^{OPENING_PARENS}{CLOSING_PARENS}]")
}

fn matching_brackets_pattern() -> &'static str {
    static P: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(build_matching_brackets_pattern);
    &P
}

fn build_matching_brackets_pattern() -> String {
    let np = non_parens();
    format!(
        "(?:[{OPENING_PARENS}])?(?:{np}+[{CLOSING_PARENS}])?{np}+(?:[{OPENING_PARENS}]{np}+[{CLOSING_PARENS}]){{0,3}}{np}*"
    )
}

fn punctuation_pattern() -> &'static str {
    static P: std::sync::LazyLock<String> = std::sync::LazyLock::new(build_punctuation_pattern);
    &P
}

fn build_punctuation_pattern() -> String {
    format!("[{VALID_PUNCTUATION}]{{0,4}}")
}

fn digit_sequence_pattern() -> &'static str {
    static P: std::sync::LazyLock<String> = std::sync::LazyLock::new(build_digit_sequence_pattern);
    &P
}

fn build_digit_sequence_pattern() -> String {
    format!(r"\d{{1,{}}}", MAX_LENGTH_FOR_NSN + MAX_LENGTH_COUNTRY_CODE)
}

fn lead_class() -> &'static str {
    static P: std::sync::LazyLock<String> = std::sync::LazyLock::new(build_lead_class);
    &P
}

fn build_lead_class() -> String {
    format!("[{OPENING_PARENS}{}]", crate::parse::PLUS_CHARS)
}

fn matching_pattern() -> &'static str {
    static P: std::sync::LazyLock<String> = std::sync::LazyLock::new(build_matching_pattern);
    &P
}

fn build_matching_pattern() -> String {
    let lead = lead_class();
    let punct = punctuation_pattern();
    let digits = digit_sequence_pattern();
    let extn = create_extn_pattern(false);
    format!(
        "(?:{lead}{punct}){{0,2}}{digits}(?:{punct}{digits}){{0,{}}}(?:{extn})?",
        MAX_LENGTH_FOR_NSN + MAX_LENGTH_COUNTRY_CODE
    )
}

fn pub_pages_pattern() -> &'static str {
    static P: std::sync::LazyLock<String> = std::sync::LazyLock::new(build_pub_pages_pattern);
    &P
}

fn build_pub_pages_pattern() -> String {
    r"\d{1,5}-+\d{1,5}\s{0,4}\(\d{1,4}".to_string()
}

fn slash_separated_dates_pattern() -> &'static str {
    static P: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(build_slash_separated_dates_pattern);
    &P
}

fn build_slash_separated_dates_pattern() -> String {
    r"(?:(?:[0-3]?\d/[01]?\d)|(?:[01]?\d/[0-3]?\d))/(?:[12]\d)?\d{2}".to_string()
}

fn time_stamps_pattern() -> &'static str {
    static P: std::sync::LazyLock<String> = std::sync::LazyLock::new(build_time_stamps_pattern);
    &P
}

fn build_time_stamps_pattern() -> String {
    r"[12]\d{3}[-/]?[01]\d[-/]?[0-3]\d +[0-2]\d$".to_string()
}

fn time_stamps_suffix_pattern() -> &'static str {
    static P: std::sync::LazyLock<String> =
        std::sync::LazyLock::new(build_time_stamps_suffix_pattern);
    &P
}

fn build_time_stamps_suffix_pattern() -> String {
    r":[0-5]\d".to_string()
}

const INNER_MATCHES_PATTERNS: [&str; 6] = [
    r"/+(.*)",
    r"(\([^(]*)",
    r"(?:\s-|-\s)\s*(.+)",
    "[\u{2012}-\u{2015}\u{FF0D}]\\s*(.+)",
    r"\.+\s*([^.]+)",
    r"\s+(\S+)",
];

/// Which characters a candidate contains, for skipping patterns that can't
/// match it.
struct CandidateChars {
    ascii: bool,
    slash: bool,
    space: bool,
    dash: bool,
    open_paren: bool,
    /// Any of `(`, `)`, `[`, `]`.
    bracket: bool,
}

impl CandidateChars {
    fn scan(candidate: &str) -> Self {
        let mut c = Self {
            ascii: true,
            slash: false,
            space: false,
            dash: false,
            open_paren: false,
            bracket: false,
        };
        for &b in candidate.as_bytes() {
            match b {
                b'/' => c.slash = true,
                b' ' => c.space = true,
                b'-' => c.dash = true,
                b'(' => {
                    c.open_paren = true;
                    c.bracket = true;
                }
                b')' | b'[' | b']' => c.bracket = true,
                0x80.. => c.ascii = false,
                _ => {}
            }
        }
        c
    }
}

/// Bit `i` is clear only when `INNER_MATCHES_PATTERNS[i]` can't match
/// anywhere in `candidate`, because it lacks a character every match of
/// that pattern contains: `/`, `(`, `-`, a non-ASCII dash, `.`, and
/// whitespace (ASCII `\t`..`\r` and space; every other `\s` character is
/// non-ASCII). Any non-ASCII byte sets the bits that a non-ASCII character
/// could satisfy.
fn inner_match_prefilter(candidate: &str) -> u8 {
    let mut present = 0u8;
    for &b in candidate.as_bytes() {
        present |= match b {
            b'/' => 1 << 0,
            b'(' => 1 << 1,
            b'-' => 1 << 2,
            b'.' => 1 << 4,
            b'\t'..=b'\r' | b' ' => 1 << 5,
            0x80.. => 1 << 3 | 1 << 5,
            _ => 0,
        };
    }
    present
}

// --- verification helpers ---------------------------------------------------

fn verify(
    leniency: Leniency,
    numobj: &PhoneNumber,
    candidate: &str,
    matcher: &PhoneNumberMatcher,
) -> bool {
    match leniency {
        Leniency::Possible => is_possible_number(numobj),
        Leniency::Valid => {
            if !is_valid_number(numobj) || !contains_only_valid_x_chars(numobj, candidate) {
                return false;
            }
            is_national_prefix_present_if_required(numobj)
        }
        Leniency::StrictGrouping => verify_strict_grouping(numobj, candidate, matcher),
        Leniency::ExactGrouping => verify_exact_grouping(numobj, candidate, matcher),
    }
}

fn verify_strict_grouping(
    numobj: &PhoneNumber,
    candidate: &str,
    matcher: &PhoneNumberMatcher,
) -> bool {
    if !is_valid_number(numobj)
        || !contains_only_valid_x_chars(numobj, candidate)
        || contains_more_than_one_slash_in_national_number(numobj, candidate)
        || !is_national_prefix_present_if_required(numobj)
    {
        return false;
    }
    matcher.check_number_grouping_is_valid(numobj, candidate, &all_number_groups_remain_grouped)
}

fn verify_exact_grouping(
    numobj: &PhoneNumber,
    candidate: &str,
    matcher: &PhoneNumberMatcher,
) -> bool {
    if !is_valid_number(numobj)
        || !contains_only_valid_x_chars(numobj, candidate)
        || contains_more_than_one_slash_in_national_number(numobj, candidate)
        || !is_national_prefix_present_if_required(numobj)
    {
        return false;
    }
    matcher.check_number_grouping_is_valid(
        numobj,
        candidate,
        &all_number_groups_are_exactly_present,
    )
}

fn all_number_groups_remain_grouped(
    numobj: &PhoneNumber,
    normalized_candidate: &str,
    formatted_number_groups: &[String],
) -> bool {
    let nc: Vec<char> = normalized_candidate.chars().collect();
    let mut from_index: i64 = 0;
    if numobj.country_code_source != CountryCodeSource::FromDefaultCountry {
        // First skip the country code if the normalized candidate contained it.
        let country_code = numobj.country_code.unwrap_or(0).to_string();
        let cc: Vec<char> = country_code.chars().collect();
        // python str.find(...) + len(cc); find == -1 -> len(cc) - 1
        from_index = find_chars(&nc, &cc, 0).map(|i| i as i64).unwrap_or(-1) + cc.len() as i64;
    }
    // Check each group of consecutive digits is not broken into separate
    // groupings in the candidate string.
    for (ii, group) in formatted_number_groups.iter().enumerate() {
        let gi: Vec<char> = group.chars().collect();
        let start = if from_index < 0 {
            find_chars(&nc, &gi, 0)
        } else {
            let fi = (from_index as usize).min(nc.len());
            find_chars(&nc, &gi, fi)
        };
        let Some(idx) = start else {
            return false;
        };
        from_index = idx as i64 + gi.len() as i64;
        if ii == 0 && (from_index as usize) < nc.len() {
            // We are at the position right after the NDC.
            let region = region_code_for_country_code(numobj.country_code.unwrap_or(0));
            if ndd_prefix_for_region(region, true).is_some()
                && unicode::py_isdigit(nc[from_index as usize])
            {
                // There is no formatting symbol after the NDC: accept only if
                // the number has no formatting at all (apart from extensions).
                let nsn = national_significant_number(numobj);
                let tail: String = nc[((from_index - gi.len() as i64).max(0)) as usize..]
                    .iter()
                    .collect();
                return tail.starts_with(&nsn);
            }
        }
    }
    // Make sure we haven't mistakenly used the extension to match the last
    // group of the subscriber number; extensions cannot contain formatting.
    let tail: String = if from_index < 0 {
        nc.iter().collect()
    } else if (from_index as usize) < nc.len() {
        nc[from_index as usize..].iter().collect()
    } else {
        String::new()
    };
    let ext = numobj.extension.clone().unwrap_or_default();
    tail.contains(&ext)
}

fn find_chars(hay: &[char], needle: &[char], from: usize) -> Option<usize> {
    if needle.is_empty() {
        return Some(from.min(hay.len()));
    }
    if from > hay.len() || hay.len() - from < needle.len() {
        return None;
    }
    (from..=hay.len() - needle.len()).find(|&i| &hay[i..i + needle.len()] == needle)
}

fn split_on_non_digits(text: &str) -> Vec<String> {
    // python re.split("(?:\D+)", text) keeping leading/trailing empties.
    if text.is_ascii() {
        return split_on_non_digits_ascii(text);
    }
    split_on_non_digits_unicode(text)
}

/// ASCII fast path over the SIMD digit-run scanner. The text alternates
/// digit runs and non-digit runs; `re.split` yields the digit run before each
/// non-digit run ("" if the text starts with one), then the trailing digit
/// run ("" if the text ends with a non-digit run).
fn split_on_non_digits_ascii(text: &str) -> Vec<String> {
    let len = text.len();
    let mut out = Vec::new();
    let mut last_run: Option<(usize, usize)> = None;
    phonenumbers_rs_simd::digit_runs(text.as_bytes(), |start, end| {
        if last_run.is_none() && start > 0 {
            out.push(String::new());
        }
        if end < len {
            out.push(text[start..end].to_owned());
        }
        last_run = Some((start, end));
        true
    });
    match last_run {
        // The trailing digit run is not followed by a separator, so the
        // callback left it for here.
        Some((start, end)) if end == len => out.push(text[start..end].to_owned()),
        Some(_) => out.push(String::new()),
        None if len == 0 => out.push(String::new()),
        None => out.extend([String::new(), String::new()]),
    }
    out
}

fn split_on_non_digits_unicode(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut i = 0;
    while i < chars.len() {
        if unicode_digit_local(chars[i]).is_some() {
            cur.push(chars[i]);
            i += 1;
        } else {
            let start = i;
            while i < chars.len() && unicode_digit_local(chars[i]).is_none() {
                i += 1;
            }
            out.push(std::mem::take(&mut cur));
            let _ = start;
        }
    }
    out.push(cur);
    out
}

#[inline]
fn unicode_digit_local(c: char) -> Option<u8> {
    crate::unicode::unicode_digit(c)
}

fn all_number_groups_are_exactly_present(
    numobj: &PhoneNumber,
    normalized_candidate: &str,
    formatted_number_groups: &[String],
) -> bool {
    let candidate_groups = split_on_non_digits(normalized_candidate);
    let mut candidate_number_group_index = if numobj.extension.is_some() {
        candidate_groups.len() as i64 - 2
    } else {
        candidate_groups.len() as i64 - 1
    };
    let nsn = national_significant_number(numobj);
    if candidate_groups.len() == 1
        || (candidate_number_group_index >= 0
            && candidate_groups[candidate_number_group_index as usize].contains(&nsn))
    {
        return true;
    }
    let mut formatted_number_group_index = formatted_number_groups.len() as i64 - 1;
    while formatted_number_group_index > 0 && candidate_number_group_index >= 0 {
        if candidate_groups[candidate_number_group_index as usize]
            != formatted_number_groups[formatted_number_group_index as usize]
        {
            return false;
        }
        formatted_number_group_index -= 1;
        candidate_number_group_index -= 1;
    }
    candidate_number_group_index >= 0
        && candidate_groups[candidate_number_group_index as usize]
            .ends_with(&formatted_number_groups[0])
}

fn get_national_number_groups_without_pattern(numobj: &PhoneNumber) -> Vec<String> {
    let rfc3966_format = format_number(numobj, PhoneNumberFormat::Rfc3966);
    let end_index = rfc3966_format.find(';').unwrap_or(rfc3966_format.len());
    // The country-code will have a '-' following it.
    let start_index = rfc3966_format.find('-').map(|i| i + 1).unwrap_or(0);
    rfc3966_format[start_index..end_index]
        .split('-')
        .map(str::to_string)
        .collect()
}

fn get_national_number_groups(
    numobj: &PhoneNumber,
    formatting_pattern: &NumberFormat,
) -> Vec<String> {
    let nsn = national_significant_number(numobj);
    format_nsn_using_pattern(&nsn, formatting_pattern, PhoneNumberFormat::Rfc3966, None)
        .split('-')
        .map(str::to_string)
        .collect()
}

fn contains_more_than_one_slash_in_national_number(numobj: &PhoneNumber, candidate: &str) -> bool {
    let Some(first_slash) = candidate.find('/') else {
        return false;
    };
    let Some(second_slash) = candidate[first_slash + 1..].find('/') else {
        return false;
    };
    let second_slash = first_slash + 1 + second_slash;
    let candidate_has_country_code = matches!(
        numobj.country_code_source,
        CountryCodeSource::FromNumberWithPlusSign | CountryCodeSource::FromNumberWithoutPlusSign
    );
    if candidate_has_country_code
        && normalize_digits_only(&candidate[..first_slash], false)
            == numobj.country_code.unwrap_or(0).to_string()
    {
        return candidate[second_slash + 1..].contains('/');
    }
    true
}

fn contains_only_valid_x_chars(numobj: &PhoneNumber, candidate: &str) -> bool {
    let chars: Vec<char> = candidate.chars().collect();
    let mut ii = 0usize;
    while ii + 1 < chars.len() {
        if chars[ii] == 'x' || chars[ii] == 'X' {
            let next_char = chars[ii + 1];
            if next_char == 'x' || next_char == 'X' {
                ii += 1;
                let tail: String = chars[ii..].iter().collect();
                if is_number_match(numobj, &tail) != MatchType::NsnMatch {
                    return false;
                }
            } else if normalize_digits_only(&chars[ii..].iter().collect::<String>(), false)
                != numobj.extension.clone().unwrap_or_default()
            {
                return false;
            }
        }
        ii += 1;
    }
    true
}

fn is_national_prefix_present_if_required(numobj: &PhoneNumber) -> bool {
    if numobj.country_code_source != CountryCodeSource::FromDefaultCountry {
        return true;
    }
    let phone_number_region = region_code_for_country_code(numobj.country_code.unwrap_or(0));
    let Some(metadata) = crate::region_meta::metadata_for_region(phone_number_region) else {
        return true;
    };
    let national_number = national_significant_number(numobj);
    let format_rule =
        crate::format::choose_formatting_pattern_static(metadata.number_format, &national_number);
    if let Some(rule) = format_rule {
        if let Some(npfr) = rule.national_prefix_formatting_rule {
            if !npfr.is_empty() {
                if rule.national_prefix_optional_when_formatting {
                    return true;
                }
                if crate::format::formatting_rule_has_first_group_only(Some(npfr)) {
                    // National prefix not needed for this number.
                    return true;
                }
                let raw_input =
                    normalize_digits_only(numobj.raw_input.as_deref().unwrap_or(""), false);
                let (_carrier, _rest, stripped) =
                    maybe_strip_national_prefix_carrier_code(&raw_input, metadata);
                return stripped;
            }
        }
    }
    true
}

// --- public matcher API -----------------------------------------------------

/// python `PhoneNumberMatch`: start is a code-point index into the searched
/// text.
#[derive(Debug, Clone)]
pub struct PhoneNumberMatch {
    pub start: usize,
    pub length: usize,
    pub raw_string: String,
    pub number: PhoneNumber,
}

impl PhoneNumberMatch {
    pub fn end(&self) -> usize {
        self.start + self.length
    }
}

/// python `PhoneNumberMatcher`.
pub struct PhoneNumberMatcher {
    /// Code points, for python-style indexing; empty when the text is
    /// ASCII, where code points and bytes coincide.
    text: Vec<char>,
    /// Length of the text in code points.
    text_len: usize,
    /// The same text as UTF-8, for the regex engine.
    text_utf8: String,
    preferred_region: Option<String>,
    leniency: Leniency,
    max_tries: i64,
    min_candidate_length: usize,
    search_index: usize,
}

impl PhoneNumberMatcher {
    pub fn new(
        text: &str,
        region: Option<&str>,
        leniency: Leniency,
        max_tries: i64,
        min_candidate_length: usize,
    ) -> Result<Self, PhoneNumberMatcherError> {
        if max_tries < 0 {
            return Err(PhoneNumberMatcherError::NegativeTries);
        }
        let (chars, text_len) = text_code_points(text);
        Ok(Self {
            text: chars,
            text_len,
            text_utf8: text.to_owned(),
            preferred_region: region.map(|r| r.to_uppercase()),
            leniency,
            max_tries,
            min_candidate_length,
            search_index: 0,
        })
    }

    pub fn with_defaults(text: &str, region: Option<&str>) -> Self {
        let (chars, text_len) = text_code_points(text);
        Self {
            text: chars,
            text_len,
            text_utf8: text.to_owned(),
            preferred_region: region.map(|r| r.to_uppercase()),
            leniency: Leniency::Valid,
            max_tries: 65535,
            min_candidate_length: 1,
            search_index: 0,
        }
    }

    /// `text[cp:]` (code-point index).
    fn text_from(&self, cp: usize) -> &str {
        &self.text_utf8[self.cp_to_byte(cp)..]
    }

    fn is_ascii(&self) -> bool {
        self.text_len == self.text_utf8.len()
    }

    /// The code point at index `cp` (< `text_len`).
    fn char_at(&self, cp: usize) -> char {
        if self.is_ascii() {
            char::from(self.text_utf8.as_bytes()[cp])
        } else {
            self.text[cp]
        }
    }

    fn cp_to_byte(&self, cp: usize) -> usize {
        if self.is_ascii() {
            cp.min(self.text_utf8.len())
        } else {
            cp_to_byte(&self.text_utf8, cp)
        }
    }

    fn byte_to_cp(&self, byte: usize) -> usize {
        if self.is_ascii() {
            byte.min(self.text_utf8.len())
        } else {
            byte_to_cp(&self.text_utf8, byte)
        }
    }

    /// python `has_next`/`next` combined.
    pub fn next_match(&mut self) -> Option<PhoneNumberMatch> {
        self.find(self.search_index)
            .inspect(|m| self.search_index = m.end())
    }

    fn find(&mut self, index: usize) -> Option<PhoneNumberMatch> {
        let mut byte_index = self.cp_to_byte(index);
        let mut matches = self.next_candidate(byte_index);
        while self.max_tries > 0 {
            let Some((m_start, m_end)) = matches else {
                break;
            };
            let start_cp = self.byte_to_cp(m_start);
            let candidate_full = self.text_utf8[m_start..m_end].to_string();

            // Check for extra numbers at the end.
            let candidate = match crate::parse::second_number_start(&candidate_full) {
                Some(end) => candidate_full[..end].to_string(),
                None => candidate_full,
            };
            let candidate_len = candidate.chars().count();

            if candidate_len >= self.min_candidate_length {
                let extracted = self.extract_match(&candidate, start_cp);
                if extracted.is_some() {
                    return extracted;
                }
                self.max_tries -= 1;
            }
            byte_index = m_start + candidate.chars().map(char::len_utf8).sum::<usize>();
            matches = self.next_candidate(byte_index);
        }
        None
    }

    /// The bounds of `re.search(MATCHING_PATTERN, text, pos)`, without
    /// running the regex over text that can't start a match. A match starts
    /// with a digit, a plus sign or an opening bracket, so the pattern is
    /// only tried, anchored, where one of those could begin; the first
    /// anchored match is the leftmost match the search would find. Capture
    /// groups aren't needed, which lets the regex use its fastest engines.
    fn next_candidate(&self, pos: usize) -> Option<(usize, usize)> {
        let text = &self.text_utf8;
        let bytes = text.as_bytes();
        let mut pos = pos;
        loop {
            // Any byte that starts a non-ASCII character could be a Unicode
            // digit or a full-width bracket or plus sign.
            let offset = phonenumbers_rs_simd::find_number_start(bytes.get(pos..)?)?;
            pos += offset;
            if let Some(bounds) =
                engine::match_bounds_at_static(matching_pattern(), text, true, pos)
            {
                return Some(bounds);
            }
            pos += next_cp(text, pos);
        }
    }

    fn extract_match(&mut self, candidate: &str, offset: usize) -> Option<PhoneNumberMatch> {
        // Each pattern needs a character the scan looks for: a `/`, and a
        // space.
        let chars = CandidateChars::scan(candidate);
        if chars.slash
            && engine::search_static(slash_separated_dates_pattern(), candidate, false).is_some()
        {
            return None;
        }
        if chars.space && engine::search_static(time_stamps_pattern(), candidate, false).is_some() {
            let following = self.text_from(offset + candidate.chars().count());
            if engine::is_match_here_static(time_stamps_suffix_pattern(), following) {
                return None;
            }
        }
        if let Some(m) = self.parse_and_verify(candidate, offset) {
            return Some(m);
        }
        self.extract_inner_match(candidate, offset)
    }

    fn extract_inner_match(&mut self, candidate: &str, offset: usize) -> Option<PhoneNumberMatch> {
        let present = inner_match_prefilter(candidate);
        for (i, pattern) in INNER_MATCHES_PATTERNS.into_iter().enumerate() {
            if present & (1 << i) == 0 {
                // The pattern can't match anywhere in the candidate.
                continue;
            }
            let mut group_match = engine::search_static(pattern, candidate, false);
            let mut is_first_match = true;
            while let Some(gm) = group_match {
                if self.max_tries <= 0 {
                    break;
                }
                if is_first_match {
                    let group = trim_unwanted_end(&candidate[..gm.start]);
                    if let Some(m) = self.parse_and_verify(&group, offset) {
                        return Some(m);
                    }
                    self.max_tries -= 1;
                    is_first_match = false;
                }
                let Some((g1s, g1e)) = gm.groups.get(1).copied().flatten() else {
                    break;
                };
                let group = trim_unwanted_end(&candidate[g1s..g1e]);
                let inner_offset = byte_to_cp(candidate, g1s);
                if let Some(m) = self.parse_and_verify(&group, offset + inner_offset) {
                    return Some(m);
                }
                self.max_tries -= 1;
                let next = gm.start + next_cp(candidate, gm.start);
                group_match = engine::search_at_static(pattern, candidate, false, next);
            }
        }
        None
    }

    fn parse_and_verify(&self, candidate: &str, offset: usize) -> Option<PhoneNumberMatch> {
        // brackets must match and this shouldn't be a publication page.
        let chars = CandidateChars::scan(candidate);
        let brackets_match = if chars.ascii && !chars.bracket {
            // The pattern's `[^brackets]+` then takes the whole candidate.
            !candidate.is_empty()
        } else {
            engine::fullmatch_static(matching_brackets_pattern(), candidate)
        };
        // A publication page needs a `-` and a `(`.
        if !brackets_match
            || (chars.dash
                && chars.open_paren
                && engine::search_static(pub_pages_pattern(), candidate, false).is_some())
        {
            return None;
        }
        if self.leniency >= Leniency::Valid {
            if offset > 0 {
                // python `_LEAD_CLASS.match(candidate)`: one opening bracket
                // or plus sign.
                let leads = matches!(
                    candidate.chars().next(),
                    Some('(' | '[' | '+' | '\u{FF08}' | '\u{FF3B}' | '\u{FF0B}')
                );
                debug_assert_eq!(leads, engine::is_match_here_static(lead_class(), candidate));
                if !leads {
                    let previous_char = self.char_at(offset - 1);
                    if is_invalid_punctuation_symbol(previous_char)
                        || is_latin_letter(previous_char)
                    {
                        return None;
                    }
                }
            }
            let last_char_index = offset + candidate.chars().count();
            if last_char_index < self.text_len {
                let next_char = self.char_at(last_char_index);
                if is_invalid_punctuation_symbol(next_char) || is_latin_letter(next_char) {
                    return None;
                }
            }
        }
        let mut numobj =
            crate::parse::parse(candidate, self.preferred_region.as_deref(), true).ok()?;
        if verify(self.leniency, &numobj, candidate, self) {
            numobj.country_code_source = CountryCodeSource::Unspecified;
            numobj.raw_input = None;
            numobj.preferred_domestic_carrier_code = None;
            Some(PhoneNumberMatch {
                start: offset,
                length: candidate.chars().count(),
                raw_string: candidate.to_string(),
                number: numobj,
            })
        } else {
            None
        }
    }

    fn check_number_grouping_is_valid(
        &self,
        numobj: &PhoneNumber,
        candidate: &str,
        checker: &dyn Fn(&PhoneNumber, &str, &[String]) -> bool,
    ) -> bool {
        let normalized_candidate = normalize_digits_only(candidate, true);
        let formatted_number_groups = get_national_number_groups_without_pattern(numobj);
        if checker(numobj, &normalized_candidate, &formatted_number_groups) {
            return true;
        }
        let alternate_formats =
            phonenumbers_rs_metadata::alt_formats(numobj.country_code.unwrap_or(0));
        let nsn = national_significant_number(numobj);
        for alternate_format in alternate_formats {
            if !alternate_format.leading_digits_pattern.is_empty() {
                // There is only one leading digits pattern for alternate formats.
                let pattern = alternate_format.leading_digits_pattern[0];
                if !engine::is_match_here_static(pattern, &nsn) {
                    continue;
                }
            }
            let groups = get_national_number_groups(numobj, alternate_format);
            if checker(numobj, &normalized_candidate, &groups) {
                return true;
            }
        }
        false
    }
}

/// python `phonenumbers.find_numbers`: eagerly collect all matches.
pub fn find_numbers(
    text: &str,
    region: Option<&str>,
    leniency: Leniency,
    max_tries: i64,
    min_candidate_length: usize,
) -> Vec<PhoneNumberMatch> {
    let mut matcher =
        PhoneNumberMatcher::new(text, region, leniency, max_tries, min_candidate_length)
            .expect("valid matcher params");
    let mut out = Vec::new();
    while let Some(m) = matcher.next_match() {
        out.push(m);
    }
    out
}

// --- helpers ---------------------------------------------------------------

/// The text's code points (none if it is ASCII; see
/// [`PhoneNumberMatcher::char_at`]) and their number.
fn text_code_points(text: &str) -> (Vec<char>, usize) {
    if text.is_ascii() {
        (Vec::new(), text.len())
    } else {
        let chars: Vec<char> = text.chars().collect();
        let len = chars.len();
        (chars, len)
    }
}

fn is_latin_letter(letter: char) -> bool {
    // python matcher `_is_latin_letter`.
    if !unicode::is_letter(letter) && !unicode::is_non_spacing_mark(letter) {
        return false;
    }
    unicode::in_latin_blocks(letter)
}

fn is_invalid_punctuation_symbol(character: char) -> bool {
    character == '%' || unicode::is_currency_symbol(character)
}

fn cp_to_byte(s: &str, cp_index: usize) -> usize {
    s.char_indices()
        .nth(cp_index)
        .map(|(i, _)| i)
        .unwrap_or(s.len())
}

fn byte_to_cp(s: &str, byte_index: usize) -> usize {
    s[..byte_index.min(s.len())].chars().count()
}

/// Size in bytes of the character starting at byte position `pos`.
fn next_cp(s: &str, pos: usize) -> usize {
    s[pos..].chars().next().map(|c| c.len_utf8()).unwrap_or(1)
}

#[cfg(test)]
mod tests {
    /// `next_candidate` against the plain unanchored search it replaces,
    /// from every start position of a mix of texts.
    #[test]
    fn inner_match_prefilter_is_sound() {
        // Random strings over the characters the prefilter looks for and
        // Unicode ones that match `\s` or the dash class.
        let alphabet: Vec<char> =
            "0123456789 /(-.\t\n\r\x0b\x0c\x1fa)\u{A0}\u{2003}\u{3000}\u{2012}\u{2015}\u{FF0D}\u{2010}é"
                .chars()
                .collect();
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut matched = [0usize; 6];
        for i in 0..60_000 {
            let len = i % 12;
            let mut t = String::new();
            for _ in 0..len {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                t.push(alphabet[(seed % alphabet.len() as u64) as usize]);
            }
            let present = super::inner_match_prefilter(&t);
            for (k, pattern) in super::INNER_MATCHES_PATTERNS.into_iter().enumerate() {
                if super::engine::search_static(pattern, &t, false).is_some() {
                    matched[k] += 1;
                    assert!(present & (1 << k) != 0, "pattern {k} on {t:?}");
                }
            }
        }
        assert!(matched.iter().all(|&n| n > 500), "{matched:?}");
    }

    #[test]
    fn bracket_pairs_after_the_first_group() {
        // python `_MATCHING_BRACKETS` allows up to three adjacent bracket
        // pairs after the first group: `1 (784) 266-1234` matches as a
        // whole.
        let ms = super::find_numbers(
            "call 1 (784) 266-1234 now",
            Some("US"),
            super::Leniency::Valid,
            65535,
            1,
        );
        let found: Vec<(usize, &str)> = ms
            .iter()
            .map(|m| (m.start, m.raw_string.as_str()))
            .collect();
        assert_eq!(found, [(5, "1 (784) 266-1234")]);
        // Expected values from upstream's compiled pattern.
        for (text, expected) in [
            ("1 (784) 266-1234", true),
            ("(1) 2 [3] 4 (5) 6 (7) 8", false),
            ("(1) 2 [3](5)(7) 8", true),
            ("(1) 2 [3](5)(7)(8) 9", false),
            ("1 (784)] 266", false),
            ("1 (784", false),
        ] {
            assert_eq!(
                super::engine::fullmatch_static(super::matching_brackets_pattern(), text),
                expected,
                "{text:?}"
            );
        }
    }

    #[test]
    fn candidate_prefilters_are_sound() {
        // Strings shaped like the dates, timestamps and publication pages
        // the patterns look for, with characters swapped in and out.
        let alphabet: Vec<char> = "0011223399/ -((()[]x.:\u{FF08}\u{FF09}\u{FF0B}+é\n\t\u{A0}"
            .chars()
            .collect();
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut hits = [0usize; 4];
        let templates = [
            "12/03/2024",
            "1/2/99",
            "2012-01-02 12",
            "20120102  23",
            "1999/12/31 09",
            "12-34 (5",
            "1--2\t(34",
            "(650) 253-0000",
            "[12] 34",
        ];
        for i in 0..80_000 {
            let mut t = String::new();
            let mut rand = || {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                seed
            };
            if i % 2 == 0 {
                for _ in 0..i % 16 {
                    t.push(alphabet[(rand() % alphabet.len() as u64) as usize]);
                }
            } else {
                // A template with one character replaced, inserted or
                // dropped, and random text around it.
                let mut chars: Vec<char> = templates[(rand() % templates.len() as u64) as usize]
                    .chars()
                    .collect();
                let at = (rand() % (chars.len() as u64 + 1)) as usize;
                let c = alphabet[(rand() % alphabet.len() as u64) as usize];
                match rand() % 4 {
                    0 if at < chars.len() => chars[at] = c,
                    1 => chars.insert(at, c),
                    2 if at < chars.len() => {
                        chars.remove(at);
                    }
                    _ => {}
                }
                for _ in 0..rand() % 3 {
                    t.push(alphabet[(rand() % alphabet.len() as u64) as usize]);
                }
                t.extend(chars);
                for _ in 0..rand() % 3 {
                    t.push(alphabet[(rand() % alphabet.len() as u64) as usize]);
                }
            }
            let chars = super::CandidateChars::scan(&t);
            if super::engine::search_static(super::slash_separated_dates_pattern(), &t, false)
                .is_some()
            {
                hits[0] += 1;
                assert!(chars.slash, "date {t:?}");
            }
            if super::engine::search_static(super::time_stamps_pattern(), &t, false).is_some() {
                hits[1] += 1;
                assert!(chars.space, "timestamp {t:?}");
            }
            if super::engine::search_static(super::pub_pages_pattern(), &t, false).is_some() {
                hits[2] += 1;
                assert!(chars.dash && chars.open_paren, "pages {t:?}");
            }
            if chars.ascii && !chars.bracket {
                hits[3] += 1;
                assert_eq!(
                    !t.is_empty(),
                    super::engine::fullmatch_static(super::matching_brackets_pattern(), &t),
                    "brackets {t:?}"
                );
            }
            let leads = matches!(
                t.chars().next(),
                Some('(' | '[' | '+' | '\u{FF08}' | '\u{FF3B}' | '\u{FF0B}')
            );
            assert_eq!(
                leads,
                super::engine::is_match_here_static(super::lead_class(), &t),
                "lead {t:?}"
            );
        }
        assert!(hits.iter().all(|&n| n > 1000), "{hits:?}");
    }

    #[test]
    fn next_candidate_matches_search() {
        let mut texts: Vec<String> = [
            "",
            "no digits here at all",
            "call +1 650-253-0000 or (020) 7183 8750 today",
            "brackets ( [ + without digits, then 42",
            "(((((",
            "++++1",
            "[+44] 20",
            "full-width （０２０）３４８１ and ＋４４ ２０",
            "arabic ١٢٣٤٥٦ and devanagari ४२ and thai ๑๒๓",
            "emoji 📞 12 🙂 (3) é 4 ß ( ẞ",
            "ext. 1234 x56 #78 ; 9",
            "1",
            "a1b2c3(4)[5]+6",
            "\u{FF08}12\u{FF09}",
            "12/03/2024 10:30 +1-800-FLOWERS",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        // Pseudo-random strings over characters that matter here.
        let alphabet: Vec<char> = "0123456789 ()[]+-./x#,;:abcX（）［］＋０１٣ é📞\u{2010}"
            .chars()
            .collect();
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        for len in 0..40 {
            for _ in 0..25 {
                let mut t = String::new();
                for _ in 0..len {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    t.push(alphabet[(seed % alphabet.len() as u64) as usize]);
                }
                texts.push(t);
            }
        }
        for text in &texts {
            let matcher = super::PhoneNumberMatcher::with_defaults(text, Some("US"));
            for (pos, _) in text.char_indices().chain([(text.len(), ' ')]) {
                let expected = super::engine::search_at(super::matching_pattern(), text, true, pos)
                    .map(|m| (m.start, m.end));
                assert_eq!(matcher.next_candidate(pos), expected, "{text:?} from {pos}");
            }
        }
    }

    #[test]
    fn split_on_non_digits_ascii_matches_reference() {
        let fixed = [
            "",
            "1",
            "12",
            "-",
            "abc",
            "12-34",
            "-12",
            "12-",
            "-12-",
            "1-2-3",
            "--1--",
            "(650) 253-0000",
            "1 800 FLOWERS",
            "a1b22c333d",
            "0",
            "+44 20 7188 2707 ext. 9",
        ];
        for s in fixed {
            assert_eq!(
                super::split_on_non_digits_ascii(s),
                super::split_on_non_digits_unicode(s),
                "{s:?}"
            );
        }
        // Random ASCII strings over a digit-heavy alphabet, long enough to
        // cross the 32-byte AVX2 blocks.
        let alphabet = b"0123456789 -().+x";
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        for len in 0..80 {
            for _ in 0..50 {
                let s: String = (0..len)
                    .map(|_| {
                        state ^= state << 13;
                        state ^= state >> 7;
                        state ^= state << 17;
                        alphabet[(state % alphabet.len() as u64) as usize] as char
                    })
                    .collect();
                assert_eq!(
                    super::split_on_non_digits_ascii(&s),
                    super::split_on_non_digits_unicode(&s),
                    "{s:?}"
                );
            }
        }
    }

    use super::*;

    #[test]
    fn probe_gb() {
        eprintln!("PATTERN: {}", matching_pattern());
        for t in [
            "+44 20 7188 2707.",
            "fax +44 20 7188 2707.",
            "me at +44 20 7188 2707 x",
            "+44 20 7188 2707",
        ] {
            eprintln!(
                "engine search direct: {:?}",
                engine::search(matching_pattern(), t, true).map(|m| (m.start, m.end))
            );
            let ms = find_numbers(t, Some("US"), Leniency::Valid, 65535, 1);
            eprintln!(
                "{t:?} -> {:?}",
                ms.iter().map(|m| m.raw_string.clone()).collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn us_find() {
        let text = "Call me at 650 253 0000 or 6502530001, plus fax +44 20 7188 2707.";
        let ms = find_numbers(text, Some("US"), Leniency::Valid, 65535, 1);
        let raws: Vec<&str> = ms.iter().map(|m| m.raw_string.as_str()).collect();
        assert_eq!(raws, vec!["650 253 0000", "6502530001", "+44 20 7188 2707"]);
        assert_eq!(ms[0].start, 11);
        assert_eq!(ms[0].number.national_number, Some(6502530000));
    }

    #[test]
    fn inner_matches_and_dates() {
        let ms = find_numbers(
            "The number is 4259-788-3995 or 888-708-1999.",
            Some("US"),
            Leniency::Valid,
            65535,
            1,
        );
        let raws: Vec<String> = ms.iter().map(|m| m.raw_string.clone()).collect();
        assert_eq!(raws, vec!["888-708-1999"]);
        // publication-page-like text must not match
        assert!(find_numbers("211-227 (2003)", Some("US"), Leniency::Valid, 65535, 1).is_empty());
        // slash date not a number
        assert!(find_numbers("3/10/2011", Some("US"), Leniency::Valid, 65535, 1).is_empty());
    }
}
