//! Number formatting — faithful port of the `phonenumberutil` formatting
//! machinery (format_number and friends).

use phonenumbers_rs_metadata::structs::{NumberFormat, RegionMetadata};

use crate::engine;
use crate::normalize::{normalize_diallable_chars_only, normalize_digits_only};
use crate::number::PhoneNumber;
use crate::parse::maybe_strip_extension;
use crate::region_meta::{
    is_valid_region_code, metadata_for_region, metadata_for_region_or_calling_code,
    region_code_for_country_code,
};
use crate::region_meta::{PhoneNumberType, ValidationResult};
use crate::validation::{
    can_be_internationally_dialled, country_code_for_region, country_code_for_valid_region,
    has_valid_country_calling_code, is_nanpa_country, is_valid_number, national_significant_number,
    ndd_prefix_for_region, number_type, test_number_length_for,
};

pub const NANPA_COUNTRY_CODE: u32 = 1;
pub const DEFAULT_EXTN_PREFIX: &str = " ext. ";
pub const RFC3966_EXTN_PREFIX: &str = ";ext=";
pub const RFC3966_PREFIX: &str = "tel:";

/// python `PhoneNumberFormat`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PhoneNumberFormat {
    E164 = 0,
    International = 1,
    National = 2,
    Rfc3966 = 3,
}

/// `[_SINGLE_INTERNATIONAL_PREFIX]`.
const SINGLE_INTERNATIONAL_PREFIX: &str = r"[\d]+(?:[~\u{2053}\u{223C}\u{FF5E}][\d]+)?";

/// `[_SEPARATOR_PATTERN]` — VALID_PUNCTUATION repeated.
fn separator_pattern() -> &'static str {
    static P: std::sync::LazyLock<String> = std::sync::LazyLock::new(build_separator_pattern);
    &P
}

fn build_separator_pattern() -> String {
    format!("[{}]{}", crate::parse::VALID_PUNCTUATION, "+")
}

/// `[_FIRST_GROUP_PATTERN]`: matches the first `\N` reference in a format.
const FIRST_GROUP_PATTERN: &str = r"(\\\d)";

fn is_first_group_only_rule(rule: &str) -> bool {
    // python `_formatting_rule_has_first_group_only`: fullmatch of "\\(?\1\\)?"
    // against the rule; rule None (None Option) means true.
    rule == r"\1" || rule == r"(\1)"
}

// --- core NSN formatting ---------------------------------------------------

/// python `_choose_formatting_pattern_for_number`.
pub fn choose_formatting_pattern_for_number<'a>(
    available_formats: &'a [NumberFormat],
    national_number: &str,
) -> Option<&'a NumberFormat> {
    for num_format in available_formats {
        let mut matched = true;
        if let Some(&last_ld) = num_format.leading_digits_pattern.last() {
            // We always use the last leading_digits_pattern, as it is the most
            // detailed.
            matched = engine::is_match_here(last_ld, national_number, false);
        }
        if matched && engine::fullmatch(num_format.pattern, national_number, false) {
            return Some(num_format);
        }
    }
    None
}

