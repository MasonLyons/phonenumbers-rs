# phonenumbers-rs-metadata

Compiled, static libphonenumber metadata (version **9.0.45**) used by
[`phonenumbers-rs`](https://crates.io/crates/phonenumbers-rs): per-region
number descriptions and formats, short-number and alternate-format data,
country-code maps, and geocoding / carrier / timezone prefix tables.

The tables under `src/generated/` are machine-generated from the vendored
upstream XML and prefix datasets by the repository's `xtask` tool and are not
meant to be edited by hand. You normally want `phonenumbers-rs`, not this
crate directly.

Licensed under Apache-2.0. The underlying data is from libphonenumber
(Apache-2.0).
