"""The examples of docs/capture-test-guide.md §4, taken from the page, each judged on a signal made to be what it
describes (wireskein._engine.gen): they say OK, and each check's row names the arguments its function takes."""

import ast
import inspect
import re
from pathlib import Path

import numpy as np
import pytest

from wireskein import runlog, verify
from wireskein._engine import gen

ROOT = Path(__file__).resolve().parents[1]
PAGES = ("capture-test-guide.md", "capture-test-guide.ja.md")


def _checks() -> dict[str, list[dict]]:
    page = (ROOT / "docs" / PAGES[0]).read_text(encoding="utf-8")
    out: dict[str, list[dict]] = {}
    for block in re.findall(r"^```python\n(.*?)^```$", page[page.index("\n## 4. "):], re.S | re.M):
        for st in ast.parse(block).body:
            made = eval(ast.unparse(st), vars(runlog).copy())            # noqa: S307 (this repository's own page)
            out.setdefault(made["kind"], []).append(made)
    return out


CHECKS = _checks()


def _waves(**idle) -> dict[str, gen.Wave]:
    return {k: gen.Wave(v) for k, v in idle.items()}


def _i2c(w, frames, freq, data_at=0.5):
    scl, sda = w.values()
    return gen.i2c(scl, sda, 1e-4, frames, freq, data_at=data_at) + 1e-4


def _uarts():
    def one(parity, bad=False):
        w = _waves(PA2=1)
        t = gen.uart(w["PA2"], 1e-5, b"Hello", 8e6 / 9, parity=parity)
        if bad:
            t = gen.uart(w["PA2"], t + 2e-5, bytes(range(16)), 8e6 / 9, parity="odd")
        return w, 40e6, t + 5e-5
    w = _waves(PB0=1)
    return [one("none"), one("even"), one("even", True), (w, 5e6, gen.uart(w["PB0"], 1e-4, b"any", 115200) + 1e-4)]


def _rs485():
    w = _waves(PA2=1, PA1=0)
    w["PA1"].set(1e-4, 1)
    t = gen.uart(w["PA2"], 1.05e-4, b"abc", 115200)
    w["PA1"].set(t + 3e-6, 0)
    return [(w, 5e6, t + 1e-4)]


def _qspi():
    w, h = _waves(SCK=0, CS=1, IO0=0, IO1=0, IO2=0, IO3=0), 50e-9
    clocks = [[0xEB >> k & 1] for k in range(7, -1, -1)]
    clocks += [[int(c, 16) >> k & 1 for k in range(4)] for c in "001000" + "a5"] + [[0]] * 4
    clocks += [[int(c, 16) >> k & 1 for k in range(4)] for c in "0123"]
    w["CS"].set(1e-5, 0)
    t = 1e-5 + h
    for bits in clocks:
        for k, b in enumerate(bits):
            w[f"IO{k}"].set(t, b)
        w["SCK"].set(t + h, 1)
        w["SCK"].set(t + 2 * h, 0)
        t += 2 * h
    w["CS"].set(t + h, 1)
    return [(w, 100e6, t + 1e-5)]


def _sd():
    def crc7(data):
        r = 0
        for b in data:
            for k in range(7, -1, -1):
                r = (r << 1 & 0x7F) ^ (9 if (b >> k & 1) != (r >> 6 & 1) else 0)
        return r << 1 | 1

    def crc16(data):
        r = 0
        for b in data:
            r ^= b << 8
            for _ in range(8):
                r = (r << 1 ^ (0x1021 if r & 0x8000 else 0)) & 0xFFFF
        return r.to_bytes(2, "big")

    def command(n, arg, answer):
        head = bytes([0x40 | n]) + arg.to_bytes(4, "big")
        host, card = head + bytes([crc7(head)]), b"\xff" * 7 + answer
        return host.ljust(len(card) + 1, b"\xff"), card + b"\xff"
    block = bytes(k & 0xFF for k in range(512))
    w = _waves(PA5=0, PA7=1, PA6=1, PA4=1)
    t = gen.spi(w["PA5"], w["PA7"], w["PA6"], w["PA4"], 1e-5, [
        command(0, 0, b"\x01"), command(8, 0x1AA, b"\x01\x00\x00\x01\xaa"), command(55, 0, b"\x01"),
        command(41, 0x40000000, b"\x00"), command(17, 0, b"\x00\xff\xfe" + block + crc16(block))], 4e6)
    return [(w, 40e6, t + 2e-5)]


