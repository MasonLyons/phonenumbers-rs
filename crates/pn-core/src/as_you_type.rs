//! As-you-type number formatting — faithful port of
//! `phonenumbers.asyoutypeformatter`.

use phonenumbers_rs_metadata::structs::{NumberDesc, NumberFormat, RegionMetadata};

use crate::engine;
use crate::parse::{extract_country_code, VALID_PUNCTUATION};
use crate::region_meta::{
    metadata_for_nongeo_region, region_code_for_country_code, REGION_CODE_FOR_NON_GEO_ENTITY,
};
use crate::static_cache::{self, StaticCache};
use crate::unicode::{py_isdigit, unicode_digit};

const MIN_LEADING_DIGITS_LENGTH: usize = 3;
const DIGIT_PLACEHOLDER: char = '\u{2008}';
const SEPARATOR_BEFORE_NATIONAL_NUMBER: char = ' ';
const PLUS_SIGN: char = '+';
const NANPA_COUNTRY_CODE: u32 = 1;

#[inline]
fn chlen(s: &str) -> usize {
    let bytes = s.as_bytes();
    if bytes.len() <= 64 {
        bytes.iter().filter(|&&b| (b as i8) >= -0x40).count()
    } else {
        s.chars().count()
    }
}

static EMPTY_DESC: NumberDesc = NumberDesc {
    national_number_pattern: None,
    example_number: None,
    possible_length: &[],
    possible_length_local_only: &[],
    pattern_lut: None,
};

static EMPTY_METADATA: RegionMetadata = RegionMetadata {
    id: "",
    country_code: 0,
    international_prefix: Some("NA"),
    preferred_international_prefix: None,
    national_prefix: None,
    preferred_extn_prefix: None,
    national_prefix_for_parsing: None,
    national_prefix_transform_rule: None,
    leading_digits: None,
    leading_digits_lut: None,
    main_country_for_code: false,
    mobile_number_portable_region: false,
    general_desc: &EMPTY_DESC,
    fixed_line: None,
    mobile: None,
    toll_free: None,
    premium_rate: None,
    shared_cost: None,
    personal_number: None,
    voip: None,
    pager: None,
    uan: None,
    voicemail: None,
    no_international_dialling: None,
    emergency: None,
    short_code: None,
    standard_rate: None,
    carrier_specific: None,
    sms_services: None,
    number_format: &[],
    intl_number_format: &[],
};

fn get_metadata_for_region(region_code: &str) -> &'static RegionMetadata {
    let country_calling_code = crate::validation::country_code_for_region(region_code);
    let main_country = region_code_for_country_code(country_calling_code);
    phonenumbers_rs_metadata::region_for(main_country).unwrap_or(&EMPTY_METADATA)
}

fn eligible_format_pattern() -> &'static str {
    static P: std::sync::LazyLock<String> = std::sync::LazyLock::new(build_eligible_format_pattern);
    P.as_str()
}

fn build_eligible_format_pattern() -> String {
    format!("[{VALID_PUNCTUATION}]*\\\\1[{VALID_PUNCTUATION}]*(\\\\\\d[{VALID_PUNCTUATION}]*)*")
}

/// python `_NATIONAL_PREFIX_SEPARATORS_PATTERN.search(rule)`: the pattern
/// is the character class `[- ]`.
fn national_prefix_separators_found(rule: &str) -> bool {
    rule.bytes().any(|b| b == b'-' || b == b' ')
}

/// python `AsYouTypeFormatter`.
pub struct AsYouTypeFormatter {
    default_country: String,
    current_metadata: &'static RegionMetadata,
    default_metadata: &'static RegionMetadata,

