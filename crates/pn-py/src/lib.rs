//! `pn-py` — PyO3 bindings exposing the `phonenumbers`-compatible API as the
//! Python module `phonenumbers_rs._native`.
//!
//! Every type and function mirrors `phonenumbers` (daviddrysdale/python-
//! phonenumbers) semantics exactly; the heavy lifting happens in `pn-core`.

use pyo3::create_exception;
use pyo3::exceptions::PyException;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyList, PySet};

use pn_core::as_you_type::AsYouTypeFormatter as CoreAsYouTypeFormatter;
use pn_core::format::PhoneNumberFormat as Pnf;
use pn_core::number::PhoneNumber as CorePhoneNumber;
use pn_core::region_meta::PhoneNumberType;
use pn_core::CountryCodeSource as Ccs;

// ---------------------------------------------------------------------------
// Exceptions
// ---------------------------------------------------------------------------

create_exception!(
    phonenumbers_rs._native,
    NumberParseException,
    PyException,
    "Raised when a string cannot be parsed as a phone number."
);

fn parse_error_to_py(py: Python, err: pn_core::NumberParseException) -> PyErr {
    let code = err.error_type as u16;
    let exc = NumberParseException::new_err(err.msg.clone());
    let obj = exc.value(py);
    let _ = obj.setattr("error_type", code);
    let _ = obj.setattr("message", err.msg);
    PyErr::from_value(obj.clone().into_any())
}

// ---------------------------------------------------------------------------
// PhoneNumber
// ---------------------------------------------------------------------------

/// python `phonenumbers.PhoneNumber` (protobuf message) duck-compatible class.
#[pyclass(module = "phonenumbers_rs._native", name = "PhoneNumber")]
#[derive(Clone, Debug)]
pub struct PyPhoneNumber {
    pub(crate) inner: CorePhoneNumber,
}

impl PyPhoneNumber {
    fn new(inner: CorePhoneNumber) -> Self {
        Self { inner }
    }
}

