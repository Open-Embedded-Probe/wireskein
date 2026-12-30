"""scope:HOST[:PORT][?read=held], scope:usb[:SERIAL] - an oscilloscope on the network or on USB (docs/devices.md §8
has the makers): one acquisition with the scope's own settings and trigger, read out of its memory; read=held: what it holds already. The
lines are CH1, ... and, on one with logic lines, D0, ...

It has no Python implementation: it is the Rust driver's (wireskein_sources::scope, in wireskein._core), whether or not
WIRESKEIN_RUST is set.
"""

from __future__ import annotations

from . import Request, Result


def capture(target: str, req: Request) -> Result:
    from .. import _rust
    from .oep import _from_rust
    return _from_rust(*_rust.source_capture("scope:" + target, req))
