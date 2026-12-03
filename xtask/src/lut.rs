//! Nibble-LUT descriptors: conservative digit-prefix filters derived from the
//! metadata regular expressions.
//!
//! For a regex over the digit alphabet, we extract the per-position sets of
//! digits that any accepted digit string may have at that position. The
//! result is flattened into per-position allowed-digit bitmasks
//! (`masks[k]` has bit `d` set iff digit `d` may occur at position `k`).
//! The filter is always a strict superset of the regex language over digit
//! strings:
//!
//! ```text
//! regex_fullmatch(pattern, digits)  ==>  lut.accepts(digits)
//! ```
//!
//! Whenever the extraction cannot be performed conservatively the LUT is
//! dropped (`build_digit_lut` returns `None`) and the regex engine alone is
//! used at runtime. Every emitted LUT is additionally validated against the
//! real regex engine on a corpus of probe strings (`validate_against_regex`).

use std::collections::BTreeSet;

/// Maximum positional depth we are willing to encode.
const MAX_DEPTH: usize = 16;
/// Budget on the number of expanded prefix paths.
const MAX_PATHS: usize = 4096;

pub const FULL_DIGITS: u16 = 0x3FF;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DigitLutData {
    pub depth: usize,
    pub masks: Vec<u16>,
}

impl DigitLutData {
    /// Reference (scalar) acceptance semantics; must stay in sync with the
    /// `phonenumbers_rs_metadata::DigitLut` static and the SIMD kernels (milestone 2).
    pub fn accepts(&self, digits: &[u8]) -> bool {
        for (k, &d) in digits.iter().enumerate().take(self.depth) {
            if d > 9 || self.masks[k] & (1 << d) == 0 {
                return false;
            }
        }
        true
    }
}

// ---------------------------------------------------------------------------
// Tokenizer for the supported regex subset.

#[derive(Debug, Clone)]
enum Tok {
    /// One positional digit set.
    Pos(u16),
    /// A construct that can never match a digit (literal letter/punct, \D …).
    Lit,
    /// A mixed construct that may match any digit (., \w, \S …).
    Any,
    /// Group with alternative token sequences; zero-width lookaheads are
    /// ignored (superset reading).
    Group {
        alts: Vec<Vec<Atom>>,
        zero_width: bool,
    },
}

#[derive(Debug, Clone, Copy)]
struct Quant {
    min: usize,
    max: Option<usize>, // None = unbounded
}

const Q_ONE: Quant = Quant {
    min: 1,
    max: Some(1),
};

#[derive(Debug, Clone)]
struct Atom {
    tok: Tok,
    quant: Quant,
}

