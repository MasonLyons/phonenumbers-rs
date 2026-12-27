//! Runtime-visible metadata structures.
//!
//! These mirror the `PhoneMetadata` / `PhoneNumberDesc` / `NumberFormat`
//! objects that `python-phonenumbers` builds in its generated `region_XX.py`
//! data modules (`Option<&str>` modelling proto2 unset-vs-empty, which python
//! distinguishes as `None` vs `""`).

/// Compiled digit-prefix superset filter for one regular expression
/// (see `xtask::lut`): if a digit string matches the regex, the LUT accepts it.
#[derive(Debug, Clone, Copy)]
pub struct DigitLut {
    /// Number of meaningful positions; `masks.len() == depth`.
    pub depth: u8,
    /// `masks[k]` has bit `d` set iff digit `d` may occur at position `k`.
    pub masks: &'static [u16],
}

impl DigitLut {
    /// Nibble-LUT filter; dispatched to the SIMD kernel (bit-for-bit
    /// identical to the scalar reference in `phonenumbers_rs_simd::reference`). Digits
    /// must be values `0..=9`; out-of-range digits are rejected.
    #[inline]
    pub fn accepts(&self, digits: &[u8]) -> bool {
        phonenumbers_rs_simd::lut_accepts(self.masks, digits)
    }
}

/// One `PhoneNumberDesc` proto message.
#[derive(Debug, Clone, Copy)]
pub struct NumberDesc {
    pub national_number_pattern: Option<&'static str>,
    pub example_number: Option<&'static str>,
    /// Sorted ascending; empty means "same as general desc" (python semantics).
    pub possible_length: &'static [u8],
    pub possible_length_local_only: &'static [u8],
    /// Superset prefilter for `national_number_pattern`, when derivable.
    pub pattern_lut: Option<&'static DigitLut>,
}

impl NumberDesc {
    /// Python computes `is_empty()` descs on the fly; mirror "no pattern".
    #[inline]
    pub fn has_pattern(&self) -> bool {
        self.national_number_pattern.is_some()
    }
}

/// One `NumberFormat` proto message.
#[derive(Debug, Clone, Copy)]
pub struct NumberFormat {
    pub pattern: &'static str,
    pub format: Option<&'static str>,
    pub leading_digits_pattern: &'static [&'static str],
    pub national_prefix_formatting_rule: Option<&'static str>,
    pub national_prefix_optional_when_formatting: bool,
    pub domestic_carrier_code_formatting_rule: Option<&'static str>,
}

/// One `PhoneMetadata` proto message for a territory.
#[derive(Debug, Clone, Copy)]
pub struct RegionMetadata {
    pub id: &'static str,
    /// 0 = absent (short-number metadata has no country code).
    pub country_code: u32,
    pub international_prefix: Option<&'static str>,
    pub preferred_international_prefix: Option<&'static str>,
    pub national_prefix: Option<&'static str>,
    pub preferred_extn_prefix: Option<&'static str>,
    pub national_prefix_for_parsing: Option<&'static str>,
    pub national_prefix_transform_rule: Option<&'static str>,
    pub leading_digits: Option<&'static str>,
    /// Superset prefilter for `leading_digits`.
    pub leading_digits_lut: Option<&'static DigitLut>,
    pub main_country_for_code: bool,
    pub mobile_number_portable_region: bool,

    pub general_desc: &'static NumberDesc,
    pub fixed_line: Option<&'static NumberDesc>,
    pub mobile: Option<&'static NumberDesc>,
    pub toll_free: Option<&'static NumberDesc>,
    pub premium_rate: Option<&'static NumberDesc>,
    pub shared_cost: Option<&'static NumberDesc>,
    pub personal_number: Option<&'static NumberDesc>,
    pub voip: Option<&'static NumberDesc>,
    pub pager: Option<&'static NumberDesc>,
    pub uan: Option<&'static NumberDesc>,
    pub voicemail: Option<&'static NumberDesc>,
    pub no_international_dialling: Option<&'static NumberDesc>,
    // Short-number descs.
    pub emergency: Option<&'static NumberDesc>,
    pub short_code: Option<&'static NumberDesc>,
    pub standard_rate: Option<&'static NumberDesc>,
    pub carrier_specific: Option<&'static NumberDesc>,
    pub sms_services: Option<&'static NumberDesc>,

    pub number_format: &'static [NumberFormat],
    pub intl_number_format: &'static [NumberFormat],
}

impl RegionMetadata {
    /// Mirrors python `PhoneMetadata.same_mobile_and_fixed_line_pattern`.
    pub fn same_mobile_and_fixed_line_pattern(&self) -> bool {
        let f = self.fixed_line.and_then(|d| d.national_number_pattern);
        let m = self.mobile.and_then(|d| d.national_number_pattern);
        f == m
    }
}

/// Entry in the country-calling-code → regions index (main country first).
#[derive(Debug, Clone, Copy)]
pub struct CountryCodeEntry {
    pub region: &'static str,
    /// Region-level `leadingDigits` regex used to disambiguate sharing.
    pub leading_digits: Option<&'static str>,
    pub main: bool,
}

/// A region's geocoding descriptions indexed for longest-prefix lookup.
#[derive(Debug)]
pub struct GeoIndex {
    /// Sorted by (packed digits, length); `packed` stores digits as 4-bit
    /// nibbles, most significant first (`0x12_34…` for "1234…").
    pub keys: &'static [(u64, u8)],
    /// Parallel to `keys`: index into the value pool of the owning table.
    pub vals: &'static [u32],
}

