"""Parity with upstream for ``FrozenPhoneNumber``: construction, equality,
hash values, immutability, copying and use with the rest of the API."""

from __future__ import annotations

import copy
import pickle
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "vendor" / "python-phonenumbers" / "python"))

import phonenumbers as pypn  # noqa: E402

import phonenumbers_rs as rs  # noqa: E402

FIELDS = ("country_code", "national_number", "extension", "italian_leading_zero",
          "number_of_leading_zeros", "raw_input", "country_code_source",
          "preferred_domestic_carrier_code")

INPUTS = [
    ("+442083661177", None, False), ("+442083661177 ext 12", None, True),
    ("020 8366 1177", "GB", True), ("+390236618300", None, False),
    ("+1 650 253 0000", None, True), ("6502530000", "US", False),
    ("+80012345678", None, False), ("011 44 20 8366 1177", "US", True),
    ("+1 650 253 0000 12345", None, False), ("0011 54 9 11 8765 4321", "AU", True),
]


def _pair(text, region, keep):
    return pypn.parse(text, region, keep), rs.parse(text, region, keep)


def _fields(n):
    return tuple(getattr(n, f) for f in FIELDS)


def _outcome(fn, *args):
    try:
        return ("ok", fn(*args))
    except Exception as e:
        return ("raise", type(e).__name__, str(e))


@pytest.mark.parametrize("text,region,keep", INPUTS)
def test_frozen_matches_upstream(text, region, keep):
    up, ours = _pair(text, region, keep)
    uf, of = pypn.FrozenPhoneNumber(up), rs.FrozenPhoneNumber(ours)
    assert isinstance(of, rs.PhoneNumber)
    assert _fields(of) == _fields(uf) == _fields(ours)
    # Same tuple hashed, so the same value within a process.
    assert hash(of) == hash(uf)
    assert repr(of) == repr(uf)
    assert str(of) == str(uf)
    assert of == ours and ours == of and not (of != ours)
    assert of == rs.FrozenPhoneNumber(ours) and of != rs.FrozenPhoneNumber()
    assert of != "x" and of != 3
    assert {of: 1}[rs.FrozenPhoneNumber(*_fields(ours)[:2], **{
        f: getattr(ours, f) for f in FIELDS[2:]})] == 1
    assert len({of, rs.FrozenPhoneNumber(ours), rs.FrozenPhoneNumber(ours)}) == 1
    for clone in (copy.copy(of), copy.deepcopy(of), pickle.loads(pickle.dumps(of)), of.copy()):
        assert type(clone) is rs.FrozenPhoneNumber and clone == of and hash(clone) == hash(of)
    # The rest of the API takes it like any PhoneNumber.
    for fmt in range(4):
        assert rs.format_number(of, fmt) == pypn.format_number(uf, fmt)
    assert rs.is_valid_number(of) == pypn.is_valid_number(uf)
    assert rs.number_type(of) == pypn.number_type(uf)
    assert rs.region_code_for_number(of) == pypn.region_code_for_number(uf)
    assert rs.format_out_of_country_calling_number(of, "US") == \
        pypn.format_out_of_country_calling_number(uf, "US")


@pytest.mark.parametrize("text,region,keep", INPUTS)
def test_frozen_refuses_changes_like_upstream(text, region, keep):
    up, ours = _pair(text, region, keep)
    uf, of = pypn.FrozenPhoneNumber(up), rs.FrozenPhoneNumber(ours)
    before = _fields(of)
    cases = [
        (lambda f: setattr(f, "country_code", 7), ()),
        (lambda f: setattr(f, "extension", None), ()),
        (lambda f: delattr(f, "raw_input"), ()),
        (lambda f: f.clear(), ()),
        (lambda f, n: f.merge_from(n), "num"),
        (lambda f, n: f.merge_from(n), "empty"),
        (lambda f, m: m.parse("+16502530000", None, numobj=f), "mod"),
        (lambda f, m: m.parse("garbage", None, numobj=f), "mod"),
        (lambda f, m: m.truncate_too_long_number(f), "mod"),
    ]
    for fn, extra in cases:
        args = {(): ((uf,), (of,)), "num": ((uf, up), (of, ours)),
                "empty": ((uf, pypn.PhoneNumber()), (of, rs.PhoneNumber())),
                "mod": ((uf, pypn), (of, rs))}[extra]
        up_out, our_out = _outcome(fn, *args[0]), _outcome(fn, *args[1])
        if up_out[0] == "ok":
            assert our_out[0] == "ok", (our_out, up_out)
        else:
            # Exception classes differ in name only for parse errors.
            assert our_out[0] == "raise" and our_out[2] == up_out[2], (our_out, up_out)
            if up_out[1] != "NumberParseException":
                assert our_out[1] == up_out[1]
        assert _fields(of) == before


@pytest.mark.parametrize("args,kwargs", [
    ((), {}),
    ((44, 2083661177), {}),
    ((), {"country_code": 1, "national_number": 6502530000, "extension": "9"}),
    ((39, 236618300, None, True, 1), {}),
    ((1, 2), {"country_code_source": 20, "preferred_domestic_carrier_code": "15"}),
])
def test_constructor_matches_upstream(args, kwargs):
    uf, of = pypn.FrozenPhoneNumber(*args, **kwargs), rs.FrozenPhoneNumber(*args, **kwargs)
    assert _fields(of) == _fields(uf)
    assert hash(of) == hash(uf)
    assert repr(of) == repr(uf)


def test_phone_number_stays_mutable_and_unhashable():
    n = rs.PhoneNumber(country_code=1)
    n.national_number = 6502530000
    with pytest.raises(TypeError):
        hash(n)
    with pytest.raises(TypeError):
        hash(pypn.PhoneNumber())
    frozen = rs.FrozenPhoneNumber(n)
    n.national_number = 1  # the frozen copy doesn't follow
    assert frozen.national_number == 6502530000


def test_truncate_on_frozen_that_needs_no_change():
    n = rs.FrozenPhoneNumber(rs.parse("+16502530000", None))
    assert rs.truncate_too_long_number(n) is True
