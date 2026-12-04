#!/usr/bin/env python3
"""Generate differential-parity vectors by running the real python-phonenumbers.

Every vector records the *python* behaviour of a pipeline step so the Rust
implementation can replay and assert identical results. Add new steps here as
pn-core functions land; vectors stay append-compatible (step name per record).

Usage: python3 tools/difftest/gen_vectors.py --out tests/vectors/vectors.jsonl
"""

from __future__ import annotations

import argparse
import itertools
import json
import random
import string
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "vendor" / "python-phonenumbers" / "python"))

import phonenumbers  # noqa: E402
from phonenumbers import phonenumberutil as pu  # noqa: E402
import unicodedata  # noqa: E402


def country_source_name(src):
    return int(src)


FORMAT_REGIONS = ["US", "GB", "DE", "NZ", "MX", "BR", "JP", "FR", "ZZ", "001"]


def fmt_vector(numstr, region):
    """Format/validation outputs for one parsed number (python ground truth)."""
    try:
        n = pu.parse(numstr, region, keep_raw_input=True)
    except pu.NumberParseException:
        return None
    F = pu.PhoneNumberFormat
    out = {}
    out["e164"] = pu.format_number(n, F.E164)
    out["intl"] = pu.format_number(n, F.INTERNATIONAL)
    out["natl"] = pu.format_number(n, F.NATIONAL)
    out["rfc"] = pu.format_number(n, F.RFC3966)
    out["type"] = int(pu.number_type(n))
    out["valid"] = bool(pu.is_valid_number(n))
    out["possible"] = int(pu.is_possible_number_with_reason(n))
    out["rc4n"] = pu.region_code_for_number(n)
    for r in FORMAT_REGIONS:
        out[f"ooc:{r}"] = pu.format_out_of_country_calling_number(n, r)
        out[f"ooca:{r}"] = pu.format_out_of_country_keeping_alpha_chars(n, r)
        out[f"md:{r}"] = pu.format_number_for_mobile_dialing(n, r, True)
        out[f"mdx:{r}"] = pu.format_number_for_mobile_dialing(n, r, False)
    out["carrier"] = pu.format_national_number_with_carrier_code(n, "123")
    out["prefcarrier"] = pu.format_national_number_with_preferred_carrier_code(n, "456")
    out["orig:US"] = pu.format_in_original_format(n, "US")
    out["orig:GB"] = pu.format_in_original_format(n, "GB")
    return {"step": "fmt", "num": numstr, "region": region, "out": out}


def aytf_vector(digits, region):
    from phonenumbers.asyoutypeformatter import AsYouTypeFormatter
    f = AsYouTypeFormatter(region)
    outs = []
    remember_at = len(digits) // 2 if digits else -1
    for i, c in enumerate(digits):
        try:
            o = f.input_digit(c, remember_position=(i == remember_at))
        except Exception:
            return None
        outs.append(o)
    return {
        "step": "aytf", "seq": digits, "region": region,
        "remember_at": remember_at,
        "outs": outs,
        "pos": f.get_remembered_position(),
    }


FIND_JUNK = [
    "Call me ", "Fax: ", "+", "tel:", "abc", " (", " or ", ".", ",", " -- ",
    "3/10/2011", "211-227 (2003)", "ext. ", "x", "#", "2012-01-02 08:00",
    "%", "\u00a3", "\u2013", "[", "]", "(", ")", "/", "\\", "555-1234 is my",
    "pub 211-227 (2003) x", "3892++400", "_", "12345 - 332-445-1234 is",
    "651-234-2345/332-445-1234", "(650) 223 3345 (754) 223 3321",
    "+41 79 123 45 67 / 68", "1(555) 123-4567", "011 555 1234",
]
FIND_LEN = ["POSSIBLE", "VALID", "STRICT_GROUPING", "EXACT_GROUPING"]


