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
    if validation::is_valid_number(&n) && n.extension.is_none() {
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
