//! Region metadata accessors and length/type helpers — the parts of
//! `phonenumbers.phonemetadata` + `phonenumberutil` that revolve around
//! looking up metadata and testing number lengths.

use phonenumbers_rs_metadata::structs::{NumberDesc, RegionMetadata};

pub const UNKNOWN_REGION: &str = "ZZ";
pub const REGION_CODE_FOR_NON_GEO_ENTITY: &str = "001";

/// python `PhoneMetadata.metadata_for_region(region_code)` (non-geo entity
/// codes such as "800" are registered in the same namespace in our generated
/// tables; the literal "001" is not a region here).
pub fn metadata_for_region(region_code: &str) -> Option<&'static RegionMetadata> {
    if region_code == REGION_CODE_FOR_NON_GEO_ENTITY || region_code.is_empty() {
        return None;
    }
    phonenumbers_rs_metadata::region_for(region_code)
}

/// python `metadata_for_nongeo_region(country_calling_code)`.
pub fn metadata_for_nongeo_region(country_calling_code: u32) -> Option<&'static RegionMetadata> {
    phonenumbers_rs_metadata::region_for_calling_code(country_calling_code)
}

/// python `PhoneMetadata.metadata_for_region_or_calling_code`.
pub fn metadata_for_region_or_calling_code(
    country_calling_code: u32,
    region_code: &str,
) -> Option<&'static RegionMetadata> {
    if region_code == REGION_CODE_FOR_NON_GEO_ENTITY {
        metadata_for_nongeo_region(country_calling_code)
    } else {
        metadata_for_region(region_code)
    }
}

/// python `region_codes_for_country_code`: tuple order matters (first entry
/// is the main region).
pub fn region_codes_for_country_code(
    country_code: u32,
) -> &'static [phonenumbers_rs_metadata::structs::CountryCodeEntry] {
    phonenumbers_rs_metadata::regions_by_country_code(country_code)
}

/// python `region_code_for_country_code`.
pub fn region_code_for_country_code(country_code: u32) -> &'static str {
    match region_codes_for_country_code(country_code).first() {
        Some(entry) => entry.region,
        None => UNKNOWN_REGION,
    }
}

/// python `_is_valid_region_code`.
pub fn is_valid_region_code(region_code: &str) -> bool {
    // Two upper-case letters (every supported region) index a 26 × 26
    // table; anything else is looked up in the sorted list.
    static TABLE: std::sync::LazyLock<[bool; 26 * 26]> = std::sync::LazyLock::new(|| {
        let mut table = [false; 26 * 26];
        for region in phonenumbers_rs_metadata::supported_regions() {
            if let Some(slot) = letter_slot(region) {
                table[slot] = true;
            }
        }
        table
    });
    match letter_slot(region_code) {
        Some(slot) => TABLE[slot],
        None => phonenumbers_rs_metadata::supported_regions()
            .binary_search(&region_code)
            .is_ok(),
    }
}

/// Slot of a two-upper-case-letter string in a 26 × 26 table.
#[inline]
fn letter_slot(code: &str) -> Option<usize> {
    match *code.as_bytes() {
        [a @ b'A'..=b'Z', b @ b'A'..=b'Z'] => {
            Some(usize::from(a - b'A') * 26 + usize::from(b - b'A'))
        }
        _ => None,
    }
}

/// python `ValidationResult`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidationResult {
    IsPossible = 0,
    InvalidCountryCode = 1,
    TooShort = 2,
    TooLong = 3,
    IsPossibleLocalOnly = 4,
    InvalidLength = 5,
}

/// python `PhoneNumberType` values (identical numbering).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum PhoneNumberType {
    FixedLine = 0,
    Mobile = 1,
    FixedLineOrMobile = 2,
    TollFree = 3,
    PremiumRate = 4,
    SharedCost = 5,
    Voip = 6,
    PersonalNumber = 7,
    Pager = 8,
    Uan = 9,
    Voicemail = 10,
    Unknown = 99,
    /// Sentinel used by python's matcher code paths.
    NoMatch = 10000,
}

/// python `_desc_has_possible_number_data`.
pub fn desc_has_possible_number_data(desc: Option<&NumberDesc>) -> bool {
    match desc {
        Some(d) => !d.possible_length.is_empty(),
        None => false,
    }
}

