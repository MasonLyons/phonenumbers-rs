"""Parity with upstream for the metadata objects (`PhoneMetadata`,
`PhoneNumberDesc`, `NumberFormat`) and the raw metadata modules
(`phonenumbers.data`, `phonenumbers.shortdata` and their `region_XX` /
`alt_format_NN` submodules).

Every region, non-geographical calling code, short-number region and
alternate-format list is compared with upstream's object attribute by
attribute (and by `repr`, which upstream uses for `==`).
"""

from __future__ import annotations

import importlib
import subprocess
import sys
import textwrap
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[2]
UPSTREAM = ROOT / "vendor" / "python-phonenumbers" / "python"
sys.path.insert(0, str(UPSTREAM))

import phonenumbers as pypn  # noqa: E402
from phonenumbers import data as up_data  # noqa: E402
from phonenumbers import shortdata as up_shortdata  # noqa: E402
from phonenumbers.phonemetadata import NumberFormat as UpNumberFormat  # noqa: E402
from phonenumbers.phonemetadata import PhoneMetadata as UpPhoneMetadata  # noqa: E402
from phonenumbers.phonemetadata import PhoneNumberDesc as UpPhoneNumberDesc  # noqa: E402

import phonenumbers_rs as rs  # noqa: E402
from phonenumbers_rs import data as rs_data  # noqa: E402
from phonenumbers_rs import shortdata as rs_shortdata  # noqa: E402
from phonenumbers_rs.phonemetadata import PhoneMetadata, PhoneNumberDesc  # noqa: E402


def _shape(value):
    """A comparable view of a metadata value, down to its leaves' types."""
    if isinstance(value, (UpPhoneMetadata, UpPhoneNumberDesc, UpNumberFormat,
                          PhoneMetadata, PhoneNumberDesc, rs.NumberFormat)):
        kind = type(value).__name__
        fields = {k: v for k, v in vars(value).items() if k != "_mutable"} \
            if hasattr(value, "__dict__") else \
            {k: getattr(value, k) for k in value.__slots__ if k != "_mutable"}
        return (kind, sorted((k, _shape(v)) for k, v in fields.items()))
    if isinstance(value, (list, tuple)):
        return (type(value).__name__, [_shape(v) for v in value])
    return (type(value).__name__, value)


def _assert_same(up, ours):
    assert _shape(ours) == _shape(up)
    assert repr(ours) == repr(up)
    assert str(ours) == str(up)


def test_available_codes_match_upstream():
    assert rs_data._AVAILABLE_REGION_CODES == up_data._AVAILABLE_REGION_CODES
    assert rs_data._AVAILABLE_NONGEO_COUNTRY_CODES == up_data._AVAILABLE_NONGEO_COUNTRY_CODES
    assert rs_shortdata._AVAILABLE_REGION_CODES == up_shortdata._AVAILABLE_REGION_CODES
    assert rs_data._COUNTRY_CODE_TO_REGION_CODE == up_data._COUNTRY_CODE_TO_REGION_CODE
    assert sorted(rs_data._ALT_NUMBER_FORMATS) == sorted(up_data._ALT_NUMBER_FORMATS)


@pytest.mark.parametrize("region", up_data._AVAILABLE_REGION_CODES)
def test_region_metadata_matches_upstream(region):
    _assert_same(UpPhoneMetadata.metadata_for_region(region),
                 PhoneMetadata.metadata_for_region(region))


@pytest.mark.parametrize("country_code", up_data._AVAILABLE_NONGEO_COUNTRY_CODES)
def test_nongeo_metadata_matches_upstream(country_code):
    _assert_same(UpPhoneMetadata.metadata_for_nongeo_region(country_code),
                 PhoneMetadata.metadata_for_nongeo_region(country_code))


@pytest.mark.parametrize("region", up_shortdata._AVAILABLE_REGION_CODES)
def test_short_metadata_matches_upstream(region):
    _assert_same(UpPhoneMetadata.short_metadata_for_region(region),
                 PhoneMetadata.short_metadata_for_region(region))


def test_alt_formats_match_upstream():
    for cc, formats in up_data._ALT_NUMBER_FORMATS.items():
        _assert_same(formats, rs_data._ALT_NUMBER_FORMATS[cc])
        assert getattr(rs_data, f"PHONE_ALT_FORMAT_{cc}") is rs_data._ALT_NUMBER_FORMATS[cc]


