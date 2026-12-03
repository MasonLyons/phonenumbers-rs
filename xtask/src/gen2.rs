//! Generation of the map tables (country-code indices, IDD map, supported
//! regions), alternate-format tables and the version marker.

use std::collections::BTreeMap;

use crate::gen::{gen_regions_module, rs_str, GENERATED_HEADER};
use crate::model::{AltFormatsFile, RegionMetadata};

/// country calling code -> regions (main country first), preserving upstream
/// ordering (python `_COUNTRY_CODE_TO_REGION_CODE`).
pub fn build_cc_map(regions: &[RegionMetadata]) -> BTreeMap<u32, Vec<&RegionMetadata>> {
    let mut map: BTreeMap<u32, Vec<&RegionMetadata>> = BTreeMap::new();
    for r in regions {
        let cc = match r.country_code {
            Some(cc) => cc,
            None => continue,
        };
        let list = map.entry(cc).or_default();
        if r.main_country_for_code {
            list.insert(0, r);
        } else {
            list.push(r);
        }
    }
    map
}

pub fn gen_maps_module(regions: &[RegionMetadata]) -> String {
    let cc_map = build_cc_map(regions);
    let mut out = String::from(GENERATED_HEADER);
    out.push_str("#![allow(dead_code, clippy::all)]\n//! Generated country-code and IDD maps.\n\n");

    // CC_REGIONS flat table + ranges.
    let mut flat: Vec<String> = Vec::new();
    let mut ranges: Vec<String> = Vec::new();
    let mut idx = 0usize;
    for (cc, list) in &cc_map {
        ranges.push(format!("    {cc}u32 => ({idx}u32, {}u16),", list.len()));
        for r in list {
            flat.push(format!(
                "    crate::structs::CountryCodeEntry {{ region: {}, leading_digits: {}, main: {} }},",
                rs_str(&r.id),
                match &r.leading_digits {
                    Some(ld) => format!("Some({})", rs_str(ld)),
                    None => "None".to_string(),
                },
                r.main_country_for_code
            ));
            idx += 1;
        }
    }
    out.push_str(&format!(
        "pub static CC_REGIONS: [crate::structs::CountryCodeEntry; {}] = [\n{}\n];\npub static CC_TO_REGIONS: ::phf::Map<u32, (u32, u16)> = ::phf::phf_map! {{\n{}\n}};\n",
        flat.len(),
        flat.join("\n"),
        ranges.join("\n")
    ));

    // IDD map: country code -> [(region, idd)] over regions with a country
    // code and an international prefix.
    let mut idd: BTreeMap<u32, Vec<(&str, &str)>> = BTreeMap::new();
    for r in regions {
        if let (Some(cc), Some(prefix)) = (r.country_code, r.international_prefix.as_deref()) {
            if r.id.is_empty() {
                continue;
            }
            let list = idd.entry(cc).or_default();
            let pair = (r.id.as_str(), prefix);
            if !list.contains(&pair) {
                list.push(pair);
            }
        }
    }
    let idd_entries: Vec<String> = idd
        .iter()
        .map(|(cc, pairs)| {
            let inner: Vec<String> = pairs
                .iter()
                .map(|(rg, p)| format!("({}, {})", rs_str(rg), rs_str(p)))
                .collect();
            format!("    {cc}u32 => &[{}],", inner.join(", "))
        })
        .collect();
    out.push_str(&format!(
        "pub static IDD_BY_CC: ::phf::Map<u32, &[(&'static str, &'static str)]> = ::phf::phf_map! {{\n{}\n}};\n",
        idd_entries.join("\n")
    ));

    // Supported regions: python computes this from the cc map and removes
    // the non-geographic "001" pseudo-region.
    let mut supported: Vec<&str> = regions
        .iter()
        .map(|r| r.id.as_str())
        .filter(|id| *id != "001")
        .collect();
    supported.sort_unstable();
    supported.dedup();
    out.push_str(&format!(
        "\npub static SUPPORTED_REGIONS: [&str; {}] = [{}];\n",
        supported.len(),
        supported
            .iter()
            .map(|r| rs_str(r))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out
}

pub fn gen_alt_module(alt: &AltFormatsFile) -> String {
    let mut out = String::from(GENERATED_HEADER);
    out.push_str("#![allow(dead_code, clippy::all)]\n//! Generated alternate-format tables.\n\n");
    let mut interner = crate::gen::Interner::new();
    // Merge by country code in document order (python alt_format_XX).
    let mut merged: BTreeMap<u32, Vec<crate::model::NumberFormat>> = BTreeMap::new();
    for (cc, fmts) in &alt.entries {
        merged.entry(*cc).or_default().extend(fmts.iter().cloned());
    }
    let mut per_cc: Vec<String> = Vec::new();
    let mut keys: Vec<String> = Vec::new();
    for (cc, fmts) in &merged {
        let slice = interner.intern_format_slice_public(fmts, &format!("ALT_F_{cc}"));
        per_cc.push(format!("    {cc}u32 => {slice},"));
        keys.push(cc.to_string());
    }
    out.push_str(&interner.into_body());
    out.push_str(&format!(
        "pub static ALT_FORMATS: ::phf::Map<u32, &[crate::structs::NumberFormat]> = ::phf::phf_map! {{\n{}\n}};\n",
        per_cc.join("\n")
    ));
    let _ = keys;
    out
}

pub fn gen_testing_module(test_regions: &[RegionMetadata]) -> (String, usize) {
    gen_regions_module(
        test_regions,
        "TEST_REGIONS",
        "TEST_REGION_INDEX",
        "testing metadata",
    )
}

pub fn gen_short_module(short_regions: &[RegionMetadata]) -> (String, usize) {
    gen_regions_module(
        short_regions,
        "SHORT_REGIONS",
        "SHORT_REGION_INDEX",
        "short-number metadata",
    )
}

pub fn gen_version_module(version: &str) -> String {
    format!(
        "{GENERATED_HEADER}#![allow(dead_code, clippy::all)]\n/// libphonenumber version of the vendored metadata.\npub const METADATA_VERSION: &str = {};\n",
        rs_str(version)
    )
}
