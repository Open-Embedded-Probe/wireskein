"""Hints' settings beyond the baud (docs/analysis-format.md §4.1): a UART's data bits, parity, stop bits and idle
level, an SPI's mode and bit order, given with a bus (its `params`, as a viewer's "it is…" gives them) or a pin hint,
narrow the readings tried in both engines alike; a reading still needs its evidence. And a short UART of numeric
answers is a UART, not SENT (rust plan notes §66)."""
import numpy as np
import pytest

from wireskein._engine import gen
from wireskein._engine.staged import setting_keeps, spi_edge, uart_given
from wireskein._engines import engine
from wireskein.decode import _save, analyze_file, decode_file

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


@pytest.fixture(scope="module")
def spi_words16(tmp_path_factory):
    """An SPI bus in mode 0 whose select is active high, sending 16-bit words (transfers of one to three)."""
    clk, mosi, cs = gen.Wave(0), gen.Wave(0), gen.Wave(1)
    rng = np.random.default_rng(5)
    frames = [(bytes(rng.integers(0, 256, 2 * (1 + k % 3)).tolist()), b"") for k in range(12)]
    t = gen.spi(clk, mosi, None, cs, 10e-6, frames, 1e6, mode=0)
    high = gen.Wave(0, times=list(cs.times))          # the select inverted: active high
    p = tmp_path_factory.mktemp("hs") / "spi16.wireskein"
    _save(p, gen.quantize({"CLK": clk, "MOSI": mosi, "CS": high}, 20e6, t + 10e-6, np.random.default_rng(0)))
    return p, frames


def test_spi_settings_read():
    from wireskein._engine.staged import spi_given
    assert spi_given({"mode": 1, "cs_active": 1, "word_bits": 16}) == {"edge": "fall", "cs_active": 1, "word_bits": 16}
    assert spi_given({"cs_active": 2, "word_bits": 12.5}) == {} and spi_given({"word_bits": 1}) == {}


@pytest.mark.parametrize("engine", ENGINES)
def test_spi_select_level_and_word_size_given(engine, monkeypatch, spi_words16):
    """The select's active level is read (Python's reading tells it as Rust's does), and a hint's cs_active and
    word_bits read the bus so: words of 16 bits, the transfers' bytes as on the wire."""
    _engine(engine, monkeypatch)
    path, frames = spi_words16
    spi = lambda cl: [c for c in cl if c["protocol"] == "spi" and "cs" in c["roles"]]
    [c] = spi(_claims(path))
    assert c["params"]["cs_active"] == 1 and "word_bits" not in c["params"]
    pins = {"clk": "CLK", "data0": "MOSI", "cs": "CS"}
    bus = lambda **p: {"buses": [{"protocol": "spi", "pins": pins, "params": p}]}
    [c] = spi(_claims(path, bus(cs_active=1, word_bits=16)))
    assert c["params"]["cs_active"] == 1 and c["params"]["word_bits"] == 16 and c["verdict"] == "confirmed"
    words = [w["value"] for w in c["layers"]["words"] if w["pin"] == "MOSI"]
    assert words == [int.from_bytes(f[0][i:i + 2], "big") for f in frames for i in range(0, len(f[0]), 2)]
    assert [t["MOSI"] for t in c["layers"]["transfers"]] == [f[0].hex() for f in frames]
    # LSB first with 16-bit words: each word's bits the other way round, its two bytes too
    [c] = spi(_claims(path, bus(word_bits=16, bit_order="lsb")))
    rev = lambda v: int(f"{v:016b}"[::-1], 2)        # noqa: E731
    assert [w["value"] for w in c["layers"]["words"] if w["pin"] == "MOSI"] == [rev(v) for v in words]
    f0 = frames[0][0]
    assert c["layers"]["transfers"][0]["MOSI"] == b"".join(
        rev(int.from_bytes(f0[i:i + 2], "big")).to_bytes(2, "big") for i in range(0, len(f0), 2)).hex()
    # the select given active low: its windows are the gaps between the transfers, no confirmed reading of them
    got = spi(_claims(path, bus(cs_active=0)))
    assert all(c["params"]["cs_active"] == 0 and c["verdict"] != "confirmed" for c in got), got


@pytest.fixture(scope="module")
def i2c_ten(tmp_path_factory):
    """An I2C bus of a target at the 10-bit address 0x2A5 (written, and read after a repeated START) and one at the
    7-bit 0x50."""
    scl, sda = gen.Wave(1), gen.Wave(1)
    txs = []
    for k in range(4):
        txs += [{"addr": 0x78 | 0x2A5 >> 8, "rw": "write", "bytes": [0xA5, 0x10 + k, 0x20]},
                {"addr": 0x78 | 0x2A5 >> 8, "rw": "write", "bytes": [0xA5, k], "repeated_start": True},
                {"addr": 0x78 | 0x2A5 >> 8, "rw": "read", "bytes": [0x55, 0x60 + k]},
                {"addr": 0x50, "rw": "write", "bytes": [1, 2 + k]}]
    t = gen.i2c(scl, sda, 1e-4, txs, 100e3)
    p = tmp_path_factory.mktemp("hs") / "i2c10.wireskein"
    _save(p, gen.quantize({"SCL": scl, "SDA": sda}, 4e6, t + 1e-4, np.random.default_rng(0)))
    return p


