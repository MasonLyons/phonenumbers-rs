"""Drop-in for ``phonenumbers.data``: the main metadata, by region.

``region_XX`` submodules (``from phonenumbers_rs.data.region_GB import
PHONE_METADATA_GB``) and ``alt_format_NN`` submodules are created on import
from the compiled metadata; see ``phonenumbers_rs.phonemetadata``.
"""

from .. import _datamodules, _native
from .._native import COUNTRY_CODE_TO_REGION_CODE as _COUNTRY_CODE_TO_REGION_CODE
from ..phonemetadata import (
    _AVAILABLE_NONGEO_COUNTRY_CODES,
    _AVAILABLE_REGION_CODES,
    PhoneMetadata,
    _alt_formats,
    _load_region,
)

_ALT_NUMBER_FORMATS = {}
for _cc in _native._alt_format_country_codes():
    _ALT_NUMBER_FORMATS[_cc] = globals()["PHONE_ALT_FORMAT_%d" % _cc] = _alt_formats(_cc)
del _cc

_datamodules.install()
