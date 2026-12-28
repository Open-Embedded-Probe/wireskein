"""`ws decode`: the declared buses decoded with exactly their roles, however weak the evidence, every part on its
own, with what was not read (uninterpreted, undeclared) and what was not seen (lost) beside them."""

import json
import subprocess
import sys

import numpy as np
import pytest

from wireskein import _fileformat as fileformat
from wireskein.decode import FORMAT, analyze_file, decode_file
from wireskein._engine import fileio, gen

SPEC = {"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}}], "lines": ["DRDY"]}


def _part(tx, junk=False, drdy=None, other=None):
    scl, sda, d, x = gen.Wave(1), gen.Wave(1), gen.Wave(0), gen.Wave(0)
    gen.i2c(scl, sda, 50e-6, tx, 100e3)
    if junk:                                       # SCL clocked with SDA high: no START, nothing to read
        for k in range(8):
            scl.set(600e-6 + k * 10e-6, 0)
            scl.set(605e-6 + k * 10e-6, 1)
    if drdy:
        d.set(drdy, 1)
        d.set(drdy + 20e-6, 0)
    if other:
        x.set(other, 1)
        x.set(other + 5e-6, 0)
    cap = gen.quantize({"SCL": scl, "SDA": sda, "DRDY": d, "X": x}, 1e6, 1e-3, np.random.default_rng(0))
    return [fileio.to_channel(c, cap.n_samples) for c in cap.channels]


def _file(path, lost=None):
    parts = [fileformat.Part(_part([{"addr": 0x44, "rw": "write", "bytes": [0x24, 0x00]}], junk=True, drdy=900e-6,
                                   other=950e-6), {"start_ns": 5_000_000}, 0),
             fileformat.Part(_part([{"addr": 0x44, "rw": "read", "bytes": [0x66, 0x21]}]), {"start_ns": 9_000_000},
                             3000)]
    return fileformat.write(path, 1_000_000, parts=parts, layout="timeline", lost=lost)


def test_declared_buses_every_part_and_what_was_not_read(tmp_path):
    lost = [{"after_part": 0, "reason": "probe dropped a segment (no room)", "ticks": 2000}]
    doc = decode_file(_file(tmp_path / "c.wireskein", lost), SPEC)
    assert doc["format"] == FORMAT and doc["spec"]["buses"][0]["pins"] == {"scl": "SCL", "sda": "SDA"}
    c = doc["capture"]
    assert c["complete"] is False and c["lost"][0]["ticks"] == 2000 and c["parts"] == 2 and len(c["sha256"]) == 64
    p0, p1 = doc["parts"]
    assert (p0["tick0"], p0["start_ns"], p1["tick0"], p1["start_ns"]) == (0, 5_000_000, 3000, 9_000_000)
    b0, b1 = p0["buses"][0], p1["buses"][0]
    assert b0["decoded"] and b0["fit"]["claimed"] is False             # one transfer: too little for analyze
    t = b0["result"]["transactions"]
    assert [(x["addr"], x["rw"], x["bytes"], x["start_cond"], x["end_cond"]) for x in t] == [(0x44, "write", "2400", "S", "P")]
    assert b1["result"]["transactions"][0]["bytes"] == "6621"
    # the clocks without a START: activity on the bus's pins that no item covers
    assert [(u["s"], u["edges"]) for u in b0["uninterpreted"]] == [(600, 16)] and b1["uninterpreted"] == []
    assert p0["lines"] == [{"pin": "DRDY", "initial": 0, "edges": [900, 920]}]
    assert p0["undeclared"] == [{"pin": "X", "edges": 2, "s": 950, "e": 955, "bursts": 1}] and p1["undeclared"] == []


def test_a_bus_that_is_not_there(tmp_path):
    p = _file(tmp_path / "c.wireskein")
    with pytest.raises(ValueError, match="pins not in the capture: CS"):
        decode_file(p, {"buses": [{"protocol": "spi", "pins": {"clk": "SCL", "mosi": "SDA", "cs": "CS"}}]})
    with pytest.raises(ValueError, match="spec: a bus: no key pin, did you mean pins"):
        decode_file(p, {"buses": [{"protocol": "spi", "pin": {"clk": "SCL", "mosi": "SDA"}}]})
    with pytest.raises(ValueError, match="hints: no key protocol, did you mean protocols"):
        analyze_file(p, {"protocol": ["spi"]})
    # pins there but no such bus on them: said, not left out
    doc = decode_file(p, {"buses": [{"protocol": "spi", "pins": {"clk": "DRDY", "mosi": "X"}}]})
    b = doc["parts"][1]["buses"][0]
    assert b["decoded"] is False and b["result"] == {}


def test_a_role_the_protocol_does_not_have_is_said(tmp_path):
    # a clocked bus is grouped by its roles: names it does not have hint nothing (read here only because the lines
    # alone show the bus), and the document says which roles it has
    p = _file(tmp_path / "c.wireskein")
    doc = decode_file(p, {"buses": [{"protocol": "i2c", "pins": {"clock": "SCL", "data": "SDA"}}]})
    b = doc["parts"][1]["buses"][0]
    assert b["roles_unknown"] == {"given": ["clock", "data"], "roles": ["scl", "sda"]}
    assert "roles_unknown" not in decode_file(p, SPEC)["parts"][1]["buses"][0]
    r = subprocess.run([sys.executable, "-m", "wireskein", "decode", str(p), "--spec",
                        json.dumps({"buses": [{"protocol": "i2c", "pins": {"clock": "SCL", "data": "SDA"}}]}),
                        "--out", str(tmp_path / "a.json")], capture_output=True, text=True, check=True)
    assert "i2c(clock=SCL, data=SDA): clock, data not a role of i2c (its roles: scl, sda)" in r.stderr


def test_a_pin_two_protocols_name_is_read_as_each(tmp_path):
    # one line read as two protocols (a debug line that changes protocol: RVSWD, then SWIO): each bus is read, the
    # one named first as well as the other (a pin's hint is one protocol's)
    p = _file(tmp_path / "c.wireskein")
    spec = {"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}},
                      {"protocol": "uart", "pins": {"data": "SDA"}}]}
    doc = decode_file(p, spec)
    b = doc["parts"][1]["buses"][0]
    assert b["decoded"] and b["result"]["transactions"][0]["bytes"] == "6621"
    assert [x["protocol"] for x in doc["parts"][1]["buses"]] == ["i2c", "uart"]


