"""``PhoneMetadata``, ``PhoneNumberDesc`` and ``NumberFormat``, matching
``phonenumbers.phonemetadata``.

Upstream builds these objects from its generated ``data/region_XX.py``
modules. Here they are built from the metadata compiled into the native
module, the first time each region is asked for, and are then cached exactly
as upstream caches them: ``PhoneMetadata.metadata_for_region("GB")`` returns
the same object every time, and the ``register_*_loader`` hooks and
``load_all`` behave as upstream's.

The objects are for reading. phonenumbers_rs never consults them: parsing,
formatting and validation use the compiled metadata, so changing or
registering ``PhoneMetadata`` objects does not change any results.
"""

# Ported from python-phonenumbers' phonemetadata.py,
# Copyright (C) 2010-2011 The Libphonenumber Authors, Apache License 2.0.

from __future__ import annotations

import threading

from . import _native
from ._numberformat import NumberFormat, _rpr

TYPE_CHECKING = False
if TYPE_CHECKING:
    from typing import Callable, Optional, Sequence

REGION_CODE_FOR_NON_GEO_ENTITY = "001"

__all__ = [
    "REGION_CODE_FOR_NON_GEO_ENTITY",
    "NumberFormat",
    "PhoneNumberDesc",
    "PhoneMetadata",
]


class _ImmutableMixin:
    """upstream ``util.ImmutableMixin``: attributes can only be set while
    ``_mutable`` is true (that is, during ``__init__``)."""

    _mutable = False

    def __setattr__(self, name: str, value: object) -> None:
        if self._mutable or name == "_mutable":
            object.__setattr__(self, name, value)
        else:
            raise TypeError("Can't modify immutable instance")

    def __delattr__(self, name: str) -> None:
        if self._mutable:
            object.__delattr__(self, name)
        else:
            raise TypeError("Can't modify immutable instance")


class PhoneNumberDesc(_ImmutableMixin):
    """Class representing the description of a set of phone numbers."""

    national_number_pattern: Optional[str]
    example_number: Optional[str]
    possible_length: Sequence[int]
    possible_length_local_only: Sequence[int]

    def __init__(
        self,
        national_number_pattern: Optional[str] = None,
        example_number: Optional[str] = None,
        possible_length: Optional[Sequence[int]] = None,
        possible_length_local_only: Optional[Sequence[int]] = None,
    ) -> None:
        old_mutable = self._mutable
        self._mutable = True
        try:
            self.national_number_pattern = national_number_pattern
            self.example_number = example_number
            if possible_length is None:
                possible_length = ()
            self.possible_length = possible_length
            if possible_length_local_only is None:
                possible_length_local_only = ()
            self.possible_length_local_only = possible_length_local_only
        finally:
            self._mutable = old_mutable

    def merge_from(self, other: PhoneNumberDesc) -> None:
        """Merge information from another PhoneNumberDesc object into this one.

        Like upstream, this raises ``TypeError`` once it needs to change an
        attribute, since instances are immutable after construction.
        """
        if other.national_number_pattern is not None:
            self.national_number_pattern = other.national_number_pattern
        if other.example_number is not None:
            self.example_number = other.example_number

    def __eq__(self, other: object) -> bool:
        if not isinstance(other, PhoneNumberDesc):
            return False
        return repr(self) == repr(other)

    def __ne__(self, other: object) -> bool:
        return not self.__eq__(other)

    __hash__ = None  # type: ignore[assignment]  # upstream defines __eq__ only

    def __repr__(self) -> str:
        result = "PhoneNumberDesc("
        sep = ""
        if self.national_number_pattern is not None:
            result += "%snational_number_pattern=%s" % (sep, _rpr(self.national_number_pattern))
            sep = ", "
        if self.example_number is not None:
            result += "%sexample_number=%s" % (sep, _rpr(self.example_number))
            sep = ", "
        if self.possible_length:
            result += "%spossible_length=%s" % (sep, tuple(self.possible_length))
            sep = ", "
        if self.possible_length_local_only:
            result += "%spossible_length_local_only=%s" % (
                sep,
                tuple(self.possible_length_local_only),
            )
        return result + ")"

    __str__ = __repr__


def _same_pattern(left: Optional[PhoneNumberDesc], right: Optional[PhoneNumberDesc]) -> bool:
    if left is None and right is None:
        return True
    if left is None or right is None:
        return False
    return left.national_number_pattern == right.national_number_pattern


