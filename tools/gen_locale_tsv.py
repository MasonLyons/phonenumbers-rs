#!/usr/bin/env python3
"""Dump python-phonenumbers LOCALE_DATA (country display names) to TSV.

Rows: REGION<TAB>lang<TAB>name, with the '*<other_lang>' indirection that
python resolves at lookup time already resolved. Empty names are dropped.

Writes: vendor/supplement/locale.tsv
"""
from __future__ import annotations

import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "vendor" / "python-phonenumbers" / "python"))

from phonenumbers.geodata.locale import LOCALE_DATA  # noqa: E402

OUT = ROOT / "vendor" / "supplement" / "locale.tsv"


def main() -> int:
    rows = []
    for region, langs in sorted(LOCALE_DATA.items()):
        for lang, name in langs.items():
            name = str(name)
            if name.startswith("*"):
                name = str(langs.get(name[1:], ""))
            if not name:
                continue
            assert "\t" not in name and "\t" not in lang
            rows.append(f"{region}\t{lang}\t{name}")
    OUT.write_text("\n".join(rows) + "\n", encoding="utf-8")
    print(f"wrote {len(rows)} locale rows -> {OUT}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
