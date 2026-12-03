//! Python-`re`-compatible regex facade on top of `regex-automata`.
//!
//! Metadata and engine patterns are python-dialect regexes with python match
//! semantics: leftmost-first alternation preference (as opposed to
//! leftmost-longest), `search`/`match`/`fullmatch` flavours, and `re.sub`
//! replacement strings with `\1`..`\99` group references. Compiled engines
//! are memoised globally.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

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

type Key = (String, bool);

fn cache() -> &'static Mutex<HashMap<Key, Option<Arc<Regex>>>> {
    static CACHE: OnceLock<Mutex<HashMap<Key, Option<Arc<Regex>>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Compiled (memoised) engine; `None` when the pattern does not compile.
pub fn get(pattern: &str, case_insensitive: bool) -> Option<Arc<Regex>> {
    let key = (pattern.to_string(), case_insensitive);
    let mut guard = cache().lock().expect("engine regex cache lock");
    if let Some(existing) = guard.get(&key) {
        return existing.clone();
    }
    let built = Regex::builder()
        .syntax(syntax::Config::new().case_insensitive(case_insensitive))
        .build(pattern)
        .ok()
        .map(Arc::new);
    guard.insert(key, built.clone());
    built
}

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

/// `re.search`: leftmost match anywhere.
pub fn search(pattern: &str, text: &str, case_insensitive: bool) -> Option<PyMatch> {
    let re = get(pattern, case_insensitive)?;
    let mut caps = re.create_captures();
    re.captures(Input::new(text).anchored(Anchored::No), &mut caps);
    extract(&re, &caps)
}

/// `re.search(pattern, text[pos:])` — leftmost match at or after `pos`.
pub fn search_at(pattern: &str, text: &str, case_insensitive: bool, pos: usize) -> Option<PyMatch> {
    if pos > text.len() {
        return None;
    }
    let re = get(pattern, case_insensitive)?;
    let mut caps = re.create_captures();
    re.captures(
        Input::new(text)
            .span(pos..text.len())
            .anchored(Anchored::No),
        &mut caps,
    );
    extract(&re, &caps)
}

/// `re.match`: anchored at the start of the subject.
pub fn match_here(pattern: &str, text: &str, case_insensitive: bool) -> Option<PyMatch> {
    let re = get(pattern, case_insensitive)?;
    let mut caps = re.create_captures();
    re.captures(Input::new(text).anchored(Anchored::Yes), &mut caps);
    extract(&re, &caps)
}

/// `re.fullmatch`: the whole subject must match. Implemented by wrapping the
/// pattern with `^(?:...)$` (regex-crate `$` is strict end-of-text, which
/// matches python `fullmatch`, not python `$` semantics).
pub fn fullmatch(pattern: &str, text: &str, case_insensitive: bool) -> bool {
    let wrapped = format!("^(?:{pattern})$");
    let Some(re) = get(&wrapped, case_insensitive) else {
        return false;
    };
    re.is_match(text)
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
    let re = get(pattern, case_insensitive)?;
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
    Some(out)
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