@pytest.mark.parametrize("engine", ENGINES)
def test_i2c_ten_bit_addresses_given(engine, monkeypatch, i2c_ten):
    _engine(engine, monkeypatch)
    i2c = lambda cl: [c for c in cl if c["protocol"] == "i2c"]        # noqa: E731
    [c] = i2c(_claims(i2c_ten))
    assert {t["addr"] for t in c["layers"]["transactions"]} == {0x7A, 0x50} and "addr_bits" not in c["params"]
    for h in ({"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}, "params": {"addr_bits": 10}}]},
              {"pins": {"SCL": {"protocol": "i2c", "role": "scl", "addr_bits": 10}}}):
        [c] = i2c(_claims(i2c_ten, h))
        assert c["params"]["addr_bits"] == 10, h
        tx = c["layers"]["transactions"]
        assert [(t["addr"], t["rw"], t["bytes"], t.get("addr_bits")) for t in tx[:4]] == [
            (0x2A5, "write", "1020", 10), (0x2A5, "write", "00", 10), (0x2A5, "read", "5560", 10),
            (0x50, "write", "0102", None)], h
        assert tx[0]["addr_ack"] and tx[0]["acks"] == [True, True]


@pytest.mark.parametrize("engine", ENGINES)
def test_i2c_ten_bit_address_term(engine, monkeypatch, tmp_path):
    """The address term (a real bus talks to few addresses, again and again) counts a bus's targets as the hints'
    `addr_bits` 10 reads them: two 10-bit targets of the same high bits (0x2A5, 0x2B0) are two addresses, not the one
    11110100 they share; with two 7-bit targets, 16 writes: 7 bits 0x7A 8, 0x50 4, 0x51 4 (the two busiest 3 / 4),
    10 bits 4 each (1 / 2)."""
    _engine(engine, monkeypatch)
    scl, sda = gen.Wave(1), gen.Wave(1)
    txs = []
    for k in range(4):
        txs += [{"addr": 0x7A, "rw": "write", "bytes": [0xA5, k]}, {"addr": 0x7A, "rw": "write", "bytes": [0xB0, k]},
                {"addr": 0x50, "rw": "write", "bytes": [1, k]}, {"addr": 0x51, "rw": "write", "bytes": [2, k]}]
    t = gen.i2c(scl, sda, 1e-4, txs, 100e3)
    p = tmp_path / "i2c10x2.wireskein"
    _save(p, gen.quantize({"SCL": scl, "SDA": sda}, 4e6, t + 1e-4, np.random.default_rng(0)))
    seen = 1 - 0.5 ** (16 / 3)
    i2c = lambda cl: [c for c in cl if c["protocol"] == "i2c"]        # noqa: E731
    [c] = i2c(_claims(p))
    assert c["evidence"]["addresses"] == round(0.75 * seen, 4)
    [c] = i2c(_claims(p, {"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"},
                                      "params": {"addr_bits": 10}}]}))
    assert sorted({t["addr"] for t in c["layers"]["transactions"]}) == [0x50, 0x51, 0x2A5, 0x2B0]
    assert c["evidence"]["addresses"] == round(0.5 * seen, 4)


@pytest.mark.parametrize("engine", ENGINES)
def test_can_read_at_the_bitrate_given(engine, monkeypatch, tmp_path):
    """CAN's bitrate given reads the line at it (as a UART's baud), not at the bit time its runs give."""
    _engine(engine, monkeypatch)
    w = gen.Wave(1)
    rng = np.random.default_rng(2)
    t = gen.can(w, 1e-4, [{"id": int(rng.integers(0, 0x7FF)), "ext": False, "ack": True,
                           "data": bytes(rng.integers(0, 256, 4).tolist())} for _ in range(8)], 500e3, ifs_bits=20)
    p = tmp_path / "can.wireskein"
    _save(p, gen.quantize({"CAN": w}, 7.3e6, t + 1e-4, np.random.default_rng(0)))
    can = lambda cl: [c for c in cl if c["protocol"] == "can"]        # noqa: E731
    [c] = can(_claims(p))
    assert abs(c["params"]["bitrate"] / 500e3 - 1) < 0.03
    [c] = can(_claims(p, {"pins": {"CAN": {"protocol": "can", "role": "data", "bitrate": 500000}}}))
    assert c["params"]["bitrate"] == pytest.approx(500e3, abs=1e-6) and c["verdict"] == "confirmed"
    assert not can(_claims(p, {"pins": {"CAN": {"protocol": "can", "role": "data", "bitrate": 250000}}}))