/// python `_number_desc_by_type`.
pub fn number_desc_by_type(
    metadata: &RegionMetadata,
    num_type: PhoneNumberType,
) -> Option<&'static NumberDesc> {
    if num_type == PhoneNumberType::Unknown {
        // python `_number_desc_by_type`: UNKNOWN maps to the general desc.
        return Some(metadata.general_desc);
    }

    match num_type {
        PhoneNumberType::FixedLine => metadata.fixed_line,
        PhoneNumberType::Mobile => metadata.mobile,
        PhoneNumberType::FixedLineOrMobile => {
            // In python this merges fixed+mobile lengths; the merge happens
            // in test_number_length, the desc itself is fixed_line here.
            metadata.fixed_line
        }
        PhoneNumberType::TollFree => metadata.toll_free,
        PhoneNumberType::PremiumRate => metadata.premium_rate,
        PhoneNumberType::SharedCost => metadata.shared_cost,
        PhoneNumberType::PersonalNumber => metadata.personal_number,
        PhoneNumberType::Voip => metadata.voip,
        PhoneNumberType::Pager => metadata.pager,
        PhoneNumberType::Uan => metadata.uan,
        PhoneNumberType::Voicemail => metadata.voicemail,
        PhoneNumberType::NoMatch => metadata.no_international_dialling,
        _ => None,
    }
}

/// python `_test_number_length`.
pub fn test_number_length(
    national_number: &str,
    metadata: &RegionMetadata,
    num_type: PhoneNumberType,
) -> ValidationResult {
    test_number_length_opt(national_number, Some(metadata), num_type)
}

/// python `_test_number_length` accepting an optional metadata (the public
/// entry passes None-region through as `InvalidCountryCode` upstream, but
/// here None metadata falls back to nothing: mirrors the `region is None`
/// early-return path of `is_possible_number*`).
pub fn test_number_length_opt(
    national_number: &str,
    metadata: Option<&RegionMetadata>,
    num_type: PhoneNumberType,
) -> ValidationResult {
    let Some(metadata) = metadata else {
        return ValidationResult::InvalidCountryCode;
    };
    let general = metadata.general_desc.possible_length;
    let desc_for_type = number_desc_by_type(metadata, num_type);
    let (mut possible_lengths, mut local_lengths): (&[u8], &[u8]) = match desc_for_type {
        None => (general, &[]),
        Some(desc) if desc.possible_length.is_empty() => (general, desc.possible_length_local_only),
        Some(desc) => (desc.possible_length, desc.possible_length_local_only),
    };

    // python concatenates the fixed-line and mobile lengths for
    // FIXED_LINE_OR_MOBILE. Lengths are at most a few dozen: build the
    // merged lists on the stack.
    let mut possible_buf = LengthBuf::new();
    let mut local_buf = LengthBuf::new();
    if num_type == PhoneNumberType::FixedLineOrMobile {
        if !desc_has_possible_number_data(number_desc_by_type(metadata, PhoneNumberType::FixedLine))
        {
            return test_number_length_opt(
                national_number,
                Some(metadata),
                PhoneNumberType::Mobile,
            );
        }
        let mobile_desc = number_desc_by_type(metadata, PhoneNumberType::Mobile);
        if desc_has_possible_number_data(mobile_desc) {
            let mobile_lengths = match mobile_desc {
                Some(m) if !m.possible_length.is_empty() => m.possible_length,
                _ => general,
            };
            let Some(merged) = possible_buf.sorted_concat(possible_lengths, mobile_lengths) else {
                return test_number_length_slow(national_number, metadata);
            };
            possible_lengths = merged;
            let mobile_local = mobile_desc.map_or(&[][..], |m| m.possible_length_local_only);
            if local_lengths.is_empty() {
                local_lengths = mobile_local;
            } else {
                // Only membership is tested, so order doesn't matter.
                let Some(merged) = local_buf.sorted_concat(local_lengths, mobile_local) else {
                    return test_number_length_slow(national_number, metadata);
                };
                local_lengths = merged;
            }
        }
    }

    if desc_for_type.is_none() {
        return ValidationResult::InvalidLength;
    }

    let actual_length = national_number.len();
    if local_lengths.contains(&(actual_length as u8)) {
        return ValidationResult::IsPossibleLocalOnly;
    }
    let minimum_length = *possible_lengths.first().unwrap() as usize;
    let maximum_length = *possible_lengths.last().unwrap() as usize;
    if minimum_length == actual_length {
        ValidationResult::IsPossible
    } else if minimum_length > actual_length {
        ValidationResult::TooShort
    } else if maximum_length < actual_length {
        ValidationResult::TooLong
    } else if possible_lengths[1..].contains(&(actual_length as u8)) {
        ValidationResult::IsPossible
    } else {
        ValidationResult::InvalidLength
    }
}

