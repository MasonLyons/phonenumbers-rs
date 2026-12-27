//! Validation, typing and region helpers — port of the corresponding
//! `phonenumberutil` functions.

use std::sync::LazyLock;

use phonenumbers_rs_metadata::structs::{NumberDesc, RegionMetadata};

use crate::engine;
use crate::engine::DigitDfa;
use crate::matching::{match_national_number, match_number_against_pattern};
use crate::normalize::normalize_digits_only;
use crate::number::PhoneNumber;
use crate::parse::is_viable_phone_number;
use crate::region_meta::{
    is_valid_region_code, metadata_for_region, metadata_for_region_or_calling_code,
    number_desc_by_type, region_code_for_country_code, region_codes_for_country_code,
    test_number_length_opt, PhoneNumberType, ValidationResult,
};
use crate::static_cache::{self, StaticCache};

pub fn has_valid_country_calling_code(country_calling_code: Option<u32>) -> bool {
    match country_calling_code {
        Some(cc) => !region_codes_for_country_code(cc).is_empty(),
        None => false,
    }
}

/// python `national_significant_number`.
pub fn national_significant_number(numobj: &PhoneNumber) -> String {
    nsn(numobj).to_string()
}

/// [`national_significant_number`] on the stack: at most 10 leading zeros
/// plus a `u64` (20 digits).
pub(crate) struct Nsn {
    buf: [u8; 30],
    len: usize,
}

impl std::ops::Deref for Nsn {
    type Target = str;
    #[inline]
    fn deref(&self) -> &str {
        debug_assert!(self.buf[..self.len].iter().all(u8::is_ascii_digit));
        // SAFETY: `nsn` only writes ASCII digits.
        unsafe { std::str::from_utf8_unchecked(&self.buf[..self.len]) }
    }
}

/// `nsn(numobj).len()`, without building it.
fn nsn_len(numobj: &PhoneNumber) -> usize {
    let zeros = match (numobj.italian_leading_zero, numobj.number_of_leading_zeros) {
        (Some(true), zeros) => zeros.unwrap_or(1).min(10) as usize,
        _ => 0,
    };
    let digits = numobj
        .national_number
        .unwrap_or(0)
        .checked_ilog10()
        .unwrap_or(0) as usize
        + 1;
    zeros + digits
}

/// "00" "01" ... "99".
const DIGIT_PAIRS: &[u8; 200] = b"\
0001020304050607080910111213141516171819\
2021222324252627282930313233343536373839\
4041424344454647484950515253545556575859\
6061626364656667686970717273747576777879\
8081828384858687888990919293949596979899";

pub(crate) fn nsn(numobj: &PhoneNumber) -> Nsn {
    let mut out = Nsn {
        buf: [b'0'; 30],
        len: 0,
    };
    if numobj.italian_leading_zero == Some(true) {
        let num_zeros = numobj.number_of_leading_zeros.unwrap_or(1);
        if num_zeros > 0 {
            // Defensive cap, as in python. The buffer starts as all '0',
            // so skipping over these bytes writes the zeros.
            out.len = num_zeros.min(10) as usize;
        }
    }
    let mut digits = [0u8; 20];
    let mut n = numobj.national_number.unwrap_or(0);
    let mut i = digits.len();
    // Two digits per division.
    while n >= 10 {
        let pair = (n % 100) as usize * 2;
        n /= 100;
        i -= 2;
        digits[i..i + 2].copy_from_slice(&DIGIT_PAIRS[pair..pair + 2]);
    }
    if n > 0 || i == digits.len() {
        i -= 1;
        digits[i] = b'0' + n as u8;
    }
    let tail = &digits[i..];
    out.buf[out.len..out.len + tail.len()].copy_from_slice(tail);
    out.len += tail.len();
    out
}

/// python `_is_number_matching_desc`.
pub fn is_number_matching_desc(national_number: &str, number_desc: Option<&NumberDesc>) -> bool {
    length_matches_desc(national_number, number_desc)
        && match_national_number(national_number, number_desc, false)
}

