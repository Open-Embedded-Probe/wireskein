"""A claim is confirmed only where its reader read nearly all it framed (decode.READ_FIT, docs/design.md §3.3): RVSWD
taken too slowly loses clocks between samples, frames go unread and others are misread past its checks, while the
lines still score as RVSWD. Data: a WCH-LinkE's RVSWD to a CH32L103 (tests/data/rvswd_long_truth, ch32rv's
target_info), and the same taken every 8th sample by tools/degrade.py (the repository's way of making slower data
from a capture). Both engines, and the Rust analysis whole, alike."""

import importlib.util
import os
from dataclasses import replace
from pathlib import Path

import numpy as np
import pytest

from wireskein import _engines, _rust, decode
from wireskein._engine import fileio, gen
from wireskein._engine.model import Capture
from wireskein._engine.riscv_dm import address_runs
from wireskein.decode import analyze_file

ROOT = Path(__file__).parent.parent
SRC = Path(__file__).parent / "data" / "rvswd_long_truth" / "linke_l103_target_info.sr"
HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
ENGINES = [{"WIRESKEIN_RUST": "none"}] + ([{"WIRESKEIN_ENGINE": "rust"}, {"WIRESKEIN_RUST": "analyze"}]
                                         if HAS_CORE else [])
spec = importlib.util.spec_from_file_location("degrade", ROOT / "tools" / "degrade.py")
degrade = importlib.util.module_from_spec(spec)
spec.loader.exec_module(degrade)


def _with(env: dict, fn):
    keep = {k: os.environ.pop(k, None) for k in (_rust.RUST_ENV, _engines.ENGINE_ENV)}
    os.environ.update(env)
    try:
        return fn()
    finally:
        for k in (_rust.RUST_ENV, _engines.ENGINE_ENV):
            os.environ.pop(k, None)
            if keep[k] is not None:
                os.environ[k] = keep[k]


def _rvswd(path, env):
    doc = _with(env, lambda: analyze_file(path, mode="all"))
    (c,) = [c for c in doc["parts"][0]["claims"] if c["protocol"] == "rvswd"]
    return c


@pytest.fixture(scope="module")
def slow(tmp_path_factory):
    out = tmp_path_factory.mktemp("fit") / "every8.wireskein"
    degrade.main([str(SRC), str(out), "--pins", "SWCLK,SWDIO", "--every", "8", "--seed", "1"])
    return out


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_a_clean_capture_reads_every_frame_it_cuts_and_stays_confirmed(env):
    c = _rvswd(SRC, env)
    r = c["reading"]
    assert r["framed"] > 300 and r["fit"] == r["framed"] and r["bit_coverage"] == 1.0
    assert c["verdict"] == "confirmed" and not decode.held_by_reading(r)


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_taken_too_slowly_frames_go_unread_and_the_claim_is_held_to_likely(slow, env):
    c = _rvswd(slow, env)
    r = c["reading"]
    # the lines score as RVSWD as before (a score and margin that confirm), but over 5 % of its frames (or of the bits
    # in them) are not read
    assert c["score"] >= 0.85 and c["margin"] >= 0.15
    assert r["fit"] < decode.READ_FIT * r["framed"] or r["bit_coverage"] < decode.READ_FIT
    assert c["verdict"] == "likely" and decode.held_by_reading(r)
    assert c["undersampled"]["frames"] > 0


def _i2c(path, env):
    doc = _with(env, lambda: analyze_file(path, mode="all"))
    return [c for c in doc["parts"][0]["claims"] if c["protocol"] == "i2c"]