/// python `_format_nsn_using_pattern`.
pub fn format_nsn_using_pattern(
    national_number: &str,
    formatting_pattern: &NumberFormat,
    number_format: PhoneNumberFormat,
    carrier_code: Option<&str>,
) -> String {
    let number_format_rule = formatting_pattern.format.unwrap_or("");
    let mut formatted_national_number;

    let carrier = carrier_code.unwrap_or("");
    let carrier_rule = formatting_pattern
        .domestic_carrier_code_formatting_rule
        // python tests these for truthiness: an empty rule counts as none.
        .filter(|r| !r.is_empty())
        .filter(|_| number_format == PhoneNumberFormat::National && !carrier.is_empty());
    if let Some(carrier_rule) = carrier_rule {
        // Replace the $CC in the formatting rule with the desired carrier
        // code, then splice that into the first group reference.
        let cc_format_rule = carrier_rule.replace("$CC", carrier);
        let rule = engine::sub(
            FIRST_GROUP_PATTERN,
            &cc_format_rule,
            number_format_rule,
            false,
            Some(1),
        )
        .unwrap_or_else(|| number_format_rule.to_string());
        formatted_national_number = engine::sub(
            formatting_pattern.pattern,
            &rule,
            national_number,
            false,
            None,
        )
        .unwrap_or_else(|| national_number.to_string());
    } else if let Some(npfr) = formatting_pattern
        .national_prefix_formatting_rule
        .filter(|r| !r.is_empty())
        .filter(|_| number_format == PhoneNumberFormat::National)
    {
        // Use the national prefix formatting rule instead.
        let first_group_rule = engine::sub(
            FIRST_GROUP_PATTERN,
            npfr,
            number_format_rule,
            false,
            Some(1),
        )
        .unwrap_or_else(|| number_format_rule.to_string());
        formatted_national_number = engine::sub(
            formatting_pattern.pattern,
            &first_group_rule,
            national_number,
            false,
            None,
        )
        .unwrap_or_else(|| national_number.to_string());
    } else {
        formatted_national_number = engine::sub(
            formatting_pattern.pattern,
            number_format_rule,
            national_number,
            false,
            None,
        )
        .unwrap_or_else(|| national_number.to_string());
    }

    if number_format == PhoneNumberFormat::Rfc3966 {
        // Strip any leading punctuation, then replace the rest with dashes.
        if engine::is_match_here(separator_pattern(), &formatted_national_number, false) {
            formatted_national_number = engine::sub(
                separator_pattern(),
                "",
                &formatted_national_number,
                false,
                Some(1),
            )
            .unwrap_or_default();
        }
        formatted_national_number = engine::sub(
            separator_pattern(),
            "-",
            &formatted_national_number,
            false,
            None,
        )
        .unwrap_or(formatted_national_number);
    }

    formatted_national_number
}

/// python `_format_nsn`.
pub fn format_nsn(
    number: &str,
    metadata: &RegionMetadata,
    num_format: PhoneNumberFormat,
    carrier_code: Option<&str>,
) -> String {
    let available_formats: &[NumberFormat] =
        if metadata.intl_number_format.is_empty() || num_format == PhoneNumberFormat::National {
            metadata.number_format
        } else {
            metadata.intl_number_format
        };
    match choose_formatting_pattern_for_number(available_formats, number) {
        None => number.to_string(),
        Some(pattern) => format_nsn_using_pattern(number, pattern, num_format, carrier_code),
    }
}

/// python `_prefix_number_with_country_calling_code`.
pub fn prefix_number_with_country_calling_code(
    country_code: Option<u32>,
    num_format: PhoneNumberFormat,
    formatted_number: &str,
) -> String {
    // python formats a None country code as the literal string "None".
    let cc = match country_code {
        Some(cc) => cc.to_string(),
        None => "None".to_string(),
    };
    match num_format {
        PhoneNumberFormat::E164 => format!("+{cc}{formatted_number}"),
        PhoneNumberFormat::International => format!("+{cc} {formatted_number}"),
        PhoneNumberFormat::Rfc3966 => format!("{RFC3966_PREFIX}+{cc}-{formatted_number}"),
        PhoneNumberFormat::National => formatted_number.to_string(),
    }
}

/// python `_maybe_append_formatted_extension`.
pub fn maybe_append_formatted_extension(
    numobj: &PhoneNumber,
    metadata: &RegionMetadata,
    num_format: PhoneNumberFormat,
    number: &str,
) -> String {
    if let Some(extension) = numobj.extension.as_deref() {
        if !extension.is_empty() {
            if num_format == PhoneNumberFormat::Rfc3966 {
                return format!("{number}{RFC3966_EXTN_PREFIX}{extension}");
            }
            return match metadata.preferred_extn_prefix {
                Some(prefix) => format!("{number}{prefix}{extension}"),
                None => format!("{number}{DEFAULT_EXTN_PREFIX}{extension}"),
            };
        }
    }
    number.to_string()
}

