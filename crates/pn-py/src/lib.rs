//! `pn-py` — PyO3 bindings exposing the `phonenumbers`-compatible API as the
//! Python module `phonenumbers_rs._native`.
//!
//! Milestone 1: module scaffold only (`__version__`).  The full API surface
//! (PhoneNumber, parse/format/validate, matcher, batch APIs with GIL release)
//! lands in milestone 4.

use pyo3::prelude::*;

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("__all__", vec!["__version__"])?;
    Ok(())
}
