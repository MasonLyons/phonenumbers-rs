//! `pn-py` — PyO3 bindings exposing the `phonenumbers`-compatible API as the
//! Python module `phonenumbers_rs._native`.
//!
//! Every type and function mirrors `phonenumbers` (daviddrysdale/python-
//! phonenumbers) semantics exactly; the heavy lifting happens in `pn-core`.

use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::sync::GILOnceCell;
use pyo3::types::{PyDict, PyList, PySet, PyString, PyTuple};

use phonenumbers_rs::as_you_type::AsYouTypeFormatter as CoreAsYouTypeFormatter;
use phonenumbers_rs::format::PhoneNumberFormat as Pnf;
use phonenumbers_rs::number::PhoneNumber as CorePhoneNumber;
use phonenumbers_rs::region_meta::PhoneNumberType;
use phonenumbers_rs::CountryCodeSource as Ccs;

// ---------------------------------------------------------------------------
// Exceptions
// ---------------------------------------------------------------------------

/// `phonenumbers_rs._errors`, where `NumberParseException` is defined in
/// Python so that its constructor, constants, `str()` and pickling match
/// upstream exactly.
static ERRORS: GILOnceCell<Py<PyModule>> = GILOnceCell::new();

fn errors_module(py: Python<'_>) -> PyResult<&Bound<'_, PyModule>> {
    ERRORS
        .get_or_try_init(py, || Ok(py.import("phonenumbers_rs._errors")?.unbind()))
        .map(|m| m.bind(py))
}

fn parse_error_to_py(py: Python, err: phonenumbers_rs::NumberParseException) -> PyErr {
    let code = err.error_type as u16;
    // `_raised` rather than the class itself: `patch(force=True)` swaps in a
    // subclass that also derives from upstream's class. Looked up per error,
    // which only costs on the error path.
    match errors_module(py)
        .and_then(|m| m.getattr("_raised"))
        .and_then(|cls| cls.call1((code, err.msg)))
    {
        Ok(exc) => PyErr::from_value(exc),
        Err(e) => e,
    }
}

// ---------------------------------------------------------------------------
// PhoneNumber
// ---------------------------------------------------------------------------

/// python `phonenumbers.PhoneNumber` (protobuf message) duck-compatible class.
#[pyclass(module = "phonenumbers_rs._native", name = "PhoneNumber", subclass)]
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
        Self::new(CorePhoneNumber {
            country_code,
            national_number,
            extension,
            italian_leading_zero,
            number_of_leading_zeros,
            raw_input,
            country_code_source: ccs_from_int(country_code_source),
            preferred_domestic_carrier_code,
        })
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
            self.inner.preferred_domestic_carrier_code = o.preferred_domestic_carrier_code.clone();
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

    /// Pickle support: rebuild through the constructor with every field.
    #[allow(clippy::type_complexity)]
    fn __reduce__<'py>(
        slf: &Bound<'py, Self>,
    ) -> PyResult<(
        Bound<'py, PyAny>,
        (
            Option<u32>,
            Option<u64>,
            Option<String>,
            Option<bool>,
            Option<u32>,
            Option<String>,
            u8,
            Option<String>,
        ),
    )> {
        let n = &slf.borrow().inner;
        Ok((
            slf.get_type().into_any(),
            (
                n.country_code,
                n.national_number,
                n.extension.clone(),
                n.italian_leading_zero,
                n.number_of_leading_zeros,
                n.raw_input.clone(),
                n.country_code_source as u8,
                n.preferred_domestic_carrier_code.clone(),
            ),
        ))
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

    fn __repr__(slf: &Bound<'_, Self>) -> PyResult<String> {
        // Like python, named after the actual class (e.g. FrozenPhoneNumber).
        let name = slf.get_type().name()?;
        let this = slf.borrow();
        let core = &this.inner;
        let pyopt = |o: &Option<String>| match o {
            None => "None".to_string(),
            Some(v) => format!("'{v}'"),
        };
        Ok(format!(
            "{name}(country_code={}, national_number={}, extension={}, italian_leading_zero={}, number_of_leading_zeros={}, country_code_source={}, preferred_domestic_carrier_code={})",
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
        ))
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

/// python `phonenumbers.FrozenPhoneNumber`: an immutable, hashable
/// `PhoneNumber` (usable as a dict key or set member). A subclass, so every
/// function that takes a `PhoneNumber` takes one of these too.
#[pyclass(
    module = "phonenumbers_rs._native",
    name = "FrozenPhoneNumber",
    extends = PyPhoneNumber
)]
pub struct PyFrozenPhoneNumber;

const IMMUTABLE: &str = "Can't modify immutable instance";

fn frozen_error() -> PyErr {
    pyo3::exceptions::PyTypeError::new_err(IMMUTABLE)
}

fn is_frozen(obj: &Bound<'_, PyPhoneNumber>) -> bool {
    obj.is_instance_of::<PyFrozenPhoneNumber>()
}

impl PyFrozenPhoneNumber {
    fn create(py: Python<'_>, inner: CorePhoneNumber) -> PyResult<Py<Self>> {
        Py::new(
            py,
            PyClassInitializer::from(PyPhoneNumber::new(inner)).add_subclass(Self),
        )
    }
}

