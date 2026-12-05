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


def test_stateful_objects_work_across_threads():
    # Upstream objects are plain Python objects: one thread can create a
    # formatter or matcher and another can use it.
    import threading

    def run(mod):
        f = mod.AsYouTypeFormatter("US")
        f.input_digit("6")
        it = iter(mod.PhoneNumberMatcher("call 650-253-0000 or 650-253-0001", "US"))
        first = next(it).raw_string
        out = {}

        def work():
            out["r"] = (first, f.input_digit("5"), [m.raw_string for m in it])

        t = threading.Thread(target=work)
        t.start()
        t.join()
        return out["r"]

    assert run(rs) == run(pypn)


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
        import phonenumbers.shortnumberinfo
        assert phonenumbers.shortnumberinfo.__name__ == "phonenumbers_rs.shortnumberinfo"
        assert phonenumbers.shortnumberinfo.is_emergency_number("911", "US")
        import phonenumbers.phonemetadata
        assert phonenumbers.phonemetadata.__name__ == "phonenumbers_rs.phonemetadata"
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
        import phonenumbers.shortnumberinfo
        assert phonenumbers.shortnumberinfo.__name__ == "phonenumbers_rs.shortnumberinfo"
        assert phonenumbers.is_emergency_number is phonenumbers_rs.is_emergency_number
        # Upstream's PhoneMetadata stays, so its NumberFormat class does too.
        from phonenumbers.phonemetadata import NumberFormat
        assert phonenumbers.NumberFormat is NumberFormat
    """)
    assert r.returncode == 0, r.stderr


def test_force_patch_exceptions_and_submodules():
    # After patch(force=True), exceptions must be catchable through every
    # reference to the class, including ones taken before patching, and
    # upstream's implementation modules must use ours too.
    r = _run("""
        import pickle
        import phonenumbers
        import phonenumbers.phonenumberutil as pu
        from phonenumbers import NumberParseException as captured
        import phonenumbers_rs
        phonenumbers_rs.patch(force=True)
        assert pu.parse is phonenumbers_rs.parse
        for cls in (captured, pu.NumberParseException, phonenumbers.NumberParseException,
                    phonenumbers_rs.NumberParseException):
            try:
                phonenumbers.parse("not a number", None)
            except cls as exc:
                assert str(exc) == "(1) The string supplied did not seem to be a phone number."
                assert type(exc).__name__ == "NumberParseException"
                clone = pickle.loads(pickle.dumps(exc))
                assert (str(clone), clone.error_type) == (str(exc), exc.error_type)
            else:
                raise AssertionError("not raised")
    """)
    assert r.returncode == 0, r.stderr


@pytest.mark.parametrize("number,pdcc", [("+5511987654321", None), ("+5511987654321", "15"), ("+16502530000", None)])
def test_preferred_carrier_code_formatting(number, pdcc):
    u, r = pypn.parse(number), rs.parse(number)
    u.preferred_domestic_carrier_code = r.preferred_domestic_carrier_code = pdcc
    assert rs.format_national_number_with_preferred_carrier_code(r, "41") == (
        pypn.format_national_number_with_preferred_carrier_code(u, "41")
    )


# --- results, including their types ------------------------------------------
#
# test_parity.py compares values field by field, and the recorded vectors
# compare the Rust layer; neither sees the Python type a binding returns
# (a list where upstream returns a tuple, say). This calls every function
# both packages share with each argument shape upstream accepts, and
# compares type and value.

_SWEEP_TEXTS = [
    "+44 20 7183 8750",
    "+1 650-253-0000",
    "+44 7400 123456",
    "+39 06 1234 5678 ext. 9",
    "+80012345678",
    "+49 30 123456",
    "+61 2 9374 4000",
]


def _sweep_args(text, up_num, rs_num):
    def both(*args):
        conv = {id(up_num): rs_num}
        return args, tuple(conv.get(id(a), a) for a in args)

    return [
        both(up_num),
        both(up_num, "en"),
        both(up_num, "GB"),
        both(up_num, "US"),
        both(up_num, "en", "GB"),
        both(up_num, pypn.PhoneNumberFormat.NATIONAL),
        both(up_num, up_num),
        both(text),
        both(text, "GB"),
        both(text, _SWEEP_TEXTS[0]),
        both("GB"),
        both("US"),
        both(44),
        both(1),
        both(800),
        both("GB", pypn.PhoneNumberType.MOBILE),
    ]


def _shape(value):
    if type(value).__name__ == "PhoneNumber":
        return ("PhoneNumber", value.country_code, value.national_number, value.extension)
    if isinstance(value, (set, frozenset)):
        return (type(value).__name__, sorted(repr(_shape(v)) for v in value))
    if isinstance(value, (list, tuple)):
        return (type(value).__name__, [_shape(v) for v in value])
    if isinstance(value, dict):
        return ("dict", sorted((repr(k), repr(_shape(v))) for k, v in value.items()))
    return (type(value).__name__, value)


def test_results_and_result_types_match_upstream():
    from phonenumbers import carrier as up_carrier, geocoder as up_geocoder, timezone as up_timezone
    from phonenumbers_rs import carrier as rs_carrier, geocoder as rs_geocoder, timezone as rs_timezone

    modules = [
        (pypn, rs, ""),
        (up_geocoder, rs_geocoder, "geocoder."),
        (up_carrier, rs_carrier, "carrier."),
        (up_timezone, rs_timezone, "timezone."),
    ]
    numbers = [(t, pypn.parse(t, None), rs.parse(t, None)) for t in _SWEEP_TEXTS]
    compared, functions, diffs = 0, set(), []
    for up_mod, rs_mod, prefix in modules:
        for name in sorted(set(dir(up_mod)) & set(dir(rs_mod))):
            up_fn, rs_fn = getattr(up_mod, name), getattr(rs_mod, name)
            if name.startswith("_") or name == "patch" or isinstance(up_fn, type) or not callable(up_fn):
                continue
            for text, up_num, rs_num in numbers:
                for up_args, rs_args in _sweep_args(text, up_num, rs_num):
                    try:
                        up_val = up_fn(*up_args)
                    except Exception:
                        continue
                    try:
                        rs_val = rs_fn(*rs_args)
                    except TypeError:
                        # Upstream's duck typing accepts some argument types
                        # it doesn't document (an int as a region code, say);
                        # rejecting those is fine.
                        continue
                    functions.add(prefix + name)
                    compared += 1
                    if _shape(up_val) != _shape(rs_val):
                        diffs.append(f"{prefix}{name}{up_args!r}: {_shape(up_val)!r} != {_shape(rs_val)!r}")
    assert not diffs, "\n".join(diffs[:20])
    # Guard against the sweep silently comparing nothing.
    assert len(functions) >= 35 and compared >= 500, (len(functions), compared)


# Hand-built numbers whose "E.164" form is not digits after a `+`:
# format_number returns raw_input for a national number of 0, and has no `+`
# for an unknown calling code. Found by the cargo-fuzz targets in fuzz/.
_GEO_EDGE_NUMBERS = [
    dict(country_code=1, national_number=0, italian_leading_zero=True, raw_input="00\0"),
    dict(country_code=None, national_number=None, number_of_leading_zeros=46, raw_input="+8001-800-"),
    dict(country_code=1, national_number=0, raw_input="+1650x"),
    dict(country_code=44, national_number=0, raw_input="+4420abc"),
    dict(country_code=44, national_number=0, raw_input="+44\uff120"),
    dict(country_code=44, national_number=0, raw_input="2071838750"),
    dict(country_code=54, national_number=0, raw_input="+549"),
    dict(country_code=999, national_number=12345),
    dict(country_code=1, national_number=6502530000),
]


def _outcome(fn, *args):
    try:
        value = fn(*args)
    except Exception as e:  # upstream raises a bare Exception here
        return ("raise", type(e).__name__, str(e))
    return ("ok", _shape(value))


@pytest.mark.parametrize("fields", _GEO_EDGE_NUMBERS)
def test_geodata_edge_numbers_match_upstream(fields):
    from phonenumbers import carrier as uc, geocoder as ug, timezone as ut
    from phonenumbers_rs import carrier as rc, geocoder as rg, timezone as rt

    up_num, rs_num = pypn.PhoneNumber(**fields), rs.PhoneNumber(**fields)
    for up_mod, rs_mod, names, extra in [
        (ug, rg, ["description_for_number", "description_for_valid_number", "country_name_for_number"], ("en",)),
        (uc, rc, ["name_for_number", "name_for_valid_number", "safe_display_name"], ("en",)),
        (ut, rt, ["time_zones_for_number", "time_zones_for_geographical_number"], ()),
    ]:
        for name in names:
            up = _outcome(getattr(up_mod, name), up_num, *extra)
            got = _outcome(getattr(rs_mod, name), rs_num, *extra)
            assert got == up, (name, fields)


def test_number_parse_exception_matches_upstream():
    with pytest.raises(pypn.NumberParseException) as up_info:
        pypn.parse("not a number", None)
    with pytest.raises(rs.NumberParseException) as rs_info:
        rs.parse("not a number", None)
    up_exc, rs_exc = up_info.value, rs_info.value
    assert str(rs_exc) == str(up_exc)
    assert rs_exc.args == up_exc.args
    assert rs_exc.error_type == up_exc.error_type

    for code in ("INVALID_COUNTRY_CODE", "NOT_A_NUMBER", "TOO_SHORT_AFTER_IDD", "TOO_SHORT_NSN", "TOO_LONG"):
        assert getattr(rs.NumberParseException, code) == getattr(pypn.NumberParseException, code)

    made_up = pypn.NumberParseException(pypn.NumberParseException.TOO_LONG, "custom")
    made_rs = rs.NumberParseException(rs.NumberParseException.TOO_LONG, "custom")
    assert (str(made_rs), made_rs.args, made_rs.error_type) == (str(made_up), made_up.args, made_up.error_type)

    clone = pickle.loads(pickle.dumps(rs_exc))
    assert type(clone) is type(rs_exc)
    assert (str(clone), clone.args, clone.error_type) == (str(up_exc), up_exc.args, up_exc.error_type)
