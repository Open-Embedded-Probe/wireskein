import json
import subprocess
import sys
import xml.etree.ElementTree as ET

import numpy as np
import pytest

import demo_run
from wireskein.runlog import Recorder, level, square
from wireskein.verify import junit, verify


@pytest.fixture(scope="module")
def demo(tmp_path_factory):
    out = tmp_path_factory.mktemp("demo")
    demo_run.main(out)
    return out


def test_demo_run_finds_the_injected_bugs(demo):
    rep = verify(demo)
    assert rep["summary"] | {"segments": 0, "captures": 0} == {"ok": 13, "ng": 4, "unchecked": 0, "measured": 0, "notices": 5, "segments": 0, "captures": 0}
    ng = sorted((r["path"], r["check"]) for r in rep["results"] if r["ok"] is False)
    assert ng == [("test_i2c_write/case1 addr=42", "i2c"), ("test_misc/orphan-phase", "markers"),
                  ("test_pwm/duty=192", "square"), ("test_tone/440Hz", "only_moving")]
    duty = next(r for r in rep["results"] if r["path"] == "test_pwm/duty=192")
    assert abs(duty["measured"]["duty"] - 0.70) < 0.01


def test_junit(demo):
    root = ET.fromstring(junit(verify(demo)))
    assert root.get("tests") == "17" and root.get("failures") == "4"


def test_cli_exit_code(demo, tmp_path):
    r = subprocess.run([sys.executable, "-m", "wireskein", "verify", str(demo), "--junit", str(tmp_path / "r.xml"),
                        "--json", str(tmp_path / "r.json")], capture_output=True, text=True)
    assert r.returncode == 1
    assert "13 ok, 4 ng, 0 unchecked" in r.stdout
    assert (tmp_path / "r.xml").exists() and (tmp_path / "r.json").exists()
    rep = json.loads((tmp_path / "r.json").read_text())
    assert rep["format"] == "wireskein-report/1" and rep["summary"]["ng"] == 4


def test_missing_pin_is_unchecked(tmp_path):
    rec = Recorder(tmp_path)
    with rec.section(1, "t", expect=[square("NOPE", 1000), level("P0", 0)]):
        rec.capture(rec.armed(), 1e6, interleaved=bytes(1000), names=["P0"])
    rec.close()
    rep = verify(tmp_path)
    assert [(r["check"], r["ok"]) for r in rep["results"]] == [("square", None), ("level", True)]


def test_time_base_slip_is_named_on_failure_only(tmp_path):
    rec = Recorder(tmp_path)
    with rec.section(1, "t", expect=[level("P0", 0), level("P0", 1)]):
        rec.capture(rec.armed(), 1e6, interleaved=bytes(1000), names=["P0"], time_base_slipped=True)
    rec.close()
    ok, ng = verify(tmp_path)["results"]
    assert ok["ok"] is True and ok["measured"]["time_base_slipped"] and ok["reason"] == ""
    assert ng["ok"] is False and "time base slip" in ng["reason"]


def test_other_format_is_refused(tmp_path):
    (tmp_path / "run.json").write_text('{"format": "wireskein-run/999"}')
    with pytest.raises(ValueError, match="format"):
        verify(tmp_path)


def test_no_select_window_is_nothing_inside():
    """A select line with no active window leaves every sample outside (it used to index an empty array)."""
    import numpy as np
    from wireskein._engine import kernels
    inside, k = kernels.in_windows(np.zeros((0, 2), np.int64), np.array([1, 5, 9]))
    assert not inside.any() and list(k) == [-1, -1, -1]


def test_cli_a_path_that_is_not_a_run(tmp_path):
    """A file, or nothing at all, where a run's directory is wanted: one line on stderr and exit 1, no traceback."""
    f = tmp_path / "x.wireskein"
    f.write_bytes(b"not a run")
    for p in (f, tmp_path / "missing"):
        r = subprocess.run([sys.executable, "-m", "wireskein", "verify", str(p)], capture_output=True, text=True)
        assert r.returncode == 1 and r.stderr.startswith("wireskein verify: "), r.stderr
        assert "Traceback" not in r.stderr and ("--checks" in r.stderr) == (p == f)