fn formatting_metadata_for(cc: u32) -> Option<&'static RegionMetadata> {
    let region_code = region_code_for_country_code(cc);
    metadata_for_region_or_calling_code(cc, region_code)
}

// --- public API -------------------------------------------------------------

/// python `format_number`.
pub fn format_number(numobj: &PhoneNumber, num_format: PhoneNumberFormat) -> String {
    if numobj.national_number.unwrap_or(0) == 0 {
        let raw_input = numobj.raw_input.as_deref().unwrap_or("");
        if !raw_input.is_empty()
            && numobj.country_code.is_some()
            && numobj.country_code_source == crate::CountryCodeSource::FromDefaultCountry
            && num_format == PhoneNumberFormat::E164
        {
            return prefix_number_with_country_calling_code(
                numobj.country_code,
                num_format,
                raw_input,
            );
        } else if !raw_input.is_empty() || numobj.country_code.is_none() {
            return numobj.raw_input.clone().unwrap_or_default();
        }
    }
    let country_calling_code = numobj.country_code;
    let nsn = national_significant_number(numobj);
    if num_format == PhoneNumberFormat::E164 {
        return prefix_number_with_country_calling_code(country_calling_code, num_format, &nsn);
    }
    if !has_valid_country_calling_code(country_calling_code) {
        return nsn;
    }
    let cc = country_calling_code.unwrap();
    let metadata = match formatting_metadata_for(cc) {
        Some(m) => m,
        None => return nsn,
    };
    let mut formatted_number = format_nsn(&nsn, metadata, num_format, None);
    formatted_number =
        maybe_append_formatted_extension(numobj, metadata, num_format, &formatted_number);
    prefix_number_with_country_calling_code(Some(cc), num_format, &formatted_number)
}

/// A `'static` copy of `s`, shared by every caller passing the same text.
///
/// `NumberFormat` holds `'static` strings (the metadata's), and the regex
/// cache keys on their addresses, so formats built at run time (python
/// `format_by_pattern`'s user formats) go through here: each distinct string
/// is leaked once rather than on every call.
pub fn intern(s: &str) -> &'static str {
    use std::collections::HashSet;
    use std::sync::{LazyLock, Mutex};
    static POOL: LazyLock<Mutex<HashSet<&'static str>>> = LazyLock::new(Default::default);
    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&interned) = pool.get(s) {
        return interned;
    }
    let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
    pool.insert(leaked);
    leaked
}

/// The user-defined format chosen by [`try_format_by_pattern`] has no
/// `format` string (python raises `TypeError` from `re.sub`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MissingFormat;

impl std::fmt::Display for MissingFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the matching NumberFormat has no format string")
    }
}

impl std::error::Error for MissingFormat {}

/// python `format_by_pattern`. A matching format without a `format` string
/// formats as the plain national significant number; see
/// [`try_format_by_pattern`] to detect that instead.
pub fn format_by_pattern(
    numobj: &PhoneNumber,
    number_format: PhoneNumberFormat,
    user_defined_formats: &[NumberFormat],
) -> String {
    try_format_by_pattern(numobj, number_format, user_defined_formats)
        .unwrap_or_else(|MissingFormat| national_significant_number(numobj))
}