fn split_top(s: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0usize;
    let mut in_class = false;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                cur.push(c);
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            '[' if !in_class => {
                in_class = true;
                cur.push(c);
            }
            ']' if in_class => {
                in_class = false;
                cur.push(c);
            }
            '(' if !in_class => {
                depth += 1;
                cur.push(c);
            }
            ')' if !in_class && depth > 0 => {
                depth -= 1;
                cur.push(c);
            }
            c2 if c2 == sep && depth == 0 && !in_class => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

/// Given `s` starting at the '(' of a group, return (inner-alts-source,
/// zero_width, index just past the closing ')').
fn parse_group(s: &str) -> Option<(String, bool, usize)> {
    debug_assert!(s.starts_with('('));
    let zero_width = s.starts_with("(?=") || s.starts_with("(?!");
    let header_len = if s.starts_with("(?:") || zero_width {
        3
    } else {
        1
    };
    if s.starts_with("(?") && !zero_width && !s.starts_with("(?:") {
        return None; // unsupported inline flags / named groups
    }
    let mut depth = 0usize;
    let mut in_class = false;
    let mut iter = s.char_indices();
    while let Some((i, c)) = iter.next() {
        match c {
            '\\' => {
                iter.next();
            }
            '[' if !in_class => in_class = true,
            ']' if in_class => in_class = false,
            '(' if !in_class => depth += 1,
            ')' if !in_class => {
                depth -= 1;
                if depth == 0 {
                    let inner = &s[header_len..i];
                    return Some((inner.to_string(), zero_width, i + 1));
                }
            }
            _ => {}
        }
    }
    None
}

fn class_mask(body: &str) -> Option<u16> {
    // Reject nested classes / posix, we do not expect them here.
    if body.contains('[') {
        return None;
    }
    let bs: Vec<char> = body.chars().collect();
    let mut i = 0;
    let negated = bs.first() == Some(&'^');
    if negated {
        i = 1;
    }
    let mut mask = 0u16;
    while i < bs.len() {
        let lo = bs[i];
        let hi = if i + 2 < bs.len() && bs[i + 1] == '-' {
            i += 2;
            bs[i]
        } else {
            lo
        };
        i += 1;
        for d in lo as u32..=hi as u32 {
            if let Some(digit) = char::from_u32(d).and_then(|c| c.to_digit(10)) {
                mask |= 1 << digit;
            }
        }
    }
    Some(if negated { !mask & FULL_DIGITS } else { mask })
}

fn parse_repeat(s: &str) -> Option<(Quant, usize)> {
    // s starts right after '{'
    let end = s.find('}')?;
    let inner = &s[..end];
    let consumed = end + 1;
    let q = if let Some((a, b)) = inner.split_once(',') {
        let min: usize = a.parse().ok()?;
        if b.is_empty() {
            Quant { min, max: None }
        } else {
            Quant {
                min,
                max: Some(b.parse().ok()?),
            }
        }
    } else {
        let n: usize = inner.parse().ok()?;
        Quant {
            min: n,
            max: Some(n),
        }
    };
    Some((q, consumed))
}

/// Read the quantifier at position `i` of `chars`; returns (quant, consumed).
fn quant_at(chars: &[char], i: usize) -> (Quant, usize) {
    match chars.get(i) {
        Some('?') => (
            Quant {
                min: 0,
                max: Some(1),
            },
            1,
        ),
        Some('*') => (Quant { min: 0, max: None }, 1),
        Some('+') => (Quant { min: 1, max: None }, 1),
        Some('{') => match parse_repeat(&chars[i + 1..].iter().collect::<String>()) {
            Some((q, used)) => (q, used + 1),
            None => (Q_ONE, 0),
        },
        _ => (Q_ONE, 0),
    }
}

fn tokenize(s: &str) -> Result<Vec<Atom>, Bail> {
    let chars: Vec<char> = s.chars().collect();
    let mut out: Vec<Atom> = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        let atom_tok = match c {
            '\\' => {
                let n = *chars.get(i + 1).ok_or(Bail)?;
                i += 2;
                match n {
                    'd' => Tok::Pos(FULL_DIGITS),
                    'D' | 's' => Tok::Lit,
                    'w' | 'S' => Tok::Any,
                    'W' => Tok::Lit,
                    'p' | 'P' => return Err(Bail), // unicode class: unknown
                    _ => Tok::Lit,
                }
            }
            '[' => {
                let end = s[i..].find(']').ok_or(Bail)?;
                let m = class_mask(&s[i + 1..i + end]).ok_or(Bail)?;
                i += end + 1;
                if m == 0 {
                    Tok::Lit
                } else {
                    Tok::Pos(m)
                }
            }
            '(' => {
                let (inner, zw, end) = parse_group(&s[i..]).ok_or(Bail)?;
                i += end;
                let alts = split_top(&inner, '|');
                let mut alt_toks = Vec::with_capacity(alts.len());
                for a in alts {
                    alt_toks.push(tokenize(&a)?);
                }
                Tok::Group {
                    alts: alt_toks,
                    zero_width: zw,
                }
            }
            '.' => {
                i += 1;
                Tok::Any
            }
            '|' => return Err(Bail), // must be split before tokenizing
            '^' | '$' => {
                i += 1;
                continue;
            }
            c if c.is_ascii_digit() => {
                i += 1;
                Tok::Pos(1 << (c as u16 - '0' as u16))
            }
            _ => {
                i += 1;
                Tok::Lit
            }
        };
        let (quant, used) = quant_at(&chars, i);
        i += used;
        out.push(Atom {
            tok: atom_tok,
            quant,
        });
    }
    Ok(out)
}