    current_output: String,
    accrued_input: String,
    accrued_input_without_formatting: String,
    formatting_template: String,
    last_match_position: usize,
    current_formatting_pattern: String,
    prefix_before_national_number: String,
    should_add_space_after_national_prefix: bool,
    extracted_national_prefix: String,
    national_number: String,
    able_to_format: bool,
    input_has_formatting: bool,
    position_to_remember: usize,
    original_position: usize,
    is_complete_number: bool,
    is_expecting_country_calling_code: bool,
    possible_formats: Vec<NumberFormat>,
    /// Reused buffers for intermediate results (no state).
    scratch: String,
    scratch_bytes: Vec<u8>,
}

impl Clone for AsYouTypeFormatter {
    fn clone(&self) -> Self {
        Self {
            default_country: self.default_country.clone(),
            current_metadata: self.current_metadata,
            default_metadata: self.default_metadata,
            current_output: self.current_output.clone(),
            accrued_input: self.accrued_input.clone(),
            accrued_input_without_formatting: self.accrued_input_without_formatting.clone(),
            formatting_template: self.formatting_template.clone(),
            last_match_position: self.last_match_position,
            current_formatting_pattern: self.current_formatting_pattern.clone(),
            prefix_before_national_number: self.prefix_before_national_number.clone(),
            should_add_space_after_national_prefix: self.should_add_space_after_national_prefix,
            extracted_national_prefix: self.extracted_national_prefix.clone(),
            national_number: self.national_number.clone(),
            able_to_format: self.able_to_format,
            input_has_formatting: self.input_has_formatting,
            position_to_remember: self.position_to_remember,
            original_position: self.original_position,
            is_complete_number: self.is_complete_number,
            is_expecting_country_calling_code: self.is_expecting_country_calling_code,
            possible_formats: self.possible_formats.clone(),
            scratch: String::new(),
            scratch_bytes: Vec::new(),
        }
    }
}

impl AsYouTypeFormatter {
    pub fn new(region_code: &str) -> Self {
        let mut f = Self {
            default_country: String::new(),
            current_metadata: &EMPTY_METADATA,
            default_metadata: &EMPTY_METADATA,
            current_output: String::new(),
            accrued_input: String::new(),
            accrued_input_without_formatting: String::new(),
            formatting_template: String::new(),
            last_match_position: 0,
            current_formatting_pattern: String::new(),
            prefix_before_national_number: String::new(),
            should_add_space_after_national_prefix: false,
            extracted_national_prefix: String::new(),
            national_number: String::new(),
            able_to_format: true,
            input_has_formatting: false,
            position_to_remember: 0,
            original_position: 0,
            is_complete_number: false,
            is_expecting_country_calling_code: false,
            possible_formats: Vec::new(),
            scratch: String::new(),
            scratch_bytes: Vec::new(),
        };
        f.clear_internals();
        f.default_country = region_code.to_uppercase();
        f.current_metadata = get_metadata_for_region(&f.default_country);
        f.default_metadata = f.current_metadata;
        f
    }

    fn clear_internals(&mut self) {
        self.current_output.clear();
        self.accrued_input.clear();
        self.accrued_input_without_formatting.clear();
        self.formatting_template.clear();
        self.last_match_position = 0;
        self.current_formatting_pattern.clear();
        self.prefix_before_national_number.clear();
        self.should_add_space_after_national_prefix = false;
        self.extracted_national_prefix.clear();
        self.national_number.clear();
        self.able_to_format = true;
        self.input_has_formatting = false;
        self.position_to_remember = 0;
        self.original_position = 0;
        self.is_complete_number = false;
        self.is_expecting_country_calling_code = false;
        self.possible_formats.clear();
    }

    pub fn clear(&mut self) -> String {
        self.clear_internals();
        if !std::ptr::eq(self.current_metadata, self.default_metadata) {
            self.current_metadata = get_metadata_for_region(&self.default_country);
        }
        String::new()
    }

