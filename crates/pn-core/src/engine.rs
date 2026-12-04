//! Python-`re`-compatible regex facade on top of `regex-automata`.
//!
//! Metadata and engine patterns are python-dialect regexes with python match
//! semantics: leftmost-first alternation preference (as opposed to
//! leftmost-longest), `search`/`match`/`fullmatch` flavours, and `re.sub`
//! replacement strings with `\1`..`\99` group references.
//!
//! Compiled engines are memoised. The set of patterns is finite (metadata
//! plus engine constants), so nothing is ever evicted. Lookups go through a
//! per-thread map first, so the steady state takes no lock, allocates
//! nothing, and shares no cache lines between threads; a shared map behind
//! an `RwLock` makes sure each pattern is compiled once per process.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use std::sync::{Arc, LazyLock, RwLock};

use regex_automata::meta::Regex;
use regex_automata::util::captures::Captures;
use regex_automata::util::syntax;
use regex_automata::{Anchored, Input};

/// A python-style match: whole match plus all capture-group spans.
#[derive(Debug, Clone)]
pub struct PyMatch {
    pub start: usize,
    pub end: usize,
    /// Index 0 is the whole match; groups 1.. are the capture groups.
    pub groups: Vec<Option<(usize, usize)>>,
}

impl PyMatch {
    pub fn group(&self, n: usize) -> Option<Option<(usize, usize)>> {
        self.groups.get(n).copied()
    }

    pub fn start(&self, n: usize) -> Option<usize> {
        self.group(n)?.map(|(s, _)| s)
    }

    pub fn end(&self, n: usize) -> Option<usize> {
        self.group(n)?.map(|(_, e)| e)
    }
}

// --- pattern cache ---------------------------------------------------------