def find_vector(rng):
    from phonenumbers import PhoneNumberMatcher, Leniency
    from phonenumbers.phonenumberutil import PhoneNumberFormat
    parts = []
    for _ in range(rng.randint(2, 6)):
        r = rng.random()
        if r < 0.5:
            cc = rng.choice(["US", "GB", "DE", "FR", "JP", "AU", "CN", "BR", "IN", "IT", "ES", "MX"])
            digits = "".join(rng.choice("0123456789") for _ in range(rng.randint(6, 12)))
            if rng.random() < 0.6:
                parts.append(f"+{rng.randint(1, 99)} {digits}")
            else:
                parts.append(digits)
        else:
            parts.append(rng.choice(FIND_JUNK))
    sep = rng.choice([" ", ", ", "  ", "\n", " | ", ""])
    text = sep.join(parts)
    region = rng.choice(["US", "GB", "DE", None, "AU", "JP"])
    leniency_name = rng.choice(FIND_LEN)
    leniency = getattr(Leniency, leniency_name)
    try:
        matches = [
            {
                "start": m.start,
                "end": m.end,
                "raw": m.raw_string,
                "e164": pu.format_number(m.number, PhoneNumberFormat.E164),
            }
            for m in PhoneNumberMatcher(text, region, leniency=leniency)
        ]
    except Exception as exc:  # noqa: BLE001
        return {"step": "find", "text": text, "region": region, "leniency": leniency_name,
                "error": str(exc)}
    return {"step": "find", "text": text, "region": region, "leniency": leniency_name,
            "matches": matches}


def geo_vector(numstr, region):
    import phonenumbers.geocoder as g
    import phonenumbers.carrier as c
    import phonenumbers.timezone as z
    try:
        n = pu.parse(numstr, region, keep_raw_input=True)
    except pu.NumberParseException:
        return None
    out = {"tz": ",".join(z.time_zones_for_number(n))}
    for lang in ("en", "fr", "ja", "zh"):
        out[f"desc:{lang}"] = g.description_for_number(n, lang)
        out[f"cname:{lang}"] = g.country_name_for_number(n, lang)
    out["desc_us:en"] = g.description_for_valid_number(n, "en", region="US")
    out["carrier:en"] = c.name_for_number(n, "en")
    out["safe:en"] = c.safe_display_name(n, "en")
    return {"step": "geo", "num": numstr, "region": region, "out": out}


def parse_vector(numstr, region):
    rec = {"step": "parse", "num": numstr, "region": region}
    try:
        n = pu.parse(numstr, region, keep_raw_input=True)
        rec["out"] = {
            "cc": n.country_code,
            "natl": n.national_number,
            "ext": n.extension,
            "ilz": n.italian_leading_zero,
            "nlz": n.number_of_leading_zeros,
            "raw": n.raw_input,
            "src": country_source_name(n.country_code_source),
            "carrier": n.preferred_domestic_carrier_code,
        }
    except pu.NumberParseException as e:
        rec["err"] = e.error_type
    return rec


def extra_vectors():
    # curated edge cases (unicode, vanity, idd, extensions, rfc3966, weird)
    corpus = [
        ("+1 650-253-0000", "US"), ("650 253 0000", "US"), ("650-253-0000", "US"),
        ("+442034811396", "GB"), ("020 3481 1396", "GB"), ("(020) 7188 6688", "GB"),
        ("+4930123456", "DE"), ("030 123456", "DE"), ("+3902123456789", None),
        ("+3902123456789", "US"), ("+33 12 34 56 78", "FR"), ("0123456789", "FR"),
        ("+815012345678", "JP"), ("09012345678", "JP"), ("+861065443322", None),
        ("+14255259999,,1234", None), ("+1 425 525 9999 x1234", None),
        ("1-800-FOO-BAR-1234 ext. 5678", "US"), ("0011 800 FOO BAR", "US"),
        ("+8001234567890", None), ("tel:+44-20-7183-8750", None),
        ("tel:020-7183-8750;phone-context=www.nokia.com", "GB"),
        ("tel:123456;isub=1234", None), ("tel:+1234;phone-context=example.com", None),
        ("٠١٢٣٤٥٦٧٨٩", "SA"), ("+١٢٣٤٥٦٧٨٩", "US"),
        ("＋650 253 0000", "US"), ("+650\u00a0253\u00a00000", "US"),
        ("1 (650) 253-0000, 12345", None), ("+44 20 7183 8750 ext 4352", None),
        ("+81 10-1234-5678", None), ("3543", None), ("+447188997711", None),
        ("+52 33 1234 5678", "MX"), ("01 33 1234 5678", "MX"),
        ("+54 11 1234-5678", None), ("+999 123456", None), ("+011 123456", None),
        ("+0 123456", None), ("1 1", "US"), ("+", "US"), ("+", None),
        ("", "US"), ("   ", "US"), ("a" * 300, None),
        ("+1 425 525 9999;phone-context=+", None),
        ("+49-(0)30-123456", None), ("+1-408-555-5555,1234", None),
        ("1999 1234", "NZ"), ("+380 50 1234567", None), ("+91123456780", None),
        ("+351911111111", None), ("+94112345678", None),
        ("011 3 8888 7777", "US"), ("+55 11 5525 3553", None),
        ("+302107777777", None), ("+81*123456", None),
        ("+3902123456", None), ("02 1234 5678", "NZ"),
        ("+34912345678", None), ("+599712345678", None),
        ("2345678901", "US"), ("+5956691234", None), ("+59566012345", None),
        ("+595661234567", None), ("00 800 12345671", "NZ"),
        ("(855) 8-1234", "KH"), ("(224) 12-34567", "KH"),
        ("+2302087779", None), ("+2971234567", None),
        ("+675659784", None), ("+27 11 123 4567", None),
        ("+30 2999 99999", None), ("301", "US"), ("+1 30 1", None),
        ("1-800-COLLECT", "US"), ("1-800-DOCTOR", "US"),
        ("+44 20 7183 8750 x 4352", None), ("02 7183 8750 int 4352", "GB"),
        ("02 7183 8750#4352", "GB"), ("02 7183 8750 ext4352", "GB"),
        ("1 234 5678 9012", "GB"), ("02-7183-8750", "GB"),
        ("07183456789", "CN"), ("+86 10 12345678", None), ("861065443322", None),
        ("0800 123 456", "GB"), ("020 7183 8750", "GB"), ("+599 7 1234567", None),
    ]
    for num, region in corpus:
        yield parse_vector(num, region)
        f = fmt_vector(num, region)
        if f:
            yield f
        a = aytf_vector(num, region or "US")
        if a:
            yield a
        geo = geo_vector(num, region)
        if geo:
            yield geo


