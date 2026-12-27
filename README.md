# phonenumbers-rs

[![PyPI](https://img.shields.io/pypi/v/phonenumbers-rs)](https://pypi.org/project/phonenumbers-rs/)
[![Python versions](https://img.shields.io/pypi/pyversions/phonenumbers-rs)](https://pypi.org/project/phonenumbers-rs/)
[![crates.io](https://img.shields.io/crates/v/phonenumbers-rs)](https://crates.io/crates/phonenumbers-rs)
[![CI](https://github.com/MasonLyons/phonenumbers-rs/actions/workflows/ci.yml/badge.svg)](https://github.com/MasonLyons/phonenumbers-rs/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue)](https://github.com/MasonLyons/phonenumbers-rs/blob/main/LICENSE)

A fast, drop-in replacement for the Python
[`phonenumbers`](https://github.com/daviddrysdale/python-phonenumbers)
package, written in Rust.

* **Same API, same answers.** Function names, arguments and results match
  `phonenumbers`, and every release is tested against it.
* **47–90× faster** at parsing, validating, formatting and finding numbers
  in text, and 27× faster at as-you-type formatting, on one core. Batch
  calls use every core.
* **Current data.** Built from Google's
  [libphonenumber](https://github.com/google/libphonenumber) metadata
  (version **9.0.44**), and kept up to date with upstream releases.
* **Usable from Rust** too, as the
  [`phonenumbers-rs`](https://crates.io/crates/phonenumbers-rs) crate.

## Installation

```sh
pip install phonenumbers-rs
```

Prebuilt wheels are available for CPython 3.10 and later on Linux (x86_64 and
aarch64, glibc and musl), macOS (Intel and Apple Silicon) and Windows
(x64). No Rust toolchain is needed.

## Quick start

Import it in place of `phonenumbers`:

```python
import phonenumbers_rs as phonenumbers

number = phonenumbers.parse("+44 20 7183 8750", None)

phonenumbers.is_valid_number(number)
# True
phonenumbers.number_type(number) == phonenumbers.PhoneNumberType.FIXED_LINE
# True
phonenumbers.format_number(number, phonenumbers.PhoneNumberFormat.E164)
# '+442071838750'
phonenumbers.format_number(number, phonenumbers.PhoneNumberFormat.INTERNATIONAL)
# '+44 20 7183 8750'
```

Numbers written in national format need a region:

```python
number = phonenumbers.parse("(650) 253-0000", "US")
phonenumbers.format_number(number, phonenumbers.PhoneNumberFormat.INTERNATIONAL)
# '+1 650-253-0000'
```

Invalid input raises `NumberParseException`, just as in `phonenumbers`.

### Finding numbers in text

```python
text = "Call us on 020 7183 8750, or +1 650-253-0000 from the US."
for match in phonenumbers.PhoneNumberMatcher(text, "GB"):
    print(match.raw_string, phonenumbers.format_number(match.number, phonenumbers.PhoneNumberFormat.E164))
# 020 7183 8750 +442071838750
# +1 650-253-0000 +16502530000
```

### Formatting as the user types

```python
formatter = phonenumbers.AsYouTypeFormatter("US")
for digit in "6502530000":
    result = formatter.input_digit(digit)
result
# '(650) 253-0000'
```

### Location and carrier

```python
from phonenumbers_rs import carrier, geocoder

geocoder.description_for_number(phonenumbers.parse("+44 20 7183 8750", None), "en")
# 'London'
carrier.name_for_number(phonenumbers.parse("+44 7400 123456", None), "en")
# 'Three'
```

The `timezone` module is available too.

### Batches

`parse_many`, `validate_many` and `format_many` handle a whole list in one
call. They don't hold the GIL, so other Python threads keep running, and
lists of 512 numbers or more are split across all CPU cores:

```python
numbers = ["+1 650-253-0000", "020 7183 8750", "12345"]

phonenumbers.validate_many(numbers, "GB")
# [True, True, False]
phonenumbers.format_many(numbers[:2], phonenumbers.PhoneNumberFormat.E164, "GB")
# ['+16502530000', '+442071838750']
```

`parse_many` returns `None` in place of numbers that fail to parse, rather
than raising. Results are always in the order of the input.

To use fewer cores, set `RAYON_NUM_THREADS` (for example
`RAYON_NUM_THREADS=4`) before the first batch call. Batches also work in
processes forked after one, such as gunicorn or `multiprocessing` workers.

## Using it with existing code

To speed up code (or a library) that does `import phonenumbers`, call
`patch()` before that import happens:

```python
import phonenumbers_rs
phonenumbers_rs.patch()

import phonenumbers        # now resolves to phonenumbers_rs
import phonenumbers.geocoder
```

If `phonenumbers` has already been imported, `patch(force=True)` replaces
its functions in place.

## Compatibility

Everything below behaves as it does in `phonenumbers`. Parameter names match
too, so keyword arguments work, and `PhoneNumber` objects can be pickled.

* `PhoneNumber` and `FrozenPhoneNumber` (immutable and hashable, so it can
  be a dict key or set member, with the same hash values as upstream);
* parsing, validation and number types;
* every formatting function;
* `AsYouTypeFormatter`;
* `PhoneNumberMatcher` and `find_numbers`, at every leniency;
* `is_number_match`;
* the `geocoder`, `carrier` and `timezone` modules;
* short numbers (`shortnumberinfo`: `is_emergency_number`,
  `connects_to_emergency_number`, `is_valid_short_number`, `expected_cost`,
  …);
* `format_by_pattern` (with upstream's `NumberFormat` objects or ours),
  `is_number_geographical`, `length_of_geographical_area_code`,
  `length_of_national_destination_code`, `invalid_example_number`,
  `supported_types_for_region`, `country_mobile_token` and the other
  `phonenumberutil` functions, and its constants such as
  `COUNTRY_CODE_TO_REGION_CODE` and `UNKNOWN_REGION`;
* the metadata objects (`PhoneMetadata`, `PhoneNumberDesc`, `NumberFormat`,
  with `PhoneMetadata.metadata_for_region()` and the other lookups) and the
  raw metadata modules (`data`, `shortdata`, and their `region_XX` and
  `alt_format_NN` submodules), built from the compiled data on first use.
  They are for reading: changing or registering metadata objects doesn't
  change any results. After `patch(force=True)`, `phonenumbers` keeps its
  own metadata objects and modules.

## Performance

Compared with `phonenumbers` (pure Python) on one core of an AMD EPYC 7601.
Figures are medians of three pinned runs; speedups use the median times, and
import shows the range:

| operation | `phonenumbers` | `phonenumbers-rs` | speedup |
| --- | ---: | ---: | ---: |
| parse + validate + format one number | 52.4 µs | 1.11 µs | **47.2×** |
| parse + validate 100,000 numbers (`validate_many`) | 4.17 s | 0.0474 s | **88.0×** |
| find all numbers in ~10 KB of text | 2.92 ms | 0.0324 ms | **89.9×** |
| as-you-type formatting, 10 digits | 120.3 µs | 4.53 µs | **26.6×** |
| import | 26.2–27.8 ms | 3.7–4.0 ms | **6.6–7.5×** |

To run the benchmarks yourself, see
[CONTRIBUTING.md](https://github.com/MasonLyons/phonenumbers-rs/blob/main/CONTRIBUTING.md#benchmarks).

## How correctness is checked

`phonenumbers-rs` is a port of libphonenumber that follows the behaviour of
`phonenumbers` exactly. Every change is tested against the real
`phonenumbers` package:

* **Metadata:** every table (all regions, country codes, and the full
  geocoding, carrier and timezone data) is compared entry by entry with the
  data in `phonenumbers`.
* **Recorded results:** about 5,000 inputs with the results `phonenumbers`
  gives for them, covering parsing (including error codes), every format,
  as-you-type input, location, carrier and timezone lookups, and finding
  numbers in text.
* **Fuzzing:** random input, including Unicode digits and mixed text, is fed
  to both packages across 13 region settings, and their results compared field by
  field.
* **Every example number:** each example number in the metadata is run
  through the short-number functions (along with near misses of it) and the
  area-code and number-type helpers in both packages, and results compared.
* **Crash fuzzing:** coverage-guided fuzzers (cargo-fuzz) drive parsing,
  formatting, validation, number matching and as-you-type input with
  arbitrary text and hand-built numbers, looking for panics and
  inconsistent results.

## Metadata updates

The phone number data comes from Google's libphonenumber, the same source
as `phonenumbers`. A weekly job checks for new upstream releases and opens a
pull request to update; it is merged once its checks pass, then released.

## Using it from Rust

```toml
[dependencies]
phonenumbers-rs = "0.1"
```

```rust
use phonenumbers_rs::format::{format_number, PhoneNumberFormat};
use phonenumbers_rs::validation::is_valid_number;

let number = phonenumbers_rs::parse("020 8366 1177", Some("GB"), false).unwrap();
assert!(is_valid_number(&number));
assert_eq!(format_number(&number, PhoneNumberFormat::E164), "+442083661177");
```

The Rust API follows the layout of the Python modules (`parse`, `format`,
`validation`, `matcher`, `as_you_type`, `geodata`), and may change before
1.0. Rust 1.88 or later is required.

## Contributing

Bug reports and pull requests are welcome. A result that differs from
`phonenumbers` is a bug: please
[open an issue](https://github.com/MasonLyons/phonenumbers-rs/issues) with
the input and both results.
[CONTRIBUTING.md](https://github.com/MasonLyons/phonenumbers-rs/blob/main/CONTRIBUTING.md)
covers building, testing, the metadata pipeline and releasing.

## License

Apache-2.0, the same as libphonenumber and `phonenumbers`.

Thanks to Google's [libphonenumber](https://github.com/google/libphonenumber)
for the data and the original implementation, and to David Drysdale's
[`phonenumbers`](https://github.com/daviddrysdale/python-phonenumbers), whose
behaviour this project follows.
