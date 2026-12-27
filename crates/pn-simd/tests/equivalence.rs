//! Differential equivalence tests: every dispatched (SIMD) kernel must
//! agree with its exact scalar reference on arbitrary inputs.

use phonenumbers_rs_simd::reference;
use phonenumbers_rs_simd::{
    all_ascii_digits, ascii_digits_to_u64, count_digits, digit_runs, extract_digits, lut_accepts,
};
use proptest::prelude::*;

fn digit_bytes_strategy<'a>() -> impl Strategy<Value = Vec<u8>> + 'a {
    prop::collection::vec(any::<u8>(), 0..80).prop_map(|v| {
        v.into_iter()
            .map(|b| {
                // Bias towards real digits and their boundaries ('/' ':' etc).
                match b % 8 {
                    0 => b'0' + b % 10,
                    1 => b'/',
                    2 => b':',
                    3 => b'9',
                    _ => b,
                }
            })
            .collect()
    })
}

proptest! {
    #[test]
    fn extract_digits_matches_reference(src in digit_bytes_strategy()) {
        let mut dst = vec![0u8; src.len()];
        let n = extract_digits(&src, &mut dst);
        let expect: Vec<u8> = src.iter().copied().filter(|b| b.is_ascii_digit()).collect();
        prop_assert_eq!(n, expect.len());
        prop_assert_eq!(&dst[..n], expect.as_slice());

        let n2 = reference::extract_digits(&src, &mut dst);
        prop_assert_eq!(n, n2);
        prop_assert_eq!(count_digits(&src), expect.len());
        prop_assert_eq!(all_ascii_digits(&src), src.iter().all(u8::is_ascii_digit));
    }

    #[test]
    fn ascii_digits_to_u64_matches_reference(src in digit_bytes_strategy()) {
        let got = ascii_digits_to_u64(&src);
        let expect = reference::ascii_digits_to_u64_ref(&src);
        prop_assert_eq!(got, expect);
    }

    #[test]
    fn lut_accepts_matches_reference(
        masks in prop::collection::vec(any::<u16>(), 0..24),
        digits in prop::collection::vec(any::<u8>(), 0..40),
    ) {
        let got = lut_accepts(&masks, &digits);
        let expect = reference::lut_accepts(&masks, &digits);
        prop_assert_eq!(got, expect);
    }

    #[test]
    fn lut_accepts_digits_only(
        masks in prop::collection::vec(any::<u16>(), 0..24),
        digits in prop::collection::vec(0u8..10, 0..40),
    ) {
        prop_assert_eq!(
            lut_accepts(&masks, &digits),
            reference::lut_accepts(&masks, &digits),
        );
    }

    #[test]
    fn digit_runs_matches_reference(src in digit_bytes_strategy()) {
        let mut got = Vec::new();
        digit_runs(&src, |s, e| {
            got.push((s, e));
            true
        });
        let mut expect = Vec::new();
        reference::digit_runs(&src, |s, e| {
            expect.push((s, e));
            true
        });
        prop_assert_eq!(&got, &expect);
        // Runs must be maximal and sorted.
        for ((_, e), (s2, _)) in got.iter().zip(got.iter().skip(1)) {
            prop_assert!(e < s2);
        }
    }

    #[test]
    fn digit_runs_early_stop(src in digit_bytes_strategy(), stop in 1usize..8) {
        let mut all = Vec::new();
        digit_runs(&src, |s, e| {
            all.push((s, e));
            true
        });
        let mut got = Vec::new();
        digit_runs(&src, |s, e| {
            got.push((s, e));
            got.len() < stop
        });
        let take = stop.min(all.len());
        prop_assert_eq!(&got, &all[..take]);
    }
}

#[test]
fn fold8_known_values() {
    assert_eq!(
        phonenumbers_rs_simd::reference::fold_u64(b"12345678"),
        12345678
    );
    assert_eq!(phonenumbers_rs_simd::reference::fold_u64(b"00000000"), 0);
    assert_eq!(
        phonenumbers_rs_simd::reference::fold_u64(b"99999999"),
        99999999
    );
    assert_eq!(
        phonenumbers_rs_simd::reference::fold_u64(b"1234567890123456789"),
        1234567890123456789
    );
    assert_eq!(
        ascii_digits_to_u64(b"1844674407370955161"),
        Some(1844674407370955161)
    );
    assert_eq!(ascii_digits_to_u64(b"18446744073709551615"), None); // 20 digits
    assert_eq!(ascii_digits_to_u64(b"0"), Some(0));
    assert_eq!(ascii_digits_to_u64(b""), None);
    assert_eq!(ascii_digits_to_u64(b"1a"), None);
}

#[test]
fn extract_digits_examples() {
    let src = b"+1 (555) 123-4567 ext 89";
    let mut dst = [0u8; 64];
    let n = extract_digits(src, &mut dst);
    assert_eq!(&dst[..n], b"1555123456789");
}

#[test]
fn lut_examples() {
    // Row 0 accepts digits 2..=9, row 1 only 5.
    let masks: Vec<u16> = vec![0b1111_1111_1100, 0b10_0000];
    assert!(lut_accepts(&masks, &[2, 5]));
    assert!(lut_accepts(&masks, &[9, 5, 1, 1])); // longer than depth: ok
    assert!(!lut_accepts(&masks, &[1, 5]));
    assert!(!lut_accepts(&masks, &[2, 4]));
    assert!(!lut_accepts(&masks, &[10, 5]));
}

#[test]
fn lut_deep_deterministic() {
    // Depth 16 with a fully accepting path AND a rejecting digit at every
    // position; exercises the AVX2 multi-lane path deterministically (this
    // catches shift-direction bugs proptests can mask with random data).
    let mut masks = vec![0u16; 16];
    let good: Vec<u8> = (0..16u8).map(|k| k % 10).collect();
    for (k, m) in masks.iter_mut().enumerate() {
        *m = 1 << good[k];
    }
    assert!(lut_accepts(&masks, &good));
    assert!(lut_accepts(&masks, &[good.as_slice(), &[7, 7, 7]].concat()));
    for bad_pos in 0..16 {
        let mut bad = good.clone();
        bad[bad_pos] = (good[bad_pos] + 1) % 10;
        assert!(!lut_accepts(&masks, &bad), "position {bad_pos} must reject");
    }
    // Mixed-density rows (multiple bits per row).
    let masks2: Vec<u16> = vec![
        0x000E, 0x03F0, 0x0C03, 0x5555, 0xAAAA, 0x0001, 0xFF00, 0x0F0F, 0xF0F0, 0x00C0,
    ];
    let d_ok: Vec<u8> = vec![1, 5, 0, 4, 5, 0, 9, 3, 7, 7];
    assert!(lut_accepts(&masks2, &d_ok));
    let mut d_bad = d_ok.clone();
    d_bad[3] = 5; // 0x5555 has bit 5 clear
    assert!(!lut_accepts(&masks2, &d_bad));
}

/// `all_ascii_digits` on every length up to past the short path, with each
/// byte value at each position of an otherwise all-digit string.
#[test]
fn all_ascii_digits_every_byte_at_every_position() {
    for len in 0..=40usize {
        let base: Vec<u8> = (0..len).map(|i| b'0' + (i % 10) as u8).collect();
        assert!(all_ascii_digits(&base), "{len}");
        for pos in 0..len {
            for b in 0..=255u8 {
                let mut s = base.clone();
                s[pos] = b;
                assert_eq!(
                    all_ascii_digits(&s),
                    b.is_ascii_digit(),
                    "len {len} pos {pos} byte {b:#x}"
                );
            }
        }
    }
}
