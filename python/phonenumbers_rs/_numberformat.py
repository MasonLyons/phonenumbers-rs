"""``NumberFormat``, mirroring ``phonenumbers.phonemetadata.NumberFormat``.

Only used to pass user-defined formats to ``format_by_pattern``, which also
accepts upstream's own ``NumberFormat`` objects (it reads the attributes).
"""

from __future__ import annotations

# Only for annotations (strings here); importing typing at run time would
# add a few milliseconds to the package's import.
TYPE_CHECKING = False
if TYPE_CHECKING:
    from typing import Iterable, Optional


def _rpr(s: Optional[str]) -> str:
    """upstream ``util.rpr``: a repr that round-trips through ``u()``."""
    if s is None:
        return "None"
    seen_unicode = False
    out = []
    for c in s:
        n = ord(c)
        if 32 <= n < 127:
            out.append("\\" + c if c in "'\\" else c)
        else:
            seen_unicode = True
            out.append("\\u%04x" % n if n <= 0xFFFF else "\\U%08x" % n)
    result = "'" + "".join(out) + "'"
    return "u(" + result + ")" if seen_unicode else result


class NumberFormat:
    """How to format numbers whose national significant number matches
    ``pattern``. Immutable after construction, like upstream's."""

    __slots__ = (
        "pattern",
        "format",
        "leading_digits_pattern",
        "national_prefix_formatting_rule",
        "national_prefix_optional_when_formatting",
        "domestic_carrier_code_formatting_rule",
        "_mutable",
    )

    def __init__(
        self,
        pattern: Optional[str] = None,
        format: Optional[str] = None,
        leading_digits_pattern: Optional[Iterable[str]] = None,
        national_prefix_formatting_rule: Optional[str] = None,
        national_prefix_optional_when_formatting: Optional[bool] = None,
        domestic_carrier_code_formatting_rule: Optional[str] = None,
    ) -> None:
        object.__setattr__(self, "_mutable", True)
        self.pattern = pattern
        self.format = format
        self.leading_digits_pattern = (
            list(leading_digits_pattern) if leading_digits_pattern is not None else []
        )
        self.national_prefix_formatting_rule = national_prefix_formatting_rule
        self.national_prefix_optional_when_formatting = (
            bool(national_prefix_optional_when_formatting)
            if national_prefix_optional_when_formatting is not None
            else None
        )
        self.domestic_carrier_code_formatting_rule = domestic_carrier_code_formatting_rule
        self._mutable = False

    def __setattr__(self, name: str, value: object) -> None:
        if name != "_mutable" and not self._mutable:
            raise TypeError("Can't modify immutable instance")
        object.__setattr__(self, name, value)

    def __delattr__(self, name: str) -> None:
        if not self._mutable:
            raise TypeError("Can't modify immutable instance")
        object.__delattr__(self, name)

    def merge_from(self, other: "NumberFormat") -> None:
        """Merge information from another NumberFormat object into this one.

        Like upstream, this raises ``TypeError`` once it needs to change an
        attribute, since instances are immutable after construction.
        """
        if other.pattern is not None:
            self.pattern = other.pattern
        if other.format is not None:
            self.format = other.format
        self.leading_digits_pattern.extend(other.leading_digits_pattern)
        if other.national_prefix_formatting_rule is not None:
            self.national_prefix_formatting_rule = other.national_prefix_formatting_rule
        if other.national_prefix_optional_when_formatting is not None:
            self.national_prefix_optional_when_formatting = (
                other.national_prefix_optional_when_formatting
            )
        if other.domestic_carrier_code_formatting_rule is not None:
            self.domestic_carrier_code_formatting_rule = other.domestic_carrier_code_formatting_rule

    def __eq__(self, other: object) -> bool:
        if not isinstance(other, NumberFormat):
            return False
        return repr(self) == repr(other)

    def __ne__(self, other: object) -> bool:
        return not self.__eq__(other)

    __hash__ = None  # type: ignore[assignment]  # upstream defines __eq__ only

    def __repr__(self) -> str:
        result = "NumberFormat(pattern=%s, format=%s" % (_rpr(self.pattern), _rpr(self.format))
        if self.leading_digits_pattern:
            result += ", leading_digits_pattern=[%s]" % ", ".join(
                _rpr(ld) for ld in self.leading_digits_pattern
            )
        if self.national_prefix_formatting_rule is not None:
            result += ", national_prefix_formatting_rule=%s" % _rpr(
                self.national_prefix_formatting_rule
            )
        if self.national_prefix_optional_when_formatting is not None:
            result += ", national_prefix_optional_when_formatting=%s" % str(
                self.national_prefix_optional_when_formatting
            )
        if self.domestic_carrier_code_formatting_rule is not None:
            result += ", domestic_carrier_code_formatting_rule=%s" % _rpr(
                self.domestic_carrier_code_formatting_rule
            )
        return result + ")"

    __str__ = __repr__
