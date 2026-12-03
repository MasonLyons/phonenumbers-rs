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

/// python `prefix._prefix_description_for_number`.
fn prefix_description_for_number(
    table: &LangGeoIndex,
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> String {
    let e164 = format_number(numobj, PhoneNumberFormat::E164);
    let digits: Vec<u8> = e164
        .strip_prefix('+')
        .unwrap_or(&e164)
        .bytes()
        .map(|b| b - b'0')
        .collect();
    for prefix_len in (1..=LONGEST_PREFIX).rev() {
        if let Some(range) = table.prefix_range(&digits, prefix_len) {
            if let Some(name) = find_lang(table, range, lang, script, region) {
                return name.to_string();
            }
            // Language not available for this prefix; try a shorter prefix.
        }
    }
    String::new()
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

/// python `geocoder.description_for_valid_number`.
pub fn description_for_valid_number(
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> String {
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
            let area = prefix_description_for_number(&GEOCODING, &copied, lang, script, region);
            if !area.is_empty() {
                return area;
            }
        } else {
            let area = prefix_description_for_number(&GEOCODING, numobj, lang, script, region);
            if !area.is_empty() {
                return area;
            }
        }
        // Fall back to the description of the number's region.
        country_name_for_number(numobj, lang, script, region)
    } else {
        region_display_name(number_region, lang)
    }
}

/// python `geocoder.description_for_number`.
pub fn description_for_number(
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> String {
    let ntype = number_type(numobj);
    if ntype == PhoneNumberType::Unknown {
        return String::new();
    }
    if !is_number_type_geographical(ntype, numobj.country_code.unwrap_or(0)) {
        return country_name_for_number(numobj, lang, script, region);
    }
    description_for_valid_number(numobj, lang, script, region)
}

/// python `carrier.name_for_valid_number`.
pub fn carrier_name_for_valid_number(
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> String {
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
    if is_mobile_for_carrier(number_type(numobj)) {
        carrier_name_for_valid_number(numobj, lang, script, region)
    } else {
        String::new()
    }
}

/// python `carrier.safe_display_name`.
pub fn carrier_safe_display_name(
    numobj: &PhoneNumber,
    lang: &str,
    script: Option<&str>,
    region: Option<&str>,
) -> String {
    if is_mobile_number_portable_region(region_code_for_number(numobj)) {
        return String::new();
    }
    carrier_name_for_number(numobj, lang, script, region)
}

fn timezone_lookup(digits: &str) -> Option<Vec<&'static str>> {
    let bytes: Vec<u8> = digits.bytes().map(|b| b - b'0').collect();
    for len in (1..=LONGEST_PREFIX.min(bytes.len())).rev() {
        if let Some(ids) = TIMEZONES.lookup(&bytes[..len]) {
            return Some(
                ids.iter()
                    .map(|&id| TIMEZONES.zone_names[id as usize])
                    .collect(),
            );
        }
    }
    None
}

/// python `timezone.time_zones_for_geographical_number`.
pub fn time_zones_for_geographical_number(numobj: &PhoneNumber) -> Vec<&'static str> {
    let e164 = format_number(numobj, PhoneNumberFormat::E164);
    match e164.strip_prefix('+') {
        Some(digits) => timezone_lookup(digits).unwrap_or_else(|| vec![UNKNOWN_TIMEZONE]),
        None => vec![UNKNOWN_TIMEZONE],
    }
}

fn country_level_time_zones(numobj: &PhoneNumber) -> Vec<&'static str> {
    let cc = numobj.country_code.unwrap_or(0).to_string();
    timezone_lookup(&cc).unwrap_or_else(|| vec![UNKNOWN_TIMEZONE])
}

/// python `timezone.time_zones_for_number`.
pub fn time_zones_for_number(numobj: &PhoneNumber) -> Vec<&'static str> {
    let ntype = number_type(numobj);
    if ntype == PhoneNumberType::Unknown {
        return vec![UNKNOWN_TIMEZONE];
    }
    if !is_number_type_geographical(ntype, numobj.country_code.unwrap_or(0)) {
        return country_level_time_zones(numobj);
    }
    time_zones_for_geographical_number(numobj)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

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