    fn maybe_create_new_template(&mut self) -> bool {
        // Failure always removes the examined format, so examining the head
        // each round is equivalent to python's index walk (its `ii -= 1` /
        // `ii += 1` pair nets to re-examining the shifted element).
        while let Some(nf) = self.possible_formats.first().copied() {
            if self.current_formatting_pattern == nf.pattern {
                return false;
            }
            if self.create_formatting_template(&nf) {
                self.current_formatting_pattern = nf.pattern.to_string();
                self.should_add_space_after_national_prefix =
                    match nf.national_prefix_formatting_rule {
                        None => false,
                        Some(rule) => national_prefix_separators_found(rule),
                    };
                self.last_match_position = 0;
                return true;
            }
            self.possible_formats.remove(0);
        }
        self.able_to_format = false;
        false
    }

    fn get_available_formats(&mut self, leading_digits: &str) {
        let is_international_number =
            self.is_complete_number && self.extracted_national_prefix.is_empty();
        let format_list: &'static [NumberFormat] =
            if is_international_number && !self.current_metadata.intl_number_format.is_empty() {
                self.current_metadata.intl_number_format
            } else {
                self.current_metadata.number_format
            };
        let flags = format_list_flags(format_list);
        let had_national_prefix = !self.extracted_national_prefix.is_empty();
        for (this_format, &flags) in format_list.iter().zip(flags) {
            let first_group_only = flags & FIRST_GROUP_ONLY != 0;
            let skip_with_prefix = had_national_prefix
                && first_group_only
                && !this_format.national_prefix_optional_when_formatting
                && this_format.domestic_carrier_code_formatting_rule.is_none();
            let skip_without_prefix = !had_national_prefix
                && !self.is_complete_number
                && !first_group_only
                && !this_format.national_prefix_optional_when_formatting;
            if skip_with_prefix || skip_without_prefix {
                continue;
            }
            if flags & ELIGIBLE != 0 {
                self.possible_formats.push(*this_format);
            }
        }
        self.narrow_down_possible_formats(leading_digits);
    }

    fn narrow_down_possible_formats(&mut self, leading_digits: &str) {
        let index_of_leading_digits_pattern =
            chlen(leading_digits) as i64 - MIN_LEADING_DIGITS_LENGTH as i64;
        let mut ii = 0usize;
        while ii < self.possible_formats.len() {
            let num_format = self.possible_formats[ii];
            ii += 1;
            if num_format.leading_digits_pattern.is_empty() {
                // Keep everything that isn't restricted by leading digits.
                continue;
            }
            let last = index_of_leading_digits_pattern
                .min(num_format.leading_digits_pattern.len() as i64 - 1)
                as usize;
            let pattern = num_format.leading_digits_pattern[last];
            if !engine::is_match_here_static(pattern, leading_digits) {
                ii -= 1;
                self.possible_formats.remove(ii);
            }
        }
    }

    fn create_formatting_template(&mut self, num_format: &NumberFormat) -> bool {
        let number_pattern = num_format.pattern;
        let number_format_str = num_format.format.unwrap_or("");
        self.formatting_template.clear();
        // python `_get_formatting_template`, written into the template's
        // own buffer.
        match formatting_template_for(number_pattern, number_format_str) {
            Some((len, template)) if len >= chlen(&self.national_number) => {
                self.formatting_template.push_str(template);
                !template.is_empty()
            }
            _ => false,
        }
    }

    pub fn input_digit(&mut self, next_char: char, remember_position: bool) -> String {
        self.input_digit_str(next_char, remember_position)
            .to_string()
    }

    /// [`input_digit`](Self::input_digit), returning the formatted output
    /// as a borrowed string instead of a copy.
    pub fn input_digit_str(&mut self, next_char: char, remember_position: bool) -> &str {
        self.input_digit_internal(next_char, remember_position);
        &self.current_output
    }

