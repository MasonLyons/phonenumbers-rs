"""phonenumbers-rs: zero-copy, SIMD-accelerated drop-in for ``phonenumbers``.

The heavy lifting happens in the compiled Rust extension module
``phonenumbers_rs._native`` (built from the ``pn-py`` crate with maturin,
``abi3-py310``).  This Python package re-exports the complete
``phonenumbers``-compatible surface from the native module and adds the
``patch()`` drop-in monkey-patcher.
"""

from __future__ import annotations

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


# Upstream spells this one out in full.
convert_alpha_characters_in_number = convert_alpha_chars_in_number  # noqa: F405


def patch(force: bool = False) -> None:
    """Install ``phonenumbers_rs`` as a replacement for ``phonenumbers``.

    If ``phonenumbers`` has not been imported yet, a ``MetaPathFinder`` is
    registered so that any later ``import phonenumbers`` resolves to
    ``phonenumbers_rs``. If the pure-Python package is already imported this
    raises ``RuntimeError`` unless ``force=True``, in which case its public
    attributes and submodules are replaced in place.

    Only the API that phonenumbers_rs implements is available afterwards; see
    the README for what is not supported yet (e.g. ``shortnumberinfo``).
    """
    from ._patch import apply_patch

    apply_patch(force=force)


__all__ = [*_native_all, "convert_alpha_characters_in_number", "patch", "__version__"]
