//! Offline geocoding, carrier and timezone lookups — ports of
//! `geocoder`/`carrier`/`timezone`/`prefix` built on the generated tables.

use phonenumbers_rs_metadata::generated::geo::{CARRIER, GEOCODING, LOCALES, TIMEZONES};
use phonenumbers_rs_metadata::structs::LangGeoIndex;

use crate::format::{format_number, PhoneNumberFormat};
use crate::number::PhoneNumber;
use crate::parse::parse;
use crate::region_meta::{
    region_code_for_country_code, region_codes_for_country_code, PhoneNumberType,
};
use crate::validation::{
    is_mobile_number_portable_region, is_valid_number_for_region, national_significant_number,
    number_type, region_code_for_number,
};

pub const UNKNOWN_TIMEZONE: &str = "Etc/Unknown";

const GEO_MOBILE_COUNTRIES: [u32; 5] = [52, 54, 55, 62, 86];

const LONGEST_PREFIX: usize = 9;

/// python `country_mobile_token`.
pub fn country_mobile_token(country_code: u32) -> &'static str {
    match country_code {
        54 => "9",
        _ => "",
    }
}

/// python `is_number_type_geographical`.
pub fn is_number_type_geographical(num_type: PhoneNumberType, country_code: u32) -> bool {
    num_type == PhoneNumberType::FixedLine
        || num_type == PhoneNumberType::FixedLineOrMobile
        || (GEO_MOBILE_COUNTRIES.contains(&country_code) && num_type == PhoneNumberType::Mobile)
}

/// python `prefix._LOCALE_NORMALIZATION_MAP`.
fn normalize_locale(full_locale: &str) -> Option<&'static str> {
    match full_locale {
        "zh_TW" | "zh_HK" | "zh_MO" => Some("zh_Hant"),
        _ => None,
    }
}

fn may_fall_back_to_english(lang: &str) -> bool {
    lang != "zh" && lang != "ja" && lang != "ko"
}

fn full_locale(lang: &str, script: Option<&str>, region: Option<&str>) -> String {
    match (script, region) {
        (Some(s), Some(r)) => format!("{lang}_{s}_{r}"),
        (Some(s), None) => format!("{lang}_{s}"),
        (None, Some(r)) => format!("{lang}_{r}"),
        (None, None) => lang.to_string(),
    }
}

/// python `prefix._find_lang` over the set of language entries stored for one
/// matched prefix.
fn find_lang<'t>(
    table: &'t LangGeoIndex,
    range: (usize, usize),
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> Option<&'t str> {
    let has = |key: &str| {
        (range.0..range.1)
            .map(|i| table.entry(i))
            .find(|(l, _)| *l == key)
            .map(|(_, d)| d)
    };
    let full = full_locale(lang, script, region);
    if let Some(norm) = normalize_locale(&full) {
        if let Some(d) = has(norm) {
            return Some(d);
        }
    }
    if let Some(d) = has(&full) {
        return Some(d);
    }
    if let Some(s) = script {
        let ls = format!("{lang}_{s}");
        if let Some(d) = has(&ls) {
            return Some(d);
        }
    }
    if let Some(r) = region {
        let lr = format!("{lang}_{r}");
        if let Some(d) = has(&lr) {
            return Some(d);
        }
    }
    if let Some(d) = has(lang) {
        return Some(d);
    }
    if may_fall_back_to_english(lang) {
        return has("en");
    }
    None
}

/// The number's E.164 form does not start with `+`, so it cannot be looked
/// up by prefix. python raises `Exception("Expect E164 number to start with
/// +")` here. It happens for numbers that are not valid (an unknown calling
/// code, or a national number of 0 with a `raw_input`), which the
/// `*_valid_number` functions and `time_zones_for_geographical_number`
/// assume they are not given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NotE164;

impl std::fmt::Display for NotE164 {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Expect E164 number to start with +")
    }
}

impl std::error::Error for NotE164 {}