def test_cli(tmp_path):
    p = _file(tmp_path / "c.wireskein")
    (tmp_path / "spec.json").write_text(json.dumps(SPEC))
    out = tmp_path / "analysis.json"
    subprocess.run([sys.executable, "-m", "wireskein", "decode", str(p), "--spec", str(tmp_path / "spec.json"),
                    "--out", str(out)], check=True)
    doc = json.loads(out.read_text())
    assert doc["format"] == FORMAT and doc["capture"]["complete"] is True and "lost" not in doc["capture"]


def test_analyze_is_the_same_family_of_document(tmp_path):
    from wireskein.decode import analyze_file
    lost = [{"after_part": 0, "reason": "probe dropped a segment (no room)", "ticks": 2000}]
    doc = analyze_file(_file(tmp_path / "c.wireskein", lost), {"protocols": ["i2c"]})
    assert doc["format"] == FORMAT and doc["hints"] == {"protocols": ["i2c"]} and doc["capture"]["complete"] is False
    assert [(p["part"], p["tick0"], p["start_ns"]) for p in doc["parts"]] == [(0, 0, 5_000_000), (1, 3000, 9_000_000)]
    assert all("claims" in p for p in doc["parts"])                    # each part analysed on its own
    with pytest.raises(ValueError, match="--part"):
        analyze_file(tmp_path / "c.wireskein", window_s=(0, 0.0005))
    one = analyze_file(tmp_path / "c.wireskein", window_s=(0, 0.0005), part=1)
    assert [p["part"] for p in one["parts"]] == [1] and one["parts"][0]["window"] == [0, 500]


# ---------------- the analog channels a spec names ----------------

