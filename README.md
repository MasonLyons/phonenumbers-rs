# phonenumbers-rs

A zero-copy, SIMD-accelerated Rust implementation of Google's libphonenumber
phone-number library, shipped to Python as a drop-in replacement for
[`phonenumbers`](https://github.com/daviddrysdale/python-phonenumbers)
(daviddrysdale/python-phonenumbers, libphonenumber **9.0.44**).

```python
import phonenumbers_rs as phonenumbers   # same API, same results

number = phonenumbers.parse("+390612345678", None)
phonenumbers.format_number(number, phonenumbers.PhoneNumberFormat.INTERNATIONAL)
```

`phonenumbers_rs.patch()` can also transparently replace an already-imported
`phonenumbers` module in-process (see `python/phonenumbers_rs/_patch.py`).

## Workspace layout

| Path | Contents |
| --- | --- |
| `crates/pn-metadata` | Static metadata: generated tables (`src/generated/`), memoised regex engine, runtime structs |
| `crates/pn-simd` | SIMD digit kernels (validation, scanning) with scalar fallbacks |
| `crates/pn-core` | The engine: parse / format / validate / match, mirroring python-phonenumbers behaviour |
| `crates/pn-py` | PyO3 bindings (`abi3-py310`), built into `phonenumbers_rs._native` by maturin |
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

## License

Apache-2.0 (same as libphonenumber and python-phonenumbers). Vendored
upstream data retains its original licenses and provenance notes under
`vendor/`.
