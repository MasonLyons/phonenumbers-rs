//! Static metadata structures: the generated lookup tables and their accessors.
//!
//! The actual tables under [`generated`] are produced by `cargo run -p xtask
//! -- sync-metadata` from the vendored libphonenumber XML and prefix datasets
//! (see `vendor/libphonenumber`). Run `cargo run -p xtask -- verify-metadata`
//! to check that the checked-in generated files are up to date.

#[rustfmt::skip]
pub mod generated;
mod patterns;
pub mod structs;

pub use patterns::{full_match, partial_match_anchored, RegexError};
pub use structs::*;

/// libphonenumber metadata version this crate was compiled from.
pub const METADATA_VERSION: &str = generated::version::METADATA_VERSION;

/// All regions of the main metadata file, in upstream document order.
pub fn regions() -> &'static [&'static RegionMetadata] {
    generated::regions::REGIONS
}

// --- direct-indexed lookup tables ---------------------------------------------
//
// The generated `phf` maps hash every key with SipHash, which cost more than
// the rest of formatting a number. Their keys are two upper-case letters
// (regions) or calling codes below 1000, so each map gets a flat table,
// built from it on first use. Keys of any other shape go to the `phf` map,
// so every lookup gives the map's answer.

/// No entry.
const NONE: u16 = u16::MAX;

/// Slot of a two-upper-case-letter key in a 26 × 26 table.
#[inline]
fn letter_slot(key: &str) -> Option<usize> {
    match *key.as_bytes() {
        [a @ b'A'..=b'Z', b @ b'A'..=b'Z'] => {
            Some(usize::from(a - b'A') * 26 + usize::from(b - b'A'))
        }
        _ => None,
    }
}

/// The value of a canonical decimal key below 1000 (no leading zeros or
/// signs), as written in the generated maps for calling codes.
#[inline]
fn calling_code_key(key: &str) -> Option<u32> {
    match *key.as_bytes() {
        [a @ b'1'..=b'9'] => Some(u32::from(a - b'0')),
        [a @ b'1'..=b'9', b @ b'0'..=b'9'] => Some(u32::from(a - b'0') * 10 + u32::from(b - b'0')),
        [a @ b'1'..=b'9', b @ b'0'..=b'9', c @ b'0'..=b'9'] => {
            Some(u32::from(a - b'0') * 100 + u32::from(b - b'0') * 10 + u32::from(c - b'0'))
        }
        _ => None,
    }
}

/// A region-index `phf` map as flat tables: letter keys by [`letter_slot`],
/// calling-code keys by value.
struct RegionIndex {
    letters: [u16; 26 * 26],
    codes: [u16; 1000],
}

impl RegionIndex {
    fn build(map: &::phf::Map<&'static str, u16>) -> Self {
        let mut index = Self {
            letters: [NONE; 26 * 26],
            codes: [NONE; 1000],
        };
        for (&key, &i) in map.entries() {
            if let Some(slot) = letter_slot(key) {
                index.letters[slot] = i;
            } else if let Some(code) = calling_code_key(key) {
                index.codes[code as usize] = i;
            }
        }
        index
    }

    #[inline]
    fn get(&self, map: &::phf::Map<&'static str, u16>, key: &str) -> Option<u16> {
        let i = if let Some(slot) = letter_slot(key) {
            self.letters[slot]
        } else if let Some(code) = calling_code_key(key) {
            self.codes[code as usize]
        } else {
            return map.get(key).copied();
        };
        (i != NONE).then_some(i)
    }
}

fn region_index() -> &'static RegionIndex {
    static INDEX: std::sync::LazyLock<RegionIndex> =
        std::sync::LazyLock::new(|| RegionIndex::build(&generated::regions::REGION_INDEX));
    &INDEX
}

fn short_region_index() -> &'static RegionIndex {
    static INDEX: std::sync::LazyLock<RegionIndex> =
        std::sync::LazyLock::new(|| RegionIndex::build(&generated::short::SHORT_REGION_INDEX));
    &INDEX
}

/// [`generated::maps::CC_TO_REGIONS`] for calling codes below 1000, indexed
/// by code; an empty range means no entry.
fn cc_to_regions() -> &'static [(u32, u16); 1000] {
    static TABLE: std::sync::LazyLock<Box<[(u32, u16); 1000]>> = std::sync::LazyLock::new(|| {
        let mut table = Box::new([(0u32, 0u16); 1000]);
        for (&cc, &range) in generated::maps::CC_TO_REGIONS.entries() {
            if let Some(slot) = table.get_mut(cc as usize) {
                *slot = range;
            }
        }
        table
    });
    &TABLE
}

/// Look up a region by ISO-3166 alpha-2 code (or "001" for non-geographic).
pub fn region_for(iso2: &str) -> Option<&'static RegionMetadata> {
    region_index()
        .get(&generated::regions::REGION_INDEX, iso2)
        .map(|i| generated::regions::REGIONS[i as usize])
}

/// The metadata registered under a non-geographic calling code, as
/// `region_for(&country_code.to_string())` would find it.
pub fn region_for_calling_code(country_code: u32) -> Option<&'static RegionMetadata> {
    match region_index().codes.get(country_code as usize) {
        Some(&i) => (i != NONE).then(|| generated::regions::REGIONS[i as usize]),
        None => region_for(&country_code.to_string()),
    }
}

