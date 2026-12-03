//! Compilation of the extended prefix datasets (`geocoding/`, `carrier/`,
//! `timezones/`) into packed longest-prefix lookup tables.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use crate::gen::GENERATED_HEADER;

fn read_to_string(p: &Path) -> Result<String, String> {
    std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))
}

/// Parse one `prefix|value` dataset file (comments are `#`-prefixed).
fn parse_prefix_lines(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((prefix, value)) = line.split_once('|') else {
            return Err(format!("bad line (no '|'): {line:?}"));
        };
        if prefix.is_empty() || !prefix.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("bad prefix in line: {line:?}"));
        }
        out.push((prefix.to_string(), value.to_string()));
    }
    Ok(out)
}

fn list_dirs(dir: &Path) -> Result<Vec<String>, String> {
    let mut entries: Vec<String> = std::fs::read_dir(dir)
        .map_err(|e| format!("{}: {e}", dir.display()))?
        .map(|e| e.map_err(|e| e.to_string()))
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<Result<_, _>>()?;
    entries.sort();
    Ok(entries)
}

/// lang -> prefix -> value from `<base>/<lang>/<cc>.txt`, merged with the
/// transifex-derived supplement (`vendor/supplement/<name>.tsv`, produced by
/// `tools/gen_geo_supplement.py`) which only adds entries the official
/// dataset lacks (python-phonenumbers parity requirement).
fn load_lang_dataset(
    base: &Path,
    supplement: Option<&Path>,
) -> Result<BTreeMap<String, BTreeMap<String, String>>, String> {
    let mut by_lang: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for lang in list_dirs(base)? {
        let lang_dir = base.join(&lang);
        if !lang_dir.is_dir() {
            continue;
        }
        let mut files: Vec<_> = std::fs::read_dir(&lang_dir)
            .map_err(|e| format!("{}: {e}", lang_dir.display()))?
            .map(|e| e.map(|e| e.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e: std::io::Error| e.to_string())?;
        files.retain(|p| p.extension().map(|x| x == "txt").unwrap_or(false));
        files.sort();
        let entry = by_lang.entry(lang).or_default();
        for f in files {
            for (prefix, value) in parse_prefix_lines(&read_to_string(&f)?)? {
                entry.insert(prefix, value);
            }
        }
    }
    if let Some(supp) = supplement {
        if supp.exists() {
            for line in read_to_string(supp)?.lines() {
                let mut parts = line.splitn(3, '\t');
                let (Some(prefix), Some(lang), Some(value)) =
                    (parts.next(), parts.next(), parts.next())
                else {
                    return Err(format!("bad supplement line: {line:?}"));
                };
                if prefix.is_empty() || !prefix.bytes().all(|b| b.is_ascii_digit()) {
                    return Err(format!("bad supplement prefix: {line:?}"));
                }
                by_lang
                    .entry(lang.to_string())
                    .or_default()
                    .insert(prefix.to_string(), value.to_string());
            }
        }
    }
    Ok(by_lang)
}

/// Emit a multi-language prefix table: keys sorted by (packed, len, lang).
fn emit_lang_table(
    out: &mut String,
    prefix_name: &str,
    data: &BTreeMap<String, BTreeMap<String, String>>,
) -> usize {
    // descriptions deduped first.
    let mut desc_ids: BTreeMap<&str, usize> = BTreeMap::new();
    let mut desc_count = 0usize;
    for lang_map in data.values() {
        for v in lang_map.values() {
            if !desc_ids.contains_key(v.as_str()) {
                desc_ids.insert(v.as_str(), desc_count);
                desc_count += 1;
            }
        }
    }
    let langs: Vec<&String> = data.keys().collect();
    let mut rows: Vec<(u64, u8, u8, u32)> = Vec::new();
    for (lang_idx, lang) in langs.iter().enumerate() {
        for (prefix, value) in &data[*lang] {
            let packed = pack_key(prefix);
            rows.push((
                packed.0,
                packed.1,
                lang_idx as u8,
                desc_ids[value.as_str()] as u32,
            ));
        }
    }
    rows.sort_unstable();
    let desc_list: Vec<(&&str, &usize)> = {
        let mut v: Vec<(&&str, &usize)> = desc_ids.iter().collect();
        v.sort_by_key(|(_, id)| **id);
        v
    };
    out.push_str(&format!(
        "static {prefix_name}_KEYS: [(u64, u8); {}] = [{}];\n",
        rows.len(),
        rows.iter()
            .map(|(k, l, _, _)| format!("({k:#018x}u64, {l}u8)"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out.push_str(&format!(
        "static {prefix_name}_LANGS: [u8; {}] = [{}];\n",
        rows.len(),
        rows.iter()
            .map(|(_, _, g, _)| format!("{g}u8"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out.push_str(&format!(
        "static {prefix_name}_VALS: [u32; {}] = [{}];\n",
        rows.len(),
        rows.iter()
            .map(|(_, _, _, v)| format!("{v}u32"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out.push_str(&format!(
        "static {prefix_name}_DESCS: [&str; {}] = [{}];\n",
        desc_list.len(),
        desc_list
            .iter()
            .map(|(d, _)| crate::gen::rs_str(d))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out.push_str(&format!(
        "static {prefix_name}_LANG_NAMES: [&str; {}] = [{}];\n",
        langs.len(),
        langs
            .iter()
            .map(|l| crate::gen::rs_str(l))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out.push_str(&format!(
        "pub static {prefix_name}: crate::structs::LangGeoIndex = crate::structs::LangGeoIndex {{\n    keys: &{prefix_name}_KEYS,\n    langs: &{prefix_name}_LANGS,\n    vals: &{prefix_name}_VALS,\n    descriptions: &{prefix_name}_DESCS,\n    languages: &{prefix_name}_LANG_NAMES,\n}};\n"
    ));
    rows.len()
}

fn pack_key(prefix: &str) -> (u64, u8) {
    let digits: Vec<u8> = prefix.bytes().map(|b| b - b'0').collect();
    crate_pack_prefix(&digits)
}

/// Mirror of `phonenumbers_rs_metadata::pack_prefix` (kept in sync by tests).
fn crate_pack_prefix(digits: &[u8]) -> (u64, u8) {
    let mut packed: u64 = 0;
    let n = digits.len().min(16);
    for &d in &digits[..n] {
        packed = (packed << 4) | d as u64;
    }
    if digits.len() < 16 {
        packed <<= 4 * (16 - n);
    }
    (packed, digits.len() as u8)
}

/// Emit geocoding + carrier + timezone tables.
pub fn gen_geo_module(vendor: &Path) -> Result<(String, usize), String> {
    let lib = vendor.join("libphonenumber");
    let supp = vendor.join("supplement");
    let geo = load_lang_dataset(&lib.join("geocoding"), Some(&supp.join("geocoding.tsv")))?;
    let carrier = load_lang_dataset(&lib.join("carrier"), Some(&supp.join("carrier.tsv")))?;

    let mut out = String::from(GENERATED_HEADER);
    out.push_str("#![allow(dead_code, clippy::all)]\n//! Generated extended-geodata tables.\n\n");
    let n_geo = emit_lang_table(&mut out, "GEOCODING", &geo);
    let n_carrier = emit_lang_table(&mut out, "CARRIER", &carrier);
    out.push_str(&gen_locale_tables(&supp.join("locale.tsv"))?);

    // Time zones: prefix -> list of canonical zone ids.
    let tz_text = read_to_string(&lib.join("timezones").join("map_data.txt"))?;
    let tz_rows = parse_prefix_lines(&tz_text)?;
    let mut tz_ids: BTreeMap<&str, usize> = BTreeMap::new();
    let mut tz_id_count = 0usize;
    let mut parsed: Vec<(String, Vec<&str>)> = Vec::new();
    for (prefix, zones) in &tz_rows {
        let list: Vec<&str> = zones.split('&').filter(|s| !s.is_empty()).collect();
        if list.is_empty() {
            return Err(format!("empty timezone list for prefix {prefix}"));
        }
        for z in &list {
            if !tz_ids.contains_key(z) {
                tz_ids.insert(z, tz_id_count);
                tz_id_count += 1;
            }
        }
        parsed.push((prefix.clone(), list));
    }
    let mut rows: Vec<((u64, u8), (u32, u16))> = Vec::new();
    // value id indexes into (offset,len) table of zone lists.
    let mut lists: Vec<Vec<u16>> = Vec::new();
    let mut list_ids: BTreeMap<Vec<u16>, u32> = BTreeMap::new();
    let mut off = 0u32;
    let mut flat: Vec<u16> = Vec::new();
    let mut list_meta: Vec<(u32, u16)> = Vec::new();
    for (prefix, list) in &parsed {
        let ids: Vec<u16> = list
            .iter()
            .map(|z| *tz_ids.get(z).unwrap() as u16)
            .collect();
        let id = if let Some(existing) = list_ids.get(&ids) {
            *existing
        } else {
            let id = lists.len() as u32;
            lists.push(ids.clone());
            list_ids.insert(ids.clone(), id);
            flat.extend(ids.iter());
            list_meta.push((off, ids.len() as u16));
            off += ids.len() as u32;
            id
        };
        rows.push((pack_key(prefix), (id, 0)));
    }
    rows.sort_unstable();
    out.push_str(&format!(
        "static TZ_KEYS: [(u64, u8); {}] = [{}];\n",
        rows.len(),
        rows.iter()
            .map(|((k, l), _)| format!("({k:#018x}u64, {l}u8)"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out.push_str(&format!(
        "static TZ_VALS: [u32; {}] = [{}];\n",
        rows.len(),
        rows.iter()
            .map(|(_, (v, _))| format!("{v}u32"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out.push_str(&format!(
        "static TZ_LIST_OFF: [u32; {}] = [{}];\n",
        list_meta.len(),
        list_meta
            .iter()
            .map(|(o, _)| format!("{o}u32"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out.push_str(&format!(
        "static TZ_LIST_LEN: [u16; {}] = [{}];\n",
        list_meta.len(),
        list_meta
            .iter()
            .map(|(_, l)| format!("{l}u16"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out.push_str(&format!(
        "static TZ_IDS_FLAT: [u16; {}] = [{}];\n",
        flat.len(),
        flat.iter()
            .map(|v| format!("{v}u16"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    let mut tz_names: Vec<&str> = tz_ids.keys().copied().collect();
    tz_names.sort_by_key(|z| tz_ids[z]);
    out.push_str(&format!(
        "static TZ_NAMES: [&str; {}] = [{}];\n",
        tz_names.len(),
        tz_names
            .iter()
            .map(|z| crate::gen::rs_str(z))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out.push_str(
        "pub static TIMEZONES: crate::structs::TimeZoneIndex = crate::structs::TimeZoneIndex {\n    keys: &TZ_KEYS,\n    vals: &TZ_VALS,\n    list_off: &TZ_LIST_OFF,\n    list_len: &TZ_LIST_LEN,\n    ids_flat: &TZ_IDS_FLAT,\n    zone_names: &TZ_NAMES,\n};\n",
    );
    Ok((out, n_geo + n_carrier + rows.len()))
}

/// Country display names (python `LOCALE_DATA`, `*` indirection resolved).
fn gen_locale_tables(locale_tsv: &Path) -> Result<String, String> {
    if !locale_tsv.exists() {
        return Err(format!("missing {}", locale_tsv.display()));
    }
    let mut lang_ids: BTreeMap<String, u8> = BTreeMap::new();
    let mut names: Vec<String> = Vec::new();
    let mut name_ids: BTreeMap<String, u32> = BTreeMap::new();
    let mut rows: Vec<((u16, u8), u32)> = Vec::new();
    for line in read_to_string(locale_tsv)?.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(region), Some(lang), Some(name)) = (parts.next(), parts.next(), parts.next())
        else {
            return Err(format!("bad locale line: {line:?}"));
        };
        let rb = region.as_bytes();
        if rb.len() != 2 || !rb.iter().all(|b| b.is_ascii_alphabetic()) {
            return Err(format!("bad locale region: {line:?}"));
        }
        let rk = ((rb[0] as u16) << 8) | rb[1] as u16;
        let lid = match lang_ids.get(lang) {
            Some(i) => *i,
            None => {
                let i = lang_ids.len() as u8;
                lang_ids.insert(lang.to_string(), i);
                i
            }
        };
        let vid = match name_ids.get(name) {
            Some(i) => *i,
            None => {
                let i = names.len() as u32;
                names.push(name.to_string());
                name_ids.insert(name.to_string(), i);
                i
            }
        };
        rows.push(((rk, lid), vid));
    }
    rows.sort_unstable();
    let mut langs: Vec<(&str, u8)> = lang_ids.iter().map(|(l, i)| (l.as_str(), *i)).collect();
    langs.sort_by_key(|(_, i)| *i);
    let mut out = String::new();
    out.push_str(&format!(
        "static LOCALE_KEYS: [(u16, u8); {}] = [{}];\n",
        rows.len(),
        rows.iter()
            .map(|((k, l), _)| format!("({k}u16, {l}u8)"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out.push_str(&format!(
        "static LOCALE_VALS: [u32; {}] = [{}];\n",
        rows.len(),
        rows.iter()
            .map(|(_, v)| format!("{v}u32"))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out.push_str(&format!(
        "static LOCALE_LANGS: [&str; {}] = [{}];\n",
        langs.len(),
        langs
            .iter()
            .map(|(l, _)| crate::gen::rs_str(l))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out.push_str(&format!(
        "static LOCALE_NAMES: [&str; {}] = [{}];\n",
        names.len(),
        names
            .iter()
            .map(|n| crate::gen::rs_str(n))
            .collect::<Vec<_>>()
            .join(", ")
    ));
    out.push_str("pub static LOCALES: crate::structs::LocaleIndex = crate::structs::LocaleIndex {\n    keys: &LOCALE_KEYS,\n    vals: &LOCALE_VALS,\n    languages: &LOCALE_LANGS,\n    names: &LOCALE_NAMES,\n};\n");
    Ok(out)
}

/// JSON dump of the extended datasets (used by the python parity checker).
pub fn dump_geo_json(vendor: &Path, out_dir: &Path) -> Result<(), String> {
    let lib = vendor.join("libphonenumber");
    let supp = vendor.join("supplement");
    for (name, dir, supp_name) in [
        ("geodata", "geocoding", "geocoding.tsv"),
        ("carrier", "carrier", "carrier.tsv"),
    ] {
        let data = load_lang_dataset(&lib.join(dir), Some(&supp.join(supp_name)))?;
        let mut s = String::from("{");
        let mut first = true;
        for (prefix, langmap) in flatten_multi(&data) {
            if !first {
                s.push(',');
            }
            first = false;
            let inner: Vec<String> = langmap
                .iter()
                .map(|(l, v)| format!("{}:{}", crate::gen::rs_str(l), crate::gen::rs_str(v)))
                .collect();
            s.push_str(&format!(
                "{}:{{{}}}",
                crate::gen::rs_str(&prefix),
                inner.join(",")
            ));
        }
        s.push('}');
        std::fs::write(out_dir.join(format!("{name}.json")), s)
            .map_err(|e| format!("write {name}: {e}"))?;
    }
    let tz_text = read_to_string(&lib.join("timezones").join("map_data.txt"))?;
    let mut s = String::from("{");
    for (i, (prefix, zones)) in parse_prefix_lines(&tz_text)?.into_iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        let list: Vec<String> = zones
            .split('&')
            .filter(|x| !x.is_empty())
            .map(crate::gen::rs_str)
            .collect();
        s.push_str(&format!(
            "{}:[{}]",
            crate::gen::rs_str(&prefix),
            list.join(",")
        ));
    }
    s.push('}');
    std::fs::write(out_dir.join("timezone.json"), s).map_err(|e| e.to_string())?;
    Ok(())
}

fn flatten_multi(
    data: &BTreeMap<String, BTreeMap<String, String>>,
) -> BTreeMap<String, BTreeMap<String, String>> {
    // prefix -> lang -> value (transposed view of lang -> prefix -> value).
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    for (lang, m) in data {
        for (prefix, v) in m {
            out.entry(prefix.clone())
                .or_default()
                .insert(lang.clone(), v.clone());
        }
    }
    out
}

/// Ensure the pack helper matches a hand-computed value (sync guard).
pub fn self_check() {
    assert_eq!(crate_pack_prefix(&[1, 2, 0, 1]), (0x1201_0000_0000_0000, 4));
    assert_eq!(crate_pack_prefix(&[7]), (0x7000_0000_0000_0000, 1));
}

/// Git short hash of vendored data (for provenance comments); falls back to
/// "unknown".
pub fn vendor_version(vendor: &Path) -> String {
    let v = vendor.join("libphonenumber").join("VERSION");
    read_to_string(&v)
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "unknown".into())
}

/// Regenerate via git if missing (documentation-only helper).
#[allow(dead_code)]
pub fn git_available() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}