/// python `format_by_pattern`, failing where python raises because the
/// matching user-defined format has no `format` string.
pub fn try_format_by_pattern(
    numobj: &PhoneNumber,
    number_format: PhoneNumberFormat,
    user_defined_formats: &[NumberFormat],
) -> Result<String, MissingFormat> {
    let country_code = numobj.country_code;
    let nsn = national_significant_number(numobj);
    if !has_valid_country_calling_code(country_code) {
        return Ok(nsn);
    }
    let cc = country_code.unwrap();
    let metadata = match formatting_metadata_for(cc) {
        Some(m) => m,
        None => return Ok(nsn),
    };

    let mut formatted_number;
    match choose_formatting_pattern_for_number(user_defined_formats, &nsn) {
        None => formatted_number = nsn.clone(),
        Some(formatting_pattern) => {
            if formatting_pattern.format.is_none() {
                return Err(MissingFormat);
            }
            let mut num_format_copy = *formatting_pattern;
            if let Some(np_formatting_rule) = formatting_pattern.national_prefix_formatting_rule {
                if !np_formatting_rule.is_empty() {
                    match metadata.national_prefix {
                        Some(national_prefix) if !national_prefix.is_empty() => {
                            // Replace $NP with national prefix and $FG with
                            // the first group (\1) matcher.
                            if np_formatting_rule.contains("$NP")
                                || np_formatting_rule.contains("$FG")
                            {
                                let np_rule = np_formatting_rule
                                    .replace("$NP", national_prefix)
                                    .replace("$FG", r"\1");
                                num_format_copy.national_prefix_formatting_rule =
                                    Some(intern(&np_rule));
                            }
                        }
                        // No national prefix: drop any formatting rule for it.
                        _ => num_format_copy.national_prefix_formatting_rule = None,
                    }
                }
            }
            formatted_number =
                format_nsn_using_pattern(&nsn, &num_format_copy, number_format, None);
        }
    }
    formatted_number =
        maybe_append_formatted_extension(numobj, metadata, number_format, &formatted_number);
    Ok(prefix_number_with_country_calling_code(
        country_code,
        number_format,
        &formatted_number,
    ))
}

/// python `format_national_number_with_carrier_code`.
pub fn format_national_number_with_carrier_code(
    numobj: &PhoneNumber,
    carrier_code: &str,
) -> String {
    let country_code = numobj.country_code;
    let nsn = national_significant_number(numobj);
    if !has_valid_country_calling_code(country_code) {
        return nsn;
    }
    let cc = country_code.unwrap();
    let metadata = match formatting_metadata_for(cc) {
        Some(m) => m,
        None => return nsn,
    };
    let mut formatted_number = format_nsn(
        &nsn,
        metadata,
        PhoneNumberFormat::National,
        Some(carrier_code),
    );
    formatted_number = maybe_append_formatted_extension(
        numobj,
        metadata,
        PhoneNumberFormat::National,
        &formatted_number,
    );
    prefix_number_with_country_calling_code(
        country_code,
        PhoneNumberFormat::National,
        &formatted_number,
    )
}

/// python `format_national_number_with_preferred_carrier_code`.
pub fn format_national_number_with_preferred_carrier_code(
    numobj: &PhoneNumber,
    fallback_carrier_code: &str,
) -> String {
    let carrier_code = match numobj.preferred_domestic_carrier_code.as_deref() {
        Some(cc) if !cc.is_empty() => cc,
        _ => fallback_carrier_code,
    };
    format_national_number_with_carrier_code(numobj, carrier_code)
}

