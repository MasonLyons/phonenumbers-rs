# phonenumbers-rs

A Rust implementation of Google's libphonenumber (metadata **9.0.44**), with a
Python package whose API and results match
[`phonenumbers`](https://github.com/daviddrysdale/python-phonenumbers)
for everything it implements.

```sh
pip install phonenumbers-rs
```

```python
import phonenumbers_rs as phonenumbers

number = phonenumbers.parse("+390612345678", None)
phonenumbers.format_number(number, phonenumbers.PhoneNumberFormat.INTERNATIONAL)
```

`phonenumbers_rs.patch()` makes a later `import phonenumbers` resolve to
`phonenumbers_rs` (`patch(force=True)` swaps out an already-imported
`phonenumbers` in place).

## Status

Implemented, with results checked against python-phonenumbers: parsing,
validation and number types, all formatting functions, `AsYouTypeFormatter`,
`PhoneNumberMatcher` / `find_numbers`, `is_number_match`, and the `geocoder`,
`carrier` and `timezone` modules. Parameter names match upstream, so keyword
calls work, and `PhoneNumber` pickles.

**Not implemented yet** — code using these needs the pure-Python package:

* the short-number API (`shortnumberinfo`: `is_valid_short_number`,
  `is_emergency_number`, `expected_cost`, …);
* `FrozenPhoneNumber`, `PhoneMetadata` / `PhoneNumberDesc` / `NumberFormat`
  objects and the raw metadata modules;
* `format_by_pattern`, `is_number_geographical`, `length_of_geographical_area_code`,
  `length_of_national_destination_code`, `invalid_example_number`,
  `supported_types_for_region`, `country_mobile_token`, and a few constants
  (`COUNTRY_CODE_TO_REGION_CODE`, `UNKNOWN_REGION`, …).

The `pn-simd` kernels and the per-pattern digit lookup tables are built and
tested but not yet wired into the engine's hot paths; current speedups come
from the Rust port itself.

## Workspace layout

| Path | Contents |
| --- | --- |
| `crates/pn-metadata` (crate `phonenumbers-rs-metadata`) | Static metadata: generated tables (`src/generated/`), memoised regex engine, runtime structs |
| `crates/pn-simd` (crate `phonenumbers-rs-simd`) | SIMD digit kernels (validation, scanning) with scalar fallbacks; not yet used by the engine |
| `crates/pn-core` (crate `phonenumbers-rs`) | The engine: parse / format / validate / match, mirroring python-phonenumbers behaviour |
| `crates/pn-py` (unpublished) | PyO3 bindings (`abi3-py310`), built into `phonenumbers_rs._native` by maturin |
| `xtask` | Metadata compiler: parses `vendor/libphonenumber` XML + prefix datasets into Rust source (`cargo run -p xtask -- sync-metadata`) |
| `tools/` | Parity checker (`check_vs_upstream.py`) and supplement generator (`gen_geo_supplement.py`) |
| `vendor/` | Pinned upstream inputs: libphonenumber v9.0.44 XML + geocoding/carrier/timezone data, python-phonenumbers sources, and the transifex-derived geo supplement |

## Building

Rust stable ≥ 1.88 (edition 2021). Python ≥ 3.10.

```sh
# regenerate metadata if vendor/ changed (must stay deterministic):
cargo run -p xtask -- sync-metadata
cargo run -p xtask -- verify-metadata   # fails if generated files drift

# Rust tests (includes LUT superset + generated-table smoke tests):
cargo test --workspace

# Python extension (into an activated venv):
maturin develop --release
python -c "import phonenumbers_rs; print(phonenumbers_rs.__version__)"
```

## Metadata & parity

All tables under `crates/pn-metadata/src/generated/` are machine-generated
from the vendored libphonenumber XML with the exact semantics of the
python-phonenumbers generator (including `\1`-style format references and
length handling). Parity with the upstream python data is enforced by:

```sh
python3 tools/gen_geo_supplement.py     # one-time; derives transifex-only geo entries
python3 tools/check_vs_upstream.py      # exits non-zero on any mismatch
```

The checker compares every region (main, testing, short, alternate formats),
the country-code maps, and the full geocoding (287k prefixes), carrier and
timezone prefix datasets against the vendored python-phonenumbers package —
currently **all checks pass**.

LUTs (per-pattern digit prefilters) are validated at build time against
`regex-automata` probe semantics; a pattern whose derived LUT cannot be
verified ships regex-only, so LUT results are always a sound superset.

On top of the table checks, behaviour is pinned by two differential suites
that run the vendored python-phonenumbers as ground truth:

* **Vector replay** (`tests/vectors/vectors.jsonl` → `cargo test -p pn-core`):
  5103 golden vectors covering parse (all fields + error codes), every
  format function, AS-you-type digit sequences, geocoder/carrier/timezone
  lookups and free-text `find_numbers` (spans, raw strings, E164 of each
  match) across all leniencies.
* **Hypothesis fuzzing** (`tests/python_difftest/test_parity.py`):
  random unicode/prose × 13 regions compared field-by-field against
  upstream — `PHONES_FUZZ_EXAMPLES=5000 pytest tests/python_difftest` is
  the release gate (green).

## Performance

`python3 benchmarks/run_bench.py` on this workspace's dev server (release
build; upstream `phonenumbers` loaded from `vendor/`):

| benchmark | python | native | speedup |
| --- | ---: | ---: | ---: |
| parse + validate + format (single call) | 55 µs | 19.6 µs | **2.8×** |
| `PhoneNumberMatcher` over ~10 KB blob | 3171 µs | 1284 µs | **2.5×** |
| `AsYouTypeFormatter` (10 digits) | 127 µs | 21.7 µs | **5.8×** |
| parse + validate 100 000 numbers | 4629 ms | 1692 ms | **2.7×** |
| cold import: time / RSS growth | 79 ms / 8.0 MB | 2.7 ms / 6.4 MB | **29× / 1.2×** |

## Releasing

`workspace.package.version` in `Cargo.toml` is the single version for all
three crates and the Python package. To release:

1. Bump `workspace.package.version` and the three `version = "=X.Y.Z"` pins
   under `[workspace.dependencies]`, then merge to `main`.
2. Tag and push: `git tag vX.Y.Z && git push origin vX.Y.Z`.

`.github/workflows/release.yml` checks the tag against the version, builds
abi3 wheels (manylinux/musllinux x86_64 + aarch64, macOS arm64 + x86_64,
Windows x64) and the sdist, runs the parity suite against every artifact, then
publishes to PyPI and crates.io with trusted publishing (no stored tokens).
Running the workflow manually (`workflow_dispatch`) does everything except
publish.

### One-time registry setup

* **PyPI:** add a pending trusted publisher for project `phonenumbers-rs`:
  owner `MasonLyons`, repository `phonenumbers-rs`, workflow `release.yml`,
  environment `pypi`.
* **crates.io:** trusted publishing only applies to crates that already
  exist, so publish 0.1.0 once by hand with an API token (in dependency order:
  `cargo publish -p phonenumbers-rs-simd`, then `-metadata`, then
  `phonenumbers-rs`). Then, for each of the three crates, add a trusted
  publisher (repository `MasonLyons/phonenumbers-rs`, workflow `release.yml`,
  environment `crates-io`) and revoke the token.
* **GitHub:** create the `pypi` and `crates-io` environments, restricted to
  `v*` tags (optionally with a required reviewer).

## License

Apache-2.0 (same as libphonenumber and python-phonenumbers). Vendored
upstream data retains its original licenses and provenance notes under
`vendor/`.
