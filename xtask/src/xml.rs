//! XML parsing of libphonenumber metadata files.
//!
//! Faithfully reproduces `BuildMetadataFromXml.java`
//! (`vendor/reference/BuildMetadataFromXml.java`, libphonenumber v9.0.44),
//! which is the generator whose proto output `python-phonenumbers` converts
//! into its `region_XX.py` data files — the parity target for this project.

use std::fmt;

use roxmltree::{Document, Node};

use crate::model::{AltFormatsFile, MetadataCollection, NumberDesc, NumberFormat, RegionMetadata};

#[derive(Debug)]
pub struct ParseError(String);

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "metadata parse error: {}", self.0)
    }
}

impl std::error::Error for ParseError {}

impl From<ParseError> for String {
    fn from(e: ParseError) -> String {
        e.0
    }
}

fn err<T>(msg: impl AsRef<str>) -> Result<T, ParseError> {
    Err(ParseError(msg.as_ref().to_string()))
}

/// Java `validateRE`: optionally strip all whitespace (Java `\s`), then reject
/// the "`|` directly followed by `)`" pattern bug.
pub fn validate_re(regex: &str, remove_whitespace: bool) -> Result<String, ParseError> {
    let compressed: String = if remove_whitespace {
        regex.chars().filter(|c| !c.is_ascii_whitespace()).collect()
    } else {
        regex.to_string()
    };
    if compressed.contains("|)") {
        return err(format!(
            "`|` followed directly by `)` in regex: {compressed:?}"
        ));
    }
    Ok(compressed)
}

/// Parse a `possibleLengths` attribute such as `[3-5],7,9,[11-14]`.
fn parse_xml(xml: &str) -> Result<Document<'_>, ParseError> {
    // The libphonenumber files ship a purely structural DTD subset (no
    // entities used in the body); roxmltree needs it explicitly allowed.
    let opts = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    Document::parse_with_options(xml, opts).map_err(|e| ParseError(format!("XML: {e}")))
}

fn parse_possible_length_string(s: &str) -> Result<Vec<i32>, ParseError> {
    if s.is_empty() {
        return err("Empty possibleLength string found.");
    }
    let mut set = std::collections::BTreeSet::new();
    for part in s.split(',') {
        if part.is_empty() {
            return err(format!("Leading/trailing/adjacent comma in {s:?}"));
        } else if part.starts_with('[') {
            if !part.ends_with(']') {
                return err(format!("Missing end of range in {s:?}"));
            }
            let inner = &part[1..part.len() - 1];
            let mut bits = inner.split('-');
            let (min_s, max_s) = match (bits.next(), bits.next(), bits.next()) {
                (Some(a), Some(b), None) => (a, b),
                _ => return err(format!("Bad range {part:?} in {s:?}")),
            };
            let min: i32 = min_s
                .parse()
                .map_err(|_| ParseError(format!("bad min in {s:?}")))?;
            let max: i32 = max_s
                .parse()
                .map_err(|_| ParseError(format!("bad max in {s:?}")))?;
            if max - min < 2 {
                return err(format!(
                    "Range should replace at least two digits: {part:?} in {s:?}"
                ));
            }
            for v in min..=max {
                if !set.insert(v) {
                    return err(format!("Duplicate length {v} in {s:?}"));
                }
            }
        } else {
            let v: i32 = part
                .parse()
                .map_err(|_| ParseError(format!("bad length {part:?}")))?;
            if !set.insert(v) {
                return err(format!("Duplicate length {v} in {s:?}"));
            }
        }
    }
    Ok(set.into_iter().collect())
}

/// Direct child elements with the given tag name.
fn children<'a>(node: Node<'a, 'a>, tag: &str) -> Vec<Node<'a, 'a>> {
    node.children().filter(|c| c.has_tag_name(tag)).collect()
}

fn first_child<'a>(node: Node<'a, 'a>, tag: &str) -> Option<Node<'a, 'a>> {
    node.children().find(|c| c.has_tag_name(tag))
}