/// python `format_number_for_mobile_dialing`.
pub fn format_number_for_mobile_dialing(
    numobj: &PhoneNumber,
    region_calling_from: &str,
    with_formatting: bool,
) -> String {
    let country_calling_code = numobj.country_code;
    if !has_valid_country_calling_code(country_calling_code) {
        return numobj.raw_input.clone().unwrap_or_default();
    }
    let cc = country_calling_code.unwrap();
    let mut numobj_no_ext = numobj.clone();
    numobj_no_ext.extension = None;
    let region_code = region_code_for_country_code(cc);
    let numobj_type = number_type(&numobj_no_ext);
    let is_valid_number_flag = numobj_type != PhoneNumberType::Unknown;
    let mut formatted_number = String::new();
    if region_calling_from == region_code {
        let is_fixed_line_or_mobile = matches!(
            numobj_type,
            PhoneNumberType::FixedLine
                | PhoneNumberType::Mobile
                | PhoneNumberType::FixedLineOrMobile
        );
        if region_code == "BR" && is_fixed_line_or_mobile {
            let carrier = numobj_no_ext
                .preferred_domestic_carrier_code
                .as_deref()
                .unwrap_or("");
            if !carrier.is_empty() {
                formatted_number =
                    format_national_number_with_preferred_carrier_code(&numobj_no_ext, "");
            }
            // else: Brazilian fixed line and mobile numbers need a carrier
            // code; we return an empty string.
        } else if cc == NANPA_COUNTRY_CODE {
            let metadata = metadata_for_region(region_calling_from);
            let not_too_short = match metadata {
                Some(md) => {
                    test_number_length_for(&national_significant_number(&numobj_no_ext), md)
                        != ValidationResult::TooShort
                }
                None => false,
            };
            if can_be_internationally_dialled(&numobj_no_ext) && not_too_short {
                formatted_number = format_number(&numobj_no_ext, PhoneNumberFormat::International);
            } else {
                formatted_number = format_number(&numobj_no_ext, PhoneNumberFormat::National);
            }
        } else if ((region_code == crate::region_meta::REGION_CODE_FOR_NON_GEO_ENTITY)
            || ((region_code == "MX" || region_code == "CL" || region_code == "UZ")
                && is_fixed_line_or_mobile))
            && can_be_internationally_dialled(&numobj_no_ext)
        {
            formatted_number = format_number(&numobj_no_ext, PhoneNumberFormat::International);
        } else {
            formatted_number = format_number(&numobj_no_ext, PhoneNumberFormat::National);
        }
    } else if is_valid_number_flag && can_be_internationally_dialled(&numobj_no_ext) {
        if with_formatting {
            return format_number(&numobj_no_ext, PhoneNumberFormat::International);
        } else {
            return format_number(&numobj_no_ext, PhoneNumberFormat::E164);
        }
    }

    if with_formatting {
        formatted_number
    } else {
        normalize_diallable_chars_only(&formatted_number)
    }
}

/// python `format_out_of_country_calling_number`.
pub fn format_out_of_country_calling_number(
    numobj: &PhoneNumber,
    region_calling_from: &str,
) -> String {
    if !is_valid_region_code(region_calling_from) {
        return format_number(numobj, PhoneNumberFormat::International);
    }
    let country_code_opt = numobj.country_code;
    let nsn = national_significant_number(numobj);
    if !has_valid_country_calling_code(country_code_opt) {
        return nsn;
    }
    let country_code = country_code_opt.unwrap();
    if country_code == NANPA_COUNTRY_CODE {
        if is_nanpa_country(region_calling_from) {
            return format!(
                "{country_code} {}",
                format_number(numobj, PhoneNumberFormat::National)
            );
        }
    } else if country_code == country_code_for_valid_region(region_calling_from) {
        return format_number(numobj, PhoneNumberFormat::National);
    }

    let metadata_for_region_calling_from =
        metadata_for_region_or_calling_code(country_code, &region_calling_from.to_uppercase());
    let international_prefix = metadata_for_region_calling_from
        .and_then(|m| m.international_prefix)
        .unwrap_or("");

    // In general, if there is a preferred international prefix, use that.
    // Otherwise, for regions with multiple international prefixes the
    // INTERNATIONAL format is returned.
    let mut i18n_prefix_for_formatting = String::new();
    let preferred = metadata_for_region_calling_from.and_then(|m| m.preferred_international_prefix);
    if let Some(pref) = preferred {
        i18n_prefix_for_formatting = pref.to_string();
    } else if engine::fullmatch(SINGLE_INTERNATIONAL_PREFIX, international_prefix, false) {
        i18n_prefix_for_formatting = international_prefix.to_string();
    }

    let metadata_for_region = match formatting_metadata_for(country_code) {
        Some(m) => m,
        None => return nsn,
    };
    let formatted_national_number = format_nsn(
        &nsn,
        metadata_for_region,
        PhoneNumberFormat::International,
        None,
    );
    let mut formatted_number = maybe_append_formatted_extension(
        numobj,
        metadata_for_region,
        PhoneNumberFormat::International,
        &formatted_national_number,
    );
    if !i18n_prefix_for_formatting.is_empty() {
        formatted_number =
            format!("{i18n_prefix_for_formatting} {country_code} {formatted_number}");
    } else {
        formatted_number = prefix_number_with_country_calling_code(
            Some(country_code),
            PhoneNumberFormat::International,
            &formatted_number,
        );
    }
    formatted_number
}

