//! Validation, typing and region helpers — port of the corresponding
//! `phonenumberutil` functions.

use pn_metadata::structs::{NumberDesc, RegionMetadata};

use crate::matching::{match_national_number, match_number_against_pattern};
use crate::normalize::normalize_digits_only;
use crate::number::PhoneNumber;
use crate::parse::is_viable_phone_number;
use crate::region_meta::{
    is_valid_region_code, metadata_for_region, metadata_for_region_or_calling_code,
    number_desc_by_type, region_code_for_country_code, region_codes_for_country_code,
    test_number_length_opt, PhoneNumberType, ValidationResult,
};
use crate::engine;

pub fn has_valid_country_calling_code(country_calling_code: Option<u32>) -> bool {
    match country_calling_code {
        Some(cc) => !region_codes_for_country_code(cc).is_empty(),
        None => false,
    }
}

/// python `national_significant_number`.
pub fn national_significant_number(numobj: &PhoneNumber) -> String {
    let mut national_number = String::new();
    if numobj.italian_leading_zero == Some(true) {
        let mut num_zeros = numobj.number_of_leading_zeros.unwrap_or(1);
        if num_zeros > 0 {
            // Defensive cap, as in python.
            num_zeros = num_zeros.min(10);
            national_number.push_str(&"0".repeat(num_zeros as usize));
        }
    }
    national_number.push_str(&numobj.national_number.unwrap_or(0).to_string());
    national_number
}

/// python `_is_number_matching_desc`.
pub fn is_number_matching_desc(national_number: &str, number_desc: Option<&NumberDesc>) -> bool {
    let Some(desc) = number_desc else {
        return false;
    };
    let actual_length = national_number.chars().count();
    let possible_lengths = desc.possible_length;
    if !possible_lengths.is_empty()
        && !possible_lengths.contains(&(actual_length as u8))
    {
        return false;
    }
    match_national_number(national_number, Some(desc), false)
}

/// python `_number_type_helper`.
pub fn number_type_helper(national_number: &str, metadata: &RegionMetadata) -> PhoneNumberType {
    if !is_number_matching_desc(national_number, Some(metadata.general_desc)) {
        return PhoneNumberType::Unknown;
    }
    if is_number_matching_desc(national_number, metadata.premium_rate) {
        return PhoneNumberType::PremiumRate;
    }
    if is_number_matching_desc(national_number, metadata.toll_free) {
        return PhoneNumberType::TollFree;
    }
    if is_number_matching_desc(national_number, metadata.shared_cost) {
        return PhoneNumberType::SharedCost;
    }
    if is_number_matching_desc(national_number, metadata.voip) {
        return PhoneNumberType::Voip;
    }
    if is_number_matching_desc(national_number, metadata.personal_number) {
        return PhoneNumberType::PersonalNumber;
    }
    if is_number_matching_desc(national_number, metadata.pager) {
        return PhoneNumberType::Pager;
    }
    if is_number_matching_desc(national_number, metadata.uan) {
        return PhoneNumberType::Uan;
    }
    if is_number_matching_desc(national_number, metadata.voicemail) {
        return PhoneNumberType::Voicemail;
    }

    if is_number_matching_desc(national_number, metadata.fixed_line) {
        if metadata.same_mobile_and_fixed_line_pattern() {
            return PhoneNumberType::FixedLineOrMobile;
        } else if is_number_matching_desc(national_number, metadata.mobile) {
            return PhoneNumberType::FixedLineOrMobile;
        }
        return PhoneNumberType::FixedLine;
    }
    if !metadata.same_mobile_and_fixed_line_pattern()
        && is_number_matching_desc(national_number, metadata.mobile)
    {
        return PhoneNumberType::Mobile;
    }
    PhoneNumberType::Unknown
}

/// python `number_type`.
pub fn number_type(numobj: &PhoneNumber) -> PhoneNumberType {
    let region_code = region_code_for_number(numobj);
    let metadata = metadata_for_region_or_calling_code_opt(numobj.country_code, region_code);
    let Some(metadata) = metadata else {
        return PhoneNumberType::Unknown;
    };
    let national_number = national_significant_number(numobj);
    number_type_helper(&national_number, metadata)
}

