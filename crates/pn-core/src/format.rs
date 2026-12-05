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
    P.as_str()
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
            matched = engine::is_match_here_static(last_ld, national_number);
        }
        if matched && engine::fullmatch_static(num_format.pattern, national_number) {
            return Some(num_format);
        }
    }
    None
}

/// [`choose_formatting_pattern_for_number`] for a metadata format list.
/// Lists are `'static`, so each gets combined digit DFAs, built on first use
/// and cached by address: one walk of an all-digit national number finds
/// the first format whose last leading-digits pattern matches a prefix of
/// it and whose pattern matches all of it, which is python's choice.
pub(crate) fn choose_formatting_pattern_static(
    available_formats: &'static [NumberFormat],
    national_number: &str,
) -> Option<&'static NumberFormat> {
    match choose_with_format_dfas(available_formats, national_number) {
        Some(chosen) => chosen.map(|i| &available_formats[i]),
        None => choose_formatting_pattern_for_number(available_formats, national_number),
    }
}

/// DFAs over a format list, [`FormatDfas::CHUNK`] formats at a time. In
/// each chunk's DFA, format `k`'s last leading-digits pattern reports bit
/// `k` and its pattern bit `8 + k`.
struct FormatDfas {
    /// `(index of the chunk's first format, its DFA, bits of its formats
    /// that have no leading-digits pattern)`.
    chunks: Vec<(usize, engine::DigitDfa, u16)>,
}

impl FormatDfas {
    const CHUNK: usize = 8;

    fn build(formats: &[NumberFormat]) -> Option<Self> {
        let mut chunks = Vec::new();
        for (c, chunk) in formats.chunks(Self::CHUNK).enumerate() {
            let (mut patterns, mut bits) = (Vec::new(), Vec::new());
            let mut no_leading_digits = 0u16;
            for (k, format) in chunk.iter().enumerate() {
                match format.leading_digits_pattern.last() {
                    Some(&ld) => {
                        patterns.push(ld);
                        bits.push(1u16 << k);
                    }
                    None => no_leading_digits |= 1 << k,
                }
                patterns.push(format.pattern);
                bits.push(1u16 << (8 + k));
            }
            let mut dfa = engine::DigitDfa::build_many(&patterns)?;
            dfa.remap_masks(&bits);
            chunks.push((c * Self::CHUNK, dfa, no_leading_digits));
        }
        Some(Self { chunks })
    }

    /// `Some(index of the chosen format, if any)`, or `None` if
    /// `national_number` is not all ASCII digits.
    fn choose(&self, national_number: &[u8]) -> Option<Option<usize>> {
        for (first, dfa, no_leading_digits) in &self.chunks {
            let (prefix, full) = dfa.prefix_and_full_matches(national_number)?;
            let chosen = (prefix | no_leading_digits) & (full >> 8) & 0xFF;
            if chosen != 0 {
                return Some(Some(first + chosen.trailing_zeros() as usize));
            }
        }
        Some(None)
    }
}