#[pymethods]
impl PyFrozenPhoneNumber {
    /// Takes the same arguments as `PhoneNumber`, or a single `PhoneNumber`
    /// to copy.
    #[new]
    #[pyo3(signature = (*args, **kwargs))]
    fn py_new(
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<(Self, PyPhoneNumber)> {
        if args.len() == 1 && kwargs.is_none_or(|k| k.is_empty()) {
            if let Ok(other) = args.get_item(0)?.downcast::<PyPhoneNumber>() {
                return Ok((Self, PyPhoneNumber::new(other.borrow().inner.clone())));
            }
        }
        let base = args
            .py()
            .get_type::<PyPhoneNumber>()
            .call(args, kwargs)?
            .downcast_into::<PyPhoneNumber>()?;
        let inner = base.borrow().inner.clone();
        Ok((Self, PyPhoneNumber::new(inner)))
    }

    /// python's hash of the same tuple upstream hashes, so the values agree.
    fn __hash__(slf: &Bound<'_, Self>) -> PyResult<isize> {
        let n = slf.as_super().borrow().inner.clone();
        (
            n.country_code,
            n.national_number,
            n.extension,
            n.italian_leading_zero.unwrap_or(false),
            n.number_of_leading_zeros,
            n.raw_input,
            n.country_code_source as u8,
            n.preferred_domestic_carrier_code,
        )
            .into_pyobject(slf.py())?
            .hash()
    }

    // CPython only inherits comparison along with hashing, so defining
    // __hash__ means restating these.
    fn __eq__(slf: &Bound<'_, Self>, other: &Bound<'_, PyAny>) -> bool {
        slf.as_super().borrow().__eq__(other)
    }

    fn __ne__(slf: &Bound<'_, Self>, other: &Bound<'_, PyAny>) -> bool {
        !Self::__eq__(slf, other)
    }

    fn __setattr__(&self, _name: &str, _value: &Bound<'_, PyAny>) -> PyResult<()> {
        Err(frozen_error())
    }

    fn __delattr__(&self, _name: &str) -> PyResult<()> {
        Err(frozen_error())
    }

    fn clear(&self) -> PyResult<()> {
        Err(frozen_error())
    }

    /// Raises unless there is nothing to merge, like upstream.
    fn merge_from(&self, other: PyRef<'_, PyPhoneNumber>) -> PyResult<()> {
        if other.inner == CorePhoneNumber::default() {
            Ok(())
        } else {
            Err(frozen_error())
        }
    }

    fn copy(slf: &Bound<'_, Self>) -> PyResult<Py<Self>> {
        Self::create(slf.py(), slf.as_super().borrow().inner.clone())
    }

    fn __copy__(slf: &Bound<'_, Self>) -> PyResult<Py<Self>> {
        Self::copy(slf)
    }

    fn __deepcopy__(slf: &Bound<'_, Self>, _memo: &Bound<'_, PyAny>) -> PyResult<Py<Self>> {
        Self::copy(slf)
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

const_class!(
    PyPhoneNumberFormat,
    "PhoneNumberFormat",
    E164 = 0,
    INTERNATIONAL = 1,
    NATIONAL = 2,
    RFC3966 = 3
);
const_class!(
    PyCountryCodeSource,
    "CountryCodeSource",
    UNSPECIFIED = 0,
    FROM_NUMBER_WITH_PLUS_SIGN = 1,
    FROM_NUMBER_WITH_IDD = 5,
    FROM_NUMBER_WITHOUT_PLUS_SIGN = 10,
    FROM_DEFAULT_COUNTRY = 20
);
const_class!(
    PyPhoneNumberType,
    "PhoneNumberType",
    FIXED_LINE = 0,
    MOBILE = 1,
    FIXED_LINE_OR_MOBILE = 2,
    TOLL_FREE = 3,
    PREMIUM_RATE = 4,
    SHARED_COST = 5,
    VOIP = 6,
    PERSONAL_NUMBER = 7,
    PAGER = 8,
    UAN = 9,
    VOICEMAIL = 10,
    UNKNOWN = 99
);
const_class!(
    PyValidationResult,
    "ValidationResult",
    IS_POSSIBLE = 0,
    INVALID_COUNTRY_CODE = 1,
    TOO_SHORT = 2,
    TOO_LONG = 3,
    IS_POSSIBLE_LOCAL_ONLY = 4,
    INVALID_LENGTH = 5
);
const_class!(
    PyMatchType,
    "MatchType",
    NOT_A_NUMBER = 0,
    NO_MATCH = 1,
    SHORT_NSN_MATCH = 2,
    NSN_MATCH = 3,
    EXACT_MATCH = 4
);
const_class!(
    PyLeniency,
    "Leniency",
    POSSIBLE = 0,
    VALID = 1,
    STRICT_GROUPING = 2,
    EXACT_GROUPING = 3
);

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
#[pyo3(signature = (number, region=None, keep_raw_input=false, numobj=None, _check_region=true))]
fn parse(
    py: Python,
    number: Option<&str>,
    region: Option<&str>,
    keep_raw_input: bool,
    numobj: Option<Py<PyPhoneNumber>>,
    _check_region: bool,
) -> PyResult<Py<PyPhoneNumber>> {
    let Some(number) = number else {
        return Err(parse_error_to_py(
            py,
            phonenumbers_rs::NumberParseException::new(
                phonenumbers_rs::ErrorType::NotANumber,
                "The phone number supplied was None.",
            ),
        ));
    };
    let parsed = if _check_region {
        phonenumbers_rs::parse::parse(number, region, keep_raw_input)
    } else {
        phonenumbers_rs::parse::parse_without_region_check(number, region, keep_raw_input)
    }
    .map_err(|e| parse_error_to_py(py, e))?;
    // Like python, fill in (and return) the caller's object when one is given.
    match numobj {
        Some(obj) => {
            if is_frozen(obj.bind(py)) {
                return Err(frozen_error());
            }
            obj.borrow_mut(py).inner = parsed;
            Ok(obj)
        }
        None => Py::new(py, PyPhoneNumber::new(parsed)),
    }
}

#[pyfunction]
#[pyo3(signature = (number, region=None))]
fn parse_and_keep_raw_input(
    py: Python,
    number: &str,
    region: Option<&str>,
) -> PyResult<PyPhoneNumber> {
    phonenumbers_rs::parse::parse(number, region, true)
        .map(PyPhoneNumber::new)
        .map_err(|e| parse_error_to_py(py, e))
}

#[pyfunction]
fn is_valid_number(numobj: PyRef<'_, PyPhoneNumber>) -> bool {
    phonenumbers_rs::validation::is_valid_number(&numobj.inner)
}

#[pyfunction]
fn is_valid_number_for_region(numobj: PyRef<'_, PyPhoneNumber>, region_code: Option<&str>) -> bool {
    phonenumbers_rs::validation::is_valid_number_for_region(&numobj.inner, region_code)
}

#[pyfunction]
fn is_possible_number(numobj: PyRef<'_, PyPhoneNumber>) -> bool {
    phonenumbers_rs::validation::is_possible_number(&numobj.inner)
}

#[pyfunction]
fn is_possible_number_with_reason(numobj: PyRef<'_, PyPhoneNumber>) -> u8 {
    phonenumbers_rs::validation::is_possible_number_with_reason(&numobj.inner) as u8
}

#[pyfunction]
fn is_possible_number_for_type(numobj: PyRef<'_, PyPhoneNumber>, numtype: i32) -> bool {
    phonenumbers_rs::validation::is_possible_number_for_type(&numobj.inner, type_from_int(numtype))
}

#[pyfunction]
fn is_possible_number_for_type_with_reason(numobj: PyRef<'_, PyPhoneNumber>, numtype: i32) -> u8 {
    phonenumbers_rs::validation::is_possible_number_for_type_with_reason(
        &numobj.inner,
        type_from_int(numtype),
    ) as u8
}

#[pyfunction]
fn example_number(region_code: &str) -> Option<PyPhoneNumber> {
    phonenumbers_rs::validation::example_number(region_code).map(PyPhoneNumber::new)
}

#[pyfunction]
fn example_number_for_type(
    region_code: Option<&str>,
    num_type: Option<i32>,
) -> Option<PyPhoneNumber> {
    let t = num_type.map_or(PhoneNumberType::FixedLine, type_from_int);
    phonenumbers_rs::validation::example_number_for_type(region_code, t).map(PyPhoneNumber::new)
}

#[pyfunction]
fn example_mobile_number_for_type(region_code: &str) -> Option<PyPhoneNumber> {
    phonenumbers_rs::validation::example_mobile_number_for_type(region_code).map(PyPhoneNumber::new)
}

#[pyfunction]
fn example_number_for_non_geo_entity(country_calling_code: u32) -> Option<PyPhoneNumber> {
    phonenumbers_rs::validation::example_number_for_non_geo_entity(country_calling_code)
        .map(PyPhoneNumber::new)
}

#[pyfunction]
fn national_significant_number(numobj: PyRef<'_, PyPhoneNumber>) -> String {
    phonenumbers_rs::validation::national_significant_number(&numobj.inner)
}

#[pyfunction]
fn get_number_type(numobj: PyRef<'_, PyPhoneNumber>) -> i32 {
    phonenumbers_rs::validation::number_type(&numobj.inner) as i32
}

#[pyfunction]
fn region_code_for_number(numobj: PyRef<'_, PyPhoneNumber>) -> Option<&'static str> {
    phonenumbers_rs::validation::region_code_for_number(&numobj.inner)
}

#[pyfunction]
fn region_code_for_country_code(country_code: u32) -> &'static str {
    phonenumbers_rs::region_meta::region_code_for_country_code(country_code)
}

#[pyfunction]
fn country_code_for_region(region_code: &str) -> u32 {
    phonenumbers_rs::validation::country_code_for_region(&region_code.to_uppercase())
}

#[pyfunction]
fn country_code_for_valid_region(region_code: &str) -> u32 {
    phonenumbers_rs::validation::country_code_for_valid_region(&region_code.to_uppercase())
}

#[pyfunction]
fn supported_regions(py: Python) -> PyResult<PyObject> {
    let items = phonenumbers_rs_metadata::supported_regions();
    PyList::new(py, items.iter()).map(|l| l.into())
}

#[pyfunction]
fn supported_calling_codes(py: Python) -> PyResult<PyObject> {
    let mut codes: Vec<u32> = phonenumbers_rs_metadata::supported_regions()
        .iter()
        .map(|r| phonenumbers_rs_metadata::country_code_for_region(r))
        .collect();
    codes.sort_unstable();
    codes.dedup();
    Ok(PyList::new(py, codes)?.into())
}

#[pyfunction]
fn truncate_too_long_number(numobj: &Bound<'_, PyPhoneNumber>) -> PyResult<bool> {
    let mut truncated = numobj.borrow().inner.clone();
    let ok = phonenumbers_rs::validation::truncate_too_long_number(&mut truncated);
    if truncated != numobj.borrow().inner {
        // python assigns national_number, which a frozen number refuses.
        if is_frozen(numobj) {
            return Err(frozen_error());
        }
        numobj.borrow_mut().inner = truncated;
    }
    Ok(ok)
}

#[pyfunction]
fn format_number(numobj: PyRef<'_, PyPhoneNumber>, num_format: u8) -> PyResult<String> {
    Ok(phonenumbers_rs::format::format_number(
        &numobj.inner,
        fmt_from_int(num_format)?,
    ))
}

#[pyfunction]
fn format_number_for_mobile_dialing(
    numobj: PyRef<'_, PyPhoneNumber>,
    region_calling_from: &str,
    with_formatting: bool,
) -> PyResult<String> {
    Ok(phonenumbers_rs::format::format_number_for_mobile_dialing(
        &numobj.inner,
        region_calling_from,
        with_formatting,
    ))
}

#[pyfunction]
fn format_national_number_with_carrier_code(
    numobj: PyRef<'_, PyPhoneNumber>,
    carrier_code: &str,
) -> String {
    phonenumbers_rs::format::format_national_number_with_carrier_code(&numobj.inner, carrier_code)
}

#[pyfunction]
fn format_national_number_with_preferred_carrier_code(
    numobj: PyRef<'_, PyPhoneNumber>,
    fallback_carrier_code: &str,
) -> String {
    phonenumbers_rs::format::format_national_number_with_preferred_carrier_code(
        &numobj.inner,
        fallback_carrier_code,
    )
}

#[pyfunction]
fn format_out_of_country_calling_number(
    numobj: PyRef<'_, PyPhoneNumber>,
    region_calling_from: &str,
) -> String {
    phonenumbers_rs::format::format_out_of_country_calling_number(
        &numobj.inner,
        region_calling_from,
    )
}

#[pyfunction]
fn format_out_of_country_keeping_alpha_chars(
    numobj: PyRef<'_, PyPhoneNumber>,
    region_calling_from: &str,
) -> String {
    phonenumbers_rs::format::format_out_of_country_keeping_alpha_chars(
        &numobj.inner,
        region_calling_from,
    )
}

#[pyfunction]
fn format_in_original_format(
    numobj: PyRef<'_, PyPhoneNumber>,
    region_calling_from: &str,
) -> String {
    phonenumbers_rs::format::format_in_original_format(&numobj.inner, region_calling_from)
}

/// union of PhoneNumber | str for is_number_match.
#[derive(FromPyObject)]
pub enum NumberOrString<'a> {
    Num(PyRef<'a, PyPhoneNumber>),
    Str(String),
}

#[pyfunction]
fn is_number_match(num1: NumberOrString<'_>, num2: NumberOrString<'_>) -> u8 {
    use phonenumbers_rs::validation::{
        is_number_match_obj_str, is_number_match_objs, is_number_match_strs,
    };
    let m = match (num1, num2) {
        (NumberOrString::Num(x), NumberOrString::Num(y)) => {
            is_number_match_objs(&x.inner, &y.inner)
        }
        (NumberOrString::Num(x), NumberOrString::Str(y)) => is_number_match_obj_str(&x.inner, &y),
        (NumberOrString::Str(x), NumberOrString::Num(y)) => is_number_match_obj_str(&y.inner, &x),
        (NumberOrString::Str(x), NumberOrString::Str(y)) => is_number_match_strs(&x, &y),
    };
    m as u8
}

#[pyfunction]
fn is_nanpa_country(region_code: &str) -> bool {
    phonenumbers_rs::validation::is_nanpa_country(&region_code.to_uppercase())
}

#[pyfunction]
fn is_mobile_number_portable_region(region_code: Option<&str>) -> bool {
    phonenumbers_rs::validation::is_mobile_number_portable_region(region_code)
}

#[pyfunction]
fn is_alpha_number(number: &str) -> bool {
    phonenumbers_rs::validation::is_alpha_number(number)
}

#[pyfunction]
fn can_be_internationally_dialled(numobj: PyRef<'_, PyPhoneNumber>) -> bool {
    phonenumbers_rs::validation::can_be_internationally_dialled(&numobj.inner)
}

#[pyfunction]
fn ndd_prefix_for_region(region_code: &str, strip_non_digits: bool) -> Option<String> {
    phonenumbers_rs::validation::ndd_prefix_for_region(
        &region_code.to_uppercase(),
        strip_non_digits,
    )
}

#[pyfunction]
#[pyo3(signature = (number, keep_non_digits=false))]
fn normalize_digits_only(number: &str, keep_non_digits: bool) -> String {
    phonenumbers_rs::normalize::normalize_digits_only(number, keep_non_digits)
}

#[pyfunction]
fn normalize_number(number: &str) -> String {
    phonenumbers_rs::normalize::normalize(number)
}

#[pyfunction]
fn normalize_diallable_chars_only(number: &str) -> String {
    phonenumbers_rs::normalize::normalize_diallable_chars_only(number)
}

#[pyfunction]
fn convert_alpha_chars_in_number(number: &str) -> String {
    phonenumbers_rs::normalize::convert_alpha_characters_in_number(number)
}

// ---------------------------------------------------------------------------
// AsYouTypeFormatter
// ---------------------------------------------------------------------------

#[pyclass(
    module = "phonenumbers_rs._native",
    name = "AsYouTypeFormatter",
    unsendable
)]
struct PyAsYouTypeFormatter {
    formatter: CoreAsYouTypeFormatter,
}

#[pymethods]
impl PyAsYouTypeFormatter {
    #[new]
    #[pyo3(signature = (region_code=None))]
    fn new(region_code: Option<&str>) -> Self {
        Self {
            formatter: CoreAsYouTypeFormatter::new(region_code.unwrap_or("ZZ")),
        }
    }