#[pymethods]
impl PyPhoneNumber {
    #[new]
    #[pyo3(signature = (country_code=None, national_number=None, extension=None,
                        italian_leading_zero=None, number_of_leading_zeros=None,
                        raw_input=None, country_code_source=0,
                        preferred_domestic_carrier_code=None))]
    #[allow(clippy::too_many_arguments)]
    fn py_new(
        country_code: Option<u32>,
        national_number: Option<u64>,
        extension: Option<String>,
        italian_leading_zero: Option<bool>,
        number_of_leading_zeros: Option<u32>,
        raw_input: Option<String>,
        country_code_source: u8,
        preferred_domestic_carrier_code: Option<String>,
    ) -> Self {
        let mut inner = CorePhoneNumber::default();
        inner.country_code = country_code;
        inner.national_number = national_number;
        inner.extension = extension;
        inner.italian_leading_zero = italian_leading_zero;
        inner.number_of_leading_zeros = number_of_leading_zeros;
        inner.raw_input = raw_input;
        inner.country_code_source = ccs_from_int(country_code_source);
        inner.preferred_domestic_carrier_code = preferred_domestic_carrier_code;
        Self::new(inner)
    }

    #[getter]
    fn country_code(&self) -> Option<u32> {
        self.inner.country_code
    }
    #[setter]
    fn set_country_code(&mut self, v: Option<u32>) {
        self.inner.country_code = v;
    }

    #[getter]
    fn national_number(&self) -> Option<u64> {
        self.inner.national_number
    }
    #[setter]
    fn set_national_number(&mut self, v: Option<u64>) {
        self.inner.national_number = v;
    }

    #[getter]
    fn extension(&self) -> Option<String> {
        self.inner.extension.clone()
    }
    #[setter]
    fn set_extension(&mut self, v: Option<String>) {
        self.inner.extension = v;
    }

    #[getter]
    fn italian_leading_zero(&self) -> Option<bool> {
        self.inner.italian_leading_zero
    }
    #[setter]
    fn set_italian_leading_zero(&mut self, v: Option<bool>) {
        self.inner.italian_leading_zero = v;
    }

    #[getter]
    fn number_of_leading_zeros(&self) -> Option<u32> {
        self.inner.number_of_leading_zeros
    }
    #[setter]
    fn set_number_of_leading_zeros(&mut self, v: Option<u32>) {
        self.inner.number_of_leading_zeros = v;
    }

    #[getter]
    fn country_code_source(&self) -> u8 {
        self.inner.country_code_source as u8
    }
    #[setter]
    fn set_country_code_source(&mut self, v: u8) {
        self.inner.country_code_source = ccs_from_int(v);
    }

    #[getter]
    fn preferred_domestic_carrier_code(&self) -> Option<String> {
        self.inner.preferred_domestic_carrier_code.clone()
    }
    #[setter]
    fn set_preferred_domestic_carrier_code(&mut self, v: Option<String>) {
        self.inner.preferred_domestic_carrier_code = v;
    }

    #[getter]
    fn raw_input(&self) -> Option<String> {
        self.inner.raw_input.clone()
    }
    #[setter]
    fn set_raw_input(&mut self, v: Option<String>) {
        self.inner.raw_input = v;
    }

    // --- python `PhoneNumber` methods ---------------------------------------

    fn clear(&mut self) {
        self.inner = CorePhoneNumber::default();
    }

    fn merge_from(&mut self, other: &PyPhoneNumber) {
        let o = &other.inner;
        if o.country_code.is_some() {
            self.inner.country_code = o.country_code;
        }
        if o.national_number.is_some() {
            self.inner.national_number = o.national_number;
        }
        if o.extension.is_some() {
            self.inner.extension = o.extension.clone();
        }
        if o.italian_leading_zero.is_some() {
            self.inner.italian_leading_zero = o.italian_leading_zero;
        }
        if o.number_of_leading_zeros.is_some() {
            self.inner.number_of_leading_zeros = o.number_of_leading_zeros;
        }
        if o.raw_input.is_some() {
            self.inner.raw_input = o.raw_input.clone();
        }
        if o.country_code_source != Ccs::Unspecified {
            self.inner.country_code_source = o.country_code_source;
        }
        if o.preferred_domestic_carrier_code.is_some() {
            self.inner.preferred_domestic_carrier_code =
                o.preferred_domestic_carrier_code.clone();
        }
    }

    fn copy(&self) -> Self {
        Self::new(self.inner.clone())
    }

    fn __copy__(&self) -> Self {
        self.copy()
    }

    fn __deepcopy__(&self, _memo: &Bound<'_, PyAny>) -> Self {
        self.copy()
    }

    fn __eq__(&self, other: &Bound<'_, PyAny>) -> bool {
        match other.extract::<PyRef<'_, PyPhoneNumber>>() {
            Ok(other) => proto_value_eq(&self.inner, &other.inner),
            Err(_) => false,
        }
    }

    fn __ne__(&self, other: &Bound<'_, PyAny>) -> bool {
        !self.__eq__(other)
    }

    fn __repr__(&self) -> String {
        let core = &self.inner;
        let pyopt = |o: &Option<String>| match o {
            None => "None".to_string(),
            Some(v) => format!("'{v}'"),
        };
        format!(
            "PhoneNumber(country_code={}, national_number={}, extension={}, italian_leading_zero={}, number_of_leading_zeros={}, country_code_source={}, preferred_domestic_carrier_code={})",
            opt_i(core.country_code),
            opt_i(core.national_number),
            pyopt(&core.extension),
            match core.italian_leading_zero {
                None => "None".to_string(),
                Some(b) => if b { "True".into() } else { "False".into() },
            },
            opt_i(core.number_of_leading_zeros),
            core.country_code_source as u8,
            pyopt(&core.preferred_domestic_carrier_code),
        )
    }

    fn __str__(&self) -> String {
        let core = &self.inner;
        let mut result = format!(
            "Country Code: {} National Number: {}",
            opt_i(core.country_code),
            opt_i(core.national_number)
        );
        if let Some(true) = core.italian_leading_zero {
            result += " Leading Zero(s): True";
        }
        if let Some(n) = core.number_of_leading_zeros {
            result += &format!(" Number of leading zeros: {n}");
        }
        if let Some(e) = &core.extension {
            result += &format!(" Extension: {e}");
        }
        if core.country_code_source != Ccs::Unspecified {
            result += &format!(" Country Code Source: {}", core.country_code_source as u8);
        }
        if let Some(c) = &core.preferred_domestic_carrier_code {
            result += &format!(" Preferred Domestic Carrier Code: {c}");
        }
        result
    }
}

fn opt_i<T: std::fmt::Display + Copy>(v: Option<T>) -> String {
    match v {
        None => "None".to_string(),
        Some(x) => x.to_string(),
    }
}

fn ccs_from_int(v: u8) -> Ccs {
    match v {
        1 => Ccs::FromNumberWithPlusSign,
        5 => Ccs::FromNumberWithIdd,
        10 => Ccs::FromNumberWithoutPlusSign,
        20 => Ccs::FromDefaultCountry,
        _ => Ccs::Unspecified,
    }
}

// ---------------------------------------------------------------------------
// Enum-like constant holder classes
// ---------------------------------------------------------------------------

macro_rules! const_class {
    ($rust:ident, $lit:literal, $($attr:ident = $val:expr),* $(,)?) => {
        #[pyclass(module = "phonenumbers_rs._native", name = $lit)]
        #[derive(Debug)]
        struct $rust {}
        #[pymethods]
        impl $rust {
            $(
                #[classattr]
                #[allow(non_snake_case)]
                fn $attr() -> i32 {
                    $val
                }
            )*
        }
    };
}

const_class!(PyPhoneNumberFormat, "PhoneNumberFormat",
    E164 = 0, INTERNATIONAL = 1, NATIONAL = 2, RFC3966 = 3);
const_class!(PyCountryCodeSource, "CountryCodeSource",
    UNSPECIFIED = 0, FROM_NUMBER_WITH_PLUS_SIGN = 1, FROM_NUMBER_WITH_IDD = 5,
    FROM_NUMBER_WITHOUT_PLUS_SIGN = 10, FROM_DEFAULT_COUNTRY = 20);