_DESC_FIELDS = (
    "general_desc",
    "fixed_line",
    "mobile",
    "toll_free",
    "premium_rate",
    "shared_cost",
    "personal_number",
    "voip",
    "pager",
    "uan",
    "emergency",
    "voicemail",
    "short_code",
    "standard_rate",
    "carrier_specific",
    "sms_services",
    "no_international_dialling",
)


class PhoneMetadata(_ImmutableMixin):
    """Class representing metadata for international telephone numbers for a region.

    Like upstream's, this API is considered libphonenumber-internal and may
    change with upstream.
    """

    # Lock that protects the *_available fields while they are being modified.
    _metadata_lock = threading.Lock()
    # region code => loader function, or None once loaded.
    _region_available: dict[str, Optional[Callable[[str], None]]] = {}
    _short_region_available: dict[str, Optional[Callable[[str], None]]] = {}
    # non-geographical calling code => loader function, or None once loaded.
    _country_code_available: dict[int, Optional[Callable[[int], None]]] = {}

    _region_metadata: dict[str, PhoneMetadata] = {}
    _short_region_metadata: dict[str, PhoneMetadata] = {}
    _country_code_metadata: dict[int, PhoneMetadata] = {}

    general_desc: Optional[PhoneNumberDesc]
    fixed_line: Optional[PhoneNumberDesc]
    mobile: Optional[PhoneNumberDesc]
    toll_free: Optional[PhoneNumberDesc]
    premium_rate: Optional[PhoneNumberDesc]
    shared_cost: Optional[PhoneNumberDesc]
    personal_number: Optional[PhoneNumberDesc]
    voip: Optional[PhoneNumberDesc]
    pager: Optional[PhoneNumberDesc]
    uan: Optional[PhoneNumberDesc]
    emergency: Optional[PhoneNumberDesc]
    voicemail: Optional[PhoneNumberDesc]
    short_code: Optional[PhoneNumberDesc]
    standard_rate: Optional[PhoneNumberDesc]
    carrier_specific: Optional[PhoneNumberDesc]
    sms_services: Optional[PhoneNumberDesc]
    no_international_dialling: Optional[PhoneNumberDesc]
    id: str
    country_code: Optional[int]
    international_prefix: Optional[str]
    preferred_international_prefix: Optional[str]
    national_prefix: Optional[str]
    preferred_extn_prefix: Optional[str]
    national_prefix_for_parsing: Optional[str]
    national_prefix_transform_rule: Optional[str]
    same_mobile_and_fixed_line_pattern: bool
    number_format: list[NumberFormat]
    intl_number_format: list[NumberFormat]
    main_country_for_code: bool
    leading_digits: Optional[str]
    leading_zero_possible: bool
    mobile_number_portable_region: bool
    short_data: bool

    @classmethod
    def metadata_for_region(
        kls, region_code: str, default: Optional[PhoneMetadata] = None
    ) -> Optional[PhoneMetadata]:
        loader = kls._region_available.get(region_code, None)
        if loader is not None:
            # Available but not loaded yet.
            with kls._metadata_lock:
                loader(region_code)
                kls._region_available[region_code] = None
        return kls._region_metadata.get(region_code, default)

    @classmethod
    def short_metadata_for_region(
        kls, region_code: str, default: Optional[PhoneMetadata] = None
    ) -> Optional[PhoneMetadata]:
        loader = kls._short_region_available.get(region_code, None)
        if loader is not None:
            with kls._metadata_lock:
                loader(region_code)
                kls._short_region_available[region_code] = None
        return kls._short_region_metadata.get(region_code, default)

    @classmethod
    def metadata_for_nongeo_region(
        kls, country_code: int, default: Optional[PhoneMetadata] = None
    ) -> Optional[PhoneMetadata]:
        loader = kls._country_code_available.get(country_code, None)
        if loader is not None:
            with kls._metadata_lock:
                loader(country_code)
                kls._country_code_available[country_code] = None
        return kls._country_code_metadata.get(country_code, default)

    @classmethod
    def metadata_for_region_or_calling_code(
        kls, country_calling_code: int, region_code: str
    ) -> Optional[PhoneMetadata]:
        if region_code == REGION_CODE_FOR_NON_GEO_ENTITY:
            return kls.metadata_for_nongeo_region(country_calling_code, None)
        return kls.metadata_for_region(region_code, None)

    @classmethod
    def register_region_loader(kls, region_code: str, loader: Callable[[str], None]) -> None:
        kls._region_available[region_code] = loader

    @classmethod
    def register_short_region_loader(
        kls, region_code: str, loader: Callable[[str], None]
    ) -> None:
        kls._short_region_available[region_code] = loader

    @classmethod
    def register_nongeo_region_loader(
        kls, country_code: int, loader: Callable[[int], None]
    ) -> None:
        kls._country_code_available[country_code] = loader

    @classmethod
    def load_all(kls) -> None:
        """Force immediate load of all metadata"""
        for region_code, region_loader in list(kls._region_available.items()):
            if region_loader is not None:
                region_loader(region_code)
                kls._region_available[region_code] = None
        for country_code, cc_loader in list(kls._country_code_available.items()):
            if cc_loader is not None:
                cc_loader(country_code)
                kls._country_code_available[country_code] = None

    def __init__(
        self,
        id: str,
        general_desc: Optional[PhoneNumberDesc] = None,
        fixed_line: Optional[PhoneNumberDesc] = None,
        mobile: Optional[PhoneNumberDesc] = None,
        toll_free: Optional[PhoneNumberDesc] = None,
        premium_rate: Optional[PhoneNumberDesc] = None,
        shared_cost: Optional[PhoneNumberDesc] = None,
        personal_number: Optional[PhoneNumberDesc] = None,
        voip: Optional[PhoneNumberDesc] = None,
        pager: Optional[PhoneNumberDesc] = None,
        uan: Optional[PhoneNumberDesc] = None,
        emergency: Optional[PhoneNumberDesc] = None,
        voicemail: Optional[PhoneNumberDesc] = None,
        short_code: Optional[PhoneNumberDesc] = None,
        standard_rate: Optional[PhoneNumberDesc] = None,
        carrier_specific: Optional[PhoneNumberDesc] = None,
        sms_services: Optional[PhoneNumberDesc] = None,
        no_international_dialling: Optional[PhoneNumberDesc] = None,
        country_code: Optional[int] = None,
        international_prefix: Optional[str] = None,
        preferred_international_prefix: Optional[str] = None,
        national_prefix: Optional[str] = None,
        preferred_extn_prefix: Optional[str] = None,
        national_prefix_for_parsing: Optional[str] = None,
        national_prefix_transform_rule: Optional[str] = None,
        number_format: Optional[list[NumberFormat]] = None,
        intl_number_format: Optional[list[NumberFormat]] = None,
        main_country_for_code: bool = False,
        leading_digits: Optional[str] = None,
        leading_zero_possible: bool = False,
        mobile_number_portable_region: bool = False,
        short_data: bool = False,
        register: bool = True,
    ) -> None:
        old_mutable = self._mutable
        self._mutable = True
        try:
            self.general_desc = general_desc
            self.fixed_line = fixed_line
            self.mobile = mobile
            self.toll_free = toll_free
            self.premium_rate = premium_rate
            self.shared_cost = shared_cost
            self.personal_number = personal_number
            self.voip = voip
            self.pager = pager
            self.uan = uan
            self.emergency = emergency
            self.voicemail = voicemail
            self.short_code = short_code
            self.standard_rate = standard_rate
            self.carrier_specific = carrier_specific
            self.sms_services = sms_services
            self.no_international_dialling = no_international_dialling
            self.id = id
            self.country_code = country_code
            self.international_prefix = international_prefix
            self.preferred_international_prefix = preferred_international_prefix
            self.national_prefix = national_prefix
            self.preferred_extn_prefix = preferred_extn_prefix
            self.national_prefix_for_parsing = national_prefix_for_parsing
            self.national_prefix_transform_rule = national_prefix_transform_rule
            self.same_mobile_and_fixed_line_pattern = _same_pattern(self.mobile, self.fixed_line)
            self.number_format = number_format if number_format is not None else []
            self.intl_number_format = intl_number_format if intl_number_format is not None else []
            self.main_country_for_code = bool(main_country_for_code)
            self.leading_digits = leading_digits
            self.leading_zero_possible = bool(leading_zero_possible)
            self.mobile_number_portable_region = mobile_number_portable_region
            self.short_data = short_data
            if register:
                self._register()
        finally:
            self._mutable = old_mutable

    def _register(self) -> None:
        """Add this instance to the class-wide map it belongs in."""
        if self.id == REGION_CODE_FOR_NON_GEO_ENTITY:
            registry, key, what = PhoneMetadata._country_code_metadata, self.country_code, "non-geo "
        elif self.short_data:
            registry, key, what = PhoneMetadata._short_region_metadata, self.id, "short "
        else:
            registry, key, what = PhoneMetadata._region_metadata, self.id, ""
        if key in registry:
            if self != registry[key]:
                raise Exception(
                    "Duplicate %sPhoneMetadata for %s (from %s:%s)"
                    % (what, key, self.id, self.country_code)
                )
        else:
            registry[key] = self  # type: ignore[index]

    def __eq__(self, other: object) -> bool:
        if not isinstance(other, PhoneMetadata):
            return False
        return repr(self) == repr(other)

    def __ne__(self, other: object) -> bool:
        return not self.__eq__(other)

    __hash__ = None  # type: ignore[assignment]  # upstream defines __eq__ only

    def __repr__(self) -> str:
        result = "PhoneMetadata(id='%s', country_code=%r, international_prefix=%s" % (
            self.id,
            self.country_code,
            _rpr(self.international_prefix),
        )
        result += ",\n    general_desc=%s" % self.general_desc
        for name in _DESC_FIELDS[1:]:
            desc = getattr(self, name)
            if desc is not None:
                result += ",\n    %s=%s" % (name, desc)
        for name in (
            "preferred_international_prefix",
            "national_prefix",
            "preferred_extn_prefix",
            "national_prefix_for_parsing",
            "national_prefix_transform_rule",
        ):
            value = getattr(self, name)
            if value is not None:
                result += ",\n    %s=%s" % (name, _rpr(value))
        if self.number_format:
            result += ",\n    number_format=[%s]" % ",\n        ".join(map(str, self.number_format))
        if self.intl_number_format:
            result += ",\n    intl_number_format=[%s]" % ",\n        ".join(
                map(str, self.intl_number_format)
            )
        if self.main_country_for_code:
            result += ",\n    main_country_for_code=True"
        if self.leading_digits is not None:
            result += ",\n    leading_digits='%s'" % self.leading_digits
        if self.leading_zero_possible:
            result += ",\n    leading_zero_possible=True"
        if self.mobile_number_portable_region:
            result += ",\n    mobile_number_portable_region=True"
        if self.short_data:
            result += ",\n    short_data=True"
        return result + ")"

    __str__ = __repr__