/// python `_raw_input_contains_national_prefix`.
fn raw_input_contains_national_prefix(
    raw_input: Option<&str>,
    national_prefix: &str,
    region_code: &str,
) -> bool {
    let Some(raw) = raw_input else {
        return false;
    };
    let nnn = normalize_digits_only(raw, false);
    match nnn.strip_prefix(national_prefix) {
        Some(rest) => crate::parse::parse(rest, Some(region_code), false)
            .is_ok_and(|number| is_valid_number(&number)),
        None => false,
    }
}

/// python `_choose_formatting_pattern_for_numobj`.
fn choose_formatting_pattern_for_numobj(numobj: &PhoneNumber) -> Option<NumberFormat> {
    let cc = numobj.country_code.unwrap_or(0);
    let phone_number_region = region_code_for_country_code(cc);
    let metadata = metadata_for_region_or_calling_code(cc, phone_number_region)?;
    let national_number = national_significant_number(numobj);
    choose_formatting_pattern_for_number(metadata.number_format, &national_number).copied()
}

/// python `format_in_original_format`.
pub fn format_in_original_format(numobj: &PhoneNumber, region_calling_from: &str) -> String {
    let format_rule = choose_formatting_pattern_for_numobj(numobj);
    if numobj.raw_input.is_some() && format_rule.is_none() {
        return numobj.raw_input.clone().unwrap_or_default();
    }
    if numobj.country_code_source == crate::CountryCodeSource::Unspecified {
        return format_number(numobj, PhoneNumberFormat::National);
    }

    let mut formatted_number =
        format_original_allow_mods(numobj, region_calling_from, format_rule.as_ref());
    let num_raw_input = numobj.raw_input.as_deref().unwrap_or("");
    if !num_raw_input.is_empty() {
        let normalized_formatted = normalize_diallable_chars_only(&formatted_number);
        let normalized_raw = normalize_diallable_chars_only(num_raw_input);
        if normalized_formatted != normalized_raw {
            formatted_number = num_raw_input.to_string();
        }
    }
    formatted_number
}

/// python `_format_original_allow_mods`.
fn format_original_allow_mods(
    numobj: &PhoneNumber,
    region_calling_from: &str,
    format_rule: Option<&NumberFormat>,
) -> String {
    use crate::CountryCodeSource;
    match numobj.country_code_source {
        CountryCodeSource::FromNumberWithPlusSign => {
            format_number(numobj, PhoneNumberFormat::International)
        }
        CountryCodeSource::FromNumberWithIdd => {
            format_out_of_country_calling_number(numobj, region_calling_from)
        }
        CountryCodeSource::FromNumberWithoutPlusSign => {
            // python `[1:]`: drops the first character (normally the `+`,
            // but `format_number` returns `raw_input` for a national number
            // of 0, which can start with any character).
            let formatted = format_number(numobj, PhoneNumberFormat::International);
            let mut rest = formatted.chars();
            rest.next();
            rest.as_str().to_string()
        }
        _ => {
            let cc = numobj.country_code.unwrap_or(0);
            let region_code = region_code_for_country_code(cc);
            let national_prefix = ndd_prefix_for_region(region_code, true);
            let national_format = format_number(numobj, PhoneNumberFormat::National);
            let national_prefix = match national_prefix {
                Some(np) if !np.is_empty() => np,
                _ => return national_format,
            };
            if raw_input_contains_national_prefix(
                numobj.raw_input.as_deref(),
                &national_prefix,
                region_code,
            ) {
                return national_format;
            }
            let Some(format_rule) = format_rule else {
                return national_format;
            };
            let Some(candidate_rule) = format_rule.national_prefix_formatting_rule else {
                return national_format;
            };
            // We assume that the first-group symbol will never be _before_
            // the national prefix.
            let index_of_first_group = candidate_rule.find(r"\1");
            match index_of_first_group {
                Some(idx) if idx > 0 => {}
                _ => return national_format,
            }
            let idx = index_of_first_group.unwrap();
            let candidate_prefix = &candidate_rule[..idx];
            let candidate_prefix = normalize_digits_only(candidate_prefix, false);
            if candidate_prefix.is_empty() {
                // National prefix not used when formatting this number.
                return national_format;
            }
            // Otherwise, we need to remove the national prefix from our output.
            let mut new_format_rule = *format_rule;
            new_format_rule.national_prefix_formatting_rule = None;
            format_by_pattern(
                numobj,
                PhoneNumberFormat::National,
                std::slice::from_ref(&new_format_rule),
            )
        }
    }
}