const_class!(PyPhoneNumberType, "PhoneNumberType",
    FIXED_LINE = 0, MOBILE = 1, FIXED_LINE_OR_MOBILE = 2, TOLL_FREE = 3,
    PREMIUM_RATE = 4, SHARED_COST = 5, VOIP = 6, PERSONAL_NUMBER = 7,
    PAGER = 8, UAN = 9, VOICEMAIL = 10, UNKNOWN = 99);
const_class!(PyValidationResult, "ValidationResult",
    IS_POSSIBLE = 0, INVALID_COUNTRY_CODE = 1, TOO_SHORT = 2, TOO_LONG = 3,
    IS_POSSIBLE_LOCAL_ONLY = 4, INVALID_LENGTH = 5);
const_class!(PyMatchType, "MatchType",
    NOT_A_NUMBER = 0, NO_MATCH = 1, SHORT_NSN_MATCH = 2, NSN_MATCH = 3,
    EXACT_MATCH = 4);
const_class!(PyLeniency, "Leniency", POSSIBLE = 0, VALID = 1, STRICT_GROUPING = 2, EXACT_GROUPING = 3);

// ---------------------------------------------------------------------------
// Small helpers
// ---------------------------------------------------------------------------

/// python `PhoneNumber.__eq__`: field-wise equality where None != 0/"",
/// with italian_leading_zero compared via bool().
fn proto_value_eq(a: &CorePhoneNumber, b: &CorePhoneNumber) -> bool {
    a.country_code == b.country_code
        && a.national_number == b.national_number
        && a.extension == b.extension
        && a.italian_leading_zero.unwrap_or(false) == b.italian_leading_zero.unwrap_or(false)
        && a.number_of_leading_zeros == b.number_of_leading_zeros
        && a.raw_input == b.raw_input
        && a.country_code_source == b.country_code_source
        && a.preferred_domestic_carrier_code == b.preferred_domestic_carrier_code
}

fn fmt_from_int(v: u8) -> PyResult<Pnf> {
    match v {
        0 => Ok(Pnf::E164),
        1 => Ok(Pnf::International),
        2 => Ok(Pnf::National),
        3 => Ok(Pnf::Rfc3966),
        _ => Err(PyValueError::new_err(format!(
            "invalid PhoneNumberFormat {v}"
        ))),
    }
}

fn type_from_int(v: i32) -> PhoneNumberType {
    match v {
        0 => PhoneNumberType::FixedLine,
        1 => PhoneNumberType::Mobile,
        2 => PhoneNumberType::FixedLineOrMobile,
        3 => PhoneNumberType::TollFree,
        4 => PhoneNumberType::PremiumRate,
        5 => PhoneNumberType::SharedCost,
        6 => PhoneNumberType::Voip,
        7 => PhoneNumberType::PersonalNumber,
        8 => PhoneNumberType::Pager,
        9 => PhoneNumberType::Uan,
        10 => PhoneNumberType::Voicemail,
        _ => PhoneNumberType::Unknown,
    }
}

// ---------------------------------------------------------------------------
// Core functions
// ---------------------------------------------------------------------------

#[pyfunction]
#[pyo3(signature = (number, default_region=None, keep_raw_input=false))]
fn parse(
    py: Python,
    number: &str,
    default_region: Option<&str>,
    keep_raw_input: bool,
) -> PyResult<PyPhoneNumber> {
    pn_core::parse::parse(number, default_region, keep_raw_input)
        .map(PyPhoneNumber::new)
        .map_err(|e| parse_error_to_py(py, e))
}

#[pyfunction]
#[pyo3(signature = (number, default_region=None))]
fn parse_and_keep_raw_input(
    py: Python,
    number: &str,
    default_region: Option<&str>,
) -> PyResult<PyPhoneNumber> {
    pn_core::parse::parse(number, default_region, true)
        .map(PyPhoneNumber::new)
        .map_err(|e| parse_error_to_py(py, e))
}

#[pyfunction]
fn is_valid_number(numobj: PyRef<'_, PyPhoneNumber>) -> bool {
    pn_core::validation::is_valid_number(&numobj.inner)
}

#[pyfunction]
fn is_valid_number_for_region(
    numobj: PyRef<'_, PyPhoneNumber>,
    region_code: Option<&str>,
) -> bool {
    pn_core::validation::is_valid_number_for_region(&numobj.inner, region_code)
}

#[pyfunction]
fn is_possible_number(numobj: PyRef<'_, PyPhoneNumber>) -> bool {
    pn_core::validation::is_possible_number(&numobj.inner)
}

#[pyfunction]
fn is_possible_number_with_reason(numobj: PyRef<'_, PyPhoneNumber>) -> u8 {
    pn_core::validation::is_possible_number_with_reason(&numobj.inner) as u8
}

#[pyfunction]
fn is_possible_number_for_type(numobj: PyRef<'_, PyPhoneNumber>, num_type: i32) -> bool {
    pn_core::validation::is_possible_number_for_type(&numobj.inner, type_from_int(num_type))
}

#[pyfunction]
fn is_possible_number_for_type_with_reason(
    numobj: PyRef<'_, PyPhoneNumber>,
    num_type: i32,
) -> u8 {
    pn_core::validation::is_possible_number_for_type_with_reason(
        &numobj.inner,
        type_from_int(num_type),
    ) as u8
}

