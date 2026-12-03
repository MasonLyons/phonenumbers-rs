# `phonenumbers-rs`: High-Performance Rust/PyO3 Drop-In for Python `phonenumbers`

## 1. Project Goals & Non-Negotiables
1. **100% Behavioral Parity:** Pass the upstream `daviddrysdale/python-phonenumbers` unit test suite (`tests/`) and `django-phonenumber-field` integration tests without modification.
2. **Zero-Copy Static Metadata:** Compile Google's canonical `PhoneNumberMetadata.xml` (plus `geocoding`, `carrier`, and `timezone` prefix maps) at build time into compact static lookup structures / FSTs embedded in the binary—eliminating per-worker Python heap RAM bloat (~20–50 MB saved per worker).
3. **SIMD-Accelerated Hot Paths:** Exploit single-register SIMD (`u8x16` / `u8x32`) for ASCII digit compaction, integer conversion, free-text candidate scanning (`PhoneNumberMatcher`), and nibble-LUT prefix validation.
4. **Automated Upstream Sync:** Provide an `xtask` / `build.rs` pipeline that pulls Google `libphonenumber` metadata tags directly so updates require zero manual table edits.

---

## 2. Workspace Topology

```text
phonenumbers-rs/
├── Cargo.toml                  # Workspace definition (MSRV 1.88+, release LTO="fat", codegen-units=1)
├── pyproject.toml              # maturin build config (bindings = "pyo3", abi3-py310)
├── ARCHITECTURE.md             # This specification
├── AGENT_PROMPT.md             # Implementation prompt for autonomous coding agents
├── xtask/                      # Metadata sync & codegen CLI (parses libphonenumber XML/text data)
├── crates/
│   ├── pn-metadata/            # Compiled static metadata, FST prefix maps, & nibble-LUT validators
│   ├── pn-simd/                # SIMD kernels (AVX2 / NEON + scalar fallback) for normalization & scanning
│   ├── pn-core/                # Pure-Rust libphonenumber engine (parse, validate, format, matcher, as-you-type)
│   └── pn-py/                  # PyO3 bindings mirroring exact `phonenumbers` Python API + batch APIs
├── python/
│   └── phonenumbers_rs/        # Python package wrapper, `.pyi` type stubs, and `patch()` monkey-patcher
├── tests/
│   ├── upstream_parity/        # Vendored python-phonenumbers test suite
│   ├── differential/           # Hypothesis property-based fuzzing vs upstream `phonenumbers`
│   └── django_integration/     # `django-phonenumber-field` test runner
└── benchmarks/
    ├── bench_throughput.py     # pytest-benchmark suite (parse, validate, format, PhoneNumberMatcher, batch)
    └── bench_memory_rss.py     # Multi-worker Gunicorn RSS & cold-import latency benchmark
```

---

## 3. Core Technical Architecture

### A. Build-Time Metadata Compiler (`xtask` + `pn-metadata`)
* **Input:** Google `libphonenumber` resources (`PhoneNumberMetadata.xml`, `PhoneNumberAlternateFormats.xml`, `ShortNumberMetadata.xml`, plus `geocoding/`, `carrier/`, `timezones/` prefix files).
* **Compilation Output:**
  * Perfect hash maps (`phf`) mapping `region_code` (`"GB"`, `"US"`) and `calling_code` (`44`, `1`) to `RegionMetadata`.
  * **Prefix-Length Nibble LUTs:** Compile shallow digit-prefix patterns in `PhoneNumberDesc` (`national_number_pattern`, `possible_lengths`) into 16-byte SIMD nibble lookup tables (`[u16; 16]` bitmasks per digit position) for O(1) branchless validation, falling back to `regex-automata` (`dfa::dense` or `meta::Regex`) only for complex variable-length alternations.
  * **Extended Geodata (`geocoder`, `carrier`, `timezone`):** Compile longest-prefix-match tables into `fst` (Finite State Transducers) or sorted packed prefix arrays (`&[(u64, u32)]` with binary search) stored in `.rodata` so OS page cache shares them across all worker processes.

### B. SIMD Kernels (`pn-simd`)
Implement safe runtime-dispatched kernels (`std::arch` AVX2 / NEON + verified scalar fallback):
1. **Single-Register Digit Compaction (`extract_digits_simd`):**
   * Fast-path strings `<= 32` bytes in a single `u8x32` load.
   * Detect non-ASCII bytes via high-bit mask (`movemask`); if non-ASCII exists, fall back to Unicode digit/punctuation normalization (`\u{FF10}` fullwidth digits, etc.).
   * Compute digit bitmask (`'0'..='9'`), compact digits to front of register via BMI2 `_pext_u64` (x86_64) or 256-entry `vqtbl1q_u8` / `_mm_shuffle_epi8` shuffle LUT (ARM64/SSSE3), and parse up to 16 digits into `u64` via parallel multiply-add (`maddubs`/`madd`).
