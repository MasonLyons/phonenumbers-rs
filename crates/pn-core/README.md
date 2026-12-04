# phonenumbers-rs

A Rust port of Google's [libphonenumber](https://github.com/google/libphonenumber)
(metadata **9.0.42**) that mirrors the behaviour of
[python-phonenumbers](https://github.com/daviddrysdale/python-phonenumbers):
parsing, validation, number-type classification, formatting, as-you-type
formatting, free-text matching, and geocoder / carrier / timezone lookups.

```rust
use phonenumbers_rs::format::{format_number, PhoneNumberFormat};
use phonenumbers_rs::validation::is_valid_number;

let number = phonenumbers_rs::parse("020 8366 1177", Some("GB"), false).unwrap();
assert!(is_valid_number(&number));
assert_eq!(format_number(&number, PhoneNumberFormat::E164), "+442083661177");
```

Behaviour is pinned against python-phonenumbers by recorded differential
vectors and property-based fuzzing; see the
[repository](https://github.com/MasonLyons/phonenumbers-rs) for details.
The Python package (`pip install phonenumbers-rs`) is built from this crate.

The API currently follows the python module layout (`parse`, `format`,
`validation`, `matcher`, `as_you_type`, `geodata`) and may change before 1.0.

Licensed under Apache-2.0, like libphonenumber.