    /// python `input_digit`, leaving its result in `current_output`.
    fn input_digit_internal(&mut self, next_char: char, remember_position: bool) {
        self.accrued_input.push(next_char);
        if remember_position {
            self.original_position = chlen(&self.accrued_input);
        }
        let mut next_char = next_char;
        if !self.is_digit_or_leading_plus_sign(next_char) {
            self.able_to_format = false;
            self.input_has_formatting = true;
        } else {
            next_char = self.normalize_and_accrue(next_char, remember_position);
        }
        if !self.able_to_format {
            if self.input_has_formatting {
                self.current_output.clone_from(&self.accrued_input);
                return;
            } else if self.attempt_to_extract_idd() {
                if self.attempt_to_extract_ccc() {
                    self.current_output = self.attempt_to_choose_pattern_with_prefix_extracted();
                    return;
                }
            } else if self.able_to_extract_longer_ndd() {
                self.prefix_before_national_number
                    .push(SEPARATOR_BEFORE_NATIONAL_NUMBER);
                self.current_output = self.attempt_to_choose_pattern_with_prefix_extracted();
                return;
            }
            self.current_output.clone_from(&self.accrued_input);
            return;
        }

        let len_input = chlen(&self.accrued_input_without_formatting);
        if len_input <= 2 {
            self.current_output.clone_from(&self.accrued_input);
            return;
        } else if len_input == 3 {
            if self.attempt_to_extract_idd() {
                self.is_expecting_country_calling_code = true;
            } else {
                let extracted = self.remove_national_prefix_from_national_number();
                self.extracted_national_prefix = extracted;
                self.current_output = self.attempt_to_choose_formatting_pattern();
                return;
            }
        }
        if self.is_expecting_country_calling_code {
            if self.attempt_to_extract_ccc() {
                self.is_expecting_country_calling_code = false;
            }
            self.current_output.clear();
            self.current_output
                .push_str(&self.prefix_before_national_number);
            self.current_output.push_str(&self.national_number);
            return;
        }

        if !self.possible_formats.is_empty() {
            // python `_input_digit_helper`, into a reused buffer.
            let mut temp_national_number = std::mem::take(&mut self.scratch);
            temp_national_number.clear();
            match self.fill_next_placeholder(next_char) {
                Some(end_byte) => {
                    temp_national_number.push_str(&self.formatting_template[..end_byte])
                }
                None => temp_national_number.push_str(&self.accrued_input),
            }
            if self.attempt_to_format_accrued_digits() {
                // Done: the formatted number is in `current_output`.
            } else {
                let national = std::mem::take(&mut self.national_number);
                self.narrow_down_possible_formats(&national);
                self.national_number = national;
                if self.maybe_create_new_template() {
                    self.current_output = self.input_accrued_national_number();
                } else if self.able_to_format {
                    let mut out = std::mem::take(&mut self.current_output);
                    out.clear();
                    self.append_national_number_into(&mut out, &temp_national_number);
                    self.current_output = out;
                } else {
                    self.current_output.clone_from(&self.accrued_input);
                }
            }
            self.scratch = temp_national_number;
        } else {
            self.current_output = self.attempt_to_choose_formatting_pattern();
        }
    }

    fn attempt_to_choose_pattern_with_prefix_extracted(&mut self) -> String {
        self.able_to_format = true;
        self.is_expecting_country_calling_code = false;
        self.possible_formats.clear();
        self.last_match_position = 0;
        self.formatting_template.clear();
        self.current_formatting_pattern.clear();
        self.attempt_to_choose_formatting_pattern()
    }

    fn able_to_extract_longer_ndd(&mut self) -> bool {
        if !self.extracted_national_prefix.is_empty() {
            self.national_number =
                format!("{}{}", self.extracted_national_prefix, self.national_number);
            // Remove the previously extracted NDD from
            // prefix_before_national_number (people sometimes incorrectly
            // enter it after the country code, e.g. +44 (0)20-1234-5678).
            let idx = self
                .prefix_before_national_number
                .rfind(&self.extracted_national_prefix)
                .unwrap_or(0);
            self.prefix_before_national_number =
                self.prefix_before_national_number[..idx].to_string();
        }
        let prev = self.extracted_national_prefix.clone();
        let new_prefix = self.remove_national_prefix_from_national_number();
        prev != new_prefix
    }