/// python `_ALL_PLUS_NUMBER_GROUPING_SYMBOLS` + `_normalize_helper` for the
/// keeping-alpha path: keep digits, upper-case letters and normalised
/// grouping characters; drop everything else.
fn normalize_grouping_chars(number: &str) -> String {
    let mut out = String::with_capacity(number.len());
    for c in number.chars() {
        if let Some(u) = c.to_uppercase().next() {
            if u.is_ascii_alphanumeric() {
                out.push(u);
            } else {
                match u {
                    '-' | '\u{FF0D}' | '\u{2010}'..='\u{2015}' | '\u{2212}' => out.push('-'),
                    '/' | '\u{FF0F}' => out.push('/'),
                    ' ' | '\u{3000}' | '\u{2060}' => out.push(' '),
                    '.' | '\u{FF0E}' => out.push('.'),
                    _ => {}
                }
            }
        }
    }
    out
}

/// python `format_out_of_country_keeping_alpha_chars`.
pub fn format_out_of_country_keeping_alpha_chars(
    numobj: &PhoneNumber,
    region_calling_from: &str,
) -> String {
    let raw = match numobj.raw_input.as_deref() {
        Some(r) if !r.is_empty() => r,
        _ => return format_out_of_country_calling_number(numobj, region_calling_from),
    };
    let mut num_raw_input = raw.to_string();
    let country_code_opt = numobj.country_code;
    if !has_valid_country_calling_code(country_code_opt) {
        return num_raw_input;
    }
    let country_code = country_code_opt.unwrap();
    num_raw_input = normalize_grouping_chars(&num_raw_input);

    let national_number = national_significant_number(numobj);
    if national_number.chars().count() > 3 {
        let prefix3: String = national_number.chars().take(3).collect();
        if let Some(idx) = num_raw_input.find(&prefix3) {
            num_raw_input = num_raw_input[idx..].to_string();
        }
    }

    let metadata_for_region_calling_from =
        metadata_for_region(region_calling_from.to_uppercase().as_str());
    if country_code == NANPA_COUNTRY_CODE {
        if is_nanpa_country(region_calling_from) {
            return format!("{country_code} {num_raw_input}");
        }
    } else if metadata_for_region_calling_from.is_some()
        && country_code == country_code_for_region(region_calling_from)
    {
        let md = metadata_for_region_calling_from.unwrap();
        let formatting_pattern =
            choose_formatting_pattern_for_number(md.number_format, &national_number);
        let Some(pattern) = formatting_pattern else {
            return num_raw_input;
        };
        let mut new_format = *pattern;
        new_format.pattern = r"(\d+)(.*)";
        new_format.format = Some(r"\1\2");
        return format_nsn_using_pattern(
            &num_raw_input,
            &new_format,
            PhoneNumberFormat::National,
            None,
        );
    }

    let mut i18n_prefix_for_formatting = String::new();
    if let Some(md_from) = metadata_for_region_calling_from {
        if let Some(international_prefix) = md_from.international_prefix {
            if engine::fullmatch(SINGLE_INTERNATIONAL_PREFIX, international_prefix, false) {
                i18n_prefix_for_formatting = international_prefix.to_string();
            } else {
                i18n_prefix_for_formatting = md_from
                    .preferred_international_prefix
                    .unwrap_or("")
                    .to_string();
            }
        } else {
            i18n_prefix_for_formatting = md_from
                .preferred_international_prefix
                .unwrap_or("")
                .to_string();
        }
    }

    let metadata_for_region = match formatting_metadata_for(country_code) {
        Some(m) => m,
        None => return num_raw_input,
    };
    let (_extension, stripped_number) = maybe_strip_extension(&num_raw_input);
    let mut formatted_number = maybe_append_formatted_extension(
        numobj,
        metadata_for_region,
        PhoneNumberFormat::International,
        &stripped_number,
    );
    if !i18n_prefix_for_formatting.is_empty() {
        formatted_number =
            format!("{i18n_prefix_for_formatting} {country_code} {formatted_number}");
    } else {
        formatted_number = prefix_number_with_country_calling_code(
            Some(country_code),
            PhoneNumberFormat::International,
            &formatted_number,
        );
    }
    formatted_number
}

