import json
import subprocess
import sys

import pytest

from wireskein import _fileformat as fileformat
from wireskein.runlog import FORMAT, Recorder, level


def test_runlog_imports_only_the_standard_library():
    code = "import sys, wireskein.runlog; print('numpy' in sys.modules)"
    out = subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, check=True).stdout
    assert out.strip() == "False"


def test_run_json_layout(tmp_path):
    rec = Recorder(tmp_path, target="demo")
    with rec.section(1, "t", expect=[level("P0", 0)]):
        rec.command("PING")
        rec.reply("PONG")
        rec.note("hello")
        t = rec.armed()
        rec.capture(t, 1e6, interleaved=bytes(100), names=["P0"], start_us=12, time_base_slipped=True)
    doc = json.loads(rec.close().read_text())
    assert doc["format"] == FORMAT
    assert doc["meta"] == {"target": "demo"}
    assert [e["src"] for e in doc["log"]] == ["marker", "host", "dut", "note", "marker"]
    c = doc["captures"][0]
    assert c["file"] == "c0001.wireskein" and c["channels"] == ["P0"] and isinstance(c["host_ns"], int) and c["host_ns"] <= doc["log"][-1]["host_ns"]
    head, (ch,) = fileformat.read(tmp_path / "c0001.wireskein")
    assert head["meta"] == {"start_us": 12, "time_base_slipped": True}
    assert (ch.name, ch.n, ch.step, fileformat.unpack(ch)) == ("P0", 100, 1, bytes(100))
    assert list(doc["expect"]) == ["t"]


def test_repeated_headings_keep_their_own_expectations(tmp_path):
    rec = Recorder(tmp_path)
    with rec.section(1, "t"):
        for v in (0, 1, 0):
            with rec.section(2, "hold", expect=[level("P", v)]):
                pass
        with rec.section(2, "once", expect=[level("P", 1)]):
            pass
    with rec.section(1, "t"):
        with rec.section(2, "hold", expect=[level("P", 1)]):
            pass
    doc = json.loads(rec.close().read_text())
    assert list(doc["expect"]) == ["t/hold", "t/hold[1]", "t/hold[2]", "t/once", "t[1]/hold"]   # repeats: [1], [2], ...
    assert [spec["checks"][0]["value"] for spec in doc["expect"].values()] == [0, 1, 0, 1, 1]


def test_a_closed_run_refuses_more(tmp_path):
    from wireskein.runlog import Recorder
    rec = Recorder(tmp_path)
    rec.note("x")
    rec.close()
    for call in (lambda: rec.note("late"), lambda: rec.heading(1, "t"), lambda: rec.close(),
                 lambda: rec.capture(rec.armed(), 1000, interleaved=bytes(8), names=["P0"])):
        with pytest.raises(RuntimeError, match="closed"):
            call()


def test_a_whole_capture_is_added_with_its_parts_and_losses(tmp_path):
    from fractions import Fraction
    from wireskein import capture as wc, verify
    from wireskein.runlog import Recorder, pulses
    a = wc.Channel("P0", wc.pack(bytes([0, 1, 0, 0] * 4)), 16)
    cap = wc.Capture(Fraction(1000), [wc.Part(16, [a], {"start_ns": 1}, 0), wc.Part(16, [a], {"start_ns": 2}, 40)],
                     lost=[{"after_part": 0, "reason": "probe dropped a segment", "ticks": 24}])
    rec = Recorder(tmp_path / "run")
    with rec.section(1, "t", expect=[pulses("P0", count=4)]):
        name = rec.add(rec.armed(), cap)
    path = rec.close()
    assert wc.read(path.parent / name).lost[0]["ticks"] == 24
    rep = verify.verify(path.parent)
    assert any(r["status"] == "ng" and "lost" in r["reason"] for r in rep["results"])     # a loss fails the run


