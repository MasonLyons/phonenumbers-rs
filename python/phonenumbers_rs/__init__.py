"""phonenumbers-rs: zero-copy, SIMD-accelerated drop-in for ``phonenumbers``.

The heavy lifting happens in the compiled Rust extension module
``phonenumbers_rs._native`` (built from the ``pn-py`` crate with maturin,
``abi3-py310``).  This Python package re-exports the complete
``phonenumbers``-compatible surface from the native module and adds the
``patch()`` drop-in monkey-patcher.
"""

from __future__ import annotations

import sys as _sys

try:
    from ._native import *  # noqa: F401,F403
    from ._native import __all__ as _native_all
except ImportError as exc:  # pragma: no cover - native module must be built
    raise ImportError(
        "phonenumbers_rs: the native extension module is not available. "
        "Build/install the package with `maturin develop --release` or install "
        "a prebuilt wheel."
    ) from exc

# Set from Cargo.toml (workspace.package.version) when the extension is built.
from ._native import __version__  # noqa: E402


from . import shortnumberinfo  # noqa: E402,F401
from ._numberformat import NumberFormat  # noqa: E402

# Upstream spells this one out in full.
convert_alpha_characters_in_number = convert_alpha_chars_in_number  # noqa: F405

TYPE_CHECKING = False
if TYPE_CHECKING:
    import re

    NON_DIGITS_PATTERN: re.Pattern[str]


def _non_digits_pattern() -> object:
    # NON_DIGITS_PATTERN splits a formatted number into its digit groups
    # (upstream's `length_of_national_destination_code` uses it; it is
    # public there). Compiled on first use: importing `re` would more than
    # double the package's import time.
    import re

    return re.compile("(?:\\D+)")


def _from_phonemetadata(name: str) -> object:
    from . import phonemetadata

    return getattr(phonemetadata, name)


def _submodule(name: str) -> object:
    import importlib

    return importlib.import_module(f"{__name__}.{name}")


class _Lazy:
    """A module attribute loaded on first access, then stored in the
    module's ``__dict__``, where later lookups find it first (this is a
    non-data descriptor). Importing a submodule stores it there too."""

    def __init__(self, load):  # type: ignore[no-untyped-def]
        self._load = load

    def __set_name__(self, owner: type, name: str) -> None:
        self._name = name

    def __get__(self, module: object, owner: object = None) -> object:
        if module is None:
            return self
        value = self._load(self._name)
        module.__dict__[self._name] = value  # type: ignore[attr-defined]
        return value


# Lazy attributes are descriptors on a `ModuleType` subclass rather than a
# module-level `__getattr__`: CPython doesn't specialize attribute lookups
# on a module whose namespace has `__getattr__`, so every
# `phonenumbers_rs.parse(...)` style call paid for the generic lookup
# (about 25 ns on 3.14).
from types import ModuleType as _ModuleType  # noqa: E402


class _LazyModule(_ModuleType):
    NON_DIGITS_PATTERN = _Lazy(lambda name: _non_digits_pattern())
    # The metadata objects and raw data modules are loaded on first use, to
    # keep them out of the package's import time.
    PhoneMetadata = _Lazy(_from_phonemetadata)
    PhoneNumberDesc = _Lazy(_from_phonemetadata)
    phonemetadata = _Lazy(_submodule)
    data = _Lazy(_submodule)
    shortdata = _Lazy(_submodule)


_sys.modules[__name__].__class__ = _LazyModule
del _ModuleType


def enable_pattern_cache() -> None:
    """No-op, for compatibility: phonenumbers_rs always caches its compiled
    patterns."""


def patch(force: bool = False) -> None:
    """Install ``phonenumbers_rs`` as a replacement for ``phonenumbers``.

    If ``phonenumbers`` has not been imported yet, a ``MetaPathFinder`` is
    registered so that any later ``import phonenumbers`` resolves to
    ``phonenumbers_rs``. If the pure-Python package is already imported this
    raises ``RuntimeError`` unless ``force=True``, in which case its public
    attributes and submodules are replaced in place.

    Only the API that phonenumbers_rs implements is available afterwards.
    """
    from ._patch import apply_patch

    apply_patch(force=force)


__all__ = [
    *_native_all,
    "convert_alpha_characters_in_number",
    "NumberFormat",
    "PhoneNumberDesc",
    "PhoneMetadata",
    "NON_DIGITS_PATTERN",
    "enable_pattern_cache",
    "patch",
    "__version__",
]
