"""The Rust core's own upper stage (the apps' and the command line's; Python runs its own on the core's claims) against
Python's, on the same waveform."""
import json

import numpy as np


def same(cap, claims: list[dict]) -> None:
    """The core's claims have the roles, the verdicts and the devices that `claims` have (a document's, mode all)."""
    from wireskein import _rust
    if not _rust.on("engine"):
        return
    from wireskein import _core
    lines = [(c.name, int(c.initial), np.ascontiguousarray(c.edges, dtype=np.int64)) for c in cap.channels]
    rust = json.loads(_core.analyze(float(cap.rate), int(cap.n_samples), lines, "null", upper=True))

    def told(cs):
        return sorted((c["protocol"], sorted(c["roles"].items()), c["verdict"],
                       json.dumps(c["layers"].get("devices", []), sort_keys=True)) for c in cs)
    assert told(rust) == told(json.loads(json.dumps(claims)))