/// python `_formatting_rule_has_first_group_only` exposed for parity tests.
pub fn formatting_rule_has_first_group_only(rule: Option<&str>) -> bool {
    match rule {
        None => true,
        Some(r) => is_first_group_only_rule(r),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    fn f(num: &str, region: Option<&str>, fmt: PhoneNumberFormat) -> String {
        let n = parse(num, region, true).unwrap();
        format_number(&n, fmt)
    }

    #[test]
    fn us_formats() {
        assert_eq!(
            f("+1 650 253 0000", None, PhoneNumberFormat::E164),
            "+16502530000"
        );
        assert_eq!(
            f("+1 650 253 0000", None, PhoneNumberFormat::International),
            "+1 650-253-0000"
        );
        assert_eq!(
            f("+1 650 253 0000", None, PhoneNumberFormat::National),
            "(650) 253-0000"
        );
        assert_eq!(
            f("+1 650 253 0000", None, PhoneNumberFormat::Rfc3966),
            "tel:+1-650-253-0000"
        );
    }

    #[test]
    fn gb_formats_with_national_prefix() {
        assert_eq!(
            f("020 7188 6688", Some("GB"), PhoneNumberFormat::National),
            "020 7188 6688"
        );
        assert_eq!(
            f(
                "020 7188 6688",
                Some("GB"),
                PhoneNumberFormat::International
            ),
            "+44 20 7188 6688"
        );
    }

    #[test]
    fn de_formats() {
        assert_eq!(
            f("030 123456", Some("DE"), PhoneNumberFormat::National),
            "030 123456"
        );
        assert_eq!(
            f("030 123456", Some("DE"), PhoneNumberFormat::International),
            "+49 30 123456"
        );
    }

    #[test]
    fn extensions_and_italian_zero() {
        let n = parse("1-800-FOO-BAR-1234 ext. 5678", Some("US"), true).unwrap();
        assert_eq!(
            format_number(&n, PhoneNumberFormat::International),
            "+1 8003662271234 ext. 5678"
        );
        let n = parse("+3902123456789", None, true).unwrap();
        assert_eq!(
            format_number(&n, PhoneNumberFormat::National),
            "02 1234 56789"
        );
        assert_eq!(format_number(&n, PhoneNumberFormat::E164), "+3902123456789");
    }

    #[test]
    fn original_format_raw_input_starting_with_multibyte_char() {
        // national_number 0: format_number returns raw_input, whose first
        // character (not byte) python's `[1:]` drops. Found by
        // fuzz/fuzz_targets/phone_number.rs.
        let n = PhoneNumber {
            country_code: Some(44),
            national_number: Some(0),
            raw_input: Some("\u{4d80d}123".to_string()),
            country_code_source: crate::CountryCodeSource::FromNumberWithoutPlusSign,
            ..PhoneNumber::new()
        };
        assert_eq!(format_in_original_format(&n, "GB"), "\u{4d80d}123");
        assert_eq!(
            format_original_allow_mods(&n, "GB", None),
            "123",
            "drops the first character"
        );
    }

    #[test]
    fn out_of_country() {
        let n = parse("+1 650 253 0000", None, false).unwrap();
        assert_eq!(
            format_out_of_country_calling_number(&n, "US"),
            "1 (650) 253-0000"
        );
        let n2 = parse("+441123456789", None, false).unwrap();
        assert_eq!(
            format_out_of_country_calling_number(&n2, "US"),
            "011 44 112 345 6789"
        );
    }
}