#[pyfunction]
fn example_number(numobj_region: &str) -> Option<PyPhoneNumber> {
    pn_core::validation::example_number(numobj_region).map(PyPhoneNumber::new)
}

#[pyfunction]
fn example_number_for_type(
    region_code: Option<&str>,
    num_type: Option<i32>,
) -> Option<PyPhoneNumber> {
    let t = num_type.map_or(PhoneNumberType::FixedLine, type_from_int);
    pn_core::validation::example_number_for_type(region_code, t).map(PyPhoneNumber::new)
}

#[pyfunction]
fn example_mobile_number_for_type(region_code: &str) -> Option<PyPhoneNumber> {
    pn_core::validation::example_mobile_number_for_type(region_code).map(PyPhoneNumber::new)
}

#[pyfunction]
fn example_number_for_non_geo_entity(country_calling_code: u32) -> Option<PyPhoneNumber> {
    pn_core::validation::example_number_for_non_geo_entity(country_calling_code)
        .map(PyPhoneNumber::new)
}

#[pyfunction]
fn national_significant_number(numobj: PyRef<'_, PyPhoneNumber>) -> String {
    pn_core::validation::national_significant_number(&numobj.inner)
}

#[pyfunction]
fn get_number_type(numobj: PyRef<'_, PyPhoneNumber>) -> i32 {
    pn_core::validation::number_type(&numobj.inner) as i32
}

#[pyfunction]
fn region_code_for_number(numobj: PyRef<'_, PyPhoneNumber>) -> Option<&'static str> {
    pn_core::validation::region_code_for_number(&numobj.inner)
}

#[pyfunction]
fn region_code_for_country_code(cc: u32) -> &'static str {
    pn_core::region_meta::region_code_for_country_code(cc)
}

#[pyfunction]
fn country_code_for_region(region: &str) -> u32 {
    pn_core::validation::country_code_for_region(&region.to_uppercase())
}

#[pyfunction]
fn country_code_for_valid_region(region: &str) -> u32 {
    pn_core::validation::country_code_for_valid_region(&region.to_uppercase())
}

#[pyfunction]
fn supported_regions(py: Python) -> PyResult<PyObject> {
    let items = pn_metadata::supported_regions();
    PyList::new(py, items.iter())
        .map(|l| l.into())
        .map_err(Into::into)
}

#[pyfunction]
fn supported_calling_codes(py: Python) -> PyResult<PyObject> {
    let mut codes: Vec<u32> = pn_metadata::supported_regions()
        .iter()
        .map(|r| pn_metadata::country_code_for_region(r))
        .collect();
    codes.sort_unstable();
    codes.dedup();
    Ok(PyList::new(py, codes)?.into())
}

#[pyfunction]
fn truncate_too_long_number(mut numobj: PyRefMut<'_, PyPhoneNumber>) -> bool {
    pn_core::validation::truncate_too_long_number(&mut numobj.inner)
}

#[pyfunction]
fn format_number(numobj: PyRef<'_, PyPhoneNumber>, number_format: u8) -> PyResult<String> {
    Ok(pn_core::format::format_number(
        &numobj.inner,
        fmt_from_int(number_format)?,
    ))
}

#[pyfunction]
fn format_number_for_mobile_dialing(
    numobj: PyRef<'_, PyPhoneNumber>,
    region_calling_from: &str,
    keep_raw_input: bool,
) -> PyResult<String> {
    Ok(pn_core::format::format_number_for_mobile_dialing(
        &numobj.inner,
        region_calling_from,
        keep_raw_input,
    ))
}

#[pyfunction]
fn format_national_number_with_carrier_code(
    numobj: PyRef<'_, PyPhoneNumber>,
    carrier_code: &str,
) -> String {
    pn_core::format::format_national_number_with_carrier_code(&numobj.inner, carrier_code)
}

#[pyfunction]
fn format_out_of_country_calling_number(
    numobj: PyRef<'_, PyPhoneNumber>,
    region_calling_from: &str,
) -> String {
    pn_core::format::format_out_of_country_calling_number(&numobj.inner, region_calling_from)
}

#[pyfunction]
fn format_out_of_country_keeping_alpha_chars(
    numobj: PyRef<'_, PyPhoneNumber>,
    region_calling_from: &str,
) -> String {
    pn_core::format::format_out_of_country_keeping_alpha_chars(&numobj.inner, region_calling_from)
}

#[pyfunction]
fn format_in_original_format(
    numobj: PyRef<'_, PyPhoneNumber>,
    region_calling_from: &str,
) -> String {
    pn_core::format::format_in_original_format(&numobj.inner, region_calling_from)
}

/// union of PhoneNumber | str for is_number_match.
#[derive(FromPyObject)]
pub enum NumberOrString<'a> {
    Num(PyRef<'a, PyPhoneNumber>),
    Str(String),
}

