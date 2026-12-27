# Performance notes

What each optimisation pass changed, and what it measured, in the order they
landed. All figures are from `cargo bench -p phonenumbers-rs --bench engine`
on an AMD EPYC 7601, comparing each pass against the code before it by
alternating rounds (see
[CONTRIBUTING.md](../CONTRIBUTING.md#benchmarks)). Run-to-run noise on this
host is about ±6% for the validation benchmarks, measured by comparing
`main` against itself. "×23" and "×12" are the number of inputs per
benchmark iteration.

## SIMD kernels

Effect of wiring the `pn-simd` kernels into the engine (same machine and
core; only differences that held across three alternating before/after
rounds are counted; run-to-run noise on this host is about ±10%):

| benchmark | before | after | change |
| --- | ---: | ---: | ---: |
| `is_valid_number` ×23 | 97–103 µs | 75–81 µs | **1.26–1.34×** |
| `number_type` ×23 | 96–98 µs | 73–76 µs | **1.26–1.34×** |
| `normalize_digits_only`, short number | 304 ns | 56 ns | **5.4×** |
| `normalize_digits_only`, 10 KB text | 76 µs | 1.4 µs | **55×** |
| parse, format, matcher, as-you-type | | | no change (within noise) |

Where each kernel is used:

* `lut_accepts` + `all_ascii_digits`: before any regex check of a number
  against a type pattern, the pattern's digit table rejects numbers whose
  first digits can't match (`matching::match_national_number`).
  `crates/pn-core/tests/lut_soundness.rs` checks that every table accepts
  everything its regex accepts. (Since the [validation pass](#validation), number
  types are matched with digit DFAs instead, and these tables only run on
  the per-pattern path.)
* `extract_digits`: the ASCII path of `normalize_digits_only`.
* `ascii_digits_to_u64`: the national number in `parse`.
* `digit_runs`: the ASCII path of the matcher's digit-group splitting
  (strict and exact grouping leniencies).

## Regex layer

Effect of the regex-layer rework (two alternating before/after rounds on
8 cores of the same machine; ranges are the two rounds):

| benchmark | before | after | change |
| --- | ---: | ---: | ---: |
| `parse` international ×12 | 107 µs | 30–31 µs | **3.5–3.6×** |
| `parse` national ×12 | 119–121 µs | 39 µs | **3.0–3.1×** |
| `is_valid_number` ×23 | 75 µs | 30 µs | **2.5×** |
| `number_type` ×23 | 70–73 µs | 28–29 µs | **2.5×** |
| `format_number` international ×23 | 52–53 µs | 34–36 µs | **1.45–1.53×** |
| parse + validate + format | 15–16 µs | 6.7–6.8 µs | **2.2–2.4×** |
| matcher, 10 KB text | 1.14–1.20 ms | 426–447 µs | **2.7×** |
| matcher, 10 KB text, strict grouping | 1.25–1.32 ms | 510–545 µs | **2.4–2.5×** |
| as-you-type, 10 digits | 16–17 µs | 11.7–11.9 µs | **1.4×** |
| `is_valid_number`, 8 threads at once | 148–149 ms | 9.5–10.5 ms | **14–16×** |

What changed:

* Compiled regexes are cached per thread in front of a shared
  compile-once map, so a warm lookup takes no lock, hashes with FxHash
  instead of SipHash, and allocates nothing. Before, every call took one
  global mutex and built a `String` key; with several threads (python
  batch calls release the GIL) they all queued on that mutex.
* `fullmatch` patterns are compiled once in their `^(?:…)$` form instead of
  being re-wrapped with `format!` on every call.
* Number-pattern checks run one match instead of two (an anchored match and
  then a full match), and "does it match here" checks no longer compute
  capture groups.
* Engine patterns built from constants (the matcher's candidate pattern,
  the extension patterns, and others) are built once instead of on every
  call.
* The matcher keeps its text as UTF-8 once instead of rebuilding it on
  every `find`, and maps between byte and character offsets directly for
  ASCII text instead of rescanning from the start.

## Second pass

Effect of the second pass (same procedure; ranges are the two rounds):

| benchmark | before | after | change |
| --- | ---: | ---: | ---: |
| `parse` international ×12 | 30–33 µs | 17.5 µs | **1.7–1.9×** |
| `parse` national ×12 | 39 µs | 27–28 µs | **1.4×** |
| `format_number` international ×23 | 36–41 µs | 22–23 µs | **1.6–1.8×** |
| as-you-type, 10 digits | 11.7–11.9 µs | 8.2–8.5 µs | **1.4×** |
| parse + validate + format | 6.5–6.6 µs | 5.1 µs | **1.3×** |
| matcher, 10 KB text | 411–421 µs | 352–369 µs | **1.14–1.17×** |
| matcher, 10 KB text, strict grouping | 481–499 µs | 404–405 µs | **1.2×** |
| validation, `normalize_digits_only` | | | no change (within noise) |

What changed:

* Every number-format pattern in the metadata is a plain run of digit
  groups such as `(\d{2})(\d{3,4})(\d{4})`. On ASCII-digit text, matching
  and substituting those has a closed form, so formatting no longer runs a
  regex at all; other text still goes to the regex. A test checks the
  closed form against the regex for every format pattern at every length
  up to 20 digits.
* Each thread reuses one capture buffer per pattern instead of allocating
  one per call.
* Six small regexes run on every parse were replaced by plain code that
  gives the same result (leading plus signs, the first plus sign or digit),
  or are skipped when they provably cannot match (the extension pattern
  without any of `; , # ~ x e a i`, the alpha-number pattern with fewer
  than three letters). A property test compares each with its regex on
  50 000 random strings, including non-ASCII digits and the non-ASCII
  characters that case-fold to ASCII letters.

## Validation

Effect of the validation pass (same procedure; ranges are the two rounds):

| benchmark | before | after | change |
| --- | ---: | ---: | ---: |
| `is_valid_number` ×23 | 30–32 µs | 6.3–6.6 µs | **4.8×** |
| `number_type` ×23 | 27–32 µs | 6.1–6.3 µs | **4.5–5.0×** |
| `is_valid_number`, 8 threads at once | 9.1–9.2 ms | 1.8–2.2 ms | **4.1–5.1×** |
| parse + validate + format | 5.0–5.6 µs | 3.2 µs | **1.6–1.7×** |
| `format_number` international ×23 | 22–25 µs | 17 µs | **1.3–1.4×** |
| matcher, 10 KB text | 333–345 µs | 269–283 µs | **1.2×** |
| matcher, 10 KB text, strict grouping | 394–438 µs | 334–338 µs | **1.2–1.3×** |
| `parse` national ×12 | 27–29 µs | 24 µs | **1.2×** |
| `parse` international ×12, as-you-type | | | 1.05–1.17× (near noise) |

What changed:

* Each number-type pattern used to be checked with a regex, one desc at a
  time, after a string-keyed cache lookup that cost about as much as the
  match. Now each region's type patterns (general, premium rate, toll
  free, ..., fixed line, mobile) are compiled into one DFA over the digits
  0–9, so a single walk of the national number gives a bitmask of every
  type pattern that matches. Only the possible-length checks and python's
  order of type checks remain per type. The DFA is extracted from
  regex-automata's own DFA for the patterns, so it is exact, not a filter;
  each region's is built on first use (under 3 ms, at most 538 states).
* Other boolean matches on digit strings (`fullmatch`, `re.match(...) is
  not None`) use a single-pattern digit DFA in the same way.
* Metadata patterns are `'static`, so their cache is keyed by address
  instead of by hashing the pattern text. The text hash itself was also
  slow: it copied each 8-byte chunk with a variable-length `memcpy`.
* For calling codes shared by several regions (+1, +44, ...), finding the
  region already runs the full type check against it. `is_valid_number`
  and `number_type` reuse that result instead of running it again, which
  made US and GB numbers 4–5× faster on their own.
* The national significant number is built on the stack instead of in
  three heap strings.

Tests check the DFAs against the regexes: every metadata pattern on 5.6
million digit strings (all strings up to 3 digits, example numbers and
their prefixes, one-digit substitutions and extensions, random strings),
and every region's type DFA against the per-pattern checks and the old
type computation on 254 000 numbers. A one-off check against upstream
python-phonenumbers (not part of the test suite) found `is_valid_number`,
`number_type` and `region_code_for_number` agreeing on all 184 000 numbers
built the same way from every region's example numbers.

## Parsing

Effect of the parsing pass (same procedure; ranges are three alternating
rounds of `main` and the branch):

| benchmark | before | after | change |
| --- | ---: | ---: | ---: |
| `parse` international ×12 | 16.4–19.2 µs | 11.7–12.2 µs | **1.40–1.62×** |
| `parse` national ×12 | 23.8–27.8 µs | 16.1–17.2 µs | **1.45–1.62×** |
| parse + validate + format | 3.15–3.55 µs | 1.76–1.87 µs | **1.75–1.91×** |
| `format_number`, `is_valid_number`, `number_type` | | | within noise |

What changed:

* `is_valid_region_code`, which every parse with a default region calls,
  scanned the list of 245 supported regions one by one. Regions late in
  the alphabet paid for it: a national US number took 2.6–3.2 µs to parse
  against 1.2 µs for the same digits with region `CA`. The list is sorted,
  so it is now a binary search; a test keeps the generated list sorted.
* The international and national prefix patterns, and the pattern that
  checks the input looks like a phone number, now use the address-keyed
  cache of `'static` patterns (with capture groups and case-insensitive
  matching, which it did not support before) instead of hashing the
  pattern text on every call.
* `extract_country_code` reads ASCII digits directly instead of collecting
  the number into a `Vec<char>`; a test checks it against the general form.
* A digit-DFA pre-check that rejects non-matching prefixes before the
  capturing search was tried and dropped: across three rounds it was
  faster in some and slower in others.

## Parallel batches

`parse_many`, `validate_many` and `format_many` on 100,000 numbers (the
`run_bench.py` set, region `US`), Python package, best of 7, on an AMD EPYC
7601 (32 cores, 64 threads). `main` and the branch were installed in
separate venvs and run alternately, three rounds; ranges are across rounds:

| | `validate_many` | `parse_many` | `format_many` |
| --- | ---: | ---: | ---: |
| `main` | 143–174 ms | 129–145 ms | 221–257 ms |
| branch, 1 thread | 136–139 ms | 135–141 ms | 232–235 ms |
| branch, 64 threads | 9.4–11.2 ms | 20.7–22.0 ms | 21.4–22.3 ms |
| **speedup on 64 threads** | **14–16×** | **6–7×** | **10–11×** |

By pool size (`RAYON_NUM_THREADS`), one run:

| threads | `validate_many` | `parse_many` | `format_many` |
| ---: | ---: | ---: | ---: |
| 1 | 141 ms | 136 ms | 213 ms |
| 4 | 46 ms | 52 ms | 71 ms |
| 16 | 15 ms | 24 ms | 28 ms |
| 64 | 11 ms | 24 ms | 23 ms |

`parse_many` and `format_many` level off at about 22 ms: building 100,000
Python result objects happens on the calling thread, with the GIL.

What changed:

* Batches of 512 numbers or more are split across a Rayon pool (chunks of
  at least 128), and results are collected in input order. Shorter batches
  run on the calling thread; at 512 the pool is already slightly faster.
  The pool records the process that built it, so a process forked after a
  batch call (gunicorn, `multiprocessing`) builds its own instead of
  waiting on threads that didn't survive the fork. A test forks a child
  and checks it finishes.
* Each thread now has its own regex search cache for each pattern, kept
  next to the capture buffer it already had. Before, every search took a
  cache from the regex's shared pool, and with several threads searching
  at once that pool's lock capped `validate_many` at 32 ms of matching on
  64 threads (now 9 ms). Single-threaded speed is unchanged.
* The batch functions read the Python strings in place instead of copying
  each into a Rust `String` (and freeing it afterwards), which took about
  10 ms per 100,000 numbers on the calling thread.
* Unrelated, found while measuring: 0.1.7 made `import phonenumbers_rs`
  take 13–16 ms instead of about 3 ms, by importing `re` (for
  `NON_DIGITS_PATTERN`) and `typing` (for `NumberFormat`'s annotations).
  The pattern is now compiled on first use and `typing` is only imported
  by type checkers; import is back to about 3.5 ms.

Engine benchmarks (`cargo bench -p phonenumbers-rs --bench engine`, three
alternating rounds of `main` and the branch on cores 8–15): no change held
in every round except `normalize_digits_only/short_formatted`, 53 → 77 ns
(confirmed by three more rounds of that benchmark alone). That function
doesn't use the regex engine; the difference is code layout (see the
comment on `normalize_digits_only`), and the parse benchmarks, which call
it, show no consistent change.

## Matcher

Effect of the matcher pass on `cargo bench -p phonenumbers-rs --bench
engine` (three alternating rounds of `main` and the branch on cores 8–15;
ranges are across rounds):

| benchmark | before | after | change |
| --- | ---: | ---: | ---: |
| `matcher/find_numbers_10k_blob` | 213–215 µs | 114–117 µs | **1.84–1.87×** |
| `matcher/find_numbers_10k_blob_strict_grouping` | 254–264 µs | 154–173 µs | **1.52–1.65×** |
| `validate/is_valid_number` | 6.2–7.3 µs | 5.1–5.9 µs | 1.05–1.29× |
| `validate/number_type` | 6.1–6.8 µs | 5.1–5.4 µs | 1.13–1.26× |
| everything else | | | within noise |

Five more alternating rounds of the `validate` benchmarks alone, on one
core, gave 1.16–1.31× for both, and `parse_validate_format` within noise.
The `validate` gain comes from the invalid inputs in that set (`"1234"` in
`US`, `"+44 1 2345"`); valid numbers take the same path as before.

Where the time went, from temporary timers around each stage of
`find_numbers` on the 10 KB benchmark text (the timers add some overhead of
their own):

| stage | before | after |
| --- | ---: | ---: |
| finding candidates (the main regex) | 60 µs\* | 16 µs |
| `is_valid_number` on candidates | 50 µs | 7 µs |
| parsing candidates | 60 µs | 60 µs |

\* Measured before the per-thread regex search cache from the parallel
batches pass, which took some of it off as well.

What changed:

* Finding candidates ran a large case-insensitive Unicode regex over all of
  the text, about 6 ns a byte, mostly over prose. A match can only start
  with a digit, a plus sign or an opening bracket, so the matcher now skips
  to the next byte that could start one (an ASCII digit, `+`, `(`, `[`, or
  any non-ASCII character) and tries the regex anchored there. The first
  anchored match is the leftmost match the unanchored search finds; a test
  checks the two agree from every position of mixed ASCII, Unicode-digit,
  full-width and random texts. It also asks only for the match bounds, not
  capture groups, which lets the regex use its faster engines.
* `is_valid_number` and `number_type` return at once when no region using
  the number's calling code allows a national number of its length. Python
  reaches the same answer only after picking a region, which for +1 means
  checking up to 25 regions in turn: about 1.4 µs for each short fragment
  the matcher tries (`"020"`, `"3481"` when searching UK text with region
  `US`), now about 60 ns. A table built on first use holds each calling
  code's possible lengths; a test compares the result with the full check
  for every calling code and lengths 1–18.
* The matcher's fixed patterns (bracket, publication page, date, timestamp
  and inner-match patterns) and alternate-format leading digits use the
  address-keyed cache of `'static` patterns instead of hashing the pattern
  text on every call.

Parsing the candidates is now the largest cost. Dropping capture groups
from the international-prefix match was tried and measured within noise.

## Parsing allocations

Effect of the second parsing pass on `cargo bench -p phonenumbers-rs
--bench engine` (three alternating rounds of `main` and the branch on cores
8–15; ranges are across rounds):

| benchmark | before | after | change |
| --- | ---: | ---: | ---: |
| `parse/international` ×12 | 11.6–12.2 µs | 8.5–10.2 µs | **1.20–1.37×** |
| `parse/national` ×12 | 16.2–17.0 µs | 11.7–12.7 µs | **1.28–1.45×** |
| `parse_validate_format` | 1.76–1.83 µs | 1.48–1.60 µs | **1.14–1.20×** |
| `matcher/find_numbers_10k_blob` | 114–121 µs | 100–111 µs | 1.09–1.16× |
| everything else | | | within noise |

`validate/*` came out 10–15% slower in two of those rounds; five more
alternating rounds of it alone, on one core, went both ways (0.87–1.09×).
It doesn't run any of the changed code.

What changed: a parse made 11–20 heap allocations, about a third of its
time, almost all of them copies of the number between stages. It now
makes 3–8 (an international number without `keep_raw_input`: 3).

* The stages pass slices of the input instead of copies: the possible
  number, the number without its extension, and the national number
  before normalising.
* Normalising produces one buffer, and stripping the international prefix,
  the calling code and the national prefix edit it in place instead of
  each copying the rest.
* The region is upper-cased only if it isn't already, the calling code is
  compared as digits written to a stack buffer, and counting leading zeros
  no longer collects the number into a `Vec<char>`.

The logic is unchanged. Checked against 0.1.8 and against python-phonenumbers
on 161,000 generated inputs (every region's example numbers in each format,
plus mutations: dropped and inserted digits, international prefixes,
extensions, letters, full-width and Arabic-Indic digits, `tel:` URIs, odd
regions; with and without `keep_raw_input`): every field and every error
matched, except one fix found by the comparison: `parse("")` now raises
python's "The string supplied did not seem to be a phone number." rather
than the message python uses for `None`, and `parse(None)` raises
`NumberParseException` instead of `TypeError`.

## Third pass

Effect on `cargo bench -p phonenumbers-rs --bench engine` (three
alternating rounds of `main` and the branch on cores 8–15; ranges are
across rounds):

| benchmark | before | after | change |
| --- | ---: | ---: | ---: |
| `as_you_type_10_digits` | 7.5–8.1 µs | 3.1–3.3 µs | **2.26–2.60×** |
| `format/international` | 17.1–18.9 µs | 6.4–6.7 µs | **2.66–2.83×** |
| `matcher/find_numbers_10k_blob` | 101–106 µs | 53–55 µs | **1.88–2.00×** |
| `matcher/find_numbers_10k_blob_strict_grouping` | 138–147 µs | 81–85 µs | **1.63–1.79×** |
| `parse_validate_format` | 1.49–1.66 µs | 0.84–0.93 µs | **1.76–1.78×** |
| `parse/international` | 8.4–9.2 µs | 5.3–6.0 µs | **1.52–1.58×** |
| `parse/national` | 11.2–12.0 µs | 8.2–8.6 µs | **1.37–1.41×** |
| `validate/number_type` | 4.6–4.8 µs | 3.2–3.4 µs | **1.39–1.49×** |
| `validate/is_valid_number` | 4.5–5.1 µs | 3.3–3.4 µs | **1.31–1.47×** |
| everything else | | | within noise |

`validate_threads` (8 threads on 8 cores) went both ways (0.89–1.50×).

What changed:

* **Choosing a number format** runs one DFA per group of eight formats
  instead of up to two regexes per format. Each format's leading-digits and
  format patterns become match bits, and the chosen format is the lowest
  set bit of `(leading digits matched as a prefix) & (pattern matched in
  full)`. The DFAs are built on first use for each format list. Input that
  isn't all digits uses the old loop. A test compares the two on 179,000
  inputs and checks that every format list in the metadata gets DFAs.
* **As-you-type** caches each format's template, fills placeholders in
  place, skips the results the replay of the national number throws away,
  and checks for the international prefix without building a new pattern
  for each digit. The Python binding returns the formatted text without an
  extra copy.
* **Formatting** writes the calling code, the number and the extension into
  one buffer, and turns the national number into digits two at a time.
* **Region and calling-code lookups** (`is_valid_region_code`, the regions
  for a calling code, metadata by region) use flat tables (26×26 for
  region codes, 1000 entries for calling codes) instead of hashing.
* **Parsing** checks whether the text could be a number with a closed form
  when it is ASCII digits and punctuation, and finds the `;` of a
  parameter with a byte scan.
* **The matcher** doesn't copy ASCII text into a `Vec<char>`, finds where
  each candidate starts with an SSE2 scan, and skips the date, timestamp,
  publication-page, bracket and inner-match regexes when a scan of the
  candidate's characters shows they can't match.

The comparison against python-phonenumbers found two existing differences,
now fixed:

* The pattern for matching brackets had a stray `]`, so the matcher
  rejected some candidates with a bracketed group after the first one: in
  `call 1 (784) 266-1234 now` with region `US` it found `(784) 266-1234`
  where python finds `1 (784) 266-1234`.
* The full-width extension label `ｅｘｔｎ` required its final `ｎ`; python
  also accepts `ｅｘｔ`.

Also fixed: using an `AsYouTypeFormatter` or `PhoneNumberMatcher` from a
thread other than the one that created it raised `PanicException`. Python
allows it.

Checked against python-phonenumbers on 125,000 parse and format results,
84,000 as-you-type digit sequences and 12,000 matcher texts at every
leniency (every region's example numbers plus mutations): no differences.

## Fourth pass

Effect on `cargo bench -p phonenumbers-rs --bench engine` (three
alternating rounds of `main` and the branch on cores 8–15; ranges are
across rounds):

| benchmark | before | after | change |
| --- | ---: | ---: | ---: |
| `matcher/find_numbers_10k_blob` | 54.5–56.6 µs | 32.8–33.6 µs | **1.66–1.72×** |
| `parse_validate_format` | 0.85–0.90 µs | 0.53–0.58 µs | **1.56–1.70×** |
| `matcher/find_numbers_10k_blob_strict_grouping` | 81–86 µs | 52–54 µs | **1.50–1.66×** |
| `parse/international` | 5.5–6.0 µs | 3.7–3.8 µs | **1.48–1.59×** |
| `parse/national` | 7.9–8.4 µs | 6.2–6.5 µs | **1.21–1.35×** |
| `format/international` | 6.5–6.7 µs | 5.0–5.4 µs | **1.21–1.31×** |
| `validate/is_valid_number` | 3.3–3.6 µs | 2.7–2.9 µs | **1.14–1.32×** |
| `as_you_type_10_digits` | 3.1–3.4 µs | 2.8–2.9 µs | **1.08–1.17×** |
| `validate/number_type` | 3.2–3.7 µs | 2.8–3.1 µs | 1.05–1.33× |
| everything else | | | within noise |

`validate/number_type` was faster in every round, but by less than the
noise in one. `validate_threads` (8 threads on 8 cores) went both ways
(0.83–1.64×).

What changed:

* **Engine caches** keyed by `'static` metadata (compiled patterns, format
  DFAs, number-type DFAs, first-group rules, as-you-type templates) moved
  from thread-local hash maps to a lock-free, insert-only table
  (`static_cache.rs`): a lookup is a multiply, an atomic load and a
  compare, shared by every thread.
* **Patterns that start with digit classes** are first checked with the
  digit DFA, so most failing matches are rejected without running the
  capture engine. Matching the international prefix in `parse` uses the
  same check.
* **Formatting** substitutes the number into the format's template straight
  into the output buffer, caches each format's first-group rule, and
  formats RFC 3966 output with a byte loop when the text is ASCII.
* **Parsing** classifies bytes with one lookup table (valid start,
  extension markers, second-number markers, slashes), trims unwanted end
  characters without a regex, and normalises short ASCII input without
  reallocating.
* **Possible-length checks** compare against the metadata's slices on the
  stack instead of building vectors.
* **The matcher** finds inner matches (the `/`, `(`, `-`, `.` and space
  splits of a candidate) with closed forms for ASCII candidates instead of
  regexes, and skips the `x` check when the candidate has no `x`. ASCII
  fast paths in the Unicode digit, letter and word-character tables help
  throughout.
* **As-you-type** reuses its scratch buffers, caches which formats are
  eligible for each format list, and writes the formatted output in place.
* **The Python package** no longer defines a module-level `__getattr__` for
  its lazy attributes. With one in the module's dictionary CPython doesn't
  specialise attribute loads on the module, so every
  `phonenumbers_rs.parse` took about twice as long (45 ns against 20–24
  ns on Python 3.14). The lazy attributes are now descriptors on a module
  subclass.

The comparison against python-phonenumbers found two existing differences,
now fixed:

* `format_by_pattern` with a format containing non-ASCII text (`\1–\2·\3`)
  produced mojibake: the template was copied a byte at a time as Latin-1
  characters. It now copies the bytes verbatim.
* The matcher accepted candidates like `3101 ext` in `3101 ext. 1541` (the
  letters spell digits, giving a valid US number). Python rejects them:
  an `x` must be followed by the number's extension, and a number with no
  extension never matches. The port compared against an empty extension
  instead.

Checked against python-phonenumbers on 263,000 parse and format results,
66,000 `format_by_pattern` calls, 44,000 as-you-type digit sequences and
15,000 matcher texts at every leniency (every region's example numbers plus
mutations, two seeds): no differences.

## Continuation pass

Three alternating rounds of the pre-continuation working tree and this
branch, pinned to cores 8–15. The baseline contains only the earlier
uncommitted fourth-pass work; ranges are across rounds:

| benchmark | before | after | change |
| --- | ---: | ---: | ---: |
| `matcher/find_numbers_10k_blob_strict_grouping` | 50.9–53.7 µs | 47.1–47.8 µs | **1.07–1.14×** |
| `parse/national` | 5.91–6.12 µs | 5.63–5.72 µs | **1.05–1.07×** |
| `parse_validate_format` | 537–543 ns | 521–530 ns | **1.03×** |
| everything else | | | no consistent difference |

`parse_validate_format` improved in every round, but by about 3%, below the
host's ±6% noise; it is not a headline claim. The as-you-type iterator and
ASCII byte-slice experiments did not produce a consistent improvement and
were reverted.

What changed:

* **Matcher candidates** are borrowed from the original text through
  verification instead of copied into temporary strings. The try counter is
  kept locally and written back on every return, preserving `max_tries`.
* **Strict grouping** uses byte slices for ASCII candidates and groups, with
  the original character-vector path for Unicode. It also avoids cloning the
  extension before the final containment check.
* **Normalization** uses ASCII uppercase directly and iterates Unicode
  uppercase without collecting a string; multi-character expansions such as
  `ß` retain their previous behavior.
* **Geodata** uses a stack digit buffer and one binary search per equal-range
  lookup. Timezone lookup remains capped at the nine-digit longest prefix.

## Final borrowed-group and character-count pass

Three alternating rounds of `main` and this branch, pinned to core 8. Each
cell is the range of the Criterion median across rounds; the branch includes
the earlier performance passes.

| benchmark | `main` | branch | change |
| --- | ---: | ---: | ---: |
| `as_you_type_10_digits` | 3.04–3.22 µs | 2.68–2.92 µs | **1.10–1.14×** |
| `matcher/find_numbers_10k_blob_strict_grouping` | 78.2–84.0 µs | 44.6–50.3 µs | **1.67–1.76×** |

What changed in this pass:

* **Matcher grouping** formats the number once and borrows `&str` groups from
  that buffer instead of allocating a `String` for every group. This applies
  to the default and alternate formats in strict and exact grouping.
* **As-you-type** uses the shared short-string `chlen` helper instead of
  repeatedly scanning accumulated strings with `.chars().count()`. The helper
  still counts Unicode code points, preserving remembered positions.

Verification: `cargo test --workspace` passed 99 tests, and
`pytest tests/python_difftest` passed 1,400 tests.

## Autoresearch parsing and formatting pass

After warm-up, five alternating rounds of `main` and this branch, pinned to
core 0, used the deterministic 24-number `parse_validate_format` workload.
The first three calibration rounds were noisier (one was tied); they are not
used for the performance claim.

| benchmark | `main` | branch | change |
| --- | ---: | ---: | ---: |
| `parse_validate_format` | 772.572–847.863 ns | 671.074–716.665 ns | **1.08–1.19×** |

Three alternating Criterion rounds on core 0 gave these consistent stage
results; `validate/is_valid_number` and the single US `parse_validate_format`
case had no consistent difference and are not claimed here.

| benchmark | `main` | branch | change |
| --- | ---: | ---: | ---: |
| `parse/national` | 5.98–7.08 µs | 5.16–5.80 µs | **1.16–1.23×** |
| `parse/international` | 3.96–4.07 µs | 3.74–4.01 µs | **1.01–1.06×** |
| `format/international` | 5.28–5.70 µs | 4.88–5.00 µs | **1.05–1.16×** |

What changed in this pass:

* Reuse the normalized default-region string returned by country-code
  extraction instead of normalizing the same input again.
* Cache complete digit formatting plans with each format-list DFA, parsing
  digit groups and replacement rules once instead of repeating regex-cache
  lookup and ASCII scanning. A test checks the plan against regex expansion.

Verification: `cargo test --locked --workspace` passed 100 tests, and the
rebuilt extension passed `PHONES_FUZZ_EXAMPLES=5000 .venv/bin/pytest
tests/python_difftest` with 1,400 tests. Three pinned Python benchmark runs
are recorded in `README.md`.

## Final calling-code leading-digit pass

Three alternating rounds of `main` and this branch, pinned to core 0, using
`cargo bench -p phonenumbers-rs --bench engine -- parse_validate_format`.
Each cell is the range of the Criterion median across rounds:

| benchmark | `main` | branch | change |
| --- | ---: | ---: | ---: |
| `parse_validate_format` | 531.79–541.12 ns | 521.51–535.97 ns | **1.01–1.03×** |

The branch was lower in every round, but all three differences are below the
host's ±6% noise floor. A separate three-round run of the deterministic
24-number autoresearch workload was inconsistent: the branch was faster in
two rounds and slower in the third. No Rust speedup is claimed from this
pass; the single 660.392 ns autoresearch result is not a confirmed
improvement.

What changed in this pass:

* Shared calling-code region selection now uses the calling-code entry's
  existing `leading_digits` pattern directly, avoiding a region metadata
  lookup for entries that carry that pattern. A test checks that generated
  entries and region metadata agree, including non-geographic entries.

Verification: `cargo fmt --all -- --check` passed, `cargo test --locked
--workspace` passed 101 tests, and the rebuilt extension passed
`PHONES_FUZZ_EXAMPLES=5000 .venv/bin/pytest tests/python_difftest` with
1,400 tests. Three pinned Python benchmark runs are recorded in `README.md`.

## National-prefix and national-pattern DFA pass

Three alternating rounds of remote `main` (`3798d5a`) and this branch,
pinned to core 0, used the deterministic 24-number autoresearch workload.
Each cell is the range across rounds:

| benchmark | `main` | branch | change |
| --- | ---: | ---: | ---: |
| `parse_validate_format` | 698.335–707.128 ns | 664.042–698.000 ns | **1.01–1.05×** |

The branch was lower in every round, but all differences are below the
host's ±6% noise floor. The single-US Criterion `parse_validate_format`
case went both ways and is not claimed.

What changed in this pass:

* Literal digit national prefixes bypass regex matching while retaining
  the original viability checks and transform-rule fallback.
* Exact full-match digit DFAs are cached for static national-number
  patterns. Non-ASCII input and patterns that cannot be represented use
  the existing regex fallback.

Verification: `cargo fmt --all -- --check` passed, `cargo test --locked
--workspace` passed 101 tests, and the rebuilt extension passed
`PHONES_FUZZ_EXAMPLES=5000 .venv/bin/pytest tests/python_difftest` with
1,400 tests. Three pinned Python benchmark runs are recorded in `README.md`.

## ASCII type-length validation pass

Three alternating Criterion rounds of remote `main` (`f596f12`) and this
branch, pinned to core 0, used `cargo bench -p phonenumbers-rs --bench
engine -- parse_validate_format`. Each cell is the range of the median
across rounds:

| benchmark | `main` | branch | change |
| --- | ---: | ---: | ---: |
| `parse_validate_format` | 588.48–592.04 ns | 525.39–552.79 ns | **1.07–1.12×** |

The branch was lower in every Criterion round. The separate deterministic
24-number workload favored the branch in five of six alternating rounds;
its results were noisier, so the speedup claim above is limited to the
Criterion measurement.

What changed in this pass:

* After the combined type DFA proves that a national number contains only
  ASCII digits, possible-length checks use its byte length instead of
  repeating Unicode-aware character counting for every type slot. The
  fallback path retains the original character-count semantics.

Verification: `cargo fmt --all -- --check` passed, `cargo test --locked
--workspace` passed 101 tests, and the rebuilt extension passed
`PHONES_FUZZ_EXAMPLES=5000 .venv/bin/pytest tests/python_difftest` with
1,400 tests. Three pinned Python benchmark runs are recorded in `README.md`.
