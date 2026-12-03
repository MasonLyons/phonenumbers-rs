#!/usr/bin/env python3
"""Generate the supplementary geodata datasets from python-phonenumbers.

Google's git repositories ship the *official* geocoding/carrier prefix
datasets (``vendor/libphonenumber/{geocoding,carrier}``), but the geodata
bundled with python-phonenumbers additionally merges Google's Transifex
translation corpus, which is not available from git at a pinned tag.  To
reach byte-exact parity with the upstream python library, ``xtask
sync-metadata`` merges the entries below as a *supplement* to the official
datasets (official entries win on conflict).  Provenance: the merged data
files of vendored python-phonenumbers v9.0.44.

Writes: vendor/supplement/geocoding.json, vendor/supplement/carrier.json
Shape: {prefix: {lang: name}}
"""

from __future__ import annotations

import importlib
import json
import pkgutil
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "vendor" / "python-phonenumbers" / "python"))


def merge(pkg_name: str) -> dict:
    pkg = importlib.import_module(pkg_name)
    out: dict[str, dict[str, str]] = {}
    for _, name, _ in pkgutil.iter_modules(pkg.__path__):
        if not name.startswith("data"):
            continue
        mod = importlib.import_module(f"{pkg_name}.{name}")
        out.update(mod.data)
    return out


def main() -> int:
    out_dir = ROOT / "vendor" / "supplement"
    out_dir.mkdir(parents=True, exist_ok=True)
    for file_name, pkg_name in [
        ("geocoding.tsv", "phonenumbers.geodata"),
        ("carrier.tsv", "phonenumbers.carrierdata"),
    ]:
        data = merge(pkg_name)
        path = out_dir / file_name
        with open(path, "w", encoding="utf-8", newline="") as fh:
            for k in sorted(data):
                for lang, name in sorted(data[k].items()):
                    assert "\t" not in name and "\n" not in name, (k, lang, name)
                    fh.write(f"{k}\t{lang}\t{name}\n")
        print(f"wrote {path} ({len(data)} prefixes)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
