# phonenumbers-rs-simd

Small byte-level kernels used by
[`phonenumbers-rs`](https://crates.io/crates/phonenumbers-rs): ASCII digit
counting/extraction, digit-run scanning, digit-string to integer parsing, and
per-position digit lookup-table checks. AVX2 (x86_64, runtime-detected) and
NEON (aarch64) variants each have an exact scalar reference, and property
tests check that every variant agrees with it.

`phonenumbers-rs` uses these for its digit-table prefilter in validation,
digit normalisation, national-number parsing and the phone-number matcher's
digit-group splitting.

Licensed under Apache-2.0.
