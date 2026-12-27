"""UARTs whose zeros are short pulses (the Rust core's pulsed.rs): IrDA's infrared and the KNX bus. Waveforms made
here: a pulse at each zero's start, nothing for a one."""
import json

import numpy as np
import pytest

from wireskein import _engines

pytestmark = pytest.mark.skipif(not _engines._rust.built(), reason="the Rust core's alone")
TEXT = b"Hello from here, 0123456789\r\n"


def line(frames, baud, width_s, rate, parity=False, rest=30):
    """The changes of a line at rest low: `frames` with `rest` bits between, and where it ends."""
    rng = np.random.default_rng(3)
    e, t = [], 0.002
    for f in frames:
        for x in f:
            bits = [0, *(x >> i & 1 for i in range(8))]
            for b in bits + ([sum(bits) & 1] if parity else []) + [1]:
                if not b:
                    a = t + rng.uniform(0, 0.3e-6)
                    e += [round(a * rate), round((a + width_s) * rate)]
                t += 1 / baud
        t += rest / baud
    return e, round((t + 0.002) * rate)


def claims(e, n, rate, initial=0):
    from wireskein import _core
    lines = [("IR", initial, np.array(e, dtype=np.int64))]
    return json.loads(_core.analyze(float(rate), n, lines, "null", upper=True))


@pytest.mark.parametrize("initial", [0, 1])
@pytest.mark.parametrize("baud,width_s", [(9600, 3 / 16 / 9600), (9600, 1.63e-6), (115200, 1.63e-6), (38400, 4.9e-6)])
def test_an_infrared_link(baud, width_s, initial):
    e, n = line([TEXT] * 3, baud, width_s, 8e6)
    (c,) = claims(e, n, 8e6, initial)
    assert (c["protocol"], c["verdict"], c["params"]["pulses"]) == ("uart", "confirmed", "irda")
    assert c["params"]["idle"] == initial
    assert abs(c["params"]["baud"] / baud - 1) < 0.005 and abs(c["params"]["pulse_s"] - width_s) < 0.2e-6
    assert bytes.fromhex(c["layers"]["bytes"]["hex"]) == TEXT * 3


def test_a_knx_bus():
    def telegram(*b):
        x = 0xFF
        for y in b:
            x ^= y
        return bytes([*b, x])

    frames = [f for k in range(4) for f in (telegram(0xBC, 0x11, 5, 8, 1 + k, 0xE1, 0, 0x80 | k & 1), b"\xcc")]
    e, n = line(frames, 9600, 35e-6, 1e6, parity=True, rest=13)
    (c,) = claims(e, n, 1e6)
    assert (c["protocol"], c["verdict"], c["params"]["pulses"], c["params"]["parity"]) == (
        "uart", "confirmed", "knx", "even")
    assert [m["text"] for m in c["layers"]["modules"]] == [
        f"KNX: 1.1.5 writes 1/0/{1 + k}: {k & 1}, taken" for k in range(4)]


def test_what_is_none():
    """Pulses of one length at the times of no UART: a remote's, and a clock's."""
    rng = np.random.default_rng(5)
    t, e = 2000, []
    for gap in rng.choice([560, 1690], 200):
        e += [t, t + 560]
        t += 560 + int(gap)
    assert all("pulses" not in c["params"] for c in claims(e, t + 2000, 1e6))
    e = [x for k in range(300) for x in (2000 + 104 * k, 2020 + 104 * k)]
    assert all("pulses" not in c["params"] for c in claims(e, e[-1] + 2000, 1e6))