@pytest.mark.parametrize("args", [
    ("GB",), ("gb",), ("ZZ",), ("001",), ("",), ("ZZ", "fallback"),
])
def test_lookup_misses_match_upstream(args):
    up = UpPhoneMetadata.metadata_for_region(*args)
    ours = PhoneMetadata.metadata_for_region(*args)
    assert repr(ours) == repr(up)
    for code in (1, 44, 800, 999, 0):
        assert repr(PhoneMetadata.metadata_for_nongeo_region(code)) == \
            repr(UpPhoneMetadata.metadata_for_nongeo_region(code))
        for region in ("001", "GB", "US", "ZZ"):
            assert repr(PhoneMetadata.metadata_for_region_or_calling_code(code, region)) == \
                repr(UpPhoneMetadata.metadata_for_region_or_calling_code(code, region))
    assert PhoneMetadata.short_metadata_for_region("ZZ") is None


def test_lookups_return_the_same_object():
    gb = PhoneMetadata.metadata_for_region("GB")
    assert PhoneMetadata.metadata_for_region("GB") is gb
    assert PhoneMetadata.metadata_for_region_or_calling_code(44, "GB") is gb
    assert rs.PhoneMetadata is PhoneMetadata
    assert rs.PhoneNumberDesc is PhoneNumberDesc
    assert rs.phonemetadata.NumberFormat is rs.NumberFormat


def test_data_modules():
    from phonenumbers_rs.data.alt_format_44 import PHONE_ALT_FORMAT_44
    from phonenumbers_rs.data.region_800 import PHONE_METADATA_800
    from phonenumbers_rs.data.region_GB import PHONE_METADATA_GB
    from phonenumbers_rs.shortdata.region_GB import PHONE_METADATA_GB as SHORT_GB

    assert PHONE_METADATA_GB is PhoneMetadata.metadata_for_region("GB")
    assert PHONE_METADATA_800 is PhoneMetadata.metadata_for_nongeo_region(800)
    assert SHORT_GB is PhoneMetadata.short_metadata_for_region("GB")
    assert PHONE_ALT_FORMAT_44 is rs_data.PHONE_ALT_FORMAT_44
    assert rs_data.region_GB.PhoneMetadata is PhoneMetadata
    for name in ("data.region_ZZ", "data.region_gb", "data.region_001", "data.region_44",
                 "data.region_0800", "data.alt_format_1", "shortdata.region_800",
                 "shortdata.alt_format_44", "data.nothing"):
        with pytest.raises(ModuleNotFoundError):
            importlib.import_module(f"phonenumbers_rs.{name}")
        with pytest.raises(ModuleNotFoundError):
            importlib.import_module(f"phonenumbers.{name}")


def test_objects_are_immutable_and_unhashable_like_upstream():
    gb = PhoneMetadata.metadata_for_region("GB")
    up_gb = UpPhoneMetadata.metadata_for_region("GB")
    for obj, up_obj in ((gb, up_gb), (gb.general_desc, up_gb.general_desc),
                        (gb.number_format[0], up_gb.number_format[0])):
        for target in (obj, up_obj):
            with pytest.raises(TypeError):
                target.id = "XX"
            with pytest.raises(TypeError):
                del target.national_prefix
            with pytest.raises(TypeError):
                hash(target)
    with pytest.raises(TypeError):
        gb.general_desc.merge_from(PhoneNumberDesc(example_number="1"))
    assert gb.general_desc.merge_from(PhoneNumberDesc()) is None


def test_constructed_objects_match_upstream():
    kwargs = dict(national_number_pattern="\\d{4}", example_number="1234",
                  possible_length=(4,), possible_length_local_only=(3,))
    _assert_same(UpPhoneNumberDesc(**kwargs), PhoneNumberDesc(**kwargs))
    _assert_same(UpPhoneNumberDesc(), PhoneNumberDesc())
    up = UpPhoneMetadata("XY", general_desc=UpPhoneNumberDesc(**kwargs), country_code=999,
                         national_prefix="0", leading_digits="9", register=False)
    ours = PhoneMetadata("XY", general_desc=PhoneNumberDesc(**kwargs), country_code=999,
                         national_prefix="0", leading_digits="9", register=False)
    _assert_same(up, ours)
    assert PhoneMetadata.metadata_for_region("XY") is None
    assert ours == PhoneMetadata("XY", general_desc=PhoneNumberDesc(**kwargs),
                                 country_code=999, national_prefix="0", leading_digits="9",
                                 register=False)
    assert ours != PhoneMetadata.metadata_for_region("GB")