@pytest.fixture(scope="module")
def i2c_bus(tmp_path_factory):
    """A 400 kHz I2C of 80 transactions (the repository's generator: a write of 2 bytes, a read of 3, by turns) taken
    at 20 MS/s, and the same with each line's changes moved by a normal of 2.5 ticks, then taken every 9th tick
    (2.2 MS/s: SCL's half period under 3 samples)."""
    d = tmp_path_factory.mktemp("i2c")
    scl, sda = gen.Wave(1), gen.Wave(1)
    txs = [{"addr": 0x44, "rw": "write", "bytes": [0x2C, 0x06]},
           {"addr": 0x44, "rw": "read", "bytes": [0x61, 0x5A, 0x33]}] * 40
    t = gen.i2c(scl, sda, 20e-6, txs, 400e3, gap=20e-6)
    clean = fileio.save(d / "clean.wireskein", gen.quantize({"SCL": scl, "SDA": sda}, 20e6, t + 50e-6,
                                                            np.random.default_rng(0)))
    slow = d / "slow.wireskein"
    degrade.main([str(clean), str(slow), "--pins", "SCL,SDA", "--jitter", "SCL:2.5", "--jitter", "SDA:2.5",
                  "--every", "9", "--seed", "1"])
    return clean, slow


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_an_i2c_read_whole_tells_its_frames_and_stays_confirmed(i2c_bus, env):
    (c,) = _i2c(i2c_bus[0], env)
    assert c["reading"]["framed"] == c["reading"]["fit"] == 80
    assert c["verdict"] == "confirmed"


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
@pytest.mark.parametrize("nacked", [True, False])
def test_an_i2c_clocked_once_more_after_each_nack_is_read(tmp_path, env, nacked):
    """An EEPROM asked again and again while it writes: it does not answer, and the controller clocks once more before
    each of those STOPs. The same clock after words that were answered is no controller's way."""
    scl, sda = gen.Wave(1), gen.Wave(1)
    write = {"addr": 0x50, "rw": "write", "bytes": [0x2C, 0x06]}
    asked = {"addr": 0x50, "rw": "write", "bytes": [], "more": 1, **({"nack_at": 0} if nacked else {})}
    t = gen.i2c(scl, sda, 20e-6, [write, asked, asked, asked] * 10, 400e3, gap=20e-6)
    f = fileio.save(tmp_path / "more.wireskein", gen.quantize({"SCL": scl, "SDA": sda}, 20e6, t + 50e-6,
                                                              np.random.default_rng(0)))
    got = _i2c(f, env)
    if nacked:
        assert (got[0]["reading"]["framed"], got[0]["reading"]["fit"]) == (40, 40)
        assert got[0]["verdict"] == "confirmed"
    else:
        assert all(c["verdict"] != "confirmed" for c in got)


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
@pytest.mark.parametrize("asked", [0x50, 0x51])
def test_an_eeprom_asked_many_times_for_each_write_is_read(tmp_path, env, asked):
    """One write in thirty transactions: the address that does not answer is the one written to. One that no whole
    transaction is to is not enough to say so."""
    scl, sda = gen.Wave(1), gen.Wave(1)
    write = {"addr": 0x50, "rw": "write", "bytes": [0x2C, 0x06]}
    ask = {"addr": asked, "rw": "write", "bytes": [], "more": 1, "nack_at": 0}
    t = gen.i2c(scl, sda, 20e-6, ([write] + [ask] * 29) * 2, 400e3, gap=20e-6)
    f = fileio.save(tmp_path / "asked.wireskein", gen.quantize({"SCL": scl, "SDA": sda}, 20e6, t + 50e-6,
                                                               np.random.default_rng(0)))
    got = _i2c(f, env)
    if asked == 0x50:
        assert (got[0]["reading"]["framed"], got[0]["reading"]["fit"]) == (60, 60)
        assert got[0]["verdict"] == "confirmed"
    else:
        assert all(c["verdict"] != "confirmed" for c in got)


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_an_i2c_taken_too_slowly_reads_frames_short_and_is_held_to_likely(i2c_bus, env):
    # the frames that do not fit (a clock lost or one too many) leave the score at a confirmed one's, under 95 % read
    (c,) = _i2c(i2c_bus[1], env)
    r = c["reading"]
    assert c["score"] >= 0.85 and c["margin"] >= 0.15
    assert r["fit"] < decode.READ_FIT * r["framed"]
    assert c["verdict"] == "likely" and decode.held_by_reading(r)


