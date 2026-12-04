//! Short numbers: emergency numbers, short codes and their cost categories.
//! Mirrors python `phonenumbers.shortnumberinfo`.
//!
//! These use the short-number metadata (`ShortNumberMetadata.xml`), which is
//! separate from the main metadata used by parsing and validation.

use phonenumbers_rs_metadata::structs::{NumberDesc, RegionMetadata};

use crate::matching::match_national_number;
use crate::normalize::normalize_digits_only;
use crate::number::PhoneNumber;
use crate::region_meta::region_codes_for_country_code;
use crate::validation::national_significant_number;

/// Regions where an emergency number followed by more digits doesn't
/// connect to emergency services.
const REGIONS_WHERE_EMERGENCY_NUMBERS_MUST_BE_EXACT: [&str; 3] = ["BR", "CL", "NI"];

/// python `ShortNumberCost`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShortNumberCost {
    TollFree = 0,
    StandardRate = 1,
    PremiumRate = 2,
    UnknownCost = 3,
}

/// python `SUPPORTED_SHORT_REGIONS`, in upstream order (sorted).
pub fn supported_short_regions() -> impl ExactSizeIterator<Item = &'static str> {
    phonenumbers_rs_metadata::short_regions()
        .iter()
        .map(|r| r.id)
}

/// python `PhoneMetadata.short_metadata_for_region` (case-sensitive).
fn short_metadata(region_code: Option<&str>) -> Option<&'static RegionMetadata> {
    phonenumbers_rs_metadata::short_region_for(region_code?)
}

fn region_codes(numobj: &PhoneNumber) -> Vec<&'static str> {
    match numobj.country_code {
        Some(cc) => region_codes_for_country_code(cc)
            .iter()
            .map(|e| e.region)
            .collect(),
        None => Vec::new(),
    }
}

/// python `_region_dialing_from_matches_number`.
fn region_dialing_from_matches_number(numobj: &PhoneNumber, region_dialing_from: &str) -> bool {
    match numobj.country_code {
        Some(cc) => region_codes_for_country_code(cc)
            .iter()
            .any(|e| e.region == region_dialing_from),
        None => false,
    }
}

fn len_in(len: usize, lengths: &[u8]) -> bool {
    u8::try_from(len).is_ok_and(|l| lengths.contains(&l))
}

/// python `_matches_possible_number_and_national_number`.
fn matches_possible_number_and_national_number(number: &str, desc: Option<&NumberDesc>) -> bool {
    let Some(desc) = desc else { return false };
    if !desc.possible_length.is_empty() && !len_in(number.len(), desc.possible_length) {
        return false;
    }
    match_national_number(number, Some(desc), false)
}

/// python `is_possible_short_number_for_region`.
pub fn is_possible_short_number_for_region(
    numobj: &PhoneNumber,
    region_dialing_from: &str,
) -> bool {
    if !region_dialing_from_matches_number(numobj, region_dialing_from) {
        return false;
    }
    let Some(metadata) = short_metadata(Some(region_dialing_from)) else {
        return false;
    };
    let len = national_significant_number(numobj).len();
    len_in(len, metadata.general_desc.possible_length)
}

/// python `is_possible_short_number`: possible in any region that shares the
/// number's country calling code.
pub fn is_possible_short_number(numobj: &PhoneNumber) -> bool {
    let len = national_significant_number(numobj).len();
    region_codes(numobj).into_iter().any(|region| {
        short_metadata(Some(region)).is_some_and(|m| len_in(len, m.general_desc.possible_length))
    })
}

/// python `is_valid_short_number_for_region`.
pub fn is_valid_short_number_for_region(numobj: &PhoneNumber, region_dialing_from: &str) -> bool {
    if !region_dialing_from_matches_number(numobj, region_dialing_from) {
        return false;
    }
    let Some(metadata) = short_metadata(Some(region_dialing_from)) else {
        return false;
    };
    let short_number = national_significant_number(numobj);
    if !matches_possible_number_and_national_number(&short_number, Some(metadata.general_desc)) {
        return false;
    }
    match metadata.short_code {
        Some(desc) if desc.national_number_pattern.is_some() => {
            matches_possible_number_and_national_number(&short_number, Some(desc))
        }
        _ => false,
    }
}

