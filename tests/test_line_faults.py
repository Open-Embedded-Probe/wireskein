"""A bus line stopped (decode.line_faults): a line silent while the others go on, past its own longest silence
before - not a half-duplex transfer's quiet line (MOSI after a read's command) at the capture's end."""

from types import SimpleNamespace

import numpy as np

from wireskein.decode import line_faults


def _cap(lines: dict, n: int):
    chans = {k: SimpleNamespace(name=k, edges=np.asarray(v, np.int64), step=1) for k, v in lines.items()}
    return SimpleNamespace(channel=chans.__getitem__, n_samples=n, meta={})


def _transfers(n, mosi_stops_at=None):
    """Transfers of 32 clocks every 5000 ticks; MOSI changes in the first byte of each only."""
    clk, mosi = [], []
    for t in range(n):
        s = 3000 + t * 5000
        for k in range(32):
            clk += [s + k * 8 + 4, s + k * 8 + 8]
        if mosi_stops_at is None or s < mosi_stops_at:
            mosi += [s, s + 8, s + 24, s + 32]
    return {"CLK": clk, "MOSI": mosi}


def test_a_half_duplex_line_quiet_to_its_transfer_s_end_has_not_stopped():
    r = line_faults(_cap(_transfers(40), 200_000), ["CLK", "MOSI"])
    assert "stopped" not in r


def test_a_line_quiet_through_its_only_transfer_has_not_stopped():
    """A read's command, then a page: one transfer in the recording, or a long one at its end."""
    page = [3000 + 4 * k for k in range(2000)]
    lines = {"CLK": page, "MOSI": [3000, 3008, 3024], "CS": [2990, page[-1] + 10]}
    assert "stopped" not in line_faults(_cap(lines, 20_000), ["CLK", "MOSI", "CS"])
    short = _transfers(3)
    lines = {"CLK": short["CLK"] + [30_000 + t for t in page], "MOSI": short["MOSI"] + [33_000, 33_008]}
    assert "stopped" not in line_faults(_cap(lines, 50_000), ["CLK", "MOSI"])


def test_a_line_quiet_past_its_own_silences_has_stopped():
    r = line_faults(_cap(_transfers(40, 100_000), 200_000), ["CLK", "MOSI"])
    assert [(s["line"], s["tick"]) for s in r["stopped"]] == [("MOSI", 98_032)]
    lines = _transfers(40)
    lines["MOSI"] = []
    r = line_faults(_cap(lines, 200_000), ["CLK", "MOSI"])
    assert [s["line"] for s in r["stopped"]] == ["MOSI"]
