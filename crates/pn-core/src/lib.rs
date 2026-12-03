//! `pn-core` — the pure-Rust libphonenumber state machine.
//!
//! Implemented across milestone 3: parsing (`parse`, `parse_and_keep_raw_input`
//! semantics), validation (`is_valid_number`, `is_possible_number*`,
//! `get_number_type`), formatting (E164 / INTERNATIONAL / NATIONAL / RFC3966,
//! out-of-country, original format), `PhoneNumberMatcher`,
//! `AsYouTypeFormatter`, plus geocoder / carrier / timezone lookups backed by
//! [`pn_metadata`] tables.

pub fn crate_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