fn metadata_for_region_or_calling_code_opt(
    country_code: Option<u32>,
    region_code: Option<&str>,
) -> Option<&'static RegionMetadata> {
    match (country_code, region_code) {
        (Some(cc), Some(region)) => {
            metadata_for_region_or_calling_code(cc, region)
        }
        _ => None,
    }
}

/// python `is_valid_number`.
pub fn is_valid_number(numobj: &PhoneNumber) -> bool {
    let region_code = region_code_for_number(numobj);
    is_valid_number_for_region(numobj, region_code)
}

/// python `is_valid_number_for_region`.
pub fn is_valid_number_for_region(
    numobj: &PhoneNumber,
    region_code: Option<&str>,
) -> bool {
    let country_code = match numobj.country_code {
        Some(cc) => cc,
        None => return false,
    };
    let Some(region_code) = region_code else {
        return false;
    };
    let metadata = metadata_for_region_or_calling_code(country_code, &region_code.to_uppercase());
    let Some(metadata) = metadata else {
        return false;
    };
    if region_code != crate::region_meta::REGION_CODE_FOR_NON_GEO_ENTITY
        && country_code != country_code_for_valid_region(region_code)
    {
        return false;
    }
    let nsn = national_significant_number(numobj);
    number_type_helper(&nsn, metadata) != PhoneNumberType::Unknown
}

/// python `region_code_for_number`.
pub fn region_code_for_number(numobj: &PhoneNumber) -> Option<&'static str> {
    let country_code = numobj.country_code?;
    let regions = region_codes_for_country_code(country_code);
    if regions.is_empty() {
        return None;
    }
    if regions.len() == 1 {
        return Some(regions[0].region);
    }
    region_code_for_number_from_list(numobj, regions)
}

/// python `_region_code_for_number_from_list`.
fn region_code_for_number_from_list(
    numobj: &PhoneNumber,
    regions: &[pn_metadata::structs::CountryCodeEntry],
) -> Option<&'static str> {
    let national_number = national_significant_number(numobj);
    for entry in regions {
        let region_code = entry.region;
        let metadata = metadata_for_region(&region_code.to_uppercase());
        let Some(metadata) = metadata else {
            continue;
        };
        if let Some(leading_digits) = metadata.leading_digits {
            if engine::match_here(leading_digits, &national_number, false).is_some() {
                return Some(region_code);
            }
        } else if number_type_helper(&national_number, metadata) != PhoneNumberType::Unknown {
            return Some(region_code);
        }
    }
    None
}

/// python `country_code_for_region`.
pub fn country_code_for_region(region_code: &str) -> u32 {
    if !is_valid_region_code(region_code) {
        return 0;
    }
    country_code_for_valid_region(region_code)
}

/// python `country_code_for_valid_region`.
pub fn country_code_for_valid_region(region_code: &str) -> u32 {
    match metadata_for_region(&region_code.to_uppercase()) {
        Some(metadata) => metadata.country_code,
        None => 0,
    }
}

/// python `ndd_prefix_for_region`.
pub fn ndd_prefix_for_region(region_code: &str, strip_non_digits: bool) -> Option<String> {
    let metadata = metadata_for_region(&region_code.to_uppercase())?;
    let national_prefix = metadata.national_prefix?;
    if national_prefix.is_empty() {
        return None;
    }
    if strip_non_digits {
        // python strips "~" (dial-tone wait) from the prefix.
        return Some(national_prefix.replace('~', ""));
    }
    Some(national_prefix.to_string())
}

const NANPA_REGIONS: [&str; 25] = [
    "AG", "AI", "AS", "BB", "BM", "BS", "CA", "DM", "DO", "GD", "GU", "JM", "KN", "KY", "LC",
    "MP", "MS", "PR", "SX", "TC", "TT", "US", "VC", "VG", "VI",
];

/// python `is_nanpa_country`.
pub fn is_nanpa_country(region_code: &str) -> bool {
    NANPA_REGIONS.contains(&region_code)
}