@pytest.fixture(scope="module")
def i2c_broken(tmp_path_factory, i2c_bus):
    """The clean 400 kHz I2C above with every condition after the 11th START gone (SDA's changes while SCL is high:
    its other changes as they were): 10 transactions framed, each the right length, then a START never closed and
    the clock of 70 transactions running on in it to 50 us before the capture's end, as a probe whose glitch filter
    locked took real-i2c's fexp2 and hys captures (7-11 of 50 transactions framed, every frame fitting)."""
    cap = fileio.load(i2c_bus[0])
    scl, sda = cap.channel("SCL"), cap.channel("SDA")
    e = np.asarray(sda.edges, np.int64)
    cond = np.flatnonzero(scl.level_at(e) == 1)
    assert len(cond) == 160                      # a START and a STOP each
    drop = cond[21:]
    chans = [replace(sda, edges=np.delete(e, drop)) if ch.name == "SDA" else ch for ch in cap.channels]
    out = tmp_path_factory.mktemp("i2c-broken") / "broken.wireskein"
    return fileio.save(out, Capture(cap.rate, cap.n_samples, chans))


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_an_i2c_read_whole_frames_every_clock_of_the_bus(i2c_bus, env):
    (c,) = _i2c(i2c_bus[0], env)
    assert c["reading"]["bit_coverage"] == 1.0
    assert c["verdict"] == "confirmed" and not decode.held_by_reading(c["reading"])


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_an_i2c_transfer_the_capture_ends_in_leaves_no_clock_unread(i2c_bus, tmp_path, env):
    # the clean bus cut in its last transaction's clock: that START never closed is left out, as `framed` leaves it
    cap = fileio.load(i2c_bus[0])
    scl = np.asarray(cap.channel("SCL").edges, np.int64)
    n = int(scl[-12]) + 5
    chans = [replace(ch, edges=np.asarray(ch.edges)[np.asarray(ch.edges) < n]) for ch in cap.channels]
    (c,) = _i2c(fileio.save(tmp_path / "cut.wireskein", Capture(cap.rate, n, chans)), env)
    assert c["reading"]["framed"] == c["reading"]["fit"] == 79 and c["reading"]["bit_coverage"] == 1.0
    assert c["verdict"] == "confirmed"


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_an_i2c_whose_clock_runs_mostly_outside_its_frames_is_held_to_likely(i2c_broken, env):
    # every frame cut fits (the reading's fit is whole), the score confirms, but most of SCL's clock pulses are in no
    # frame (the START never closed is no transfer the capture cut: the clock stops long before its end)
    (c,) = _i2c(i2c_broken, env)
    r = c["reading"]
    assert r["framed"] == r["fit"] == 10
    assert r["bit_coverage"] < 0.2
    assert c["score"] >= 0.85 and c["margin"] >= 0.15
    assert c["verdict"] == "likely" and decode.held_by_reading(r)


def test_the_rule_is_on_the_counts_alone():
    assert not decode.held_by_reading({"frames": 3})                     # no framing told: nothing held
    assert not decode.held_by_reading({"framed": 100, "fit": 95})
    assert decode.held_by_reading({"framed": 100, "fit": 94})
    assert decode.held_by_reading({"framed": 100, "fit": 100, "bit_coverage": 0.94})     # frames read, bits not
    assert not decode.held_by_reading({"framed": 100, "fit": 100, "bit_coverage": 0.95})
    # the memory runs: 19 of 20 holding together keeps it, 18 not, whatever the frames
    assert not decode.held_by_reading({"dm_checked": 20, "dm_broken": 1})
    assert decode.held_by_reading({"dm_checked": 20, "dm_broken": 2})
    assert decode.held_by_reading({"framed": 100, "fit": 100, "dm_checked": 20, "dm_broken": 2})


def _run(at: int, words: int) -> list[dict]:
    """A run of an Access Memory read with postincrement as a LinkE makes it (autoexec on data0, data1 written, the
    command, a burst of data0, autoexec off, the last word)."""
    return [{"op": "W", "addr": 0x18, "data": 1}, {"op": "W", "addr": 0x05, "data": at},
            {"op": "W", "addr": 0x17, "data": 0x02280000}, {"op": "BURST", "addr": 0x04, "data": [0] * words},
            {"op": "W", "addr": 0x18, "data": 0}, {"op": "R", "addr": 0x04, "data": 7}]


def test_memory_read_in_runs_holds_together_where_the_address_moves_on_as_read():
    # (the same as the Rust analysis' test of address_runs)
    tx = [x for k in range(4) for x in _run(0x08000000 + 64 * k, 15)] + [{"op": "W", "addr": 0x05, "data": 0x08000100}]
    assert address_runs(tx) == (4, 0)
    tx[9] = {"op": "BURST", "addr": 0x04, "data": [0] * 14}           # a burst a word short
    assert address_runs(tx) == (4, 1)
    del tx[9]                                                         # a burst not read at all
    assert address_runs(tx) == (4, 1)
    assert address_runs(_run(0x08000000, 15) + [{"op": "W", "addr": 0x05, "data": 0x20000000}]) == (0, 0)