    fn clear(&mut self) -> String {
        self.formatter.clear()
    }

    #[pyo3(signature = (next_char, remember_position=false))]
    fn input_digit(&mut self, next_char: &str, remember_position: bool) -> String {
        match next_char.chars().next() {
            Some(c) => self.formatter.input_digit(c, remember_position),
            None => self.formatter.get_current_output().to_string(),
        }
    }

    /// Position in the current output of the digit entered with
    /// `remember_position=True`.
    fn get_remembered_position(&self) -> usize {
        self.formatter.get_remembered_position()
    }

    #[pyo3(signature = (next_char, remember_position=false))]
    fn input_digit_and_result(
        &mut self,
        next_char: &str,
        remember_position: bool,
    ) -> (String, String) {
        let formatted = self.input_digit(next_char, remember_position);
        (next_char.to_string(), formatted)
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
    inner: phonenumbers_rs::matcher::PhoneNumberMatch,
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

fn leniency_from_int(v: u8) -> PyResult<phonenumbers_rs::matcher::Leniency> {
    use phonenumbers_rs::matcher::Leniency;
    match v {
        0 => Ok(Leniency::Possible),
        1 => Ok(Leniency::Valid),
        2 => Ok(Leniency::StrictGrouping),
        3 => Ok(Leniency::ExactGrouping),
        _ => Err(PyValueError::new_err(format!("invalid leniency {v}"))),
    }
}

#[pyclass(
    module = "phonenumbers_rs._native",
    name = "PhoneNumberMatcher",
    unsendable
)]
struct PyPhoneNumberMatcher {
    inner: phonenumbers_rs::matcher::PhoneNumberMatcher,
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
        let inner = phonenumbers_rs::matcher::PhoneNumberMatcher::new(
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
        self.inner
            .next_match()
            .map(|m| PyPhoneNumberMatch { inner: m })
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
    Ok(phonenumbers_rs::matcher::find_numbers(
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

/// python raises a plain `Exception` when a number's E.164 form has no `+`
/// (see `geodata::NotE164`).
fn geo_result<T>(r: Result<T, phonenumbers_rs::geodata::NotE164>) -> PyResult<T> {
    r.map_err(|e| pyo3::exceptions::PyException::new_err(e.to_string()))
}

#[pymodule]
fn geocoder(m: &Bound<'_, PyModule>) -> PyResult<()> {
    #[pyfunction]
    #[pyo3(signature = (numobj, lang, script=None, region=None))]
    fn description_for_number(
        numobj: PyRef<'_, PyPhoneNumber>,
        lang: &str,
        script: Option<&str>,
        region: Option<&str>,
    ) -> PyResult<String> {
        geo_result(phonenumbers_rs::geodata::try_description_for_number(
            &numobj.inner,
            lang,
            script,
            region,
        ))
    }

    #[pyfunction]
    #[pyo3(signature = (numobj, lang, script=None, region=None))]
    fn description_for_valid_number(
        numobj: PyRef<'_, PyPhoneNumber>,
        lang: &str,
        script: Option<&str>,
        region: Option<&str>,
    ) -> PyResult<String> {
        geo_result(phonenumbers_rs::geodata::try_description_for_valid_number(
            &numobj.inner,
            lang,
            script,
            region,
        ))
    }

    #[pyfunction]
    #[pyo3(signature = (numobj, lang, script=None, region=None))]
    fn country_name_for_number(
        numobj: PyRef<'_, PyPhoneNumber>,
        lang: &str,
        script: Option<&str>,
        region: Option<&str>,
    ) -> String {
        phonenumbers_rs::geodata::country_name_for_number(&numobj.inner, lang, script, region)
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
    ) -> PyResult<String> {
        geo_result(phonenumbers_rs::geodata::try_carrier_name_for_number(
            &numobj.inner,
            lang,
            script,
            region,
        ))
    }

    #[pyfunction]
    #[pyo3(signature = (numobj, lang, script=None, region=None))]
    fn safe_display_name(
        numobj: PyRef<'_, PyPhoneNumber>,
        lang: &str,
        script: Option<&str>,
        region: Option<&str>,
    ) -> PyResult<String> {
        geo_result(phonenumbers_rs::geodata::try_carrier_safe_display_name(
            &numobj.inner,
            lang,
            script,
            region,
        ))
    }

    #[pyfunction]
    #[pyo3(signature = (numobj, lang, script=None, region=None))]
    fn name_for_valid_number(
        numobj: PyRef<'_, PyPhoneNumber>,
        lang: &str,
        script: Option<&str>,
        region: Option<&str>,
    ) -> PyResult<String> {
        geo_result(phonenumbers_rs::geodata::try_carrier_name_for_valid_number(
            &numobj.inner,
            lang,
            script,
            region,
        ))
    }

    m.add_function(wrap_pyfunction!(name_for_number, m)?)?;
    m.add_function(wrap_pyfunction!(name_for_valid_number, m)?)?;
    m.add_function(wrap_pyfunction!(safe_display_name, m)?)?;
    Ok(())
}

#[pymodule]
fn timezone(m: &Bound<'_, PyModule>) -> PyResult<()> {
    #[pyfunction]
    fn time_zones_for_number(py: Python, numobj: PyRef<'_, PyPhoneNumber>) -> PyResult<PyObject> {
        let zones = geo_result(phonenumbers_rs::geodata::try_time_zones_for_number(
            &numobj.inner,
        ))?;
        // python returns a tuple.
        Ok(PyTuple::new(py, zones)?.into_any().unbind())
    }

    #[pyfunction]
    fn time_zones_for_geographical_number(
        py: Python,
        numobj: PyRef<'_, PyPhoneNumber>,
    ) -> PyResult<PyObject> {
        let zones = geo_result(
            phonenumbers_rs::geodata::try_time_zones_for_geographical_number(&numobj.inner),
        )?;
        Ok(PyTuple::new(py, zones)?.into_any().unbind())
    }

    m.add_function(wrap_pyfunction!(time_zones_for_number, m)?)?;
    m.add_function(wrap_pyfunction!(time_zones_for_geographical_number, m)?)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Batch APIs (GIL released, spread across cores)
// ---------------------------------------------------------------------------

/// Batches shorter than this run on the calling thread: below it, waking
/// the pool costs more than it saves.
const PARALLEL_MIN_LEN: usize = 512;
/// Smallest run of numbers one pool thread takes at a time.
const PARALLEL_CHUNK: usize = 128;

/// The worker pool for batch calls, built on first use with one thread per
/// core (or `RAYON_NUM_THREADS`).
///
/// A forked child doesn't inherit the parent's threads, so a pool built
/// before `fork()` would hang there: each pool records the process that
/// built it, and a child builds its own. Lock-free, so a fork can't leave
/// anything held. `None` (run on the calling thread) if a pool can't be
/// built.
fn batch_pool() -> Option<&'static rayon::ThreadPool> {
    use std::sync::atomic::{AtomicPtr, Ordering};
    struct Owned {
        pid: u32,
        pool: rayon::ThreadPool,
    }
    static POOL: AtomicPtr<Owned> = AtomicPtr::new(std::ptr::null_mut());
    let pid = std::process::id();
    let current = POOL.load(Ordering::Acquire);
    // SAFETY: published pools are leaked, never freed.
    if let Some(owned) = unsafe { current.as_ref() } {
        if owned.pid == pid {
            return Some(&owned.pool);
        }
    }
    let pool = rayon::ThreadPoolBuilder::new()
        .thread_name(|i| format!("phonenumbers-rs-{i}"))
        .build()
        .ok()?;
    let fresh = Box::into_raw(Box::new(Owned { pid, pool }));
    match POOL.compare_exchange(current, fresh, Ordering::AcqRel, Ordering::Acquire) {
        // The pool it replaces (if any) belonged to the parent process; its
        // threads are gone, so it is leaked rather than shut down.
        // SAFETY: just published; never freed.
        Ok(_) => Some(unsafe { &(*fresh).pool }),
        Err(winner) => {
            // Another thread published first: use that one, drop ours.
            // SAFETY: `fresh` was never published.
            drop(unsafe { Box::from_raw(fresh) });
            // SAFETY: published pools are leaked, never freed.
            unsafe { winner.as_ref() }
                .filter(|o| o.pid == pid)
                .map(|o| &o.pool)
        }
    }
}

/// The text of each string, borrowed rather than copied (copying, and
/// later freeing, every string costs as much as checking it on all cores).
fn borrow_strs<'a>(items: &'a [Bound<'_, PyString>]) -> PyResult<Vec<&'a str>> {
    items.iter().map(|s| s.to_str()).collect()
}

/// `items.iter().map(f).collect()`, split across the pool for long batches.
/// Order is preserved.
fn batch_map<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
    use rayon::prelude::*;
    if items.len() >= PARALLEL_MIN_LEN {
        if let Some(pool) = batch_pool() {
            return pool.install(|| {
                items
                    .par_iter()
                    .with_min_len(PARALLEL_CHUNK)
                    .map(&f)
                    .collect()
            });
        }
    }
    items.iter().map(f).collect()
}

#[pyfunction]
#[pyo3(signature = (numbers, default_region=None))]
fn parse_many(
    py: Python,
    numbers: Vec<Bound<'_, PyString>>,
    default_region: Option<String>,
) -> PyResult<Py<PyList>> {
    let region: Option<&str> = default_region.as_deref();
    let numbers = borrow_strs(&numbers)?;
    let parsed: Vec<Option<CorePhoneNumber>> = py.allow_threads(|| {
        batch_map(&numbers, |n| {
            phonenumbers_rs::parse::parse(n, region, false).ok()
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
    numbers: Vec<Bound<'_, PyString>>,
    default_region: Option<String>,
) -> PyResult<Vec<bool>> {
    let region: Option<&str> = default_region.as_deref();
    let numbers = borrow_strs(&numbers)?;
    Ok(py.allow_threads(|| {
        batch_map(&numbers, |n| {
            phonenumbers_rs::parse::parse(n, region, false)
                .map(|p| phonenumbers_rs::validation::is_valid_number(&p))
                .unwrap_or(false)
        })
    }))
}

#[pyfunction]
#[pyo3(signature = (numbers, number_format=2, default_region=None))]
fn format_many(
    py: Python,
    numbers: Vec<Bound<'_, PyString>>,
    number_format: u8,
    default_region: Option<String>,
) -> PyResult<Vec<Option<String>>> {
    let fmt = fmt_from_int(number_format)?;
    let region: Option<&str> = default_region.as_deref();
    let numbers = borrow_strs(&numbers)?;
    Ok(py.allow_threads(|| {
        batch_map(&numbers, |n| {
            phonenumbers_rs::parse::parse(n, region, false)
                .ok()
                .map(|p| phonenumbers_rs::format::format_number(&p, fmt))
        })
    }))
}

// ---------------------------------------------------------------------------
// Short numbers (python `shortnumberinfo`)
// ---------------------------------------------------------------------------

use phonenumbers_rs::short_number as sn;

const_class!(
    PyShortNumberCost,
    "ShortNumberCost",
    TOLL_FREE = 0,
    STANDARD_RATE = 1,
    PREMIUM_RATE = 2,
    UNKNOWN_COST = 3
);

/// python passes the region straight into `region in region_codes`, so a
/// `None` region is simply never a match.
#[pyfunction]
fn is_possible_short_number_for_region(
    short_numobj: PyRef<'_, PyPhoneNumber>,
    region_dialing_from: Option<&str>,
) -> bool {
    region_dialing_from
        .is_some_and(|r| sn::is_possible_short_number_for_region(&short_numobj.inner, r))
}

#[pyfunction]
fn is_possible_short_number(numobj: PyRef<'_, PyPhoneNumber>) -> bool {
    sn::is_possible_short_number(&numobj.inner)
}

#[pyfunction]
fn is_valid_short_number_for_region(
    short_numobj: PyRef<'_, PyPhoneNumber>,
    region_dialing_from: Option<&str>,
) -> bool {
    region_dialing_from
        .is_some_and(|r| sn::is_valid_short_number_for_region(&short_numobj.inner, r))
}

#[pyfunction]
fn is_valid_short_number(numobj: PyRef<'_, PyPhoneNumber>) -> bool {
    sn::is_valid_short_number(&numobj.inner)
}

#[pyfunction]
fn expected_cost_for_region(
    short_numobj: PyRef<'_, PyPhoneNumber>,
    region_dialing_from: Option<&str>,
) -> u8 {
    match region_dialing_from {
        Some(r) => sn::expected_cost_for_region(&short_numobj.inner, r) as u8,
        None => sn::ShortNumberCost::UnknownCost as u8,
    }
}

#[pyfunction]
fn expected_cost(numobj: PyRef<'_, PyPhoneNumber>) -> u8 {
    sn::expected_cost(&numobj.inner) as u8
}

#[pyfunction]
fn connects_to_emergency_number(number: &str, region_code: &str) -> bool {
    sn::connects_to_emergency_number(number, region_code)
}

#[pyfunction]
fn is_emergency_number(number: &str, region_code: &str) -> bool {
    sn::is_emergency_number(number, region_code)
}

#[pyfunction]
fn is_carrier_specific(numobj: PyRef<'_, PyPhoneNumber>) -> bool {
    sn::is_carrier_specific(&numobj.inner)
}

#[pyfunction]
fn is_carrier_specific_for_region(
    numobj: PyRef<'_, PyPhoneNumber>,
    region_dialing_from: Option<&str>,
) -> bool {
    region_dialing_from.is_some_and(|r| sn::is_carrier_specific_for_region(&numobj.inner, r))
}

#[pyfunction]
fn is_sms_service_for_region(
    numobj: PyRef<'_, PyPhoneNumber>,
    region_dialing_from: Option<&str>,
) -> bool {
    region_dialing_from.is_some_and(|r| sn::is_sms_service_for_region(&numobj.inner, r))
}

// ---------------------------------------------------------------------------
// Other phonenumberutil functions
// ---------------------------------------------------------------------------

/// Country calling codes arrive as python ints; any int that isn't a valid
/// code (negative, too large) simply matches nothing, as in python.
fn country_code_arg(country_code: Option<i64>) -> Option<u32> {
    country_code.and_then(|cc| u32::try_from(cc).ok())
}

fn region_codes_tuple(py: Python<'_>, country_code: u32) -> PyResult<Bound<'_, PyTuple>> {
    let regions = phonenumbers_rs::region_meta::region_codes_for_country_code(country_code);
    PyTuple::new(py, regions.iter().map(|e| e.region))
}

#[pyfunction]
fn region_codes_for_country_code(
    py: Python<'_>,
    country_code: Option<i64>,
) -> PyResult<Bound<'_, PyTuple>> {
    match country_code_arg(country_code) {
        Some(cc) => region_codes_tuple(py, cc),
        None => Ok(PyTuple::empty(py)),
    }
}

#[pyfunction]
fn country_mobile_token(country_code: Option<i64>) -> &'static str {
    country_code_arg(country_code).map_or("", phonenumbers_rs::validation::country_mobile_token)
}

#[pyfunction]
fn is_number_geographical(numobj: PyRef<'_, PyPhoneNumber>) -> bool {
    phonenumbers_rs::validation::is_number_geographical(&numobj.inner)
}

#[pyfunction]
fn is_number_type_geographical(num_type: i32, country_code: Option<i64>) -> bool {
    phonenumbers_rs::validation::is_number_type_geographical(
        type_from_int(num_type),
        country_code_arg(country_code),
    )
}

#[pyfunction]
fn length_of_geographical_area_code(numobj: PyRef<'_, PyPhoneNumber>) -> usize {
    phonenumbers_rs::validation::length_of_geographical_area_code(&numobj.inner)
}

#[pyfunction]
fn length_of_national_destination_code(numobj: PyRef<'_, PyPhoneNumber>) -> usize {
    phonenumbers_rs::validation::length_of_national_destination_code(&numobj.inner)
}

#[pyfunction]
fn is_possible_number_string(number: &str, region_dialing_from: Option<&str>) -> bool {
    phonenumbers_rs::validation::is_possible_number_string(number, region_dialing_from)
}

#[pyfunction]
fn invalid_example_number(region_code: Option<&str>) -> Option<PyPhoneNumber> {
    phonenumbers_rs::validation::invalid_example_number(region_code?).map(PyPhoneNumber::new)
}

fn type_set(py: Python<'_>, types: Vec<PhoneNumberType>) -> PyResult<Bound<'_, PySet>> {
    PySet::new(py, types.into_iter().map(|t| t as i32))
}

#[pyfunction]
fn supported_types_for_region<'py>(
    py: Python<'py>,
    region_code: Option<&str>,
) -> PyResult<Bound<'py, PySet>> {
    let types = region_code
        .map(phonenumbers_rs::validation::supported_types_for_region)
        .unwrap_or_default();
    type_set(py, types)
}

#[pyfunction]
fn supported_types_for_non_geo_entity(
    py: Python<'_>,
    country_code: Option<i64>,
) -> PyResult<Bound<'_, PySet>> {
    let types = country_code_arg(country_code)
        .map(phonenumbers_rs::validation::supported_types_for_non_geo_entity)
        .unwrap_or_default();
    type_set(py, types)
}

/// A `'static` slice of interned strings; each distinct list is leaked once.
fn intern_list(items: Vec<String>) -> &'static [&'static str] {
    use std::collections::HashMap;
    use std::sync::{LazyLock, Mutex};
    static POOL: LazyLock<Mutex<HashMap<Vec<&'static str>, &'static [&'static str]>>> =
        LazyLock::new(Default::default);
    let key: Vec<&'static str> = items
        .iter()
        .map(|s| phonenumbers_rs::format::intern(s))
        .collect();
    let mut pool = POOL.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&slice) = pool.get(&key) {
        return slice;
    }
    let slice: &'static [&'static str] = Box::leak(key.clone().into_boxed_slice());
    pool.insert(key, slice);
    slice
}

/// Reads a python `NumberFormat` (upstream's class or ours; any object with
/// the same attributes) into the metadata struct.
fn number_format_from_py(
    obj: &Bound<'_, PyAny>,
) -> PyResult<phonenumbers_rs_metadata::structs::NumberFormat> {
    use phonenumbers_rs::format::intern;
    let opt_str = |name: &str| -> PyResult<Option<&'static str>> {
        Ok(obj
            .getattr(name)?
            .extract::<Option<String>>()?
            .map(|s| intern(&s)))
    };
    let leading: Option<Vec<String>> = obj.getattr("leading_digits_pattern")?.extract()?;
    Ok(phonenumbers_rs_metadata::structs::NumberFormat {
        pattern: opt_str("pattern")?.unwrap_or(""),
        format: opt_str("format")?,
        leading_digits_pattern: intern_list(leading.unwrap_or_default()),
        national_prefix_formatting_rule: opt_str("national_prefix_formatting_rule")?,
        national_prefix_optional_when_formatting: obj
            .getattr("national_prefix_optional_when_formatting")?
            .is_truthy()?,
        domestic_carrier_code_formatting_rule: opt_str("domestic_carrier_code_formatting_rule")?,
    })
}

#[pyfunction]
fn format_by_pattern(
    numobj: PyRef<'_, PyPhoneNumber>,
    number_format: u8,
    user_defined_formats: &Bound<'_, PyAny>,
) -> PyResult<String> {
    let formats = user_defined_formats
        .try_iter()?
        .map(|f| number_format_from_py(&f?))
        .collect::<PyResult<Vec<_>>>()?;
    // Python compiles these with `re` and raises `re.error` on a bad one;
    // our engine would just never match it. `re` caches compiled patterns.
    let re = numobj.py().import("re")?;
    for f in &formats {
        for p in f.leading_digits_pattern.iter().chain([&f.pattern]) {
            re.call_method1("compile", (*p,))?;
        }
    }
    phonenumbers_rs::format::try_format_by_pattern(
        &numobj.inner,
        fmt_from_int(number_format)?,
        &formats,
    )
    .map_err(|e| pyo3::exceptions::PyTypeError::new_err(e.to_string()))
}

// ---------------------------------------------------------------------------
// Module
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Raw metadata, for `phonenumbers_rs.phonemetadata`
// ---------------------------------------------------------------------------
//
// The Python side builds upstream-shaped `PhoneMetadata` / `PhoneNumberDesc`
// / `NumberFormat` objects from these plain values, on first use.

use phonenumbers_rs_metadata::{NumberDesc, NumberFormat as MetaNumberFormat, RegionMetadata};

/// `(national_number_pattern, example_number, possible_length,
/// possible_length_local_only)`.
fn desc_value<'py>(py: Python<'py>, d: &NumberDesc) -> PyResult<Bound<'py, PyTuple>> {
    (
        d.national_number_pattern,
        d.example_number,
        PyTuple::new(py, d.possible_length.iter().map(|&n| n as i64))?,
        PyTuple::new(py, d.possible_length_local_only.iter().map(|&n| n as i64))?,
    )
        .into_pyobject(py)
}

/// `(pattern, format, leading_digits_pattern, national_prefix_formatting_rule,
/// national_prefix_optional_when_formatting, domestic_carrier_code_formatting_rule)`.
/// The optional flag is `None` unless set, as in upstream's generated data.
fn format_value<'py>(py: Python<'py>, f: &MetaNumberFormat) -> PyResult<Bound<'py, PyTuple>> {
    (
        f.pattern,
        f.format,
        PyList::new(py, f.leading_digits_pattern.iter().copied())?,
        f.national_prefix_formatting_rule,
        f.national_prefix_optional_when_formatting.then_some(true),
        f.domestic_carrier_code_formatting_rule,
    )
        .into_pyobject(py)
}