@pytest.mark.parametrize("engine", ["none", "verify"])
def test_verify_and_sections_a_section_at_a_time_give_the_same(demo, monkeypatch, engine):
    """verify(step=) and sections(step=) call back with the sections done and in all, as wireskein-verify's
    verify_with and sections_with do; the report and the sections are the same; a false answer stops them, an
    exception of the callback's comes through (each engine: WIRESKEIN_RUST=none is Python's, verify the Rust one's)."""
    from wireskein import _rust, verify as v
    if engine == "verify" and not _rust.built():
        pytest.skip("wireskein._core not built")
    monkeypatch.setenv("WIRESKEIN_RUST", engine)
    plain = v.dumps(v.verify(demo))
    seen = []
    assert v.dumps(v.verify(demo, step=lambda d, t: seen.append((d, t)) or True)) == plain
    n = len(json.loads((demo / "run.json").read_text())["expect"])
    assert n > 2
    assert seen == [(i, n) for i in range(n + 1)]
    asked = []
    with pytest.raises(v.Cancelled):
        v.verify(demo, step=lambda d, t: asked.append(d) or d < 2)
    assert asked == [0, 1, 2]

    def boom(d, t):
        raise KeyError("its own")
    with pytest.raises(KeyError):
        v.verify(demo, step=boom)
    # the sections (the root's excepted), once more at the end
    keep = lambda ss: [{k: x for k, x in s.items() if k != "capture"} for s in ss]   # noqa: E731
    want = keep(v.sections(demo))
    seen = []
    assert keep(v.sections(demo, step=lambda d, t: seen.append((d, t)) or True)) == want
    total = seen[0][1]
    assert total > 0 and seen == [(i, total) for i in range(total + 1)]
    with pytest.raises(v.Cancelled):
        v.sections(demo, step=lambda d, t: d < 1)


def test_a_uart_s_data_that_differs_is_shown_from_the_first_byte():
    """The same words as the Rust core's (bus.rs, `data_differs`)."""
    from wireskein.verify import _data_differs

    def said(want, got):
        return _data_differs(want.encode().hex(), got.encode().hex())
    assert said('Hellp "a"\r\n', "Hello 'a'\r\n") == \
        r'''data differs from byte 4: want "p \"a\"\r\n", got "o 'a'\r\n"'''
    assert said("ok 42", "ok") == 'data differs: 2 of 5 bytes, then none; want " 42" next'
    assert said("ok", "ok 42") == 'data differs: 3 bytes more than the 2 wanted: " 42"'
    assert said("", "abcdefghijklmnopqrst") == 'data differs: 20 bytes more than the 0 wanted: "abcdefghijklmnop"...'
    assert _data_differs("0102", "0141") == "data differs from byte 1: want 02, got 41"
    assert "two digits a byte" in _data_differs("4", "41")
    assert "over 8 bits" in _data_differs("41", None)


def test_a_uart_s_bytes_wanted_as_text():
    """`text` in a check's object as in the builder: the same bytes as `data` in hex."""
    from wireskein import runlog
    from wireskein._engine import gen
    from wireskein.verify import check_uart
    said = "25.4 °C\r\n"
    w = gen.Wave(1)
    end = gen.uart(w, 1e-3, said.encode(), 115200)
    cap = gen.quantize({"TX": w}, 1e6, end + 1e-3, np.random.default_rng(1))
    assert runlog.uart("TX", 115200, text=said) == runlog.uart("TX", 115200, data=said.encode().hex())
    of = {"kind": "uart", "pin": "TX", "baud": 115200}
    assert check_uart(cap, {**of, "text": said})[0] is True
    ok, _, why = check_uart(cap, {**of, "text": "25.4\r\n"})
    assert ok is False and "data differs from byte 4" in why
    with pytest.raises(ValueError):
        runlog.uart("TX", 115200, data="41", text="A")


def test_a_key_a_check_does_not_take_fails_it(tmp_path):
    """A slip of the pen (`txt` for `text`) left that part out, and the check was OK."""
    from wireskein import sources, verify as v
    file = tmp_path / "a.wireskein"
    sources.capture("demo:buses?lines=8&pace=fast", sources.Request([("TX", "D0")], 1_000_000, 5000), file)

    def said(**x):
        r, = v.verify(v.checks_run(file, [{"kind": "uart", "pin": "TX", "baud": 115200, **x}], tmp_path))["results"]
        return r["status"], r["reason"]
    assert said(text="Hello, wireskein!\r\n", note="the banner") == ("ok", "")
    status, why = said(txt="Hello")
    assert status == "ng" and why.startswith("no key txt in uart (it takes: pin, baud, data,") and "text" in why
    assert said(pin=None) == ("ng", "uart needs pin")


def test_the_keys_of_the_checks_are_their_builders():
    import inspect
    from wireskein import runlog, verify as v
    table = v._check_keys()
    assert set(table) == set(v.CHECKS)
    for kind, of in table.items():
        params = inspect.signature(getattr(runlog, kind)).parameters
        assert set(params) - {"threshold"} <= set(of["takes"]) and set(of["needs"]) <= set(of["takes"]), kind


