//! Smoke tests over the generated metadata tables.
//!
//! The exhaustive equality gate against python-phonenumbers is
//! `tools/check_vs_upstream.py`; these tests just pin the wiring (indices,
//! LUTs, geo tables) so a bad regeneration fails `cargo test` immediately.

use phonenumbers_rs_metadata as pm;

#[test]
fn region_lookup_basics() {
    // Not pinned to a literal, so upstream syncs (tools/sync_upstream.sh)
    // don't have to edit tests; check_vs_upstream.py checks the region set.
    let vendored = include_str!("../../../vendor/libphonenumber/VERSION");
    assert_eq!(
        pm::METADATA_VERSION,
        vendored.trim().trim_start_matches('v')
    );
    assert!((200..=300).contains(&pm::supported_regions().len()));
    assert!(pm::supported_regions().contains(&"US"));
    // pn-core's `is_valid_region_code` binary-searches this list.
    assert!(pm::supported_regions().windows(2).all(|w| w[0] < w[1]));

    let us = pm::region_for("US").expect("US metadata");
    assert_eq!(us.country_code, 1);
    assert_eq!(us.international_prefix, Some("011"));
    assert_eq!(us.national_prefix, Some("1"));
    assert_eq!(us.general_desc.possible_length, &[10]);
    assert_eq!(us.general_desc.possible_length_local_only, &[7]);
    assert_eq!(us.fixed_line.expect("fixed").possible_length, &[10]);
    assert_eq!(
        us.fixed_line.expect("fixed").possible_length_local_only,
        &[7]
    );
    assert!(!us.number_format.is_empty());
    assert!(!us.intl_number_format.is_empty());

    // Python stores group references in `\1` form.
    for f in us.number_format.iter().chain(us.intl_number_format) {
        if let Some(fmt) = f.format {
            assert!(!fmt.contains('$'), "format {fmt:?} must use \\N refs");
        }
    }

    // Non-geographic entity 001 is keyed by country code string, e.g. 800.
    assert!(pm::region_for("800").is_some());
    assert_eq!(pm::country_code_for_region("800"), 800);

    assert!(pm::region_for("XX").is_none());
    assert_eq!(pm::default_region_for_country_code(39), Some("IT"));
}

#[test]
fn luts_are_prefilters() {
    let us = pm::region_for("US").expect("US metadata");
    let lut = us.general_desc.pattern_lut.expect("US general desc lut");
    let d = |s: &str| s.as_bytes().iter().map(|b| b - b'0').collect::<Vec<u8>>();
    // US general desc: [2-9]\d{9}|3\d{6} — first digit can never be 0 or 1.
    assert!(!lut.accepts(&d("0123456789")));
    assert!(!lut.accepts(&d("1123456789")));
    assert!(lut.accepts(&d("2123456789")));
    assert!(lut.accepts(&d("3123456")));
    // Beyond the LUT depth everything is permitted (regex decides).
    assert!(lut.accepts(&d("99999999999999")));
}

#[test]
fn regex_engine_matches_upstream_semantics() {
    assert!(pm::full_match("[2-9]\\d{9}", "2123456789").unwrap());
    assert!(!pm::full_match("[2-9]\\d{9}", "212345678").unwrap());
    assert!(pm::full_match("12(?:34)*56", "12343456").unwrap());
    // Substring matches must not count as full matches.
    assert!(!pm::full_match("\\d{3}", "12345").unwrap());
    assert!(!pm::full_match("[2-9]\\d{9}", "x2123456789y").unwrap());
    assert!(!pm::full_match("[2-9]\\d{9}", "21234567890").unwrap());
    assert!(!pm::full_match("12|1234", "1234 ").unwrap());
    assert!(pm::full_match("12|1234", "1234").unwrap());
    // Prefix-compatible with a possible continuation.
    assert!(pm::partial_match_anchored("[2-9]\\d{3}[2-9]\\d{3,4}", "2123").unwrap());
    assert!(pm::partial_match_anchored("[2-9]\\d{9}", "2").unwrap());
    assert!(pm::partial_match_anchored("[2-9]\\d{9}", "2123456789").unwrap());
    assert!(!pm::partial_match_anchored("[2-9]\\d{9}", "11").unwrap());
    assert!(!pm::partial_match_anchored("[2-9]\\d{3}[2-9]\\d{3,4}", "21231").unwrap());
    assert!(pm::full_match("(?![0-9])no-such-shape", "x").is_err());
}

#[test]
fn alt_and_short_and_maps() {
    // Country code 34 has alternate formats upstream (region_34 alt data).
    assert!(!pm::alt_formats(34).is_empty());
    assert!(pm::alt_formats(999_999).is_empty());

    let us_short = pm::short_region_for("US").expect("US short metadata");
    assert!(us_short.short_code.is_some());

    // Italy IDD codes.
    let it = pm::idds_by_country_code(39);
    assert!(it
        .iter()
        .any(|(region, idd)| *region == "IT" && idd.starts_with('0')));
}

#[test]
fn geo_tables_longest_prefix() {
    let en = pm::generated::geo::GEOCODING
        .languages
        .iter()
        .position(|l| *l == "en")
        .expect("en geo language") as u8;
    let d = |s: &str| s.as_bytes().iter().map(|b| b - b'0').collect::<Vec<u8>>();
    // 39 06 (Rome area) must resolve in the english table.
    let (lang, name) = pm::generated::geo::GEOCODING
        .lookup(&d("3906"), en)
        .expect("rome");
    assert_eq!(lang, en);
    assert!(!name.is_empty());

    let (lang2, _) = pm::generated::geo::CARRIER
        .lookup(&d("86133"), 0)
        .expect("cn carrier prefix");
    let _ = lang2;

    let zones = pm::generated::geo::TIMEZONES
        .lookup(&d("3906"))
        .expect("rome zones");
    let names: Vec<&str> = zones
        .iter()
        .map(|&i| pm::generated::geo::TIMEZONES.zone_names[i as usize])
        .collect();
    assert!(names.contains(&"Europe/Rome"), "{names:?}");
}

#[test]
fn testing_metadata_available() {
    let us = pm::testing_region_for("US").expect("US testing metadata");
    assert_eq!(us.general_desc.possible_length, &[10]);
    // testing data has example numbers with letters stripped etc.
    assert!(pm::testing_region_for("800").is_some());
}
