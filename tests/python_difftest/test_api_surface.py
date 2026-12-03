"""API-shape parity with upstream `phonenumbers`: parameter names (so keyword
calls work), pickling, and the `patch()` import hook.

The differential fuzz in test_parity.py compares *results*; this file catches
signature drift that positional-only fuzzing cannot see.
"""

from __future__ import annotations

import inspect
import pickle
import subprocess
import sys
import textwrap
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
UPSTREAM = ROOT / "vendor" / "python-phonenumbers" / "python"
sys.path.insert(0, str(UPSTREAM))

import phonenumbers as pypn  # noqa: E402
import phonenumbers_rs as rs  # noqa: E402


def _rs_params(fn) -> list[str]:
    sig = getattr(fn, "__text_signature__", None)
    assert sig, f"{fn!r} has no text signature"
    params = []
    for raw in sig.strip("()").split(","):
        name = raw.strip().split("=")[0].lstrip("*")
        if name and name not in ("$module", "$self", "$cls", "/"):
            params.append(name)
    return params


def _shared_functions() -> list[str]:
    names = []
    for name in sorted(set(dir(pypn)) & set(dir(rs))):
        up = getattr(pypn, name)
        if name.startswith("_") or isinstance(up, type) or not callable(up):
            continue
        if not getattr(getattr(rs, name), "__text_signature__", None):
            continue  # pure-python wrapper or alias, checked by its own test
        names.append(name)
    assert len(names) >= 30  # guard against the filter silently matching nothing
    return names


@pytest.mark.parametrize("name", _shared_functions())
def test_parameter_names_match_upstream(name):
    up = [p for p in inspect.signature(getattr(pypn, name)).parameters]
    assert _rs_params(getattr(rs, name)) == up


def test_as_you_type_formatter_signatures():
    up = pypn.AsYouTypeFormatter
    assert _rs_params(rs.AsYouTypeFormatter.input_digit) == [
        p for p in inspect.signature(up.input_digit).parameters if p != "self"
    ]
    assert hasattr(rs.AsYouTypeFormatter, "get_remembered_position")


@pytest.mark.parametrize(
    "region,digits,remember_at",
    [("US", "6502530000", 3), ("GB", "02083661177", 5), ("DE", "+4930123456", 6)],
)
def test_remembered_position_matches_upstream(region, digits, remember_at):
    fu, fr = pypn.AsYouTypeFormatter(region), rs.AsYouTypeFormatter(region)
    for i, ch in enumerate(digits):
        out_u = fu.input_digit(ch, remember_position=(i == remember_at))
        out_r = fr.input_digit(ch, remember_position=(i == remember_at))
        assert out_r == out_u
        assert fr.get_remembered_position() == fu.get_remembered_position()


@pytest.mark.parametrize(
    "text", ["1800 six-flag", "1800 six-flag ext. 1234", "+1 800 FLOWERS", "800 6", "abc", "1800 123-4567"]
)
def test_is_alpha_number_takes_string(text):
    assert rs.is_alpha_number(text) == pypn.is_alpha_number(text)


def test_keyword_calls():
    n = rs.parse("020 8366 1177", region="GB", keep_raw_input=True)
    assert rs.format_number(n, num_format=rs.PhoneNumberFormat.E164) == "+442083661177"
    assert rs.format_number_for_mobile_dialing(n, region_calling_from="GB", with_formatting=False)
    assert rs.is_number_match(num1=n, num2="+442083661177") == pypn.MatchType.EXACT_MATCH


def test_parse_fills_numobj():
    target = rs.PhoneNumber()
    out = rs.parse("+16502530000", numobj=target)
    assert out is target and target.national_number == 6502530000


def test_convert_alpha_characters_alias():
    s = "1-800-FLOWERS"
    assert rs.convert_alpha_characters_in_number(s) == pypn.convert_alpha_characters_in_number(s)


def test_phone_number_pickles():
    n = rs.parse("+39 06 1234 5678 ext. 9", None, keep_raw_input=True)
    n.preferred_domestic_carrier_code = "15"
    clone = pickle.loads(pickle.dumps(n))
    assert clone == n
    for field in (
        "country_code", "national_number", "extension", "italian_leading_zero",
        "number_of_leading_zeros", "raw_input", "country_code_source",
        "preferred_domestic_carrier_code",
    ):
        assert getattr(clone, field) == getattr(n, field), field


def _run(code: str) -> subprocess.CompletedProcess:
    # PYTHONPATH carries the upstream package for the force=True case only.
    return subprocess.run(
        [sys.executable, "-c", textwrap.dedent(code)],
        capture_output=True, text=True, env={"PYTHONPATH": str(UPSTREAM), "PATH": ""},
    )


def test_patch_import_hook():
    r = _run("""
        import phonenumbers_rs
        phonenumbers_rs.patch()
        import phonenumbers
        from phonenumbers.phonenumberutil import parse
        import phonenumbers.geocoder
        assert phonenumbers is phonenumbers_rs
        assert phonenumbers_rs.__name__ == "phonenumbers_rs"
        assert parse is phonenumbers_rs.parse
        phonenumbers_rs.patch()  # idempotent
        try:
            import phonenumbers.shortnumberinfo
        except ModuleNotFoundError:
            pass
        else:
            raise AssertionError("shortnumberinfo should not resolve")
    """)
    assert r.returncode == 0, r.stderr


def test_patch_refuses_then_forces_over_upstream():
    r = _run("""
        import phonenumbers, phonenumbers_rs
        try:
            phonenumbers_rs.patch()
        except RuntimeError:
            pass
        else:
            raise AssertionError("expected RuntimeError")
        phonenumbers_rs.patch(force=True)
        phonenumbers_rs.patch(force=True)  # idempotent
        assert phonenumbers.parse is phonenumbers_rs.parse
        import phonenumbers.geocoder
        assert phonenumbers.geocoder.__name__ == "phonenumbers_rs.geocoder"
    """)
    assert r.returncode == 0, r.stderr


@pytest.mark.parametrize("number,pdcc", [("+5511987654321", None), ("+5511987654321", "15"), ("+16502530000", None)])
def test_preferred_carrier_code_formatting(number, pdcc):
    u, r = pypn.parse(number), rs.parse(number)
    u.preferred_domestic_carrier_code = r.preferred_domestic_carrier_code = pdcc
    assert rs.format_national_number_with_preferred_carrier_code(r, "41") == (
        pypn.format_national_number_with_preferred_carrier_code(u, "41")
    )