    fn is_digit_or_leading_plus_sign(&self, next_char: char) -> bool {
        py_isdigit(next_char)
            || (chlen(&self.accrued_input) == 1 && matches!(next_char, '+' | '\u{FF0B}'))
    }

    /// python `_attempt_to_format_accrued_digits`, leaving a non-empty
    /// result in `current_output` and returning `true`; `false` (with
    /// `current_output` overwritten) when python would return "".
    fn attempt_to_format_accrued_digits(&mut self) -> bool {
        let mut out = std::mem::take(&mut self.current_output);
        let mut formatted = std::mem::take(&mut self.scratch_bytes);
        let mut found = false;
        for i in 0..self.possible_formats.len() {
            let number_format = self.possible_formats[i];
            let pattern = number_format.pattern;
            if !engine::fullmatch_static(pattern, &self.national_number) {
                continue;
            }
            self.should_add_space_after_national_prefix =
                match number_format.national_prefix_formatting_rule {
                    None => false,
                    Some(rule) => national_prefix_separators_found(rule),
                };
            // python `re.sub(pattern, format, national_number)`; a pattern
            // that doesn't compile gives "" here, as `unwrap_or_default` did.
            formatted.clear();
            engine::sub_static_into(
                pattern,
                number_format.format.unwrap_or(""),
                &self.national_number,
                &mut formatted,
            );
            out.clear();
            // `formatted` holds what `sub_static_into` wrote: UTF-8.
            self.append_national_number_into(
                &mut out,
                std::str::from_utf8(&formatted).expect("UTF-8"),
            );
            // `normalize_diallable_chars_only(full_output) == accrued`: the
            // diallable characters are all ASCII.
            let diallable = out
                .bytes()
                .filter(|b| matches!(b, b'0'..=b'9' | b'+' | b'*' | b'#'));
            if diallable.eq(self.accrued_input_without_formatting.bytes()) {
                found = true;
                break;
            }
        }
        self.current_output = out;
        self.scratch_bytes = formatted;
        found
    }

    pub fn get_current_output(&self) -> &str {
        &self.current_output
    }

    pub fn get_remembered_position(&self) -> usize {
        if !self.able_to_format {
            return self.original_position;
        }
        let accrued: Vec<char> = self.accrued_input_without_formatting.chars().collect();
        let output: Vec<char> = self.current_output.chars().collect();
        let mut accrued_index = 0usize;
        let mut output_index = 0usize;
        while accrued_index < self.position_to_remember && output_index < output.len() {
            if accrued[accrued_index] == output[output_index] {
                accrued_index += 1;
            }
            output_index += 1;
        }
        output_index
    }

    fn append_national_number(&self, national_number: &str) -> String {
        let mut out = String::with_capacity(
            self.prefix_before_national_number.len() + 1 + national_number.len(),
        );
        self.append_national_number_into(&mut out, national_number);
        out
    }

    /// [`append_national_number`](Self::append_national_number),
    /// appended to `out`.
    fn append_national_number_into(&self, out: &mut String, national_number: &str) {
        let prefix = &self.prefix_before_national_number;
        let separator = self.should_add_space_after_national_prefix
            && !prefix.is_empty()
            && !prefix.ends_with(SEPARATOR_BEFORE_NATIONAL_NUMBER);
        out.push_str(prefix);
        if separator {
            out.push(SEPARATOR_BEFORE_NATIONAL_NUMBER);
        }
        out.push_str(national_number);
    }

    fn attempt_to_choose_formatting_pattern(&mut self) -> String {
        if chlen(&self.national_number) >= MIN_LEADING_DIGITS_LENGTH {
            let leading = std::mem::take(&mut self.national_number);
            self.get_available_formats(&leading);
            self.national_number = leading;
            if self.attempt_to_format_accrued_digits() {
                return std::mem::take(&mut self.current_output);
            }
            if self.maybe_create_new_template() {
                self.input_accrued_national_number()
            } else {
                self.accrued_input.clone()
            }
        } else {
            let national = self.national_number.clone();
            self.append_national_number(&national)
        }
    }