ERASED = ROOT / "bench" / "data" / "l103-linke-2026-11-17" / "runs" / "medium" / "read_erased_1k" / "c0001.wireskein"


@pytest.fixture(scope="module")
def erased_slow(tmp_path_factory):
    """A LinkE reading 1 KiB of a CH32L103's erased flash at its medium speed (the bench's linke-l103 set), taken every
    20th sample: a few of its bursts of data0 go unread, a few frames of 446, and the memory runs' addresses no longer
    follow what was read."""
    out = tmp_path_factory.mktemp("erased") / "every20.wireskein"
    degrade.main([str(ERASED), str(out), "--pins", "SWCLK,SWDIO", "--every", "20:0", "--seed", "1"])
    return out


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_memory_runs_that_do_not_hold_together_hold_the_claim(erased_slow, env):
    c = _rvswd(erased_slow, env)
    r = c["reading"]
    # the frames read and the bits explained over 95 % (the bursts lost are a few frames of many), the runs not
    assert r["fit"] >= decode.READ_FIT * r["framed"] and r["bit_coverage"] >= decode.READ_FIT
    assert r["dm_checked"] >= 10 and r["dm_broken"] > (1 - decode.READ_FIT) * r["dm_checked"]
    assert c["verdict"] == "likely" and decode.held_by_reading(r)


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_memory_runs_read_whole_hold_together(env):
    c = _rvswd(ERASED, env)
    assert c["reading"]["dm_checked"] >= 10 and c["reading"]["dm_broken"] == 0 and c["verdict"] == "confirmed"


def _spi(path, env):
    doc = _with(env, lambda: analyze_file(path, mode="all"))
    return [c for c in doc["parts"][0]["claims"] if c["protocol"] == "spi"]


@pytest.fixture(scope="module")
def spi_bus(tmp_path_factory):
    """A 1 MHz SPI (mode 0, MOSI and MISO, CS) of 40 transfers of 4 bytes taken at 20 MS/s (the repository's
    generator); the same taken from inside its first transfer (the capture cuts its window); and the same with a clock
    pulse in 3 of its transfers shorter than a sample (a clock too fast for the capture's rate there): lost between
    samples, those transfers read a bit short."""
    d = tmp_path_factory.mktemp("spi")
    rate = 20e6

    def make(name, lose=(), t_start=0.0):
        clk, mosi, miso, cs = gen.Wave(0), gen.Wave(0), gen.Wave(0), gen.Wave(1)
        rng = np.random.default_rng(0)
        frames = [(bytes(rng.integers(0, 256, 4).tolist()), bytes(rng.integers(0, 256, 4).tolist()))
                  for _ in range(40)]
        t = gen.spi(clk, mosi, miso, cs, 20e-6, frames, 1e6, gap=10e-6)
        for f in lose:
            i = f * 64 + 26                       # the 14th clock pulse of transfer f: its rise, its fall moved to
            clk.times[i + 1] = clk.times[i] + 0.3 / rate      # under a sample after it
        waves = {"SCK": clk, "MOSI": mosi, "MISO": miso, "CS": cs}
        return fileio.save(d / name, gen.quantize(waves, rate, t + 20e-6, np.random.default_rng(0), t_start=t_start))

    return make("clean.wireskein"), make("cut.wireskein", t_start=30e-6), make("lost.wireskein", lose=(3, 17, 31))


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_an_spi_read_whole_tells_its_windows_and_stays_confirmed(spi_bus, env):
    (c,) = _spi(spi_bus[0], env)
    assert c["reading"]["framed"] == c["reading"]["fit"] == 40
    assert c["verdict"] == "confirmed"


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_an_spi_window_the_capture_cuts_is_no_frame_to_tell_its_reading_by(spi_bus, env):
    # the capture starts inside the first transfer: its window holds a part of it, not counted (both engines alike)
    (c,) = _spi(spi_bus[1], env)
    assert c["reading"]["framed"] == c["reading"]["fit"] == 39
    assert c["verdict"] == "confirmed"


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_an_spi_losing_clocks_between_samples_is_held_to_likely(spi_bus, env):
    # 37 of 40 windows of whole bytes: the score and margin confirm, under 95 % of the windows read whole
    (c,) = _spi(spi_bus[2], env)
    r = c["reading"]
    assert c["score"] >= 0.85 and c["margin"] >= 0.15
    assert (r["framed"], r["fit"]) == (40, 37)
    assert c["verdict"] == "likely" and decode.held_by_reading(r)


