"""Differential fuzzing: `phonenumbers_rs` (native) vs `phonenumbers` (upstream).

Run with:  pytest tests/python_difftest/test_parity.py
Set PHONES_FUZZ_EXAMPLES to tune the example budget (default 3000).
"""

from __future__ import annotations

import os
import sys
from pathlib import Path

import hypothesis
import pytest
from hypothesis import HealthCheck, given, settings, strategies as st

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "vendor" / "python-phonenumbers" / "python"))

import phonenumbers as pypn  # noqa: E402
import phonenumbers_rs as rs  # noqa: E402

EXAMPLES = int(os.environ.get("PHONES_FUZZ_EXAMPLES", "3000"))
REGION_ST = st.sampled_from([None, "US", "GB", "DE", "FR", "JP", "AU", "CN", "BR", "IN", "IT", "001", "ZZ"])

CHAR_POOL = list("01234567890 +-.()xX~:/;#eEnNx xt,; ext.ext\uFF0B\u2060\u00A0\tabcrz\u2013\uFF10\uFF11\uff21")

TEXT_ST = st.lists(st.one_of(st.sampled_from(CHAR_POOL), st.text(max_size=2)), max_size=40).map("".join)

settings.register_profile(
    "phones",
    max_examples=EXAMPLES,
    deadline=None,
    suppress_health_check=[HealthCheck.too_slow, HealthCheck.filter_too_much],
)
settings.load_profile("phones")


def _cmp_fields(py_num, rs_num):
    assert rs_num.country_code == py_num.country_code, ("country_code", rs_num.country_code, py_num.country_code)
    assert rs_num.national_number == py_num.national_number, "national_number"
    assert rs_num.extension == py_num.extension, "extension"
    assert rs_num.italian_leading_zero == py_num.italian_leading_zero, "ilz"
    assert rs_num.country_code_source == py_num.country_code_source, "ccs"
    assert rs_num.preferred_domestic_carrier_code == py_num.preferred_domestic_carrier_code, "pdcc"
    assert rs_num.raw_input == py_num.raw_input, "raw_input"
    assert rs_num.number_of_leading_zeros == py_num.number_of_leading_zeros, "nlz"


@given(number=TEXT_ST, region=REGION_ST, keep=st.booleans())
def test_parse_parity(number, region, keep):
    try:
        py_num = pypn.parse(number, region, keep_raw_input=keep)
        py_exc = None
    except pypn.NumberParseException as exc:
        py_exc = exc.error_type
        py_num = None
    try:
        rs_num = rs.parse(number, region, keep)
        rs_exc = None
    except rs.NumberParseException as exc:
        rs_exc = exc.error_type
        rs_num = None
    assert (py_exc is None) == (rs_exc is None), (py_exc, rs_exc)
    if py_exc is not None:
        assert py_exc == rs_exc, (py_exc, rs_exc, number, region)
        return
    _cmp_fields(py_num, rs_num)


@given(number=TEXT_ST, region=REGION_ST)
def test_format_and_validate_parity(number, region):
    try:
        py_num = pypn.parse(number, region)
    except pypn.NumberParseException:
        return
    rs_num = rs.parse(number, region)
    for fmt in (0, 1, 2, 3):
        assert rs.format_number(rs_num, fmt) == pypn.format_number(py_num, fmt), (fmt, number, region)
    assert rs.is_valid_number(rs_num) == pypn.is_valid_number(py_num)
    assert rs.is_possible_number(rs_num) == pypn.is_possible_number(py_num)
    assert rs.get_number_type(rs_num) == pypn.number_type(py_num)
    assert rs.region_code_for_number(rs_num) == pypn.region_code_for_number(py_num)
    assert rs.national_significant_number(rs_num) == pypn.national_significant_number(py_num)
    assert rs.can_be_internationally_dialled(rs_num) == pypn.can_be_internationally_dialled(py_num)
    assert rs.is_number_match(rs_num, rs_num) == pypn.is_number_match(py_num, py_num)


@given(text=TEXT_ST, region=REGION_ST, leniency=st.integers(0, 3))
def test_matcher_parity(text, region, leniency):
    py_matches = [
        (m.start, m.end, m.raw_string, pypn.format_number(m.number, pypn.PhoneNumberFormat.E164))
        for m in pypn.PhoneNumberMatcher(text, region, leniency=leniency)
    ]
    rs_matches = [
        (m.start, m.end, m.raw_string, rs.format_number(m.number, 0))
        for m in rs.find_numbers(text, region, leniency)
    ]
    assert rs_matches == py_matches, (text, region, leniency, rs_matches, py_matches)


@given(
    region=st.sampled_from(sorted(pypn.SUPPORTED_REGIONS)),
    num_type=st.one_of(st.integers(0, 10), st.just(99)),
)
def test_example_number_parity(region, num_type):
    # NOTE: python's example_number_for_type(None, t) iterates a frozenset and
    # is therefore process-nondeterministic; only the region-specific form is
    # comparable. Our implementation uses the deterministic sorted order.
    py_num = pypn.example_number_for_type(region, num_type)
    rs_num = rs.example_number_for_type(region, num_type)
    assert (py_num is None) == (rs_num is None)
    if py_num is not None:
        _cmp_fields(py_num, rs_num)


@given(digit_text=st.text(alphabet="0123456789 +-.()", min_size=1, max_size=18), region=REGION_ST)
def test_as_you_type_parity(digit_text, region):
    py_f = pypn.AsYouTypeFormatter(region or "ZZ")
    rs_f = rs.AsYouTypeFormatter(region or "ZZ")
    for ch in digit_text:
        assert rs_f.input_digit(ch) == py_f.input_digit(ch), (digit_text, region)


@pytest.mark.parametrize("number", [None, "", " ", "+"])
@pytest.mark.parametrize("region", ["US", None])
def test_parse_errors_for_missing_input_match_upstream(number, region):
    def outcome(mod):
        try:
            mod.parse(number, region)
        except Exception as e:
            return type(e).__name__, getattr(e, "error_type", None), str(e)
        return "ok"

    assert outcome(rs) == outcome(pypn)