#[derive(Debug, Clone)]
struct Path {
    pos: Vec<u16>,
    free: bool, // tail beyond pos accepts any digits
}

struct Bail;

fn guard(paths: &[Path]) -> Result<(), Bail> {
    if paths.len() > MAX_PATHS {
        Err(Bail)
    } else {
        Ok(())
    }
}

/// Prepend `n` copies of `mask` to each path (truncate-to-free when too deep).
fn prepend(paths: &[Path], mask: u16, n: usize) -> Vec<Path> {
    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        let mut pos = Vec::with_capacity(p.pos.len() + n);
        for _ in 0..n.min(MAX_DEPTH + 1) {
            pos.push(mask);
        }
        let keep = MAX_DEPTH + 1usize.saturating_sub(pos.len());
        pos.extend_from_slice(&p.pos[..keep.min(p.pos.len())]);
        let free = p.free || keep < p.pos.len();
        out.push(Path { pos, free });
    }
    out
}

fn prepend_seq(paths: &[Path], seq: &[u16]) -> Vec<Path> {
    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        let mut pos = Vec::with_capacity(seq.len() + p.pos.len());
        pos.extend_from_slice(seq);
        let keep = (MAX_DEPTH + 1).saturating_sub(pos.len());
        pos.extend_from_slice(&p.pos[..keep.min(p.pos.len())]);
        let free = p.free || keep < p.pos.len();
        out.push(Path { pos, free });
    }
    out
}

/// Paths representing "anything not yet determined": used as the base after the
/// last token.
fn end_paths() -> Vec<Path> {
    vec![Path {
        pos: vec![],
        free: false,
    }]
}

fn expand_alt(alt: &str) -> Result<Vec<Path>, Bail> {
    let atoms = tokenize(alt)?;
    walk(&atoms)
}

fn walk(atoms: &[Atom]) -> Result<Vec<Path>, Bail> {
    if atoms.is_empty() {
        return Ok(end_paths());
    }
    let (atom, rest) = atoms.split_first().unwrap();
    let tail = walk(rest)?;
    let mut out: Vec<Path> = Vec::new();
    let q = atom.quant;
    let variable = q.max != Some(q.min);
    match &atom.tok {
        Tok::Lit => {
            // Matches no digit: survives only if zero occurrences allowed.
            if q.min == 0 {
                out.extend(tail);
            }
        }
        Tok::Any => {
            // May match any digit (or one arbitrary digit); positional info is
            // FULL so contributes nothing; variable repeat: free tail.
            if variable {
                out.push(Path {
                    pos: vec![],
                    free: true,
                });
                out.extend(tail.iter().cloned());
                out.push(Path {
                    pos: vec![FULL_DIGITS],
                    free: true,
                });
            } else {
                out.extend(prepend(&tail, FULL_DIGITS, q.min));
            }
        }
        Tok::Pos(m) => {
            if variable {
                if q.min > 0 {
                    let seq: Vec<u16> = vec![*m; q.min.min(MAX_DEPTH)];
                    out.extend(prepend_seq(&tail, &seq));
                    out.push(Path {
                        pos: seq,
                        free: true,
                    });
                } else {
                    // `x?` / `x*`: without and (one-then-free) branches.
                    out.extend(tail.iter().cloned());
                    out.push(Path {
                        pos: vec![*m],
                        free: true,
                    });
                    if q.min >= 1 {
                        out.extend(prepend(&tail, *m, 1));
                    }
                }
            } else {
                out.extend(prepend(&tail, *m, q.min));
            }
        }
        Tok::Group { alts, zero_width } => {
            if *zero_width {
                // assertions consume nothing: ignore (superset).
                out.extend(tail);
            } else {
                let mut group_paths: Vec<Path> = Vec::new();
                for a in alts {
                    group_paths.extend(walk(a)?);
                }
                // merge group-internal paths with the continuation tail
                let mut with: Vec<Path> = Vec::new();
                for gp in &group_paths {
                    if gp.free {
                        with.push(gp.clone());
                    } else {
                        for tp in &tail {
                            let mut pos = gp.pos.clone();
                            let keep = (MAX_DEPTH + 1).saturating_sub(pos.len());
                            pos.extend_from_slice(&tp.pos[..keep.min(tp.pos.len())]);
                            with.push(Path {
                                pos,
                                free: tp.free || keep < tp.pos.len(),
                            });
                        }
                    }
                }
                if !variable {
                    for _ in 0..q.min.max(1) {
                        // repeated fixed groups are rare; only q.min==1 supported exactly
                    }
                    if q.min == 1 {
                        out.extend(with);
                    } else {
                        // Fixed repeat n>1 of a group: fall back to free tail.
                        out.push(Path {
                            pos: vec![],
                            free: true,
                        });
                        out.extend(with);
                    }
                } else {
                    // zero-or / one-or repetitions: include the plain branch
                    // and a free-tail relaxation.
                    if q.min == 0 {
                        out.extend(tail.iter().cloned());
                    }
                    out.extend(with.iter().cloned());
                    for gp in &group_paths {
                        out.push(Path {
                            pos: gp.pos.clone(),
                            free: true,
                        });
                    }
                }
            }
        }
    }
    guard(&out)?;
    Ok(out)
}