/// python `is_possible_number_with_reason`.
pub fn is_possible_number_with_reason(numobj: &PhoneNumber) -> ValidationResult {
    is_possible_number_for_type_with_reason(numobj, PhoneNumberType::Unknown)
}

/// python `is_possible_number`.
pub fn is_possible_number(numobj: &PhoneNumber) -> bool {
    let result = is_possible_number_with_reason(numobj);
    result == ValidationResult::IsPossible || result == ValidationResult::IsPossibleLocalOnly
}

/// python `is_possible_number_for_type`.
pub fn is_possible_number_for_type(numobj: &PhoneNumber, num_type: PhoneNumberType) -> bool {
    let result = is_possible_number_for_type_with_reason(numobj, num_type);
    result == ValidationResult::IsPossible || result == ValidationResult::IsPossibleLocalOnly
}

/// python `is_possible_number_for_type_with_reason`.
pub fn is_possible_number_for_type_with_reason(
    numobj: &PhoneNumber,
    num_type: PhoneNumberType,
) -> ValidationResult {
    let national_number = national_significant_number(numobj);
    let country_code = numobj.country_code;
    if !has_valid_country_calling_code(country_code) {
        return ValidationResult::InvalidCountryCode;
    }
    let cc = country_code.unwrap();
    let region_code = region_code_for_country_code(cc);
    let metadata = metadata_for_region_or_calling_code(cc, region_code);
    test_number_length_opt(&national_number, metadata, num_type)
}

/// python `is_possible_number_string`.
pub fn is_possible_number_string(number: &str, region_dialing_from: Option<&str>) -> bool {
    match crate::parse::parse(number, region_dialing_from, false) {
        Ok(numobj) => is_possible_number(&numobj),
        Err(_) => false,
    }
}

/// python `truncate_too_long_number`.
pub fn truncate_too_long_number(numobj: &mut PhoneNumber) -> bool {
    if is_valid_number(numobj) {
        return true;
    }
    let mut numobj_copy = numobj.clone();
    let mut national_number = numobj.national_number.unwrap_or(0);

    while !is_valid_number(&numobj_copy) {
        national_number /= 10;
        numobj_copy.national_number = Some(national_number);
        let validation_result = is_possible_number_with_reason(&numobj_copy);
        if validation_result == ValidationResult::TooShort || national_number == 0 {
            return false;
        }
    }
    numobj.national_number = Some(national_number);
    true
}

/// python `can_be_internationally_dialled`.
pub fn can_be_internationally_dialled(numobj: &PhoneNumber) -> bool {
    let region = region_code_for_number(numobj);
    let metadata = match region {
        Some(region) => metadata_for_region(region),
        None => None,
    };
    let Some(metadata) = metadata else {
        // Numbers belonging to non-geographical entities are always
        // internationally diallable.
        return true;
    };
    let nsn = national_significant_number(numobj);
    !is_number_matching_desc(&nsn, metadata.no_international_dialling)
}

/// python `is_mobile_number_portable_region`.
pub fn is_mobile_number_portable_region(region_code: Option<&str>) -> bool {
    match region_code {
        Some(region) => metadata_for_region(&region.to_uppercase())
            .map(|m| m.mobile_number_portable_region)
            .unwrap_or(false),
        None => false,
    }
}

/// python `is_alpha_number`.
pub fn is_alpha_number(number: &str) -> bool {
    if number.chars().count() > crate::parse::MAX_INPUT_STRING_LENGTH {
        return false;
    }
    if !is_viable_phone_number(number) {
        return false;
    }
    let (_extension, stripped_number) = crate::parse::maybe_strip_extension(number);
    has_at_least_three_alpha_chars(&stripped_number)
}

/// python `_has_at_least_three_alpha_chars`.
pub fn has_at_least_three_alpha_chars(number: &str) -> bool {
    let mut alpha_count = 0;
    for c in number.chars() {
        if c.is_ascii_alphabetic() {
            alpha_count += 1;
            if alpha_count >= 3 {
                return true;
            }
        }
    }
    false
}

