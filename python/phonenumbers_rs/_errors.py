"""``NumberParseException``, defined in Python to match upstream exactly.

The native module raises ``_raised`` (see ``parse_error_to_py`` in
``crates/pn-py``), normally this class, so its constructor, error-code
constants, ``str()`` and pickling are those of
``phonenumbers.NumberParseException``. This module must not import
``phonenumbers_rs._native``: the native module imports it while initialising.
"""

from __future__ import annotations


class NumberParseException(Exception):
    """Exception when attempting to parse a putative phone number"""

    # The reason a string could not be interpreted as a phone number.

    # The country code supplied did not belong to a supported country or
    # non-geographical entity.
    INVALID_COUNTRY_CODE = 0

    # The string passed is not a valid number: it had fewer than 3 digits, or
    # an invalid phone-context parameter.
    NOT_A_NUMBER = 1

    # The string started with an international dialing prefix, but after it
    # was removed, it had fewer digits than any valid phone number (including
    # country code) could have.
    TOO_SHORT_AFTER_IDD = 2

    # After any country code was stripped, the string had fewer digits than
    # any valid phone number could have.
    TOO_SHORT_NSN = 3

    # The string had more digits than any valid phone number could have.
    TOO_LONG = 4

    def __init__(self, error_type: int, msg: str) -> None:
        Exception.__init__(self, msg)
        self.error_type = error_type
        self._msg = msg

    def __reduce__(self):
        return (type(self), (self.error_type, self._msg))

    def __str__(self) -> str:
        return "(%s) %s" % (self.error_type, self._msg)

    @property
    def message(self) -> str:
        """The message without the error code (not in upstream; kept for
        compatibility with phonenumbers-rs 0.1.3 and earlier)."""
        return self._msg


#: The class the native module raises. ``patch(force=True)`` replaces it with
#: a subclass that also derives from the already-imported upstream class (see
#: :func:`use_upstream_base`), so ``except`` clauses holding either catch it.
_raised: type = NumberParseException


def use_upstream_base(upstream: type) -> None:
    """Make raised exceptions also instances of ``upstream``'s class.

    ``except`` matches by real inheritance, so code that captured upstream's
    ``NumberParseException`` before ``patch(force=True)`` can only catch our
    exceptions if they subclass it.
    """
    global _raised
    if issubclass(_raised, upstream):
        return

    class PatchedNumberParseException(NumberParseException, upstream):
        __doc__ = NumberParseException.__doc__

        def __reduce__(self):
            # Unpickle as the plain class: this one only exists in processes
            # that called patch(force=True).
            return (NumberParseException, (self.error_type, self._msg))

    # Shows as NumberParseException in reprs and tracebacks, as upstream.
    PatchedNumberParseException.__name__ = "NumberParseException"
    PatchedNumberParseException.__qualname__ = "NumberParseException"
    _raised = PatchedNumberParseException
