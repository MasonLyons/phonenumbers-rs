"""Native `carrier` submodule (drop-in for `phonenumbers.carrier`)."""

from ._native import carrier as _carrier

name_for_number = _carrier.name_for_number
name_for_valid_number = _carrier.name_for_valid_number
safe_display_name = _carrier.safe_display_name

__all__ = ['name_for_number', 'name_for_valid_number', 'safe_display_name']