/// python `_test_number_length` with the default UNKNOWN type.
pub fn test_number_length_for(
    national_number: &str,
    metadata: &RegionMetadata,
) -> ValidationResult {
    crate::region_meta::test_number_length(national_number, metadata, PhoneNumberType::Unknown)
}

/// python `_desc_has_data`.
pub fn desc_has_data(desc: Option<&NumberDesc>) -> bool {
    match desc {
        Some(d) => {
            d.national_number_pattern.is_some() || !d.possible_length.is_empty()
        }
        None => false,
    }
}

/// python `_supported_types_for_metadata`.
pub fn supported_types_for_metadata(metadata: &RegionMetadata) -> Vec<PhoneNumberType> {
    let mut supported_types: Vec<PhoneNumberType> = Vec::new();
    for candidate in [
        PhoneNumberType::PremiumRate,
        PhoneNumberType::TollFree,
        PhoneNumberType::SharedCost,
        PhoneNumberType::Voip,
        PhoneNumberType::PersonalNumber,
        PhoneNumberType::Pager,
        PhoneNumberType::Uan,
        PhoneNumberType::Unknown,
    ] {
        if desc_has_data(number_desc_by_type(metadata, candidate)) {
            supported_types.push(candidate);
        }
    }
    if desc_has_data(metadata.fixed_line) {
        supported_types.push(PhoneNumberType::FixedLine);
        if metadata.same_mobile_and_fixed_line_pattern() {
            supported_types.push(PhoneNumberType::FixedLineOrMobile);
        } else {
            supported_types.push(PhoneNumberType::Mobile);
        }
    }
    supported_types
}

/// Trivial python `_match`-style helper used by matching code paths that
/// still reference it (kept for symmetry).
pub fn match_number(pattern: &str, number: &str, allow_prefix: bool) -> bool {
    match_number_against_pattern(number, pattern, allow_prefix)
}

/// `normalize_digits_only` re-export for out-of-country formatting.
pub fn digits_only(number: &str) -> String {
    normalize_digits_only(number, false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    #[test]
    fn types_and_validity() {
        let n = parse("+442034811396", None, false).unwrap();
        assert_eq!(number_type(&n), PhoneNumberType::FixedLine);
        assert!(is_valid_number(&n));
        assert_eq!(region_code_for_number(&n), Some("GB"));

        let n = parse("+16502530000", None, false).unwrap();
        // US mobile and fixed-line patterns are identical, like python.
        assert_eq!(number_type(&n), PhoneNumberType::FixedLineOrMobile);
        assert_eq!(region_code_for_number(&n), Some("US"));

        let n = parse("+14255259999", None, false).unwrap();
        assert!(can_be_internationally_dialled(&n));
    }

    #[test]
    fn possible_reasons() {
        let mut n = PhoneNumber::new();
        n.country_code = Some(1);
        n.national_number = Some(123);
        assert_eq!(
            is_possible_number_with_reason(&n),
            ValidationResult::TooShort
        );
        n.national_number = Some(5083728);
        assert_eq!(
            is_possible_number_with_reason(&n),
            ValidationResult::IsPossibleLocalOnly
        );
        n.national_number = Some(6502530000);
        assert_eq!(
            is_possible_number_with_reason(&n),
            ValidationResult::IsPossible
        );
    }

    #[test]
    fn truncation() {
        let mut n = parse("+165025300001234", None, false).unwrap();
        assert!(!is_valid_number(&n));
        assert!(truncate_too_long_number(&mut n));
        assert_eq!(n.national_number, Some(6502530000));
    }
}

// --- is_number_match (python MatchType) ------------------------------------

/// python `MatchType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MatchType {
    NotANumber = 0,
    NoMatch = 1,
    ShortNsnMatch = 2,
    NsnMatch = 3,
    ExactMatch = 4,
}

impl MatchType {
    pub fn to_string(self) -> &'static str {
        match self {
            MatchType::NotANumber => "NOT_A_NUMBER",
            MatchType::NoMatch => "NO_MATCH",
            MatchType::ShortNsnMatch => "SHORT_NSN_MATCH",
            MatchType::NsnMatch => "NSN_MATCH",
            MatchType::ExactMatch => "EXACT_MATCH",
        }
    }
}