/// FxHash (as used by rustc): far cheaper than SipHash on the long metadata
/// pattern strings used as keys. The keys are not attacker-controlled.
#[derive(Default)]
struct FxHasher(u64);

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks(8) {
            let mut word = [0u8; 8];
            word[..chunk.len()].copy_from_slice(chunk);
            self.0 = (self.0.rotate_left(5) ^ u64::from_le_bytes(word))
                .wrapping_mul(0x517c_c1b7_2722_0a95);
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

/// Which compiled form of a pattern a caller needs.
#[derive(Clone, Copy)]
enum Form {
    /// The pattern as written (search / match / sub).
    Plain = 0,
    /// Wrapped as `^(?:...)$` for `fullmatch`.
    Full = 1,
}

/// A compiled pattern, shared by all threads.
struct Compiled {
    re: Regex,
    /// Set when the pattern is a plain run of digit groups; see [`DigitGroups`].
    digits: Option<DigitGroups>,
}

/// `None` caches patterns that fail to compile.
type Slot = Option<Arc<Compiled>>;
type SharedMap = HashMap<Box<str>, Slot, BuildHasherDefault<FxHasher>>;

/// Per-thread cache entry: the shared compiled pattern plus this thread's
/// reusable capture buffer for it. The buffer is boxed to keep entries
/// small: most patterns (validation) never need captures, and the map's
/// cache footprint matters more than one allocation per pattern.
struct LocalEntry {
    compiled: Slot,
    caps: CapsCell,
}
type CapsCell = RefCell<Option<Box<Captures>>>;
type LocalMap = HashMap<Box<str>, LocalEntry, BuildHasherDefault<FxHasher>>;

/// Indexed by `form as usize * 2 + case_insensitive as usize`.
static SHARED: LazyLock<RwLock<[SharedMap; 4]>> = LazyLock::new(Default::default);

thread_local! {
    static LOCAL: RefCell<[LocalMap; 4]> = RefCell::default();
}

fn slot_index(form: Form, case_insensitive: bool) -> usize {
    form as usize * 2 + usize::from(case_insensitive)
}

fn build(pattern: &str, form: Form, case_insensitive: bool) -> Slot {
    let source;
    let full_pattern = match form {
        Form::Plain => pattern,
        Form::Full => {
            // regex-automata's `$` is strict end-of-text, which is python
            // `fullmatch` semantics (not python `$`).
            source = format!("^(?:{pattern})$");
            &source
        }
    };
    let re = Regex::builder()
        .syntax(syntax::Config::new().case_insensitive(case_insensitive))
        .build(full_pattern)
        .ok()?;
    Some(Arc::new(Compiled {
        re,
        digits: DigitGroups::parse(pattern),
    }))
}

/// Shared, compile-once lookup (the slow path of [`with_regex`]).
fn shared_slot(pattern: &str, form: Form, case_insensitive: bool) -> Slot {
    let idx = slot_index(form, case_insensitive);
    if let Some(slot) = SHARED.read().expect("regex cache lock")[idx].get(pattern) {
        return slot.clone();
    }
    let mut maps = SHARED.write().expect("regex cache lock");
    // Another thread may have compiled it while we waited for the lock.
    maps[idx]
        .entry(pattern.into())
        .or_insert_with(|| build(pattern, form, case_insensitive))
        .clone()
}

/// Runs `f` with the compiled form of `pattern` and this thread's capture
/// buffer for it; `None` if the pattern does not compile. `f` must not call
/// back into this module.
fn with_regex<R>(
    pattern: &str,
    form: Form,
    case_insensitive: bool,
    f: impl FnOnce(&Compiled, &CapsCell) -> R,
) -> Option<R> {
    let idx = slot_index(form, case_insensitive);
    LOCAL.with(|local| {
        if let Some(entry) = local.borrow()[idx].get(pattern) {
            return entry.compiled.as_deref().map(|c| f(c, &entry.caps));
        }
        let entry = LocalEntry {
            compiled: shared_slot(pattern, form, case_insensitive),
            caps: RefCell::new(None),
        };
        let out = entry.compiled.as_deref().map(|c| f(c, &entry.caps));
        local.borrow_mut()[idx].insert(pattern.into(), entry);
        out
    })
}

/// Runs `f` with a capture buffer for `re`, reusing the thread's buffer.
fn with_caps<R>(re: &Regex, cell: &CapsCell, f: impl FnOnce(&mut Captures) -> R) -> R {
    let mut slot = cell.borrow_mut();
    f(slot.get_or_insert_with(|| Box::new(re.create_captures())))
}

/// Compiled (memoised) engine; `None` when the pattern does not compile.
/// The returned handle shares the compiled program but has its own search
/// cache.
pub fn get(pattern: &str, case_insensitive: bool) -> Option<Arc<Regex>> {
    with_regex(pattern, Form::Plain, case_insensitive, |c, _| {
        Arc::new(c.re.clone())
    })
}

// --- digit-group fast path ---------------------------------------------------

/// Patterns that are only a run of capture groups of digits, such as
/// `(\d{3})(\d{3,4})(\d{4})`: every number-format pattern in the metadata
/// has this shape. On text made only of ASCII digits their python semantics
/// have a closed form, so no regex needs to run:
///
/// * every split of the text into group lengths within the bounds is a
///   match, so `fullmatch` is `sum(lo) <= len <= sum(hi)`;
/// * a match starting at position `p` exists iff `len - p >= sum(lo)`,
///   so the leftmost match (if any) starts at 0;
/// * leftmost-first backtracking tries the greediest lengths first, so
///   group `i` takes `min(hi_i, remaining - sum(lo of later groups))`.
///
/// `\d` also matches non-ASCII decimal digits, so any other text goes to
/// the regex.
struct DigitGroups {
    /// `(lo, hi)` repetition bounds per group.
    groups: Vec<(usize, usize)>,
    sum_lo: usize,
    sum_hi: usize,
}

impl DigitGroups {
    fn parse(pattern: &str) -> Option<Self> {
        let mut groups = Vec::new();
        let mut rest = pattern;
        while !rest.is_empty() {
            rest = rest.strip_prefix(r"(\d")?;
            let (lo, hi);
            if let Some(r) = rest.strip_prefix(')') {
                (lo, hi) = (1, 1);
                rest = r;
            } else {
                let r = rest.strip_prefix('{')?;
                let close = r.find("})")?;
                let bounds = &r[..close];
                (lo, hi) = match bounds.split_once(',') {
                    None => {
                        let n = bounds.parse().ok()?;
                        (n, n)
                    }
                    Some((a, b)) => (a.parse().ok()?, b.parse().ok()?),
                };
                rest = &r[close + 2..];
            }
            if lo > hi || hi > 64 {
                return None;
            }
            groups.push((lo, hi));
        }
        let sum_lo: usize = groups.iter().map(|g| g.0).sum();
        let sum_hi = groups.iter().map(|g| g.1).sum();
        // A zero-width match would need python's empty-match rules.
        (sum_lo > 0).then_some(Self {
            groups,
            sum_lo,
            sum_hi,
        })
    }

    fn applies(&self, text: &str) -> bool {
        phonenumbers_rs_simd::all_ascii_digits(text.as_bytes())
    }

    fn fullmatch(&self, len: usize) -> bool {
        (self.sum_lo..=self.sum_hi).contains(&len)
    }

    /// Group spans of the leftmost-first match starting at `start`, written
    /// into `spans` (index 0 is the whole match). `false` if none.
    fn match_at(&self, len: usize, start: usize, spans: &mut Vec<Option<(usize, usize)>>) -> bool {
        if len - start < self.sum_lo {
            return false;
        }
        spans.clear();
        spans.push(None);
        let mut pos = start;
        let mut later_lo = self.sum_lo;
        for &(lo, hi) in &self.groups {
            later_lo -= lo;
            let take = hi.min(len - pos - later_lo);
            spans.push(Some((pos, pos + take)));
            pos += take;
        }
        spans[0] = Some((start, pos));
        true
    }

    fn py_match(&self, len: usize) -> Option<PyMatch> {
        let mut groups = Vec::with_capacity(self.groups.len() + 1);
        self.match_at(len, 0, &mut groups).then(|| {
            let (start, end) = groups[0].expect("whole match");
            PyMatch { start, end, groups }
        })
    }
}

// --- python `re` operations -------------------------------------------------

fn extract(re: &Regex, caps: &Captures) -> Option<PyMatch> {
    let whole = caps.get_match()?;
    let mut groups = Vec::with_capacity(re.captures_len());
    for g in 0..re.captures_len() {
        groups.push(caps.get_group(g).map(|s| (s.start, s.end)));
    }
    Some(PyMatch {
        start: whole.start(),
        end: whole.end(),
        groups,
    })
}

fn captures_in(c: &Compiled, cell: &CapsCell, input: Input<'_>) -> Option<PyMatch> {
    with_caps(&c.re, cell, |caps| {
        c.re.captures(input, caps);
        extract(&c.re, caps)
    })
}

/// `re.search`: leftmost match anywhere.
pub fn search(pattern: &str, text: &str, case_insensitive: bool) -> Option<PyMatch> {
    with_regex(pattern, Form::Plain, case_insensitive, |c, cell| {
        match &c.digits {
            // The leftmost match, if any, starts at 0 (see DigitGroups).
            Some(d) if d.applies(text) => d.py_match(text.len()),
            _ => captures_in(c, cell, Input::new(text).anchored(Anchored::No)),
        }
    })?
}

/// `re.search(pattern, text[pos:])` — leftmost match at or after `pos`.
pub fn search_at(pattern: &str, text: &str, case_insensitive: bool, pos: usize) -> Option<PyMatch> {
    if pos > text.len() {
        return None;
    }
    with_regex(pattern, Form::Plain, case_insensitive, |c, cell| {
        captures_in(
            c,
            cell,
            Input::new(text)
                .span(pos..text.len())
                .anchored(Anchored::No),
        )
    })?
}

/// `re.match`: anchored at the start of the subject.
pub fn match_here(pattern: &str, text: &str, case_insensitive: bool) -> Option<PyMatch> {
    with_regex(pattern, Form::Plain, case_insensitive, |c, cell| {
        match &c.digits {
            Some(d) if d.applies(text) => d.py_match(text.len()),
            _ => captures_in(c, cell, Input::new(text).anchored(Anchored::Yes)),
        }
    })?
}

/// `re.match(...) is not None` without computing capture groups.
pub fn is_match_here(pattern: &str, text: &str, case_insensitive: bool) -> bool {
    with_regex(pattern, Form::Plain, case_insensitive, |c, _| {
        match &c.digits {
            Some(d) if d.applies(text) => text.len() >= d.sum_lo,
            _ => c.re.is_match(Input::new(text).anchored(Anchored::Yes)),
        }
    })
    .unwrap_or(false)
}

/// `re.fullmatch`: the whole subject must match.
pub fn fullmatch(pattern: &str, text: &str, case_insensitive: bool) -> bool {
    with_regex(pattern, Form::Full, case_insensitive, |c, _| {
        match &c.digits {
            Some(d) if d.applies(text) => d.fullmatch(text.len()),
            _ => c.re.is_match(text),
        }
    })
    .unwrap_or(false)
}

/// Expand a python-style replacement template (`\1`..`\99`, `\\`, `\n`,
/// `\t`, `\r`) against a match's capture groups.
fn expand_replacement(
    replacement: &str,
    text: &str,
    group_len: usize,
    group: impl Fn(usize) -> Option<(usize, usize)>,
    out: &mut String,
) {
    let bytes = replacement.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let c = bytes[i + 1];
            if c.is_ascii_digit() {
                let mut n: usize = (c - b'0') as usize;
                let mut j = i + 2;
                // Two-digit group numbers only make sense for groups >= 10;
                // python's `\0` is a NUL char, and `\01` style octal is not
                // used by this codebase.
                if n != 0 && j < bytes.len() && bytes[j].is_ascii_digit() {
                    let two = n * 10 + (bytes[j] - b'0') as usize;
                    if two < group_len {
                        n = two;
                        j += 1;
                    }
                }
                if n < group_len {
                    if let Some((start, end)) = group(n) {
                        out.push_str(&text[start..end]);
                    }
                }
                i = j;
                continue;
            }
            let esc = match c {
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'\\' => '\\',
                other => {
                    // Unknown escape: python re raises; be lenient and keep
                    // the two characters literally.
                    out.push('\\');
                    out.push(other as char);
                    i += 2;
                    continue;
                }
            };
            out.push(esc);
            i += 2;
            continue;
        }
        // Copy the literal replacement byte (replacement strings used by
        // this crate are ASCII).
        out.push(bytes[i] as char);
        i += 1;
    }
}

