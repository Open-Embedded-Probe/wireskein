"""Both engines read an I2C pair on the same views (bench/notes/2026-11-24-rust-plan.ja.md §63): pulses taken out by
width only where the clock around is slow enough for the width (Python's `staged._slow_at`, the Rust core's
`slowat::slow_at`), and each change's bounces merged at its first change (kernels.settled) beside them. Lines made
here, with the repository's generator."""

import importlib.util
import os
from dataclasses import replace

import numpy as np
import pytest

from wireskein import _engines, _rust
from wireskein._engine import fileio, gen
from wireskein._engine import kernels as K
from wireskein._engine.model import Capture
from wireskein.decode import analyze_file

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
ENGINES = [{"WIRESKEIN_RUST": "none"}] + ([{"WIRESKEIN_ENGINE": "rust"}] if HAS_CORE else [])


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


def _i2c(path, env):
    doc = _with(env, lambda: analyze_file(path, mode="all"))
    out = []
    for c in doc["parts"][0]["claims"]:
        if c["protocol"] == "i2c":
            tx = (c.get("result") or c.get("layers") or {})["transactions"]
            out.append((c, [(t["addr"], t["rw"], t["bytes"], t["addr_ack"]) for t in tx]))
    return out


@pytest.fixture(scope="module")
def two_speeds(tmp_path_factory):
    """A bus at 100 kHz and at 1 MHz by turns (20 zero-length writes, then 30 reads, twice: every address NACKed),
    taken at 3.5 MS/s: the fast clock's runs are of one to three samples, the slow one's of some 17. As
    EmbedBenchDeviceData's nack-answers at 1 MHz taken at 5 MS/s (the probe's zero-length writes go at 100 kHz
    whatever the bus's rate)."""
    scl, sda = gen.Wave(1), gen.Wave(1)
    t = 20e-6
    for sec in range(4):
        if sec % 2 == 0:
            t = gen.i2c(scl, sda, t, [{"addr": 0x50, "rw": "write", "bytes": [], "nack_at": 0}] * 20, 100e3, gap=30e-6)
        else:
            t = gen.i2c(scl, sda, t, [{"addr": 0x50, "rw": "read", "bytes": [0xFF], "nack_at": 0}] * 30, 1e6,
                        gap=6e-6)
        t += 200e-6
    out = tmp_path_factory.mktemp("two") / "two.wireskein"
    return fileio.save(out, gen.quantize({"SCL": scl, "SDA": sda}, 3.5e6, t + 50e-6, np.random.default_rng(0)))


@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_a_view_by_width_keeps_a_fast_clock_where_a_slow_one_shares_the_capture(two_speeds, env):
    # a width of 4 over the whole capture took the fast clock out with its runs and left the 40 slow writes, every
    # frame fitting and every clock pulse of that view in them: confirmed, 60 of the 100 transactions gone. Taken out
    # only where the clock is slow enough, the reads stay: the reading frames all 100 (some of the fast ones do not
    # fit, sampled so slowly) and is held from confirmed by them
    ((c, tx),) = _i2c(two_speeds, env)
    reads = sum(1 for _, rw, _, _ in tx if rw == "read")
    assert reads >= 30 and c["reading"]["framed"] >= 100
    assert c["verdict"] != "confirmed"


@pytest.mark.skipif(not HAS_CORE, reason="the Rust core is not built")
def test_two_speeds_read_alike_by_both_engines(two_speeds):
    (py,), (rs,) = (_i2c(two_speeds, e) for e in ENGINES)
    assert py[1] == rs[1]
    assert py[0]["reading"]["framed"] == rs[0]["reading"]["framed"]
    assert py[0]["reading"]["fit"] == rs[0]["reading"]["fit"]


def test_settled_takes_a_change_with_its_bounces_and_stops_where_not_allowed():
    e = np.array([0, 2, 4, 20, 21, 40, 41, 43])
    assert K.settled(e, 7).tolist() == [0, 40]              # 3 changes: one; 2: none; 3: one
    allow = np.array([True, True, True, True, False, True, True, True])
    assert K.settled(e, 7, allow).tolist() == [0, 20, 21, 40]   # 21 may not join 20: each alone


TXS = [{"addr": 0x48, "rw": "write", "bytes": [0x01, 0xA5]}, {"addr": 0x48, "rw": "read", "bytes": [0x3C, 0x5A]}] * 6


def _bounced(path, seed: int):
    """A 400 kHz I2C taken at 10 MS/s (a half of 12 samples), a bounce after three in ten of its changes: a pulse
    back of 1-3 ticks within 4 after it, and a second at half of those (as the bench's bounce transform)."""
    scl, sda = gen.Wave(1), gen.Wave(1)
    t = gen.i2c(scl, sda, 20e-6, TXS, 400e3, gap=30e-6)
    cap = gen.quantize({"SCL": scl, "SDA": sda}, 10e6, t + 50e-6, np.random.default_rng(0))
    rng = np.random.default_rng(seed)
    chans = []
    for ch in cap.channels:
        e = np.asarray(ch.edges, np.int64)
        sel = e[rng.random(len(e)) < 0.3]
        parts = []
        for keep in (1.0, 0.5):
            s = sel[rng.random(len(sel)) < keep]
            a = s + rng.integers(1, 5, len(s))
            parts += [a, a + rng.integers(1, 4, len(s))]
        u, c = np.unique(np.concatenate([e, *parts]), return_counts=True)
        chans.append(replace(ch, edges=u[c % 2 == 1]))
    return fileio.save(path, Capture(cap.rate, cap.n_samples, chans))


@pytest.mark.parametrize("seed", [1, 2])
@pytest.mark.parametrize("env", ENGINES, ids=lambda e: ",".join(f"{k}={v}" for k, v in e.items()))
def test_a_bouncing_fast_bus_is_read_on_its_settled_view(tmp_path, seed, env):
    # the width views pair a bounce with the edge before it (moving the edge by the bounce) or leave it: Python read 2
    # of the 12 (likely) or none; on the view with each change's bounces merged at its first, every one
    ((c, tx),) = _i2c(_bounced(tmp_path / "b.wireskein", seed), env)
    assert [(a, rw, b) for a, rw, b, _ in tx] == [(x["addr"], x["rw"], bytes(x["bytes"]).hex()) for x in TXS]
    assert c["reading"]["bit_coverage"] == 1.0 and c["verdict"] in ("confirmed", "likely")


@pytest.mark.skipif(not HAS_CORE, reason="the Rust core is not built")
@pytest.mark.parametrize("seed", [1, 2])
def test_a_bouncing_fast_bus_reads_alike_by_both_engines(tmp_path, seed):
    f = _bounced(tmp_path / "b.wireskein", seed)
    (py,), (rs,) = (_i2c(f, e) for e in ENGINES)
    assert py[1] == rs[1]
    assert py[0]["reading"]["framed"] == rs[0]["reading"]["framed"]
