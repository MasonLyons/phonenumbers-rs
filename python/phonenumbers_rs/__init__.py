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

__version__ = "0.1.0"


def patch() -> None:
    """Install ``phonenumbers_rs`` as a drop-in replacement for ``phonenumbers``.

    If ``phonenumbers`` is already imported, its public attributes and
    submodules are replaced with the native implementations in place.  If it
    has not been imported yet, a ``MetaPathFinder`` is registered so that any
    later ``import phonenumbers`` resolves to ``phonenumbers_rs``.
    """
    from ._patch import apply_patch

    apply_patch()


__all__ = [*_native_all, "patch", "__version__"]