/// A short list of lengths on the stack.
struct LengthBuf {
    buf: [u8; 64],
}

impl LengthBuf {
    fn new() -> Self {
        Self { buf: [0; 64] }
    }

    /// `sorted(a + b)`, or `None` if it doesn't fit.
    fn sorted_concat(&mut self, a: &[u8], b: &[u8]) -> Option<&[u8]> {
        let n = a.len() + b.len();
        if n > self.buf.len() {
            return None;
        }
        self.buf[..a.len()].copy_from_slice(a);
        self.buf[a.len()..n].copy_from_slice(b);
        self.buf[..n].sort_unstable();
        Some(&self.buf[..n])
    }
}

/// The FIXED_LINE_OR_MOBILE case of [`test_number_length_opt`] with lists
/// too long for [`LengthBuf`] (no metadata has them).
#[cold]
fn test_number_length_slow(national_number: &str, metadata: &RegionMetadata) -> ValidationResult {
    let general = metadata.general_desc.possible_length;
    let desc = metadata.fixed_line.expect("has possible-length data");
    let mut possible_lengths: Vec<u8> = if desc.possible_length.is_empty() {
        general.to_vec()
    } else {
        desc.possible_length.to_vec()
    };
    let mut local_lengths = desc.possible_length_local_only.to_vec();
    let mobile_desc = metadata.mobile;
    possible_lengths.extend_from_slice(match mobile_desc {
        Some(m) if !m.possible_length.is_empty() => m.possible_length,
        _ => general,
    });
    possible_lengths.sort_unstable();
    if let Some(m) = mobile_desc {
        local_lengths.extend_from_slice(m.possible_length_local_only);
    }
    let actual_length = national_number.len();
    if local_lengths.contains(&(actual_length as u8)) {
        return ValidationResult::IsPossibleLocalOnly;
    }
    let minimum_length = *possible_lengths.first().unwrap() as usize;
    let maximum_length = *possible_lengths.last().unwrap() as usize;
    if minimum_length == actual_length {
        ValidationResult::IsPossible
    } else if minimum_length > actual_length {
        ValidationResult::TooShort
    } else if maximum_length < actual_length {
        ValidationResult::TooLong
    } else if possible_lengths[1..].contains(&(actual_length as u8)) {
        ValidationResult::IsPossible
    } else {
        ValidationResult::InvalidLength
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_basics() {
        assert!(metadata_for_region("US").is_some());
        assert!(metadata_for_region("001").is_none());
        assert!(metadata_for_nongeo_region(800).is_some());
        assert_eq!(region_code_for_country_code(1), "US");
        assert_eq!(region_code_for_country_code(800), "001");
        assert_eq!(region_code_for_country_code(999999), UNKNOWN_REGION);
        assert!(is_valid_region_code("DE"));
        assert!(!is_valid_region_code("ZZ"));
    }

    #[test]
    fn is_valid_region_code_matches_list() {
        let regions = phonenumbers_rs_metadata::supported_regions();
        for r in regions {
            assert!(is_valid_region_code(r), "{r}");
            // python's check is case-sensitive.
            assert!(!is_valid_region_code(&r.to_lowercase()), "{r}");
        }
        for r in ["", "001", "ZZ", "A", "AAA", "U", "USA", "us", "\u{0}"] {
            assert_eq!(is_valid_region_code(r), regions.contains(&r), "{r:?}");
        }
    }

    #[test]
    fn length_tests() {
        let us = metadata_for_region("US").unwrap();
        assert_eq!(
            test_number_length("2123456789", us, PhoneNumberType::Unknown),
            ValidationResult::IsPossible
        );
        assert_eq!(
            test_number_length("212345678", us, PhoneNumberType::Unknown),
            ValidationResult::TooShort
        );
        assert_eq!(
            test_number_length("212345678901", us, PhoneNumberType::Unknown),
            ValidationResult::TooLong
        );
    }
}