/// Core identity fields of a number (python `_copy_core_fields_only`), using
/// proto presence semantics for extension / italian leading zero.
#[derive(PartialEq, Eq)]
struct Core<'a> {
    cc: u32,
    nn: u64,
    ext: Option<&'a str>,
    ilz: bool,
    nlz: Option<u32>,
}

fn copy_core_fields_only<'a>(inobj: &'a PhoneNumber) -> Core<'a> {
    let ilz = inobj.has_italian_leading_zero() && inobj.italian_leading_zero == Some(true);
    Core {
        cc: inobj.country_code.unwrap_or(0),
        nn: inobj.national_number.unwrap_or(0),
        ext: inobj
            .extension
            .as_deref()
            .filter(|e| !e.is_empty()),
        ilz,
        nlz: if ilz {
            Some(inobj.number_of_leading_zeros.unwrap_or(1))
        } else {
            None
        },
    }
}

fn is_national_number_suffix_of_other(a: &Core, b: &Core) -> bool {
    let nn1 = a.nn.to_string();
    let nn2 = b.nn.to_string();
    nn1.ends_with(&nn2) || nn2.ends_with(&nn1)
}

/// python `_is_number_match_OO`.
pub fn is_number_match_objs(numobj1_in: &PhoneNumber, numobj2_in: &PhoneNumber) -> MatchType {
    let mut numobj1 = copy_core_fields_only(numobj1_in);
    let numobj2 = copy_core_fields_only(numobj2_in);

    // Early exit if both had extensions and these are different.
    if let (Some(e1), Some(e2)) = (numobj1.ext, numobj2.ext) {
        if e1 != e2 {
            return MatchType::NoMatch;
        }
    }

    let country_code1 = numobj1.cc;
    let country_code2 = numobj2.cc;
    if country_code1 != 0 && country_code2 != 0 {
        if numobj1 == numobj2 {
            return MatchType::ExactMatch;
        } else if country_code1 == country_code2
            && is_national_number_suffix_of_other(&numobj1, &numobj2)
        {
            return MatchType::ShortNsnMatch;
        }
        return MatchType::NoMatch;
    }

    numobj1.cc = country_code2;
    if numobj1 == numobj2 {
        return MatchType::NsnMatch;
    }
    if is_national_number_suffix_of_other(&numobj1, &numobj2) {
        return MatchType::ShortNsnMatch;
    }
    MatchType::NoMatch
}

fn parse_with_region(number: &str, region: Option<&str>) -> Result<PhoneNumber, crate::NumberParseException> {
    crate::parse::parse(number, region, true)
}

/// python `_is_number_match_OS`.
pub fn is_number_match_obj_str(numobj1: &PhoneNumber, number2: &str) -> MatchType {
    let err = match parse_with_region(number2, Some(crate::region_meta::UNKNOWN_REGION)) {
        Ok(numobj2) => return is_number_match_objs(numobj1, &numobj2),
        Err(e) => e,
    };
    if err.error_type == crate::ErrorType::InvalidCountryCode {
        let region1 =
            crate::region_meta::region_code_for_country_code(numobj1.country_code.unwrap_or(0));
        let inner = if region1 != crate::region_meta::UNKNOWN_REGION {
            match parse_with_region(number2, Some(region1)) {
                Ok(numobj2) => {
                    let m = is_number_match_objs(numobj1, &numobj2);
                    if m == MatchType::ExactMatch {
                        MatchType::NsnMatch
                    } else {
                        m
                    }
                }
                Err(_) => return MatchType::NotANumber,
            }
        } else {
            match crate::parse::parse(number2, None, false) {
                Ok(numobj2) => is_number_match_objs(numobj1, &numobj2),
                Err(_) => return MatchType::NotANumber,
            }
        };
        return inner;
    }
    MatchType::NotANumber
}

