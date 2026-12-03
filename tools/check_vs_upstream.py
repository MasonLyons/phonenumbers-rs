#!/usr/bin/env python3
"""Parity gate for the Rust metadata compiler (xtask sync-metadata).

Compares the JSON dump produced by `cargo run -p xtask -- dump-metadata`
field-by-field against the *actual* python-phonenumbers generated data
modules (vendored under ``vendor/python-phonenumbers``).  This is the exact
target for 100 % behavioral parity: if our compiled metadata equals python's,
the engine built on top has the same inputs as python-phonenumbers.

Exit code 0 = full parity.  Any mismatch is printed (first few per category).

Usage:  python3 tools/check_vs_upstream.py [--dump target/metadata-dump]
"""

from __future__ import annotations

import argparse
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "vendor" / "python-phonenumbers" / "python"))
sys.path.insert(0, str(ROOT / "vendor" / "python-phonenumbers" / "python" / "tests"))

FAILURES: list[str] = []
MAX_REPORT_PER_SECTION = 8


def fail(section: str, key: str, expected, got) -> None:
    if len([f for f in FAILURES if f.startswith(section)]) < MAX_REPORT_PER_SECTION:
        e = repr(expected)
        g = repr(got)
        if len(e) > 300:
            e = e[:300] + "…"
        if len(g) > 300:
            g = g[:300] + "…"
        FAILURES.append(f"{section}: {key}\n    python: {e}\n    ours:   {g}")


def norm_lengths(seq) -> list[int]:
    return [int(v) for v in (seq or [])]


def desc_py_to_dict(d) -> dict | None:
    if d is None:
        return None
    return {
        "pattern": d.national_number_pattern,
        "example": d.example_number,
        "lengths": norm_lengths(getattr(d, "possible_length", ())),
        "local_only": norm_lengths(getattr(d, "possible_length_local_only", ())),
    }


def fmt_py_to_dict(f) -> dict:
    return {
        "pattern": f.pattern,
        "format": f.format,
        "ldp": list(f.leading_digits_pattern or []),
        "npfr": f.national_prefix_formatting_rule,
        "npfw": bool(f.national_prefix_optional_when_formatting),
        "dccc": f.domestic_carrier_code_formatting_rule,
    }


def metadata_py_to_dict(m) -> dict:
    out = {
        "id": m.id,
        "country_code": m.country_code,
        "international_prefix": m.international_prefix,
        "preferred_international_prefix": m.preferred_international_prefix,
        "national_prefix": m.national_prefix,
        "preferred_extn_prefix": m.preferred_extn_prefix,
        "national_prefix_for_parsing": m.national_prefix_for_parsing,
        "national_prefix_transform_rule": m.national_prefix_transform_rule,
        "leading_digits": m.leading_digits,
        "main_country_for_code": bool(m.main_country_for_code),
        "mobile_number_portable_region": bool(m.mobile_number_portable_region),
    }
    for field in (
        "general_desc", "fixed_line", "mobile", "toll_free", "premium_rate",
        "shared_cost", "personal_number", "voip", "pager", "uan", "voicemail",
        "no_international_dialling", "short_code", "standard_rate",
        "carrier_specific", "sms_services",
    ):
        out[field] = desc_py_to_dict(getattr(m, field, None))
    out["number_format"] = [fmt_py_to_dict(f) for f in (m.number_format or [])]
    out["intl_number_format"] = [fmt_py_to_dict(f) for f in (m.intl_number_format or [])]
    return out


def compare_metadata(section: str, key: str, expected: dict, got: dict) -> None:
    if set(expected) != set(got):
        fail(section, f"{key}: key sets differ",
             sorted(set(expected) - set(got)), sorted(set(got) - set(expected)))
    for k in sorted(set(expected) & set(got)):
        if expected[k] != got[k]:
            fail(section, f"{key}.{k}", expected[k], got[k])


def load_json(path: Path):
    with open(path) as fh:
        return json.load(fh)


