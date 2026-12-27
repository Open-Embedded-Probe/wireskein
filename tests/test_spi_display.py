"""An SPI display (an ILI9341, an ST7789, an SSD1306): the line that tells its commands from what goes with them (D/C,
RS, A0) is named `dc`, no answer of the display's; and a screen filled with one colour is a bus still (the core). The
lines are put together here."""
import importlib.util

import numpy as np
import pytest

from wireskein import _engines, decode
from wireskein._engine import gen
from wireskein._engine.model import Capture, Channel

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
RATE = 10e6


def _display(fill: bytes, early: int = 0):
    """The writes of two blocks of 64 pixels of the colour `fill`: each command and its data under one select. early:
    ticks from the line that says so going low to the select."""
    idle = {"SCL": 0, "SDA": 0, "CS": 1, "RS": 1}
    level, edges, t = dict(idle), {n: [] for n in idle}, 2000

    def put(name, v):
        if level[name] != v:
            level[name] = v
            edges[name].append(t)
    for command, data in [(0x2a, bytes([0, 0, 0, 7])), (0x2b, bytes([0, 0, 0, 7])), (0x2c, fill * 64),
                          (0x2a, bytes([0, 8, 0, 15])), (0x2c, fill * 64)]:
        put("RS", 0)
        t += early
        put("CS", 0)
        t += 3
        for n, b in enumerate(bytes([command]) + data):
            for k in range(7, -1, -1):
                put("SDA", b >> k & 1)
                t += 1
                put("SCL", 1)
                t += 1
                put("SCL", 0)
            t += 3
            if n == 0:
                put("RS", 1)
                t += 3
        put("CS", 1)
        t += 20
    return Capture(RATE, t + 2000, [Channel(n, idle[n], np.asarray(e, np.int64)) for n, e in edges.items()])


@pytest.mark.parametrize("env", [{}, {_engines.ENGINE_ENV: "rust"}] if HAS_CORE else [{}])
@pytest.mark.parametrize("fill", [b"\x12\x34", b"\0\0", b"\xff\xff", b"\xf8\0"],
                         ids=["any", "black", "white", "red"])
def test_the_line_of_a_display_s_commands_is_named(fill, env, monkeypatch):
    for k, v in env.items():
        monkeypatch.setenv(k, v)
    cap = _display(fill)
    res = decode.analyze(cap)
    claims = [c for c in decode.export(res, cap, "final")["claims"] if c["protocol"] == "spi"]
    if _engines.engine() != "rust":
        # (the Python engine leaves the line out of the bus; one colour all over: less than sure of it, or missed)
        assert all("miso" not in c["roles"] for c in claims) and (claims or fill != b"\x12\x34"), claims
        return
    assert len(claims) == 1 and claims[0]["verdict"] == "confirmed", claims
    c = claims[0]
    assert c["roles"] == {"clk": "SCL", "cs": "CS", "dc": "RS", "mosi": "SDA"}
    t = c["result"]["transfers"]
    assert (t[0]["SDA"], t[0]["RS"]) == ("2a00000007", "00ffffffff")
    assert "direction" not in c["params"]


@pytest.mark.skipif(not HAS_CORE, reason="the core's")
@pytest.mark.parametrize("fill", [b"\x12\x34", b"\xf8\0"], ids=["any", "red"])
def test_the_line_is_found_where_it_moves_between_the_transfers(fill, monkeypatch):
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    monkeypatch.setenv(_engines.ENGINE_ENV, "rust")
    cap = _display(fill, early=8)
    res = decode.analyze(cap)
    (c,) = decode.export(res, cap, "all")["claims"]
    assert (c["protocol"], c["verdict"]) == ("spi", "confirmed")
    assert c["roles"] == {"clk": "SCL", "cs": "CS", "dc": "RS", "mosi": "SDA"}
    assert [t["RS"][:4] for t in c["layers"]["transfers"]] == ["00ff"] * 5
    assert {w["pin"] for w in c["layers"]["words"]} == {"RS", "SDA"}


def test_a_chip_that_answers_ff_is_no_line_of_commands():
    rows = [{"MOSI": "0f00", "MISO": "00ff"}, {"MOSI": "2000", "MISO": "00ff"}, {"MOSI": "2100", "MISO": "00ff"}]
    assert _engines.command_select(rows, ["MISO", "MOSI"]) is None
    assert _engines.command_select([{"A": "2a0007", "B": "00ffff"}, {"A": "2b0007", "B": "00ffff"}], ["A", "B"]) == "B"