/// The possible-length half of `_is_number_matching_desc`.
fn length_matches_desc(national_number: &str, number_desc: Option<&NumberDesc>) -> bool {
    let Some(desc) = number_desc else {
        return false;
    };
    let actual_length = crate::parse::chlen(national_number);
    let possible_lengths = desc.possible_length;
    possible_lengths.is_empty() || possible_lengths.contains(&(actual_length as u8))
}

/// Length check for the combined-DFA path, which returns a mask only for
/// ASCII-digit input. Avoid repeating Unicode-aware `chlen` for every slot.
fn length_matches_desc_ascii(national_number: &str, number_desc: Option<&NumberDesc>) -> bool {
    let Some(desc) = number_desc else {
        return false;
    };
    let possible_lengths = desc.possible_length;
    possible_lengths.is_empty() || possible_lengths.contains(&(national_number.len() as u8))
}

// Slots of the descs `_number_type_helper` checks, as bit positions.
const GENERAL: usize = 0;
const PREMIUM_RATE: usize = 1;
const TOLL_FREE: usize = 2;
const SHARED_COST: usize = 3;
const VOIP: usize = 4;
const PERSONAL_NUMBER: usize = 5;
const PAGER: usize = 6;
const UAN: usize = 7;
const VOICEMAIL: usize = 8;
const FIXED_LINE: usize = 9;
const MOBILE: usize = 10;

fn type_descs(md: &RegionMetadata) -> [Option<&'static NumberDesc>; 11] {
    let mut d = [None; 11];
    d[GENERAL] = Some(md.general_desc);
    d[PREMIUM_RATE] = md.premium_rate;
    d[TOLL_FREE] = md.toll_free;
    d[SHARED_COST] = md.shared_cost;
    d[VOIP] = md.voip;
    d[PERSONAL_NUMBER] = md.personal_number;
    d[PAGER] = md.pager;
    d[UAN] = md.uan;
    d[VOICEMAIL] = md.voicemail;
    d[FIXED_LINE] = md.fixed_line;
    d[MOBILE] = md.mobile;
    d
}

/// python `_number_type_helper`.
pub fn number_type_helper(national_number: &str, metadata: &RegionMetadata) -> PhoneNumberType {
    let descs = type_descs(metadata);
    number_type_by(metadata.same_mobile_and_fixed_line_pattern(), |slot| {
        is_number_matching_desc(national_number, descs[slot])
    })
}

/// [`number_type_helper`] for built-in metadata: one walk of the region's
/// combined type DFA (see [`TypeInfo`]) answers every pattern check, and
/// only the possible-length checks remain per desc.
fn number_type_static(national_number: &str, metadata: &'static RegionMetadata) -> PhoneNumberType {
    let info = type_info(metadata);
    let Some(mask) = info
        .dfa
        .as_ref()
        .and_then(|dfa| dfa.fullmatches(national_number.as_bytes()))
    else {
        return number_type_helper(national_number, metadata);
    };
    let descs = type_descs(metadata);
    number_type_by(info.same_mobile_and_fixed_line_pattern, |slot| {
        mask & (1 << slot) != 0 && length_matches_desc_ascii(national_number, descs[slot])
    })
}

/// python `_number_type_helper`'s decision procedure, with `matches(slot)`
/// answering `_is_number_matching_desc` for the desc in that slot.
///
/// `same_mobile_and_fixed_line` is the region's
/// `same_mobile_and_fixed_line_pattern()`.
fn number_type_by(
    same_mobile_and_fixed_line: bool,
    matches: impl Fn(usize) -> bool,
) -> PhoneNumberType {
    if !matches(GENERAL) {
        return PhoneNumberType::Unknown;
    }
    for (slot, num_type) in [
        (PREMIUM_RATE, PhoneNumberType::PremiumRate),
        (TOLL_FREE, PhoneNumberType::TollFree),
        (SHARED_COST, PhoneNumberType::SharedCost),
        (VOIP, PhoneNumberType::Voip),
        (PERSONAL_NUMBER, PhoneNumberType::PersonalNumber),
        (PAGER, PhoneNumberType::Pager),
        (UAN, PhoneNumberType::Uan),
        (VOICEMAIL, PhoneNumberType::Voicemail),
    ] {
        if matches(slot) {
            return num_type;
        }
    }
    if matches(FIXED_LINE) {
        if same_mobile_and_fixed_line || matches(MOBILE) {
            return PhoneNumberType::FixedLineOrMobile;
        }
        return PhoneNumberType::FixedLine;
    }
    if !same_mobile_and_fixed_line && matches(MOBILE) {
        return PhoneNumberType::Mobile;
    }
    PhoneNumberType::Unknown
}