def test_capture_from_a_source_into_the_run(tmp_path):
    """Recorder.capture_from: the guide's run (guide-advanced §7) on demo:buses, whose traffic is known (not a
    device's): captured into the run as c0001.wireskein under the section open, and every check of it passes."""
    import importlib.util
    if importlib.util.find_spec("wireskein._core") is None:
        pytest.skip("the Rust core (wireskein._core) not built")
    from wireskein import sources
    from wireskein.runlog import i2c, only_moving, spi, uart
    from wireskein.verify import verify
    chans = [("TX", "D0"), ("SCL", "D1"), ("SDA", "D2"), ("SCLK", "D3"), ("MOSI", "D4"), ("MISO", "D5"),
             ("CS", "D6"), ("RX", "D7")]
    rec = Recorder(tmp_path / "run1", target="demo")
    with rec.section(1, "test_buses"):
        with rec.section(2, "boot", expect=[
                uart("TX", 115200, data=b"Hello, wireskein!\r\n".hex()),
                i2c("SCL", "SDA", [{"addr": 0x50, "rw": "write", "bytes": [0x00]},
                                   {"addr": 0x50, "rw": "read", "bytes": [0x12, 0x34]}]),
                spi("SCLK", "MOSI", "MISO", "CS", mode=0, mosi_bytes="9f000000", miso_bytes="ffef4018"),
                only_moving([n for n, _ in chans])]):
            name = rec.capture_from("demo:buses?lines=8", sources.Request(chans, rate_hz=1_000_000, samples=5_000),
                                    label="boot")
    run = rec.close().parent              # (close gives run.json)
    assert name == "c0001.wireskein" and (run / name).is_file()
    doc = json.loads((run / "run.json").read_text())
    assert doc["captures"][0] | {"host_ns": 0} == {"file": name, "host_ns": 0, "channels": [n for n, _ in chans],
                                                   "path": "test_buses/boot"}
    rep = verify(run)
    assert [(r["check"], r["status"]) for r in rep["results"]] == [("uart", "ok"), ("i2c", "ok"), ("spi", "ok"),
                                                                  ("only_moving", "ok")], rep["results"]


def test_what_is_wanted_is_given_as_bytes_or_hex():
    from wireskein import runlog as R
    want = b"Hello".hex()
    assert R.uart("TX", 115200, data=b"Hello")["data"] == R.uart("TX", 115200, text="Hello")["data"] == want
    assert R.uart("TX", 115200, data="48 65 6C 6C 6F")["data"] == want and R.uart("TX", 115200)["data"] is None
    assert R.spi("SCK", mosi_bytes=b"\x9f")["mosi_bytes"] == "9f"
    assert R.rgb_led("D", data=[b"\x01", "02ff"])["data"] == ["01", "02ff"]
    assert R.i2c("SCL", "SDA", [{"addr": 0x50, "rw": "write", "bytes": b"\x00\x01"}])["transactions"][0]["bytes"] == [0, 1]


def test_a_slip_in_a_check_is_told_where_it_is_written(tmp_path):
    from wireskein import runlog as R
    for make, said in ((lambda: R.uart("TX", 115200, data="Hello"), "text goes in text='Hello'"),
                       (lambda: R.spi("SCK", mosi_bytes="9f0"), "mosi_bytes: bytes, or hex"),
                       (lambda: R.square("P", 1000, 50), "a share from 0 to 1"),
                       (lambda: R.becomes("P", freq_hz=1000, duty=50), "a share from 0 to 1"),
                       (lambda: R.level("P", "high"), "P: a level is 0 or 1"),
                       (lambda: R.ends({"CS": 3}), "CS: a level is 0 or 1"),
                       (lambda: R.i2c("SCL", "SDA", [{"addr": 0xA0, "rw": "write"}]), "left out, 0x50"),
                       (lambda: R.i2c("SCL", "SDA", [{"addr": 0x50, "rw": "w"}]), "rw is"),
                       (lambda: R.i2c("SCL", "SDA", [{"address": 0x50}]), "no key address")):
        with pytest.raises(ValueError, match=said.replace("(", r"\(")):
            make()
    assert R.only_moving("TX") == R.only_moving(["TX"])
    rec = Recorder(tmp_path / "r")
    with rec.section(1, "one", expect=level("P", 1)):               # one check alone, not in a list
        pass
    with pytest.raises(TypeError, match="a list of checks"):
        rec.expect("one", ["uart"])
    doc = json.loads(rec.close().read_text(encoding="utf-8"))
    assert doc["expect"]["one"]["checks"] == [level("P", 1)]