# ---------------------------------------------------------------------------
# Building objects from the compiled metadata
# ---------------------------------------------------------------------------

_KIND_REGION, _KIND_SHORT, _KIND_NONGEO = 0, 1, 2


def _formats(raw: list[tuple]) -> list[NumberFormat]:
    return [NumberFormat(*f) for f in raw]


def _build(kind: int, key: str) -> Optional[PhoneMetadata]:
    """Construct (and register) the metadata the native module has for
    ``key``, or return None if it has none."""
    kw = _native._metadata_kwargs(kind, key)
    if kw is None:
        return None
    for name in _DESC_FIELDS:
        if name in kw:
            kw[name] = PhoneNumberDesc(*kw[name])
    kw["number_format"] = _formats(kw["number_format"])
    kw["intl_number_format"] = _formats(kw["intl_number_format"])
    return PhoneMetadata(**kw)


def _load_region(code: object) -> None:
    """Loader registered for every region and non-geographical calling
    code, like upstream's ``data._load_region``."""
    if isinstance(code, int):
        _build(_KIND_NONGEO, str(code))
    else:
        _build(_KIND_REGION, code)  # type: ignore[arg-type]


def _load_short_region(code: str) -> None:
    _build(_KIND_SHORT, code)


def _alt_formats(country_code: int) -> list[NumberFormat]:
    return _formats(_native._alt_formats(country_code))


_AVAILABLE_REGION_CODES: list[str] = sorted(_native.SUPPORTED_REGIONS)
_AVAILABLE_NONGEO_COUNTRY_CODES: list[int] = sorted(_native.COUNTRY_CODES_FOR_NON_GEO_REGIONS)
_AVAILABLE_SHORT_REGION_CODES: list[str] = list(_native.SUPPORTED_SHORT_REGIONS)

for _region_code in _AVAILABLE_REGION_CODES:
    PhoneMetadata.register_region_loader(_region_code, _load_region)
for _country_code in _AVAILABLE_NONGEO_COUNTRY_CODES:
    PhoneMetadata.register_nongeo_region_loader(_country_code, _load_region)
for _region_code in _AVAILABLE_SHORT_REGION_CODES:
    PhoneMetadata.register_short_region_loader(_region_code, _load_short_region)
del _region_code, _country_code
