//! `parse` on phone-like text with any default region, then everything
//! downstream of a successful parse.
#![no_main]

#[path = "common.rs"]
mod common;

use arbitrary::{Arbitrary, Unstructured};
use common::{exercise, phoneish_text, Region};
use libfuzzer_sys::fuzz_target;
use phonenumbers_rs::format::{format_number, PhoneNumberFormat};
use phonenumbers_rs::{parse, short_number, validation};

fuzz_target!(|data: &[u8]| {
    let _ = run(&mut Unstructured::new(data));
});

fn run(u: &mut Unstructured) -> arbitrary::Result<()> {
    let region = Region::arbitrary(u)?.0;
    let keep_raw = bool::arbitrary(u)?;
    let text = if bool::arbitrary(u)? {
        phoneish_text(u, 64)?
    } else {
        String::arbitrary(u)?
    };
    if let Some(r) = region {
        // Matching the whole emergency number implies a prefix of it matches.
        if short_number::is_emergency_number(&text, r) {
            assert!(
                short_number::connects_to_emergency_number(&text, r),
                "{text:?} {r:?}"
            );
        }
    }
    let Ok(n) = parse(&text, region, keep_raw) else {
        return Ok(());
    };
    // A valid number's E.164 form parses back to a number that matches it.
    // Except when python's format_number returns the raw input instead,
    // which it does for a national number of 0 (e.g. "001-800-०००००००0" in
    // HK with keep_raw_input: +800, seven leading zeros, valid).
    let formats_as_raw_input =
        n.national_number == Some(0) && n.raw_input.as_deref().is_some_and(|r| !r.is_empty());
    if validation::is_valid_number(&n) && n.extension.is_none() && !formats_as_raw_input {
        let e164 = format_number(&n, PhoneNumberFormat::E164);
        let back = parse(&e164, None, false)
            .unwrap_or_else(|e| panic!("{e164:?} from {text:?} does not parse: {e:?}"));
        assert_eq!(
            (back.country_code, back.national_number),
            (n.country_code, n.national_number),
            "{text:?} -> {e164:?}"
        );
    }
    exercise(&n, u)
}
