"""picoscope:[SERIAL][?A=2&coupling=ac&bits=12] - a PicoScope of the 2000, 3000, 4000A, 5000 or 6000E
series, through PicoSDK, the maker's library, installed here (docs/devices.md §9): its inputs A to H as voltages, and
D0 to D15 of an MSO.

It has no Python implementation: it is the Rust driver's (wireskein_sources::picoscope, in wireskein._core), whether or
not WIRESKEIN_RUST is set.
"""

from __future__ import annotations

from . import Request, Result


def capture(target: str, req: Request) -> Result:
    from .. import _rust
    from .oep import _from_rust
    return _from_rust(*_rust.source_capture("picoscope:" + target, req))
