"""A claim is confirmed only where its reader read nearly all it framed (decode.READ_FIT, docs/design.md §3.3): RVSWD
taken too slowly loses clocks between samples, frames go unread and others are misread past its checks, while the
lines still score as RVSWD. Data: a WCH-LinkE's RVSWD to a CH32L103 (tests/data/rvswd_long_truth, ch32rv's
target_info), and the same taken every 8th sample by tools/degrade.py (the repository's way of making slower data
from a capture). Both engines, and the Rust analysis whole, alike."""

import importlib.util
import os
from pathlib import Path

import pytest

from wireskein import _engines, _rust, decode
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


def test_the_rule_is_on_the_counts_alone():
    assert not decode.held_by_reading({"frames": 3})                     # no framing told: nothing held
    assert not decode.held_by_reading({"framed": 100, "fit": 95})
    assert decode.held_by_reading({"framed": 100, "fit": 94})
    assert decode.held_by_reading({"framed": 100, "fit": 100, "bit_coverage": 0.94})     # frames read, bits not
    assert not decode.held_by_reading({"framed": 100, "fit": 100, "bit_coverage": 0.95})
