//! JSON dumping of the parsed model in "python-equivalent" shape, consumed by
//! `tools/check_vs_upstream.py` which compares it field-by-field against the
//! real `python-phonenumbers` generated data modules.

use std::path::Path;

use crate::gen2::build_cc_map;
use crate::model::{AltFormatsFile, MetadataCollection, NumberDesc, NumberFormat, RegionMetadata};

fn json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => {
                if (c as u32) > 0xffff {
                    let v = c as u32 - 0x10000;
                    out.push_str(&format!(
                        "\\u{:04x}\\u{:04x}",
                        0xd800 + (v >> 10),
                        0xdc00 + (v & 0x3ff)
                    ));
                } else {
                    out.push(c);
                }
            }
        }
    }
    out.push('"');
    out
}

fn opt(s: &Option<String>) -> String {
    match s {
        None => "null".to_string(),
        Some(v) => json_str(v),
    }
}

fn desc(d: &Option<NumberDesc>) -> String {
    match d {
        None => "null".to_string(),
        Some(d) => desc_borrowed(d),
    }
}

fn desc_borrowed(d: &NumberDesc) -> String {
    format!(
        "{{\"pattern\":{},\"example\":{},\"lengths\":[{}],\"local_only\":[{}]}}",
        opt(&d.national_number_pattern),
        opt(&d.example_number),
        d.possible_length
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join(","),
        d.possible_length_local_only
            .iter()
            .map(|v| v.to_string())
            .collect::<Vec<_>>()
            .join(","),
    )
}

fn fmt(f: &NumberFormat) -> String {
    format!(
        "{{\"pattern\":{},\"format\":{},\"ldp\":[{}],\"npfr\":{},\"npfw\":{},\"dccc\":{}}}",
        json_str(&f.pattern),
        opt(&f.format),
        f.leading_digits_pattern
            .iter()
            .map(|s| json_str(s))
            .collect::<Vec<_>>()
            .join(","),
        opt(&f.national_prefix_formatting_rule),
        f.national_prefix_optional_when_formatting,
        opt(&f.domestic_carrier_code_formatting_rule),
    )
}

fn region(r: &RegionMetadata) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.push(format!("\"id\":{}", json_str(&r.id)));
    parts.push(match r.country_code {
        Some(cc) => format!("\"country_code\":{cc}"),
        None => "\"country_code\":null".to_string(),
    });
    for (name, v) in [
        ("international_prefix", &r.international_prefix),
        (
            "preferred_international_prefix",
            &r.preferred_international_prefix,
        ),
        ("national_prefix", &r.national_prefix),
        ("preferred_extn_prefix", &r.preferred_extn_prefix),
        (
            "national_prefix_for_parsing",
            &r.national_prefix_for_parsing,
        ),
        (
            "national_prefix_transform_rule",
            &r.national_prefix_transform_rule,
        ),
        ("leading_digits", &r.leading_digits),
    ] {
        parts.push(format!("\"{name}\":{}", opt(v)));
    }
    parts.push(format!(
        "\"main_country_for_code\":{}",
        r.main_country_for_code
    ));
    parts.push(format!(
        "\"mobile_number_portable_region\":{}",
        r.mobile_number_portable_region
    ));
    parts.push(format!(
        "\"general_desc\":{}",
        desc_borrowed(&r.general_desc)
    ));
    for (name, d) in [
        ("fixed_line", &r.fixed_line),
        ("mobile", &r.mobile),
        ("toll_free", &r.toll_free),
        ("premium_rate", &r.premium_rate),
        ("shared_cost", &r.shared_cost),
        ("personal_number", &r.personal_number),
        ("voip", &r.voip),
        ("pager", &r.pager),
        ("uan", &r.uan),
        ("voicemail", &r.voicemail),
        ("no_international_dialling", &r.no_international_dialling),
        ("short_code", &r.short_code),
        ("standard_rate", &r.standard_rate),
        ("carrier_specific", &r.carrier_specific),
        ("sms_services", &r.sms_services),
    ] {
        parts.push(format!("\"{name}\":{}", desc(d)));
    }
    parts.push(format!(
        "\"number_format\":[{}]",
        r.number_format
            .iter()
            .map(fmt)
            .collect::<Vec<_>>()
            .join(",")
    ));
    parts.push(format!(
        "\"intl_number_format\":[{}]",
        r.intl_number_format
            .iter()
            .map(fmt)
            .collect::<Vec<_>>()
            .join(",")
    ));
    format!("{{{}}}", parts.join(","))
}

fn regions_json(col: &MetadataCollection) -> String {
    format!(
        "[{}]",
        col.regions.iter().map(region).collect::<Vec<_>>().join(",")
    )
}

pub fn dump_all(
    out_dir: &Path,
    main: &MetadataCollection,
    testing: &MetadataCollection,
    short: &MetadataCollection,
    alt: &AltFormatsFile,
) -> Result<(), String> {
    std::fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    write(out_dir, "regions.json", &regions_json(main))?;
    write(out_dir, "testing.json", &regions_json(testing))?;
    write(out_dir, "short.json", &regions_json(short))?;

    let mut parts: Vec<String> = Vec::new();
    let mut merged: std::collections::BTreeMap<u32, Vec<NumberFormat>> = Default::default();
    for (cc, fmts) in &alt.entries {
        merged.entry(*cc).or_default().extend(fmts.iter().cloned());
    }
    for (cc, fmts) in merged {
        parts.push(format!(
            "{}:[{}]",
            json_str(&cc.to_string()),
            fmts.iter().map(fmt).collect::<Vec<_>>().join(",")
        ));
    }
    write(out_dir, "alt.json", &format!("{{{}}}", parts.join(",")))?;

    // Derived maps in python shape.
    let cc_map = build_cc_map(&main.regions);
    let cc_json: Vec<String> = cc_map
        .iter()
        .map(|(cc, list)| {
            format!(
                "{}:[{}]",
                json_str(&cc.to_string()),
                list.iter()
                    .map(|r| json_str(&r.id))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        })
        .collect();
    let idd_json: Vec<String> = {
        let mut idd: std::collections::BTreeMap<u32, Vec<(String, String)>> = Default::default();
        for r in &main.regions {
            if let (Some(cc), Some(prefix)) = (r.country_code, r.international_prefix.as_deref()) {
                if r.id.is_empty() {
                    continue;
                }
                let list = idd.entry(cc).or_default();
                let pair = (r.id.clone(), prefix.to_string());
                if !list.contains(&pair) {
                    list.push(pair);
                }
            }
        }
        idd.iter()
            .map(|(cc, pairs)| {
                format!(
                    "{}:[{}]",
                    json_str(&cc.to_string()),
                    pairs
                        .iter()
                        .map(|(rg, p)| format!("[{},{}]", json_str(rg), json_str(p)))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            })
            .collect()
    };
    let supported: Vec<&str> = {
        let mut s: Vec<&str> = main
            .regions
            .iter()
            .map(|r| r.id.as_str())
            .filter(|id| *id != "001")
            .collect();
        s.sort_unstable();
        s
    };
    write(
        out_dir,
        "maps.json",
        &format!(
            "{{\"country_code_to_regions\":{{{}}},\"idd_by_cc\":{{{}}},\"supported_regions\":[{}]}}",
            cc_json.join(","),
            idd_json.join(","),
            supported.iter().map(|s| json_str(s)).collect::<Vec<_>>().join(",")
        ),
    )?;
    Ok(())
}

fn write(out_dir: &Path, name: &str, content: &str) -> Result<(), String> {
    std::fs::write(out_dir.join(name), content).map_err(|e| format!("write {name}: {e}"))
}
