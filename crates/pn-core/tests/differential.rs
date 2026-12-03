//! Differential replay: every vector recorded from the real
//! python-phonenumbers (tools/difftest/gen_vectors.py) must produce a
//! byte-identical result from pn-core.
//!
//! Regenerate vectors with:
//!   python3 tools/difftest/gen_vectors.py --out tests/vectors/vectors.jsonl

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use phonenumbers_rs::format::{
    format_in_original_format, format_national_number_with_carrier_code,
    format_national_number_with_preferred_carrier_code, format_number,
    format_number_for_mobile_dialing, format_out_of_country_calling_number,
    format_out_of_country_keeping_alpha_chars, PhoneNumberFormat,
};
use phonenumbers_rs::parse;
use phonenumbers_rs::validation::{
    is_possible_number_with_reason, is_valid_number, number_type, region_code_for_number,
};
use phonenumbers_rs::CountryCodeSource;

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
        if rec["step"] == "find" {
            if let Some(msg) = check_find(&rec) {
                failures.push(format!(
                    "line {} find text={:?}: {msg}",
                    lineno + 1,
                    rec["text"].as_str().unwrap()
                ));
            }
            checked += 1;
            continue;
        }
        if rec["step"] == "geo" {
            if let Some(msg) = check_geo(&rec) {
                failures.push(format!(
                    "line {} geo num={:?} region={:?}: {msg}",
                    lineno + 1,
                    rec["num"].as_str().unwrap(),
                    rec.get("region").and_then(|r| r.as_str())
                ));
            }
            checked += 1;
            continue;
        }
        if rec["step"] == "aytf" {
            if let Some(msg) = check_aytf(&rec) {
                failures.push(format!(
                    "line {} aytf seq={:?} region={:?}: {msg}",
                    lineno + 1,
                    rec["seq"].as_str().unwrap(),
                    rec.get("region").and_then(|r| r.as_str())
                ));
            }
            checked += 1;
            continue;
        }
        if rec["step"] == "fmt" {
            if let Some(msg) = check_fmt(&rec) {
                failures.push(format!(
                    "line {} fmt num={:?} region={:?}: {msg}",
                    lineno + 1,
                    rec["num"].as_str().unwrap(),
                    rec.get("region").and_then(|r| r.as_str())
                ));
            }
            checked += 1;
            continue;
        }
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
                        mismatch =
                            Some(format!("error type python={} rust={:?}", err, e.error_type));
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
                        mismatch = Some(format!(
                            "cc rust={:?} py={:?}",
                            n.country_code,
                            opt_u64(out, "cc")
                        ));
                    } else if n.national_number != opt_u64(out, "natl") {
                        mismatch = Some(format!(
                            "natl rust={:?} py={:?}",
                            n.national_number,
                            opt_u64(out, "natl")
                        ));
                    } else if n.extension.as_deref() != opt_str(out, "ext") {
                        mismatch = Some(format!(
                            "ext rust={:?} py={:?}",
                            n.extension,
                            opt_str(out, "ext")
                        ));
                    } else if n.italian_leading_zero != out.get("ilz").and_then(|x| x.as_bool()) {
                        mismatch = Some(format!(
                            "ilz rust={:?} py={:?}",
                            n.italian_leading_zero, out["ilz"]
                        ));
                    } else if n.number_of_leading_zeros != opt_u64(out, "nlz").map(|v| v as u32) {
                        mismatch = Some(format!(
                            "nlz rust={:?} py={:?}",
                            n.number_of_leading_zeros,
                            opt_u64(out, "nlz")
                        ));
                    } else if n.raw_input.as_deref() != opt_str(out, "raw") {
                        mismatch = Some(format!(
                            "raw rust={:?} py={:?}",
                            n.raw_input,
                            opt_str(out, "raw")
                        ));
                    } else if n.country_code_source.as_int() as u64 != out["src"].as_u64().unwrap()
                    {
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
            failures.push(format!(
                "line {}: num={num:?} region={region:?}: {msg}",
                lineno + 1
            ));
        }
        checked += 1;
    }

    assert!(checked > 2000, "only {checked} parse vectors checked");
    if !failures.is_empty() {
        let head = failures
            .iter()
            .take(25)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n");
        panic!(
            "{} differential parse mismatches (of {checked}):\n{head}",
            failures.len()
        );
    }
}

