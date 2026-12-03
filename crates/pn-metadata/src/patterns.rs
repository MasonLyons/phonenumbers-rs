//! Memoised regex engine shared by the whole engine: metadata patterns are
//! Python-dialect regular expressions, compiled on demand and cached behind a
//! lock.
//!
//! Two match modes are provided:
//! * [`full_match`] — `re.fullmatch` semantics;
//! * [`partial_match_anchored`] — "the subject could still grow into a full
//!   match when extended on the right" (python's partial-number checks),
//!   implemented with a half-match over a hybrid lazy DFA.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use regex_automata::hybrid::dfa::{Cache, DFA};
use regex_automata::meta::Regex;
use regex_automata::{Anchored, Input};

/// Regex compilation error (metadata patterns are expected to compile; this
/// only surfaces for unexpected dialect constructs such as look-around,
/// which do not occur in libphonenumber metadata).
#[derive(Debug)]
pub struct RegexError {
    pub pattern: String,
    pub message: String,
}

impl std::fmt::Display for RegexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "regex {:?}: {}", self.pattern, self.message)
    }
}

impl std::error::Error for RegexError {}

struct Entry {
    full: Regex,
    dfa: DFA,
    cache: Mutex<Cache>,
}

fn cache() -> &'static Mutex<HashMap<String, Option<Arc<Entry>>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<Arc<Entry>>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Returns a cached compiled engine; `None` if the pattern cannot compile.
fn get_entry(pattern: &str) -> Option<Arc<Entry>> {
    let mut guard = cache().lock().expect("regex cache lock");
    if let Some(existing) = guard.get(pattern) {
        return existing.clone();
    }
    // `full` must only accept whole-subject matches (`re.fullmatch`); the
    // regex crate's `$` is strict end-of-text, unlike python's.
    let entry = Regex::new(&format!("^(?:{pattern})$"))
        .ok()
        .and_then(|full| {
            let dfa = DFA::new(pattern).ok()?;
            let cache = dfa.create_cache();
            Some(Arc::new(Entry {
                full,
                dfa,
                cache: Mutex::new(cache),
            }))
        });
    guard.insert(pattern.to_string(), entry.clone());
    entry
}

fn err(pattern: &str) -> RegexError {
    RegexError {
        pattern: pattern.to_string(),
        message: "pattern cannot be compiled by the regex engine".to_string(),
    }
}

/// `re.fullmatch` semantics over the digit alphabet: the whole subject must
/// match.
pub fn full_match(pattern: &str, text: &str) -> Result<bool, RegexError> {
    let entry = get_entry(pattern).ok_or_else(|| err(pattern))?;
    Ok(entry.full.is_match(text))
}

/// Returns whether `text`, interpreted as starting at position 0, could
/// still grow (by appending more digits) into a full match of `pattern` —
/// i.e. true when a full match already exists *or* the pattern is still
/// live. This is the equivalent of python's `re.match(pat, subject)` on an
/// unfinished number.
pub fn partial_match_anchored(pattern: &str, text: &str) -> Result<bool, RegexError> {
    let entry = get_entry(pattern).ok_or_else(|| err(pattern))?;
    let mut cache = entry.cache.lock().expect("dfa cache lock");
    let input = Input::new(text).anchored(Anchored::Yes);
    let mut state = entry
        .dfa
        .start_state_forward(&mut cache, &input)
        .map_err(|_| err(pattern))?;
    for &b in text.as_bytes() {
        state = entry
            .dfa
            .next_state(&mut cache, state, b)
            .map_err(|_| err(pattern))?;
        if state.is_dead() {
            return Ok(false);
        }
    }
    // Any live state means some continuation completes an anchored match
    // (match states included: the empty continuation already full-matches).
    // Dead states can never recover.
    Ok(!state.is_dead())
}
