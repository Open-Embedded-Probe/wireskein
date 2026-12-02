"""Hints' settings beyond the baud (docs/analysis-format.md §4.1): a UART's data bits, parity, stop bits and idle
level, an SPI's mode and bit order, given with a bus (its `params`, as a viewer's "it is…" gives them) or a pin hint,
narrow the readings tried in both engines alike; a reading still needs its evidence. And a short UART of numeric
answers is a UART, not SENT (rust plan notes §66)."""
import numpy as np
import pytest

from wireskein._engine import gen
from wireskein._engine.staged import setting_keeps, spi_edge, uart_given
from wireskein.decode import _save, analyze_file

ENGINES = ["rust", "python"]


def _engine(engine, monkeypatch):
    if engine == "python":
        monkeypatch.setenv("WIRESKEIN_ENGINE", "python")
    else:
        monkeypatch.delenv("WIRESKEIN_ENGINE", raising=False)


def _claims(path, hints=None):
    return analyze_file(path, hints, mode="all")["parts"][0]["claims"]


@pytest.fixture(scope="module")
def uart7e1(tmp_path_factory):
    """A 7E1 UART (9600 baud, idle high) of text."""
    w = gen.Wave(1)
    t = 1e-3
    for line in [b"temperature 21.5 C\r\n", b"humidity 40 %\r\n", b"pressure 1013 hPa\r\n"] * 3:
        par = bytes(b | (bin(b).count("1") & 1) << 7 for b in line)       # even parity in bit 7
        t = gen.uart(w, t, par, 9600) + 20 / 9600
    p = tmp_path_factory.mktemp("hs") / "uart7e1.wireskein"
    _save(p, gen.quantize({"TX": w}, 1e6, t + 1e-3, np.random.default_rng(0)))
    return p


@pytest.fixture(scope="module")
def spi_mode0(tmp_path_factory):
    """An SPI bus in mode 0 with a CS, bytes sent least significant bit first."""
    clk, mosi, cs = gen.Wave(0), gen.Wave(0), gen.Wave(1)
    rng = np.random.default_rng(3)
    frames = [(bytes(rng.integers(0, 256, 4).tolist()), b"") for _ in range(12)]
    t = gen.spi(clk, mosi, None, cs, 10e-6, frames, 1e6, mode=0, bit_order="lsb")
    p = tmp_path_factory.mktemp("hs") / "spi.wireskein"
    _save(p, gen.quantize({"CLK": clk, "MOSI": mosi, "CS": cs}, 20e6, t + 10e-6, np.random.default_rng(0)))
    return p, frames


def test_settings_read():
    assert spi_edge({"mode": 0}) == "rise" and spi_edge({"mode": 3}) == "rise"
    assert spi_edge({"mode": 1}) == "fall" and spi_edge({"cpol": 1, "cpha": 0}) == "fall"
    assert spi_edge({"sample_edge": "fall", "mode": 0}) == "fall" and spi_edge({"bit_order": "lsb"}) is None
    assert uart_given({"data_bits": 7, "parity": "even", "stop_bits": 2, "idle": 1, "baud": 9600}) == {
        "idle": 1, "parity": "even", "data_bits": 7, "lengths": [10], "stop_bits": 2.0, "baud": 9600.0}
    assert uart_given({"data_bits": 8})["lengths"] == [10, 11]
    settings = [("uart", {"data": "A"}, {"parity": "even"}), ("spi", {"clk": "C", "data0": "D"}, {"mode": 1})]
    assert not setting_keeps("uart", {"data": "A"}, {"idle": 1, "L": 10}, settings)
    assert setting_keeps("uart", {"data": "A"}, {"idle": 1, "L": 10, "parity": "even", "data_bits": 7}, settings)
    assert setting_keeps("uart", {"data": "B"}, {"idle": 1, "L": 10}, settings)        # another line
    assert not setting_keeps("spi", {"clk": "C", "data0": "D"}, {"sample_edge": "rise"}, settings)
    assert setting_keeps("spi", {"clk": "C", "data0": "D"}, {"sample_edge": "fall"}, settings)


@pytest.mark.parametrize("engine", ENGINES)
def test_uart_character_given(engine, monkeypatch, uart7e1):
    _engine(engine, monkeypatch)
    [c] = [c for c in _claims(uart7e1) if c["protocol"] == "uart"]
    assert c["params"]["parity"] == "even" and c["params"]["data_bits"] == 7
    bus = lambda **p: {"buses": [{"protocol": "uart", "pins": {"data": "TX"}, "params": p}]}
    # 8 data bits, no parity: read so, the parity bit a data bit
    [c] = [c for c in _claims(uart7e1, bus(data_bits=8, parity="none")) if c["protocol"] == "uart"]
    assert "parity" not in c["params"] and c["params"]["L"] == 10
    assert any(b >= 0x80 for b in bytes.fromhex(c["layers"]["bytes"]["hex"]))
    # odd parity does not hold on these characters: no UART read
    for h in (bus(parity="odd"), {"pins": {"TX": {"protocol": "uart", "role": "data", "parity": "odd"}}}):
        assert not [c for c in _claims(uart7e1, h) if c["protocol"] == "uart"], h
    # read as an inverted line, it is so only (its few characters framed claim nothing sure)
    for c in [c for c in _claims(uart7e1, bus(idle=0)) if c["protocol"] == "uart"]:
        assert c["params"]["idle"] == 0 and c["verdict"] not in ("confirmed", "likely")
    # two stop bits: the characters of a line come one stop bit apart, so not framed as two
    got = [c for c in _claims(uart7e1, bus(stop_bits=2)) if c["protocol"] == "uart"]
    assert not got or got[0]["verdict"] != "confirmed"
    # the settings that hold change nothing but what they say
    [c] = [c for c in _claims(uart7e1, bus(data_bits=7, parity="even", stop_bits=1, idle=1)) if c["protocol"] == "uart"]
    assert c["params"]["parity"] == "even" and c["verdict"] == "confirmed"