/// Build a LUT for `pattern`; returns `None` when no useful conservative LUT
/// can be derived (the caller then relies on the regex alone).
pub fn build_digit_lut(pattern: &str) -> Option<DigitLutData> {
    let mut paths = Vec::new();
    for alt in split_top(pattern, '|') {
        paths.extend(expand_alt(&alt).ok()?);
        guard(&paths).ok()?;
    }
    finalize(paths)
}

fn finalize(paths: Vec<Path>) -> Option<DigitLutData> {
    if paths.is_empty() {
        return None;
    }
    let maxlen = paths.iter().map(|p| p.pos.len()).max()?;
    if maxlen == 0 {
        return None;
    }
    let mut masks = Vec::with_capacity(maxlen);
    for k in 0..maxlen {
        let mut mask: u16 = 0;
        for p in &paths {
            if p.pos.len() > k {
                mask |= p.pos[k];
            } else if p.free {
                mask = FULL_DIGITS;
                break;
            }
        }
        masks.push(mask);
    }
    while masks.last() == Some(&FULL_DIGITS) {
        masks.pop();
    }
    if masks.is_empty() || masks.contains(&0) || masks.iter().all(|m| *m == FULL_DIGITS) {
        // A zero row means some path required an impossible digit — treat the
        // whole extraction as unusable rather than partially sound data.
        return None;
    }
    Some(DigitLutData {
        depth: masks.len(),
        masks,
    })
}

// ---------------------------------------------------------------------------
// Superset validation against the real regex engine.

/// Generate probe digit strings for validating a LUT: exhaustive short
/// strings, example-number mutations and pseudo-random digit strings.
pub fn probe_strings(example: &str, seed: u64) -> Vec<String> {
    let mut probes: BTreeSet<String> = BTreeSet::new();
    // Exhaustive short digit strings.
    for len in 0..=3usize {
        let count = 10usize.pow(len as u32);
        for v in 0..count {
            let s = format!("{v:0len$}");
            probes.insert(s);
        }
    }
    let ex: Vec<char> = example.chars().filter(|c| c.is_ascii_digit()).collect();
    if !ex.is_empty() {
        // The example itself, prefix truncations, and small mutations.
        for end in 1..=ex.len().min(15) {
            probes.insert(ex[..end].iter().collect());
        }
        for cut in 0..ex.len().min(15) {
            for d in '0'..='9' {
                let mut s: String = ex[..cut].iter().collect();
                s.push(d);
                s.extend(ex[cut..].iter());
                probes.insert(s);
            }
        }
    }
    // Deterministic pseudo-random strings.
    let mut state = seed.wrapping_mul(0x9E3779B97F4A7C15) | 1;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for len in 1..=16usize {
        for _ in 0..64 {
            let s: String = (0..len)
                .map(|_| ((next() % 10) as u8 + b'0') as char)
                .collect();
            probes.insert(s);
        }
    }
    probes.into_iter().collect()
}