def metadata_triple(m) -> tuple:
    return (m.id, m.country_code, getattr(m, "leading_digits", None))


def metadata_triple_json(r) -> tuple:
    return (r["id"], r["country_code"], r["leading_digits"])


def check_regions(dump_dir: Path) -> None:
    from phonenumbers import data as ppdata

    ours = {metadata_triple_json(r): r for r in load_json(dump_dir / "regions.json")}
    seen = set()
    import importlib
    codes = list(ppdata._AVAILABLE_REGION_CODES)
    non_geo = [str(cc) for cc in getattr(ppdata, "_AVAILABLE_NONGEO_COUNTRY_CODES", [])]
    for code in codes + non_geo:
        mod = importlib.import_module(f"phonenumbers.data.region_{code}")
        md = getattr(mod, f"PHONE_METADATA_{code}")
        key = metadata_triple(md)
        if key in seen:
            fail("regions", f"{code}: ambiguous identity {key}", None, None)
            continue
        seen.add(key)
        if key not in ours:
            fail("regions", f"{code}: missing from our dump", key, None)
            continue
        compare_metadata("regions", code, metadata_py_to_dict(md), ours[key])
    for key in set(ours) - seen:
        fail("regions", f"extra in our dump: {key}", None, key)


def check_testing(dump_dir: Path) -> None:
    import importlib
    import pkgutil
    import testdata

    ours = {metadata_triple_json(r): r for r in load_json(dump_dir / "testing.json")}
    if len(ours) != len(load_json(dump_dir / "testing.json")):
        fail("testing", "identity collision in our dump", None, None)
    seen = set()
    for _, name, _ in pkgutil.iter_modules(testdata.__path__):
        if not name.startswith("region_"):
            continue
        code = name[len("region_"):]
        mod = importlib.import_module(f"testdata.{name}")
        md = getattr(mod, f"PHONE_METADATA_{code}")
        key = metadata_triple(md)
        seen.add(key)
        if key not in ours:
            fail("testing", f"{code}: missing", key, None)
            continue
        compare_metadata("testing", code, metadata_py_to_dict(md), ours[key])
    for key in set(ours) - seen:
        fail("testing", f"extra: {key}", None, key)


def check_short(dump_dir: Path) -> None:
    import importlib
    from phonenumbers import shortdata

    ours = {metadata_triple_json(r): r for r in load_json(dump_dir / "short.json")}
    seen = set()
    for code in shortdata._AVAILABLE_REGION_CODES:
        mod = importlib.import_module(f"phonenumbers.shortdata.region_{code}")
        md = getattr(mod, f"PHONE_METADATA_{code}")
        key = metadata_triple(md)
        seen.add(key)
        if key not in ours:
            fail("short", f"{code}: missing", key, None)
            continue
        compare_metadata("short", code, metadata_py_to_dict(md), ours[key])
    for key in set(ours) - seen:
        fail("short", f"extra: {key}", None, key)


def check_alt(dump_dir: Path) -> None:
    import importlib
    from phonenumbers import data as ppdata

    alt_names = []
    import pkgutil
    for _, name, _ in pkgutil.iter_modules(ppdata.__path__):
        if name.startswith("alt_format_"):
            alt_names.append(int(name[len("alt_format_"):]))
    ours = {int(k): v for k, v in load_json(dump_dir / "alt.json").items()}
    if set(alt_names) != set(ours):
        fail("alt", "country-code sets differ", sorted(set(alt_names) ^ set(ours)), None)
    for cc in sorted(set(alt_names) & set(ours)):
        mod = importlib.import_module(f"phonenumbers.data.alt_format_{cc}")
        expected = [fmt_py_to_dict(f) for f in getattr(mod, f"PHONE_ALT_FORMAT_{cc}")]
        if expected != ours[cc]:
            for i, (e, g) in enumerate(zip(expected, ours[cc])):
                if e != g:
                    fail("alt", f"{cc}[{i}]", e, g)
                    break
            else:
                fail("alt", f"{cc}: length differs", len(expected), len(ours[cc]))