def _volts(path, texts, swing=1.8, gap=5000):
    """RX, a UART at 9600 written as an ADC of 200 kS/s sees it (0 V and `swing`, 40 mV of noise), a part a text (b"":
    the line at rest), beside a sine on S and a logic line D0 with RX's own levels."""
    rate, per = 200_000, 200_000 / 9600
    rng = np.random.default_rng(1)
    parts, tick0 = [], 0
    for text in texts:
        bits = [1] * 20 + [b for x in text for b in (0, *((x >> k) & 1 for k in range(8)), 1)] + [1] * 20
        n = int(len(bits) * per)
        lv = np.array(bits, np.uint8)[np.minimum((np.arange(n) / per).astype(int), len(bits) - 1)]
        sine = 1.65 + 1.6 * np.sin(np.arange(n) / 70)
        parts.append(fileformat.Part([
            fileformat.Channel("D0", fileformat.pack(lv.tobytes()), n),
            fileformat.analog_volts("RX", (lv * swing + rng.normal(0, 0.04, n)).tolist(), rate),
            fileformat.analog_volts("S", sine.tolist(), rate)], {}, tick0))
        tick0 += n + gap
    return fileformat.write(path, rate, parts=parts, layout="timeline")


def _uart_on(pin, **more):
    return {"buses": [{"protocol": "uart", "pins": {"data": pin}}], **more}


def _texts(doc):
    return [p["buses"][0]["result"].get("lines", []) for p in doc["parts"]]


@pytest.fixture(params=["none", None], ids=["python", "default"])
def either(request, monkeypatch):
    """Python's engine alone, and whatever runs by default (the Rust core where it is built)."""
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    if request.param:
        monkeypatch.setenv("WIRESKEIN_RUST", request.param)


def test_an_analog_channel_the_spec_names_is_read(either, tmp_path):
    f = _volts(tmp_path / "v.wireskein", [b"hello volts\n", b"", b"and again\n"])
    doc = decode_file(f, _uart_on("RX"))
    assert _texts(doc) == [["hello volts"], [], ["and again"]]
    at = [p["thresholds_found"]["RX"] for p in doc["parts"]]
    assert all(0.2 < lo < hi < 1.6 for lo, hi in at) and at[1] == at[0]      # at rest: read at the first part's
    assert "thresholds" not in doc["spec"]
    # the levels a logic line beside it has are no reason to leave it out: it was asked for
    assert "thresholds_found" not in decode_file(f, _uart_on("D0"))["parts"][0]


def test_an_analog_channel_at_the_volts_given(either, tmp_path):
    f = _volts(tmp_path / "v.wireskein", [b"hello volts\n"])
    for th in (0.9, [0.6, 1.2]):
        doc = decode_file(f, _uart_on("RX", thresholds={"RX": th}))
        assert _texts(doc) == [["hello volts"]] and doc["spec"]["thresholds"] == {"RX": th}
        assert "thresholds_found" not in doc["parts"][0]
    # over the signal: never crossed, nothing read
    assert _texts(decode_file(f, _uart_on("RX", thresholds={"RX": 2.5}))) == [[]]
    for th, why in (({"RX": "high"}, "give V or"), ({"RX": [1.2, 0.6]}, "low must be <= high"), ({"NO": 1.0}, "not an analog channel"),
                    ({"D0": 1.0}, "not an analog channel")):
        with pytest.raises(ValueError, match=why):
            decode_file(f, _uart_on("RX", thresholds=th))


def test_an_analog_channel_with_no_two_levels_asks_for_volts(either, tmp_path):
    f = _volts(tmp_path / "v.wireskein", [b"hello volts\n"])
    with pytest.raises(ValueError, match="S: an analog channel, no two levels.*--threshold S=V"):
        decode_file(f, _uart_on("S"))


def test_the_spec_s_split_is_used(either, tmp_path):
    f = _volts(tmp_path / "v.wireskein", [b"one line of many\n" * 40])
    spec = _uart_on("D0", split={"max_edges": 1000, "min_edges": 200})
    doc = decode_file(f, spec)
    assert doc["parts"][0]["split"]["pieces"] and doc["spec"]["split"] == spec["split"]
    assert "split" not in decode_file(f, spec, split="off")["parts"][0]
    assert "split" not in decode_file(f, _uart_on("D0"))["parts"][0]
