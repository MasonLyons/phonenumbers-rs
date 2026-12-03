//! Differential replay: every vector recorded from the real
//! python-phonenumbers (tools/difftest/gen_vectors.py) must produce a
//! byte-identical result from pn-core.
//!
//! Regenerate vectors with:
//!   python3 tools/difftest/gen_vectors.py --out tests/vectors/vectors.jsonl

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use pn_core::parse;
use pn_core::CountryCodeSource;

type V = serde_json::Value;

fn vectors_path() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.push("../../tests/vectors/vectors.jsonl");
    let p = p.canonicalize().unwrap_or(p);
    assert!(p.exists(), "vectors file missing: {p:?}");
    p
}

fn opt_u64(v: &V, key: &str) -> Option<u64> {
    v.get(key).and_then(|x| x.as_u64())
}

fn opt_str<'a>(v: &'a V, key: &str) -> Option<&'a str> {
    v.get(key).and_then(|x| x.as_str())
}

fn src_from_int(i: u8) -> CountryCodeSource {
    match i {
        0 => CountryCodeSource::Unspecified,
        1 => CountryCodeSource::FromNumberWithPlusSign,
        5 => CountryCodeSource::FromNumberWithIdd,
        10 => CountryCodeSource::FromNumberWithoutPlusSign,
        20 => CountryCodeSource::FromDefaultCountry,
        other => panic!("unknown country code source {other}"),
    }
}

#[test]
fn differential_parse_vectors() {
    let text = fs::read_to_string(vectors_path()).unwrap();
    let mut checked = 0usize;
    let mut failures: Vec<String> = Vec::new();

    for (lineno, line) in text.lines().enumerate() {
        if line.is_empty() {
            continue;
        }
        let rec: V = serde_json::from_str(line)
            .unwrap_or_else(|e| panic!("bad vector at line {}: {e}", lineno + 1));
        if rec["step"] != "parse" {
            continue;
        }
        let num = rec["num"].as_str().unwrap();
        let region = rec.get("region").and_then(|r| r.as_str());
        let result = parse(num, region, true);

        let mut mismatch: Option<String> = None;
        if let Some(err) = rec.get("err") {
            match result {
                Ok(n) => mismatch = Some(format!("python errored {}, rust parsed {n:?}", err)),
                Err(e) => {
                    if e.error_type as u8 != err.as_u64().unwrap() as u8 {
                        mismatch = Some(format!(
                            "error type python={} rust={:?}",
                            err, e.error_type
                        ));
                    }
                }
            }
        } else {
            let out = &rec["out"];
            match result {
                Err(e) => mismatch = Some(format!("rust errored {e}")),
                Ok(n) => {
                    let mut expect = HashMap::new();
                    expect.insert("cc", opt_u64(out, "cc"));
                    expect.insert("natl", opt_u64(out, "natl"));
                    if n.country_code != opt_u64(out, "cc").map(|v| v as u32) {
                        mismatch = Some(format!("cc rust={:?} py={:?}", n.country_code, opt_u64(out, "cc")));
                    } else if n.national_number != opt_u64(out, "natl") {
                        mismatch = Some(format!("natl rust={:?} py={:?}", n.national_number, opt_u64(out, "natl")));
                    } else if n.extension.as_deref() != opt_str(out, "ext") {
                        mismatch = Some(format!("ext rust={:?} py={:?}", n.extension, opt_str(out, "ext")));
                    } else if n.italian_leading_zero != out.get("ilz").and_then(|x| x.as_bool()) {
                        mismatch = Some(format!("ilz rust={:?} py={:?}", n.italian_leading_zero, out["ilz"]));
                    } else if n.number_of_leading_zeros != opt_u64(out, "nlz").map(|v| v as u32) {
                        mismatch = Some(format!("nlz rust={:?} py={:?}", n.number_of_leading_zeros, opt_u64(out, "nlz")));
                    } else if n.raw_input.as_deref() != opt_str(out, "raw") {
                        mismatch = Some(format!("raw rust={:?} py={:?}", n.raw_input, opt_str(out, "raw")));
                    } else if n.country_code_source.as_int() as u64 != out["src"].as_u64().unwrap() {
                        mismatch = Some(format!(
                            "src rust={:?} py={}",
                            n.country_code_source, out["src"]
                        ));
                    } else if n.preferred_domestic_carrier_code.as_deref()
                        != opt_str(out, "carrier")
                    {
                        mismatch = Some(format!(
                            "carrier rust={:?} py={:?}",
                            n.preferred_domestic_carrier_code,
                            opt_str(out, "carrier")
                        ));
                    }
                    let _ = expect;
                    // sanity: source maps must round-trip
                    let _ = src_from_int(out["src"].as_u64().unwrap() as u8);
                }
            }
        }
        if let Some(msg) = mismatch {
            failures.push(format!("line {}: num={num:?} region={region:?}: {msg}", lineno + 1));
        }
        checked += 1;
    }

    assert!(checked > 2000, "only {checked} parse vectors checked");
    if !failures.is_empty() {
        let head = failures.iter().take(25).cloned().collect::<Vec<_>>().join("\n");
        panic!(
            "{} differential parse mismatches (of {checked}):\n{head}",
            failures.len()
        );
    }
}

/// Ensure vector file path is valid even when tests run from odd cwds.
#[test]
fn vectors_file_present() {
    assert!(Path::new(&vectors_path()).exists());
}