#[pyfunction]
fn is_number_match(a: NumberOrString<'_>, b: NumberOrString<'_>) -> u8 {
    use pn_core::validation::{
        is_number_match_obj_str, is_number_match_objs, is_number_match_strs,
    };
    let m = match (a, b) {
        (NumberOrString::Num(x), NumberOrString::Num(y)) => is_number_match_objs(&x.inner, &y.inner),
        (NumberOrString::Num(x), NumberOrString::Str(y)) => is_number_match_obj_str(&x.inner, &y),
        (NumberOrString::Str(x), NumberOrString::Num(y)) => is_number_match_obj_str(&y.inner, &x),
        (NumberOrString::Str(x), NumberOrString::Str(y)) => is_number_match_strs(&x, &y),
    };
    m as u8
}

#[pyfunction]
fn is_nanpa_country(country_or_region: &str) -> bool {
    pn_core::validation::is_nanpa_country(&country_or_region.to_uppercase())
}

#[pyfunction]
fn is_mobile_number_portable_region(region_code: Option<&str>) -> bool {
    pn_core::validation::is_mobile_number_portable_region(region_code)
}

#[pyfunction]
fn is_alpha_number(numobj: PyRef<'_, PyPhoneNumber>) -> bool {
    let nsn = pn_core::validation::national_significant_number(&numobj.inner);
    pn_core::validation::is_alpha_number(&nsn)
}

#[pyfunction]
fn can_be_internationally_dialled(numobj: PyRef<'_, PyPhoneNumber>) -> bool {
    pn_core::validation::can_be_internationally_dialled(&numobj.inner)
}

#[pyfunction]
fn ndd_prefix_for_region(region_code: &str, strip_non_digits: bool) -> Option<String> {
    pn_core::validation::ndd_prefix_for_region(&region_code.to_uppercase(), strip_non_digits)
}

#[pyfunction]
#[pyo3(signature = (number, keep_non_digits=false))]
fn normalize_digits_only(number: &str, keep_non_digits: bool) -> String {
    pn_core::normalize::normalize_digits_only(number, keep_non_digits)
}

#[pyfunction]
fn normalize_number(number: &str) -> String {
    pn_core::normalize::normalize(number)
}

#[pyfunction]
fn normalize_diallable_chars_only(number: &str) -> String {
    pn_core::normalize::normalize_diallable_chars_only(number)
}

#[pyfunction]
fn convert_alpha_chars_in_number(number: &str) -> String {
    pn_core::normalize::convert_alpha_characters_in_number(number)
}

// ---------------------------------------------------------------------------
// AsYouTypeFormatter
// ---------------------------------------------------------------------------

#[pyclass(module = "phonenumbers_rs._native", name = "AsYouTypeFormatter", unsendable)]
struct PyAsYouTypeFormatter {
    formatter: CoreAsYouTypeFormatter,
}

#[pymethods]
impl PyAsYouTypeFormatter {
    #[new]
    #[pyo3(signature = (country_code=None, _use_original_numbers=false))]
    fn new(country_code: Option<&str>, _use_original_numbers: bool) -> Self {
        Self {
            formatter: CoreAsYouTypeFormatter::new(country_code.unwrap_or("ZZ")),
        }
    }

    fn clear(&mut self) -> String {
        self.formatter.clear()
    }

    #[pyo3(signature = (next_char, _remember_position=false))]
    fn input_digit(&mut self, next_char: &str, _remember_position: bool) -> Option<String> {
        if next_char.is_empty() {
            return Some(self.formatter.get_current_output().to_string());
        }
        let c = next_char.chars().next().unwrap();
        Some(self.formatter.input_digit(c, false))
    }

    #[pyo3(signature = (next_char, _remember_position=false))]
    fn input_digit_and_result(
        &mut self,
        next_char: &str,
        _remember_position: bool,
    ) -> PyResult<(String, String)> {
        let input_result = next_char.to_string();
        let formatted = self.input_digit(next_char, false).unwrap_or_default();
        Ok((input_result, formatted))
    }

    fn get_current_location(&self) -> String {
        self.formatter.get_current_output().to_string()
    }
}

// ---------------------------------------------------------------------------
// PhoneNumberMatcher / find_numbers
// ---------------------------------------------------------------------------

#[pyclass(module = "phonenumbers_rs._native", name = "PhoneNumberMatch")]
struct PyPhoneNumberMatch {
    inner: pn_core::matcher::PhoneNumberMatch,
}

#[pymethods]
impl PyPhoneNumberMatch {
    #[getter]
    fn start(&self) -> usize {
        self.inner.start
    }
    #[getter]
    fn end(&self) -> usize {
        self.inner.end()
    }
    #[getter]
    fn raw_string(&self) -> &str {
        &self.inner.raw_string
    }
    #[getter]
    fn number(&self) -> PyPhoneNumber {
        PyPhoneNumber::new(self.inner.number.clone())
    }
    fn __repr__(&self) -> String {
        format!(
            "PhoneNumberMatch[{},{}\"{}\"]",
            self.inner.start,
            self.inner.end(),
            self.inner.raw_string
        )
    }
}

