#!/usr/bin/env python3
"""Compare two saved Criterion baselines as a markdown table.

    cargo bench -p phonenumbers-rs --bench engine -- --save-baseline before
    ... change code ...
    cargo bench -p phonenumbers-rs --bench engine -- --save-baseline after
    python3 tools/bench_compare.py before after

Reads $CRITERION_HOME (default target/criterion)/<group>/<bench>/<baseline>/estimates.json (the mean
point estimate and its 95% confidence interval).
"""

from __future__ import annotations

import json
import os
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CRITERION = Path(os.environ.get("CRITERION_HOME", ROOT / "target" / "criterion"))


def fmt_ns(ns: float) -> str:
    for unit, scale in (("s", 1e9), ("ms", 1e6), ("µs", 1e3)):
        if ns >= scale:
            return f"{ns / scale:.2f} {unit}"
    return f"{ns:.0f} ns"


def load(baseline: str) -> dict[str, dict]:
    out = {}
    for est in sorted(CRITERION.glob(f"**/{baseline}/estimates.json")):
        bench_dir = est.parent.parent
        name = str(bench_dir.relative_to(CRITERION))
        mean = json.loads(est.read_text())["mean"]
        out[name] = {
            "mean": mean["point_estimate"],
            "lo": mean["confidence_interval"]["lower_bound"],
            "hi": mean["confidence_interval"]["upper_bound"],
        }
    return out


def main() -> int:
    if len(sys.argv) != 3:
        print(__doc__)
        return 2
    a_name, b_name = sys.argv[1:]
    a, b = load(a_name), load(b_name)
    if not a or not b:
        print(f"missing baseline data under {CRITERION}", file=sys.stderr)
        return 1
    print(f"| benchmark | {a_name} | {b_name} | change |")
    print("| --- | ---: | ---: | ---: |")
    for name in sorted(set(a) & set(b)):
        x, y = a[name], b[name]
        speedup = x["mean"] / y["mean"]
        # Overlapping 95% CIs: call it noise rather than a change.
        noise = x["lo"] <= y["hi"] and y["lo"] <= x["hi"]
        change = "≈ (noise)" if noise else f"{speedup:.2f}× {'faster' if speedup > 1 else 'slower'}"
        print(f"| `{name}` | {fmt_ns(x['mean'])} | {fmt_ns(y['mean'])} | {change} |")
    return 0


if __name__ == "__main__":
    sys.exit(main())