/// Text of an element (Java `getFirstChild().getNodeValue()`), error if none.
fn element_text(node: Node<'_, '_>, tag: &str) -> Result<String, ParseError> {
    match node.text() {
        Some(t) => Ok(t.to_string()),
        None => err(format!("<{tag}> element has no text")),
    }
}

/// Java `populatePossibleLengthSets`: gather lengths and local-only lengths
/// from all `<possibleLengths>` elements directly below `data`.
fn populate_possible_length_sets(data: Node<'_, '_>) -> Result<(Vec<i32>, Vec<i32>), ParseError> {
    let mut lengths: std::collections::BTreeSet<i32> = Default::default();
    let mut local: std::collections::BTreeSet<i32> = Default::default();
    for el in children(data, "possibleLengths") {
        let national = el.attribute("national").unwrap_or("");
        let this_lengths = parse_possible_length_string(national)?;
        if let Some(local_attr) = el.attribute("localOnly") {
            let this_local = parse_possible_length_string(local_attr)?;
            let intersection: Vec<i32> = this_lengths
                .iter()
                .filter(|v| this_local.contains(v))
                .copied()
                .collect();
            if !intersection.is_empty() {
                return err(format!(
                    "Possible lengths specified as normal and local-only: {intersection:?}"
                ));
            }
            local.extend(this_local);
        }
        lengths.extend(this_lengths);
    }
    Ok((lengths.into_iter().collect(), local.into_iter().collect()))
}

/// Java `arePossibleLengthsEqual`.
fn lengths_equal(lengths: &[i32], desc: &NumberDesc) -> bool {
    lengths == desc.possible_length.as_slice()
}

