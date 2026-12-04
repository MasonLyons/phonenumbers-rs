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

/// `None` caches patterns that fail to compile.
type Slot = Option<Arc<Regex>>;
type PatternMap = HashMap<Box<str>, Slot, BuildHasherDefault<FxHasher>>;
/// Indexed by `form as usize * 2 + case_insensitive as usize`.
type Maps = [PatternMap; 4];

static SHARED: LazyLock<RwLock<Maps>> = LazyLock::new(Default::default);

thread_local! {
    static LOCAL: RefCell<Maps> = RefCell::default();
}

fn slot_index(form: Form, case_insensitive: bool) -> usize {
    form as usize * 2 + usize::from(case_insensitive)
}

fn build(pattern: &str, form: Form, case_insensitive: bool) -> Slot {
    let source;
    let pattern = match form {
        Form::Plain => pattern,
        Form::Full => {
            // regex-automata's `$` is strict end-of-text, which is python
            // `fullmatch` semantics (not python `$`).
            source = format!("^(?:{pattern})$");
            &source
        }
    };
    Regex::builder()
        .syntax(syntax::Config::new().case_insensitive(case_insensitive))
        .build(pattern)
        .ok()
        .map(Arc::new)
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

/// Runs `f` with the compiled form of `pattern`; `None` if it does not
/// compile. `f` must not call back into this module.
fn with_regex<R>(
    pattern: &str,
    form: Form,
    case_insensitive: bool,
    f: impl FnOnce(&Regex) -> R,
) -> Option<R> {
    let idx = slot_index(form, case_insensitive);
    LOCAL.with(|local| {
        if let Some(slot) = local.borrow()[idx].get(pattern) {
            return slot.as_deref().map(f);
        }
        let slot = shared_slot(pattern, form, case_insensitive);
        let out = slot.as_deref().map(f);
        local.borrow_mut()[idx].insert(pattern.into(), slot);
        out
    })
}

/// Compiled (memoised) engine; `None` when the pattern does not compile.
pub fn get(pattern: &str, case_insensitive: bool) -> Option<Arc<Regex>> {
    with_regex(pattern, Form::Plain, case_insensitive, |_| ())?;
    shared_slot(pattern, Form::Plain, case_insensitive)
}

// --- python `re` operations -------------------------------------------------

fn extract(re: &Regex, caps: &regex_automata::util::captures::Captures) -> Option<PyMatch> {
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

fn captures_in(re: &Regex, input: Input<'_>) -> Option<PyMatch> {
    let mut caps = re.create_captures();
    re.captures(input, &mut caps);
    extract(re, &caps)
}

/// `re.search`: leftmost match anywhere.
pub fn search(pattern: &str, text: &str, case_insensitive: bool) -> Option<PyMatch> {
    with_regex(pattern, Form::Plain, case_insensitive, |re| {
        captures_in(re, Input::new(text).anchored(Anchored::No))
    })?
}

/// `re.search(pattern, text[pos:])` — leftmost match at or after `pos`.
pub fn search_at(pattern: &str, text: &str, case_insensitive: bool, pos: usize) -> Option<PyMatch> {
    if pos > text.len() {
        return None;
    }
    with_regex(pattern, Form::Plain, case_insensitive, |re| {
        captures_in(
            re,
            Input::new(text)
                .span(pos..text.len())
                .anchored(Anchored::No),
        )
    })?
}

/// `re.match`: anchored at the start of the subject.
pub fn match_here(pattern: &str, text: &str, case_insensitive: bool) -> Option<PyMatch> {
    with_regex(pattern, Form::Plain, case_insensitive, |re| {
        captures_in(re, Input::new(text).anchored(Anchored::Yes))
    })?
}

/// `re.match(...) is not None` without computing capture groups.
pub fn is_match_here(pattern: &str, text: &str, case_insensitive: bool) -> bool {
    with_regex(pattern, Form::Plain, case_insensitive, |re| {
        re.is_match(Input::new(text).anchored(Anchored::Yes))
    })
    .unwrap_or(false)
}

/// `re.fullmatch`: the whole subject must match.
pub fn fullmatch(pattern: &str, text: &str, case_insensitive: bool) -> bool {
    with_regex(pattern, Form::Full, case_insensitive, |re| {
        re.is_match(text)
    })
    .unwrap_or(false)
}

/// Expand a python-style replacement template (`\1`..`\99`, `\\`, `\n`,
/// `\t`, `\r`) against a match's capture groups.
fn expand_replacement(
    replacement: &str,
    text: &str,
    caps: &regex_automata::util::captures::Captures,
) -> String {
    let mut out = String::with_capacity(replacement.len());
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
                    if two < caps.group_len() {
                        n = two;
                        j += 1;
                    }
                }
                if n < caps.group_len() {
                    if let Some(span) = caps.get_group(n) {
                        out.push_str(&text[span.start..span.end]);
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
    out
}

/// `re.sub` with `count` semantics (`Some(1)` = replace first only).
pub fn sub(
    pattern: &str,
    replacement: &str,
    text: &str,
    case_insensitive: bool,
    count: Option<usize>,
) -> Option<String> {
    with_regex(pattern, Form::Plain, case_insensitive, |re| {
        sub_with(re, replacement, text, count)
    })
}

fn sub_with(re: &Regex, replacement: &str, text: &str, count: Option<usize>) -> String {
    let limit = count.unwrap_or(usize::MAX);
    let mut caps = re.create_captures();
    let mut out = String::with_capacity(text.len());
    let mut pos = 0usize;
    let mut remaining = limit;
    while remaining > 0 && pos <= text.len() {
        re.captures(Input::new(text).span(pos..text.len()), &mut caps);
        let Some(m) = caps.get_match() else { break };
        out.push_str(&text[pos..m.start()]);
        out.push_str(&expand_replacement(replacement, text, &caps));
        pos = if m.end() == m.start() {
            // Zero-width match: python advances one character after
            // substituting.
            let next = text[m.end()..]
                .chars()
                .next()
                .map(|c| m.end() + c.len_utf8())
                .unwrap_or(m.end());
            if next == m.end() {
                break;
            }
            next
        } else {
            m.end()
        };
        remaining -= 1;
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