/// Testing-metadata region lookup (mirrors python `testdata`).
pub fn testing_region_for(iso2: &str) -> Option<&'static RegionMetadata> {
    generated::testing::TEST_REGION_INDEX
        .get(iso2)
        .map(|&i| generated::testing::TEST_REGIONS[i as usize])
}

/// Regions sharing a country calling code; the main country for the code
/// (if any) is first.
pub fn regions_by_country_code(cc: u32) -> &'static [CountryCodeEntry] {
    let range = match cc_to_regions().get(cc as usize) {
        Some(range) => Some(range),
        None => generated::maps::CC_TO_REGIONS.get(&cc),
    };
    match range {
        Some(&(start, len)) => {
            &generated::maps::CC_REGIONS[start as usize..start as usize + len as usize]
        }
        None => &[],
    }
}

/// Every country calling code in the main metadata, ascending.
pub fn country_codes() -> Vec<u32> {
    let mut codes: Vec<u32> = generated::maps::CC_TO_REGIONS.keys().copied().collect();
    codes.sort_unstable();
    codes
}

/// Alternate formats registered for a country calling code.
pub fn alt_formats(cc: u32) -> &'static [NumberFormat] {
    generated::alt::ALT_FORMATS
        .get(&cc)
        .map(|v| v.as_ref())
        .unwrap_or(&[])
}

/// Country calling codes that have alternate formats, ascending.
pub fn alt_format_country_codes() -> Vec<u32> {
    let mut codes: Vec<u32> = generated::alt::ALT_FORMATS.keys().copied().collect();
    codes.sort_unstable();
    codes
}

/// Short-number metadata for a region.
pub fn short_region_for(iso2: &str) -> Option<&'static RegionMetadata> {
    short_region_index()
        .get(&generated::short::SHORT_REGION_INDEX, iso2)
        .map(|i| generated::short::SHORT_REGIONS[i as usize])
}

/// Regions present in the short-number metadata.
pub fn short_regions() -> &'static [&'static RegionMetadata] {
    generated::short::SHORT_REGIONS
}

/// International dialling codes for a country code: pairs of (region, idd).
pub fn idds_by_country_code(cc: u32) -> &'static [(&'static str, &'static str)] {
    generated::maps::IDD_BY_CC
        .get(&cc)
        .map(|v| v.as_ref())
        .unwrap_or(&[])
}

/// Supported regions of the main metadata (sorted).
pub fn supported_regions() -> &'static [&'static str] {
    &generated::maps::SUPPORTED_REGIONS
}

/// Country calling code for a region, or 0 when unknown.
pub fn country_code_for_region(iso2: &str) -> u32 {
    match region_for(iso2) {
        Some(r) => r.country_code,
        None => 0,
    }
}

/// Main region for a country calling code, if any (python
/// `region_code_for_country_code` fallback picks the first).
pub fn default_region_for_country_code(cc: u32) -> Option<&'static str> {
    regions_by_country_code(cc).first().map(|e| e.region)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every key the flat tables answer for, and keys around them, give the
    /// `phf` map's answer.
    fn keys() -> Vec<String> {
        let mut keys = vec![
            String::new(),
            "001".into(),
            "0".into(),
            "1000".into(),
            "ZZ".into(),
        ];
        for a in ('A'..='Z').chain('a'..='z').chain(['0', '@', '[', 'É']) {
            keys.push(a.to_string());
            for b in ('A'..='Z').chain('a'..='z').chain(['0', '9', '`', '{']) {
                keys.push(format!("{a}{b}"));
                keys.push(format!("{a}{b}X"));
            }
        }
        for n in 0..1100 {
            keys.push(n.to_string());
            keys.push(format!("0{n}"));
            keys.push(format!("{n:03}"));
            keys.push(format!("+{n}"));
        }
        keys
    }

    #[test]
    fn region_tables_agree_with_phf() {
        let regions = |k: &str| {
            generated::regions::REGION_INDEX
                .get(k)
                .map(|&i| generated::regions::REGIONS[i as usize])
        };
        let short = |k: &str| {
            generated::short::SHORT_REGION_INDEX
                .get(k)
                .map(|&i| generated::short::SHORT_REGIONS[i as usize])
        };
        for key in keys() {
            assert!(
                region_for(&key).map(|r| r as *const _) == regions(&key).map(|r| r as *const _),
                "region_for({key:?})"
            );
            assert!(
                short_region_for(&key).map(|r| r as *const _) == short(&key).map(|r| r as *const _),
                "short_region_for({key:?})"
            );
        }
        for cc in 0..5000u32 {
            assert!(
                region_for_calling_code(cc).map(|r| r as *const _)
                    == regions(&cc.to_string()).map(|r| r as *const _),
                "region_for_calling_code({cc})"
            );
        }
    }

    #[test]
    fn calling_code_table_agrees_with_phf() {
        for cc in (0..5000u32).chain([u32::MAX, 1 << 20]) {
            let expected: &[CountryCodeEntry] = match generated::maps::CC_TO_REGIONS.get(&cc) {
                Some(&(start, len)) => {
                    &generated::maps::CC_REGIONS[start as usize..start as usize + len as usize]
                }
                None => &[],
            };
            assert!(
                std::ptr::eq(regions_by_country_code(cc), expected)
                    || (regions_by_country_code(cc).is_empty() && expected.is_empty()),
                "regions_by_country_code({cc})"
            );
        }
    }
}
