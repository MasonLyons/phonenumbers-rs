"""Native `geocoder` submodule (drop-in for `phonenumbers.geocoder`)."""

from ._native import geocoder as _geocoder

description_for_number = _geocoder.description_for_number
description_for_valid_number = _geocoder.description_for_valid_number
country_name_for_number = _geocoder.country_name_for_number

__all__ = ['description_for_number', 'description_for_valid_number', 'country_name_for_number']
