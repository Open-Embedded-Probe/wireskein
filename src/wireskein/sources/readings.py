"""readings:tcp:HOST:PORT, readings:- (standard input) - what another program sends as lines of JSON
(docs/extending.md §7), each line it names as analog in its unit.

It has no Python implementation: it is the Rust driver's (wireskein_sources::readings, in wireskein._core), whether or
not WIRESKEIN_RUST is set.
"""

from __future__ import annotations

from . import Request, Result


def capture(target: str, req: Request) -> Result:
    from .. import _rust
    from .oep import _from_rust
    return _from_rust(*_rust.source_capture("readings:" + target, req))
