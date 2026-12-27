"""Lines that are no bus: a motor's PWM (its duty a sine), buttons that bounce. Nothing is claimed of them."""
import numpy as np
import pytest

from wireskein import decode
from wireskein._engine.model import Capture, Channel


def _claimed(rate, seconds, lines):
    chans = [Channel(k, 0, np.unique(np.round(np.asarray(t) * rate).astype(np.int64))) for k, t in lines.items()]
    cap = Capture(rate, round(seconds * rate), chans)
    return [(c["protocol"], c["verdict"]) for c in decode.export(decode.analyze(cap), cap)["claims"]
            if c["verdict"] in ("confirmed", "likely")]


@pytest.mark.parametrize("hz, phases", [(1e3, 1), (8e3, 1), (8e3, 3), (20e3, 3)])
def test_a_motors_pwm_is_no_bus(hz, phases):
    """A few of its periods look like a remote's code or a 1-Wire bus's bytes, and again at every turn."""
    for turn in (60.0, 120.0, 260.0, 300.0, 380.0):
        t = 1e-4 + np.arange(400) / hz
        lines = {}
        for p in range(phases):
            high = (0.5 + 0.45 * np.sin(2 * np.pi * (turn * t + p / 3))) / hz
            lines[f"U{p}"] = np.ravel(np.stack([t, t + high], 1))
        assert _claimed(1e6 if hz < 2e3 else 8e6, 402 / hz, lines) == [], (hz, turn)


@pytest.mark.parametrize("seed", [*range(20), 132, 167, 238])
def test_buttons_that_bounce_are_no_i2c(seed):
    """Two of them: the one's changes a clock's, the other's a START and a STOP - a clock whose lows are of any
    length."""
    r = np.random.default_rng(seed)
    lines = {}
    for name in ("K0", "K1"):
        ts = []
        for p in np.sort(r.uniform(0.05, 1.9, int(r.integers(2, 12)))):
            ts += (p + np.cumsum(r.exponential(3e-4, 2 * int(r.integers(0, 12)) + 1))).tolist()
        lines[name] = sorted(ts)
    for rate in (1e6, 2e6):
        assert _claimed(rate, 2.0, lines) == []


def test_a_buzzers_tune_is_no_uart():
    """Square waves one after another, a rest between: framed as characters at some speed."""
    r = np.random.default_rng(4)
    for k in range(40):
        ts, t = [], 1e-3
        for hz in r.choice([262, 294, 330, 349, 392, 440, 494, 523], 6):
            end = t + 0.07
            while t < end:
                ts.append(t)
                t += 0.5 / hz
            t += 0.01
        assert _claimed(1e6, 0.5, {"BUZZ": ts}) == [], k


@pytest.mark.parametrize("seed", [24, 34, 39, 74, 82])
def test_a_radio_receivers_channels_are_no_uart(seed):
    """Eight channels one after another on one line (PPM), each told by the time to the next pulse of 0.3 ms."""
    r = np.random.default_rng(seed)
    ts, at = [], 1e-3 + 1e-3 * r.random(8)
    for k in range(14):
        t = 2e-3 + 0.02 * k
        for c in [*(at + r.normal(0, 5e-6, 8)), 0]:
            ts += [t, t + 3e-4]
            t += c
    for rate in (1e6, 4e6):
        assert _claimed(rate, 0.3, {"PPM": ts}) == []


def _remote(kind, r):
    """Three or four presses of a remote: Sony's (12 to 20 bits, 0.6 ms and 1.2) or RC-5 (14 of Manchester)."""
    ts, t = [], 5e-3
    if kind == "sony":
        bits = r.integers(0, 2, int(r.choice([12, 15, 20])))
        for _ in range(3):
            for width in [2.4e-3, *np.where(bits, 1.2e-3, 0.6e-3)]:
                ts += [t, t + width]
                t += width + 0.6e-3
            t += 0.02
        return ts, t
    for _ in range(4):
        level = 0
        for b in [1, 1, 0, *r.integers(0, 2, 11)]:
            for half in (0, 1) if b else (1, 0):
                if half != level:
                    ts.append(t)
                    level = half
                t += 889e-6
        if level:
            ts.append(t)
        t += 0.089
    return ts, t


@pytest.mark.parametrize("kind", ["sony", "rc5"])
def test_a_remotes_code_is_no_uart(kind):
    r = np.random.default_rng(8)
    for k in range(60):
        ts, end = _remote(kind, r)
        assert _claimed(1e6, end + 0.01, {"IR": ts}) == [], k
