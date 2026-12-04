//! `is_number_match` on two strings, and on a parsed number against a
//! string. Matching is symmetric for two strings.
#![no_main]

#[path = "common.rs"]
mod common;

use arbitrary::{Arbitrary, Unstructured};
use common::{phoneish_text, Region};
use libfuzzer_sys::fuzz_target;
use phonenumbers_rs::{parse, validation};

fuzz_target!(|data: &[u8]| {
    let _ = run(&mut Unstructured::new(data));
});

fn run(u: &mut Unstructured) -> arbitrary::Result<()> {
    let a = phoneish_text(u, 40)?;
    let b = phoneish_text(u, 40)?;
    let ab = validation::is_number_match_strs(&a, &b);
    let ba = validation::is_number_match_strs(&b, &a);
    assert_eq!(ab, ba, "{a:?} vs {b:?}");
    if let Ok(n) = parse(&a, Region::arbitrary(u)?.0, bool::arbitrary(u)?) {
        std::hint::black_box(validation::is_number_match_obj_str(&n, &b));
    }
    Ok(())
}