def made(d):
    d.mkdir(exist_ok=True)
    return d


def test_a_value_of_another_kind_is_said(tmp_path):
    """A limit given as text, a level of 2, a phase without its length: said, not left out of the verdict."""
    import inspect
    from wireskein import runlog, verify as v
    from wireskein._fileformat import Channel, pack, write
    types = v._check_types()
    for kind, of in v._check_keys().items():
        assert not [k for k in of["takes"] if k not in types and f"{kind}.{k}" not in types], kind
        given = {k: p.default for k, p in inspect.signature(getattr(runlog, kind)).parameters.items()
                 if k in of["takes"] and p.default is not p.empty}
        if kind != "becomes":
            assert v._wrong_values({"kind": kind, **given}) is None, kind
    square = bytes((t // 5) % 2 for t in range(1000))
    write(tmp_path / "a.wireskein", 1e6, [Channel("P", pack(square), 1000), Channel("Q", pack(bytes(1000)), 1000)])
    wrong = [({"kind": "level", "pin": "Q", "value": "0"}, "level: value is '0', not 0 or 1"),
             ({"kind": "level", "pin": "Q", "value": 2}, "level: value is 2, not 0 or 1"),
             ({"kind": "square", "pin": "P", "freq_hz": "100000"}, "square: freq_hz is '100000', not a number above 0"),
             ({"kind": "square", "pin": "P", "freq_hz": 1e5, "duty": 50},
              "square: duty is 50, not a share from 0 to 1"),
             ({"kind": "pulses", "pin": "P", "count": 99.5}, "pulses: count is 99.5, not a whole number, 0 or more"),
             ({"kind": "ends", "levels": {}}, "ends: levels is {}, not an object of a 0 or 1 by pin"),
             ({"kind": "becomes", "pin": "Q"}, "becomes: a level, or a wave (freq_hz or period_s), one of the two"),
             ({"kind": "becomes", "pin": "Q", "level": 0, "freq_hz": 10}, "becomes: a level, or a wave"),
             ({"kind": "skew", "a": "P", "b": "P", "delay_abs_s": 1e-6, "edge": "rising"},
              "skew: edge is 'rising', not one of both, rise, fall"),
             ({"kind": "i2c_timing", "scl": "P", "sda": "Q", "limits": {"t_lw_min_s": 1e-6}},
              "i2c_timing: no limit t_lw_min_s"),
             ({"kind": "i2c_timing", "scl": "P", "sda": "Q", "limits": {"t_low_min_s": "1"}},
              "i2c_timing: t_low_min_s is '1', not a number"),
             ({"kind": "qspi", "clk": "P", "cs": "Q", "io": ["P"], "transfers": [[{"hx": "9f"}]]},
              "qspi: transfer #0 phase #0 has no key hx"),
             ({"kind": "qspi", "clk": "P", "cs": "Q", "io": ["P"], "transfers": [[{"hex": "9f", "width": 4}]]},
              "qspi: transfer #0 phase #0: its lines are not among the 1 of io"),
             ({"kind": "level", "pin": "Q", "value": 0, "trim_s": 1}, "level: trim_s is 1, not two numbers"),
             ("level", "not a check (an object with a kind): 'level'")]
    rs = verify(v.checks_run(tmp_path / "a.wireskein", [x for x, _ in wrong], made(tmp_path / "run")))["results"]
    for r, (x, why) in zip(rs, wrong, strict=True):
        assert r["status"] == "ng" and r["reason"].startswith(why), (x, r["reason"])
    # and one that is given as null where there is a default is one left out
    ok = [{"kind": "square", "pin": "P", "freq_hz": 1e5, "freq_rel": None},
          {"kind": "level", "pin": "Q", "value": False}]
    rs = verify(v.checks_run(tmp_path / "a.wireskein", ok, made(tmp_path / "run2")))["results"]
    assert [r["status"] for r in rs] == ["ok", "ok"], rs


def test_an_expectation_that_is_no_list_of_checks_is_said(tmp_path):
    from wireskein import verify as v
    from wireskein._fileformat import Channel, pack, write
    write(tmp_path / "a.wireskein", 1e6, [Channel("P", pack(bytes(1000)), 1000)])
    x = {"kind": "level", "pin": "P", "value": 1}
    for k, spec in enumerate([{"check": [x]}, {"checks": x}, [x], {"checks": [x], "trim": 1}]):
        run = v.checks_run(tmp_path / "a.wireskein", [], made(tmp_path / f"r{k}"))
        doc = json.loads((run / "run.json").read_text())
        doc["expect"] = {"a": spec}
        (run / "run.json").write_text(json.dumps(doc))
        r, = verify(run)["results"]
        assert r["status"] == "ng" and r["reason"].startswith('not {"checks": [...]}'), (spec, r)
    doc["expect"] = [x]
    (run / "run.json").write_text(json.dumps(doc))
    with pytest.raises(ValueError, match="expect is not an object"):
        verify(run)


def test_a_wave_that_stops_and_a_bus_at_rest_are_not_ok(tmp_path):
    from wireskein import verify as v
    from wireskein._fileformat import Channel, pack, write
    n = 100_000
    def wave(a, b):
        return pack(bytes(int(a <= t < b and t % 1000 < 500) for t in range(n)))
    rest = {name: Channel(name, pack(bytes([level]) * n), n) for name, level in (("LOW", 0), ("CS", 1), ("D", 1))}
    write(tmp_path / "a.wireskein", 1e6, [Channel("STOPS", wave(0, 10_000), n), Channel("LATE", wave(90_000, n), n),
                                          Channel("RUNS", wave(0, n), n), Channel("ONE", wave(0, 1000), n),
                                          *rest.values()])
    def said(kind, **x):
        r, = verify(v.checks_run(tmp_path / "a.wireskein", [{"kind": kind, **x}], made(tmp_path / "run")))["results"]
        return r["status"], r["reason"]
    assert said("square", pin="RUNS", freq_hz=1000) == ("ok", "")
    assert said("square", pin="STOPS", freq_hz=1000) == \
        ("ng", "the wave does not go through the whole window: none in the last 91.000 ms")
    assert said("square", pin="LATE", freq_hz=1000) == \
        ("ng", "the wave does not go through the whole window: none in the first 90.000 ms")
    assert said("square", pin="LATE", freq_hz=1000, outliers_max=1) == ("ok", "")
    assert said("becomes", pin="LATE", freq_hz=1000)[0] == "ok"
    assert said("becomes", pin="STOPS", freq_hz=1000) == ("ng", "the wave stopped: none in the last 91.000 ms")
    assert said("pulses", pin="ONE", period_s=1e-3) == ("ng", "0 rising edges: no period to measure")
    assert said("pulses", pin="STOPS", period_s=1e-3)[0] == "ok"      # (pulses may stop: their count and period)
    dead = dict(clk="LOW", mosi="D", cs="CS")
    assert said("spi", **dead, mode=0) == ("ng", "SCK never moved while CS was active: nothing was sent")
    assert said("spi", clk="LOW", mosi="D", mode=0)[0] == "ng"
    # an asymmetric dead time with a limit for a change that never came
    write(tmp_path / "b.wireskein", 1e6, [Channel("H", pack(bytes(int(t < 500) for t in range(1000))), 1000),
                                          Channel("L", pack(bytes(int(t >= 510) for t in range(1000))), 1000)])
    x = {"kind": "dead_time", "hi": "H", "lo": "L", "hi_to_lo_min_s": 5e-6}
    for more, want in (({}, "ok"), ({"lo_to_hi_min_s": 5e-6}, "unchecked")):
        r, = verify(v.checks_run(tmp_path / "b.wireskein", [{**x, **more}], made(tmp_path / "run")))["results"]
        assert r["status"] == want, r


def test_an_ng_says_the_likely_slip(tmp_path):
    """Another baud, SCL and SDA the other way round: on the demo device's buses, known (not a DUT's output)."""
    from wireskein import sources
    from wireskein.runlog import i2c, uart
    rec = Recorder(tmp_path / "run")
    with rec.section(1, "t", expect=[uart("TX", 9600), i2c("SDA", "SCL", [{"addr": 0x50, "rw": "write", "bytes": [0]}])]):
        rec.capture_from("demo:buses?lines=8", sources.Request([("TX", "D0"), ("SCL", "D1"), ("SDA", "D2")],
                                                               rate_hz=1_000_000, samples=5_000))
    rec.close()
    u, b = verify(tmp_path / "run")["results"]
    assert u["status"] == "ng" and "; at 115" in u["reason"] and u["reason"].endswith(" baud there are"), u["reason"]
    assert b["status"] == "ng" and "the two may be exchanged" in b["reason"], b["reason"]


def test_a_run_with_nothing_to_check_says_so(tmp_path):
    rec = Recorder(tmp_path / "run")
    with rec.section(1, "t"):
        pass
    rec.close()
    r = subprocess.run([sys.executable, "-m", "wireskein", "verify", str(tmp_path / "run")], capture_output=True, text=True)
    assert r.returncode == 0 and "nothing was checked" in r.stderr
