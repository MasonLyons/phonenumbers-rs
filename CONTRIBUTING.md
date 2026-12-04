# Contributing to phonenumbers-rs

The goal is simple to state: for everything it implements, `phonenumbers-rs`
must give exactly the results python-phonenumbers gives, only faster. Most of
the tooling here exists to check that.

## Repository layout

| Path | Contents |
| --- | --- |
| `crates/pn-core` (crate `phonenumbers-rs`) | The engine: parse, format, validate, match and as-you-type, following python-phonenumbers |
| `crates/pn-metadata` (crate `phonenumbers-rs-metadata`) | Static metadata: generated tables (`src/generated/`) and their runtime structs |
| `crates/pn-simd` (crate `phonenumbers-rs-simd`) | SIMD digit kernels (digit tables, extraction, run scanning, integer parsing) with scalar fallbacks |
| `crates/pn-py` (unpublished) | PyO3 bindings (`abi3-py310`), built into `phonenumbers_rs._native` by maturin |
| `python/phonenumbers_rs` | The Python package: re-exports, `geocoder`/`carrier`/`timezone` modules, `patch()`, type stubs |
| `xtask` | Metadata compiler: turns the vendored libphonenumber XML and prefix data into Rust source |
| `tools/` | Upstream sync script, parity checker, data generators, benchmark comparison |
| `tests/` | Recorded vectors (`vectors/`) and the differential fuzz suite (`python_difftest/`) |
| `fuzz/` | cargo-fuzz targets (a separate crate, built with nightly) |
| `benchmarks/` | Python benchmark against python-phonenumbers |
| `vendor/` | Pinned upstream inputs: libphonenumber XML and geocoding/carrier/timezone data, python-phonenumbers sources, and the transifex-derived geo supplement |

## Building

You need Rust 1.88 or later and Python 3.10 or later.

```sh
# Rust tests
cargo test --workspace

# The Python extension, into an activated virtualenv
pip install maturin
maturin develop --release
python -c "import phonenumbers_rs; print(phonenumbers_rs.__version__)"
```

## Tests

CI runs all of the following on every pull request, and the release workflow
runs the Python suite against every built wheel.

* **Rust tests** (`cargo test --workspace`). These include the recorded
  vectors in `tests/vectors/vectors.jsonl`: inputs with the results
  python-phonenumbers gives for parsing (including error codes), every
  format, as-you-type input, geocoder/carrier/timezone lookups and
  `find_numbers` at every leniency. They also include tests that check each
  fast path (digit DFAs, digit-group formatting, lookup tables, parse
  prechecks) against the regex it replaces.
* **Python tests** (`pytest`), including the differential fuzz suite in
  `tests/python_difftest`. It runs the vendored python-phonenumbers as ground
  truth and compares results field by field on random input across 13 region
  settings. `PHONES_FUZZ_EXAMPLES` sets the number of examples (default
  3000); use at least 5000 before a release:

  ```sh
  pip install pytest hypothesis .
  PHONES_FUZZ_EXAMPLES=5000 pytest tests/python_difftest
  ```

* **Coverage-guided fuzzing** (`fuzz/`, with
  [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz)). The targets feed
  arbitrary input to the Rust engine and fail on any panic, overflow or
  sanitizer error, and on broken invariants:

  | target | what it checks |
  | --- | --- |
  | `parse` | `parse` with any region, then every function on the result; a valid number's E.164 form parses back to it |
  | `phone_number` | every function taking a `PhoneNumber`, on numbers with arbitrary fields, as Python code can build them |
  | `matcher` | `find_numbers` at every leniency; each match is the text at its reported position, and matches don't overlap |
  | `as_you_type` | `AsYouTypeFormatter` on any key sequence, with remembered positions and clears |
  | `number_match` | `is_number_match` on two strings gives the same result both ways round |

  CI runs each target for 60 seconds on every pull request, and the weekly
  `Fuzz` workflow for 20 minutes, keeping its corpus between runs. To run
  one locally (nightly Rust needed):

  ```sh
  rustup toolchain install nightly --profile minimal
  cargo install cargo-fuzz
  cd fuzz
  cargo +nightly fuzz run parse -- -max_total_time=600 -max_len=512
  ```

  A crash is saved under `fuzz/artifacts/<target>/`; replay it with
  `cargo +nightly fuzz run <target> <file>`. Add a regression test for the
  input before fixing it.