def _run(code: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, "-c", textwrap.dedent(code)],
        capture_output=True, text=True, env={"PYTHONPATH": str(UPSTREAM), "PATH": ""},
    )


def test_registering_a_region_works_like_upstream():
    # In a fresh process, so the class-wide registries start clean.
    r = _run("""
        from phonenumbers_rs.phonemetadata import PhoneMetadata, PhoneNumberDesc
        made = []
        def loader(code):
            made.append(PhoneMetadata(code, general_desc=PhoneNumberDesc(), country_code=999))
        PhoneMetadata.register_region_loader("XY", loader)
        assert PhoneMetadata.metadata_for_region("XY") is made[0]
        assert PhoneMetadata.metadata_for_region("XY") is made[0] and len(made) == 1
        # A duplicate registration with different contents is refused.
        try:
            PhoneMetadata("XY", general_desc=PhoneNumberDesc(), country_code=998)
        except Exception as e:
            assert str(e) == "Duplicate PhoneMetadata for XY (from XY:998)", e
        else:
            raise AssertionError("expected an exception")
        PhoneMetadata.load_all()
        assert len(PhoneMetadata._region_metadata) == len(PhoneMetadata._region_available) > 240
        assert len(PhoneMetadata._country_code_metadata) == 9
        assert PhoneMetadata._short_region_metadata == {}
    """)
    assert r.returncode == 0, r.stderr


def test_lazy_import():
    # The metadata modules stay out of a plain `import phonenumbers_rs`.
    r = _run("""
        import sys, phonenumbers_rs
        for name in ("phonemetadata", "data", "shortdata", "_datamodules"):
            assert f"phonenumbers_rs.{name}" not in sys.modules, name
        assert phonenumbers_rs.data._AVAILABLE_NONGEO_COUNTRY_CODES[0] == 800
        assert phonenumbers_rs.shortdata.PhoneMetadata is phonenumbers_rs.PhoneMetadata
    """)
    assert r.returncode == 0, r.stderr


def test_patch_import_hook_serves_metadata_modules():
    r = _run("""
        import phonenumbers_rs
        phonenumbers_rs.patch()
        import phonenumbers
        from phonenumbers.phonemetadata import PhoneMetadata, NumberFormat
        from phonenumbers import PhoneNumberDesc
        from phonenumbers.data.region_GB import PHONE_METADATA_GB
        from phonenumbers.data import _AVAILABLE_REGION_CODES
        import phonenumbers.shortdata.region_US
        assert PhoneMetadata is phonenumbers_rs.PhoneMetadata
        assert NumberFormat is phonenumbers_rs.NumberFormat
        assert PhoneNumberDesc is phonenumbers_rs.PhoneNumberDesc
        assert PHONE_METADATA_GB is PhoneMetadata.metadata_for_region("GB")
        assert phonenumbers.shortdata.region_US.PHONE_METADATA_US.short_data
        assert "GB" in _AVAILABLE_REGION_CODES
        try:
            import phonenumbers.util
        except ModuleNotFoundError:
            pass
        else:
            raise AssertionError("phonenumbers.util should not resolve")
    """)
    assert r.returncode == 0, r.stderr


def test_force_patch_keeps_upstream_metadata():
    r = _run("""
        import phonenumbers, phonenumbers_rs
        from phonenumbers.phonemetadata import PhoneMetadata
        phonenumbers_rs.patch(force=True)
        assert phonenumbers.PhoneMetadata is PhoneMetadata
        assert phonenumbers.PhoneNumberDesc.__module__ == "phonenumbers.phonemetadata"
        import phonenumbers.data.region_GB
        assert phonenumbers.data.__name__ == "phonenumbers.data"
    """)
    assert r.returncode == 0, r.stderr


def test_example_numbers_are_valid():
    # Spot check that the objects describe what the engine does: every
    # example number in the metadata is valid for its type.
    checked = 0
    for region in rs_data._AVAILABLE_REGION_CODES:
        md = PhoneMetadata.metadata_for_region(region)
        for attr in ("fixed_line", "mobile", "toll_free"):
            desc = getattr(md, attr)
            if desc is None or desc.example_number is None:
                continue
            n = rs.parse(desc.example_number, region)
            assert rs.is_valid_number_for_region(n, region), (region, attr)
            assert pypn.is_valid_number_for_region(pypn.parse(desc.example_number, region), region)
            checked += 1
    assert checked > 500
