"""Native `timezone` submodule (drop-in for `phonenumbers.timezone`)."""

from ._native import timezone as _timezone

time_zones_for_number = _timezone.time_zones_for_number
time_zones_for_geographical_number = _timezone.time_zones_for_geographical_number

__all__ = ['time_zones_for_number', 'time_zones_for_geographical_number']
