"""An SPI of a command or two, a JTAG without an instruction: too little to tell them by, so read by their lines' names
where they say what they are (the verdict `named`), and by hand."""
import numpy as np
import pytest

from wireskein import _engines, decode, summary
from wireskein._engine import gen

pytestmark = pytest.mark.skipif(not _engines._rust.built(), reason="the Rust core's alone")
NAMES = ("CLK", "MOSI", "MISO", "CS#")


@pytest.fixture(autouse=True)
def _rust_core(monkeypatch):
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    monkeypatch.setenv(_engines.ENGINE_ENV, "rust")


def _cap(frames, names=NAMES, mode=0, beside=None):
    waves = [gen.Wave(mode >> 1), gen.Wave(0), gen.Wave(0), gen.Wave(1)]
    end = gen.spi(*waves, 1e-3, frames, 1e6, mode=mode)
    lines = dict(zip(names, waves))
    if beside:
        beside(lines, end)
    return gen.quantize(lines, 24e6, end + 1e-3, np.random.default_rng(1))


def _named(cap, hints=None):
    doc = decode.export(decode.analyze(cap, hints), cap)
    return [c for c in doc["claims"] if c["verdict"] == "named"]


STATUS = [(b"\x05\x00", b"\x00\x03")]
ONE = [STATUS, [(b"\x06", b"\x00")]]


@pytest.mark.parametrize("frames", ONE)
@pytest.mark.parametrize("names", [NAMES,
                                   ("SPI1_SCK", "SPI1_MOSI", "SPI1_MISO", "SPI1_NSS"), ("clk", "di", "do", "/cs"),
                                   ("SCK", "MOSI", "MISO", "CS0")])
def test_a_command_is_read_by_the_names(frames, names):
    (c,) = _named(_cap(frames, names))
    assert c["protocol"] == "spi"
    assert c["roles"] == dict(zip(("clk", "mosi", "miso", "cs"), names))
    (t,) = c["result"]["transfers"]
    assert (t[names[1]], t[names[2]]) == (frames[0][0].hex(), frames[0][1].hex())


def test_names_that_do_not_say_whose_they_are():
    (c,) = _named(_cap(STATUS, ("SCK", "SDI", "SDO", "CS")))
    assert c["roles"] == {"clk": "SCK", "data0": "SDI", "data1": "SDO", "cs": "CS"}
    assert c["params"]["direction"] == "unknown"


@pytest.mark.parametrize("names", [("D0", "D1", "D2", "D3"), ("SCL", "SDA", "TX", "RX")])
def test_other_names_say_nothing(names):
    assert not _named(_cap(STATUS, names))


def test_it_can_be_turned_off():
    assert not _named(_cap(STATUS), {"names": False})
    assert not _named(_cap(STATUS), {"protocols": ["i2c"]})


def test_what_the_signal_says_goes_before_the_names():
    """A serial line whose name is a clock's; an SPI that says enough."""
    def text(lines, end):
        lines["CLK2"], lines["DIN2"] = gen.Wave(1), gen.Wave(0)
        gen.uart(lines["CLK2"], 1e-3, b"The quick brown fox jumps over the lazy dog", 115200)
        for k in range(40):
            lines["DIN2"].set(1e-3 + k * 90e-6, k + 1 & 1)
    cap = _cap(STATUS, beside=text)
    doc = decode.export(decode.analyze(cap), cap)
    assert {c["protocol"]: c["verdict"] == "named" for c in doc["claims"]} == {"uart": False, "spi": True}
    rng = np.random.default_rng(3)
    cap = _cap([(rng.bytes(8), rng.bytes(8)) for _ in range(20)])
    assert [c["verdict"] for c in decode.export(decode.analyze(cap), cap)["claims"]] == ["confirmed"]


@pytest.mark.parametrize("mode", range(4))
def test_by_hand_without_a_mode(mode, tmp_path):
    decode._save(tmp_path / "a.wireskein", _cap(STATUS, ("D0", "D1", "D2", "D3"), mode))
    pins = {"clk": "D0", "mosi": "D1", "miso": "D2", "cs": "D3"}
    doc = decode.decode_file(tmp_path / "a.wireskein", {"buses": [{"protocol": "spi", "pins": pins}]})
    (t,) = doc["parts"][0]["buses"][0]["result"]["transfers"]
    assert (t["D1"], t["D2"]) == ("0500", "0003")


@pytest.mark.parametrize("names,roles", [
    (("CLK", "MOSI", "MISO", "CS"), {"mosi": "MOSI", "miso": "MISO"}),
    (("CLK", "DI", "D7", "CS"), {"mosi": "DI", "miso": "D7"}),          # (one named tells the other)
    (("D0", "D1", "D2", "D3"), {"data0": "D1", "data1": "D2"}),
    (("CLK", "MOSI1", "MOSI2", "CS"), {"data0": "MOSI1", "data1": "MOSI2"})])
@pytest.mark.parametrize("engine", ["rust", "python"])
def test_which_line_sends_by_the_names(engine, names, roles, monkeypatch):
    """Random both ways: the signal does not say who sends."""
    monkeypatch.setenv(_engines.ENGINE_ENV, engine)
    rng = np.random.default_rng(3)
    cap = _cap([(rng.bytes(8), rng.bytes(8)) for _ in range(20)], names)
    (c,) = decode.export(decode.analyze(cap), cap)["claims"]
    assert c["verdict"] == "confirmed"
    assert {r: ln for r, ln in c["roles"].items() if r not in ("clk", "cs")} == roles
    assert c["params"]["direction"] == ("names" if "mosi" in roles else "unknown")


def test_the_summary_says_so(tmp_path):
    from wireskein.cli import _summary_of_file
    path = tmp_path / "a.wireskein"
    decode._save(path, _cap(STATUS))
    s = _summary_of_file(path, None, None, None)
    assert any(line.startswith("spi  as named  ") for line in summary.text(s))


def _jtag(names):
    """A debugger asking one register again and again: DR scans alone."""
    scans = [{"type": "DR", "bits": 35, "tdi": 0x200000005, "tdo": 0x180000001}] * 6
    w = [gen.Wave(0) for _ in range(4)]
    end = gen.jtag(*w, 10e-6, scans, 1e6)
    return gen.quantize(dict(zip(names, w)), 24e6, end + 1e-4, np.random.default_rng(1))


JTAG = ("TCK", "TMS", "TDI", "TDO")


def test_a_jtag_without_an_instruction_is_read_by_the_names():
    (c,) = _named(_jtag(JTAG))
    assert c["protocol"] == "jtag" and c["roles"] == dict(zip(("tck", "tms", "tdi", "tdo"), JTAG))
    assert [(s["type"], s["bits"], s["tdi"], s["tdo"]) for s in c["result"]["scans"]] == \
        [("DR", 35, "200000005", "180000001")] * 6
    assert not _named(_jtag(("D0", "D1", "D2", "D3")))


def test_a_jtag_without_an_instruction_is_read_by_hand(tmp_path):
    pins = dict(zip(("tck", "tms", "tdi", "tdo"), ("D0", "D1", "D2", "D3")))
    decode._save(tmp_path / "a.wireskein", _jtag(tuple(pins.values())))
    doc = decode.decode_file(tmp_path / "a.wireskein", {"buses": [{"protocol": "jtag", "pins": pins}]})
    (b,) = doc["parts"][0]["buses"]
    assert [s["tdo"] for s in b["result"]["scans"]] == ["180000001"] * 6