def _signals(kind: str) -> list[tuple]:
    """(waves, rate, length) for each example of a kind, in the page's order."""
    if kind == "i2c":
        a, b = _waves(PC16=1, PC17=1), _waves(PC16=1, PC17=1)
        out = [(a, 5e6, _i2c(a, [{"addr": 0x42, "rw": "write", "bytes": [0x20, 0x21], "nack_at": 2}], 1e5))]
        # held after the byte's ACK: the read's STOP never comes
        _i2c(b, [{"addr": 0x42, "rw": "read", "bytes": [0x00, 0x00]}], 1e5)
        return [*out, (b, 5e6, 1e-4 + 19.2 / 1e5)]
    if kind == "uart":
        return _uarts()
    if kind == "rs485":
        return _rs485()
    if kind == "i2c_timing":
        a, b = _waves(PC2=1, PC1=1), _waves(PC2=1, PC1=1)
        tx = [{"addr": 0x42, "rw": "write", "bytes": [1, 2]}]
        return [(a, 100e6, _i2c(a, tx, 3e5)), (b, 100e6, _i2c(b, tx, 6e4, 0.25))]
    if kind == "qspi":
        return _qspi()
    if kind == "sd_spi":
        return _sd()
    if kind == "rgb_led":
        w = _waves(PA7=0)
        t = gen.rgb_led(w["PA7"], 1e-5, bytes.fromhex("ff0000"))
        return [(w, 40e6, gen.rgb_led(w["PA7"], t + 3e-4, bytes.fromhex("00ff00")) + 4e-4)]
    if kind == "onewire":
        w = _waves(PD2=1)
        t = gen.onewire(w["PD2"], 1e-4, bytes.fromhex("cc44"))
        return [(w, 2e6, gen.onewire(w["PD2"], t + 1e-3, bytes.fromhex("ccbe")) + 1e-3)]
    if kind == "ir":
        w = _waves(PB1=0)
        return [(w, 2e6, gen.nec(w["PB1"], 1e-3, [{"addr": 4, "cmd": 8}, {"repeat": True}]) + 2e-2)]
    if kind == "lin":
        w = _waves(PA2=1)
        return [(w, 1e6, gen.lin(w["PA2"], 1e-3, [(0x10, bytes([1, 2, 3, 4]))]) + 2e-3)]
    if kind == "can":
        w = _waves(PB8=1)
        return [(w, 20e6, gen.can(w["PB8"], 1e-4, [{"id": 0x123, "ext": False, "data": b"\x11\x22\x33"},
                                                   {"id": 0x18DAF110, "ext": True, "data": b""}], 5e5) + 1e-4)]
    if kind == "i2s":
        w = _waves(PB13=0, PB12=1, PB15=0)
        frames = [(5, 6), (0, 0), (1000, -1000), (7, 8)] * 3
        return [(w, 24e6, gen.i2s(w["PB13"], w["PB12"], w["PB15"], 1e-5, frames, 48000) + 1e-5)]
    if kind == "quadrature":
        w = _waves(PA0=0, PA1=0)
        return [(w, 2e6, gen.quadrature(w["PA0"], w["PA1"], 1e-4, [1] * 96, 1e-5) + 1e-3)]
    raise KeyError(kind)


# gen.spdif sends no channel status: tests/test_spdif.py's encoder has one
@pytest.mark.parametrize("kind", sorted(set(CHECKS) - {"spdif"}))
def test_each_example_says_ok_on_what_it_describes(kind):
    signals = _signals(kind)
    assert len(signals) == len(CHECKS[kind])
    for x, (w, rate, length) in zip(CHECKS[kind], signals):
        cap = gen.quantize(w, rate, length, np.random.default_rng(0))
        ok, got, why = verify._judge(cap, x, verify._pins_of(x))
        measured = kind == "uart" and x["baud"] is None
        assert ok is (verify.MEASURED if measured else True), (x, why, got)


@pytest.mark.parametrize("page", PAGES)
def test_each_check_s_row_names_its_arguments(page):
    text = (ROOT / "docs" / page).read_text(encoding="utf-8")
    table = text[text.index("\n## 4. "):text.index("\n### 4.1")]
    rows = [r for r in table.splitlines() if r.startswith("| `")]
    shared = {"threshold", "notices", "check", "levels"}      # told under the table; an example's pin: v in their place
    seen = set()
    for r in rows:
        for name, _ in re.findall(r"`(\w+)\(([^`]*)\)`", r.split("|")[1]):
            seen.add(name)
            takes = set(inspect.signature(getattr(runlog, name)).parameters) - shared
            if name == "rs485":
                takes -= set(inspect.signature(runlog.uart).parameters)         # "..." there: uart's
            assert not [k for k in takes if not re.search(rf"\b{k}\b", r)], (name, page)
    assert seen >= set(verify.CHECKS)