def corpus_numbers(rng):
    # Numbers derived from upstream metadata (per-region prefixes).
    from phonenumbers.phonemetadata import PhoneMetadata
    for region in sorted(pu.SUPPORTED_REGIONS):
        meta = PhoneMetadata.metadata_for_region(region, None)
        if meta is None:
            continue
        # use the general desc national pattern prefix to build plausible numbers
        cc = meta.country_code
        pfx = meta.international_prefix or ""
        if pfx:
            yield parse_vector(f"{pfx.split('|')[0]}{cc}", region)
def random_vectors(rng):
    for _ in range(500):
        yield find_vector(rng)
    from phonenumbers.phonemetadata import PhoneMetadata
    regions = sorted(pu.SUPPORTED_REGIONS)
    # random digits per region at plausible lengths
    for region in regions:
        cc = pu.country_code_for_region(region)
        meta = PhoneMetadata.metadata_for_region(region, None)
        gen = meta.general_desc
        lengths = gen.possible_length or (10,)
        for _ in range(4):
            ln = rng.choice(list(lengths))
            digits = "".join(str(rng.randint(0, 9)) for _ in range(ln))
            yield parse_vector(digits, region)
            yield parse_vector(f"+{cc}{digits}", None)
            for num in (digits, f"+{cc}{digits}"):
                if rng.random() < 0.2:
                    geo = geo_vector(num, region if num == digits else None)
                    if geo and rng.random() < 0.5:
                        yield geo
                if rng.random() < 0.2:
                    a = aytf_vector(num, region)
                    if a:
                        yield a
                f = fmt_vector(num, region if num == digits else None)
                if f and rng.random() < 0.35:
                    yield f
        # random ascii soup
        for _ in range(2):
            pool = string.digits + "() -+.~x/,; ext " + string.ascii_letters + PLUS
            junk = "".join(rng.choice(pool) for _ in range(rng.randint(4, 24)))
            yield parse_vector(junk, region)
            a = aytf_vector(junk, region)
            if a and rng.random() < 0.5:
                yield a


PLUS = "\uFF0B\u2060\u00A0"


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", default=str(ROOT / "tests" / "vectors" / "vectors.jsonl"))
    args = ap.parse_args()

    rng = random.Random(20260714)
    out = Path(args.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    n = 0
    with out.open("w", encoding="utf-8") as f:
        seen = set()
        for rec in itertools.chain(extra_vectors(), corpus_numbers(rng), random_vectors(rng)):
            key = (rec["step"], rec.get("num", rec.get("seq", rec.get("text"))), rec["region"])
            if key in seen:
                continue
            seen.add(key)
            f.write(json.dumps(rec, ensure_ascii=False) + "\n")
            n += 1
    print(f"wrote {n} vectors -> {out}")


if __name__ == "__main__":
    main()