fn leniency_from_int(v: u8) -> PyResult<pn_core::matcher::Leniency> {
    use pn_core::matcher::Leniency;
    match v {
        0 => Ok(Leniency::Possible),
        1 => Ok(Leniency::Valid),
        2 => Ok(Leniency::StrictGrouping),
        3 => Ok(Leniency::ExactGrouping),
        _ => Err(PyValueError::new_err(format!("invalid leniency {v}"))),
    }
}

#[pyclass(module = "phonenumbers_rs._native", name = "PhoneNumberMatcher", unsendable)]
struct PyPhoneNumberMatcher {
    inner: pn_core::matcher::PhoneNumberMatcher,
}

#[pymethods]
impl PyPhoneNumberMatcher {
    #[new]
    #[pyo3(signature = (text, region=None, leniency=1, max_tries=65535, min_candidate_length=1))]
    fn new(
        text: &str,
        region: Option<&str>,
        leniency: u8,
        max_tries: i64,
        min_candidate_length: usize,
    ) -> PyResult<Self> {
        let leniency = leniency_from_int(leniency)?;
        let inner = pn_core::matcher::PhoneNumberMatcher::new(
            text,
            region,
            leniency,
            max_tries,
            min_candidate_length,
        )
        .map_err(|_| PyValueError::new_err("max_tries must be >= 0"))?;
        Ok(Self { inner })
    }

