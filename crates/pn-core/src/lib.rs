//! `pn-core` — the pure-Rust libphonenumber state machine.
//!
//! Mirrors `python-phonenumbers`' `phonenumberutil` behaviour exactly
//! (upstream libphonenumber 9.0.46): parsing, validation, type
//! classification, formatting, matching. Built on the static metadata tables
//! from [`phonenumbers_rs_metadata`] and the SIMD kernels from [`phonenumbers_rs_simd`].

pub mod as_you_type;
pub mod engine;
pub mod format;
pub mod geodata;
pub mod matcher;
pub mod matching;
pub mod normalize;
pub mod number;
pub mod parse;
pub mod region_meta;
pub mod short_number;
mod static_cache;
pub mod unicode;
pub mod validation;

pub use number::{CountryCodeSource, ErrorType, NumberParseException, PhoneNumber};
pub use parse::parse;

pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Compiles and runs the README's code examples as doctests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