/// The digits after the `+` of the number's E.164 form, as digit values.
fn e164_lookup_digits(numobj: &PhoneNumber) -> Result<LookupDigits, NotE164> {
    let e164 = format_number(numobj, PhoneNumberFormat::E164);
    let rest = e164.strip_prefix('+').ok_or(NotE164)?;
    Ok(lookup_digits(rest))
}

/// python `prefix._prefix_description_for_number`.
fn prefix_description_for_number(
    table: &LangGeoIndex,
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> Result<String, NotE164> {
    let digits = e164_lookup_digits(numobj)?;
    for prefix_len in (1..=LONGEST_PREFIX).rev() {
        if let Some(range) = table.prefix_range(&digits, prefix_len) {
            if let Some(name) = find_lang(table, range, lang, script, region) {
                return Ok(name.to_string());
            }
            // Language not available for this prefix; try a shorter prefix.
        }
    }
    Ok(String::new())
}

/// python `geocoder._region_display_name`.
fn region_display_name(region_code: Option<&str>, lang: &str) -> String {
    match region_code {
        Some(r) => LOCALES.name(r, lang).unwrap_or("").to_string(),
        None => String::new(),
    }
}

/// python `geocoder.country_name_for_number`.
pub fn country_name_for_number(
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> String {
    let _ = (script, region); // python ignores them for country names
    let region_codes = region_codes_for_country_code(numobj.country_code.unwrap_or(0));
    if region_codes.len() == 1 {
        region_display_name(Some(region_codes[0].region), lang)
    } else {
        let mut region_where_number_is_valid = "ZZ";
        for entry in region_codes {
            if is_valid_number_for_region(numobj, Some(entry.region)) {
                if region_where_number_is_valid != "ZZ" {
                    return String::new();
                }
                region_where_number_is_valid = entry.region;
            }
        }
        region_display_name(Some(region_where_number_is_valid), lang)
    }
}

/// python `geocoder.description_for_valid_number`. Returns an empty string
/// where python raises; see [`try_description_for_valid_number`].
pub fn description_for_valid_number(
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> String {
    try_description_for_valid_number(numobj, lang, script, region).unwrap_or_default()
}

/// [`description_for_valid_number`], with an error where python raises.
pub fn try_description_for_valid_number(
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> Result<String, NotE164> {
    let number_region = region_code_for_number(numobj);
    if region.is_none() || region == number_region {
        let cc = numobj.country_code.unwrap_or(0);
        let mobile_token = country_mobile_token(cc);
        let national_number = national_significant_number(numobj);
        if !mobile_token.is_empty() && national_number.starts_with(mobile_token) {
            // Strip the mobile token (e.g. Argentina) before geocoding.
            let stripped = &national_number[mobile_token.len()..];
            let region_for_parse = region_code_for_country_code(cc).to_string();
            let copied = parse(stripped, Some(&region_for_parse), false)
                .ok()
                .unwrap_or_else(|| numobj.clone());
            let area = prefix_description_for_number(&GEOCODING, &copied, lang, script, region)?;
            if !area.is_empty() {
                return Ok(area);
            }
        } else {
            let area = prefix_description_for_number(&GEOCODING, numobj, lang, script, region)?;
            if !area.is_empty() {
                return Ok(area);
            }
        }
        // Fall back to the description of the number's region.
        Ok(country_name_for_number(numobj, lang, script, region))
    } else {
        Ok(region_display_name(number_region, lang))
    }
}

/// python `geocoder.description_for_number`.
pub fn description_for_number(
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> String {
    try_description_for_number(numobj, lang, script, region).unwrap_or_default()
}

/// [`description_for_number`], with an error where python raises.
pub fn try_description_for_number(
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> Result<String, NotE164> {
    let ntype = number_type(numobj);
    if ntype == PhoneNumberType::Unknown {
        return Ok(String::new());
    }
    if !is_number_type_geographical(ntype, numobj.country_code.unwrap_or(0)) {
        return Ok(country_name_for_number(numobj, lang, script, region));
    }
    try_description_for_valid_number(numobj, lang, script, region)
}

/// python `carrier.name_for_valid_number`.
pub fn carrier_name_for_valid_number(
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> String {
    try_carrier_name_for_valid_number(numobj, lang, script, region).unwrap_or_default()
}

/// [`carrier_name_for_valid_number`], with an error where python raises.
pub fn try_carrier_name_for_valid_number(
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> Result<String, NotE164> {
    prefix_description_for_number(&CARRIER, numobj, lang, script, region)
}

fn is_mobile_for_carrier(ntype: PhoneNumberType) -> bool {
    matches!(
        ntype,
        PhoneNumberType::Mobile | PhoneNumberType::FixedLineOrMobile | PhoneNumberType::Pager
    )
}

/// python `carrier.name_for_number`.
pub fn carrier_name_for_number(
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> String {
    try_carrier_name_for_number(numobj, lang, script, region).unwrap_or_default()
}

/// [`carrier_name_for_number`], with an error where python raises.
pub fn try_carrier_name_for_number(
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> Result<String, NotE164> {
    if is_mobile_for_carrier(number_type(numobj)) {
        try_carrier_name_for_valid_number(numobj, lang, script, region)
    } else {
        Ok(String::new())
    }
}

/// python `carrier.safe_display_name`.
pub fn carrier_safe_display_name(
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> String {
    try_carrier_safe_display_name(numobj, lang, script, region).unwrap_or_default()
}

/// [`carrier_safe_display_name`], with an error where python raises.
pub fn try_carrier_safe_display_name(
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> Result<String, NotE164> {
    if is_mobile_number_portable_region(region_code_for_number(numobj)) {
        return Ok(String::new());
    }
    try_carrier_name_for_number(numobj, lang, script, region)
}

/// Digit values of the leading ASCII digits of `s`, for prefix lookups.
///
/// `format_number` returns `raw_input` unchanged for numbers whose national
/// number is 0, so the "E.164" string can hold any text. python compares
/// string prefixes against digit-only keys, so a prefix that runs past the
/// first non-digit never matches: looking up only the leading digits gives
/// the same result.
struct LookupDigits {
    buf: [u8; 16],
    len: usize,
}

impl std::ops::Deref for LookupDigits {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.buf[..self.len]
    }
}

fn lookup_digits(s: &str) -> LookupDigits {
    let mut digits = LookupDigits {
        buf: [0; 16],
        len: 0,
    };
    // Every prefix lookup uses at most 16 digits.
    for b in s.bytes().take_while(u8::is_ascii_digit).take(16) {
        digits.buf[digits.len] = b - b'0';
        digits.len += 1;
    }
    digits
}

/// `digits` are digit values (0–9), as from [`lookup_digits`].
fn timezone_lookup(bytes: &[u8]) -> Option<Vec<&'static str>> {
    let digits = &bytes[..bytes.len().min(LONGEST_PREFIX)];
    let ids = TIMEZONES.lookup(digits)?;
    Some(
        ids.iter()
            .map(|&id| TIMEZONES.zone_names[id as usize])
            .collect(),
    )
}

/// python `timezone.time_zones_for_geographical_number`.
pub fn time_zones_for_geographical_number(numobj: &PhoneNumber) -> Vec<&'static str> {
    try_time_zones_for_geographical_number(numobj).unwrap_or_else(|_| vec![UNKNOWN_TIMEZONE])
}

/// [`time_zones_for_geographical_number`], with an error where python
/// raises.
pub fn try_time_zones_for_geographical_number(
    numobj: &PhoneNumber,
) -> Result<Vec<&'static str>, NotE164> {
    let digits = e164_lookup_digits(numobj)?;
    Ok(timezone_lookup(&digits).unwrap_or_else(|| vec![UNKNOWN_TIMEZONE]))
}

fn country_level_time_zones(numobj: &PhoneNumber) -> Vec<&'static str> {
    let cc = numobj.country_code.unwrap_or(0).to_string();
    timezone_lookup(&lookup_digits(&cc)).unwrap_or_else(|| vec![UNKNOWN_TIMEZONE])
}

/// python `timezone.time_zones_for_number`.
pub fn time_zones_for_number(numobj: &PhoneNumber) -> Vec<&'static str> {
    try_time_zones_for_number(numobj).unwrap_or_else(|_| vec![UNKNOWN_TIMEZONE])
}

/// [`time_zones_for_number`], with an error where python raises.
pub fn try_time_zones_for_number(numobj: &PhoneNumber) -> Result<Vec<&'static str>, NotE164> {
    let ntype = number_type(numobj);
    if ntype == PhoneNumberType::Unknown {
        return Ok(vec![UNKNOWN_TIMEZONE]);
    }
    if !is_number_type_geographical(ntype, numobj.country_code.unwrap_or(0)) {
        return Ok(country_level_time_zones(numobj));
    }
    try_time_zones_for_geographical_number(numobj)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    #[test]
    fn raw_input_numbers_do_not_panic() {
        // national_number 0 with raw_input: format_number returns raw_input,
        // which can hold anything. Found by fuzz/fuzz_targets/parse.rs.
        let mut n = PhoneNumber::new();
        n.country_code = Some(1);
        n.national_number = Some(0);
        n.raw_input = Some("+1650\0x-".to_string());
        // Only the leading digits are looked up, as python's string prefixes.
        assert_eq!(
            try_time_zones_for_geographical_number(&n),
            Ok(time_zones_for_geographical_number(
                &parse("+16502530000", None, false).unwrap()
            ))
        );
        assert!(try_description_for_valid_number(&n, "en", None, None).is_ok());
        n.raw_input = Some("00\0".to_string());
        assert_eq!(try_time_zones_for_geographical_number(&n), Err(NotE164));
        assert_eq!(
            try_description_for_valid_number(&n, "en", None, None),
            Err(NotE164)
        );
        assert_eq!(
            try_carrier_name_for_valid_number(&n, "en", None, None),
            Err(NotE164)
        );
        assert_eq!(
            time_zones_for_geographical_number(&n),
            vec![UNKNOWN_TIMEZONE]
        );
    }

    #[test]
    fn geocode_basics() {
        let n = parse("+16502530000", None, false).unwrap();
        assert_eq!(
            description_for_number(&n, "en", None, None),
            "Mountain View, CA"
        );
        assert_eq!(
            country_name_for_number(&n, "en", None, None),
            "United States"
        );
        assert_eq!(country_name_for_number(&n, "fr", None, None), "Etats-Unis");
        // user region same as number region → area only
        assert_eq!(
            description_for_valid_number(&n, "en", None, Some("US")),
            "Mountain View, CA"
        );
        // user region different → country-level naming path
        assert_eq!(
            description_for_valid_number(&n, "en", None, Some("GB")),
            "United States"
        );
    }

    #[test]
    fn carrier_and_tz() {
        let n = parse("+447911123456", None, false).unwrap();
        assert!(!is_mobile_number_portable_region(region_code_for_number(
            &n
        )));
        let us = parse("+16502530000", None, false).unwrap();
        assert_eq!(time_zones_for_number(&us), vec!["America/Los_Angeles"]);
        let tollfree = parse("+18003457265", None, false).unwrap();
        // Toll-free: country-level zones (many for NANPA).
        assert!(time_zones_for_number(&tollfree).contains(&"America/New_York"));
    }

    #[test]
    fn chinese_locale_and_carrier() {
        let n = parse("+16502530000", None, false).unwrap();
        assert_eq!(description_for_number(&n, "zh", None, None), "美国");
        let g = parse("+447911123456", None, false).unwrap();
        assert_eq!(carrier_name_for_number(&g, "en", None, None), "JT");
        assert_eq!(carrier_safe_display_name(&g, "en", None, None), "JT");
    }
}