2. **Vectorized Text Candidate Scanner (`scan_candidates_simd`):**
   * Used by `PhoneNumberMatcher` to scan multi-KB prose blocks.
   * Classify 32 bytes at a time using `vpshufb`/`vqtbl1q_u8` nibble LUTs into bitmasks (`DIGIT`, `LEAD_CHAR`, `SEPARATOR`, `NON_ASCII`), skipping non-digit prose windows using `trailing_zeros()` before invoking the candidate parser.
3. **Nibble-LUT Pattern Matcher (`match_nibble_lut`):**
   * Validate normalized digit vectors against compiled `PhoneNumberDesc` prefix masks in 3 SIMD instructions without invoking a regex state machine.

### C. Python API Surface (`pn-py` & `python/phonenumbers_rs`)
Match the exact signatures, types, exceptions, and attributes of `phonenumbers`:
* **Core types:** `PhoneNumber` (`country_code`, `national_number`, `extension`, `italian_leading_zero`, `number_of_leading_zeros`, `country_code_source`, `preferred_domestic_carrier_code`, `__eq__`, `__hash__`, `__repr__`, `__str__`, `MergeFrom`, `Clear`), `PhoneNumberFormat` (`E164`, `INTERNATIONAL`, `NATIONAL`, `RFC3966`), `PhoneNumberType`, `ValidationResult`, `CountryCodeSource`, `NumberParseException` (with `.error_type` integer codes `0..=4`).
* **Core functions:** `parse`, `is_valid_number`, `is_valid_number_for_region`, `is_possible_number`, `is_possible_number_with_reason`, `format_number`, `format_out_of_country_calling_number`, `format_in_original_format`, `get_number_type`, `region_code_for_number`, `region_code_for_country_code`, `country_code_for_region`, `example_number`, `example_number_for_type`, `normalize_digits_only`.
* **Stateful classes:** `PhoneNumberMatcher` (Python iterator yielding `PhoneNumberMatch` with `.start`, `.end`, `.raw_string`, `.number`), `AsYouTypeFormatter` (`.input_digit()`, `.clear()`).
* **Submodules:** `phonenumbers_rs.geocoder`, `phonenumbers_rs.carrier`, `phonenumbers_rs.timezone`, `phonenumbers_rs.shortnumberinfo`.
* **High-Throughput Batch Extensions (GIL-released via `py.detach`):**
  * `parse_many(numbers: Sequence[str], default_region: str | None = None) -> list[PhoneNumber | None]`
  * `validate_many(numbers: Sequence[str], default_region: str | None = None) -> list[bool]`
  * `format_many(numbers: Sequence[str], fmt: PhoneNumberFormat, default_region: str | None = None) -> list[str | None]`
* **Drop-in Monkey-Patch (`phonenumbers_rs.patch()`):**
  * Replaces attributes/submodules in `sys.modules["phonenumbers"]` (and registers a `MetaPathFinder` if `phonenumbers` isn't imported yet) so `django-phonenumber-field` and Pydantic use `phonenumbers_rs` transparently.

---

## 4. Verification & Benchmark Gates

1. **Differential Fuzzing (`tests/differential/`):**
   * Run `Hypothesis` (`@settings(max_examples=50_000)`) comparing `phonenumbers_rs` vs `phonenumbers` across random ASCII/Unicode strings, valid/invalid numbers across all 240+ ISO regions, extensions (`ext.`, `;ext=`, `#`), vanity numbers, and free-text paragraphs.
   * Assert exact equality on every `PhoneNumber` field, `NumberParseException.error_type`, formatted output, and `PhoneNumberMatcher` spans.
2. **Upstream Unit Test Suite (`tests/upstream_parity/`):**
   * Vendor `daviddrysdale/python-phonenumbers` test suite and execute via `pytest` against `phonenumbers_rs`. Target: **100% pass rate**.
3. **Publishable Benchmarks (`benchmarks/`):**
   * **Throughput:** `pytest-benchmark` comparing `phonenumbers` vs `phonenumbers_rs` on single-call `parse` + `is_valid_number` + `format_number`, `PhoneNumberMatcher` on 10 KB text blobs, `AsYouTypeFormatter`, and `validate_many` on 100,000 numbers.
   * **Memory & Cold Start:** Subprocess benchmark measuring cold `import` time and RSS memory footprint across 8 forked worker processes (simulating Gunicorn).