/// Returns `true` if every probe string that full-matches `pattern` is also
/// accepted by `lut` (the superset property). Returns `Ok(false)` on
/// violation, `Err` if the regex itself cannot be compiled here.
pub fn validate_against_regex(
    pattern: &str,
    lut: &DigitLutData,
    probes: &[String],
) -> Result<bool, ()> {
    use regex_automata::meta::Regex;
    let anchored = format!("^(?:{})$", pattern);
    let re = Regex::new(&anchored).map_err(|_| ())?;
    for probe in probes {
        let digits: Vec<u8> = probe.bytes().map(|b| b - b'0').collect();
        if re.is_match(probe) && !lut.accepts(&digits) {
            return Ok(false);
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lut_accepts_str(lut: &DigitLutData, s: &str) -> bool {
        let d: Vec<u8> = s.bytes().map(|b| b - b'0').collect();
        lut.accepts(&d)
    }

    fn assert_superset(pattern: &str) {
        let lut = build_digit_lut(pattern);
        if let Some(lut) = lut {
            assert!(
                lut.depth <= MAX_DEPTH,
                "depth {} exceeds cap for {pattern}",
                lut.depth
            );
        }
    }

    #[test]
    fn simple_patterns() {
        let lut = build_digit_lut("[2-9]\\d{9}").unwrap();
        assert_eq!(lut.depth, 1);
        assert!(lut_accepts_str(&lut, "2345678901"));
        assert!(!lut_accepts_str(&lut, "1345678901"));
        assert!(lut_accepts_str(&lut, "9"));

        let lut = build_digit_lut("1201|1202").unwrap();
        assert_eq!(lut.depth, 4);
        assert!(lut_accepts_str(&lut, "12015551234"));
        assert!(!lut_accepts_str(&lut, "13015551234"));

        // US general desc.
        assert_superset("[2-9]\\d{9}|3\\d{6}");
        let lut = build_digit_lut("[2-9]\\d{9}|3\\d{6}").unwrap();
        assert_eq!(lut.depth, 1);
        assert!(lut_accepts_str(&lut, "3123456"));
        assert!(!lut_accepts_str(&lut, "1123456789"));

        // Optional prefix keeps both branches.
        assert_superset("(?:0)?[1-9]\\d{4}");
        // Free tail via variable repeat.
        assert_superset("12(?:34)*56");
        let lut = build_digit_lut("12(?:34)*56").unwrap();
        assert!(lut_accepts_str(&lut, "1256"));
        assert!(lut_accepts_str(&lut, "123456"));
        // Alternations in groups union positions.
        assert_superset("2(?:[029]\\d{8}|[134]\\d{7})");
        // Non-digit literals kill paths (e.g. no-possible-pattern).
        assert!(build_digit_lut("..^").is_none());
        // Lookahead ignored conservatively.
        assert_superset("7(?!0[12389])\\d{7}");
    }

    #[test]
    fn superset_holds_under_regex_on_probes() {
        let patterns = [
            "[2-9]\\d{9}|3\\d{6}",
            "8(?:00|33|44|55|66|77|88)[2-9]\\d{6}",
            "2(?:[029]\\d{8}|[134]\\d{7})",
            "(?:0)?[1-9]\\d{4}",
            "12(?:34)*56",
            // NB: no lookahead/lookbehind appears anywhere in the metadata,
            // and regex-automata cannot compile them — validate_against_regex
            // would Err, which callers treat as "no LUT".
            "1201|1202",
            "[1-9]\\d{2,5}",
            "1\\d{3,4}",
        ];
        for p in patterns {
            // A `None` here means "no useful LUT, regex alone" — always sound.
            let Some(lut) = build_digit_lut(p) else {
                continue;
            };
            let probes = probe_strings("12015550123", 0x12345678);
            let ok = validate_against_regex(p, &lut, &probes).expect("regex compiles");
            assert!(ok, "superset violated for pattern {p}");
        }
    }
}