    fn input_accrued_national_number(&mut self) -> String {
        if self.national_number.is_empty() {
            return self.prefix_before_national_number.clone();
        }
        // Only the last digit's result is used. The helper doesn't touch
        // the national number, nor the template once it has returned.
        let national = std::mem::take(&mut self.national_number);
        let mut last = None;
        for c in national.chars() {
            last = self.fill_next_placeholder(c);
        }
        self.national_number = national;
        if !self.able_to_format {
            return self.accrued_input.clone();
        }
        match last {
            Some(end_byte) => self.append_national_number(&self.formatting_template[..end_byte]),
            None => self.append_national_number(&self.accrued_input),
        }
    }

    fn is_nanpa_number_with_national_prefix(&self) -> bool {
        let mut chars = self.national_number.chars();
        self.current_metadata.country_code == NANPA_COUNTRY_CODE
            && chars.next() == Some('1')
            && chars.next().is_some_and(|c| c != '0' && c != '1')
    }

    fn remove_national_prefix_from_national_number(&mut self) -> String {
        let mut start_of_national_number = 0usize;
        if self.is_nanpa_number_with_national_prefix() {
            start_of_national_number = 1;
            self.prefix_before_national_number.push('1');
            self.prefix_before_national_number
                .push(SEPARATOR_BEFORE_NATIONAL_NUMBER);
            self.is_complete_number = true;
        } else if let Some(npp) = self.current_metadata.national_prefix_for_parsing {
            if let Some(m) = engine::match_here_static(npp, &self.national_number, false) {
                if m.end > 0 {
                    // When the national prefix is detected, use international
                    // formatting rules.
                    self.is_complete_number = true;
                    start_of_national_number = m.end;
                    self.prefix_before_national_number
                        .push_str(&self.national_number[..start_of_national_number]);
                }
            }
        }
        let national_prefix = self.national_number[..start_of_national_number].to_string();
        self.national_number = self.national_number[start_of_national_number..].to_string();
        national_prefix
    }

    fn attempt_to_extract_idd(&mut self) -> bool {
        // python matches `"\\+|" + (international_prefix or "")`. The `\+`
        // alternative is tried first, and the rest is the prefix pattern's
        // own alternatives, so this is a plus sign or the prefix pattern (an
        // empty pattern matches the empty string).
        let input = &self.accrued_input_without_formatting;
        let end = if input.starts_with(PLUS_SIGN) {
            Some(PLUS_SIGN.len_utf8())
        } else {
            match self.current_metadata.international_prefix {
                None | Some("") => Some(0),
                Some(idd) => engine::match_here_static(idd, input, false).map(|m| m.end),
            }
        };
        if let Some(start) = end {
            self.is_complete_number = true;
            self.national_number = self.accrued_input_without_formatting[start..].to_string();
            self.prefix_before_national_number =
                self.accrued_input_without_formatting[..start].to_string();
            if !self.accrued_input_without_formatting.starts_with(PLUS_SIGN) {
                self.prefix_before_national_number
                    .push(SEPARATOR_BEFORE_NATIONAL_NUMBER);
            }
            return true;
        }
        false
    }

    fn attempt_to_extract_ccc(&mut self) -> bool {
        if self.national_number.is_empty() {
            return false;
        }
        let (country_code, number_without_ccc) = extract_country_code(&self.national_number);
        if country_code == 0 {
            return false;
        }
        self.national_number = number_without_ccc;
        let new_region_code = region_code_for_country_code(country_code);
        if new_region_code == REGION_CODE_FOR_NON_GEO_ENTITY {
            if let Some(md) = metadata_for_nongeo_region(country_code) {
                self.current_metadata = md;
            }
        } else if new_region_code != self.default_country.as_str() {
            self.current_metadata = get_metadata_for_region(new_region_code);
        }

        self.prefix_before_national_number
            .push_str(&country_code.to_string());
        self.prefix_before_national_number
            .push(SEPARATOR_BEFORE_NATIONAL_NUMBER);
        self.extracted_national_prefix.clear();
        true
    }