    fn __iter__(slf: PyRef<'_, Self>) -> PyRef<'_, Self> {
        slf
    }

    fn __next__(&mut self) -> Option<PyPhoneNumberMatch> {
        self.inner.next_match().map(|m| PyPhoneNumberMatch { inner: m })
    }
}

#[pyfunction]
#[pyo3(signature = (text, region=None, leniency=1, max_tries=65535, min_candidate_length=1))]
fn find_numbers(
    text: &str,
    region: Option<&str>,
    leniency: u8,
    max_tries: i64,
    min_candidate_length: usize,
) -> PyResult<Vec<PyPhoneNumberMatch>> {
    let leniency = leniency_from_int(leniency)?;
    Ok(pn_core::matcher::find_numbers(
        text,
        region,
        leniency,
        max_tries,
        min_candidate_length,
    )
    .into_iter()
    .map(|m| PyPhoneNumberMatch { inner: m })
    .collect())
}

// ---------------------------------------------------------------------------
// geocoder / carrier / timezone submodules
// ---------------------------------------------------------------------------

#[pymodule]
fn geocoder(m: &Bound<'_, PyModule>) -> PyResult<()> {
    #[pyfunction]
    #[pyo3(signature = (numobj, lang, script=None, region=None))]
    fn description_for_number(
        numobj: PyRef<'_, PyPhoneNumber>,
        lang: &str,
        script: Option<&str>,
        region: Option<&str>,
    ) -> String {
        pn_core::geodata::description_for_number(&numobj.inner, lang, script, region)
    }

    #[pyfunction]
    #[pyo3(signature = (numobj, lang, script=None, region=None))]
    fn description_for_valid_number(
        numobj: PyRef<'_, PyPhoneNumber>,
        lang: &str,
        script: Option<&str>,
        region: Option<&str>,
    ) -> String {
        pn_core::geodata::description_for_valid_number(&numobj.inner, lang, script, region)
    }

    #[pyfunction]
    #[pyo3(signature = (numobj, lang, script=None, region=None))]
    fn country_name_for_number(
        numobj: PyRef<'_, PyPhoneNumber>,
        lang: &str,
        script: Option<&str>,
        region: Option<&str>,
    ) -> String {
        pn_core::geodata::country_name_for_number(&numobj.inner, lang, script, region)
    }

    m.add_function(wrap_pyfunction!(description_for_number, m)?)?;
    m.add_function(wrap_pyfunction!(description_for_valid_number, m)?)?;
    m.add_function(wrap_pyfunction!(country_name_for_number, m)?)?;
    Ok(())
}

#[pymodule]
fn carrier(m: &Bound<'_, PyModule>) -> PyResult<()> {
    #[pyfunction]
    #[pyo3(signature = (numobj, lang, script=None, region=None))]
    fn name_for_number(
        numobj: PyRef<'_, PyPhoneNumber>,
        lang: &str,
        script: Option<&str>,
        region: Option<&str>,
    ) -> String {
        pn_core::geodata::carrier_name_for_number(&numobj.inner, lang, script, region)
    }

    #[pyfunction]
    #[pyo3(signature = (numobj, lang, script=None, region=None))]
    fn safe_display_name(
        numobj: PyRef<'_, PyPhoneNumber>,
        lang: &str,
        script: Option<&str>,
        region: Option<&str>,
    ) -> String {
        pn_core::geodata::carrier_safe_display_name(&numobj.inner, lang, script, region)
    }

    m.add_function(wrap_pyfunction!(name_for_number, m)?)?;
    m.add_function(wrap_pyfunction!(safe_display_name, m)?)?;
    Ok(())
}

#[pymodule]
fn timezone(m: &Bound<'_, PyModule>) -> PyResult<()> {
    #[pyfunction]
    fn time_zones_for_number(
        py: Python,
        numobj: PyRef<'_, PyPhoneNumber>,
    ) -> PyResult<PyObject> {
        let zones = pn_core::geodata::time_zones_for_number(&numobj.inner);
        Ok(PyList::new(py, zones)?.into())
    }

    #[pyfunction]
    fn time_zones_for_geographical_number(
        py: Python,
        numobj: PyRef<'_, PyPhoneNumber>,
    ) -> PyResult<PyObject> {
        let zones = pn_core::geodata::time_zones_for_geographical_number(&numobj.inner);
        Ok(PyList::new(py, zones)?.into())
    }

    m.add_function(wrap_pyfunction!(time_zones_for_number, m)?)?;
    m.add_function(wrap_pyfunction!(time_zones_for_geographical_number, m)?)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Batch APIs (GIL released)
// ---------------------------------------------------------------------------

#[pyfunction]
#[pyo3(signature = (numbers, default_region=None))]
fn parse_many(
    py: Python,
    numbers: Vec<String>,
    default_region: Option<String>,
) -> PyResult<Py<PyList>> {
    let region: Option<&str> = default_region.as_deref();
    let parsed: Vec<Option<CorePhoneNumber>> = py.allow_threads(|| {
        std::thread::scope(|s| {
            // chunk across a few workers; pn-core is fully thread-safe & static.
            let nthreads = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(1)
                .min(numbers.len().max(1))
                .min(16);
            let chunk = numbers.len().div_ceil(nthreads.max(1));
            let mut handles = Vec::new();
            for chunk_ref in numbers.chunks(chunk) {
                let chunk_ref: Vec<String> = chunk_ref.to_vec();
                handles.push(s.spawn(move || {
                    chunk_ref
                        .iter()
                        .map(|n| pn_core::parse::parse(n, region, false).ok())
                        .collect::<Vec<_>>()
                }));
            }
            let mut out = Vec::with_capacity(numbers.len());
            for h in handles {
                out.extend(h.join().unwrap());
            }
            out
        })
    });
    let list = PyList::empty(py);
    for p in parsed {
        let item = match p {
            Some(n) => PyPhoneNumber::new(n).into_pyobject(py)?.into_any(),
            None => py.None().into_bound(py),
        };
        list.append(item)?;
    }
    Ok(list.unbind())
}

#[pyfunction]
#[pyo3(signature = (numbers, default_region=None))]
fn validate_many(
    py: Python,
    numbers: Vec<String>,
    default_region: Option<String>,
) -> PyResult<Vec<bool>> {
    let region: Option<&str> = default_region.as_deref();
    Ok(py.allow_threads(|| {
        numbers
            .iter()
            .map(|n| {
                pn_core::parse::parse(n, region, false)
                    .map(|p| pn_core::validation::is_valid_number(&p))
                    .unwrap_or(false)
            })
            .collect()
    }))
}

#[pyfunction]
#[pyo3(signature = (numbers, number_format=2, default_region=None))]
fn format_many(
    py: Python,
    numbers: Vec<String>,
    number_format: u8,
    default_region: Option<String>,
) -> PyResult<Vec<Option<String>>> {
    let fmt = fmt_from_int(number_format)?;
    let region: Option<&str> = default_region.as_deref();
    Ok(py.allow_threads(|| {
        numbers
            .iter()
            .map(|n| {
                pn_core::parse::parse(n, region, false)
                    .ok()
                    .map(|p| pn_core::format::format_number(&p, fmt))
            })
            .collect()
    }))
}

// ---------------------------------------------------------------------------
// Module
// ---------------------------------------------------------------------------

const PY_ALL: &[&str] = &[
    "PhoneNumber",
    "PhoneNumberMatch",
    "PhoneNumberMatcher",
    "AsYouTypeFormatter",
    "NumberParseException",
    "PhoneNumberFormat",
    "CountryCodeSource",
    "PhoneNumberType",
    "ValidationResult",
    "MatchType",
    "Leniency",
    "parse",
    "parse_and_keep_raw_input",
    "parse_many",
    "validate_many",
    "format_many",
    "is_valid_number",
    "is_valid_number_for_region",
    "is_possible_number",
    "is_possible_number_with_reason",
    "is_possible_number_for_type",
    "is_possible_number_for_type_with_reason",
    "national_significant_number",
    "example_number_for_non_geo_entity",
    "example_mobile_number_for_type",
    "example_number_for_type",
    "example_number",
    "get_number_type",
    "number_type",
    "region_code_for_number",
    "region_code_for_country_code",
    "country_code_for_region",
    "country_code_for_valid_region",
    "supported_regions",
    "supported_calling_codes",
    "truncate_too_long_number",
    "format_number",
    "format_number_for_mobile_dialing",
    "format_national_number_with_carrier_code",
    "format_out_of_country_calling_number",
    "format_out_of_country_keeping_alpha_chars",
    "format_in_original_format",
    "is_number_match",
    "is_nanpa_country",
    "is_mobile_number_portable_region",
    "is_alpha_number",
    "can_be_internationally_dialled",
    "ndd_prefix_for_region",
    "normalize_digits_only",
    "normalize",
    "normalize_diallable_chars_only",
    "convert_alpha_chars_in_number",
    "find_numbers",
    "geocoder",
    "carrier",
    "timezone",
    "SUPPORTED_REGIONS",
    "__version__",
];

#[pymodule]
#[pyo3(name = "_native")]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyPhoneNumber>()?;
    m.add_class::<PyPhoneNumberMatch>()?;
    m.add_class::<PyPhoneNumberMatcher>()?;
    m.add_class::<PyAsYouTypeFormatter>()?;
    m.add_class::<PyPhoneNumberFormat>()?;
    m.add_class::<PyCountryCodeSource>()?;
    m.add_class::<PyPhoneNumberType>()?;
    m.add_class::<PyValidationResult>()?;
    m.add_class::<PyMatchType>()?;
    m.add_class::<PyLeniency>()?;
    m.add("NumberParseException", m.py().get_type::<NumberParseException>())?;

    m.add_function(wrap_pyfunction!(parse, m)?)?;
    m.add_function(wrap_pyfunction!(parse_and_keep_raw_input, m)?)?;
    m.add_function(wrap_pyfunction!(parse_many, m)?)?;
    m.add_function(wrap_pyfunction!(validate_many, m)?)?;
    m.add_function(wrap_pyfunction!(format_many, m)?)?;
    m.add_function(wrap_pyfunction!(is_valid_number, m)?)?;
    m.add_function(wrap_pyfunction!(is_valid_number_for_region, m)?)?;
    m.add_function(wrap_pyfunction!(is_possible_number, m)?)?;
    m.add_function(wrap_pyfunction!(is_possible_number_with_reason, m)?)?;
    m.add_function(wrap_pyfunction!(is_possible_number_for_type, m)?)?;
    m.add_function(wrap_pyfunction!(is_possible_number_for_type_with_reason, m)?)?;
    m.add_function(wrap_pyfunction!(national_significant_number, m)?)?;
    m.add_function(wrap_pyfunction!(example_number, m)?)?;
    m.add_function(wrap_pyfunction!(example_number_for_type, m)?)?;
    m.add_function(wrap_pyfunction!(example_mobile_number_for_type, m)?)?;
    m.add_function(wrap_pyfunction!(example_number_for_non_geo_entity, m)?)?;
    m.add_function(wrap_pyfunction!(get_number_type, m)?)?;
    m.add_function(wrap_pyfunction!(region_code_for_number, m)?)?;
    m.add_function(wrap_pyfunction!(region_code_for_country_code, m)?)?;
    m.add_function(wrap_pyfunction!(country_code_for_region, m)?)?;
    m.add_function(wrap_pyfunction!(country_code_for_valid_region, m)?)?;
    m.add_function(wrap_pyfunction!(supported_regions, m)?)?;
    m.add_function(wrap_pyfunction!(supported_calling_codes, m)?)?;
    m.add_function(wrap_pyfunction!(truncate_too_long_number, m)?)?;
    m.add_function(wrap_pyfunction!(format_number, m)?)?;
    m.add_function(wrap_pyfunction!(format_number_for_mobile_dialing, m)?)?;
    m.add_function(wrap_pyfunction!(format_national_number_with_carrier_code, m)?)?;
    m.add_function(wrap_pyfunction!(format_out_of_country_calling_number, m)?)?;
    m.add_function(wrap_pyfunction!(format_out_of_country_keeping_alpha_chars, m)?)?;
    m.add_function(wrap_pyfunction!(format_in_original_format, m)?)?;
    m.add_function(wrap_pyfunction!(is_number_match, m)?)?;
    m.add_function(wrap_pyfunction!(is_nanpa_country, m)?)?;
    m.add_function(wrap_pyfunction!(is_mobile_number_portable_region, m)?)?;
    m.add_function(wrap_pyfunction!(is_alpha_number, m)?)?;
    m.add_function(wrap_pyfunction!(can_be_internationally_dialled, m)?)?;
    m.add_function(wrap_pyfunction!(ndd_prefix_for_region, m)?)?;
    m.add_function(wrap_pyfunction!(normalize_digits_only, m)?)?;
    m.add_function(wrap_pyfunction!(normalize_number, m)?)?;
    m.add_function(wrap_pyfunction!(normalize_diallable_chars_only, m)?)?;
    m.add_function(wrap_pyfunction!(convert_alpha_chars_in_number, m)?)?;
    m.add_function(wrap_pyfunction!(find_numbers, m)?)?;

    // `number_type` alias of get_number_type; `normalize` of normalize_number.
    let get_type = m.getattr("get_number_type")?;
    m.add("number_type", get_type)?;
    let norm = m.getattr("normalize_number")?;
    m.add("normalize", norm)?;

    let sub_geo = PyModule::new(m.py(), "geocoder")?;
    geocoder(&sub_geo)?;
    let sub_carrier = PyModule::new(m.py(), "carrier")?;
    carrier(&sub_carrier)?;
    let sub_tz = PyModule::new(m.py(), "timezone")?;
    timezone(&sub_tz)?;
    m.add("geocoder", &sub_geo)?;
    m.add("carrier", &sub_carrier)?;
    m.add("timezone", &sub_tz)?;

    m.add("SUPPORTED_REGIONS", PySet::new(m.py(), pn_metadata::supported_regions())?)?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("__all__", PY_ALL.to_vec())?;
    Ok(())
}
