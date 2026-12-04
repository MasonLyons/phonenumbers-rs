"""``parse_many``, ``validate_many`` and ``format_many``: the same results,
in the same order, as calling the single-number functions one at a time,
whether a batch runs on the calling thread or across the worker pool."""

from __future__ import annotations

import os
import subprocess
import sys
import textwrap

import pytest

import phonenumbers_rs as rs

SAMPLES = [
    "+1 650-253-0000", "650 253 0000", "+44 20 8366 1177", "020 8366 1177",
    "+33 1 23 45 67 89", "+49 30 123456", "+81 3-1234-5678", "+61 2 9374 4000",
    "1-800-FLOWERS", "+1 650 253 0000 ext. 123", "not a number", "", "+",
    "+999 1234", "12", "+800 1234 5678", "tel:+1-650-253-0000",
    "(650) 253-0000", "+86 10 1234 5678", "+91 98765 43210", "١٢٣٤٥٦٧٨٩٠",
    "+1 650 253 0000 1", "00 44 20 8366 1177", "+5491187654321",
]


def _batch(n):
    # Varied enough that neighbouring chunks differ, so a reordering shows.
    return [SAMPLES[(i * 7) % len(SAMPLES)] + ("" if i % 5 else " ") for i in range(n)]


def _parse_or_none(text, region):
    try:
        return rs.parse(text, region)
    except rs.NumberParseException:
        return None


# 10 runs on the calling thread; the others go to the pool.
@pytest.mark.parametrize("n", [0, 10, 511, 512, 5000])
@pytest.mark.parametrize("region", ["US", "GB", None])
def test_batches_match_single_calls(n, region):
    numbers = _batch(n)
    singles = [_parse_or_none(t, region) for t in numbers]

    parsed = rs.parse_many(numbers, region)
    assert parsed == singles

    expected_valid = [p is not None and rs.is_valid_number(p) for p in singles]
    assert rs.validate_many(numbers, region) == expected_valid

    for fmt in range(4):
        expected = [None if p is None else rs.format_number(p, fmt) for p in singles]
        assert rs.format_many(numbers, fmt, region) == expected


def test_batches_take_any_sequence_of_str():
    numbers = _batch(600)
    expected = rs.validate_many(numbers, "US")
    assert rs.validate_many(tuple(numbers), "US") == expected
    assert rs.validate_many(numbers, default_region="US") == expected


@pytest.mark.parametrize("bad", ["+16502530000", ["+16502530000", 5], [b"+16502530000"]])
def test_batches_reject_non_strings(bad):
    for fn in (rs.parse_many, rs.validate_many, rs.format_many):
        with pytest.raises(TypeError):
            fn(bad)


def test_format_many_rejects_unknown_format():
    with pytest.raises(ValueError):
        rs.format_many(_batch(600), 9, "US")


def _run(code, env=None):
    return subprocess.run(
        [sys.executable, "-c", textwrap.dedent(code)],
        capture_output=True, text=True, timeout=120,
        env={**os.environ, **(env or {})},
    )


@pytest.mark.skipif(not hasattr(os, "fork"), reason="needs fork()")
def test_batches_work_in_a_forked_child():
    # The pool's threads don't survive fork(); the child must build its own
    # rather than wait on them forever.
    result = _run("""
        import os, sys, warnings
        warnings.simplefilter("ignore", DeprecationWarning)  # fork with threads
        import phonenumbers_rs as rs
        numbers = ["+1 650 253 0000", "+44 20 8366 1177", "nope"] * 2000
        expected = rs.validate_many(numbers)  # starts the pool here
        pid = os.fork()
        if pid == 0:
            ok = rs.validate_many(numbers) == expected
            os._exit(0 if ok else 3)
        _, status = os.waitpid(pid, 0)
        sys.exit(os.waitstatus_to_exitcode(status))
    """)
    assert result.returncode == 0, result.stderr


def test_batches_with_one_thread():
    result = _run("""
        import phonenumbers_rs as rs
        numbers = ["+1 650 253 0000", "+44 20 8366 1177", "nope"] * 2000
        assert rs.validate_many(numbers) == [True, True, False] * 2000
    """, env={"RAYON_NUM_THREADS": "1"})
    assert result.returncode == 0, result.stderr