/// Java `setPossibleLengths`.
fn set_possible_lengths(
    lengths: &[i32],
    local_only: &[i32],
    parent: Option<&NumberDesc>,
    desc: &mut NumberDesc,
) -> Result<(), ParseError> {
    desc.possible_length.clear();
    desc.possible_length_local_only.clear();
    if parent.is_none() || !lengths_equal(lengths, parent.unwrap()) {
        for &len in lengths {
            match parent {
                None => desc.possible_length.push(len),
                Some(p) => {
                    if p.possible_length.contains(&len) {
                        desc.possible_length.push(len);
                    } else {
                        return err(format!(
                            "Out-of-range possible length {len}, parent lengths {:?}",
                            p.possible_length
                        ));
                    }
                }
            }
        }
    }
    for &len in local_only {
        if lengths.contains(&len) {
            continue;
        }
        match parent {
            None => desc.possible_length_local_only.push(len),
            Some(p) => {
                if p.possible_length_local_only.contains(&len) || p.possible_length.contains(&len) {
                    desc.possible_length_local_only.push(len);
                } else {
                    return err(format!(
                        "Out-of-range local-only length {len}, parent {:?}",
                        p.possible_length_local_only
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Java `processPhoneNumberDescElement`, adapted to python-phonenumbers
/// output: python's generated data keeps each desc element's own
/// `possibleLengths` attributes verbatim (no java "omit when equal to the
/// general desc" dedup). Returns `None` when the desc element is absent.
fn process_phone_number_desc(
    parent: Option<&NumberDesc>,
    country_el: Node<'_, '_>,
    tag: &str,
) -> Result<Option<NumberDesc>, ParseError> {
    let els: Vec<Node<'_, '_>> = children(country_el, tag);
    if els.is_empty() {
        return Ok(None);
    }
    if els.len() > 1 {
        return err(format!("Multiple <{tag}> elements found."));
    }
    let el = els[0];
    let mut desc = NumberDesc::default();
    if let Some(parent_desc) = parent {
        // Java dedup: lengths equal to the general desc are omitted from the
        // proto; python's generated data then re-fills them when the desc has
        // a pattern (see `refill_lengths` in set_relevant_desc_patterns).
        let (lengths, local) = populate_possible_length_sets(el)?;
        set_possible_lengths(&lengths, &local, Some(parent_desc), &mut desc)?;
    }
    if let Some(pat_el) = first_child(el, "nationalNumberPattern") {
        desc.national_number_pattern = Some(validate_re(
            &element_text(pat_el, "nationalNumberPattern")?,
            true,
        )?);
    }
    if let Some(ex_el) = first_child(el, "exampleNumber") {
        desc.example_number = Some(element_text(ex_el, "exampleNumber")?);
    }
    Ok(Some(desc))
}

/// Java `setPossibleLengthsGeneralDesc`.
fn set_possible_lengths_general_desc(
    general_desc: &mut NumberDesc,
    metadata_id: &str,
    data: Node<'_, '_>,
    is_short: bool,
) -> Result<(), ParseError> {
    let mut lengths: std::collections::BTreeSet<i32> = Default::default();
    let mut local_only: std::collections::BTreeSet<i32> = Default::default();
    if let Some(gd) = first_child(data, "generalDesc") {
        let (l, lo) = populate_possible_length_sets(gd)?;
        if !l.is_empty() || !lo.is_empty() {
            return err(format!(
                "Found possible lengths specified at general desc: {metadata_id}"
            ));
        }
    }
    if !is_short {
        const SKIP: [&str; 1] = ["noInternationalDialling"];
        for el in data.children() {
            let tag = el.tag_name().name();
            if tag == "generalDesc" || SKIP.contains(&tag) || !is_desc_tag(tag) {
                continue;
            }
            let (l, lo) = populate_possible_length_sets(el)?;
            lengths.extend(l);
            local_only.extend(lo);
        }
    } else {
        if let Some(sc) = first_child(data, "shortCode") {
            let (l, lo) = populate_possible_length_sets(sc)?;
            if !lo.is_empty() {
                return err("Found local-only lengths in short-number metadata");
            }
            lengths.extend(l);
        }
    }
    set_possible_lengths(
        &lengths.into_iter().collect::<Vec<_>>(),
        &local_only.into_iter().collect::<Vec<_>>(),
        None,
        general_desc,
    )
}

fn is_desc_tag(tag: &str) -> bool {
    matches!(
        tag,
        "fixedLine"
            | "mobile"
            | "tollFree"
            | "premiumRate"
            | "sharedCost"
            | "personalNumber"
            | "voip"
            | "pager"
            | "uan"
            | "emergency"
            | "voicemail"
            | "shortCode"
            | "standardRate"
            | "carrierSpecific"
            | "smsServices"
    )
}

/// Java `setRelevantDescPatterns`.
fn set_relevant_desc_patterns(
    md: &mut RegionMetadata,
    element: Node<'_, '_>,
    is_short: bool,
) -> Result<(), ParseError> {
    let mut general_desc =
        process_phone_number_desc(None, element, "generalDesc")?.unwrap_or_default();
    set_possible_lengths_general_desc(&mut general_desc, &md.id, element, is_short)?;
    let general = general_desc;
    if !is_short {
        md.fixed_line = process_phone_number_desc(Some(&general), element, "fixedLine")?;
        md.mobile = process_phone_number_desc(Some(&general), element, "mobile")?;
        md.shared_cost = process_phone_number_desc(Some(&general), element, "sharedCost")?;
        md.voip = process_phone_number_desc(Some(&general), element, "voip")?;
        md.personal_number = process_phone_number_desc(Some(&general), element, "personalNumber")?;
        md.pager = process_phone_number_desc(Some(&general), element, "pager")?;
        md.uan = process_phone_number_desc(Some(&general), element, "uan")?;
        md.voicemail = process_phone_number_desc(Some(&general), element, "voicemail")?;
        md.no_international_dialling =
            process_phone_number_desc(Some(&general), element, "noInternationalDialling")?;
        md.toll_free = process_phone_number_desc(Some(&general), element, "tollFree")?;
        md.premium_rate = process_phone_number_desc(Some(&general), element, "premiumRate")?;
    } else {
        md.standard_rate = process_phone_number_desc(Some(&general), element, "standardRate")?;
        md.short_code = process_phone_number_desc(Some(&general), element, "shortCode")?;
        md.carrier_specific =
            process_phone_number_desc(Some(&general), element, "carrierSpecific")?;
        md.emergency = process_phone_number_desc(Some(&general), element, "emergency")?;
        md.toll_free = process_phone_number_desc(Some(&general), element, "tollFree")?;
        md.premium_rate = process_phone_number_desc(Some(&general), element, "premiumRate")?;
        md.sms_services = process_phone_number_desc(Some(&general), element, "smsServices")?;
    }
    md.general_desc = general;
    // python re-fills the general desc's lengths into descs that carry a
    // pattern but had their (equal) lengths deduped away — and only leaves
    // lengths empty for pattern-less descs.
    let general_lengths = md.general_desc.possible_length.clone();
    let refill = |d: &mut Option<NumberDesc>| {
        if let Some(d) = d {
            if d.national_number_pattern.is_some() {
                if d.possible_length.is_empty() {
                    d.possible_length = general_lengths.clone();
                }
            } else {
                // Pattern-less descs carry no length information in python's
                // generated data.
                d.possible_length.clear();
                d.possible_length_local_only.clear();
            }
        }
    };
    if is_short {
        for d in [
            &mut md.short_code,
            &mut md.standard_rate,
            &mut md.carrier_specific,
            &mut md.emergency,
            &mut md.toll_free,
            &mut md.premium_rate,
            &mut md.sms_services,
        ] {
            refill(d);
        }
    } else {
        for d in [
            &mut md.fixed_line,
            &mut md.mobile,
            &mut md.shared_cost,
            &mut md.voip,
            &mut md.personal_number,
            &mut md.pager,
            &mut md.uan,
            &mut md.voicemail,
            &mut md.no_international_dialling,
            &mut md.toll_free,
            &mut md.premium_rate,
        ] {
            refill(d);
        }
    }
    // python's generated data carries no example number for the
    // noInternationalDialling description.
    if let Some(nid) = &mut md.no_international_dialling {
        nid.example_number = None;
    }
    Ok(())
}

/// Java `getNationalPrefixFormattingRuleFromElement` ($NP then $FG).
fn np_formatting_rule_from(el: Node<'_, '_>, national_prefix: &str) -> String {
    el.attribute("nationalPrefixFormattingRule")
        .unwrap_or("")
        .replacen("$NP", national_prefix, 1)
        .replacen("$FG", "$1", 1)
}

/// Java `getDomesticCarrierCodeFormattingRuleFromElement` ($FG then $NP).
fn carrier_rule_from(el: Node<'_, '_>, national_prefix: &str) -> String {
    el.attribute("carrierCodeFormattingRule")
        .unwrap_or("")
        .replacen("$FG", "$1", 1)
        .replacen("$NP", national_prefix, 1)
}

/// Java `setLeadingDigitsPatterns`.
fn set_leading_digits_patterns(
    nf_el: Node<'_, '_>,
    format: &mut NumberFormat,
) -> Result<(), ParseError> {
    for el in children(nf_el, "leadingDigits") {
        format
            .leading_digits_pattern
            .push(validate_re(&element_text(el, "leadingDigits")?, true)?);
    }
    Ok(())
}

fn load_international_format(
    md: &mut RegionMetadata,
    nf_el: Node<'_, '_>,
    national_format: &NumberFormat,
) -> Result<bool, ParseError> {
    let intl_els: Vec<Node<'_, '_>> = children(nf_el, "intlFormat");
    if intl_els.len() > 1 {
        return err("A maximum of one intlFormat pattern for a numberFormat element.");
    }
    let mut intl_format = if intl_els.is_empty() {
        // python generated data keeps only pattern/leading-digits/format on
        // intl entries (the proto mergeFrom copy is narrowed on conversion).
        NumberFormat {
            pattern: national_format.pattern.clone(),
            format: national_format.format.clone(),
            leading_digits_pattern: national_format.leading_digits_pattern.clone(),
            national_prefix_formatting_rule: None,
            national_prefix_optional_when_formatting: false,
            domestic_carrier_code_formatting_rule: None,
        }
    } else {
        let mut f = NumberFormat {
            pattern: nf_el.attribute("pattern").unwrap_or("").to_string(),
            ..Default::default()
        };
        set_leading_digits_patterns(nf_el, &mut f)?;
        let value = element_text(intl_els[0], "intlFormat")?;
        if value != "NA" {
            f.format = Some(value);
        }
        f
    };
    let explicit = !intl_els.is_empty();
    if intl_format.format.is_some() {
        // python data never emits `leading_digits_pattern` for an unset value;
        // keep clone as built.
        md.intl_number_format.push(std::mem::take(&mut intl_format));
    }
    Ok(explicit)
}

/// Java `loadNationalFormat`.
fn load_national_format(
    region_id: &str,
    nf_el: Node<'_, '_>,
    format: &mut NumberFormat,
) -> Result<(), ParseError> {
    set_leading_digits_patterns(nf_el, format)?;
    format.pattern = validate_re(nf_el.attribute("pattern").unwrap_or(""), false)?;
    let fmt_els: Vec<Node<'_, '_>> = children(nf_el, "format");
    if fmt_els.len() != 1 {
        return err(format!(
            "One format pattern for a numberFormat element should be defined (found {}), region {region_id}",
            fmt_els.len()
        ));
    }
    format.format = Some(element_text(fmt_els[0], "format")?);
    Ok(())
}

/// Java `loadAvailableFormats`.
fn load_available_formats(
    md: &mut RegionMetadata,
    territory: Node<'_, '_>,
    national_prefix: &str,
    territory_npfr: String,
    territory_npoqf: bool,
) -> Result<(), ParseError> {
    let territory_carrier_rule = if territory.has_attribute("carrierCodeFormattingRule") {
        Some(validate_re(
            &carrier_rule_from(territory, national_prefix),
            false,
        )?)
    } else {
        None
    };
    let mut has_explicit_intl = false;
    for af in children(territory, "availableFormats") {
        for nf_el in children(af, "numberFormat") {
            let mut format = NumberFormat::default();
            if nf_el.has_attribute("nationalPrefixFormattingRule") {
                format.national_prefix_formatting_rule =
                    Some(np_formatting_rule_from(nf_el, national_prefix));
            } else if !territory_npfr.is_empty() {
                format.national_prefix_formatting_rule = Some(territory_npfr.clone());
            }
            if nf_el.has_attribute("nationalPrefixOptionalWhenFormatting") {
                format.national_prefix_optional_when_formatting =
                    nf_el.attribute("nationalPrefixOptionalWhenFormatting") == Some("true");
            } else {
                format.national_prefix_optional_when_formatting = territory_npoqf;
            }
            if nf_el.has_attribute("carrierCodeFormattingRule") {
                format.domestic_carrier_code_formatting_rule = Some(validate_re(
                    &carrier_rule_from(nf_el, national_prefix),
                    false,
                )?);
            } else if let Some(ref rule) = territory_carrier_rule {
                format.domestic_carrier_code_formatting_rule = Some(rule.clone());
            }
            load_national_format(&md.id, nf_el, &mut format)?;
            let national_done = format.clone();
            md.number_format.push(national_done.clone());
            if load_international_format(md, nf_el, &national_done)? {
                has_explicit_intl = true;
            }
        }
    }
    if !has_explicit_intl {
        md.intl_number_format.clear();
    }
    Ok(())
}

/// Java `loadTerritoryTagMetadata`.
fn load_territory_tag_metadata(
    md: &mut RegionMetadata,
    element: Node<'_, '_>,
    national_prefix: &str,
) -> Result<(), ParseError> {
    if let Some(cc) = element.attribute("countryCode") {
        md.country_code = Some(
            cc.parse()
                .map_err(|_| ParseError(format!("bad countryCode {cc}")))?,
        );
    }
    if let Some(ld) = element.attribute("leadingDigits") {
        md.leading_digits = Some(validate_re(ld, false)?);
    }
    if let Some(ip) = element.attribute("internationalPrefix") {
        md.international_prefix = Some(validate_re(ip, false)?);
    }
    if let Some(pip) = element.attribute("preferredInternationalPrefix") {
        md.preferred_international_prefix = Some(pip.to_string());
    }
    if element.has_attribute("nationalPrefixForParsing") {
        let npfp = validate_re(element.attribute("nationalPrefixForParsing").unwrap(), true)?;
        md.national_prefix_for_parsing = Some(npfp);
        if let Some(nptr) = element.attribute("nationalPrefixTransformRule") {
            md.national_prefix_transform_rule = Some(refs_to_backslash(&validate_re(nptr, false)?));
        }
    }
    if !national_prefix.is_empty() {
        md.national_prefix = Some(national_prefix.to_string());
        if md.national_prefix_for_parsing.is_none() {
            md.national_prefix_for_parsing = Some(national_prefix.to_string());
        }
    }
    if let Some(ext) = element.attribute("preferredExtnPrefix") {
        md.preferred_extn_prefix = Some(ext.to_string());
    }
    if element.has_attribute("mainCountryForCode") {
        md.main_country_for_code = true;
    }
    if element.has_attribute("mobileNumberPortableRegion") {
        md.mobile_number_portable_region = true;
    }
    Ok(())
}

/// Java `loadCountryMetadata`.
fn load_country_metadata(
    element: Node<'_, '_>,
    is_short: bool,
    is_alt: bool,
) -> Result<RegionMetadata, ParseError> {
    let region_code = element.attribute("id").unwrap_or("").to_string();
    let national_prefix = element
        .attribute("nationalPrefix")
        .unwrap_or("")
        .to_string();
    let mut md = RegionMetadata {
        id: region_code.clone(),
        ..Default::default()
    };
    load_territory_tag_metadata(&mut md, element, &national_prefix)?;
    let territory_npfr = np_formatting_rule_from(element, &national_prefix);
    load_available_formats(
        &mut md,
        element,
        &national_prefix,
        territory_npfr,
        element.has_attribute("nationalPrefixOptionalWhenFormatting"),
    )?;
    if !is_alt {
        set_relevant_desc_patterns(&mut md, element, is_short)?;
    }
    Ok(md)
}

/// Parse a metadata XML file. `is_short`/`is_alt` mirror the Java builder's
/// filename-based flags.
pub fn parse_metadata_file(
    xml: &str,
    is_short: bool,
    is_alt: bool,
) -> Result<MetadataCollection, ParseError> {
    let doc = parse_xml(xml)?;
    let mut out = MetadataCollection::default();
    for territory in doc.descendants().filter(|n| n.has_tag_name("territory")) {
        out.regions
            .push(load_country_metadata(territory, is_short, is_alt)?);
    }
    for r in &mut out.regions {
        pythonify_format_refs(&mut r.number_format);
        pythonify_format_refs(&mut r.intl_number_format);
    }
    Ok(out)
}

/// python-phonenumbers stores group references as `\1` (python `re` style)
/// rather than the proto/java `$1`; `$CC` stays untouched. See
/// `phonenumbers.phonenumberutil._CC_STRING`.
pub fn refs_to_backslash(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '$' && matches!(chars.peek(), Some('1'..='9')) {
            let n = chars.next().expect("peeked");
            out.push('\\');
            out.push(n);
            continue;
        }
        out.push(c);
    }
    out
}

fn pythonify_format_refs(formats: &mut [NumberFormat]) {
    for f in formats {
        if let Some(v) = &f.format {
            f.format = Some(refs_to_backslash(v));
        }
        if let Some(v) = &f.national_prefix_formatting_rule {
            f.national_prefix_formatting_rule = Some(refs_to_backslash(v));
        }
        if let Some(v) = &f.domestic_carrier_code_formatting_rule {
            f.domestic_carrier_code_formatting_rule = Some(refs_to_backslash(v));
        }
    }
}

/// `PhoneNumberAlternateFormats.xml` parse entry.
pub fn parse_alt_formats(xml: &str) -> Result<AltFormatsFile, ParseError> {
    let doc = parse_xml(xml)?;
    let mut file = AltFormatsFile::default();
    for territory in doc.descendants().filter(|n| n.has_tag_name("territory")) {
        let cc: u32 = territory
            .attribute("countryCode")
            .ok_or_else(|| ParseError("alt format territory without countryCode".into()))?
            .parse()
            .map_err(|_| ParseError("bad alt format countryCode".into()))?;
        let col = load_country_metadata(territory, false, true)?;
        let mut fmts = col.number_format;
        pythonify_format_refs(&mut fmts);
        file.entries.push((cc, fmts));
    }
    Ok(file)
}
