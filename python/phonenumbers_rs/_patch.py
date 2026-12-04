"""Drop-in monkey-patching of the upstream ``phonenumbers`` package.

See :func:`apply_patch`.  Two strategies are combined:

1. If ``phonenumbers`` is already in ``sys.modules``, every public attribute
   and submodule that we implement natively is replaced in place (and our
   submodules such as ``phonenumbers.geocoder`` are aliased so that
   ``import phonenumbers.geocoder`` keeps working).
2. If it is not yet imported, a :class:`importlib.abc.MetaPathFinder` is
   installed that resolves ``phonenumbers`` (and its submodules) to
   ``phonenumbers_rs``.
"""

from __future__ import annotations

import importlib
import sys
from importlib.abc import Loader, MetaPathFinder
from importlib.machinery import ModuleSpec
from types import ModuleType
from typing import Iterable, Optional, Sequence

import phonenumbers_rs
from phonenumbers_rs import _errors

_PHONENUMBERS = "phonenumbers"
_RS = "phonenumbers_rs"

# Submodules that phonenumbers_rs provides as real modules.
_SUBMODULES: tuple[str, ...] = (
    "geocoder",
    "carrier",
    "timezone",
    "shortnumberinfo",
)

# Metadata modules, which phonenumbers_rs also provides. Their submodules
# (``data.region_GB``) resolve to ours too. They are left as upstream's when
# patching an already-imported phonenumbers: upstream's own code holds on to
# its PhoneMetadata class and registries.
_METADATA_MODULES: tuple[str, ...] = ("phonemetadata", "data", "shortdata")
_METADATA_PACKAGES: tuple[str, ...] = ("data", "shortdata")

# Upstream implementation modules whose public names are all re-exported at
# the package top level; ``from phonenumbers.phonenumberutil import parse``
# resolves against phonenumbers_rs itself.
_ROOT_ALIASES: tuple[str, ...] = (
    "phonenumberutil",
    "phonenumber",
    "asyoutypeformatter",
    "phonenumbermatcher",
)


# Names left as upstream's when patching an already-imported phonenumbers.
_KEEP_UPSTREAM: frozenset[str] = frozenset({"NumberFormat", "PhoneNumberDesc", "PhoneMetadata"})


def _target_for(fullname: str) -> Optional[str]:
    """phonenumbers_rs module that should back ``fullname``, if any."""
    if fullname == _PHONENUMBERS:
        return _RS
    sub = fullname[len(_PHONENUMBERS) + 1 :]
    if sub in _SUBMODULES or sub.partition(".")[0] in _METADATA_MODULES:
        return f"{_RS}.{sub}"
    if sub in _ROOT_ALIASES:
        return _RS
    return None


class _RsFinder(MetaPathFinder):
    """Resolve ``phonenumbers`` and supported submodules to ``phonenumbers_rs``."""

    def find_spec(
        self,
        fullname: str,
        path: Optional[Sequence[str]] = None,
        target: Optional[ModuleType] = None,
    ) -> Optional[ModuleSpec]:
        if fullname != _PHONENUMBERS and not fullname.startswith(_PHONENUMBERS + "."):
            return None
        rs_name = _target_for(fullname)
        if rs_name is None:
            # Not provided by phonenumbers_rs (e.g. phonenumbers.util): fail
            # loudly rather than silently mixing in the pure-Python package.
            raise ModuleNotFoundError(
                f"{fullname} is not provided by phonenumbers_rs", name=fullname
            )
        sub = fullname[len(_PHONENUMBERS) + 1 :]
        return ModuleSpec(
            fullname,
            _RsLoader(rs_name),
            is_package=(fullname == _PHONENUMBERS or sub in _METADATA_PACKAGES),
        )


class _RsLoader(Loader):
    def __init__(self, rs_name: str) -> None:
        self._rs_name = rs_name

    def create_module(self, spec: ModuleSpec) -> ModuleType:
        # Return the already-initialised phonenumbers_rs module object; the
        # import system registers it under the phonenumbers name. Its own
        # __name__/__spec__ are left untouched.
        return importlib.import_module(self._rs_name)

    def exec_module(self, module: ModuleType) -> None:
        # Already executed by import_module in create_module.
        return None


def _copy_attributes(dst: ModuleType, src: ModuleType, names: Iterable[str]) -> None:
    for name in names:
        if hasattr(src, name):
            setattr(dst, name, getattr(src, name))


def apply_patch(force: bool = False) -> None:
    """Make ``import phonenumbers`` use ``phonenumbers_rs``.

    Safe to call more than once.  Raises ``RuntimeError`` if a *real*
    ``phonenumbers`` implementation is already imported and ``force`` is not
    set, to avoid silently mixing two implementations mid-process.
    """
    existing = sys.modules.get(_PHONENUMBERS)
    if existing is phonenumbers_rs:
        return  # already patched via the import hook
    if existing is not None and getattr(existing, "_phonenumbers_rs_patched", False):
        return  # already patched in place
    if existing is not None and not force:
        raise RuntimeError(
            "phonenumbers is already imported with the pure-Python "
            "implementation; call patch(force=True) to override anyway."
        )
    if existing is None:
        if not any(isinstance(f, _RsFinder) for f in sys.meta_path):
            sys.meta_path.insert(0, _RsFinder())
        return

    # Already-imported module: replace attributes in place.
    upstream_exc = getattr(existing, "NumberParseException", None)
    if isinstance(upstream_exc, type) and issubclass(upstream_exc, BaseException):
        _errors.use_upstream_base(upstream_exc)
    # Upstream's metadata modules stay in use (see _METADATA_MODULES), and
    # build upstream NumberFormat objects; keep those classes so isinstance
    # checks on them still hold. format_by_pattern accepts either.
    names = [n for n in _public_names(phonenumbers_rs) if n not in _KEEP_UPSTREAM]
    _copy_attributes(existing, phonenumbers_rs, names)
    # Upstream's implementation modules keep their own references (code may
    # call phonenumbers.phonenumberutil.parse): replace the names they
    # already define, and nothing else.
    for sub in _ROOT_ALIASES:
        mod = sys.modules.get(f"{_PHONENUMBERS}.{sub}")
        if mod is not None:
            _copy_attributes(mod, phonenumbers_rs, [n for n in names if hasattr(mod, n)])
    for sub in _SUBMODULES:
        mod = importlib.import_module(f"{_RS}.{sub}")
        sys.modules[f"{_PHONENUMBERS}.{sub}"] = mod
        setattr(existing, sub, mod)
    existing._phonenumbers_rs_patched = True  # type: ignore[attr-defined]


def _public_names(module: ModuleType) -> list[str]:
    names: list[str] = list(getattr(module, "__all__", []))
    if not names:
        names = [n for n in dir(module) if not n.startswith("_")]
    return names
