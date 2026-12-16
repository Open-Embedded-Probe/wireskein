"""JTAG (wireskein._engine.jtag): TMS walking the TAP, the scans' TDI and TDO; TDO told from TDI by each IR scan's
first two bits out (1, 0). Waveforms made here (gen.jtag)."""
import numpy as np

from wireskein import decode
from wireskein._engine import gen
from wireskein._engine.jtag import NEXT, RTI, TLR, walk


def test_five_ones_lead_any_state_to_reset():
    for s in range(16):
        for _ in range(5):
            s = int(NEXT[s, 1])
        assert s == TLR
    st = walk(np.array([1, 1, 1, 1, 1, 0, 0]))
    assert st[-1] == RTI and (st[:5] == -1).sum() >= 1


def test_scans_are_read():
    rng = np.random.default_rng(3)
    scans = []
    for _ in range(10):
        scans.append({"type": "IR", "bits": 9, "tdi": int(rng.integers(0, 512)), "tdo": (int(rng.integers(0, 128)) << 2) | 1})
        scans.append({"type": "DR", "bits": 36, "tdi": int(rng.integers(0, 2 ** 36)), "tdo": int(rng.integers(0, 2 ** 36))})
    w = {k: gen.Wave(0) for k in ("TCK", "TMS", "TDI", "TDO")}
    end = gen.jtag(w["TCK"], w["TMS"], w["TDI"], w["TDO"], 10e-6, scans, 1e6)
    cap = gen.quantize(w, 10e6, end + 10e-6, rng)
    ex = decode.export(decode.analyze(cap), cap, mode="final", depth="frames")
    (c,) = [c for c in ex["claims"] if c["verdict"] in ("confirmed", "likely")]
    assert c["protocol"] == "jtag" and c["verdict"] == "confirmed"
    assert c["roles"] == {"tck": "TCK", "tms": "TMS", "tdi": "TDI", "tdo": "TDO"} and c["params"]["ir_bits"] == 9
    assert [(s["type"], s["bits"], s["tdi"], s["tdo"]) for s in c["result"]["scans"]] == \
        [(s["type"], s["bits"], format(s["tdi"], "x"), format(s["tdo"], "x")) for s in scans]


def test_last_scan_kept_where_the_clock_stops_entering_update():
    """No clock after the last scan's Exit1 -> Update edge (idle_clocks 0, the capture ending there): the scan ends on
    the edge entering Update and is kept (2026-11-21, synth-protocols-30 lost it)."""
    rng = np.random.default_rng(30)
    scans = []
    for _ in range(8):
        scans.append({"type": "IR", "bits": 5, "tdi": int(rng.integers(0, 32)), "tdo": (int(rng.integers(0, 8)) << 2) | 1})
        scans.append({"type": "DR", "bits": 32, "tdi": int(rng.integers(0, 2 ** 32)), "tdo": int(rng.integers(0, 2 ** 32))})
    w = {k: gen.Wave(0) for k in ("TCK", "TMS", "TDI", "TDO")}
    end = gen.jtag(w["TCK"], w["TMS"], w["TDI"], w["TDO"], 10e-6, scans, 1e6, idle_clocks=0, gap=0.0)
    cap = gen.quantize(w, 10e6, end, rng)
    ex = decode.export(decode.analyze(cap), cap, mode="final", depth="frames")
    (c,) = [c for c in ex["claims"] if c["protocol"] == "jtag"]
    assert [(s["type"], s["tdi"]) for s in c["result"]["scans"]] == [(s["type"], format(s["tdi"], "x")) for s in scans]


def test_counts_weighed_against_chance():
    """A count past chance by JTAG_SIGMAS standard deviations has full weight; at chance or under, none (rust plan notes
    §78: a random line starts one IR scan in four with 1 0)."""
    from wireskein._engine.jtag import CAPTURE_CHANCE, SDR, past_chance, shift_share
    assert past_chance(2, 10, CAPTURE_CHANCE) == 0.0
    assert past_chance(10, 10, CAPTURE_CHANCE) == 1.0
    assert 0 < past_chance(4, 10, CAPTURE_CHANCE) < 1
    assert past_chance(0, 0, CAPTURE_CHANCE) == 0.0
    st = np.array([-1, 0, 1, 2, 3, SDR, SDR, SDR, 5, 8, 1], np.int8)
    assert shift_share(st) == 4 / 10          # the steps into, within and out of Shift-DR, of the 10 to a known state


def test_ir_captures_at_chance_are_no_jtag():
    """Every IR scan's first two bits out are 1 0 by the standard; a line whose IR scans start so one in four or five,
    as any bits do, is no TDO (spivar-208 + xtalk:0.3:01: a free clock as TCK, another bus's MOSI as TMS and a random
    line as TDO, 2 of 10 IR scans out 1 0, confirmed at 0.91 by Python)."""
    rng = np.random.default_rng(5)
    scans = []
    for k in range(10):
        low = 1 if k in (2, 7) else int(rng.choice([0, 2, 3]))      # 1 0 out first in 2 of 10
        scans.append({"type": "IR", "bits": 5, "tdi": (k * 7) & 31,    # (1 0 first in 2 of 10 too)
                      "tdo": (int(rng.integers(0, 8)) << 2) | low})
        scans.append({"type": "DR", "bits": 32, "tdi": int(rng.integers(0, 2 ** 32)),
                      "tdo": int(rng.integers(0, 2 ** 32))})
    w = {k: gen.Wave(0) for k in ("TCK", "TMS", "TDI", "TDO")}
    end = gen.jtag(w["TCK"], w["TMS"], w["TDI"], w["TDO"], 10e-6, scans, 1e6)
    cap = gen.quantize(w, 10e6, end + 10e-6, rng)
    ex = decode.export(decode.analyze(cap), cap, mode="all")
    held = [c for c in ex["claims"] if c["protocol"] == "jtag" and c["verdict"] in ("confirmed", "likely")]
    assert not held, held
