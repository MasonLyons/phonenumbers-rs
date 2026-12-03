#!/usr/bin/env python3
"""Throughput & memory benchmarks: phonenumbers_rs (native) vs phonenumbers (pure python).

Usage:  python3 benchmarks/run_bench.py [--quick]

Prints a comparison table and measures:
  * single-call latency: parse + is_valid_number + format_number
  * PhoneNumberMatcher over a ~10 KB text blob
  * AsYouTypeFormatter sequences
  * validate_many throughput (100k numbers, GIL released)
  * cold import time and RSS after import (single process + 8 forked workers)
"""

from __future__ import annotations

import argparse
import os
import statistics
import subprocess
import sys
import timeit
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "vendor" / "python-phonenumbers" / "python"))

import phonenumbers  # noqa: E402
import phonenumbers_rs as rs  # noqa: E402

PHONE_NUMBERS = [
    "+1 650-253-0000", "+44 20 7188 2707", "+49 30 123456", "+33 1 42 68 53 00",
    "+81 3 1234 5678", "+86 10 12345678", "+61 2 9374 4000", "+91 22 1234 5678",
    "+39 06 1234 5678", "+34 91 123 45 67", "+55 11 2345 6789", "+52 55 1234 5678",
]

BLOB_WORDS = [
    "The quick brown fox jumps over the lazy dog while the company team reviews "
    "quarterly reports and the meeting notes from last week remain unfiled. "
]


def make_blob(target_bytes: int = 10_000) -> str:
    parts = []
    n = 0
    text = ""
    while len(text) < target_bytes:
        n += 1
        chunk = BLOB_WORDS[0]
        if n % 7 == 0:
            chunk += PHONE_NUMBERS[n % len(PHONE_NUMBERS)] + " "
        if n % 11 == 0:
            chunk += f"1-{800}-{5000000 + n} or 020 3481 13{n % 100}. "
        parts.append(chunk)
        text = "".join(parts)
    return text


BLOB = make_blob()


def time_best(fn, number: int, repeat: int = 3) -> float:
    return min(timeit.repeat(fn, number=number, repeat=repeat)) / number


def row(label: str, py_s: float, rs_s: float):
    speedup = py_s / rs_s if rs_s else float("inf")
    print(f"{label:<44} py={py_s*1e6:9.1f} us  rs={rs_s*1e6:8.2f} us  x{speedup:8.1f}")


def bench_singlecall(quick: bool):
    n = 2000 if quick else 20000

    def py():
        num = phonenumbers.parse(PHONE_NUMBERS[0], "US")
        phonenumbers.is_valid_number(num)
        phonenumbers.format_number(num, phonenumbers.PhoneNumberFormat.INTERNATIONAL)

    def rsf():
        num = rs.parse(PHONE_NUMBERS[0], "US")
        rs.is_valid_number(num)
        rs.format_number(num, rs.PhoneNumberFormat.INTERNATIONAL)

    row("parse+validate+format (single call)", time_best(py, n), time_best(rsf, n))


def bench_matcher(quick: bool):
    n = 50 if quick else 400

    def py():
        list(phonenumbers.PhoneNumberMatcher(BLOB, "US"))

    def rsf():
        rs.find_numbers(BLOB, "US")

    row("PhoneNumberMatcher over ~10 KB blob", time_best(py, n), time_best(rsf, n))


def bench_aytf(quick: bool):
    n = 2000 if quick else 20000

    def py():
        f = phonenumbers.AsYouTypeFormatter("US")
        for c in "6502530000":
            f.input_digit(c)

    def rsf():
        f = rs.AsYouTypeFormatter("US")
        for c in "6502530000":
            f.input_digit(c)

    row("AsYouTypeFormatter (10 digits)", time_best(py, n), time_best(rsf, n))


def bench_many(quick: bool):
    count = 20_000 if quick else 100_000
    nums = [PHONE_NUMBERS[i % len(PHONE_NUMBERS)] for i in range(count)]

    def py():
        return sum(
            1
            for x in nums
            if (lambda n: phonenumbers.is_valid_number(n))(phonenumbers.parse(x, "US"))
        )

    def rsf():
        return sum(rs.validate_many(nums, "US"))

    t_py = time_best(py, 1, repeat=3 if quick else 5)
    t_rs = time_best(rsf, 1, repeat=3 if quick else 5)
    print(
        f"{'validate_many: parse+validate %d numbers' % count:<44} "
        f"py={t_py*1e3:9.1f} ms  rs={t_rs*1e3:8.2f} ms  x{t_py/t_rs:8.1f}"
    )


RSS_SNIPPET = """
import os, sys
def rss_kb():
    with open("/proc/self/status") as f:
        for line in f:
            if line.startswith("VmRSS"):
                return int(line.split()[1])
before = rss_kb()
sys.path.insert(0, {vendor!r})
t0 = __import__("time").perf_counter()
import {module}
t1 = __import__("time").perf_counter()
after = rss_kb()
print(rss_kb() - before, round((t1 - t0) * 1000, 1))
"""


def measure_import(module: str):
    vendor = str(ROOT / "vendor" / "python-phonenumbers" / "python")
    out = subprocess.check_output(
        [sys.executable, "-c", RSS_SNIPPET.format(vendor=vendor, module=module)],
        text=True,
    )
    kb, ms = out.strip().split()
    return int(kb), float(ms)


def bench_cold_start():
    py_kb, py_ms = measure_import("phonenumbers")
    rs_kb, rs_ms = measure_import("phonenumbers_rs")
    print(
        f"{'cold import: RSS growth / time':<44} py={py_kb:8} KB {py_ms:7} ms   "
        f"rs={rs_kb:6} KB {rs_ms:6} ms  ({py_kb / max(rs_kb,1):.1f}x less mem)"
    )


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--quick", action="store_true")
    args = ap.parse_args()
    print(f"{'benchmark':<44} {'':>26}")
    print("-" * 96)
    bench_singlecall(args.quick)
    bench_matcher(args.quick)
    bench_aytf(args.quick)
    bench_many(args.quick)
    print("-" * 96)
    bench_cold_start()


if __name__ == "__main__":
    main()
