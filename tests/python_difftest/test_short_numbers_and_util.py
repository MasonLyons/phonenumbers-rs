"""Result parity with upstream for `shortnumberinfo` and the
`phonenumberutil` functions added alongside it (`format_by_pattern`,
`length_of_*`, `supported_types_for_*`, `invalid_example_number`, ...).

Inputs are built from the metadata itself (every example number, plus
near misses) so that every region and description is exercised.
"""

from __future__ import annotations

import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "vendor" / "python-phonenumbers" / "python"))

import phonenumbers as pypn  # noqa: E402
from phonenumbers import shortnumberinfo as upsn  # noqa: E402
from phonenumbers.phonemetadata import NumberFormat as UpNumberFormat  # noqa: E402
from phonenumbers.phonemetadata import PhoneMetadata  # noqa: E402

import phonenumbers_rs as rs  # noqa: E402

TYPES = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 99]


def _shape(v):
    if hasattr(v, "national_number"):
        return (v.country_code, v.national_number, v.extension, v.italian_leading_zero,
                v.number_of_leading_zeros, v.raw_input, v.country_code_source or 0)
    return v


def _outcome(fn, *args):
    try:
        return ("ok", _shape(fn(*args)))
    except Exception as e:
        return ("raise", type(e).__name__)


def _to_rs(n):
    return rs.PhoneNumber(
        country_code=n.country_code, national_number=n.national_number,
        extension=n.extension, italian_leading_zero=n.italian_leading_zero,
        number_of_leading_zeros=n.number_of_leading_zeros, raw_input=n.raw_input,
        country_code_source=n.country_code_source or 0,
        preferred_domestic_carrier_code=n.preferred_domestic_carrier_code,
    )


def test_constants_match_upstream():
    assert list(rs.SUPPORTED_SHORT_REGIONS) == list(pypn.SUPPORTED_SHORT_REGIONS)
    assert rs.COUNTRY_CODE_TO_REGION_CODE == dict(pypn.COUNTRY_CODE_TO_REGION_CODE)
    assert rs.COUNTRY_CODES_FOR_NON_GEO_REGIONS == set(pypn.COUNTRY_CODES_FOR_NON_GEO_REGIONS)
    assert rs.REGION_CODE_FOR_NON_GEO_ENTITY == pypn.REGION_CODE_FOR_NON_GEO_ENTITY
    assert rs.UNKNOWN_REGION == pypn.UNKNOWN_REGION
    for name in ("TOLL_FREE", "STANDARD_RATE", "PREMIUM_RATE", "UNKNOWN_COST"):
        assert getattr(rs.ShortNumberCost, name) == getattr(pypn.ShortNumberCost, name)
    assert rs.NON_DIGITS_PATTERN.pattern == pypn.NON_DIGITS_PATTERN.pattern
    rs.enable_pattern_cache()


def test_every_upstream_name_is_exported():
    missing = [n for n in pypn.__all__ if not hasattr(rs, n)]
    # Still to do: the metadata objects and the frozen (hashable) number.
    assert sorted(missing) == ["FrozenPhoneNumber", "PhoneMetadata", "PhoneNumberDesc"]


_SHORT_DESCS = ["general_desc", "short_code", "emergency", "toll_free", "standard_rate",
                "premium_rate", "carrier_specific", "sms_services"]


def _short_inputs():
    """(text, region) pairs: every short-number example and its near misses."""
    out = set()
    for region in pypn.SUPPORTED_SHORT_REGIONS:
        metadata = PhoneMetadata.short_metadata_for_region(region)
        for name in _SHORT_DESCS:
            desc = getattr(metadata, name)
            if desc is None or desc.example_number is None:
                continue
            ex = desc.example_number
            out |= {(s, region) for s in (ex, ex[:-1], ex + "0", "1" + ex) if s}
    return sorted(out)


_SHORT_INPUTS = _short_inputs()


@pytest.mark.parametrize("region", sorted(pypn.SUPPORTED_SHORT_REGIONS))
def test_short_number_functions_match_upstream(region):
    inputs = [(s, r) for s, r in _SHORT_INPUTS if r == region]
    assert inputs
    for text, r in inputs:
        for emergency_region in (r, r.lower()):
            for fn in ("is_emergency_number", "connects_to_emergency_number"):
                up = _outcome(getattr(upsn, fn), text, emergency_region)
                assert _outcome(getattr(rs, fn), text, emergency_region) == up, (fn, text, r)
        try:
            up_num = pypn.parse(text, r)
        except pypn.NumberParseException:
            continue  # e.g. a one-digit near miss
        rs_num = _to_rs(up_num)
        for fn in ("is_possible_short_number", "is_valid_short_number", "expected_cost",
                   "is_carrier_specific"):
            assert _outcome(getattr(rs, fn), rs_num) == _outcome(getattr(upsn, fn), up_num), (fn, text)
        for fn in ("is_possible_short_number_for_region", "is_valid_short_number_for_region",
                   "expected_cost_for_region", "is_carrier_specific_for_region",
                   "is_sms_service_for_region"):
            for dialing_from in (r, "US", "GB", None, "001", r.lower()):
                up = _outcome(getattr(upsn, fn), up_num, dialing_from)
                assert _outcome(getattr(rs, fn), rs_num, dialing_from) == up, (fn, text, dialing_from)


@pytest.mark.parametrize("text", [
    "911", "112", "999", "+1 911", "+112", "1-1-2", "(911)", "911#", "9116666666",
    "112112", "190", "1900", "abc", "", "1", "１１２",
])
@pytest.mark.parametrize("region", ["US", "GB", "FR", "BR", "CL", "NI", "ni", "DE", "IN", "ZZ"])
def test_emergency_numbers_as_dialled(text, region):
    for fn in ("is_emergency_number", "connects_to_emergency_number"):
        assert _outcome(getattr(rs, fn), text, region) == _outcome(getattr(upsn, fn), text, region)