/// python `_region_code_for_short_number_from_region_list`.
fn region_code_for_short_number_from_region_list(
    numobj: &PhoneNumber,
    region_codes: &[&'static str],
) -> Option<&'static str> {
    match region_codes {
        [] => None,
        [only] => Some(only),
        _ => {
            let national_number = national_significant_number(numobj);
            region_codes.iter().copied().find(|&region| {
                short_metadata(Some(region)).is_some_and(|m| {
                    matches_possible_number_and_national_number(&national_number, m.short_code)
                })
            })
        }
    }
}

/// python `is_valid_short_number`: valid in any region that shares the
/// number's country calling code.
pub fn is_valid_short_number(numobj: &PhoneNumber) -> bool {
    let regions = region_codes(numobj);
    let region_code = region_code_for_short_number_from_region_list(numobj, &regions);
    if regions.len() > 1 && region_code.is_some() {
        return true;
    }
    match region_code {
        Some(region) => is_valid_short_number_for_region(numobj, region),
        None => false,
    }
}

/// python `expected_cost_for_region`. Says nothing about validity; emergency
/// numbers are always toll-free.
pub fn expected_cost_for_region(
    numobj: &PhoneNumber,
    region_dialing_from: &str,
) -> ShortNumberCost {
    if !region_dialing_from_matches_number(numobj, region_dialing_from) {
        return ShortNumberCost::UnknownCost;
    }
    let Some(metadata) = short_metadata(Some(region_dialing_from)) else {
        return ShortNumberCost::UnknownCost;
    };
    let short_number = national_significant_number(numobj);
    if !len_in(short_number.len(), metadata.general_desc.possible_length) {
        return ShortNumberCost::UnknownCost;
    }
    if matches_possible_number_and_national_number(&short_number, metadata.premium_rate) {
        return ShortNumberCost::PremiumRate;
    }
    if matches_possible_number_and_national_number(&short_number, metadata.standard_rate) {
        return ShortNumberCost::StandardRate;
    }
    if matches_possible_number_and_national_number(&short_number, metadata.toll_free) {
        return ShortNumberCost::TollFree;
    }
    if is_emergency_number(&short_number, region_dialing_from) {
        return ShortNumberCost::TollFree;
    }
    ShortNumberCost::UnknownCost
}

/// python `expected_cost`: when several regions share the country calling
/// code, the highest cost in the order PREMIUM_RATE, UNKNOWN_COST,
/// STANDARD_RATE, TOLL_FREE.
pub fn expected_cost(numobj: &PhoneNumber) -> ShortNumberCost {
    let regions = region_codes(numobj);
    match regions.as_slice() {
        [] => ShortNumberCost::UnknownCost,
        [only] => expected_cost_for_region(numobj, only),
        _ => {
            let mut cost = ShortNumberCost::TollFree;
            for region in regions {
                match expected_cost_for_region(numobj, region) {
                    ShortNumberCost::PremiumRate => return ShortNumberCost::PremiumRate,
                    ShortNumberCost::UnknownCost => return ShortNumberCost::UnknownCost,
                    ShortNumberCost::StandardRate => cost = ShortNumberCost::StandardRate,
                    ShortNumberCost::TollFree => {}
                }
            }
            cost
        }
    }
}

/// python `connects_to_emergency_number`: whether `number`, exactly as
/// dialled (it may contain formatting, and extra digits where the region
/// allows them), might connect to an emergency service in `region_code`.
pub fn connects_to_emergency_number(number: &str, region_code: &str) -> bool {
    matches_emergency_number_helper(number, region_code, true)
}

/// python `is_emergency_number`: whether `number` exactly matches an
/// emergency number in `region_code` (formatting allowed, extra digits not).
pub fn is_emergency_number(number: &str, region_code: &str) -> bool {
    matches_emergency_number_helper(number, region_code, false)
}

