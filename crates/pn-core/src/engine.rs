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

use crate::static_cache::{self, StaticCache};
use std::sync::{Arc, LazyLock, OnceLock, RwLock};

use regex_automata::meta::{Cache, Regex};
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
pub(crate) struct FxHasher(u64);

impl Hasher for FxHasher {
    fn write(&mut self, bytes: &[u8]) {
        // Whole words via `chunks_exact`: a variable-length copy per chunk
        // compiles to a `memcpy` call, which made hashing a long metadata
        // pattern cost more than matching it.
        let mut chunks = bytes.chunks_exact(8);
        for chunk in &mut chunks {
            self.add(u64::from_le_bytes(chunk.try_into().expect("8 bytes")));
        }
        let rest = chunks.remainder();
        if !rest.is_empty() {
            let mut word = [0u8; 8];
            word[..rest.len()].copy_from_slice(rest);
            self.add(u64::from_le_bytes(word));
        }
    }

    fn write_u8(&mut self, byte: u8) {
        self.add(u64::from(byte));
    }

    fn write_usize(&mut self, n: usize) {
        self.add(n as u64);
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

impl FxHasher {
    #[inline]
    fn add(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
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
    /// Built on the first boolean match against an all-digit subject;
    /// `None` inside when the pattern has no digit DFA. See [`DigitDfa`].
    dfa: OnceLock<Option<DigitDfa>>,
}

impl Compiled {
    /// The digit DFA for `pattern` (the source this was compiled from,
    /// without the fullmatch wrapper). It is built the first time `text` is
    /// all ASCII digits, so patterns only ever matched against other text
    /// never pay for one.
    fn digit_dfa(&self, pattern: &str, text: &str) -> Option<&DigitDfa> {
        if let Some(dfa) = self.dfa.get() {
            return dfa.as_ref();
        }
        if !text.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        self.dfa.get_or_init(|| DigitDfa::build(pattern)).as_ref()
    }
}

/// `None` caches patterns that fail to compile.
type Slot = Option<Arc<Compiled>>;
type SharedMap = HashMap<Box<str>, Slot, BuildHasherDefault<FxHasher>>;

/// Per-thread cache entry: the shared compiled pattern plus this thread's
/// reusable search state for it.
struct LocalEntry {
    compiled: Slot,
    caps: RefCell<Scratch>,
}

/// One thread's search state for one pattern: a capture buffer and a
/// search cache. With its own cache a thread never touches the regex's
/// shared cache pool, which threads contend on when several search at
/// once. Both are boxed and made on first use to keep entries small: most
/// patterns (validation) never reach the regex, and the map's cache
/// footprint matters more than one allocation per pattern.
#[derive(Default)]
struct Scratch {
    caps: Option<Box<Captures>>,
    cache: Option<Box<Cache>>,
}
type LocalMap = HashMap<Box<str>, LocalEntry, BuildHasherDefault<FxHasher>>;

/// Indexed by `form as usize * 2 + case_insensitive as usize`.
static SHARED: LazyLock<RwLock<[SharedMap; 4]>> = LazyLock::new(Default::default);

thread_local! {
    static LOCAL: RefCell<[LocalMap; 4]> = RefCell::default();
    /// This thread's search state for `'static` patterns, keyed by the
    /// address of their shared [`Compiled`]. Only patterns that reach the
    /// regex get an entry: the digit fast paths need no search state.
    static STATIC_SCRATCH: RefCell<HashMap<usize, Scratch, BuildHasherDefault<FxHasher>>> =
        RefCell::default();
}

/// Compiled forms of `'static` patterns, keyed by address (see
/// [`crate::static_cache`]). Large enough for every metadata pattern in
/// each form.
static STATIC_COMPILED: StaticCache<Slot, { 1 << 15 }> = StaticCache::new();

/// Where a search gets its per-thread [`Scratch`]: a dynamic pattern's
/// entry in [`LOCAL`], or, for a `'static` pattern, [`STATIC_SCRATCH`],
/// looked up only when the regex runs.
#[derive(Clone, Copy)]
enum CapsCell<'a> {
    Local(&'a RefCell<Scratch>),
    Static(&'static Compiled),
}

impl CapsCell<'_> {
    /// Runs `f` with this thread's scratch for the pattern. `f` must not
    /// call back into this module.
    #[inline]
    fn with<R>(self, f: impl FnOnce(&mut Scratch) -> R) -> R {
        match self {
            CapsCell::Local(cell) => f(&mut cell.borrow_mut()),
            CapsCell::Static(c) => STATIC_SCRATCH.with(|map| {
                let mut map = map.borrow_mut();
                f(map.entry(std::ptr::from_ref(c) as usize).or_default())
            }),
        }
    }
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
        dfa: OnceLock::new(),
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
    f: impl FnOnce(&Compiled, CapsCell<'_>) -> R,
) -> Option<R> {
    let idx = slot_index(form, case_insensitive);
    LOCAL.with(|local| {
        if let Some(entry) = local.borrow()[idx].get(pattern) {
            return entry
                .compiled
                .as_deref()
                .map(|c| f(c, CapsCell::Local(&entry.caps)));
        }
        let entry = LocalEntry {
            compiled: shared_slot(pattern, form, case_insensitive),
            caps: RefCell::default(),
        };
        let out = entry
            .compiled
            .as_deref()
            .map(|c| f(c, CapsCell::Local(&entry.caps)));
        local.borrow_mut()[idx].insert(pattern.into(), entry);
        out
    })
}

/// [`with_regex`] for `'static` patterns, keyed by address (see
/// [`STATIC_COMPILED`]). `f` must not call back into this module.
#[inline]
fn with_static<R>(
    pattern: &'static str,
    form: Form,
    case_insensitive: bool,
    f: impl FnOnce(&'static Compiled, CapsCell<'_>) -> R,
) -> Option<R> {
    let idx = slot_index(form, case_insensitive);
    let slot = STATIC_COMPILED.get_or_insert_with(
        static_cache::key_of(pattern.as_ptr(), pattern.len(), idx),
        || shared_slot(pattern, form, case_insensitive),
    );
    let c: &'static Compiled = slot.as_deref()?;
    Some(f(c, CapsCell::Static(c)))
}

/// Runs `f` with this thread's search cache and capture buffer for `re`.
fn with_caps<R>(
    re: &Regex,
    cell: CapsCell<'_>,
    f: impl FnOnce(&mut Cache, &mut Captures) -> R,
) -> R {
    cell.with(|scratch| {
        let Scratch { caps, cache } = scratch;
        let cache = cache.get_or_insert_with(|| Box::new(re.create_cache()));
        f(
            cache,
            caps.get_or_insert_with(|| Box::new(re.create_captures())),
        )
    })
}

/// `re.is_match(input)` using this thread's search cache.
fn is_match_cached(re: &Regex, cell: CapsCell<'_>, input: &Input<'_>) -> bool {
    cell.with(|scratch| {
        let cache = scratch
            .cache
            .get_or_insert_with(|| Box::new(re.create_cache()));
        re.is_match_with(cache, input)
    })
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
        spans.clear();
        spans.resize(self.groups.len() + 1, None);
        self.match_into(len, start, spans)
    }

    /// [`match_at`](Self::match_at) into a slice of exactly
    /// `groups.len() + 1` spans.
    fn match_into(&self, len: usize, start: usize, spans: &mut [Option<(usize, usize)>]) -> bool {
        if len - start < self.sum_lo {
            return false;
        }
        let mut pos = start;
        let mut later_lo = self.sum_lo;
        for (span, &(lo, hi)) in spans[1..].iter_mut().zip(&self.groups) {
            later_lo -= lo;
            let take = hi.min(len - pos - later_lo);
            *span = Some((pos, pos + take));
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

// --- digit DFA fast path -----------------------------------------------------

/// A DFA for one or more patterns, restricted to the ten ASCII digits, for
/// the boolean operations (`fullmatch`, `re.match(...) is not None`) on
/// all-digit subjects. Validation subjects (national numbers) are always
/// ASCII digits.
///
/// It is extracted from regex-automata's own dense DFA for the patterns (so
/// it is exact, not a filter): starting from the anchored start state, every
/// state reachable on `0`..`9` gets a row of ten transitions. Each state
/// also records which patterns match there, as a bitmask (bit `i` is
/// `patterns[i]`; at most 16 patterns). regex-automata reports matches one
/// byte late, hence two masks:
///
/// * `now`: patterns with a match ending just before the digit that led
///   here (for prefix matching);
/// * `eoi`: patterns with a match ending here if the subject ends here.
///
/// Built without Unicode and case-sensitive: both only change what
/// non-digit text matches, and the DFA only ever sees ASCII digits. Patterns whose
/// digit DFA would exceed [`DigitDfa::MAX_STATES`] keep using the regex.
pub(crate) struct DigitDfa {
    /// `trans[state][digit]`; state 0 is the dead state (all zeros).
    trans: Box<[[u16; 10]]>,
    now: Box<[u16]>,
    eoi: Box<[u16]>,
    start: u16,
}

impl DigitDfa {
    const MAX_STATES: usize = 8192;

    fn build(pattern: &str) -> Option<Self> {
        Self::build_many(&[pattern])
    }

    /// One DFA for all of `patterns` (at most 16).
    pub(crate) fn build_many(patterns: &[&str]) -> Option<Self> {
        use regex_automata::dfa::{dense, Automaton, StartKind};
        use regex_automata::util::primitives::StateID;
        use regex_automata::util::start;
        use regex_automata::MatchKind;

        if patterns.is_empty() || patterns.len() > 16 {
            return None;
        }
        let dfa = dense::Builder::new()
            .configure(
                dense::Config::new()
                    .start_kind(StartKind::Anchored)
                    .match_kind(MatchKind::All)
                    .dfa_size_limit(Some(16 << 20))
                    .determinize_size_limit(Some(16 << 20)),
            )
            .syntax(syntax::Config::new().unicode(false).utf8(false))
            .build_many(patterns)
            .ok()?;
        let start = dfa
            .start_state(&start::Config::new().anchored(Anchored::Yes))
            .ok()?;
        let mask = |id: StateID| -> u16 {
            if !dfa.is_match_state(id) {
                return 0;
            }
            (0..dfa.match_len(id)).fold(0, |m, i| m | 1 << dfa.match_pattern(id, i).as_usize())
        };

        // Number the states reachable from `start` on digits, breadth first.
        let mut index: HashMap<StateID, u16, BuildHasherDefault<FxHasher>> = HashMap::default();
        let mut order = vec![StateID::ZERO]; // placeholder for the dead state
        let mut intern = |id: StateID, order: &mut Vec<StateID>| -> Option<u16> {
            if dfa.is_dead_state(id) {
                return Some(0);
            }
            if dfa.is_quit_state(id) {
                return None;
            }
            if let Some(&i) = index.get(&id) {
                return Some(i);
            }
            if order.len() >= Self::MAX_STATES {
                return None;
            }
            let i = u16::try_from(order.len()).ok()?;
            index.insert(id, i);
            order.push(id);
            Some(i)
        };
        let start = intern(start, &mut order)?;
        let mut trans = vec![[0u16; 10]];
        let (mut now, mut eoi) = (vec![0u16], vec![0u16]);
        let mut next = 1;
        while next < order.len() {
            let id = order[next];
            let mut row = [0u16; 10];
            for (slot, d) in row.iter_mut().zip(b'0'..=b'9') {
                *slot = intern(dfa.next_state(id, d), &mut order)?;
            }
            trans.push(row);
            now.push(mask(id));
            eoi.push(mask(dfa.next_eoi_state(id)));
            next += 1;
        }
        Some(Self {
            trans: trans.into(),
            now: now.into(),
            eoi: eoi.into(),
            start,
        })
    }

    /// Bitmask of the patterns that fullmatch `text`, or `None` if `text` is
    /// not all ASCII digits. (The digit check is part of the walk rather
    /// than a separate pass: validation subjects are short.)
    #[inline]
    pub(crate) fn fullmatches(&self, text: &[u8]) -> Option<u16> {
        let mut s = usize::from(self.start);
        for &b in text {
            let d = b.wrapping_sub(b'0');
            if d > 9 {
                return None;
            }
            // The dead state loops to itself with an empty mask, so there is
            // no early exit: a later non-digit must still report `None`.
            s = usize::from(self.trans[s][usize::from(d)]);
        }
        Some(self.eoi[s])
    }

    /// For `text` of ASCII digits: the patterns that match some prefix of
    /// it (python `re.match`), and those that fullmatch it. `None` if `text`
    /// is not all ASCII digits.
    #[inline]
    pub(crate) fn prefix_and_full_matches(&self, text: &[u8]) -> Option<(u16, u16)> {
        let mut s = usize::from(self.start);
        let mut prefix = 0u16;
        for &b in text {
            let d = b.wrapping_sub(b'0');
            if d > 9 {
                return None;
            }
            s = usize::from(self.trans[s][usize::from(d)]);
            // Matches ending just before this digit.
            prefix |= self.now[s];
        }
        // Matches ending at the end of the text.
        let full = self.eoi[s];
        Some((prefix | full, full))
    }

    /// Rewrites the match masks: pattern `i` becomes the bits `bits[i]`.
    pub(crate) fn remap_masks(&mut self, bits: &[u16]) {
        let remap = |m: u16| {
            bits.iter()
                .enumerate()
                .filter(|&(i, _)| m & (1 << i) != 0)
                .fold(0, |acc, (_, &b)| acc | b)
        };
        for m in self.now.iter_mut().chain(self.eoi.iter_mut()) {
            *m = remap(*m);
        }
    }

    /// `re.fullmatch(pattern, text)` for a single-pattern DFA, or `None` if
    /// `text` is not all ASCII digits.
    #[inline]
    fn fullmatch(&self, text: &[u8]) -> Option<bool> {
        self.fullmatches(text).map(|m| m != 0)
    }

    /// `re.match(pattern, text) is not None` for a single-pattern DFA, or
    /// `None` if `text` is not all ASCII digits.
    #[inline]
    fn prefix_match(&self, text: &[u8]) -> Option<bool> {
        if !text.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let mut s = usize::from(self.start);
        for &b in text {
            s = usize::from(self.trans[s][usize::from(b - b'0')]);
            if s == 0 {
                return Some(false);
            }
            if self.now[s] != 0 {
                return Some(true);
            }
        }
        Some(self.eoi[s] != 0)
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

fn captures_in(c: &Compiled, cell: CapsCell<'_>, input: Input<'_>) -> Option<PyMatch> {
    with_caps(&c.re, cell, |cache, caps| {
        c.re.search_captures_with(cache, &input, caps);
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
        match_here_in(c, cell, pattern, text)
    })?
}

/// `c` is `pattern` in [`Form::Plain`].
fn match_here_in(c: &Compiled, cell: CapsCell<'_>, pattern: &str, text: &str) -> Option<PyMatch> {
    if let Some(d) = &c.digits {
        if d.applies(text) {
            return d.py_match(text.len());
        }
    } else if c
        .digit_dfa(pattern, text)
        .and_then(|dfa| dfa.prefix_match(text.as_bytes()))
        == Some(false)
    {
        // No match on an all-digit subject: the usual answer for national
        // prefixes, which most numbers don't start with. Only a match
        // needs the capturing search.
        return None;
    }
    captures_in(c, cell, Input::new(text).anchored(Anchored::Yes))
}

/// `re.match(...) is not None` without computing capture groups.
pub fn is_match_here(pattern: &str, text: &str, case_insensitive: bool) -> bool {
    with_regex(pattern, Form::Plain, case_insensitive, |c, cell| {
        is_match_here_in(c, cell, pattern, text)
    })
    .unwrap_or(false)
}

/// `re.fullmatch`: the whole subject must match.
pub fn fullmatch(pattern: &str, text: &str, case_insensitive: bool) -> bool {
    with_regex(pattern, Form::Full, case_insensitive, |c, cell| {
        fullmatch_in(c, cell, pattern, text)
    })
    .unwrap_or(false)
}

/// [`fullmatch`] (case-sensitive) for a pattern that lives for the whole
/// program, such as metadata. Its compiled form is cached by address, so
/// the lookup neither hashes nor compares the pattern text, which for long
/// metadata patterns cost more than the match itself.
pub fn fullmatch_static(pattern: &'static str, text: &str) -> bool {
    fullmatch_static_ci(pattern, text, false)
}

/// [`fullmatch_static`] with a case-sensitivity flag.
pub(crate) fn fullmatch_static_ci(
    pattern: &'static str,
    text: &str,
    case_insensitive: bool,
) -> bool {
    with_static(pattern, Form::Full, case_insensitive, |c, cell| {
        fullmatch_in(c, cell, pattern, text)
    })
    .unwrap_or(false)
}

/// [`search`] for a `'static` pattern; see [`fullmatch_static`].
pub(crate) fn search_static(
    pattern: &'static str,
    text: &str,
    case_insensitive: bool,
) -> Option<PyMatch> {
    with_static(pattern, Form::Plain, case_insensitive, |c, cell| {
        match &c.digits {
            // The leftmost match, if any, starts at 0 (see DigitGroups).
            Some(d) if d.applies(text) => d.py_match(text.len()),
            _ => captures_in(c, cell, Input::new(text).anchored(Anchored::No)),
        }
    })?
}

/// [`search_at`] for a `'static` pattern; see [`fullmatch_static`].
pub(crate) fn search_at_static(
    pattern: &'static str,
    text: &str,
    case_insensitive: bool,
    pos: usize,
) -> Option<PyMatch> {
    if pos > text.len() {
        return None;
    }
    with_static(pattern, Form::Plain, case_insensitive, |c, cell| {
        captures_in(
            c,
            cell,
            Input::new(text)
                .span(pos..text.len())
                .anchored(Anchored::No),
        )
    })?
}

/// Where python `re.match(pattern, text)` ends, for a short metadata
/// pattern such as an international prefix. On an all-digit `text` the
/// pattern's digit DFA rules out a match without the regex, the usual
/// case: few numbers start with an international prefix.
pub(crate) fn match_end_static(pattern: &'static str, text: &str) -> Option<usize> {
    with_static(pattern, Form::Plain, false, |c, cell| {
        if c.digits.is_none()
            && c.digit_dfa(pattern, text)
                .and_then(|dfa| dfa.prefix_match(text.as_bytes()))
                == Some(false)
        {
            return None;
        }
        let input = Input::new(text).anchored(Anchored::Yes);
        cell.with(|scratch| {
            let cache = scratch
                .cache
                .get_or_insert_with(|| Box::new(c.re.create_cache()));
            c.re.search_with(cache, &input).map(|m| m.end())
        })
    })?
}

/// The bounds of python `pattern.match(text, pos)` for a `'static`
/// pattern: a match starting exactly at byte `pos`, with the rest of `text`
/// as context. Without capture groups, which lets the regex use its fastest
/// engines.
pub(crate) fn match_bounds_at_static(
    pattern: &'static str,
    text: &str,
    case_insensitive: bool,
    pos: usize,
) -> Option<(usize, usize)> {
    if pos > text.len() {
        return None;
    }
    with_static(pattern, Form::Plain, case_insensitive, |c, cell| {
        let input = Input::new(text)
            .span(pos..text.len())
            .anchored(Anchored::Yes);
        cell.with(|scratch| {
            let cache = scratch
                .cache
                .get_or_insert_with(|| Box::new(c.re.create_cache()));
            c.re.search_with(cache, &input)
                .map(|m| (m.start(), m.end()))
        })
    })?
}

/// [`match_here`] for a `'static` pattern; see [`fullmatch_static`].
pub(crate) fn match_here_static(
    pattern: &'static str,
    text: &str,
    case_insensitive: bool,
) -> Option<PyMatch> {
    with_static(pattern, Form::Plain, case_insensitive, |c, cell| {
        match_here_in(c, cell, pattern, text)
    })?
}

/// [`sub`] for a `'static` pattern; see [`fullmatch_static`].
pub(crate) fn sub_static(
    pattern: &'static str,
    replacement: &str,
    text: &str,
    case_insensitive: bool,
    count: Option<usize>,
) -> Option<String> {
    let limit = count.unwrap_or(usize::MAX);
    with_static(pattern, Form::Plain, case_insensitive, |c, cell| {
        sub_in(c, cell, replacement, text, limit)
    })
}

/// `re.sub(pattern, replacement, text)` for a `'static` pattern (all
/// matches, case-sensitive), appended to `out`, which must hold UTF-8.
/// `false`, with `out` unchanged, if the pattern does not compile.
pub(crate) fn sub_static_into(
    pattern: &'static str,
    replacement: &str,
    text: &str,
    out: &mut Vec<u8>,
) -> bool {
    with_static(pattern, Form::Plain, false, |c, cell| match &c.digits {
        Some(d) if d.applies(text) => sub_digits_into(d, replacement, text, usize::MAX, out),
        _ => {
            let s = with_caps(&c.re, cell, |cache, caps| {
                sub_with(&c.re, cache, caps, replacement, text, usize::MAX)
            });
            out.extend_from_slice(s.as_bytes());
        }
    })
    .is_some()
}

/// [`is_match_here`] (case-sensitive) for a pattern that lives for the
/// whole program; see [`fullmatch_static`].
pub fn is_match_here_static(pattern: &'static str, text: &str) -> bool {
    with_static(pattern, Form::Plain, false, |c, cell| {
        is_match_here_in(c, cell, pattern, text)
    })
    .unwrap_or(false)
}

/// `c` is `pattern` in [`Form::Plain`].
fn is_match_here_in(c: &Compiled, cell: CapsCell<'_>, pattern: &str, text: &str) -> bool {
    if let Some(d) = &c.digits {
        if d.applies(text) {
            return text.len() >= d.sum_lo;
        }
    } else if let Some(m) = c
        .digit_dfa(pattern, text)
        .and_then(|dfa| dfa.prefix_match(text.as_bytes()))
    {
        return m;
    }
    is_match_cached(&c.re, cell, &Input::new(text).anchored(Anchored::Yes))
}

/// `c` is `pattern` in [`Form::Full`].
fn fullmatch_in(c: &Compiled, cell: CapsCell<'_>, pattern: &str, text: &str) -> bool {
    if let Some(d) = &c.digits {
        if d.applies(text) {
            return d.fullmatch(text.len());
        }
    } else if let Some(m) = c
        .digit_dfa(pattern, text)
        .and_then(|dfa| dfa.fullmatch(text.as_bytes()))
    {
        return m;
    }
    is_match_cached(&c.re, cell, &Input::new(text))
}

#[derive(Clone, Copy)]
enum ReplacementPart {
    Literal(&'static [u8]),
    Byte(u8),
    Group { first: u8, second: Option<u8> },
}

/// A parsed replacement template owned by a cached digit-format plan.
struct ReplacementPlan {
    parts: Vec<ReplacementPart>,
}

impl ReplacementPlan {
    fn build(replacement: &'static str) -> Self {
        let bytes = replacement.as_bytes();
        let mut parts = Vec::new();
        let mut literal_start = 0;
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] != b'\\' {
                i += 1;
                continue;
            }
            if literal_start < i {
                parts.push(ReplacementPart::Literal(&bytes[literal_start..i]));
            }
            if i + 1 == bytes.len() {
                parts.push(ReplacementPart::Byte(b'\\'));
                i += 1;
                literal_start = i;
                continue;
            }
            let escaped = bytes[i + 1];
            if escaped.is_ascii_digit() {
                let second = if escaped != b'0'
                    && i + 2 < bytes.len()
                    && bytes[i + 2].is_ascii_digit()
                {
                    Some(bytes[i + 2] - b'0')
                } else {
                    None
                };
                parts.push(ReplacementPart::Group {
                    first: escaped - b'0',
                    second,
                });
                // Keep a possible second digit in the token. Execution
                // emits it when the two-digit reference is invalid here.
                i += 2 + usize::from(second.is_some());
            } else {
                match escaped {
                    b'n' => {
                        parts.push(ReplacementPart::Byte(b'\n'));
                        i += 2;
                    }
                    b'r' => {
                        parts.push(ReplacementPart::Byte(b'\r'));
                        i += 2;
                    }
                    b't' => {
                        parts.push(ReplacementPart::Byte(b'\t'));
                        i += 2;
                    }
                    b'\\' => {
                        parts.push(ReplacementPart::Byte(b'\\'));
                        i += 2;
                    }
                    _ => {
                        parts.push(ReplacementPart::Byte(b'\\'));
                        i += 1;
                    }
                }
            }
            literal_start = i;
        }
        if literal_start < bytes.len() {
            parts.push(ReplacementPart::Literal(&bytes[literal_start..]));
        }
        Self { parts }
    }
}

fn expand_replacement_plan(
    plan: &ReplacementPlan,
    text: &str,
    spans: &[Option<(usize, usize)>],
    out: &mut Vec<u8>,
) {
    let group_len = spans.len();
    let text = text.as_bytes();
    for part in &plan.parts {
        match *part {
            ReplacementPart::Literal(literal) => out.extend_from_slice(literal),
            ReplacementPart::Byte(byte) => out.push(byte),
            ReplacementPart::Group { first, second } => {
                let two = second.map(|digit| usize::from(first) * 10 + usize::from(digit));
                let use_two = first != 0 && two.is_some_and(|group| group < group_len);
                let group = if use_two {
                    two.expect("checked above")
                } else {
                    usize::from(first)
                };
                if group < group_len {
                    if let Some((start, end)) = spans[group] {
                        out.extend_from_slice(&text[start..end]);
                    }
                }
                if !use_two {
                    if let Some(digit) = second {
                        out.push(b'0' + digit);
                    }
                }
            }
        }
    }
}

/// Expand a python-style replacement template (`\1`..`\99`, `\\`, `\n`,
/// `\t`, `\r`) against a match's capture groups, appending UTF-8 to `out`.
///
/// Bytes of the template other than these escapes are copied as they are,
/// so non-ASCII text in a template (a user's `format_by_pattern` format)
/// comes through unchanged. Escapes are a backslash and one ASCII
/// character, so they never split a multi-byte character, and group spans
/// fall on character boundaries of `text`: `out` stays valid UTF-8.
#[inline]
fn expand_replacement(
    replacement: &str,
    text: &str,
    group_len: usize,
    group: impl Fn(usize) -> Option<(usize, usize)>,
    out: &mut Vec<u8>,
) {
    let bytes = replacement.as_bytes();
    let text = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b != b'\\' || i + 1 == bytes.len() {
            out.push(b);
            i += 1;
            continue;
        }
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
                    out.extend_from_slice(&text[start..end]);
                }
            }
            i = j;
            continue;
        }
        match c {
            b'n' => out.push(b'\n'),
            b'r' => out.push(b'\r'),
            b't' => out.push(b'\t'),
            b'\\' => out.push(b'\\'),
            _ => {
                // Unknown escape: python re raises; be lenient and keep the
                // backslash. What follows it is copied as ordinary text.
                out.push(b'\\');
                i += 1;
                continue;
            }
        }
        i += 2;
    }
}

/// `out`, which [`expand_replacement`] and copies of whole-character
/// slices of `str`s built, as a `String`.
#[inline]
pub(crate) fn into_string(out: Vec<u8>) -> String {
    debug_assert!(std::str::from_utf8(&out).is_ok());
    // SAFETY: see `expand_replacement`; every other byte comes from a
    // `str`, sliced on character boundaries.
    unsafe { String::from_utf8_unchecked(out) }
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
        sub_in(c, cell, replacement, text, limit)
    })
}

/// `c` is the pattern in [`Form::Plain`].
fn sub_in(c: &Compiled, cell: CapsCell<'_>, replacement: &str, text: &str, limit: usize) -> String {
    match &c.digits {
        Some(d) if d.applies(text) => sub_digits(d, replacement, text, limit),
        _ => with_caps(&c.re, cell, |cache, caps| {
            sub_with(&c.re, cache, caps, replacement, text, limit)
        }),
    }
}

fn sub_digits(d: &DigitGroups, replacement: &str, text: &str, limit: usize) -> String {
    let mut out = Vec::with_capacity(text.len() + replacement.len());
    sub_digits_into(d, replacement, text, limit, &mut out);
    into_string(out)
}

/// [`sub_digits`], appended to `out`.
#[inline]
fn sub_digits_into(
    d: &DigitGroups,
    replacement: &str,
    text: &str,
    limit: usize,
    out: &mut Vec<u8>,
) {
    // Metadata formats have at most a handful of groups: keep their spans
    // on the stack.
    let mut stack = [None; 16];
    let mut heap = Vec::new();
    let spans: &mut [Option<(usize, usize)>] = if d.groups.len() < stack.len() {
        &mut stack[..d.groups.len() + 1]
    } else {
        heap.resize(d.groups.len() + 1, None);
        &mut heap
    };
    let mut pos = 0usize;
    let mut remaining = limit;
    // Matches are back to back from 0 (see DigitGroups), so there is no
    // unmatched text between them to copy.
    while remaining > 0 && d.match_into(text.len(), pos, spans) {
        expand_replacement(replacement, text, spans.len(), |g| spans[g], out);
        pos = spans[0].expect("whole match").1;
        remaining -= 1;
    }
    out.extend_from_slice(&text.as_bytes()[pos..]);
}

fn sub_digits_into_plan(
    d: &DigitGroups,
    plan: &ReplacementPlan,
    text: &str,
    out: &mut Vec<u8>,
) {
    let mut stack = [None; 16];
    let mut heap = Vec::new();
    let spans: &mut [Option<(usize, usize)>] = if d.groups.len() < stack.len() {
        &mut stack[..d.groups.len() + 1]
    } else {
        heap.resize(d.groups.len() + 1, None);
        &mut heap
    };
    let mut pos = 0usize;
    while d.match_into(text.len(), pos, spans) {
        expand_replacement_plan(plan, text, spans, out);
        pos = spans[0].expect("whole match").1;
    }
    out.extend_from_slice(&text.as_bytes()[pos..]);
}

/// A digit-group pattern and its parsed replacement, cached with a format
/// list. The caller must confirm that `text` contains only ASCII digits.
pub(crate) struct DigitFormat {
    groups: DigitGroups,
    replacement: ReplacementPlan,
}

impl DigitFormat {
    pub(crate) fn new(pattern: &'static str, replacement: &'static str) -> Option<Self> {
        Some(Self {
            groups: DigitGroups::parse(pattern)?,
            replacement: ReplacementPlan::build(replacement),
        })
    }