/// `re.sub` with `count` semantics (`Some(1)` = replace first only).
pub fn sub(
    pattern: &str,
    replacement: &str,
    text: &str,
    case_insensitive: bool,
    count: Option<usize>,
) -> Option<String> {
    let limit = count.unwrap_or(usize::MAX);
    with_regex(pattern, Form::Plain, case_insensitive, |c, cell| {
        match &c.digits {
            Some(d) if d.applies(text) => sub_digits(d, replacement, text, limit),
            _ => with_caps(&c.re, cell, |caps| {
                sub_with(&c.re, caps, replacement, text, limit)
            }),
        }
    })
}

fn sub_digits(d: &DigitGroups, replacement: &str, text: &str, limit: usize) -> String {
    let mut out = String::with_capacity(text.len() + replacement.len());
    let mut spans = Vec::with_capacity(d.groups.len() + 1);
    let mut pos = 0usize;
    let mut remaining = limit;
    // Matches are back to back from 0 (see DigitGroups), so there is no
    // unmatched text between them to copy.
    while remaining > 0 && d.match_at(text.len(), pos, &mut spans) {
        expand_replacement(replacement, text, spans.len(), |g| spans[g], &mut out);
        pos = spans[0].expect("whole match").1;
        remaining -= 1;
    }
    out.push_str(&text[pos..]);
    out
}

