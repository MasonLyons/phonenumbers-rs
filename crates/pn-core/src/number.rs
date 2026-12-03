//! The `PhoneNumber` value type and parse error type, mirroring
//! `phonenumbers.phonenumber.PhoneNumber` and
//! `phonenumbers.phonenumberutil.NumberParseException`.

/// Where the country calling code of a parsed number came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CountryCodeSource {
    Unspecified = 0,
    FromNumberWithPlusSign = 1,
    FromNumberWithIdd = 5,
    FromNumberWithoutPlusSign = 10,
    FromDefaultCountry = 20,
}

impl Default for CountryCodeSource {
    fn default() -> Self {
        Self::Unspecified
    }
}

impl CountryCodeSource {
    /// The python-compatible integer value.
    pub fn as_int(self) -> u8 {
        self as u8
    }
}

/// An international phone number. `national_number` is the national
/// (significant) number without any trunk prefix, kept as an integer exactly
/// like python (`None` distinguishes "unset").
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PhoneNumber {
    pub country_code: Option<u32>,
    pub national_number: Option<u64>,
    pub extension: Option<String>,
    pub italian_leading_zero: Option<bool>,
    pub number_of_leading_zeros: Option<u32>,
    pub raw_input: Option<String>,
    pub country_code_source: CountryCodeSource,
    pub preferred_domestic_carrier_code: Option<String>,
}

impl PhoneNumber {
    pub fn new() -> Self {
        Self::default()
    }

    /// python `PhoneNumber.has_italian_leading_zero()` →
    /// `italian_leading_zero is not None`.
    #[inline]
    pub fn has_italian_leading_zero(&self) -> bool {
        self.italian_leading_zero.is_some()
    }

    /// python truthiness of `italian_leading_zero`.
    #[inline]
    pub fn italian_leading_zero_is_true(&self) -> bool {
        self.italian_leading_zero == Some(true)
    }

    #[inline]
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// Why a string could not be parsed as a phone number (mirrors
/// `NumberParseException` error types, with identical numbering).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ErrorType {
    /// The country code supplied did not belong to a supported country or
    /// non-geographical entity.
    InvalidCountryCode = 0,
    /// The string is not a viable phone number (fewer than 3 digits, or bad
    /// RFC3966 phone-context).
    NotANumber = 1,
    /// Started with an IDD prefix, but too short afterwards.
    TooShortAfterIdd = 2,
    /// After country code stripping, fewer digits than any valid number.
    TooShortNsn = 3,
    /// More digits than any valid phone number could have.
    TooLong = 4,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberParseException {
    pub error_type: ErrorType,
    pub msg: String,
}

impl NumberParseException {
    pub fn new(error_type: ErrorType, msg: impl Into<String>) -> Self {
        Self { error_type, msg: msg.into() }
    }
}

impl std::fmt::Display for NumberParseException {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "({:?}) {}", self.error_type, self.msg)
    }
}

impl std::error::Error for NumberParseException {}
