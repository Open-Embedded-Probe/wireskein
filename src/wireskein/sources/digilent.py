"""digilent:[SERIAL][?CH1=2.5&range=25] - an Analog Discovery, a Digital Discovery or an Analog Discovery Pro of
Digilent through WaveForms' library dwf, installed here (docs/devices.md §10): D0... as logic, CH1... as voltages.

It has no Python implementation: it is the Rust driver's (wireskein_sources::digilent, in wireskein._core), whether or
not WIRESKEIN_RUST is set.
"""

from __future__ import annotations

from . import Request, Result


def capture(target: str, req: Request) -> Result:
    from .. import _rust
    from .oep import _from_rust
    return _from_rust(*_rust.source_capture("digilent:" + target, req))
