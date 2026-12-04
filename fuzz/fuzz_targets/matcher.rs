//! `PhoneNumberMatcher` over arbitrary text at every leniency. Each match
//! must be a real substring of the text, at the reported position.
#![no_main]

#[path = "common.rs"]
mod common;

use arbitrary::{Arbitrary, Unstructured};
use common::{exercise, leniency, phoneish_text, Region};
use libfuzzer_sys::fuzz_target;
use phonenumbers_rs::matcher::find_numbers;

fuzz_target!(|data: &[u8]| {
    let _ = run(&mut Unstructured::new(data));
});

fn run(u: &mut Unstructured) -> arbitrary::Result<()> {
    let region = Region::arbitrary(u)?.0;
    let leniency = leniency(u)?;
    let max_tries = i64::from(u.int_in_range(0..=200u8)?);
    let text = if bool::arbitrary(u)? {
        phoneish_text(u, 200)?
    } else {
        String::arbitrary(u)?
    };
    let chars: Vec<char> = text.chars().collect();
    let mut prev_end = 0;
    let matches = find_numbers(&text, region, leniency, max_tries, 0);
    for m in &matches {
        assert!(m.start >= prev_end, "overlapping matches in {text:?}");
        assert!(m.end() <= chars.len(), "match past end of {text:?}");
        let raw: String = chars[m.start..m.end()].iter().collect();
        assert_eq!(raw, m.raw_string, "in {text:?}");
        prev_end = m.end();
    }
    for m in &matches {
        exercise(&m.number, u)?;
    }
    Ok(())
}