def test_new_settings_alike(monkeypatch, spi_words16, i2c_ten):
    """The same claims (protocol, lines, verdict, the settings' params) and the same transactions / words from both
    engines under the new settings."""
    path, _ = spi_words16
    cases = [(path, {"buses": [{"protocol": "spi", "pins": {"clk": "CLK", "data0": "MOSI", "cs": "CS"},
                                "params": {"word_bits": 16, "cs_active": 1}}]}),
             (i2c_ten, {"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"},
                                   "params": {"addr_bits": 10}}]})]
    keep = ("cs_active", "word_bits", "addr_bits")

    def of(p, h):
        out = []
        for c in _claims(p, h):
            lay = c["layers"]
            rows = [(t["addr"], t["bytes"], t.get("addr_bits")) for t in lay.get("transactions", [])] + \
                [(w["pin"], w["value"]) for w in lay.get("words", []) if c["protocol"] == "spi"]
            out.append((c["protocol"], tuple(sorted(c["roles"].values())), c["verdict"],
                        tuple((k, c["params"].get(k)) for k in keep), tuple(rows)))
        return sorted(out)
    for p, h in cases:
        monkeypatch.delenv("WIRESKEIN_ENGINE", raising=False)
        rust = of(p, h)
        monkeypatch.setenv("WIRESKEIN_ENGINE", "python")
        assert of(p, h) == rust, h


@pytest.mark.skipif(engine() != "rust", reason="read by the Rust engine")
@pytest.mark.parametrize("data, times", [(b"A", 1), (b"U", 20), (b"\0", 1), (b"\xc8", 20), (b"\xf6\x78", 20)])
def test_a_baud_reads_what_is_too_little_to_tell_it_by(tmp_path, data, times):
    """One byte, or the same again and again: no UART is found by itself, a spec with its baud reads it (8N1)."""
    w, t = gen.Wave(1), 1e-4
    for _ in range(times):
        t = gen.uart(w, t, data, 115200) + 1e-3
    p = tmp_path / "few.wireskein"
    _save(p, gen.quantize({"TX": w}, 8e6, t + 1e-4, np.random.default_rng(2)))

    def read(**params):
        return decode_file(p, {"buses": [{"protocol": "uart", "pins": {"data": "TX"}, "params": params}]}
                           )["parts"][0]["buses"][0]

    assert _claims(p) == []
    b = read(baud=115200)
    assert (b["decoded"], b["fit"]["claimed"], b["result"]["bytes"]["hex"]) == (True, False, (data * times).hex())
    assert read(baud=115200, data_bits=8)["result"]["bytes"]["hex"] == (data * times).hex()
    # (at another rate its characters are not framed: not read, rather than read wrong)
    assert not any(read(baud=b)["decoded"] for b in (9600, 57600, 300000, 1000000)) and not read()["decoded"]


@pytest.mark.skipif(engine() != "rust", reason="read by the Rust engine")
def test_a_bus_said_is_read_by_one_item(tmp_path):
    """A 1-Wire's reset (a sensor asked for, there or not), a DALI's frame, a DCC packet, a SENT message, a key: too little to find a bus by, enough
    where a spec says what it is."""
    def read(protocol, rate, pins, waves, t):
        p = tmp_path / f"{protocol}.wireskein"
        _save(p, gen.quantize(waves, rate, t + 2e-3, np.random.default_rng(1)))
        assert _claims(p) == []
        b = decode_file(p, {"buses": [{"protocol": protocol, "pins": pins}]})["parts"][0]["buses"][0]
        assert b["decoded"] and not b["fit"]["claimed"]
        ((_, items),) = b["result"].items()
        return items

    for there in (True, False):
        w = gen.Wave(1)
        (r,) = read("onewire", 1e6, {"dq": "D"}, {"D": w}, gen.onewire(w, 1e-3, b"", presence=there))
        assert (r["presence"], r["data"], r.get("text")) == (there, "", None if there else "no device")
    w = gen.Wave(1)
    (f,) = read("dali", 1e6, {"dali": "D"}, {"D": w}, gen.dali(w, 1e-2, [(0xFF08, 16, 0.02)]))
    assert (f["kind"], f["to"], f["data"]) == ("forward", "broadcast", 8)
    w = gen.Wave(0)
    (f,) = read("dcc", 1e6, {"track": "D"}, {"D": w}, gen.dcc(w, 1e-3, [[3, 0x64]]))
    assert (f["address"], f["bytes"], f["ok"]) == (3, "036467", True)
    w = gen.Wave(1)
    (f,) = read("sent", 10e6, {"data": "D"}, {"D": w}, gen.sent(w, 1e-3, [[0, 1, 2, 3, 4, 5, 6]]))
    assert (f["status"], f["data"], f["ok"]) == (0, [0, 1, 2, 3, 4, 5, 6], True)
    c, d = gen.Wave(1), gen.Wave(1)
    (k,) = read("ps2", 1e6, {"clk": "C", "data": "D"}, {"C": c, "D": d}, gen.ps2(c, d, 1e-3, b"\x1c"))
    assert (k["data"], k["ok"]) == (0x1C, True)