fn matches_emergency_number_helper(
    number: &str,
    region_code: &str,
    allow_prefix_match: bool,
) -> bool {
    let possible_number = crate::parse::extract_possible_number(number);
    if crate::parse::leading_plus_len(&possible_number).is_some() {
        // A number with a "+" is never an emergency number as dialled.
        return false;
    }
    let Some(emergency) =
        short_metadata(Some(&region_code.to_uppercase())).and_then(|m| m.emergency)
    else {
        return false;
    };
    let normalized_number = normalize_digits_only(&possible_number, false);
    // python checks the original (not upper-cased) code here.
    let allow_prefix_match_for_region =
        allow_prefix_match && !REGIONS_WHERE_EMERGENCY_NUMBERS_MUST_BE_EXACT.contains(&region_code);
    match_national_number(
        &normalized_number,
        Some(emergency),
        allow_prefix_match_for_region,
    )
}

/// python `is_carrier_specific`.
pub fn is_carrier_specific(numobj: &PhoneNumber) -> bool {
    let regions = region_codes(numobj);
    let region_code = region_code_for_short_number_from_region_list(numobj, &regions);
    let national_number = national_significant_number(numobj);
    short_metadata(region_code).is_some_and(|m| {
        matches_possible_number_and_national_number(&national_number, m.carrier_specific)
    })
}

/// python `is_carrier_specific_for_region`.
pub fn is_carrier_specific_for_region(numobj: &PhoneNumber, region_dialing_from: &str) -> bool {
    if !region_dialing_from_matches_number(numobj, region_dialing_from) {
        return false;
    }
    let national_number = national_significant_number(numobj);
    short_metadata(Some(region_dialing_from)).is_some_and(|m| {
        matches_possible_number_and_national_number(&national_number, m.carrier_specific)
    })
}

/// python `is_sms_service_for_region`.
pub fn is_sms_service_for_region(numobj: &PhoneNumber, region_dialing_from: &str) -> bool {
    if !region_dialing_from_matches_number(numobj, region_dialing_from) {
        return false;
    }
    let national_number = national_significant_number(numobj);
    short_metadata(Some(region_dialing_from)).is_some_and(|m| {
        matches_possible_number_and_national_number(&national_number, m.sms_services)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    fn num(s: &str, region: &str) -> PhoneNumber {
        parse(s, Some(region), false).unwrap()
    }

    #[test]
    fn emergency_numbers() {
        assert!(is_emergency_number("911", "US"));
        assert!(is_emergency_number("112", "us"));
        assert!(!is_emergency_number("9116666666", "US"));
        assert!(connects_to_emergency_number("9116666666", "US"));
        assert!(!is_emergency_number("+1 911", "US"));
        assert!(is_emergency_number("999", "GB"));
        // Brazil requires an exact match even when connecting.
        assert!(connects_to_emergency_number("190", "BR"));
        assert!(!connects_to_emergency_number("1900", "BR"));
        assert!(!is_emergency_number("911", "ZZ"));
    }

    #[test]
    fn validity_and_cost() {
        let fr = num("1010", "FR");
        assert!(is_valid_short_number_for_region(&fr, "FR"));
        assert!(is_valid_short_number(&fr));
        assert!(is_possible_short_number(&fr));
        assert!(!is_valid_short_number_for_region(&fr, "US"));
        let emergency = num("112", "FR");
        assert_eq!(
            expected_cost_for_region(&emergency, "FR"),
            ShortNumberCost::TollFree
        );
        let us = num("911", "US");
        assert_eq!(
            expected_cost_for_region(&us, "US"),
            ShortNumberCost::TollFree
        );
        // +1 is shared with regions where 911 has no known cost.
        assert_eq!(expected_cost(&us), ShortNumberCost::UnknownCost);
        assert_eq!(
            expected_cost_for_region(&num("911", "US"), "GB"),
            ShortNumberCost::UnknownCost
        );
    }

    #[test]
    fn supported_regions_sorted() {
        let regions: Vec<_> = supported_short_regions().collect();
        assert!(regions.windows(2).all(|w| w[0] < w[1]));
        assert!(regions.contains(&"US"));
    }
}