/// What [`number_type_static`] needs of a region beyond its descs: the
/// combined DFA over its type patterns (`None` if it has none), and its
/// `same_mobile_and_fixed_line_pattern()`, which compares two long
/// patterns.
struct TypeInfo {
    dfa: Option<DigitDfa>,
    same_mobile_and_fixed_line_pattern: bool,
}

/// [`TypeInfo`] per region, keyed by the address of its `'static`
/// metadata and built on first use. Sized for every region, non-geographic
/// entity, short-number and test metadata.
static TYPE_INFO: StaticCache<TypeInfo, 2048> = StaticCache::new();

#[inline]
fn type_info(metadata: &'static RegionMetadata) -> &'static TypeInfo {
    let key = static_cache::key_of(
        std::ptr::from_ref(metadata).cast(),
        std::mem::size_of::<RegionMetadata>(),
        0,
    );
    TYPE_INFO.get_or_insert_with(key, || TypeInfo {
        dfa: build_type_dfa(metadata),
        same_mobile_and_fixed_line_pattern: metadata.same_mobile_and_fixed_line_pattern(),
    })
}

/// Bitmask over the type slots (bit `GENERAL`, `PREMIUM_RATE`, ...) of the
/// region's type patterns that fullmatch `national_number`, from a single
/// DFA walk. `None` when the number is not all ASCII digits or the region
/// has no combined DFA; callers then match the patterns one by one.
#[cfg(test)]
fn type_mask(national_number: &str, metadata: &'static RegionMetadata) -> Option<u16> {
    type_info(metadata)
        .dfa
        .as_ref()?
        .fullmatches(national_number.as_bytes())
}

fn build_type_dfa(metadata: &RegionMetadata) -> Option<DigitDfa> {
    let (mut patterns, mut bits) = (Vec::new(), Vec::new());
    for (slot, desc) in type_descs(metadata).iter().enumerate() {
        // `_match_national_number` treats a missing or empty pattern as no
        // match: leave its bit clear.
        if let Some(p) = desc.and_then(|d| d.national_number_pattern) {
            if !p.is_empty() {
                patterns.push(p);
                bits.push(1u16 << slot);
            }
        }
    }
    let mut dfa = DigitDfa::build_many(&patterns)?;
    dfa.remap_masks(&bits);
    Some(dfa)
}

/// python `number_type`.
pub fn number_type(numobj: &PhoneNumber) -> PhoneNumberType {
    if !length_possible_for_calling_code(numobj) {
        return PhoneNumberType::Unknown;
    }
    let found = region_and_known_type(numobj);
    if let Some((_, Some(known))) = found {
        return known;
    }
    let region_code = found.map(|(region, _)| region);
    let metadata = metadata_for_region_or_calling_code_opt(numobj.country_code, region_code);
    let Some(metadata) = metadata else {
        return PhoneNumberType::Unknown;
    };
    let national_number = nsn(numobj);
    number_type_static(&national_number, metadata)
}

fn metadata_for_region_or_calling_code_opt(
    country_code: Option<u32>,
    region_code: Option<&str>,
) -> Option<&'static RegionMetadata> {
    match (country_code, region_code) {
        (Some(cc), Some(region)) => metadata_for_region_or_calling_code(cc, region),
        _ => None,
    }
}

/// python `is_valid_number`.
pub fn is_valid_number(numobj: &PhoneNumber) -> bool {
    if !length_possible_for_calling_code(numobj) {
        return false;
    }
    match region_and_known_type(numobj) {
        Some((_, Some(known))) => known != PhoneNumberType::Unknown,
        found => is_valid_number_for_region(numobj, found.map(|(region, _)| region)),
    }
}

