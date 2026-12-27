//! Deterministic workload used by the repository's `autoresearch.sh`.
//!
//! The primary metric is the median nanoseconds per number for parsing,
//! validation, and international formatting. Inputs and iteration counts are
//! fixed so each run performs the same work.

use std::hint::black_box;
use std::time::Instant;

use phonenumbers_rs::format::{format_number, PhoneNumberFormat};
use phonenumbers_rs::parse;
use phonenumbers_rs::validation::is_valid_number;

/// International numbers across a dozen regions.
const INTERNATIONAL: &[&str] = &[
    "+1 650-253-0000",
    "+44 20 7188 2707",
    "+49 30 123456",
    "+33 1 42 68 53 00",
    "+81 3 1234 5678",
    "+86 10 12345678",
    "+61 2 9374 4000",
    "+91 22 1234 5678",
    "+39 06 1234 5678",
    "+34 91 123 45 67",
    "+55 11 2345 6789",
    "+52 55 1234 5678",
];

/// National-format numbers with their default regions.
const NATIONAL: &[(&str, &str)] = &[
    ("(650) 253-0000", "US"),
    ("07911 123456", "GB"),
    ("0800 123 4567", "GB"),
    ("030 1234567", "DE"),
    ("0151 23456789", "DE"),
    ("06 12 34 56 78", "FR"),
    ("090-1234-5678", "JP"),
    ("0412 345 678", "AU"),
    ("98765 43210", "IN"),
    ("212 555 0000", "US"),
    ("1234", "US"),
    ("+44 1 2345", "GB"),
];

const ROUNDS: usize = 2_000;
const SAMPLES: usize = 5;

#[inline]
fn run_number(input: &str, region: Option<&str>, checksum: &mut u64) {
    let number = parse(black_box(input), region, false).expect("fixed input must parse");
    let valid = black_box(is_valid_number(black_box(&number)));
    let formatted = black_box(format_number(
        black_box(&number),
        PhoneNumberFormat::International,
    ));
    *checksum = checksum
        .wrapping_add(u64::from(valid))
        .wrapping_add(formatted.len() as u64);
}

fn run_workload(rounds: usize) -> u64 {
    let mut checksum = 0;
    for _ in 0..rounds {
        for &input in INTERNATIONAL {
            run_number(input, None, &mut checksum);
        }
        for &(input, region) in NATIONAL {
            run_number(input, Some(region), &mut checksum);
        }
    }
    checksum
}

fn main() {
    // Warm up regex and metadata caches before taking samples.
    black_box(run_workload(1));

    let numbers_per_round = (INTERNATIONAL.len() + NATIONAL.len()) as f64;
    let mut samples = [0.0; SAMPLES];
    for sample in &mut samples {
        let start = Instant::now();
        let checksum = run_workload(ROUNDS);
        let elapsed = start.elapsed();
        black_box(checksum);
        *sample = elapsed.as_secs_f64() * 1e9 / (ROUNDS as f64 * numbers_per_round);
    }
    samples.sort_by(|a, b| a.total_cmp(b));
    println!(
        "METRIC parse_validate_format_ns={:.3}",
        samples[SAMPLES / 2]
    );
}
