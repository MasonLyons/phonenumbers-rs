"""Import support for the generated-module names of upstream's ``data`` and
``shortdata`` packages.

Upstream ships one module per region (``phonenumbers.data.region_GB``
defining ``PHONE_METADATA_GB``) and per alternate-format calling code
(``phonenumbers.data.alt_format_44`` defining ``PHONE_ALT_FORMAT_44``).
phonenumbers_rs creates those modules on import instead, from the compiled
metadata, so the list of them always matches the data.
"""

from __future__ import annotations

import sys
from importlib.abc import Loader, MetaPathFinder
from importlib.machinery import ModuleSpec
from types import ModuleType

from . import phonemetadata as _pm

TYPE_CHECKING = False
if TYPE_CHECKING:
    from typing import Optional, Sequence

_DATA = "phonenumbers_rs.data"
_SHORTDATA = "phonenumbers_rs.shortdata"


def _contents(package: str, name: str) -> Optional[dict[str, object]]:
    """Attributes of the generated module ``package.name``, or None if
    upstream has no such module."""
    if name.startswith("region_"):
        code = name[len("region_") :]
        if package == _SHORTDATA:
            if code not in _pm.PhoneMetadata._short_region_available:
                return None
            metadata = _pm.PhoneMetadata.short_metadata_for_region(code)
        elif code.isdigit() and str(int(code)) == code:
            if int(code) not in _pm.PhoneMetadata._country_code_available:
                return None
            metadata = _pm.PhoneMetadata.metadata_for_nongeo_region(int(code))
        else:
            if code not in _pm.PhoneMetadata._region_available:
                return None
            metadata = _pm.PhoneMetadata.metadata_for_region(code)
        if metadata is None:
            return None
        return {
            "NumberFormat": _pm.NumberFormat,
            "PhoneNumberDesc": _pm.PhoneNumberDesc,
            "PhoneMetadata": _pm.PhoneMetadata,
            "PHONE_METADATA_%s" % code: metadata,
        }
    if package == _DATA and name.startswith("alt_format_"):
        data = sys.modules[_DATA]
        code = name[len("alt_format_") :]
        formats = getattr(data, "PHONE_ALT_FORMAT_%s" % code, None)
        if formats is None:
            return None
        return {"NumberFormat": _pm.NumberFormat, "PHONE_ALT_FORMAT_%s" % code: formats}
    return None


class _DataLoader(Loader):
    def __init__(self, contents: dict[str, object]) -> None:
        self._contents = contents

    def create_module(self, spec: ModuleSpec) -> Optional[ModuleType]:
        return None  # default module creation

    def exec_module(self, module: ModuleType) -> None:
        module.__dict__.update(self._contents)


class _DataFinder(MetaPathFinder):
    def find_spec(
        self,
        fullname: str,
        path: Optional[Sequence[str]] = None,
        target: Optional[ModuleType] = None,
    ) -> Optional[ModuleSpec]:
        package, _, name = fullname.rpartition(".")
        if package not in (_DATA, _SHORTDATA):
            return None
        contents = _contents(package, name)
        if contents is None:
            return None
        return ModuleSpec(fullname, _DataLoader(contents))


def install() -> None:
    if not any(isinstance(f, _DataFinder) for f in sys.meta_path):
        sys.meta_path.append(_DataFinder())
