"""`wireskein summary`, a loss said by the commands that read a recording, and one capture judged against checks
(`verify CAPTURE --checks`), on whichever engine runs (CI's WIRESKEIN_RUST=none too: Python's); both command lines
side by side are in test_rust_cli.py. The truth: the examples' truth files and demo_run's injected faults."""
import contextlib
import io
import json
import os
import sys
from fractions import Fraction
from pathlib import Path

import demo_run
import pytest

from wireskein import _rust, capture as wc, cli
from wireskein.runlog import square
from wireskein.verify import with_defaults

DATA = Path(__file__).resolve().parent / "data"
FINDS = _rust.built() and os.environ.get("WIRESKEIN_RUST") != "none"      # (Python's own engine finds nothing yet)


def run(*args) -> tuple[str, str, int]:
    out, err = io.StringIO(), io.StringIO()
    code, old = 0, sys.argv
    sys.argv = ["wireskein", *map(str, args)]
    try:
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            try:
                cli.main()
            except SystemExit as e:
                code = e.code if isinstance(e.code, int) else 1
                if not isinstance(e.code, int) and e.code is not None:
                    err.write(f"{e.code}\n")
    finally:
        sys.argv = old
    return out.getvalue(), err.getvalue(), code


def test_summary_of_an_example():
    f = DATA / "examples" / "mixed-0.wireskein"
    truth = json.loads((DATA / "examples" / "mixed-0.truth.json").read_text())["buses"]
    out, _, code = run("summary", f, "--json")
    doc = json.loads(out)
    assert code == 0 and doc["format"] == "wireskein-summary/1" and doc["recording"]["complete"] is True
    assert sorted(b["protocol"] for b in doc["buses"]) == sorted(b["protocol"] for b in truth)
    i2c = next(b for b in doc["buses"] if b["protocol"] == "i2c")
    assert i2c["roles"] == {"scl": "D6", "sda": "D11"} and i2c["errors"] == 0
    text, _, _ = run("summary", f)
    lines = text.splitlines()
    assert lines[0].startswith(f"{f.name}: ") and lines[0].endswith(", 12 channels, complete")
    assert any(x.startswith("i2c  confirmed  scl=D6 sda=D11  3 transactions, 0 errors") for x in lines), text
    assert lines[-1].startswith("quality: ")


def test_one_thing_is_said_as_one():
    from wireskein import summary

    bus = {"protocol": "i2c", "verdict": "confirmed", "roles": {"scl": "A"}, "params": {}, "score": 1.0, "unread": 0,
           "restored": 0, "items": {"transactions": 1}, "errors": 1}
    said = summary.text({"buses": [bus, {**bus, "items": {"transactions": 2}, "errors": 0}]})
    assert "1 transaction, 1 error" in said[0] and "2 transactions, 0 errors" in said[1]
    assert [summary._counted(1, w) for w in ("accesses", "status", "bytes")] == ["1 access", "1 status", "1 byte"]


def i2c_file(path, transactions):
    """An I2C bus written by the maker of test waveforms: (address, its address acknowledged)."""
    import numpy as np

    from wireskein import _fileformat as fileformat
    from wireskein._engine import fileio, gen
    scl, sda = gen.Wave(1), gen.Wave(1)
    gen.i2c(scl, sda, 50e-6, [{"addr": a, "rw": "write", "bytes": [0x10, 0x20 + k], "nack_at": None if ack else 0}
                              for k, (a, ack) in enumerate(transactions)], 100e3)
    cap = gen.quantize({"SCL": scl, "SDA": sda}, 5e6, 400e-6 * len(transactions) + 200e-6, np.random.default_rng(0))
    return fileformat.write(path, 5_000_000, parts=[fileformat.Part(
        [fileio.to_channel(c, cap.n_samples) for c in cap.channels], {}, 0)])


