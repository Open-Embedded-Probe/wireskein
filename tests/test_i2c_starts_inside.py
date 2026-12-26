"""A busy I2C bus recorded from the middle of a transfer: SDA low as the recording starts, and low for a byte's zeros
longer than the bus ever rests high. The bus is found all the same, and a long part read in pieces (each but the first
starts inside a transfer) keeps every transaction. The truth: the transactions the waveform was made of."""
import contextlib
import dataclasses
import io
import json
import sys

import numpy as np
import pytest

from wireskein import _fileformat as fileformat, _rust, cli
from wireskein._engine import fileio, gen

ENGINES = ["none"] + ([None] if _rust.built() else [])
RATE = 10e6


def bus(n: int):
    """Writes of two bytes to 0x40, its address a long low on SDA, 40 us or so between them."""
    scl, sda = gen.Wave(1), gen.Wave(1)
    gen.i2c(scl, sda, 50e-6, [{"addr": 0x40, "rw": "write", "bytes": [k & 255, 0x34]} for k in range(n)], 100e3)
    return gen.quantize({"SCL": scl, "SDA": sda}, RATE, n * 0.4e-3, np.random.default_rng(0))


def from_tick(cap, a: int):
    """The recording as it would be had it been started at tick `a`."""
    ch = [dataclasses.replace(c, initial=int(c.initial) ^ (int(np.searchsorted(c.edges, a, "right")) & 1),
                              edges=c.edges[c.edges > a] - a) for c in cap.channels]
    return dataclasses.replace(cap, channels=ch, n_samples=cap.n_samples - a)


def analyzed(cap, path, *args) -> dict:
    fileformat.write(path, int(RATE), parts=[fileformat.Part(
        [fileio.to_channel(c, cap.n_samples) for c in cap.channels], {}, 0)])
    out, old = io.StringIO(), sys.argv
    sys.argv = ["wireskein", "analyze", str(path), *args]
    try:
        with contextlib.redirect_stdout(out):
            cli.main()
    finally:
        sys.argv = old
    return json.loads(out.getvalue())["parts"][0]


@pytest.fixture(params=ENGINES, ids=lambda e: e or "rust")
def engine(request, monkeypatch):
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    if request.param:
        monkeypatch.setenv("WIRESKEIN_RUST", request.param)


def test_started_inside_a_transfer_with_sda_low(engine, tmp_path):
    whole = bus(60)
    sda = whole.channels[1]
    # just after a fall of SDA, some of them a START, most inside a byte
    starts = [int(t) for t in sda.edges[int(sda.initial) ^ 1::2][4:12]]
    for a in starts:
        part = from_tick(whole, a + 5)
        # its last stretch cut as short: no long rest at the end to tell the lines by
        end = int(part.channels[0].edges[-1]) + 20
        part = dataclasses.replace(part, n_samples=end)
        assert int(part.channels[1].initial) == 0
        (c,) = analyzed(part, tmp_path / "part.wireskein")["claims"]
        assert (c["protocol"], c["verdict"]) == ("i2c", "confirmed"), a
        assert c["roles"] == {"scl": "SCL", "sda": "SDA"} and len(c["result"]["transactions"]) >= 55, a


def test_pieces_keep_every_transaction(engine, tmp_path):
    p = analyzed(bus(400), tmp_path / "long.wireskein", "--split", "max_edges=4000,min_edges=500,overlap_edges=300")
    assert len(p["split"]["pieces"]) > 4 and not p["split"].get("doubtful"), p["split"]
    (c,) = p["claims"]
    got = [int(t["bytes"][:2], 16) for t in c["result"]["transactions"]]
    assert got == [k & 255 for k in range(400)]
