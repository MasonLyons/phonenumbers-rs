//! Shared input helpers for the fuzz targets.
#![allow(dead_code)]

use arbitrary::{Arbitrary, Unstructured};
use phonenumbers_rs::format::PhoneNumberFormat;
use phonenumbers_rs::matcher::Leniency;

/// Regions with unusual metadata (leading zeros, transform rules, carrier
/// codes, shared calling codes), plus invalid and edge-case codes.
pub const REGIONS: &[&str] = &[
    "US", "GB", "DE", "IT", "AR", "BR", "MX", "JP", "KR", "CN", "IN", "RU", "FR", "AU", "NZ", "BY",
    "UZ", "CA", "SM", "VA", "CO", "CI", "SG", "HU", "AT", "001", "ZZ", "", "us", "gb",
];

pub const LANGS: &[&str] = &["en", "de", "fr", "zh", "ja", "ko", "ru", "ar", "", "xx"];

#[derive(Debug, Clone, Copy)]
pub struct Region(pub Option<&'static str>);

impl<'a> Arbitrary<'a> for Region {
    fn arbitrary(u: &mut Unstructured<'a>) -> arbitrary::Result<Self> {
        let i = u.int_in_range(0..=REGIONS.len())?;
        Ok(Region(REGIONS.get(i).copied()))
    }
}

pub fn region_str(u: &mut Unstructured) -> arbitrary::Result<&'static str> {
    Ok(*u.choose(REGIONS)?)
}

pub fn lang(u: &mut Unstructured) -> arbitrary::Result<&'static str> {
    Ok(*u.choose(LANGS)?)
}

pub const FORMATS: [PhoneNumberFormat; 4] = [
    PhoneNumberFormat::E164,
    PhoneNumberFormat::International,
    PhoneNumberFormat::National,
    PhoneNumberFormat::Rfc3966,
];

pub fn leniency(u: &mut Unstructured) -> arbitrary::Result<Leniency> {
    Ok(*u.choose(&[
        Leniency::Possible,
        Leniency::Valid,
        Leniency::StrictGrouping,
        Leniency::ExactGrouping,
    ])?)
}

/// Text biased towards phone-number-like characters, so the fuzzer reaches
/// deep parsing paths quickly; arbitrary Unicode is mixed in.
pub fn phoneish_text(u: &mut Unstructured, max_chars: usize) -> arbitrary::Result<String> {
    const PIECES: &[&str] = &[
        "0",
        "1",
        "2",
        "3",
        "4",
        "5",
        "6",
        "7",
        "8",
        "9",
        "+",
        "00",
        "011",
        "(",
        ")",
        "-",
        ".",
        " ",
        "/",
        "x",
        "ext.",
        "#",
        "*",
        ";",
        ",",
        "~",
        "tel:",
        ";phone-context=",
        "+1",
        "+44",
        "+39",
        "+54 9",
        "+800",
        "+979",
        "１",
        "٣",
        "۴",
        "०",
        "\u{2010}",
        "\u{3000}",
        "A",
        "Z",
        "ABC",
        "1-800-",
        "\n",
        "%",
        "$",
        "\u{0301}",
        "é",
        "ß",
        "ı",
        "\u{017F}",
        "\u{212A}",
    ];
    let mut s = String::new();
    let mut n = 0;
    while n < max_chars && !u.is_empty() {
        if u.ratio(1, 8)? {
            s.push(char::arbitrary(u)?);
        } else {
            s.push_str(u.choose(PIECES)?);
        }
        n += 1;
    }
    Ok(s)
}

use phonenumbers_rs::region_meta::PhoneNumberType;
use phonenumbers_rs::{format, geodata, short_number, validation, PhoneNumber};

pub const TYPES: &[PhoneNumberType] = &[
    PhoneNumberType::FixedLine,
    PhoneNumberType::Mobile,
    PhoneNumberType::FixedLineOrMobile,
    PhoneNumberType::TollFree,
    PhoneNumberType::PremiumRate,
    PhoneNumberType::SharedCost,
    PhoneNumberType::Voip,
    PhoneNumberType::PersonalNumber,
    PhoneNumberType::Pager,
    PhoneNumberType::Uan,
    PhoneNumberType::Voicemail,
    PhoneNumberType::Unknown,
];

/// Runs every formatting, validation and lookup function on `n`. Only
/// panics (and sanitizer errors) count as failures here.
pub fn exercise(n: &PhoneNumber, u: &mut Unstructured) -> arbitrary::Result<()> {
    let from = region_str(u)?;
    let region = Region::arbitrary(u)?.0;
    let lang = lang(u)?;
    let ty = *u.choose(TYPES)?;

    for f in FORMATS {
        std::hint::black_box(format::format_number(n, f));
    }
    std::hint::black_box((
        format::format_in_original_format(n, from),
        format::format_out_of_country_calling_number(n, from),
        format::format_out_of_country_keeping_alpha_chars(n, from),
        format::format_number_for_mobile_dialing(n, from, true),
        format::format_number_for_mobile_dialing(n, from, false),
        format::format_national_number_with_carrier_code(n, "15"),
        format::format_national_number_with_preferred_carrier_code(n, ""),
    ));
    std::hint::black_box((
        validation::is_valid_number(n),
        validation::is_valid_number_for_region(n, region),
        validation::number_type(n),
        validation::region_code_for_number(n),
        validation::is_possible_number(n),
        validation::is_possible_number_with_reason(n),
        validation::is_possible_number_for_type(n, ty),
        validation::can_be_internationally_dialled(n),
        validation::national_significant_number(n),
        validation::is_number_match_objs(n, n),
    ));
    let mut t = n.clone();
    validation::truncate_too_long_number(&mut t);
    std::hint::black_box((
        geodata::description_for_number(n, lang, None, region),
        geodata::description_for_valid_number(n, lang, None, region),
        geodata::country_name_for_number(n, lang, None, region),
        geodata::carrier_name_for_number(n, lang, None, region),
        geodata::carrier_safe_display_name(n, lang, None, region),
        geodata::time_zones_for_number(n),
        geodata::time_zones_for_geographical_number(n),
    ));
    std::hint::black_box((
        validation::is_number_geographical(n),
        validation::length_of_geographical_area_code(n),
        validation::length_of_national_destination_code(n),
    ));
    std::hint::black_box((
        short_number::is_possible_short_number(n),
        short_number::is_possible_short_number_for_region(n, from),
        short_number::is_valid_short_number(n),
        short_number::is_valid_short_number_for_region(n, from),
        short_number::expected_cost(n),
        short_number::expected_cost_for_region(n, from),
        short_number::is_carrier_specific(n),
        short_number::is_carrier_specific_for_region(n, from),
        short_number::is_sms_service_for_region(n, from),
    ));
    Ok(())
}