/// python `_is_number_match_SS`.
pub fn is_number_match_strs(number1: &str, number2: &str) -> MatchType {
    let zz = crate::region_meta::UNKNOWN_REGION;
    let err = match parse_with_region(number1, Some(zz)) {
        Ok(numobj1) => return is_number_match_obj_str(&numobj1, number2),
        Err(e) => e,
    };
    if err.error_type == crate::ErrorType::InvalidCountryCode {
        let err2 = match parse_with_region(number2, Some(zz)) {
            Ok(numobj2) => return is_number_match_obj_str(&numobj2, number1),
            Err(e) => e,
        };
        if err2.error_type == crate::ErrorType::InvalidCountryCode {
            let a = parse_with_region(number1, None);
            let b = parse_with_region(number2, None);
            return match (a, b) {
                (Ok(numobj1), Ok(numobj2)) => is_number_match_objs(&numobj1, &numobj2),
                _ => MatchType::NotANumber,
            };
        }
    }
    MatchType::NotANumber
}

/// python public `is_number_match` for the two most useful combinations.
pub fn is_number_match(a: &PhoneNumber, b: &str) -> MatchType {
    is_number_match_obj_str(a, b)
}

// --- example numbers (python example_number family) -------------------------

fn parse_example(digits: &str, region: Option<&str>) -> Option<PhoneNumber> {
    crate::parse::parse(digits, region, false).ok()
}

/// python `example_number_for_type`.
pub fn example_number_for_type(
    region_code: Option<&str>,
    num_type: PhoneNumberType,
) -> Option<PhoneNumber> {
    let Some(region_code) = region_code else {
        return example_number_anywhere_for_type(num_type);
    };
    let region = region_code.to_uppercase();
    let metadata = crate::region_meta::metadata_for_region(&region)?;
    let desc = number_desc_by_type(metadata, num_type)?;
    let example = desc.example_number?;
    parse_example(example, Some(&region))
}

/// python `_example_number_anywhere_for_type`.
pub fn example_number_anywhere_for_type(num_type: PhoneNumberType) -> Option<PhoneNumber> {
    for region_code in pn_metadata::supported_regions() {
        if let Some(n) = example_number_for_type(Some(region_code), num_type) {
            return Some(n);
        }
    }
    for cc in non_geo_calling_codes() {
        let Some(metadata) = crate::region_meta::metadata_for_nongeo_region(cc) else {
            continue;
        };
        if let Some(desc) = number_desc_by_type(metadata, num_type) {
            if let Some(example) = desc.example_number {
                if let Some(n) = parse_example(&format!("+{cc}{example}"), Some("ZZ")) {
                    return Some(n);
                }
            }
        }
    }
    None
}

/// python `example_number`.
pub fn example_number(region_code: &str) -> Option<PhoneNumber> {
    example_number_for_type(Some(region_code), PhoneNumberType::FixedLine)
}

/// python `example_mobile_number_for_type`.
pub fn example_mobile_number_for_type(region_code: &str) -> Option<PhoneNumber> {
    example_number_for_type(Some(region_code), PhoneNumberType::Mobile)
}

/// python `example_number_for_non_geo_entity`.
pub fn example_number_for_non_geo_entity(country_calling_code: u32) -> Option<PhoneNumber> {
    let metadata = crate::region_meta::metadata_for_nongeo_region(country_calling_code)?;
    for desc in [
        metadata.mobile,
        metadata.toll_free,
        metadata.shared_cost,
        metadata.voip,
        metadata.voicemail,
        metadata.uan,
        metadata.premium_rate,
    ] {
        let Some(d) = desc else { continue };
        let Some(example) = d.example_number else {
            continue;
        };
        if let Some(n) = parse_example(&format!("+{country_calling_code}{example}"), Some("ZZ")) {
            return Some(n);
        }
    }
    None
}

/// All non-geographical country calling codes (region ids of "001").
fn non_geo_calling_codes() -> Vec<u32> {
    let mut out: Vec<u32> = Vec::new();
    for candidate in [
        800u32, 808, 870, 871, 872, 873, 874, 878, 881, 882, 883, 888, 889, 979, 600,
    ] {
        if crate::region_meta::metadata_for_nongeo_region(candidate).is_some() {
            out.push(candidate);
        }
    }
    out
}