def test_another_bus_s_select_is_no_line_of_commands():
    """A bus of three short transfers beside one of many: the other's select, low as these begin and high as they end."""
    a, b = _display(b"\x12\x34"), {n: gen.Wave(v) for n, v in {"CLK2": 0, "MOSI2": 0, "MISO2": 0, "CS2": 1}.items()}
    t, rng = 40e-6, np.random.default_rng(5)
    for _ in range(14):
        n = int(rng.integers(2, 6))
        t = gen.spi(b["CLK2"], b["MOSI2"], b["MISO2"], b["CS2"], t, [(rng.bytes(n), rng.bytes(n))], 1e6, 0) + 5e-6
    n = max(a.n_samples, int(t * RATE) + 2000)
    other = gen.quantize(b, RATE, n / RATE, rng)
    lines = [c for c in a.channels if c.name != "RS"] + list(other.channels)
    cap = Capture(RATE, n, lines)
    claims = decode.export(decode.analyze(cap), cap)["claims"]
    assert not [c for c in claims if "dc" in c["roles"]], claims


def _on_three_wires(transfers: list, rate: float = 24e6, **kw):
    """A display without the line: before each byte a bit that says what it is. transfers: (command, what goes with
    it)."""
    w, t, half = {"SCL": gen.Wave(0), "SDA": gen.Wave(0), "CS": gen.Wave(1)}, 0.1e-3, 0.1e-6
    for command, data in transfers:
        w["CS"].set(t, 0)
        t += 5 * half
        for v in [command, *(0x100 | b for b in data)]:
            for k in range(8, -1, -1):
                w["SDA"].set(t, v >> k & 1)
                w["SCL"].set(t + half, 1)
                w["SCL"].set(t + 2 * half, 0)
                t += 2 * half
        t += 5 * half
        w["CS"].set(t, 1)
        t += 5e-6
    return gen.quantize(w, rate, t + 0.1e-3, np.random.default_rng(4), **kw)


DRAWN = [(0x2a, bytes([0, 16, 0, 19])), (0x2b, bytes([0, 32, 0, 35])), (0x2c, b"\xf8\x00\x07\xe0" * 8), (0x29, b"")]


@pytest.mark.parametrize("engine", ["none", None] if HAS_CORE else ["none"])
@pytest.mark.parametrize("transfers", [DRAWN, [(0x2c, b"\xf8\x00" * 8)] * 3], ids=["drawn", "one colour"])
def test_a_display_on_three_wires(transfers, engine, monkeypatch):
    monkeypatch.delenv(_engines.ENGINE_ENV, raising=False)
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    if engine:
        monkeypatch.setenv("WIRESKEIN_RUST", engine)
    cap = _on_three_wires(transfers)
    (c,) = decode.export(decode.analyze(cap), cap, "all")["claims"]
    assert (c["protocol"], c["verdict"]) == ("spi", "confirmed")
    assert c["roles"] == {"clk": "SCL", "cs": "CS", "mosi": "SDA"}
    assert (c["params"]["word_bits"], c["params"]["dc"]) == (9, "first_bit") and "direction" not in c["params"]
    t = c["layers"]["transfers"]
    assert [(x["SDA"], x["dc"]) for x in t] == [
        (f"{k:02x}" + bytes(d).hex(), "00" + "ff" * len(d)) for k, d in transfers]
    assert [(w["value"], w["dc"]) for w in c["layers"]["words"]][:2] == [
        (transfers[0][0], 0), (transfers[0][1][0], 1)]


@pytest.mark.parametrize("engine", ["none", None] if HAS_CORE else ["none"])
def test_a_line_round_i2c_s_transactions_makes_no_display_of_it(engine, monkeypatch):
    monkeypatch.delenv(_engines.ENGINE_ENV, raising=False)
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    if engine:
        monkeypatch.setenv("WIRESKEIN_RUST", engine)
    w, t = {"SCL": gen.Wave(1), "SDA": gen.Wave(1), "TRIG": gen.Wave(0)}, 0.1e-3
    for k in range(6):
        w["TRIG"].set(t, 1)
        t = gen.i2c(w["SCL"], w["SDA"], t + 2e-6, [{"addr": 0x3c, "rw": "write", "bytes": bytes([0, 0xae + k, 7 * k])}], 400e3)
        w["TRIG"].set(t + 2e-6, 0)
        t += 50e-6
    cap = gen.quantize(w, 10e6, t, np.random.default_rng(4))
    claims = decode.export(decode.analyze(cap), cap)["claims"]
    assert [(c["protocol"], c["verdict"]) for c in claims] == [("i2c", "confirmed")], claims