@pytest.mark.parametrize("sent,silent", [
    ([(0x44, True), (0x48, False), (0x44, True), (0x48, False)], [0x48]),
    ([(0x44, True), (0x48, False), (0x48, True), (0x44, True)], []),        # one time busy, answered later
    ([(0x44, True), *[(a, False) for a in (0x20, 0x21, 0x22, 0x23)]], []),   # a scan: each address tried
])
def test_an_address_that_never_answers_is_said(tmp_path, sent, silent):
    f = i2c_file(tmp_path / "bus.wireskein", sent)
    (b,) = json.loads(run("summary", f, "--json")[0])["buses"]
    assert b["protocol"] == "i2c" and b["items"] == {"transactions": len(sent)}, b
    assert b.get("no_answer") == ({"addr": silent} if silent else None), b
    text = run("summary", f)[0]
    assert ("no answer from 0x48" in text) == bool(silent), text
    # (and among what was found worth a look, how often and where first)
    found = {x["kind"]: x for x in b.get("findings", [])}
    if not FINDS:
        assert not found
        return
    alone = [a for a, _ in sent if not any(ok for x, ok in sent if x == a)]
    assert found.get("no_answer", {}).get("count", 0) == len(alone), b
    assert ("worth a look: no answer x4" in text) == (len(alone) == 4), text       # (more than `no_answer` lists)


def test_several_are_said_one_after_another(tmp_path):
    """Each in its lines; one that is not there is said, the others go on, and it fails."""
    f = i2c_file(tmp_path / "a.wireskein", [(0x50, True)] * 4)
    one = run("summary", f)[0]
    assert run("summary", f, f) == (f"{one}\n{one}", "", 0)
    out, err, code = run("summary", f, tmp_path / "gone.sr", f)
    assert out.count(one) == 2 and "gone.sr: no such file" in err and code == 1


def test_the_parts_on_a_bus_are_said(tmp_path):
    """Those known by what they said: a flash by its ID on SPI, an ADXL345 by its own at 0x53."""
    import numpy as np

    from wireskein import _fileformat as fileformat
    from wireskein._engine import fileio, gen
    lines = {k: gen.Wave(int(k in ("CS", "SCL", "SDA"))) for k in ("SCK", "MOSI", "MISO", "CS", "SCL", "SDA")}
    frames = [(b"\x9f\0\0\0", b"\0\xef\x40\x18"), (b"\x06", b"\0"), (b"\x05\0", b"\0\x02")] * 2
    gen.spi(lines["SCK"], lines["MOSI"], lines["MISO"], lines["CS"], 50e-6, frames, 1e6)
    ask = [{"addr": 0x53, "rw": "write", "bytes": [0]}, {"addr": 0x53, "rw": "read", "bytes": [0xE5]}]
    end = gen.i2c(lines["SCL"], lines["SDA"], 50e-6, ask * 3, 400e3)
    cap = gen.quantize(lines, 20e6, end + 1e-4, np.random.default_rng(0))
    f = fileformat.write(tmp_path / "parts.wireskein", 20_000_000, parts=[fileformat.Part(
        [fileio.to_channel(c, cap.n_samples) for c in cap.channels], {}, 0)])
    got = {b["protocol"]: b.get("devices") for b in json.loads(run("summary", f, "--json")[0])["buses"]}
    assert got == {"spi": [{"device": "SPI NOR flash"}], "i2c": [{"device": "ADXL345", "address": 0x53}]}
    text = run("summary", f)[0]
    assert "mosi=MOSI with SPI NOR flash  " in text and "sda=SDA with ADXL345 0x53  " in text, text