@pytest.mark.parametrize("env", ENGINES[:2], ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_an_spi_window_the_capture_cuts_is_left_out_of_the_score_too(spi_bus, env):
    # the length rule's share in the score of the windows the capture holds whole, in both engines (Python's
    # length_fit counted the cut window and scored 39 / 40, Rust's whole_bytes 39 / 39)
    (c,) = _spi(spi_bus[1], env)
    ev = c["evidence"]
    assert ev.get("length_fit", ev.get("whole_bytes")) == 1.0


@pytest.fixture(scope="module")
def shared_bus(tmp_path_factory):
    """One SPI bus (1 MHz, mode 0, MOSI and MISO) with two targets: the first's CS captured, the second's not (a target
    whose select is not on the probe), their transfers in turn: 12 of 3 bytes each, taken at 20 MS/s."""
    clk, mosi, miso, cs0, cs1 = gen.Wave(0), gen.Wave(0), gen.Wave(0), gen.Wave(1), gen.Wave(1)
    rng = np.random.default_rng(3)
    sent: list[list] = [[], []]
    t = 20e-6
    for i in range(24):
        fr = (bytes(rng.integers(0, 256, 3).tolist()), bytes(rng.integers(0, 256, 3).tolist()))
        sent[i % 2].append(fr)
        t = gen.spi(clk, mosi, miso, (cs0, cs1)[i % 2], t, [fr], 1e6, gap=15e-6)
    waves = {"SCK": clk, "MOSI": mosi, "MISO": miso, "CS0": cs0}
    path = tmp_path_factory.mktemp("shared") / "shared.wireskein"
    return fileio.save(path, gen.quantize(waves, 20e6, t + 20e-6, np.random.default_rng(0))), sent


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_a_target_whose_select_is_not_captured_claims_its_own_transfers_only(shared_bus, env):
    # the lines read without a select hold every transfer; the target's claim is those outside the captured
    # selections (the others are the first target's, read by its own claim)
    path, sent = shared_bus
    claims = {("cs" in c["roles"]): c for c in _spi(path, env)}
    assert set(claims) == {True, False}
    for has_cs, k in ((True, 0), (False, 1)):
        c = claims[has_cs]
        tr = c["layers"]["transfers"]
        # (its data lines by direction where it was told, else by number: compared either way round)
        mosi, miso = [v for r, v in sorted(c["roles"].items()) if r in ("mosi", "miso") or r.startswith("data")]
        got = sorted(([x[mosi] for x in tr], [x[miso] for x in tr]))
        want = sorted(([f[0].hex() for f in sent[k]], [f[1].hex() for f in sent[k]]))
        assert got == want
    r = claims[False]["reading"]
    assert r["framed"] == r["fit"] == 12


def _sd_card() -> tuple[dict, list, float]:
    """An SD card in SPI mode, CRC on (CMD0, CMD8, CMD59, CMD55 / ACMD41, CMD58, CMD16, then 6 single-block reads of
    16-byte blocks, each its CRC16): the waves, the transfers (MOSI, MISO) and the end."""
    from wireskein._engine.periph import crc7, crc16
    ff = b"\xff"

    def cmd(i, arg):
        head = bytes([0x40 | i]) + arg.to_bytes(4, "big")
        return head + bytes([crc7(head) << 1 | 1])

    frames = []

    def ask(i, arg, answer, mo_after=b"", mi_after=b""):
        mo = cmd(i, arg) + ff * (1 + len(answer)) + mo_after
        mi = ff * 7 + answer + mi_after
        frames.append((mo + ff * (len(mi) - len(mo)), mi + ff * (len(mo) - len(mi))))

    ask(0, 0, b"\x01")
    ask(8, 0x1AA, b"\x01\x00\x00\x01\xaa")
    ask(59, 1, b"\x01")
    ask(55, 0, b"\x01")
    ask(41, 0x40000000, b"\x00")
    ask(58, 0, b"\x00\xc0\xff\x80\x00")
    ask(16, 16, b"\x00")
    for k in range(6):
        data = bytes((k * 16 + j) & 0xFF for j in range(16))
        c = crc16(data)
        block = b"\xfe" + data + bytes([c >> 8, c & 0xFF])
        ask(17, k, b"\x00", ff * (2 + len(block)), ff * 2 + block)
    clk, mosi, miso, cs = gen.Wave(0), gen.Wave(1), gen.Wave(1), gen.Wave(1)
    t = gen.spi(clk, mosi, miso, cs, 20e-6, frames, 1e6, gap=15e-6)
    return {"SCK": clk, "MOSI": mosi, "MISO": miso, "CS": cs}, frames, t


@pytest.fixture(scope="module")
def sd_card(tmp_path_factory):
    """The SD card above taken at 20 MS/s: as sent, and with a bit of two of its six data blocks the other way on MISO
    (from 6 samples before its sampling rise to 6 after: longer than the clock's half, no reader's view drops it as a
    glitch): every frame whole, two blocks' CRC16 failing."""
    from dataclasses import replace
    d = tmp_path_factory.mktemp("sd")
    waves, frames, t = _sd_card()
    clean = gen.quantize(waves, 20e6, t + 20e-6, np.random.default_rng(0))
    ch = {c.name: c for c in clean.channels}
    rises = np.asarray(ch["SCK"].edges, np.int64)[0::2]
    flips = []
    for f in (9, 11):
        # the 5th data byte of the block (after the command, NCR, R1, two bytes of NAC and the token), its 4th bit
        k = sum(8 * len(frames[j][0]) for j in range(f)) + 8 * (6 + 1 + 1 + 2 + 1 + 4) + 3
        flips += [rises[k] - 6, rises[k] + 6]
    e = np.concatenate([np.asarray(ch["MISO"].edges, np.int64), np.asarray(flips, np.int64)])
    u, n = np.unique(e, return_counts=True)
    bad = replace(clean, channels=[replace(c, edges=u[n % 2 == 1]) if c.name == "MISO" else c for c in clean.channels])
    return fileio.save(d / "sd.wireskein", clean), fileio.save(d / "sd-flipped.wireskein", bad)


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_an_sd_cards_crcs_holding_keep_its_spi_confirmed(sd_card, env):
    (c,) = _spi(sd_card[0], env)
    r = c["reading"]
    # CMD0's and CMD8's CRC7, then (CRC on) the 10 commands after CMD59 and the 6 blocks' CRC16
    assert (r["upper_checked"], r["upper_broken"]) == (2 + 10 + 6, 0)
    assert r["framed"] == r["fit"] == 13
    assert c["verdict"] == "confirmed" and not decode.held_by_reading(r)


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_an_sd_cards_blocks_read_wrong_hold_its_spi_to_likely(sd_card, env):
    # every window whole bytes (the frames all read), two blocks' CRC16 failing: 16 of 18 checks hold, under 95 %
    (c,) = _spi(sd_card[1], env)
    r = c["reading"]
    assert r["framed"] == r["fit"] == 13
    assert (r["upper_checked"], r["upper_broken"]) == (18, 2)
    assert c["score"] >= 0.85 and c["margin"] >= 0.15
    assert c["verdict"] == "likely" and decode.held_by_reading(r)


def test_an_upper_readings_checks_are_counted_where_the_device_checks():
    from wireskein._upper import checks
    sd = [{"cmd": "CMD0", "arg": 0, "r1": 1, "crc_ok": True},
          {"cmd": "CMD13", "arg": 0, "r1": 1, "crc_ok": False},          # CRC off: not the card's to check
          {"cmd": "CMD59", "arg": 1, "r1": 1, "crc_ok": False},          # its own CRC checked as CRC was (off)
          {"cmd": "CMD17", "arg": 9, "r1": 0, "crc_ok": True,
           "blocks": [{"token": 254, "len": 512, "crc_ok": False}, {"token": 254, "len": 3, "crc_ok": None}]}]
    assert checks({"sd": sd}) == (3, 1)
    dev = {"device": "SHT3x", "level": "identified",
           "evidence": {"known_commands": 18, "unknown_commands": 1, "crc_passed": 20, "crc_failed": 1}}
    assert checks({"devices": [dev]}) == (40, 2)
    assert checks({"devices": [{**dev, "level": "address_only"}]}) == (0, 0)
    assert not decode.held_by_reading({"framed": 10, "fit": 10, "upper_checked": 40, "upper_broken": 2})
    assert decode.held_by_reading({"framed": 10, "fit": 10, "upper_checked": 40, "upper_broken": 3})