/// [`FormatDfas::choose`] with the DFAs of a `'static` format list, cached
/// by its address and length. `None` when the number is not all ASCII
/// digits or a DFA could not be built (callers then check the formats one
/// by one).
fn choose_with_format_dfas(
    formats: &'static [NumberFormat],
    national_number: &str,
) -> Option<Option<usize>> {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::sync::{Arc, LazyLock, RwLock};
    type Map = HashMap<(usize, usize), Option<Arc<FormatDfas>>>;
    static SHARED: LazyLock<RwLock<Map>> = LazyLock::new(Default::default);
    thread_local! {
        static LOCAL: RefCell<Map> = RefCell::default();
    }
    if formats.is_empty() {
        return Some(None);
    }
    let key = (formats.as_ptr() as usize, formats.len());
    let number = national_number.as_bytes();
    LOCAL.with(|local| {
        if let Some(slot) = local.borrow().get(&key) {
            return slot.as_deref()?.choose(number);
        }
        let found = SHARED.read().expect("format DFA lock").get(&key).cloned();
        let slot = match found {
            Some(slot) => slot,
            None => SHARED
                .write()
                .expect("format DFA lock")
                .entry(key)
                .or_insert_with(|| FormatDfas::build(formats).map(Arc::new))
                .clone(),
        };
        let chosen = slot.as_deref().and_then(|dfas| dfas.choose(number));
        local.borrow_mut().insert(key, slot);
        chosen
    })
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
        let rule = engine::sub_static(
            FIRST_GROUP_PATTERN,
            &cc_format_rule,
            number_format_rule,
            false,
            Some(1),
        )
        .unwrap_or_else(|| number_format_rule.to_string());
        formatted_national_number = engine::sub_static(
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
        let first_group_rule = engine::sub_static(
            FIRST_GROUP_PATTERN,
            npfr,
            number_format_rule,
            false,
            Some(1),
        )
        .unwrap_or_else(|| number_format_rule.to_string());
        formatted_national_number = engine::sub_static(
            formatting_pattern.pattern,
            &first_group_rule,
            national_number,
            false,
            None,
        )
        .unwrap_or_else(|| national_number.to_string());
    } else {
        formatted_national_number = engine::sub_static(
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
        if engine::is_match_here_static(separator_pattern(), &formatted_national_number) {
            formatted_national_number = engine::sub_static(
                separator_pattern(),
                "",
                &formatted_national_number,
                false,
                Some(1),
            )
            .unwrap_or_default();
        }
        formatted_national_number = engine::sub_static(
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
    let available_formats: &'static [NumberFormat] =
        if metadata.intl_number_format.is_empty() || num_format == PhoneNumberFormat::National {
            metadata.number_format
        } else {
            metadata.intl_number_format
        };
    match choose_formatting_pattern_static(available_formats, number) {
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
    let mut out = String::with_capacity(formatted_number.len() + 16);
    push_country_code_prefix(&mut out, country_code, num_format);
    out.push_str(formatted_number);
    out
}

/// Writes what [`prefix_number_with_country_calling_code`] puts before the
/// formatted number.
fn push_country_code_prefix(
    out: &mut String,
    country_code: Option<u32>,
    num_format: PhoneNumberFormat,
) {
    let (before, after) = match num_format {
        PhoneNumberFormat::E164 => ("+", ""),
        PhoneNumberFormat::International => ("+", " "),
        PhoneNumberFormat::Rfc3966 => ("tel:+", "-"),
        PhoneNumberFormat::National => return,
    };
    debug_assert_eq!(RFC3966_PREFIX, "tel:");
    out.push_str(before);
    match country_code {
        Some(cc) => push_decimal(out, cc),
        // python formats a None country code as the literal string "None".
        None => out.push_str("None"),
    }
    out.push_str(after);
}

/// Appends `n` in decimal (as `n.to_string()` would).
pub(crate) fn push_decimal(out: &mut String, n: u32) {
    let mut buf = [0u8; 10];
    let mut i = buf.len();
    let mut n = n;
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.push_str(std::str::from_utf8(&buf[i..]).expect("ASCII digits"));
}

/// The text [`maybe_append_formatted_extension`] appends after the number:
/// the extension prefix and the extension, or `None`.
fn formatted_extension_parts<'a>(
    numobj: &'a PhoneNumber,
    metadata: &RegionMetadata,
    num_format: PhoneNumberFormat,
) -> Option<(&'static str, &'a str)> {
    let extension = numobj.extension.as_deref().filter(|e| !e.is_empty())?;
    let prefix = if num_format == PhoneNumberFormat::Rfc3966 {
        RFC3966_EXTN_PREFIX
    } else {
        metadata
            .preferred_extn_prefix
            .unwrap_or(DEFAULT_EXTN_PREFIX)
    };
    Some((prefix, extension))
}

/// python `_maybe_append_formatted_extension`.
pub fn maybe_append_formatted_extension(
    numobj: &PhoneNumber,
    metadata: &RegionMetadata,
    num_format: PhoneNumberFormat,
    number: &str,
) -> String {
    match formatted_extension_parts(numobj, metadata, num_format) {
        Some((prefix, extension)) => {
            let mut out = String::with_capacity(number.len() + prefix.len() + extension.len());
            out.push_str(number);
            out.push_str(prefix);
            out.push_str(extension);
            out
        }
        None => number.to_string(),
    }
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
    let nsn = crate::validation::nsn(numobj);
    if num_format == PhoneNumberFormat::E164 {
        return prefix_number_with_country_calling_code(country_calling_code, num_format, &nsn);
    }
    if !has_valid_country_calling_code(country_calling_code) {
        return nsn.to_string();
    }
    let cc = country_calling_code.unwrap();
    let metadata = match formatting_metadata_for(cc) {
        Some(m) => m,
        None => return nsn.to_string(),
    };
    let formatted_number = format_nsn(&nsn, metadata, num_format, None);
    // The country code prefix, the formatted number and the extension, as
    // python's `_maybe_append_formatted_extension` and
    // `_prefix_number_with_country_calling_code` build them.
    let extension = formatted_extension_parts(numobj, metadata, num_format);
    let mut out = String::with_capacity(
        formatted_number.len() + 16 + extension.map_or(0, |(p, e)| p.len() + e.len()),
    );
    push_country_code_prefix(&mut out, Some(cc), num_format);
    out.push_str(&formatted_number);
    if let Some((prefix, extension)) = extension {
        out.push_str(prefix);
        out.push_str(extension);
    }
    out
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
    } else if engine::fullmatch_static(SINGLE_INTERNATIONAL_PREFIX, international_prefix) {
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
    choose_formatting_pattern_static(metadata.number_format, &national_number).copied()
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
            choose_formatting_pattern_static(md.number_format, &national_number);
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
            if engine::fullmatch_static(SINGLE_INTERNATIONAL_PREFIX, international_prefix) {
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

    /// The format DFAs choose what the one-by-one check chooses, for every
    /// format list in the metadata (national and international, main and
    /// alternate formats), on each region's example numbers, all their
    /// prefixes and extensions by a digit, one-digit substitutions, and
    /// random digit strings; and they leave non-digit text to it.
    #[test]
    fn format_dfas_choose_like_the_loop() {
        let mut lists: Vec<&'static [NumberFormat]> = Vec::new();
        let mut examples: Vec<Vec<&'static str>> = Vec::new();
        for md in phonenumbers_rs_metadata::regions() {
            let descs = [
                Some(md.general_desc),
                md.fixed_line,
                md.mobile,
                md.toll_free,
                md.premium_rate,
                md.shared_cost,
                md.personal_number,
                md.voip,
                md.pager,
                md.uan,
                md.voicemail,
            ];
            let ex: Vec<&'static str> = descs
                .iter()
                .flatten()
                .filter_map(|d| d.example_number)
                .collect();
            for list in [md.number_format, md.intl_number_format] {
                if !list.is_empty() {
                    lists.push(list);
                    examples.push(ex.clone());
                }
            }
        }
        for cc in phonenumbers_rs_metadata::alt_format_country_codes() {
            lists.push(phonenumbers_rs_metadata::alt_formats(cc));
            examples.push(Vec::new());
        }
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rand = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let (mut checked, mut chosen, mut with_dfas) = (0usize, 0usize, 0usize);
        for (list, ex) in lists.iter().zip(&examples) {
            let mut numbers: Vec<String> = Vec::new();
            for e in ex {
                for end in 0..=e.len() {
                    numbers.push(e[..end].to_string());
                }
                for d in '0'..='9' {
                    numbers.push(format!("{e}{d}"));
                }
                for i in 0..e.len() {
                    for d in ['0', '1', '5', '9'] {
                        let mut s = e.to_string();
                        s.replace_range(i..=i, &d.to_string());
                        numbers.push(s);
                    }
                }
            }
            for _ in 0..400 {
                let len = 1 + (rand() % 17) as usize;
                numbers.push(
                    (0..len)
                        .map(|_| char::from(b'0' + (rand() % 10) as u8))
                        .collect(),
                );
            }
            for n in &numbers {
                let fast = choose_formatting_pattern_static(list, n).map(std::ptr::from_ref);
                let slow = choose_formatting_pattern_for_number(list, n).map(std::ptr::from_ref);
                assert_eq!(
                    fast,
                    slow,
                    "{n:?} with formats {:?}",
                    list.first().map(|f| f.pattern)
                );
                checked += 1;
                chosen += usize::from(fast.is_some());
            }
            for text in ["12a3", "1\u{0661}2", "+1"] {
                assert_eq!(choose_with_format_dfas(list, text), None, "{text:?}");
            }
            with_dfas += usize::from(choose_with_format_dfas(list, "").is_some());
        }
        // Every list gets DFAs (none falls back to the loop).
        assert_eq!(with_dfas, lists.len());
        assert!(
            checked > 150_000 && chosen > 40_000,
            "{checked} checked, {chosen} chosen"
        );
    }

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