/// `false` only if no region using the number's calling code allows a
/// national number of its length, judging by each region's general
/// description. python's type check starts with exactly that length check
/// (`_is_number_matching_desc` on the general desc), and `is_valid_number`
/// and `number_type` only ever check regions of the number's calling code,
/// so for such a number they return `False`/`UNKNOWN` whichever region they
/// pick. Skipping the search for that region matters for calling codes
/// shared by many regions (25 for +1): short fragments, as the matcher
/// tries, were checked against every one.
fn length_possible_for_calling_code(numobj: &PhoneNumber) -> bool {
    /// Bit `n` set if `n` digits is possible in some region of the calling
    /// code (index); every bit if a region doesn't restrict lengths.
    static TABLE: LazyLock<Vec<u64>> = LazyLock::new(|| {
        (0..1000u32)
            .map(|cc| {
                let mut mask = 0u64;
                for entry in region_codes_for_country_code(cc) {
                    let Some(metadata) =
                        crate::region_meta::metadata_for_region_or_calling_code(cc, entry.region)
                    else {
                        continue;
                    };
                    let lengths = metadata.general_desc.possible_length;
                    if lengths.is_empty() || lengths.iter().any(|&l| l >= 64) {
                        return u64::MAX;
                    }
                    for &l in lengths {
                        mask |= 1 << l;
                    }
                }
                mask
            })
            .collect()
    });
    let Some(cc) = numobj.country_code else {
        return true;
    };
    let Some(&mask) = TABLE.get(cc as usize) else {
        // Calling codes have at most three digits; leave anything else to
        // the full check.
        return true;
    };
    let len = nsn_len(numobj);
    len < 64 && mask & (1 << len) != 0
}

/// python `is_valid_number_for_region`.
pub fn is_valid_number_for_region(numobj: &PhoneNumber, region_code: Option<&str>) -> bool {
    let country_code = match numobj.country_code {
        Some(cc) => cc,
        None => return false,
    };
    let Some(region_code) = region_code else {
        return false;
    };
    let metadata = metadata_for_region_or_calling_code(country_code, &uppercase(region_code));
    let Some(metadata) = metadata else {
        return false;
    };
    // python compares with `country_code_for_valid_region(region_code)`,
    // which for a region other than "001" looks up this same metadata.
    if region_code != crate::region_meta::REGION_CODE_FOR_NON_GEO_ENTITY
        && country_code != metadata.country_code
    {
        return false;
    }
    let national_number = nsn(numobj);
    number_type_static(&national_number, metadata) != PhoneNumberType::Unknown
}

/// python `region_code_for_number`.
pub fn region_code_for_number(numobj: &PhoneNumber) -> Option<&'static str> {
    region_and_known_type(numobj).map(|(region, _)| region)
}

/// [`region_code_for_number`], plus the number's type in that region when
/// finding the region already computed it. That happens for calling codes
/// shared by several regions (+1, +44, ...), where a region without leading
/// digits is chosen by running [`number_type_helper`] against its metadata.
/// Those are the same metadata and national number that `is_valid_number`
/// and `number_type` would check next, so they reuse the result instead of
/// computing it twice.
fn region_and_known_type(numobj: &PhoneNumber) -> Option<(&'static str, Option<PhoneNumberType>)> {
    let country_code = numobj.country_code?;
    let regions = region_codes_for_country_code(country_code);
    if regions.is_empty() {
        return None;
    }
    if regions.len() == 1 {
        return Some((regions[0].region, None));
    }
    region_code_for_number_from_list(numobj, country_code, regions)
}

