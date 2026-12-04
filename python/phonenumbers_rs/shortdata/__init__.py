"""Drop-in for ``phonenumbers.shortdata``: the short-number metadata, by
region.

``region_XX`` submodules (``from phonenumbers_rs.shortdata.region_GB import
PHONE_METADATA_GB``) are created on import from the compiled metadata; see
``phonenumbers_rs.phonemetadata``.
"""

from .. import _datamodules
from ..phonemetadata import _AVAILABLE_SHORT_REGION_CODES as _AVAILABLE_REGION_CODES
from ..phonemetadata import PhoneMetadata, _load_short_region as _load_region

_datamodules.install()