fn check_fmt(rec: &V) -> Option<String> {
    let num = rec["num"].as_str().unwrap();
    let region = rec.get("region").and_then(|r| r.as_str());
    let n = match parse(num, region, true) {
        Ok(n) => n,
        Err(e) => return Some(format!("rust parse failed: {e}")),
    };
    let out = &rec["out"];
    let mut cmp: Vec<(String, String)> = vec![
        ("e164".into(), format_number(&n, PhoneNumberFormat::E164)),
        (
            "intl".into(),
            format_number(&n, PhoneNumberFormat::International),
        ),
        (
            "natl".into(),
            format_number(&n, PhoneNumberFormat::National),
        ),
        ("rfc".into(), format_number(&n, PhoneNumberFormat::Rfc3966)),
        (
            "carrier".into(),
            format_national_number_with_carrier_code(&n, "123"),
        ),
        (
            "prefcarrier".into(),
            format_national_number_with_preferred_carrier_code(&n, "456"),
        ),
        ("orig:US".into(), format_in_original_format(&n, "US")),
        ("orig:GB".into(), format_in_original_format(&n, "GB")),
    ];
    for r in ["US", "GB", "DE", "NZ", "MX", "BR", "JP", "FR", "ZZ", "001"] {
        cmp.push((
            format!("ooc:{r}"),
            format_out_of_country_calling_number(&n, r),
        ));
        cmp.push((
            format!("ooca:{r}"),
            format_out_of_country_keeping_alpha_chars(&n, r),
        ));
        cmp.push((
            format!("md:{r}"),
            format_number_for_mobile_dialing(&n, r, true),
        ));
        cmp.push((
            format!("mdx:{r}"),
            format_number_for_mobile_dialing(&n, r, false),
        ));
    }
    for (key, got) in cmp {
        let expected = out[&key].as_str().unwrap_or("<missing>");
        if expected != got {
            return Some(format!("{key}: rust={got:?} py={expected:?}"));
        }
    }
    let ty = out["type"].as_i64().unwrap() as i32;
    if number_type(&n) as i32 != ty {
        return Some(format!("type: rust={:?} py={ty}", number_type(&n)));
    }
    if is_valid_number(&n) != out["valid"].as_bool().unwrap() {
        return Some("valid mismatch".into());
    }
    let reason = is_possible_number_with_reason(&n) as i64;
    if reason != out["possible"].as_i64().unwrap() {
        return Some(format!("possible: rust={reason} py={}", out["possible"]));
    }
    let rc = region_code_for_number(&n);
    let py_rc = out["rc4n"].as_str();
    if rc != py_rc {
        return Some(format!("rc4n: rust={rc:?} py={py_rc:?}"));
    }
    None
}

