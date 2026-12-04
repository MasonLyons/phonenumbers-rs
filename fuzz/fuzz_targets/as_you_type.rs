//! `AsYouTypeFormatter`: any sequence of characters, with positions
//! remembered at random, and clearing part way through.
#![no_main]

#[path = "common.rs"]
mod common;

use arbitrary::{Arbitrary, Unstructured};
use common::region_str;
use libfuzzer_sys::fuzz_target;
use phonenumbers_rs::as_you_type::AsYouTypeFormatter;

fuzz_target!(|data: &[u8]| {
    let _ = run(&mut Unstructured::new(data));
});

const KEYS: &[char] = &[
    '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '+', '-', ' ', '(', ')', '*', '#', '１', '٣',
    'A', 'x',
];

fn run(u: &mut Unstructured) -> arbitrary::Result<()> {
    let mut f = AsYouTypeFormatter::new(region_str(u)?);
    for _ in 0..u.int_in_range(0..=40u8)? {
        let c = if u.ratio(1, 6)? {
            char::arbitrary(u)?
        } else {
            *u.choose(KEYS)?
        };
        let remember = u.ratio(1, 4)?;
        let out = f.input_digit(c, remember);
        assert_eq!(out, f.get_current_output());
        std::hint::black_box(f.get_remembered_position());
        if u.ratio(1, 30)? {
            f.clear();
        }
    }
    Ok(())
}