/// python `_region_code_for_number_from_list`; see [`region_and_known_type`].
fn region_code_for_number_from_list(
    numobj: &PhoneNumber,
    country_code: u32,
    regions: &[phonenumbers_rs_metadata::structs::CountryCodeEntry],
) -> Option<(&'static str, Option<PhoneNumberType>)> {
    let national_number = nsn(numobj);
    for entry in regions {
        let region_code = entry.region;
        // CC_REGIONS copies RegionMetadata::leading_digits directly (the
        // generator invariant is tested below), so this avoids a metadata
        // lookup for every entry that has a leading-digit pattern.
        if let Some(leading_digits) = entry.leading_digits {
            if engine::is_match_here_static(leading_digits, &national_number) {
                return Some((region_code, None));
            }
            continue;
        }
        // Generated region codes are already uppercase (tested below).
        let metadata = metadata_for_region(region_code);
        let Some(metadata) = metadata else {
            continue;
        };
        let num_type = number_type_static(&national_number, metadata);
        if num_type != PhoneNumberType::Unknown {
            // Reusable only if `is_valid_number_for_region` would accept
            // this region for the number's calling code; it always does
            // for a region listed under that code, but check rather than
            // assume.
            let reusable = metadata.country_code == country_code;
            return Some((region_code, reusable.then_some(num_type)));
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
    match metadata_for_region(&uppercase(region_code)) {
        Some(metadata) => metadata.country_code,
        None => 0,
    }
}

/// `region_code.upper()`, without allocating when it already is uppercase.
fn uppercase(region_code: &str) -> std::borrow::Cow<'_, str> {
    if region_code.chars().any(char::is_lowercase) {
        region_code.to_uppercase().into()
    } else {
        region_code.into()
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
    "AG", "AI", "AS", "BB", "BM", "BS", "CA", "DM", "DO", "GD", "GU", "JM", "KN", "KY", "LC", "MP",
    "MS", "PR", "SX", "TC", "TT", "US", "VC", "VG", "VI",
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
    let national_number = nsn(numobj);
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
    let nsn = nsn(numobj);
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
        Some(d) => d.national_number_pattern.is_some() || !d.possible_length.is_empty(),
        None => false,
    }
}

/// python `_supported_types_for_metadata`, in `PhoneNumberType` order.
/// Never includes `FixedLineOrMobile` or `Unknown`.
pub fn supported_types_for_metadata(metadata: &RegionMetadata) -> Vec<PhoneNumberType> {
    [
        PhoneNumberType::FixedLine,
        PhoneNumberType::Mobile,
        PhoneNumberType::TollFree,
        PhoneNumberType::PremiumRate,
        PhoneNumberType::SharedCost,
        PhoneNumberType::Voip,
        PhoneNumberType::PersonalNumber,
        PhoneNumberType::Pager,
        PhoneNumberType::Uan,
        PhoneNumberType::Voicemail,
    ]
    .into_iter()
    .filter(|&t| desc_has_data(number_desc_by_type(metadata, t)))
    .collect()
}

/// python `supported_types_for_region`: empty for an unknown region.
pub fn supported_types_for_region(region_code: &str) -> Vec<PhoneNumberType> {
    if !is_valid_region_code(region_code) {
        return Vec::new();
    }
    metadata_for_region(region_code).map_or_else(Vec::new, supported_types_for_metadata)
}

/// python `supported_types_for_non_geo_entity`: empty for an unknown code.
pub fn supported_types_for_non_geo_entity(country_code: u32) -> Vec<PhoneNumberType> {
    crate::region_meta::metadata_for_nongeo_region(country_code)
        .map_or_else(Vec::new, supported_types_for_metadata)
}

/// Country calling codes that use a mobile token before the area code.
const MOBILE_TOKEN_MAPPINGS: [(u32, &str); 1] = [(54, "9")];
/// Countries with geographically assigned mobile numbers that are not based
/// on area codes (China: a carrier indicator comes first).
const GEO_MOBILE_COUNTRIES_WITHOUT_MOBILE_AREA_CODES: [u32; 1] = [86];
/// Countries without a national prefix that still have area codes.
const COUNTRIES_WITHOUT_NATIONAL_PREFIX_WITH_AREA_CODES: [u32; 1] = [52];
/// Countries with geographically assigned mobile numbers (includes
/// `GEO_MOBILE_COUNTRIES_WITHOUT_MOBILE_AREA_CODES`).
const GEO_MOBILE_COUNTRIES: [u32; 5] = [86, 52, 54, 55, 62];

/// python `country_mobile_token`: the mobile token for a country calling
/// code, or "" if it has none.
pub fn country_mobile_token(country_code: u32) -> &'static str {
    MOBILE_TOKEN_MAPPINGS
        .iter()
        .find(|(cc, _)| *cc == country_code)
        .map_or("", |(_, token)| token)
}