/// Pack a digit string into the prefix-index key format used by [`GeoIndex`].
#[inline]
pub fn pack_prefix(digits: &[u8]) -> (u64, u8) {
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

impl GeoIndex {
    /// Longest-prefix match: returns the value id of the longest key that is a
    /// prefix of `digits` (up to 16 digits of resolution).
    pub fn longest_match(&self, digits: &[u8]) -> Option<u32> {
        let max_len = digits.len().min(16);
        for len in (1..=max_len).rev() {
            let key = pack_prefix(&digits[..len]);
            if let Ok(i) = self
                .keys
                .binary_search_by(|probe| (probe.0, probe.1).cmp(&key))
            {
                return Some(self.vals[i]);
            }
        }
        None
    }
}

/// Multi-language geodata table (geocoding descriptions or carrier names):
/// `(prefix, language) -> description`, sorted by `(packed, len, lang)`.
#[derive(Debug)]
pub struct LangGeoIndex {
    pub keys: &'static [(u64, u8)],
    pub langs: &'static [u8],
    pub vals: &'static [u32],
    pub descriptions: &'static [&'static str],
    pub languages: &'static [&'static str],
}

#[inline]
fn equal_range(keys: &[(u64, u8)], key: (u64, u8)) -> (usize, usize) {
    let lo = keys.partition_point(|&(k, l)| (k, l) < key);
    let mut hi = lo;
    while hi < keys.len() && keys[hi] == key {
        hi += 1;
    }
    (lo, hi)
}

impl LangGeoIndex {
    /// Longest-prefix lookup preferring `lang` (a language id in
    /// [`Self::languages`]); falls back to any language for the same prefix,
    /// mirroring the python geocoder/carrier fallback behaviour.
    pub fn lookup(&self, digits: &[u8], lang: u8) -> Option<(u8, &'static str)> {
        let max_len = digits.len().min(16);
        for len in (1..=max_len).rev() {
            let key = pack_prefix(&digits[..len]);
            // restrict to the equal range of (packed, len)
            let (lo, hi) = equal_range(self.keys, key);
            if lo < hi {
                let mut fallback: Option<(u8, &'static str)> = None;
                for i in lo..hi {
                    if self.langs[i] == lang {
                        return Some((lang, self.descriptions[self.vals[i] as usize]));
                    }
                    if fallback.is_none() {
                        fallback = Some((self.langs[i], self.descriptions[self.vals[i] as usize]));
                    }
                }
                if fallback.is_some() {
                    return fallback;
                }
            }
        }
        None
    }

    /// Language id for a language tag such as `"en"`.
    pub fn language_id(&self, tag: &str) -> Option<u8> {
        self.languages
            .iter()
            .position(|&l| l == tag)
            .map(|i| i as u8)
    }

    /// Raw equal-range of keys for the prefix `digits[..len]`; used to
    /// reproduce python's `_find_lang` locale-key policy on top of the flat
    /// table.
    pub fn prefix_range(&self, digits: &[u8], len: usize) -> Option<(usize, usize)> {
        if len == 0 || len > digits.len().min(16) {
            return None;
        }
        let key = crate::structs::pack_prefix(&digits[..len]);
        let (lo, hi) = equal_range(self.keys, key);
        if lo < hi {
            Some((lo, hi))
        } else {
            None
        }
    }

    /// Entry `i` as `(language tag, description)`.
    pub fn entry(&self, i: usize) -> (&'static str, &'static str) {
        (
            self.languages[self.langs[i] as usize],
            self.descriptions[self.vals[i] as usize],
        )
    }
}

/// Country display names: `(region, language) -> localized name`, mirroring
/// python `phonenumbers.geodata.locale.LOCALE_DATA` with `*` indirection
/// resolved at generation time.
#[derive(Debug)]
pub struct LocaleIndex {
    pub keys: &'static [(u16, u8)],
    pub vals: &'static [u32],
    pub languages: &'static [&'static str],
    pub names: &'static [&'static str],
}

impl LocaleIndex {
    fn pack_region(region: &str) -> Option<u16> {
        let b = region.as_bytes();
        if b.len() != 2 {
            return None;
        }
        Some(((b[0] as u16) << 8) | b[1] as u16)
    }

    /// python `_region_display_name` for an exact language tag.
    pub fn name(&self, region: &str, lang: &str) -> Option<&'static str> {
        let rk = Self::pack_region(region)?;
        let lid = self.languages.iter().position(|&l| l == lang)? as u8;
        let key = (rk, lid);
        let i = self.keys.binary_search(&key).ok()?;
        Some(self.names[self.vals[i] as usize])
    }
}

/// Timezone table: `prefix -> [zone id list]`.
#[derive(Debug)]
pub struct TimeZoneIndex {
    pub keys: &'static [(u64, u8)],
    pub vals: &'static [u32],
    pub list_off: &'static [u32],
    pub list_len: &'static [u16],
    pub ids_flat: &'static [u16],
    pub zone_names: &'static [&'static str],
}

impl TimeZoneIndex {
    /// Longest-prefix lookup returning the matched zone-id list.
    pub fn lookup(&self, digits: &[u8]) -> Option<&'static [u16]> {
        let max_len = digits.len().min(16);
        for len in (1..=max_len).rev() {
            let key = pack_prefix(&digits[..len]);
            if let Ok(i) = self.keys.binary_search_by(|p| (p.0, p.1).cmp(&key)) {
                let list = self.vals[i] as usize;
                let off = self.list_off[list] as usize;
                let len = self.list_len[list] as usize;
                return Some(&self.ids_flat[off..off + len]);
            }
        }
        None
    }

    /// Map a zone id to its canonical CLDR name.
    #[inline]
    pub fn zone_name(&self, id: u16) -> &'static str {
        self.zone_names[id as usize]
    }
}
