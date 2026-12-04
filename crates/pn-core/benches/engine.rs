//! Engine hot-path benchmarks.
//!
//!   cargo bench -p phonenumbers-rs --bench engine -- --save-baseline before
//!   cargo bench -p phonenumbers-rs --bench engine -- --baseline before
//!
//! Inputs mirror benchmarks/run_bench.py so the Rust and Python numbers can
//! be read side by side.

use std::hint::black_box;

use criterion::{criterion_group, criterion_main, BatchSize, Criterion, Throughput};
use phonenumbers_rs::as_you_type::AsYouTypeFormatter;
use phonenumbers_rs::format::{format_number, PhoneNumberFormat};
use phonenumbers_rs::matcher::{find_numbers, Leniency};
use phonenumbers_rs::normalize::normalize_digits_only;
use phonenumbers_rs::parse;
use phonenumbers_rs::validation::{is_valid_number, number_type};

/// International numbers across a dozen regions (same set as run_bench.py).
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

/// National-format numbers with a default region, including mobiles, toll
/// free, and invalid numbers (which exercise every type pattern).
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

fn blob() -> String {
    // Same construction as benchmarks/run_bench.py::make_blob.
    let words = "The quick brown fox jumps over the lazy dog while the company team reviews \
                 quarterly reports and the meeting notes from last week remain unfiled. ";
    let mut text = String::new();
    let mut n = 0usize;
    while text.len() < 10_000 {
        n += 1;
        text.push_str(words);
        if n.is_multiple_of(7) {
            text.push_str(INTERNATIONAL[n % INTERNATIONAL.len()]);
            text.push(' ');
        }
        if n.is_multiple_of(11) {
            text.push_str(&format!(
                "1-800-{} or 020 3481 13{}. ",
                5_000_000 + n,
                n % 100
            ));
        }
    }
    text
}

fn bench_parse(c: &mut Criterion) {
    let mut g = c.benchmark_group("parse");
    g.throughput(Throughput::Elements(INTERNATIONAL.len() as u64));
    g.bench_function("international", |b| {
        b.iter(|| {
            for s in INTERNATIONAL {
                black_box(parse(black_box(s), None, false).ok());
            }
        })
    });
    g.throughput(Throughput::Elements(NATIONAL.len() as u64));
    g.bench_function("national", |b| {
        b.iter(|| {
            for (s, r) in NATIONAL {
                black_box(parse(black_box(s), Some(r), false).ok());
            }
        })
    });
    g.finish();
}

fn parsed() -> Vec<phonenumbers_rs::PhoneNumber> {
    INTERNATIONAL
        .iter()
        .map(|s| parse(s, None, false).expect("bench input parses"))
        .chain(
            NATIONAL
                .iter()
                .filter_map(|(s, r)| parse(s, Some(r), false).ok()),
        )
        .collect()
}

fn bench_validate(c: &mut Criterion) {
    let nums = parsed();
    let mut g = c.benchmark_group("validate");
    g.throughput(Throughput::Elements(nums.len() as u64));
    g.bench_function("is_valid_number", |b| {
        b.iter(|| {
            for n in &nums {
                black_box(is_valid_number(black_box(n)));
            }
        })
    });
    g.bench_function("number_type", |b| {
        b.iter(|| {
            for n in &nums {
                black_box(number_type(black_box(n)));
            }
        })
    });
    g.finish();
}

fn bench_format(c: &mut Criterion) {
    let nums = parsed();
    let mut g = c.benchmark_group("format");
    g.throughput(Throughput::Elements(nums.len() as u64));
    g.bench_function("international", |b| {
        b.iter(|| {
            for n in &nums {
                black_box(format_number(
                    black_box(n),
                    PhoneNumberFormat::International,
                ));
            }
        })
    });
    g.finish();
}

/// Several threads validating at once, as when python threads run batch
/// calls with the GIL released. Measures contention on shared engine state.
fn bench_validate_threads(c: &mut Criterion) {
    const THREADS: usize = 8;
    const ROUNDS: usize = 200;
    let nums = parsed();
    let mut g = c.benchmark_group("validate_threads");
    g.throughput(Throughput::Elements((THREADS * ROUNDS * nums.len()) as u64));
    g.sample_size(20);
    g.bench_function("is_valid_number_8_threads", |b| {
        b.iter(|| {
            std::thread::scope(|s| {
                for _ in 0..THREADS {
                    s.spawn(|| {
                        for _ in 0..ROUNDS {
                            for n in &nums {
                                black_box(is_valid_number(black_box(n)));
                            }
                        }
                    });
                }
            })
        })
    });
    g.finish();
}

/// The python single-call benchmark: parse + is_valid_number + format.
fn bench_single_call(c: &mut Criterion) {
    c.bench_function("parse_validate_format", |b| {
        b.iter(|| {
            let n = parse(black_box(INTERNATIONAL[0]), Some("US"), false).expect("parses");
            black_box(is_valid_number(&n));
            black_box(format_number(&n, PhoneNumberFormat::International))
        })
    });
}

fn bench_matcher(c: &mut Criterion) {
    let text = blob();
    let mut g = c.benchmark_group("matcher");
    g.throughput(Throughput::Bytes(text.len() as u64));
    g.sample_size(30);
    g.bench_function("find_numbers_10k_blob", |b| {
        b.iter(|| {
            black_box(find_numbers(
                black_box(&text),
                Some("US"),
                Leniency::Valid,
                65535,
                1,
            ))
        })
    });
    // Strict grouping additionally splits every candidate into digit groups.
    g.bench_function("find_numbers_10k_blob_strict_grouping", |b| {
        b.iter(|| {
            black_box(find_numbers(
                black_box(&text),
                Some("US"),
                Leniency::StrictGrouping,
                65535,
                1,
            ))
        })
    });
    g.finish();
}

fn bench_as_you_type(c: &mut Criterion) {
    c.bench_function("as_you_type_10_digits", |b| {
        b.iter_batched(
            || AsYouTypeFormatter::new("US"),
            |mut f| {
                for ch in "6502530000".chars() {
                    black_box(f.input_digit(ch, false));
                }
            },
            BatchSize::SmallInput,
        )
    });
}

fn bench_normalize(c: &mut Criterion) {
    let mut g = c.benchmark_group("normalize_digits_only");
    g.bench_function("short_formatted", |b| {
        b.iter(|| {
            black_box(normalize_digits_only(
                black_box("+1 (650) 253-0000 ext. 1234"),
                false,
            ))
        })
    });
    let long = blob();
    g.throughput(Throughput::Bytes(long.len() as u64));
    g.bench_function("10k_blob", |b| {
        b.iter(|| black_box(normalize_digits_only(black_box(&long), false)))
    });
    g.finish();
}

criterion_group!(
    benches,
    bench_parse,
    bench_validate,
    bench_validate_threads,
    bench_format,
    bench_single_call,
    bench_matcher,
    bench_as_you_type,
    bench_normalize
);
criterion_main!(benches);