def merge_chunks(pkg) -> dict:
    import importlib
    import pkgutil
    out: dict = {}
    for _, name, _ in pkgutil.iter_modules(pkg.__path__):
        if name.startswith("data"):
            mod = importlib.import_module(f"{pkg.__name__}.{name}")
            out.update(mod.data)
    return out


def check_geo(dump_dir: Path) -> None:
    from phonenumbers import carrierdata, geodata, tzdata

    for name, pkg, stringify in [
        ("geodata", geodata, dict),
        ("carrier", carrierdata, dict),
        ("timezone", tzdata, tuple),
    ]:
        py = merge_chunks(pkg)
        ours_raw = load_json(dump_dir / f"{name}.json")
        ours = {k: stringify(v) if isinstance(v, list) else v for k, v in ours_raw.items()}
        py = {k: (dict(v) if isinstance(v, dict) else tuple(v)) for k, v in py.items()}
        if isinstance(next(iter(py.values()), None), dict):
            ours = {k: dict(v) for k, v in ours_raw.items()}
        else:
            ours = {k: list(v) for k, v in ours_raw.items()}
            py = {k: list(v) for k, v in py.items()}
        missing = set(py) - set(ours)
        extra = set(ours) - set(py)
        if missing:
            fail(name, f"missing prefixes ({len(missing)})", sorted(missing)[:5], None)
        if extra:
            fail(name, f"extra prefixes ({len(extra)})", None, sorted(extra)[:5])
        bad = 0
        for k in set(py) & set(ours):
            if py[k] != ours[k]:
                bad += 1
                if bad <= 5:
                    fail(name, f"value differs for {k!r}", py[k], ours[k])
        print(f"  {name}: {len(py)} python prefixes compared, {bad} value mismatches")


def check_maps(dump_dir: Path) -> None:
    from phonenumbers import data as ppdata
    from phonenumbers import phonenumberutil

    ours = load_json(dump_dir / "maps.json")
    cc_map = {int(k): list(v) for k, v in ours["country_code_to_regions"].items()}
    py_cc = {cc: list(v) for cc, v in ppdata._COUNTRY_CODE_TO_REGION_CODE.items()}
    if py_cc != cc_map:
        for cc in sorted(set(py_cc) | set(cc_map)):
            e = py_cc.get(cc)
            g = cc_map.get(cc)
            if e != g:
                fail("maps", f"cc {cc}", e, g)
                break
    exp_sup = sorted(
        r for rs in ppdata._COUNTRY_CODE_TO_REGION_CODE.values() for r in rs if r != "001"
    )
    got_sup = sorted(ours["supported_regions"])
    if exp_sup != got_sup:
        fail("maps", "supported_regions", exp_sup[:20], got_sup[:20])
    _ = phonenumberutil  # ensure importable


def clear_py_registry() -> None:
    """Reset python's class-wide duplicate guards between data sets.

    The main and testing metadata both define non-geo (001) regions for the
    same country codes; python's package normally never loads both.
    """
    from phonenumbers.phonemetadata import PhoneMetadata
    PhoneMetadata._region_metadata.clear()
    PhoneMetadata._country_code_metadata.clear()
    PhoneMetadata._short_region_metadata.clear()


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--dump", default=str(ROOT / "target" / "metadata-dump"))
    args = ap.parse_args()
    dump = Path(args.dump)

    for section, fn in [
        ("regions", check_regions),
        ("testing", check_testing),
        ("short", check_short),
        ("alt", check_alt),
        ("maps", check_maps),
        ("geo", check_geo),
    ]:
        print(f"checking {section} ...")
        clear_py_registry()
        fn(dump)

    if FAILURES:
        print(f"\n{len(FAILURES)} failures:")
        for f in FAILURES:
            print(" -", f)
        return 1
    print("\nALL PARITY CHECKS PASSED")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
