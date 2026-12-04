//! Every function that takes a `PhoneNumber`, on numbers with arbitrary
//! field values, as Python code can construct them directly.
#![no_main]

#[path = "common.rs"]
mod common;

use arbitrary::{Arbitrary, Unstructured};
use common::{exercise, phoneish_text};
use libfuzzer_sys::fuzz_target;
use phonenumbers_rs::{CountryCodeSource, PhoneNumber};

fuzz_target!(|data: &[u8]| {
    let _ = run(&mut Unstructured::new(data));
});

fn opt_text(u: &mut Unstructured) -> arbitrary::Result<Option<String>> {
    Ok(if bool::arbitrary(u)? {
        Some(phoneish_text(u, 24)?)
    } else {
        None
    })
}

fn run(u: &mut Unstructured) -> arbitrary::Result<()> {
    let n = PhoneNumber {
        // Mostly real calling codes, sometimes anything.
        country_code: if u.ratio(1, 8)? {
            Option::<u32>::arbitrary(u)?
        } else {
            Some(*u.choose(&[
                0, 1, 7, 33, 39, 44, 49, 54, 55, 61, 64, 81, 86, 91, 800, 870, 979, 999,
            ])?)
        },
        national_number: if u.ratio(1, 4)? {
            Option::<u64>::arbitrary(u)?
        } else {
            Some(u.int_in_range(0..=99_999_999_999u64)?)
        },
        extension: opt_text(u)?,
        italian_leading_zero: Option::<bool>::arbitrary(u)?,
        // Kept small: python itself builds a string of this many zeros.
        number_of_leading_zeros: Option::<u8>::arbitrary(u)?.map(u32::from),
        raw_input: opt_text(u)?,
        country_code_source: *u.choose(&[
            CountryCodeSource::Unspecified,
            CountryCodeSource::FromNumberWithPlusSign,
            CountryCodeSource::FromNumberWithIdd,
            CountryCodeSource::FromNumberWithoutPlusSign,
            CountryCodeSource::FromDefaultCountry,
        ])?,
        preferred_domestic_carrier_code: opt_text(u)?,
    };
    exercise(&n, u)
}
