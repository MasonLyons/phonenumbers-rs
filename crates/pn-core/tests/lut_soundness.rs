//! The engine skips a regex check whenever a pattern's digit LUT rejects the
//! number, which is only correct if every LUT is a superset of its regex:
//!
//!     regex_fullmatch(pattern, digits)  ==>  lut.accepts(digits)
//!
//! xtask derives the LUTs constructively and spot-checks them on probes at
//! generation time; this test re-checks the property against the shipped
//! tables with the engine's own regex semantics, for every desc that has a
//! LUT (main and short-number metadata).

use phonenumbers_rs::engine;
use phonenumbers_rs_metadata::structs::{NumberDesc, RegionMetadata};

fn descs(md: &'static RegionMetadata) -> impl Iterator<Item = &'static NumberDesc> {
    [
        Some(md.general_desc),
        md.fixed_line,
        md.mobile,
        md.toll_free,
        md.premium_rate,
        md.shared_cost,
        md.personal_number,
        md.voip,
        md.pager,
        md.uan,
        md.voicemail,
        md.no_international_dialling,
        md.short_code,
        md.standard_rate,
        md.carrier_specific,
        md.sms_services,
    ]
    .into_iter()
    .flatten()
}

fn lut_accepts_str(desc: &NumberDesc, s: &str) -> bool {
    let lut = desc.pattern_lut.expect("caller checked");
    let digits: Vec<u8> = s.bytes().map(|b| b - b'0').collect();
    lut.accepts(&digits)
}

/// Small deterministic xorshift so the test needs no extra dependency.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn digits(&mut self, len: usize) -> String {
        (0..len)
            .map(|_| (b'0' + (self.next() % 10) as u8) as char)
            .collect()
    }
}

/// Candidate digit strings for one desc: the example number, every
/// single-digit substitution of it, all of its prefixes, and random strings
/// over the desc's possible lengths.
fn candidates(desc: &NumberDesc, rng: &mut Rng) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(ex) = desc.example_number {
        out.push(ex.to_string());
        for i in 0..ex.len() {
            for d in b'0'..=b'9' {
                let mut b = ex.as_bytes().to_vec();
                b[i] = d;
                out.push(String::from_utf8(b).expect("ascii"));
            }
            out.push(ex[..i].to_string());
        }
    }
    let lengths: Vec<usize> = if desc.possible_length.is_empty() {
        (1..=17).collect()
    } else {
        desc.possible_length.iter().map(|&l| l as usize).collect()
    };
    for &len in &lengths {
        for _ in 0..200 {
            out.push(rng.digits(len));
        }
    }
    out
}

fn check(regions: &[&'static RegionMetadata], label: &str) -> usize {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    let mut checked = 0usize;
    let mut violations = Vec::new();
    for md in regions {
        for desc in descs(md) {
            let (Some(pattern), Some(_)) = (desc.national_number_pattern, desc.pattern_lut) else {
                continue;
            };
            for s in candidates(desc, &mut rng) {
                if engine::fullmatch(pattern, &s, false) {
                    checked += 1;
                    if !lut_accepts_str(desc, &s) {
                        violations.push(format!("{label} {} /{pattern}/ {s}", md.id));
                    }
                }
            }
        }
    }
    assert!(
        violations.is_empty(),
        "LUT rejects regex matches:\n{}",
        violations.join("\n")
    );
    checked
}

#[test]
fn luts_are_supersets_of_their_patterns() {
    let main = check(phonenumbers_rs_metadata::regions(), "main");
    let short = check(phonenumbers_rs_metadata::short_regions(), "short");
    // Guard against the harness silently checking nothing.
    assert!(
        main > 10_000,
        "only {main} matching main-metadata strings checked"
    );
    assert!(
        short > 1_000,
        "only {short} matching short-metadata strings checked"
    );
}