fn formats_value<'py>(py: Python<'py>, fs: &[MetaNumberFormat]) -> PyResult<Bound<'py, PyList>> {
    let items = fs
        .iter()
        .map(|f| format_value(py, f))
        .collect::<PyResult<Vec<_>>>()?;
    PyList::new(py, items)
}

/// Keyword arguments for upstream's `PhoneMetadata(...)` constructor, with
/// descriptions and formats as plain tuples.
fn metadata_kwargs<'py>(
    py: Python<'py>,
    m: &RegionMetadata,
    short_data: bool,
) -> PyResult<Bound<'py, PyDict>> {
    let kw = PyDict::new(py);
    kw.set_item("id", m.id)?;
    kw.set_item(
        "country_code",
        if m.country_code == 0 {
            None
        } else {
            Some(m.country_code)
        },
    )?;
    kw.set_item("international_prefix", m.international_prefix)?;
    kw.set_item("general_desc", desc_value(py, m.general_desc)?)?;
    let descs: [(&str, Option<&NumberDesc>); 16] = [
        ("fixed_line", m.fixed_line),
        ("mobile", m.mobile),
        ("toll_free", m.toll_free),
        ("premium_rate", m.premium_rate),
        ("shared_cost", m.shared_cost),
        ("personal_number", m.personal_number),
        ("voip", m.voip),
        ("pager", m.pager),
        ("uan", m.uan),
        ("emergency", m.emergency),
        ("voicemail", m.voicemail),
        ("short_code", m.short_code),
        ("standard_rate", m.standard_rate),
        ("carrier_specific", m.carrier_specific),
        ("sms_services", m.sms_services),
        ("no_international_dialling", m.no_international_dialling),
    ];
    for (name, d) in descs {
        if let Some(d) = d {
            kw.set_item(name, desc_value(py, d)?)?;
        }
    }
    kw.set_item(
        "preferred_international_prefix",
        m.preferred_international_prefix,
    )?;
    kw.set_item("national_prefix", m.national_prefix)?;
    kw.set_item("preferred_extn_prefix", m.preferred_extn_prefix)?;
    kw.set_item("national_prefix_for_parsing", m.national_prefix_for_parsing)?;
    kw.set_item(
        "national_prefix_transform_rule",
        m.national_prefix_transform_rule,
    )?;
    kw.set_item("number_format", formats_value(py, m.number_format)?)?;
    kw.set_item(
        "intl_number_format",
        formats_value(py, m.intl_number_format)?,
    )?;
    kw.set_item("main_country_for_code", m.main_country_for_code)?;
    kw.set_item("leading_digits", m.leading_digits)?;
    kw.set_item(
        "mobile_number_portable_region",
        m.mobile_number_portable_region,
    )?;
    kw.set_item("short_data", short_data)?;
    Ok(kw)
}

