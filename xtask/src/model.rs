//! Owned intermediate representation of libphonenumber metadata, mirroring the
//! structures that `python-phonenumbers` generates from the official XML via
//! Google's `BuildMetadataFromXml.java`.
//!
//! `Option<String>` fields mirror proto2 "has-field" semantics, which is also
//! how the python generated data distinguishes unset (`None`) from empty.

/// One `PhoneNumberDesc` proto message (post-processing rules applied).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NumberDesc {
    /// `None` when the desc element exists but carries no pattern.
    pub national_number_pattern: Option<String>,
    pub example_number: Option<String>,
    /// Sorted ascending; empty means "same lengths as the general desc"
    /// (python semantics).
    pub possible_length: Vec<i32>,
    pub possible_length_local_only: Vec<i32>,
}

impl NumberDesc {}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NumberFormat {
    pub pattern: String,
    /// `None` models the proto "unset" state (only reachable for an intl copy
    /// whose XML `intlFormat` was the `NA` sentinel — such entries are dropped
    /// by the builder, so in practice this is always `Some`).
    pub format: Option<String>,
    pub leading_digits_pattern: Vec<String>,
    pub national_prefix_formatting_rule: Option<String>,
    pub national_prefix_optional_when_formatting: bool,
    pub domestic_carrier_code_formatting_rule: Option<String>,
}

/// One `PhoneMetadata` proto message for a territory.
#[derive(Debug, Clone, Default)]
pub struct RegionMetadata {
    pub id: String,
    pub country_code: Option<u32>,
    pub international_prefix: Option<String>,
    pub preferred_international_prefix: Option<String>,
    pub national_prefix: Option<String>,
    pub preferred_extn_prefix: Option<String>,
    pub national_prefix_for_parsing: Option<String>,
    pub national_prefix_transform_rule: Option<String>,
    pub leading_digits: Option<String>,
    pub main_country_for_code: bool,
    pub mobile_number_portable_region: bool,
    // Regular-length phone-number descs (None = element absent).
    pub general_desc: NumberDesc,
    pub fixed_line: Option<NumberDesc>,
    pub mobile: Option<NumberDesc>,
    pub toll_free: Option<NumberDesc>,
    pub premium_rate: Option<NumberDesc>,
    pub shared_cost: Option<NumberDesc>,
    pub personal_number: Option<NumberDesc>,
    pub voip: Option<NumberDesc>,
    pub pager: Option<NumberDesc>,
    pub uan: Option<NumberDesc>,
    pub emergency: Option<NumberDesc>,
    pub voicemail: Option<NumberDesc>,
    pub no_international_dialling: Option<NumberDesc>,
    // Short-number descs.
    pub short_code: Option<NumberDesc>,
    pub standard_rate: Option<NumberDesc>,
    pub carrier_specific: Option<NumberDesc>,
    pub sms_services: Option<NumberDesc>,

    pub number_format: Vec<NumberFormat>,
    pub intl_number_format: Vec<NumberFormat>,
}

/// A complete parsed metadata file (mirrors `PhoneMetadataCollection`).
#[derive(Debug, Default)]
pub struct MetadataCollection {
    pub regions: Vec<RegionMetadata>,
}

/// `PhoneNumberAlternateFormats.xml`: one entry per territory element.
#[derive(Debug, Default)]
pub struct AltFormatsFile {
    pub entries: Vec<(u32 /*countryCode*/, Vec<NumberFormat>)>,
}