    fn normalize_and_accrue(&mut self, next_char: char, remember_position: bool) -> char {
        let normalized_char = if next_char == PLUS_SIGN {
            self.accrued_input_without_formatting.push(next_char);
            next_char
        } else {
            let normalized = unicode_digit(next_char)
                .map(|d| (b'0' + d) as char)
                .unwrap_or(next_char);
            self.accrued_input_without_formatting.push(normalized);
            self.national_number.push(normalized);
            normalized
        };
        if remember_position {
            self.position_to_remember = chlen(&self.accrued_input_without_formatting);
        }
        normalized_char
    }

    /// python `_input_digit_helper`, without building its result: `Some(n)`
    /// when the result is the first `n` bytes of the formatting template,
    /// `None` when it is the accrued input.
    fn fill_next_placeholder(&mut self, next_char: char) -> Option<usize> {
        // The formatting template is not guaranteed to have a value.
        // python checks for a placeholder at or after `last_match_position`,
        // then replaces the first one in the template. Placeholders are
        // filled from the left, so the first one is normally past that
        // position already; only otherwise is the check made separately.
        let first = find_placeholder(&self.formatting_template, 0).map(|byte_idx| {
            let char_idx = chlen(&self.formatting_template[..byte_idx]);
            (byte_idx, char_idx)
        });
        let found = match first {
            None => None,
            Some((_, char_idx)) if char_idx >= self.last_match_position => first,
            Some(_) => {
                let start_byte = cp_to_byte(&self.formatting_template, self.last_match_position);
                find_placeholder(&self.formatting_template, start_byte).and(first)
            }
        };
        if let Some((byte_idx, char_idx)) = found {
            let mut buf = [0u8; 4];
            self.formatting_template.replace_range(
                byte_idx..byte_idx + DIGIT_PLACEHOLDER.len_utf8(),
                next_char.encode_utf8(&mut buf),
            );
            self.last_match_position = char_idx;
            Some(byte_idx + next_char.len_utf8())
        } else {
            if self.possible_formats.len() == 1 {
                // More digits entered than we could handle, and there are no
                // other valid patterns to try.
                self.able_to_format = false;
            }
            self.current_formatting_pattern.clear();
            None
        }
    }
}

/// The formatting template for a format, before the length check against
/// the national number: python applies `pattern` to the longest number
/// (fifteen 9s), formats what it matched with `format`, and turns each 9
/// into a placeholder. Returns the length of what the pattern matched and
/// the template, or `None` if the pattern doesn't match. Metadata patterns
/// and formats are `'static`, so each pair is computed once per process.
fn formatting_template_for(
    number_pattern: &'static str,
    number_format: &'static str,
) -> Option<(usize, &'static str)> {
    /// `(pattern length, format length, result)`, keyed by the pattern's
    /// and the format's addresses. Distinct strings can share an address
    /// only if one is a prefix of the other, so the lengths are checked.
    type Entry = (usize, usize, Option<(usize, String)>);
    static TEMPLATES: StaticCache<Entry, 4096> = StaticCache::new();
    let compute = || {
        let longest_phone_number = "999999999999999";
        let m = engine::search_static(number_pattern, longest_phone_number, false)?;
        let a_phone_number = &longest_phone_number[m.start..m.end];
        let template =
            engine::sub_static(number_pattern, number_format, a_phone_number, false, None)
                .unwrap_or_default();
        // Replace each digit with the placeholder character.
        let template = template.replace('9', &DIGIT_PLACEHOLDER.to_string());
        Some((chlen(a_phone_number), template))
    };
    let key = (number_pattern.as_ptr() as usize as u128)
        | ((number_format.as_ptr() as usize as u128) << 64);
    let (pattern_len, format_len, template) = TEMPLATES.get_or_insert_with(key, || {
        (number_pattern.len(), number_format.len(), compute())
    });
    if *pattern_len == number_pattern.len() && *format_len == number_format.len() {
        template.as_ref().map(|(len, t)| (*len, t.as_str()))
    } else {
        // Leaked rather than cached: never happens with metadata.
        compute().map(|(len, t)| (len, &*Box::leak(t.into_boxed_str())))
    }
}