/// Raw fields of the metadata for a region (`kind` 0), a region's short
/// numbers (1), or a non-geographical calling code given as a string (2).
#[pyfunction]
fn _metadata_kwargs<'py>(
    py: Python<'py>,
    kind: u8,
    key: &str,
) -> PyResult<Option<Bound<'py, PyDict>>> {
    let m = match kind {
        0 => phonenumbers_rs::region_meta::metadata_for_region(key),
        1 => phonenumbers_rs_metadata::short_region_for(key),
        2 => key
            .parse::<u32>()
            .ok()
            .and_then(phonenumbers_rs::region_meta::metadata_for_nongeo_region),
        _ => return Err(PyValueError::new_err("unknown metadata kind")),
    };
    m.map(|m| metadata_kwargs(py, m, kind == 1)).transpose()
}

/// Alternate formats for a calling code, as `NumberFormat` argument tuples.
#[pyfunction]
fn _alt_formats(py: Python<'_>, country_code: u32) -> PyResult<Bound<'_, PyList>> {
    formats_value(py, phonenumbers_rs_metadata::alt_formats(country_code))
}

/// Calling codes with alternate formats, ascending.
#[pyfunction]
fn _alt_format_country_codes() -> Vec<u32> {
    phonenumbers_rs_metadata::alt_format_country_codes()
}

const PY_ALL: &[&str] = &[
    "PhoneNumber",
    "FrozenPhoneNumber",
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
    "format_national_number_with_preferred_carrier_code",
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
    "REGION_CODE_FOR_NON_GEO_ENTITY",
    "UNKNOWN_REGION",
    "COUNTRY_CODE_TO_REGION_CODE",
    "COUNTRY_CODES_FOR_NON_GEO_REGIONS",
    "country_mobile_token",
    "format_by_pattern",
    "invalid_example_number",
    "is_number_geographical",
    "is_number_type_geographical",
    "is_possible_number_string",
    "length_of_geographical_area_code",
    "length_of_national_destination_code",
    "region_codes_for_country_code",
    "supported_types_for_region",
    "supported_types_for_non_geo_entity",
    "SUPPORTED_SHORT_REGIONS",
    "ShortNumberCost",
    "is_possible_short_number_for_region",
    "is_possible_short_number",
    "is_valid_short_number_for_region",
    "is_valid_short_number",
    "expected_cost_for_region",
    "expected_cost",
    "connects_to_emergency_number",
    "is_emergency_number",
    "is_carrier_specific",
    "is_carrier_specific_for_region",
    "is_sms_service_for_region",
    "__version__",
];

#[pymodule]
#[pyo3(name = "_native")]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyPhoneNumber>()?;
    m.add_class::<PyFrozenPhoneNumber>()?;
    m.add_class::<PyPhoneNumberMatch>()?;
    m.add_class::<PyPhoneNumberMatcher>()?;
    m.add_class::<PyAsYouTypeFormatter>()?;
    m.add_class::<PyPhoneNumberFormat>()?;
    m.add_class::<PyCountryCodeSource>()?;
    m.add_class::<PyPhoneNumberType>()?;
    m.add_class::<PyValidationResult>()?;
    m.add_class::<PyMatchType>()?;
    m.add_class::<PyLeniency>()?;
    m.add(
        "NumberParseException",
        errors_module(m.py())?.getattr("NumberParseException")?,
    )?;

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
    m.add_function(wrap_pyfunction!(
        is_possible_number_for_type_with_reason,
        m
    )?)?;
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
    m.add_function(wrap_pyfunction!(
        format_national_number_with_carrier_code,
        m
    )?)?;
    m.add_function(wrap_pyfunction!(
        format_national_number_with_preferred_carrier_code,
        m
    )?)?;
    m.add_function(wrap_pyfunction!(format_out_of_country_calling_number, m)?)?;
    m.add_function(wrap_pyfunction!(
        format_out_of_country_keeping_alpha_chars,
        m
    )?)?;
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

    m.add_function(wrap_pyfunction!(country_mobile_token, m)?)?;
    m.add_function(wrap_pyfunction!(format_by_pattern, m)?)?;
    m.add_function(wrap_pyfunction!(invalid_example_number, m)?)?;
    m.add_function(wrap_pyfunction!(is_number_geographical, m)?)?;
    m.add_function(wrap_pyfunction!(is_number_type_geographical, m)?)?;
    m.add_function(wrap_pyfunction!(is_possible_number_string, m)?)?;
    m.add_function(wrap_pyfunction!(length_of_geographical_area_code, m)?)?;
    m.add_function(wrap_pyfunction!(length_of_national_destination_code, m)?)?;
    m.add_function(wrap_pyfunction!(region_codes_for_country_code, m)?)?;
    m.add_function(wrap_pyfunction!(supported_types_for_region, m)?)?;
    m.add_function(wrap_pyfunction!(supported_types_for_non_geo_entity, m)?)?;

    m.add_function(wrap_pyfunction!(_metadata_kwargs, m)?)?;
    m.add_function(wrap_pyfunction!(_alt_formats, m)?)?;
    m.add_function(wrap_pyfunction!(_alt_format_country_codes, m)?)?;

    m.add_class::<PyShortNumberCost>()?;
    m.add_function(wrap_pyfunction!(is_possible_short_number_for_region, m)?)?;
    m.add_function(wrap_pyfunction!(is_possible_short_number, m)?)?;
    m.add_function(wrap_pyfunction!(is_valid_short_number_for_region, m)?)?;
    m.add_function(wrap_pyfunction!(is_valid_short_number, m)?)?;
    m.add_function(wrap_pyfunction!(expected_cost_for_region, m)?)?;
    m.add_function(wrap_pyfunction!(expected_cost, m)?)?;
    m.add_function(wrap_pyfunction!(connects_to_emergency_number, m)?)?;
    m.add_function(wrap_pyfunction!(is_emergency_number, m)?)?;
    m.add_function(wrap_pyfunction!(is_carrier_specific, m)?)?;
    m.add_function(wrap_pyfunction!(is_carrier_specific_for_region, m)?)?;
    m.add_function(wrap_pyfunction!(is_sms_service_for_region, m)?)?;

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

    m.add(
        "SUPPORTED_REGIONS",
        PySet::new(m.py(), phonenumbers_rs_metadata::supported_regions())?,
    )?;
    m.add(
        "SUPPORTED_SHORT_REGIONS",
        PyList::new(m.py(), sn::supported_short_regions())?,
    )?;
    m.add(
        "REGION_CODE_FOR_NON_GEO_ENTITY",
        phonenumbers_rs::region_meta::REGION_CODE_FOR_NON_GEO_ENTITY,
    )?;
    m.add(
        "UNKNOWN_REGION",
        phonenumbers_rs::region_meta::UNKNOWN_REGION,
    )?;
    let cc_map = pyo3::types::PyDict::new(m.py());
    let non_geo = PySet::empty(m.py())?;
    for cc in phonenumbers_rs_metadata::country_codes() {
        let regions = region_codes_tuple(m.py(), cc)?;
        if regions.contains(phonenumbers_rs::region_meta::REGION_CODE_FOR_NON_GEO_ENTITY)? {
            non_geo.add(cc)?;
        }
        cc_map.set_item(cc, regions)?;
    }
    m.add("COUNTRY_CODE_TO_REGION_CODE", cc_map)?;
    m.add("COUNTRY_CODES_FOR_NON_GEO_REGIONS", non_geo)?;
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("__all__", PY_ALL.to_vec())?;
    Ok(())
}