def _numbers():
    nums = []
    for region in sorted(pypn.SUPPORTED_REGIONS):
        for t in TYPES:
            n = pypn.example_number_for_type(region, t)
            if n is not None:
                nums.append(n)
    for cc in sorted(pypn.COUNTRY_CODES_FOR_NON_GEO_REGIONS):
        n = pypn.example_number_for_non_geo_entity(cc)
        if n is not None:
            nums.append(n)
    for base in list(nums[::7]):
        for field, value in (("extension", "123"), ("italian_leading_zero", True)):
            n = pypn.PhoneNumber()
            n.merge_from(base)
            setattr(n, field, value)
            nums.append(n)
    for raw in ("ab", "١٢", "+44 20", "0"):
        nums.append(pypn.PhoneNumber(country_code=44, national_number=0, raw_input=raw))
    nums.append(pypn.PhoneNumber(country_code=999, national_number=1234))
    return nums


def test_geography_and_destination_codes_match_upstream():
    for n in _numbers():
        rs_num = _to_rs(n)
        for fn in ("is_number_geographical", "length_of_geographical_area_code",
                   "length_of_national_destination_code"):
            assert _outcome(getattr(rs, fn), rs_num) == _outcome(getattr(pypn, fn), n), (fn, n)


@pytest.mark.parametrize("region", sorted(pypn.SUPPORTED_REGIONS) + ["us", None, "001", "ZZ", "", "USA"])
def test_region_functions_match_upstream(region):
    for fn in ("supported_types_for_region", "invalid_example_number"):
        assert _outcome(getattr(rs, fn), region) == _outcome(getattr(pypn, fn), region), fn


def test_country_code_functions_match_upstream():
    for cc in [*range(-1, 1000), None, 2**40]:
        for fn in ("supported_types_for_non_geo_entity", "region_codes_for_country_code",
                   "country_mobile_token"):
            assert _outcome(getattr(rs, fn), cc) == _outcome(getattr(pypn, fn), cc), (fn, cc)
        for t in TYPES:
            up = _outcome(pypn.is_number_type_geographical, t, cc)
            assert _outcome(rs.is_number_type_geographical, t, cc) == up, (t, cc)


@pytest.mark.parametrize("text,region", [
    ("+442070313000", None), ("2070313000", "GB"), ("20703", "GB"), ("650 253 0000", "US"),
    ("253 0000", "US"), ("abc", "US"), ("+800 1234 5678", None), ("12", "ZZ"), ("", "US"),
])
def test_is_possible_number_string(text, region):
    assert rs.is_possible_number_string(text, region) == pypn.is_possible_number_string(text, region)


_FORMAT_SPECS = [
    dict(pattern=r"(\d{3})(\d{3})(\d{4})", format=r"\1-\2-\3"),
    dict(pattern=r"(\d{3})(\d{3})(\d{4})", format=r"(\1) \2-\3", national_prefix_formatting_rule="$NP ($FG)"),
    dict(pattern=r"(\d{2})(\d{4})(\d{4})", format=r"\1 \2 \3", leading_digits_pattern=["2"],
         national_prefix_formatting_rule="$NP$FG"),
    dict(pattern=r"(\d{2})(\d{4})(\d{4})", format=r"\1 \2 \3", leading_digits_pattern=["[13-9]"],
         national_prefix_formatting_rule="($NP$FG)"),
    dict(pattern=r"(\d+)", format=r"\1", national_prefix_formatting_rule=""),
    dict(pattern=r"(\d{3})(\d+)", format=r"\1/\2", national_prefix_formatting_rule="$FG",
         domestic_carrier_code_formatting_rule="$CC $FG"),
    dict(pattern=r"(\d{3})(\d+)", format=r"\1/\2", national_prefix_optional_when_formatting=True),
    dict(pattern=r"(\d{3})(\d{3})(\d{4})", format=None),
    dict(pattern="(", format=r"\1"),
]


@pytest.mark.parametrize("spec", _FORMAT_SPECS)
@pytest.mark.parametrize("text", [
    "+16502530000", "+442070313000", "+390236618300", "+61236618300", "+80012345678",
    "+5491187654321", "+16502530000 ext. 1234", "+79123456789",
])
def test_format_by_pattern_matches_upstream(spec, text):
    up_num = pypn.parse(text, None)
    rs_num = _to_rs(up_num)
    up_formats = [UpNumberFormat(**spec)]
    our_formats = [rs.NumberFormat(**spec)]
    assert repr(our_formats[0]) == repr(up_formats[0])
    for num_format in range(4):
        up = _outcome(pypn.format_by_pattern, up_num, num_format, up_formats)
        # Either class is accepted.
        assert _outcome(rs.format_by_pattern, rs_num, num_format, up_formats) == up
        assert _outcome(rs.format_by_pattern, rs_num, num_format, our_formats) == up


def test_number_format_object():
    spec = dict(pattern="é'\\", format="x", leading_digits_pattern=["1"],
                national_prefix_optional_when_formatting=0)
    ours, up = rs.NumberFormat(**spec), UpNumberFormat(**spec)
    assert repr(ours) == repr(up) == str(ours)
    assert ours == rs.NumberFormat(**spec) and ours != rs.NumberFormat()
    for obj in (ours, up):
        with pytest.raises(TypeError):
            obj.pattern = "x"
        with pytest.raises(TypeError):
            obj.merge_from(type(obj)(format="y"))