/// python `is_number_type_geographical`.
pub fn is_number_type_geographical(num_type: PhoneNumberType, country_code: Option<u32>) -> bool {
    match num_type {
        PhoneNumberType::FixedLine | PhoneNumberType::FixedLineOrMobile => true,
        PhoneNumberType::Mobile => {
            country_code.is_some_and(|cc| GEO_MOBILE_COUNTRIES.contains(&cc))
        }
        _ => false,
    }
}

/// python `is_number_geographical`.
pub fn is_number_geographical(numobj: &PhoneNumber) -> bool {
    is_number_type_geographical(number_type(numobj), numobj.country_code)
}

/// python `length_of_geographical_area_code`.
pub fn length_of_geographical_area_code(numobj: &PhoneNumber) -> usize {
    let Some(metadata) = region_code_for_number(numobj).and_then(metadata_for_region) else {
        return 0;
    };
    let ntype = number_type(numobj);
    let country_code = numobj.country_code;
    let in_set = |set: &[u32]| country_code.is_some_and(|cc| set.contains(&cc));
    // A country without a national prefix, and a number without an Italian
    // leading zero, is assumed to be a closed plan with no area codes.
    if metadata.national_prefix.is_none()
        && !numobj.italian_leading_zero.unwrap_or(false)
        && !in_set(&COUNTRIES_WITHOUT_NATIONAL_PREFIX_WITH_AREA_CODES)
    {
        return 0;
    }
    if ntype == PhoneNumberType::Mobile && in_set(&GEO_MOBILE_COUNTRIES_WITHOUT_MOBILE_AREA_CODES) {
        return 0;
    }
    if !is_number_type_geographical(ntype, country_code) {
        return 0;
    }
    length_of_national_destination_code(numobj)
}

/// python `re.split(NON_DIGITS_PATTERN, s)` with `NON_DIGITS_PATTERN =
/// (?:\D+)`: the runs of digits, plus an empty first or last group when `s`
/// starts or ends with a non-digit.
fn split_on_non_digits(s: &str) -> Vec<&str> {
    let is_digit = |c: char| crate::unicode::unicode_digit(c).is_some();
    let mut groups = Vec::new();
    let mut rest = s;
    loop {
        let end = rest.find(|c: char| !is_digit(c)).unwrap_or(rest.len());
        groups.push(&rest[..end]);
        if end == rest.len() {
            return groups;
        }
        rest = rest[end..].trim_start_matches(|c: char| !is_digit(c));
    }
}

/// python `length_of_national_destination_code`.
pub fn length_of_national_destination_code(numobj: &PhoneNumber) -> usize {
    let formatted = if numobj.extension.is_some() {
        let mut copy = numobj.clone();
        copy.extension = None;
        crate::format::format_number(&copy, crate::format::PhoneNumberFormat::International)
    } else {
        crate::format::format_number(numobj, crate::format::PhoneNumberFormat::International)
    };
    let groups = split_on_non_digits(&formatted);
    // "+CC NDC ...": the first group is the empty string before "+", the
    // second the country calling code, the third the NDC unless it is last.
    if groups.len() <= 3 {
        return 0;
    }
    let chars = |g: &str| g.chars().count();
    if number_type(numobj) == PhoneNumberType::Mobile
        && numobj
            .country_code
            .is_some_and(|cc| !country_mobile_token(cc).is_empty())
    {
        // e.g. Argentina, "+54 9 NDC ...": the mobile token is part of the
        // national significant number.
        return chars(groups[2]) + chars(groups[3]);
    }
    chars(groups[2])
}

