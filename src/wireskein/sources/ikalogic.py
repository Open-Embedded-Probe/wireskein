"""ikalogic:[SERIAL][?at=HOST:PORT] - a logic analyzer of Ikalogic (SP209, SP259, SP1000G, SQ) through the server of
ScanaStudio 6, running here (docs/devices.md §11): CH1... as logic.

It has no Python implementation: it is the Rust driver's (wireskein_sources::ikalogic, in wireskein._core), whether or
not WIRESKEIN_RUST is set.
"""

from __future__ import annotations

from . import Request, Result


def capture(target: str, req: Request) -> Result:
    from .. import _rust
    from .oep import _from_rust
    return _from_rust(*_rust.source_capture("ikalogic:" + target, req))
