//! As-you-type number formatting — faithful port of
//! `phonenumbers.asyoutypeformatter`.

use phonenumbers_rs_metadata::structs::{NumberDesc, NumberFormat, RegionMetadata};

use crate::engine;
use crate::normalize::normalize_diallable_chars_only;
use crate::parse::{extract_country_code, VALID_PUNCTUATION};
use crate::region_meta::{
    metadata_for_nongeo_region, region_code_for_country_code, REGION_CODE_FOR_NON_GEO_ENTITY,
};
use crate::unicode::{py_isdigit, unicode_digit};

const MIN_LEADING_DIGITS_LENGTH: usize = 3;
const DIGIT_PLACEHOLDER: char = '\u{2008}';
const SEPARATOR_BEFORE_NATIONAL_NUMBER: char = ' ';
const PLUS_SIGN: char = '+';
const NANPA_COUNTRY_CODE: u32 = 1;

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
    &P
}

fn build_eligible_format_pattern() -> String {
    format!("[{VALID_PUNCTUATION}]*\\\\1[{VALID_PUNCTUATION}]*(\\\\\\d[{VALID_PUNCTUATION}]*)*")
}

fn national_prefix_separators_found(rule: &str) -> bool {
    engine::search("[- ]", rule, false).is_some()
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
        let eligible = eligible_format_pattern();
        let had_national_prefix = !self.extracted_national_prefix.is_empty();
        for this_format in format_list {
            let first_group_only = crate::format::formatting_rule_has_first_group_only(
                this_format.national_prefix_formatting_rule,
            );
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
            let fmt = this_format.format.unwrap_or("");
            if engine::fullmatch(eligible, fmt, false) {
                self.possible_formats.push(*this_format);
            }
        }
        self.narrow_down_possible_formats(leading_digits);
    }

    fn narrow_down_possible_formats(&mut self, leading_digits: &str) {
        let index_of_leading_digits_pattern =
            leading_digits.chars().count() as i64 - MIN_LEADING_DIGITS_LENGTH as i64;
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
            if !engine::is_match_here(pattern, leading_digits, false) {
                ii -= 1;
                self.possible_formats.remove(ii);
            }
        }
    }

    fn create_formatting_template(&mut self, num_format: &NumberFormat) -> bool {
        let number_pattern = num_format.pattern;
        let number_format_str = num_format.format.unwrap_or("");
        self.formatting_template.clear();
        let temp_template = self.get_formatting_template(number_pattern, number_format_str);
        if !temp_template.is_empty() {
            self.formatting_template = temp_template;
            return true;
        }
        false
    }

    fn get_formatting_template(&self, number_pattern: &str, number_format: &str) -> String {
        // Create a phone number consisting only of the digit 9 that matches
        // the number_pattern by applying the pattern to the longest number.
        let longest_phone_number = "999999999999999";
        let Some(m) = engine::search(number_pattern, longest_phone_number, false) else {
            return String::new();
        };
        let a_phone_number = &longest_phone_number[m.start..m.end];
        if a_phone_number.chars().count() < self.national_number.chars().count() {
            return String::new();
        }
        let template = engine::sub(number_pattern, number_format, a_phone_number, false, None)
            .unwrap_or_default();
        // Replace each digit with the placeholder character.
        template.replace('9', &DIGIT_PLACEHOLDER.to_string())
    }

    pub fn input_digit(&mut self, next_char: char, remember_position: bool) -> String {
        self.accrued_input.push(next_char);
        if remember_position {
            self.original_position = self.accrued_input.chars().count();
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
                self.current_output = self.accrued_input.clone();
                return self.current_output.clone();
            } else if self.attempt_to_extract_idd() {
                if self.attempt_to_extract_ccc() {
                    self.current_output = self.attempt_to_choose_pattern_with_prefix_extracted();
                    return self.current_output.clone();
                }
            } else if self.able_to_extract_longer_ndd() {
                self.prefix_before_national_number
                    .push(SEPARATOR_BEFORE_NATIONAL_NUMBER);
                self.current_output = self.attempt_to_choose_pattern_with_prefix_extracted();
                return self.current_output.clone();
            }
            self.current_output = self.accrued_input.clone();
            return self.current_output.clone();
        }

        let len_input = self.accrued_input_without_formatting.chars().count();
        if len_input <= 2 {
            self.current_output = self.accrued_input.clone();
            return self.current_output.clone();
        } else if len_input == 3 {
            if self.attempt_to_extract_idd() {
                self.is_expecting_country_calling_code = true;
            } else {
                let extracted = self.remove_national_prefix_from_national_number();
                self.extracted_national_prefix = extracted;
                self.current_output = self.attempt_to_choose_formatting_pattern();
                return self.current_output.clone();
            }
        }
        if self.is_expecting_country_calling_code {
            if self.attempt_to_extract_ccc() {
                self.is_expecting_country_calling_code = false;
            }
            self.current_output = format!(
                "{}{}",
                self.prefix_before_national_number, self.national_number
            );
            return self.current_output.clone();
        }

        if !self.possible_formats.is_empty() {
            let temp_national_number = self.input_digit_helper(next_char);
            let formatted_number = self.attempt_to_format_accrued_digits();
            if !formatted_number.is_empty() {
                self.current_output = formatted_number;
                return self.current_output.clone();
            }
            let national = self.national_number.clone();
            self.narrow_down_possible_formats(&national);
            if self.maybe_create_new_template() {
                self.current_output = self.input_accrued_national_number();
                return self.current_output.clone();
            }
            if self.able_to_format {
                self.current_output = self.append_national_number(&temp_national_number);
                self.current_output.clone()
            } else {
                self.current_output = self.accrued_input.clone();
                self.current_output.clone()
            }
        } else {
            self.current_output = self.attempt_to_choose_formatting_pattern();
            self.current_output.clone()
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
            || (self.accrued_input.chars().count() == 1
                && engine::fullmatch(
                    crate::parse::PLUS_CHARS_PATTERN,
                    &next_char.to_string(),
                    false,
                ))
    }

    fn attempt_to_format_accrued_digits(&mut self) -> String {
        for i in 0..self.possible_formats.len() {
            let number_format = self.possible_formats[i];
            let pattern = number_format.pattern;
            if !engine::fullmatch(pattern, &self.national_number, false) {
                continue;
            }
            self.should_add_space_after_national_prefix =
                match number_format.national_prefix_formatting_rule {
                    None => false,
                    Some(rule) => national_prefix_separators_found(rule),
                };
            let formatted_number = engine::sub(
                pattern,
                number_format.format.unwrap_or(""),
                &self.national_number,
                false,
                None,
            )
            .unwrap_or_default();
            let full_output = self.append_national_number(&formatted_number);
            let digits_only = normalize_diallable_chars_only(&full_output);
            if digits_only == self.accrued_input_without_formatting {
                return full_output;
            }
        }
        String::new()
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
        if self.should_add_space_after_national_prefix
            && !self.prefix_before_national_number.is_empty()
            && !self
                .prefix_before_national_number
                .ends_with(SEPARATOR_BEFORE_NATIONAL_NUMBER)
        {
            format!(
                "{}{}{}",
                self.prefix_before_national_number,
                SEPARATOR_BEFORE_NATIONAL_NUMBER,
                national_number
            )
        } else {
            format!("{}{}", self.prefix_before_national_number, national_number)
        }
    }

    fn attempt_to_choose_formatting_pattern(&mut self) -> String {
        if self.national_number.chars().count() >= MIN_LEADING_DIGITS_LENGTH {
            let leading = self.national_number.clone();
            self.get_available_formats(&leading);
            let formatted_number = self.attempt_to_format_accrued_digits();
            if !formatted_number.is_empty() {
                return formatted_number;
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
        let national_chars: Vec<char> = self.national_number.chars().collect();
        if !national_chars.is_empty() {
            let mut temp_national_number = String::new();
            for c in national_chars {
                temp_national_number = self.input_digit_helper(c);
            }
            if self.able_to_format {
                self.append_national_number(&temp_national_number)
            } else {
                self.accrued_input.clone()
            }
        } else {
            self.prefix_before_national_number.clone()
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
            if let Some(m) = engine::match_here(npp, &self.national_number, false) {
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
        let idd_pattern = format!(
            "\\+|{}",
            self.current_metadata.international_prefix.unwrap_or("")
        );
        if let Some(m) =
            engine::match_here(&idd_pattern, &self.accrued_input_without_formatting, false)
        {
            self.is_complete_number = true;
            let start = m.end;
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
            self.position_to_remember = self.accrued_input_without_formatting.chars().count();
        }
        normalized_char
    }

    fn input_digit_helper(&mut self, next_char: char) -> String {
        // The formatting template is not guaranteed to have a value.
        let start_byte = cp_to_byte(&self.formatting_template, self.last_match_position);
        if self.formatting_template[start_byte..].contains(DIGIT_PLACEHOLDER) {
            // Reset to search for the placeholder from the start of the
            // string (python behaviour).
            let byte_idx = self.formatting_template.find(DIGIT_PLACEHOLDER).unwrap();
            let char_idx = self.formatting_template[..byte_idx].chars().count();
            let mut new_template = String::with_capacity(self.formatting_template.len());
            new_template.push_str(&self.formatting_template[..byte_idx]);
            new_template.push(next_char);
            new_template
                .push_str(&self.formatting_template[byte_idx + DIGIT_PLACEHOLDER.len_utf8()..]);
            self.formatting_template = new_template;
            self.last_match_position = char_idx;
            let end_byte = cp_to_byte(&self.formatting_template, char_idx + 1);
            self.formatting_template[..end_byte].to_string()
        } else {
            if self.possible_formats.len() == 1 {
                // More digits entered than we could handle, and there are no
                // other valid patterns to try.
                self.able_to_format = false;
            }
            self.current_formatting_pattern.clear();
            self.accrued_input.clone()
        }
    }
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