    pub(crate) fn substitute_into_confirmed(&self, text: &str, out: &mut Vec<u8>) {
        sub_digits_into_plan(&self.groups, &self.replacement, text, out);
    }
}

fn sub_with(
    re: &Regex,
    cache: &mut Cache,
    caps: &mut Captures,
    replacement: &str,
    text: &str,
    limit: usize,
) -> String {
    let mut out = Vec::with_capacity(text.len());
    let mut pos = 0usize;
    let mut remaining = limit;
    while remaining > 0 && pos <= text.len() {
        re.search_captures_with(cache, &Input::new(text).span(pos..text.len()), caps);
        let Some(m) = caps.get_match() else { break };
        out.extend_from_slice(&text.as_bytes()[pos..m.start()]);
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
            out.extend_from_slice(&text.as_bytes()[pos..pos + ch.len_utf8()]);
            pos += ch.len_utf8();
        }
    }
    out.extend_from_slice(&text.as_bytes()[pos.min(text.len())..]);
    into_string(out)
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
                    sub_with(&re, &mut re.create_cache(), &mut caps, &rule, t, usize::MAX),
                    "sub {p} {t}"
                );
            }
        }
    }

    #[test]
    fn replacement_plan_matches_expand_replacement() {
        let text = "123456";
        let rules: &[&'static str] = &[
            r"\1 \2",
            r"(\1)-\2",
            r"\12",
            r"\01",
            r"\99",
            r"\q",
            r"\\1",
            "a\\nb\\tc\\rd",
            "trailing\\",
            "é\\1",
        ];
        for &rule in rules {
            let plan = ReplacementPlan::build(rule);
            for group_len in 1..=4 {
                let spans: Vec<_> = (0..group_len)
                    .map(|g| {
                        if g == 0 {
                            Some((0, text.len()))
                        } else if g % 2 == 0 {
                            None
                        } else {
                            Some((g - 1, g))
                        }
                    })
                    .collect();
                let mut expected = Vec::new();
                expand_replacement(rule, text, group_len, |g| spans[g], &mut expected);
                let mut actual = Vec::new();
                expand_replacement_plan(&plan, text, &spans, &mut actual);
                assert_eq!(actual, expected, "rule {rule:?} group_len {group_len}");
            }
        }
    }

    /// Every pattern in the metadata, with the digit strings its region's
    /// example numbers suggest.
    fn metadata_patterns() -> Vec<(&'static str, Vec<&'static str>)> {
        use phonenumbers_rs_metadata::structs::RegionMetadata;
        let mut by_pattern: HashMap<&'static str, Vec<&'static str>> = HashMap::new();
        let all: Vec<&RegionMetadata> = phonenumbers_rs_metadata::regions()
            .iter()
            .chain(phonenumbers_rs_metadata::short_regions())
            .copied()
            .collect();
        for md in all {
            let descs = [
                Some(md.general_desc),
                md.fixed_line,
                md.mobile,
                md.toll_free,
                md.premium_rate,
                md.shared_cost,
                md.personal_number,
                md.voip,
                md.pager,
                md.uan,
                md.voicemail,
                md.no_international_dialling,
                md.short_code,
                md.standard_rate,
                md.carrier_specific,
                md.sms_services,
            ];
            let examples: Vec<&str> = descs
                .iter()
                .flatten()
                .filter_map(|d| d.example_number)
                .collect();
            let mut patterns: Vec<&str> = descs
                .iter()
                .flatten()
                .filter_map(|d| d.national_number_pattern)
                .collect();
            patterns.extend(md.leading_digits);
            patterns.extend(md.international_prefix);
            patterns.extend(md.national_prefix_for_parsing);
            for f in md.number_format.iter().chain(md.intl_number_format) {
                patterns.push(f.pattern);
                patterns.extend(f.leading_digits_pattern);
            }
            for p in patterns {
                by_pattern.entry(p).or_default().extend(&examples);
            }
        }
        let mut out: Vec<_> = by_pattern.into_iter().collect();
        out.sort_unstable();
        out
    }

    #[test]
    fn digit_dfa_matches_regex() {
        // For every metadata pattern, the digit DFA (when it builds) must
        // agree with the regex on fullmatch and prefix match. Candidates:
        // every string of up to 3 digits; each example number of the
        // pattern's region, its prefixes, its one-digit substitutions and
        // one-digit extensions; and random strings of up to 18 digits.
        let mut rng = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = move || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        let (mut built, mut fallback, mut max_states, mut checked) = (0, 0, 0, 0usize);
        for (p, examples) in metadata_patterns() {
            let Some(dfa) = DigitDfa::build(p) else {
                fallback += 1;
                continue;
            };
            built += 1;
            max_states = max_states.max(dfa.eoi.len());
            let plain = Regex::new(p).expect("compiles");
            let full = Regex::new(&format!("^(?:{p})$")).expect("compiles");
            let mut cands: Vec<String> = Vec::new();
            for len in 0..=3u32 {
                for n in 0..10u32.pow(len) {
                    cands.push(format!("{n:0w$}", w = len as usize));
                }
            }
            let mut examples = examples;
            examples.sort_unstable();
            examples.dedup();
            for ex in examples {
                for i in 0..=ex.len() {
                    cands.push(ex[..i].to_string());
                    for d in '0'..='9' {
                        let mut s = ex.to_string();
                        if i < ex.len() {
                            s.replace_range(i..=i, d.encode_utf8(&mut [0; 4]));
                        } else {
                            s.push(d);
                        }
                        cands.push(s);
                    }
                }
            }
            for _ in 0..300 {
                let len = (next() % 19) as usize;
                cands.push(
                    (0..len)
                        .map(|_| char::from(b'0' + (next() % 10) as u8))
                        .collect(),
                );
            }
            for t in &cands {
                let b = t.as_bytes();
                assert_eq!(
                    dfa.fullmatch(b),
                    Some(full.is_match(t.as_str())),
                    "fullmatch /{p}/ {t}"
                );
                assert_eq!(
                    dfa.prefix_match(b),
                    Some(plain.is_match(Input::new(t).anchored(Anchored::Yes))),
                    "match /{p}/ {t}"
                );
                checked += 1;
            }
        }
        println!("digit DFAs: {built} built, {fallback} fall back to the regex, max {max_states} states, {checked} strings checked");
        assert!(built > 2000, "only {built} digit DFAs built");
        assert!(
            fallback * 100 <= built,
            "{fallback} patterns have no digit DFA"
        );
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
    fn sub_keeps_non_ascii_replacement_text() {
        // Digit-group fast path and regex path alike: python copies the
        // template's characters as they are.
        assert_eq!(
            sub(
                r"(\d{3})(\d{4})",
                "\\1\u{2013}\\2 \u{260E}",
                "8005551",
                false,
                None
            )
            .as_deref(),
            Some("800\u{2013}5551 \u{260E}")
        );
        assert_eq!(
            sub(r"(\w+)-(\w+)", "\\2\u{b7}\\1", "ab-cd", false, None).as_deref(),
            Some("cd\u{b7}ab")
        );
        // A backslash before a non-ASCII character is kept, and the
        // character with it.
        assert_eq!(
            sub(r"(\d{3})", "\\\u{e9}\\1", "123", false, None).as_deref(),
            Some("\\\u{e9}123")
        );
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