def test_what_was_measured_is_said(tmp_path):
    """The last of each value, of two parts on one I2C (SHT4x, their checks held); of a DHT."""
    import numpy as np

    from wireskein import _fileformat as fileformat
    from wireskein import summary
    from wireskein._engine import fileio, gen

    def crc(b):
        c = 0xFF
        for x in b:
            c ^= x
            for _ in range(8):
                c = (c << 1 ^ (0x31 if c & 0x80 else 0)) & 0xFF
        return c

    def ask(addr, t, rh):
        t, rh = round((t + 45) / 175 * 65535).to_bytes(2, "big"), round((rh + 6) / 125 * 65535).to_bytes(2, "big")
        return [{"addr": addr, "rw": "write", "bytes": [0xFD]},
                {"addr": addr, "rw": "read", "bytes": [*t, crc(t), *rh, crc(rh)]}]
    lines = {k: gen.Wave(1) for k in ("SCL", "SDA")}
    asks = ask(0x44, 20, 40) + ask(0x44, 25, 50) + ask(0x45, 30, 60)
    end = gen.i2c(lines["SCL"], lines["SDA"], 50e-6, asks, 400e3)
    cap = gen.quantize(lines, 20e6, end + 1e-4, np.random.default_rng(0))
    f = fileformat.write(tmp_path / "two.wireskein", 20_000_000, parts=[fileformat.Part(
        [fileio.to_channel(c, cap.n_samples) for c in cap.channels], {}, 0)])
    (b,) = json.loads(run("summary", f, "--json")[0])["buses"]
    got = [(v["address"], v["name"], round(v["value"]), v["unit"]) for v in b["measured"]]
    assert got == [(0x44, "temperature", 25, "°C"), (0x44, "humidity", 50, b["measured"][1]["unit"]),
                   (0x45, "temperature", 30, "°C"), (0x45, "humidity", 60, b["measured"][3]["unit"])], got
    text = run("summary", f)[0]
    assert ", last SHT4x 0x44: temperature 25" in text and ", SHT4x 0x45: temperature 30" in text, text

    rows = [{"t": 21.0, "rh": 40.0, "checksum_ok": True}, {"t": 21.5, "rh": 48.2, "checksum_ok": True},
            {"t": 99.0, "rh": 0.0, "checksum_ok": False}]
    assert summary.measured_text(summary.measured("dht", {"readings": rows}, None)) == \
        "temperature 21.5 °C, humidity 48.2 %"


def test_a_can_node_with_nobody_to_acknowledge_it_is_said():
    f = DATA / "can_truth" / "can_B_no_ack.wireskein"
    (b,) = json.loads(run("summary", f, "--json")[0])["buses"]
    assert b["protocol"] == "can" and b["no_answer"] == {"frames": 57}, b
    assert "nobody acknowledges" in run("summary", f)[0]


def uart_file(path, baud, **settings):
    """A line of text at `baud`, 20 MS/s, written by the maker of test waveforms."""
    import numpy as np

    from wireskein import _fileformat as fileformat
    from wireskein._engine import fileio, gen
    tx = gen.Wave(1)
    end = gen.uart(tx, 1e-4, b"boot ok, 25.4 C\r\n", baud, **settings)
    cap = gen.quantize({"TX": tx}, 20e6, end + 2e-4, np.random.default_rng(0))
    return fileformat.write(path, 20_000_000, parts=[fileformat.Part(
        [fileio.to_channel(c, cap.n_samples) for c in cap.channels], {}, 0)])


@pytest.mark.parametrize("baud,usual", [
    (108300, {"baud": 115200, "percent": -6.0}),
    (9900, {"baud": 9600, "percent": 3.1}),
    (115200, None), (116500, None),      # the usual rate; what clocks differ by
    (76800, None), (100000, None),       # rates used on purpose
])
def test_a_uart_off_the_usual_rate_is_said(tmp_path, baud, usual):
    f = uart_file(tmp_path / "tx.wireskein", baud)
    (b,) = json.loads(run("summary", f, "--json")[0])["buses"]
    assert b["protocol"] == "uart" and abs(b["params"]["baud"] / baud - 1) < 0.002, b
    got = b.get("off_usual")
    assert (got and got["baud"]) == (usual and usual["baud"]), b
    text = run("summary", f)[0]
    if usual:
        assert abs(got["percent"] - usual["percent"]) <= 0.11, b
        assert f" % {'slower' if usual['percent'] < 0 else 'faster'} than {usual['baud']}" in text, text
    else:
        assert " than " not in text, text


