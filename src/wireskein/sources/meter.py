"""meter:NAME@PORT - a multimeter, bench supply or electronic load that gives a reading now and then by a serial port
(docs/devices.md §13): the lines of its definition (src/wireskein/decl/meters/, or the user's own) as analog, each in
its unit.

It has no Python implementation: it is the Rust driver's (wireskein_sources::meter, in wireskein._core), whether or not
WIRESKEIN_RUST is set.
"""

from __future__ import annotations

from . import Request, Result


def capture(target: str, req: Request) -> Result:
    from .. import _rust
    from .oep import _from_rust
    return _from_rust(*_rust.source_capture("meter:" + target, req))