* **Lints:** `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`
  and `cargo doc`.

To regenerate the recorded vectors after an intentional change (for example
a metadata update), run
`python3 tools/difftest/gen_vectors.py --out tests/vectors/vectors.jsonl`.

## Metadata

Everything under `crates/pn-metadata/src/generated/` is generated from the
vendored libphonenumber XML, with the same semantics as the
python-phonenumbers generator. Don't edit it by hand.

```sh
cargo run -p xtask -- sync-metadata     # regenerate from vendor/
cargo run -p xtask -- verify-metadata   # fail if the generated files are stale

cargo run -p xtask -- dump-metadata
python3 tools/check_vs_upstream.py      # exit non-zero on any difference
```

`check_vs_upstream.py` compares every region (main, testing, short and
alternate formats), the country-code maps, and the full geocoding, carrier
and timezone data with the vendored python-phonenumbers. Generation must stay
deterministic; CI fails on any drift.

### Updating to a new upstream release

```sh
tools/sync_upstream.sh 9.0.45
```

This vendors libphonenumber and python-phonenumbers at tag `v9.0.45`, then
regenerates the geo supplements, the generated tables and the recorded
vectors, and updates the version in the READMEs and crate docs.

The **Metadata sync** workflow does this every Monday. When both upstreams
have tagged a release newer than `vendor/libphonenumber/VERSION`, it opens a
pull request. A version is only used once python-phonenumbers has tagged it
too, usually a few days after libphonenumber, because parity is checked
against its data. You can also run it by hand from the Actions tab,
optionally for a specific version.

GitHub holds CI on pull requests opened by `github-actions[bot]` until a
maintainer approves it: use **Approve workflows to run** on the sync pull
request. Merging it does not publish anything; release as usual.

## Benchmarks

**Python, against python-phonenumbers:**

```sh
maturin develop --release
taskset -c 0 python benchmarks/run_bench.py
```

**Rust engine:** `cargo bench -p phonenumbers-rs --bench engine`. To compare
a change, save a baseline before and after it:

```sh
cargo bench -p phonenumbers-rs --bench engine -- --save-baseline before
# ...change code...
cargo bench -p phonenumbers-rs --bench engine -- --save-baseline after
python3 tools/bench_compare.py before after
```

`bench_compare.py` reads `$CRITERION_HOME` (default `target/criterion`).

Small differences are easy to misread. Pin the benchmark to fixed cores
(`taskset`), and alternate several rounds between the old and new code
rather than running each once; a git worktree of `main` makes that easy.
Compare `main` against itself first to learn the host's noise level (about
±6% on the machine used so far). Report only differences that hold in every
round.

[docs/performance-notes.md](docs/performance-notes.md) records what each
optimisation pass changed and measured.

## Releasing

`workspace.package.version` in `Cargo.toml` is the single version for all
three crates and the Python package.

1. Bump `workspace.package.version` and the three `version = "=X.Y.Z"` pins
   under `[workspace.dependencies]`, and merge that to `main`.
2. Tag the merge commit and push the tag:
   `git tag -a vX.Y.Z -m vX.Y.Z && git push origin vX.Y.Z`.

`.github/workflows/release.yml` checks the tag against the version, builds
abi3 wheels (manylinux and musllinux x86_64 and aarch64, macOS arm64 and
x86_64, Windows x64) and the sdist, runs the parity suite against every
artifact, then publishes to PyPI and crates.io with trusted publishing (no
stored tokens). Running the workflow by hand (`workflow_dispatch`) does
everything except publish.

### Registry setup

This is already done; it's recorded here in case it has to be redone.

* **PyPI:** a trusted publisher for project `phonenumbers-rs`: owner
  `MasonLyons`, repository `phonenumbers-rs`, workflow `release.yml`,
  environment `pypi`.
* **crates.io:** trusted publishing only applies to crates that already
  exist, so the first version was published by hand with an API token, in
  dependency order (`phonenumbers-rs-simd`, then `phonenumbers-rs-metadata`,
  then `phonenumbers-rs`). Each crate then got a trusted publisher
  (repository `MasonLyons/phonenumbers-rs`, workflow `release.yml`,
  environment `crates-io`), and the token was revoked.
* **GitHub:** the `pypi` and `crates-io` environments, restricted to `v*`
  tags.
