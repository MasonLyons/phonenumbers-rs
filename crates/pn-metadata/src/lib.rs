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

/// Look up a region by ISO-3166 alpha-2 code (or "001" for non-geographic).
pub fn region_for(iso2: &str) -> Option<&'static RegionMetadata> {
    generated::regions::REGION_INDEX
        .get(iso2)
        .map(|&i| generated::regions::REGIONS[i as usize])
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
    match generated::maps::CC_TO_REGIONS.get(&cc) {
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
    generated::short::SHORT_REGION_INDEX
        .get(iso2)
        .map(|&i| generated::short::SHORT_REGIONS[i as usize])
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