@pytest.mark.parametrize("engine", ENGINES)
def test_spi_mode_and_bit_order_given(engine, monkeypatch, spi_mode0):
    _engine(engine, monkeypatch)
    path, frames = spi_mode0
    spi = lambda cl: [c for c in cl if c["protocol"] == "spi"]
    [c] = spi(_claims(path))
    assert c["params"]["sample_edge"] == "rise" and c["params"]["bit_order"] == "msb"
    pins = {"clk": "CLK", "data0": "MOSI", "cs": "CS"}
    # mode 0 given: as read; LSB first: each byte the other way round, as sent
    [c] = spi(_claims(path, {"buses": [{"protocol": "spi", "pins": pins, "params": {"mode": 0, "bit_order": "lsb"}}]}))
    assert c["params"]["bit_order"] == "lsb" and c["params"]["sample_edge"] == "rise"
    assert [t["MOSI"] for t in c["layers"]["transfers"]] == [f[0].hex() for f in frames]
    words = [w["value"] for w in c["layers"]["words"] if w["pin"] == "MOSI"]
    assert words == [b for f in frames for b in f[0]]
    # mode 1 given: read on the falling edge only (here the data holds there too, a tenth of a half period)
    got = spi(_claims(path, {"buses": [{"protocol": "spi", "pins": pins, "params": {"mode": 1}}]}))
    assert got and all(c["params"]["sample_edge"] == "fall" for c in got)


def test_both_engines_alike(monkeypatch, uart7e1, spi_mode0):
    """The same claims (protocol, lines, verdict, params) from both engines under each hint."""
    path, _ = spi_mode0
    cases = [(uart7e1, {"buses": [{"protocol": "uart", "pins": {"data": "TX"}, "params": {"data_bits": 8, "parity": "none"}}]}),
             (uart7e1, {"buses": [{"protocol": "uart", "pins": {"data": "TX"}, "params": {"parity": "odd"}}]}),
             (path, {"buses": [{"protocol": "spi", "pins": {"clk": "CLK", "data0": "MOSI", "cs": "CS"},
                                "params": {"mode": 1}}]}),
             (path, {"buses": [{"protocol": "spi", "pins": {"clk": "CLK", "data0": "MOSI", "cs": "CS"},
                                "params": {"bit_order": "lsb"}}]})]
    keep = ("sample_edge", "bit_order", "parity", "data_bits", "L", "idle")

    def of(p, h):
        return sorted((c["protocol"], tuple(sorted(c["roles"].values())), c["verdict"],
                       tuple((k, c["params"].get(k)) for k in keep)) for c in _claims(p, h))
    for p, h in cases:
        monkeypatch.delenv("WIRESKEIN_ENGINE", raising=False)
        rust = of(p, h)
        monkeypatch.setenv("WIRESKEIN_ENGINE", "python")
        assert of(p, h) == rust, h


@pytest.mark.parametrize("engine", ENGINES)
def test_short_numeric_uart_is_no_sent(engine, monkeypatch, tmp_path):
    """Short answers of digits and signs (an instrument's), 10 kBd: their falling edges hold a few SENT messages whose
    CRC holds by chance, the same answers again and again; a UART's characters explain the line, SENT's messages a
    few of its edges. The baud given reads it."""
    _engine(engine, monkeypatch)
    answers = [b"-46.562\n", b"+5.84E+00+06\n", b"-746\n", b"41.563\n"]
    w = gen.Wave(1)
    t = 1e-3
    for k in range(24):
        a = answers[k % 4]
        t = gen.uart(w, t + 50e-4, a, 10_000) + 200e-4
    p = tmp_path / "answers.wireskein"
    _save(p, gen.quantize({"RX": w}, 1e6, t + 1e-3, np.random.default_rng(0)))
    cl = _claims(p)
    assert [(c["protocol"], c["verdict"]) for c in cl] == [("uart", "confirmed")]
    got = _claims(p, {"pins": {"RX": {"protocol": "uart", "role": "data", "baud": 10000}}})
    assert [c["protocol"] for c in got] == ["uart"]
    assert bytes.fromhex(got[0]["layers"]["bytes"]["hex"]).startswith(answers[0])


@pytest.mark.parametrize("engine", ENGINES)
def test_uart_beside_a_clock_dividing_its_bit(engine, monkeypatch, tmp_path):
    """A UART of 10 kBd beside an unrelated free-running clock of 50 kHz, its edges on the UART's bit grid: every
    change of the UART is on a clock edge, but a bit is five periods (a clock's data changes as often as once a
    period). The UART's characters read it; no clocked reading (MDIO, SPI) is claimed on the pair."""
    _engine(engine, monkeypatch)
    w, c = gen.Wave(1), gen.Wave(0)
    t = 1e-3
    for _ in range(6):
        t = gen.uart(w, t, b"Hello, world 123\r\n", 10_000) + 30e-4
    x = 0.0
    while x < t + 1e-3:
        c.set(x, 1)
        c.set(x + 10e-6, 0)
        x += 20e-6
    p = tmp_path / "uart-clock.wireskein"
    _save(p, gen.quantize({"TX": w, "CLK": c}, 1e6, t + 1e-3, np.random.default_rng(0)))
    cl = _claims(p)
    assert ("uart", "confirmed", {"data": "TX"}) in [(c["protocol"], c["verdict"], c["roles"]) for c in cl], cl
    assert not [c for c in cl if "TX" in c["roles"].values() and c["protocol"] != "uart"]