fn check_find(rec: &V) -> Option<String> {
    use phonenumbers_rs::format::PhoneNumberFormat;
    use phonenumbers_rs::matcher::{find_numbers, Leniency};
    let text = rec["text"].as_str().unwrap();
    let region = rec.get("region").and_then(|r| r.as_str());
    let leniency = match rec["leniency"].as_str().unwrap() {
        "POSSIBLE" => Leniency::Possible,
        "VALID" => Leniency::Valid,
        "STRICT_GROUPING" => Leniency::StrictGrouping,
        _ => Leniency::ExactGrouping,
    };
    if rec.get("error").is_some() {
        return Some("python raised".to_string());
    }
    let got = find_numbers(text, region, leniency, 65535, 1);
    let expected = rec["matches"].as_array().unwrap();
    if got.len() != expected.len() {
        let got_raw: Vec<&str> = got.iter().map(|m| m.raw_string.as_str()).collect();
        let exp_raw: Vec<&str> = expected
            .iter()
            .map(|e| e["raw"].as_str().unwrap_or("?"))
            .collect();
        return Some(format!(
            "count {} != {} rust={got_raw:?} py={exp_raw:?}",
            got.len(),
            expected.len()
        ));
    }
    for (m, e) in got.iter().zip(expected.iter()) {
        let (es, ee) = (e["start"].as_u64().unwrap(), e["end"].as_u64().unwrap());
        if m.start as u64 != es
            || m.end() as u64 != ee
            || m.raw_string != e["raw"].as_str().unwrap()
            || format_number(&m.number, PhoneNumberFormat::E164) != e["e164"].as_str().unwrap()
        {
            return Some(format!(
                "match {:?}@{}..{} != py {:?}@{}..{} ({}) e164 {} vs {}",
                m.raw_string,
                m.start,
                m.end(),
                e["raw"].as_str().unwrap_or("?"),
                es,
                ee,
                e["e164"].as_str().unwrap_or("?"),
                format_number(&m.number, PhoneNumberFormat::E164),
                e["e164"].as_str().unwrap_or("?")
            ));
        }
    }
    None
}

fn check_geo(rec: &V) -> Option<String> {
    use phonenumbers_rs::geodata::{
        carrier_name_for_number, carrier_safe_display_name, country_name_for_number,
        description_for_number, description_for_valid_number, time_zones_for_number,
    };
    let num = rec["num"].as_str().unwrap();
    let region = rec.get("region").and_then(|r| r.as_str());
    let n = match parse(num, region, true) {
        Ok(n) => n,
        Err(e) => return Some(format!("rust parse failed: {e}")),
    };
    let out = &rec["out"];
    let mut cmp: Vec<(String, String)> = Vec::new();
    for lang in ["en", "fr", "ja", "zh"] {
        cmp.push((
            format!("desc:{lang}"),
            description_for_number(&n, lang, None, None),
        ));
        cmp.push((
            format!("cname:{lang}"),
            country_name_for_number(&n, lang, None, None),
        ));
    }
    cmp.push((
        "desc_us:en".into(),
        description_for_valid_number(&n, "en", None, Some("US")),
    ));
    cmp.push((
        "carrier:en".into(),
        carrier_name_for_number(&n, "en", None, None),
    ));
    cmp.push((
        "safe:en".into(),
        carrier_safe_display_name(&n, "en", None, None),
    ));
    cmp.push(("tz".into(), time_zones_for_number(&n).join(",")));
    for (key, got) in cmp {
        let expected = out[&key].as_str().unwrap_or("<missing>");
        if expected != got {
            return Some(format!("{key}: rust={got:?} py={expected:?}"));
        }
    }
    None
}

fn check_aytf(rec: &V) -> Option<String> {
    use phonenumbers_rs::as_you_type::AsYouTypeFormatter;
    let seq = rec["seq"].as_str().unwrap();
    let region = rec.get("region").and_then(|r| r.as_str()).unwrap_or("US");
    let remember_at = rec["remember_at"].as_i64().unwrap() as usize;
    let mut f = AsYouTypeFormatter::new(region);
    let outs = rec["outs"].as_array().unwrap();
    for (i, c) in seq.chars().enumerate() {
        let got = f.input_digit(c, i == remember_at);
        let expected = outs[i].as_str().unwrap();
        if got != expected {
            return Some(format!("digit #{i} {c:?}: rust={got:?} py={expected:?}"));
        }
    }
    let pos = f.get_remembered_position();
    if pos as i64 != rec["pos"].as_i64().unwrap() {
        return Some(format!("pos: rust={pos} py={}", rec["pos"]));
    }
    None
}

/// Ensure vector file path is valid even when tests run from odd cwds.
#[test]
fn vectors_file_present() {
    assert!(Path::new(&vectors_path()).exists());
}
