"""rust: WireSkein's core in Rust (crates/, bench/notes/2026-11-24-rust-plan.ja.md), built up beside the Python
engine and the package's default since §51, judged here as the other engines are (the bench keeps wireskein's own
calls Python's: bench/wsbench/__init__.py). Needs the Rust core built (wireskein._core: uv sync, or the wheel the
bench's workflow builds).

engine: what a user of the Rust default gets from `wireskein analyze` (the CLI, decode.analyze_file): a part's claims
as wireskein-analysis gives them (wireskein._core.analyze_part, mode all): the engine, the upper stage, and beside
each claim what analyze tells (its reading, clock speeds, undersampled) with the read-fit cap (L7, docs/design.md
§3.3) holding a claim that reads too little of what it framed, or whose checks do not hold, from confirmed - as the
e2e algorithm `wireskein` takes Python's (decode.analyze, export, _note_undersampled). Read whole, as `wireskein` reads
it (the product reads a part of over a million changes in pieces: split).

engine_core: the engine and the upper stage alone (wireskein._core.analyze), no cap (rust plan notes §64, §65): for
work on the engine's choice, the e2e trial engine.rust_core, not in the default runs.
"""
from __future__ import annotations

import json

import numpy as np


def _channels(cap):
    return [(c.name, int(c.initial), np.ascontiguousarray(c.edges, dtype=np.int64)) for c in cap.channels]


def engine(cap, hints=None):
    from wireskein import _rust
    hints = _rust._hints(hints, _rust._device_dirs() or [])
    got = json.loads(_rust.core().analyze_part(float(cap.rate), int(cap.n_samples), _channels(cap),
                                               json.dumps(hints), "all"))
    return got["claims"]


def engine_core(cap, hints=None):
    from wireskein import _core
    return json.loads(_core.analyze(float(cap.rate), int(cap.n_samples), _channels(cap), json.dumps(hints)))