fn sub_with(
    re: &Regex,
    caps: &mut Captures,
    replacement: &str,
    text: &str,
    limit: usize,
) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pos = 0usize;
    let mut remaining = limit;
    while remaining > 0 && pos <= text.len() {
        re.captures(Input::new(text).span(pos..text.len()), caps);
        let Some(m) = caps.get_match() else { break };
        out.push_str(&text[pos..m.start()]);
        expand_replacement(
            replacement,
            text,
            caps.group_len(),
            |g| caps.get_group(g).map(|s| (s.start, s.end)),
            &mut out,
        );
        remaining -= 1;
        pos = m.end();
        if m.is_empty() {
            // Empty match: python copies the next character and resumes
            // after it. (Python would first retry the same position for a
            // non-empty match, so `sub("|x", "-", "x")` is "---" there and
            // "-x-" here; no pattern in this crate can match empty.)
            let Some(ch) = text[pos..].chars().next() else {
                break;
            };
            out.push(ch);
            pos += ch.len_utf8();
        }
    }
    out.push_str(&text[pos.min(text.len())..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_and_groups() {
        let m = search(r"(\d{3})-(\d+)", "call 555-1234 now", false).expect("match");
        assert_eq!((m.start, m.end), (5, 13));
        assert_eq!(m.start(1), Some(5));
        assert_eq!(m.end(2), Some(13));
        assert!(search(r"(\d{3})-(\d+)", "nope", false).is_none());
    }

    #[test]
    fn invalid_patterns_are_cached_as_misses() {
        for _ in 0..2 {
            assert!(search("(", "(", false).is_none());
            assert!(!fullmatch("(", "(", false));
            assert!(!is_match_here("(", "(", false));
            assert!(get("(", false).is_none());
        }
    }

    #[test]
    fn is_match_here_agrees_with_match_here() {
        for (p, t) in [
            (r"\d+", "12a"),
            (r"\d+", "a12"),
            ("a|ab", "ab"),
            ("", ""),
            ("x", ""),
        ] {
            assert_eq!(
                is_match_here(p, t, false),
                match_here(p, t, false).is_some(),
                "{p} {t}"
            );
        }
    }

    #[test]
    fn plain_and_full_forms_are_cached_separately() {
        // Same pattern string, different compiled forms.
        assert!(search(r"\d", "a1", false).is_some());
        assert!(!fullmatch(r"\d", "a1", false));
        assert!(fullmatch(r"\d", "1", false));
        assert!(search(r"\d", "a1", false).is_some());
    }

    #[test]
    fn concurrent_first_use() {
        let pattern = "concurrent_first_use_[0-9]+";
        std::thread::scope(|s| {
            for i in 0..8 {
                s.spawn(move || {
                    let text = format!("concurrent_first_use_{i}");
                    assert!(fullmatch(pattern, &text, false));
                    assert!(fullmatch(pattern, &text.to_uppercase(), true));
                    assert!(!fullmatch(pattern, &text.to_uppercase(), false));
                });
            }
        });
    }

    #[test]
    fn sub_empty_matches_like_python() {
        // Expected values from CPython 3.13 `re.sub`.
        for (p, r, t, n, want) in [
            ("x*", "-", "abxd", None, "-a-b--d-"),
            ("x*", "-", "ax", None, "-a--"),
            ("x*", "-", "", None, "-"),
            ("a|", "-", "baac", None, "-b---c-"),
            (r"\d*", "<>", "a12b", None, "<>a<><>b<>"),
            ("(?:)", ".", "héllo", None, ".h.é.l.l.o."),
            ("x*", "-", "abxd", Some(2), "-a-bxd"),
        ] {
            assert_eq!(sub(p, r, t, false, n).as_deref(), Some(want), "{p:?} {t:?}");
        }
    }

    #[test]
    fn digit_groups_parse() {
        let d = DigitGroups::parse(r"(\d{2})(\d{3,4})(\d)").expect("digit groups");
        assert_eq!(d.groups, [(2, 2), (3, 4), (1, 1)]);
        assert_eq!((d.sum_lo, d.sum_hi), (6, 7));
        for p in [
            r"\d{3}",
            r"(\d{3})-(\d{4})",
            r"(\d{3,})",
            r"([2-9]\d)",
            r"(\d{0})",
            "",
        ] {
            assert!(DigitGroups::parse(p).is_none(), "{p}");
        }
    }

    #[test]
    fn digit_groups_fast_path_matches_regex() {
        // Every format pattern in the metadata, against digit strings of
        // every length up to 20, through the fast path and the regex.
        use phonenumbers_rs_metadata::structs::RegionMetadata;
        let mut patterns: Vec<&str> = Vec::new();
        let all: Vec<&RegionMetadata> = phonenumbers_rs_metadata::regions()
            .iter()
            .chain(phonenumbers_rs_metadata::short_regions())
            .copied()
            .collect();
        for md in all {
            for f in md.number_format.iter().chain(md.intl_number_format) {
                patterns.push(f.pattern);
            }
        }
        patterns.sort_unstable();
        patterns.dedup();
        assert!(patterns.len() > 200, "only {} patterns", patterns.len());
        let digits = "31415926535897932384";
        for p in patterns {
            let d = DigitGroups::parse(p).unwrap_or_else(|| panic!("not digit groups: {p}"));
            let re = Regex::new(p).expect("compiles");
            let full = Regex::new(&format!("^(?:{p})$")).expect("compiles");
            for len in 0..=digits.len() {
                let t = &digits[..len];
                assert_eq!(d.fullmatch(len), full.is_match(t), "fullmatch {p} {t}");
                let mut caps = re.create_captures();
                re.captures(Input::new(t).anchored(Anchored::Yes), &mut caps);
                let slow = extract(&re, &caps).map(|m| m.groups);
                assert_eq!(d.py_match(len).map(|m| m.groups), slow, "match {p} {t}");
                let rule: String = (1..=d.groups.len()).map(|g| format!("[\\{g}]")).collect();
                let mut caps = re.create_captures();
                assert_eq!(
                    sub_digits(&d, &rule, t, usize::MAX),
                    sub_with(&re, &mut caps, &rule, t, usize::MAX),
                    "sub {p} {t}"
                );
            }
        }
    }

    #[test]
    fn fullmatch_semantics() {
        assert!(fullmatch(r"\d+", "1234", false));
        assert!(!fullmatch(r"\d+", "12a4", false));
        assert!(!fullmatch(r"\d+", "123\n", false)); // strict, like fullmatch
        assert!(fullmatch(r"[A-Z]+", "abc", true));
    }

    #[test]
    fn alternation_prefers_leftmost_first_like_python() {
        // python re: 'a|ab' on "ab" matches just 'a'.
        let m = search("a|ab", "ab", false).unwrap();
        assert_eq!(m.end, 1);
    }

    #[test]
    fn sub_with_groups() {
        assert_eq!(
            sub(r"(\d{3})(\d{4})", r"(\1) \2", "8005551", false, None).as_deref(),
            Some("(800) 5551")
        );
        assert_eq!(
            sub(r"a", "b", "aaa", false, Some(1)).as_deref(),
            Some("baa")
        );
        assert_eq!(sub(r"(\d)", "", "a1b2", false, None).as_deref(), Some("ab"));
    }
}