/// Per format in a format list, what `_get_available_formats` checks
/// about it that doesn't depend on the input: [`FIRST_GROUP_ONLY`] if its
/// national prefix formatting rule has only the first group, and
/// [`ELIGIBLE`] if its format matches `_ELIGIBLE_FORMAT_PATTERN`.
fn format_list_flags(formats: &'static [NumberFormat]) -> &'static [u8] {
    static FLAGS: StaticCache<Vec<u8>, 4096> = StaticCache::new();
    let key = static_cache::key_of(formats.as_ptr().cast(), formats.len(), 0);
    FLAGS.get_or_insert_with(key, || {
        formats
            .iter()
            .map(|f| {
                let first_group_only = crate::format::formatting_rule_has_first_group_only(
                    f.national_prefix_formatting_rule,
                );
                let eligible =
                    engine::fullmatch_static(eligible_format_pattern(), f.format.unwrap_or(""));
                u8::from(first_group_only) * FIRST_GROUP_ONLY + u8::from(eligible) * ELIGIBLE
            })
            .collect()
    })
}

const FIRST_GROUP_ONLY: u8 = 1;
const ELIGIBLE: u8 = 2;

/// Byte offset of the first [`DIGIT_PLACEHOLDER`] in `s` at or after byte
/// `from` (a char boundary).
fn find_placeholder(s: &str, from: usize) -> Option<usize> {
    const P: [u8; 3] = [0xE2, 0x80, 0x88];
    debug_assert_eq!(DIGIT_PLACEHOLDER.encode_utf8(&mut [0; 4]).as_bytes(), P);
    let bytes = &s.as_bytes()[from..];
    let mut i = 0;
    while i + 3 <= bytes.len() {
        if bytes[i] == P[0] && bytes[i + 1] == P[1] && bytes[i + 2] == P[2] {
            return Some(from + i);
        }
        i += 1;
    }
    None
}

fn cp_to_byte(s: &str, cp_index: usize) -> usize {
    s.char_indices()
        .nth(cp_index)
        .map(|(i, _)| i)
        .unwrap_or(s.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fmt_all(region: &str, digits: &str) -> (Vec<String>, usize) {
        let mut f = AsYouTypeFormatter::new(region);
        let mut outs = Vec::new();
        let mut pos = 0;
        for (i, c) in digits.chars().enumerate() {
            pos = i + 1;
            let s = f.input_digit(c, false);
            outs.push(s);
        }
        let _ = pos;
        (outs, f.get_remembered_position())
    }

    #[test]
    fn us_as_you_type() {
        let (outs, _) = fmt_all("US", "6502530000");
        assert_eq!(
            outs,
            vec![
                "6",
                "65",
                "650",
                "650-2",
                "650-25",
                "650-253",
                "650-2530",
                "(650) 253-00",
                "(650) 253-000",
                "(650) 253-0000"
            ]
        );
    }

    #[test]
    fn intl_plus_sequence() {
        let (outs, _) = fmt_all("US", "+442087882707");
        assert_eq!(outs[2], "+44 ");
        assert_eq!(outs[3], "+44 2");
        assert_eq!(outs[12], "+44 20 8788 2707");
    }

    #[test]
    fn remembered_position() {
        let mut f = AsYouTypeFormatter::new("US");
        for c in "65025300".chars() {
            f.input_digit(c, false);
        }
        f.input_digit('9', true);
        f.input_digit('9', false);
        assert_eq!(f.get_current_output(), "(650) 253-0099");
        assert_eq!(f.get_remembered_position(), 13);
    }
}
