"""ppk2:[SERIAL|PORT] - a Nordic Power Profiler Kit II (docs/devices.md §12): the current a board draws, I as analog in
amperes, and D0-D7 as logic.

It has no Python implementation: it is the Rust driver's (wireskein_sources::ppk2, in wireskein._core), whether or not
WIRESKEIN_RUST is set.
"""

from __future__ import annotations

from . import Request, Result


def capture(target: str, req: Request) -> Result:
    from .. import _rust
    from .oep import _from_rust
    return _from_rust(*_rust.source_capture("ppk2:" + target, req))
