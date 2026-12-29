"""A bus a spec names that does not read: what its lines do read as is told beside it (`reads_as`) - SCL and SDA the
wrong way round, a UART's baud that is not the line's, another protocol; nothing where nothing is found. Both
engines."""
import json
import re

import numpy as np
import pytest
from test_cli_contract import CLIS, run

from wireskein._engine import gen
from wireskein._engine.srio import write_sr
from wireskein.decode import decode_file


@pytest.fixture(params=["none", "rust"])
def engine(request, monkeypatch):
    if request.param == "rust":
        from wireskein import _engines
        if not _engines._rust.built():
            pytest.skip("the Rust core is not built")
        monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    else:
        monkeypatch.setenv("WIRESKEIN_RUST", "none")
    return request.param


@pytest.fixture
def recording(tmp_path):
    scl, sda, tx = gen.Wave(1), gen.Wave(1), gen.Wave(1)
    t = 1e-3
    for i in range(12):
        t = gen.i2c(scl, sda, t, [{"addr": 0x50, "rw": "write", "bytes": bytes([i, 3 * i])},
                                  {"addr": 0x50, "rw": "read", "bytes": b"\x12\x34"}], 100e3) + 1e-3
    u = gen.uart(tx, 1e-3, b"temperature 21.5 C, all is well\r\n" * 4, 115200)
    p = tmp_path / "x.sr"
    write_sr(p, gen.quantize({"SCL": scl, "SDA": sda, "TX": tx, "idle": gen.Wave(1)}, 4e6, max(t, u) + 1e-3,
                             np.random.default_rng(1)))
    return p


def bus(p, protocol, pins, **more):
    return decode_file(p, {"buses": [{"protocol": protocol, "pins": pins, **more}]})["parts"][0]["buses"][0]


def test_the_lines_of_a_bus_not_read_are_told(engine, recording):
    b = bus(recording, "i2c", {"scl": "SDA", "sda": "SCL"})
    assert not b["decoded"]
    (c,) = b["reads_as"]
    assert (c["protocol"], c["roles"], c["verdict"]) == ("i2c", {"scl": "SCL", "sda": "SDA"}, "confirmed")
    b = bus(recording, "uart", {"data": "TX"}, params={"baud": 9600})
    assert not b["decoded"]
    (c,) = b["reads_as"]
    assert (c["protocol"], c["roles"]) == ("uart", {"data": "TX"})
    assert abs(c["params"]["baud"] / 115200 - 1) < 0.01
    # another protocol on it
    (c,) = bus(recording, "onewire", {"dq": "TX"})["reads_as"]
    assert c["protocol"] == "uart"


def test_a_bus_that_hardly_read_is_told_too(engine, tmp_path):
    """An SPI's clock and data the wrong way round reads some frames of its own: most of the changes left unread."""
    clk, mosi, cs, t = gen.Wave(0), gen.Wave(0), gen.Wave(1), 1e-3
    for i in range(8):
        t = gen.spi(clk, mosi, None, cs, t, [(bytes([0x9F, i, 0x55, 0xF0]), b"")], 1e6) + 1e-4
    p = tmp_path / "x.sr"
    write_sr(p, gen.quantize({"CLK": clk, "MOSI": mosi, "CS": cs}, 2e7, t + 1e-3, np.random.default_rng(1)))
    b = bus(p, "spi", {"clk": "MOSI", "mosi": "CLK", "cs": "CS"})
    (c,) = b["reads_as"]
    assert (c["protocol"], c["roles"]) == ("spi", {"clk": "CLK", "mosi": "MOSI", "cs": "CS"})
    assert "reads_as" not in bus(p, "spi", {"clk": "CLK", "mosi": "MOSI", "cs": "CS"})


def test_nothing_is_told_where_nothing_is_found(engine, recording):
    b = bus(recording, "uart", {"data": "idle"})
    assert not b["decoded"] and "reads_as" not in b
    b = bus(recording, "i2c", {"scl": "SCL", "sda": "SDA"})
    assert b["decoded"] and "reads_as" not in b


@pytest.mark.parametrize("cli", CLIS)
def test_the_command_line_says_it(cli, recording):
    def said(protocol, pins, **more):
        spec = {"buses": [{"protocol": protocol, "pins": pins, **more}]}
        code, out, err = run(cli, "decode", recording, "--spec", json.dumps(spec))
        assert code == 0 and "reads_as" in json.loads(out)["parts"][0]["buses"][0], err
        return err.splitlines()[-2:]
    assert said("i2c", {"scl": "SDA", "sda": "SCL"}) == [
        "i2c(scl=SDA, sda=SCL): not read", "  its lines read as i2c(scl=SCL, sda=SDA) confirmed"]
    a, b = said("uart", {"data": "TX"}, params={"baud": 9600})
    assert a.startswith("uart(data=TX): not read: ")
    assert re.fullmatch(r"  its lines read as uart\(data=TX\) at 115\d\d\d baud confirmed", b)


@pytest.mark.parametrize("cli", CLIS)
def test_a_hint_nothing_reads_as_is_told(cli, recording):
    def notes(hint, *more):
        hint = hint if isinstance(hint, str) else json.dumps(hint)
        code, _, err = run(cli, "analyze", recording, "--hint", hint, *more)
        assert code == 0
        return [x.split(": not as given")[0] for x in err.splitlines() if x.startswith("note: ")]
    swapped = {"SCL": {"protocol": "i2c", "role": "sda"}, "SDA": {"protocol": "i2c", "role": "scl"}}
    assert notes({"pins": swapped}) == ["note: --hint: no i2c read on SCL (sda), SDA (scl)"]
    assert "note: --hint: no i2c read on SCL (sda), SDA (scl): " in run(
        cli, "summary", recording, "--hint", json.dumps({"pins": swapped}))[2]
    slow = {"TX": {"protocol": "uart", "baud": 9600}}
    assert notes({"pins": slow}) == ["note: --hint: no uart read on TX (9600 baud)"]
    assert notes({"buses": [{"protocol": "spi", "pins": {"clk": "SCL", "mosi": "TX"}}]}) == [
        "note: --hint: no spi read on SCL (clk), TX (mosi)"]
    # as given, or no line named: nothing to tell; nor of a window, which holds a part of what was read
    right = {"SCL": {"protocol": "i2c", "role": "scl"}, "SDA": {"protocol": "i2c", "role": "sda"}}
    assert notes({"pins": right}) == notes("i2c") == notes("can") == []
    assert notes({"pins": swapped}, "--window", "0", "0.001") == []
