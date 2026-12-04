"""Native ``shortnumberinfo`` submodule (drop-in for ``phonenumbers.shortnumberinfo``).

Emergency numbers, short codes and their expected cost. Everything here is
also available from the ``phonenumbers_rs`` package itself, as upstream.
"""

from ._native import (
    SUPPORTED_SHORT_REGIONS,
    ShortNumberCost,
    connects_to_emergency_number,
    expected_cost,
    expected_cost_for_region,
    is_carrier_specific,
    is_carrier_specific_for_region,
    is_emergency_number,
    is_possible_short_number,
    is_possible_short_number_for_region,
    is_sms_service_for_region,
    is_valid_short_number,
    is_valid_short_number_for_region,
)

__all__ = [
    "SUPPORTED_SHORT_REGIONS",
    "ShortNumberCost",
    "is_possible_short_number_for_region",
    "is_possible_short_number",
    "is_valid_short_number_for_region",
    "is_valid_short_number",
    "expected_cost_for_region",
    "expected_cost",
    "connects_to_emergency_number",
    "is_emergency_number",
    "is_carrier_specific",
    "is_carrier_specific_for_region",
    "is_sms_service_for_region",
]
