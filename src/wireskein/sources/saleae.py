"""saleae:[SERIAL][?port=N] - a Saleae Logic 8, Pro 8 or Pro 16 through the vendor's automation server: Logic 2 with
its automation turned on, or logic_automation_server (docs/devices.md §7). The lines are D0, ... and, as voltages, A0, ...

It has no Python implementation: it is the Rust driver's (wireskein_sources::saleae, in wireskein._core), whether or not
WIRESKEIN_RUST is set.
"""

from __future__ import annotations

from . import Request, Result


def capture(target: str, req: Request) -> Result:
    from .. import _rust
    from .oep import _from_rust
    return _from_rust(*_rust.source_capture("saleae:" + target, req))