@pytest.mark.parametrize("settings,said", [
    ({}, "9600 baud  "), ({"data_bits": 7, "parity": "even"}, "9600 baud 7E1  "), ({"parity": "odd"}, "9600 baud 8O1  "),
])
def test_a_uart_s_characters_are_said_where_not_8n1(tmp_path, settings, said):
    text = run("summary", uart_file(tmp_path / "tx.wireskein", 9600, **settings))[0]
    assert said in text, text


def test_a_loss_is_said_and_fails(tmp_path):
    n = 4000
    parts = [wc.Part(n, [wc.logic("D0", 0, [100 * (k + 1), 100 * (k + 1) + 50], n)]) for k in range(2)]
    f = wc.write(tmp_path / "lost.wireskein", wc.Capture(Fraction(1_000_000), parts, layout="segments", lost=[
        {"after_part": 0, "reason": "a test", "ticks": 7, "stopped": False}]))
    for args in (["summary"], ["analyze"]):
        out, err, code = run(args[0], f, *args[1:])
        assert code == 1 and out and "INCOMPLETE: 1 loss, 7 ticks lost against 8000 taken" in err, (args, err)
    # survey reads one part: a capture stopped by its loss
    one = wc.write(tmp_path / "stopped.wireskein", wc.Capture(Fraction(1_000_000), parts[:1], lost=[
        {"after_part": 0, "reason": "a test", "stopped": True}]))
    out, err, code = run("survey", one)
    assert code == 1 and out and "INCOMPLETE: 1 loss" in err and "stopped there" in err, err
    doc = json.loads(run("summary", f, "--json")[0])
    assert doc["recording"]["complete"] is False and doc["recording"]["lost"][0]["ticks"] == 7


def test_a_check_left_short_takes_its_builders_defaults():
    x = {"kind": "square", "pin": "PA1", "freq_hz": 1000.0, "duty": 0.5}
    assert with_defaults(x) == square("PA1", 1000.0, 0.5)
    assert with_defaults({**x, "freq_rel": 0.1})["freq_rel"] == 0.1
    assert with_defaults({"kind": "square", "pin": "PA1"}) == {"kind": "square", "pin": "PA1"}   # freq_hz needed
    assert with_defaults({"kind": "nothing"}) == {"kind": "nothing"}


@pytest.fixture(scope="module")
def demo(tmp_path_factory):
    out = tmp_path_factory.mktemp("run1")
    demo_run.main(out)
    return out


def test_one_capture_against_checks(demo, tmp_path):
    cap = demo / "c0003.wireskein"                # duty=192 written with a duty of 0.7 (demo_run's injected fault)
    checks = [{"kind": "square", "pin": "PA1", "freq_hz": 1003.5, "duty": 0.7}, {"kind": "only_moving",
                                                                                "pins": ["PA1"]}]
    out, _, code = run("verify", cap, "--checks", json.dumps(checks), "--junit", tmp_path / "j.xml")
    assert code == 0 and out.splitlines()[-1] == "2 ok, 0 ng, 0 unchecked, 0 measured (1 segments, 1 captures)"
    assert out.splitlines()[0].startswith(f"OK  c0003  square  {cap}  ")
    assert '<testsuite name="wireskein verify c0003.wireskein"' in (tmp_path / "j.xml").read_text()
    (tmp_path / "c.json").write_text(json.dumps({"checks": [{**checks[0], "duty": 0.75}]}))
    out, _, code = run("verify", cap, "--checks", f"@{tmp_path / 'c.json'}", "--quiet")
    assert code == 1 and out.splitlines()[0].startswith(f"NG  c0003  square  {cap}  duty 0.6999 vs 0.7500")
    out, _, code = run("verify", demo, "--quiet", "--junit", tmp_path / "r.xml", "--suite", "nightly")
    assert code == 1 and len(out.splitlines()) == 5 and not out.startswith("OK")
    assert '<testsuite name="nightly"' in (tmp_path / "r.xml").read_text()