/// python `invalid_example_number`: an invalid but parseable number for the
/// region, made by shortening its fixed-line example number.
pub fn invalid_example_number(region_code: &str) -> Option<PhoneNumber> {
    const MIN_LENGTH_FOR_NSN: usize = 2;
    if !is_valid_region_code(region_code) {
        return None;
    }
    let metadata = metadata_for_region(&region_code.to_uppercase())?;
    let example = number_desc_by_type(metadata, PhoneNumberType::FixedLine)?.example_number?;
    let chars: Vec<char> = example.chars().collect();
    for len in (MIN_LENGTH_FOR_NSN..chars.len()).rev() {
        let number_to_try: String = chars[..len].iter().collect();
        if let Ok(numobj) = crate::parse::parse(&number_to_try, Some(region_code), false) {
            if !is_valid_number(&numobj) {
                return Some(numobj);
            }
        }
    }
    None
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

    /// The calling-code length shortcut in `is_valid_number` and
    /// `number_type` against python's definitions without it, for every
    /// calling code, national number lengths 1 to 18, a few digit patterns
    /// each, with and without Italian leading zeros.
    #[test]
    fn nsn_len_matches_nsn() {
        for value in [
            None,
            Some(0),
            Some(7),
            Some(10),
            Some(99),
            Some(6_502_530_000),
            Some(u64::MAX),
        ] {
            for (ilz, zeros) in [
                (None, None),
                (Some(false), Some(3)),
                (Some(true), None),
                (Some(true), Some(0)),
                (Some(true), Some(2)),
                (Some(true), Some(25)),
            ] {
                let n = PhoneNumber {
                    national_number: value,
                    italian_leading_zero: ilz,
                    number_of_leading_zeros: zeros,
                    ..PhoneNumber::default()
                };
                assert_eq!(nsn_len(&n), nsn(&n).len(), "{n:?}");
            }
        }
    }

    #[test]
    fn nsn_digits_match_to_string() {
        let mut values: Vec<u64> = (0..=1000).collect();
        let mut p = 1u64;
        while let Some(next) = p.checked_mul(10) {
            values.extend([p - 1, p, p + 1, next / 3]);
            p = next;
        }
        values.extend([u64::MAX, u64::MAX - 1, 6_502_530_000]);
        for value in values {
            let n = PhoneNumber {
                national_number: Some(value),
                ..PhoneNumber::default()
            };
            assert_eq!(&*nsn(&n), value.to_string(), "{value}");
        }
    }

    #[test]
    fn length_shortcut_matches_full_check() {
        let mut checked = 0;
        for cc in 0..1000u32 {
            if region_codes_for_country_code(cc).is_empty() {
                continue;
            }
            for len in 1..=18u32 {
                for lead in 1..=9u64 {
                    let rest = 10u64.pow(len - 1);
                    for value in [lead * rest, lead * rest + rest / 3, (lead + 1) * rest - 1] {
                        for zeros in [None, Some(1), Some(2)] {
                            let n = PhoneNumber {
                                country_code: Some(cc),
                                national_number: Some(value),
                                italian_leading_zero: zeros.map(|_| true),
                                number_of_leading_zeros: zeros,
                                ..PhoneNumber::default()
                            };
                            let region = region_code_for_number(&n);
                            assert_eq!(
                                is_valid_number(&n),
                                is_valid_number_for_region(&n, region),
                                "{n:?}"
                            );
                            let metadata =
                                metadata_for_region_or_calling_code_opt(n.country_code, region);
                            let expected = metadata.map_or(PhoneNumberType::Unknown, |m| {
                                number_type_helper(&nsn(&n), m)
                            });
                            assert_eq!(number_type(&n), expected, "{n:?}");
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert!(checked > 100_000, "{checked}");
    }

    #[test]
    fn calling_code_entries_match_region_metadata() {
        for cc in 0..1000u32 {
            for entry in region_codes_for_country_code(cc) {
                let Some(metadata) = metadata_for_region(entry.region) else {
                    assert_eq!(entry.leading_digits, None, "region {}", entry.region);
                    continue;
                };
                assert_eq!(
                    entry.leading_digits, metadata.leading_digits,
                    "calling code {cc}, region {}",
                    entry.region
                );
            }
        }
    }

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
    fn type_dfa_matches_per_pattern_checks() {
        // For every region (and non-geographic entity), the combined type
        // DFA's mask must equal the per-desc pattern checks, and the type
        // computed from it must equal `number_type_helper`. Candidates: each
        // example number of the region with its prefixes, one-digit
        // substitutions and one-digit extensions, plus random digit strings
        // of up to 17 digits.
        let mut rng = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        let mut regions: Vec<&'static RegionMetadata> =
            phonenumbers_rs_metadata::regions().to_vec();
        regions.extend(
            non_geo_calling_codes()
                .into_iter()
                .filter_map(crate::region_meta::metadata_for_nongeo_region),
        );
        let (mut built, mut checked, mut typed) = (0usize, 0usize, 0usize);
        for md in regions {
            if build_type_dfa(md).is_none() {
                continue;
            }
            built += 1;
            let descs = type_descs(md);
            let mut cands: Vec<String> = Vec::new();
            for ex in descs.iter().flatten().filter_map(|d| d.example_number) {
                for i in 0..=ex.len() {
                    cands.push(ex[..i].to_string());
                    for d in '0'..='9' {
                        let mut s = ex.to_string();
                        if i < ex.len() {
                            s.replace_range(i..=i, d.encode_utf8(&mut [0; 4]));
                        } else {
                            s.push(d);
                        }
                        cands.push(s);
                    }
                }
            }
            for _ in 0..500 {
                let len = 1 + (next() % 17) as usize;
                cands.push(
                    (0..len)
                        .map(|_| char::from(b'0' + (next() % 10) as u8))
                        .collect(),
                );
            }
            for nsn in &cands {
                let mask = type_mask(nsn, md).expect("digits, DFA built");
                for (slot, desc) in descs.iter().enumerate() {
                    assert_eq!(
                        mask & (1 << slot) != 0,
                        desc.is_some() && match_national_number(nsn, *desc, false),
                        "{} slot {slot} {nsn}",
                        md.id
                    );
                }
                let t = number_type_static(nsn, md);
                assert_eq!(t, number_type_helper(nsn, md), "{} {nsn}", md.id);
                typed += usize::from(t != PhoneNumberType::Unknown);
                checked += 1;
            }
        }
        assert!(built >= 240, "only {built} regions have a type DFA");
        assert!(typed > 10_000, "only {typed} candidates had a type");
        println!("type DFAs: {built} regions, {checked} numbers checked, {typed} with a type");
    }

    #[test]
    fn nsn_matches_string_construction() {
        for value in [
            None,
            Some(0u64),
            Some(7),
            Some(1_234_567_890),
            Some(u64::MAX),
        ] {
            for zeros in [None, Some(0u32), Some(1), Some(3), Some(10), Some(12)] {
                for italian in [None, Some(false), Some(true)] {
                    let n = PhoneNumber {
                        national_number: value,
                        number_of_leading_zeros: zeros,
                        italian_leading_zero: italian,
                        ..PhoneNumber::default()
                    };
                    let mut want = String::new();
                    if italian == Some(true) {
                        want.push_str(&"0".repeat(zeros.unwrap_or(1).min(10) as usize));
                    }
                    want.push_str(&value.unwrap_or(0).to_string());
                    assert_eq!(&*nsn(&n), want);
                    assert_eq!(national_significant_number(&n), want);
                }
            }
        }
    }

    #[test]
    fn country_code_regions_are_uppercase() {
        for cc in 1..1000 {
            for entry in region_codes_for_country_code(cc) {
                assert_eq!(entry.region, entry.region.to_uppercase(), "+{cc}");
            }
        }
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
        ext: inobj.extension.as_deref().filter(|e| !e.is_empty()),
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

fn parse_with_region(
    number: &str,
    region: Option<&str>,
) -> Result<PhoneNumber, crate::NumberParseException> {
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
    for region_code in phonenumbers_rs_metadata::supported_regions() {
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
