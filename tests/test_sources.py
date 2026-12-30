"""Capture sources: sigrok through sigrok-cli's demo driver (skipped without
sigrok-cli), and the OEP source against a stand-in for oep-client."""

import shutil
import subprocess
import sys
import types
from fractions import Fraction

import numpy as np
import pytest

from wireskein import capture, sources, _rust, _fileformat as fileformat


def _no_rust_capture(*a, **k):
    raise AssertionError("the capture was routed to the Rust core past its stand-in")


def test_parsers():
    assert sources.parse_count("20M") == 20_000_000 and sources.parse_count("250k") == 250_000
    assert sources.parse_count("1.5M") == 1_500_000 and sources.parse_count("1000") == 1000
    for bad in ("20m", "2x", "M"):
        with pytest.raises(ValueError, match="not a count"):
            sources.parse_count(bad)
    with pytest.raises(ValueError, match="M for mega"):
        sources.parse_count("20m")
    assert sources.parse_channels("SDA=47, SCL=48") == [("SDA", "47"), ("SCL", "48")]
    assert sources.parse_channels("D0,D1") == [("D0", "D0"), ("D1", "D1")]
    assert sources.parse_trigger("SDA:fall") == ("SDA", "fall")
    with pytest.raises(ValueError):
        sources.Request([("A", "1")], 1000, 10, trigger=("B", "rise"))
    # a device's own trigger input: no channel, and an edge of it
    assert sources.Request([("A", "1")], 1000, 10, trigger=("EXT", "rise", 1.5)).trigger == ("EXT", "rise", 1.5)
    with pytest.raises(ValueError, match="external trigger input takes rise/fall"):
        sources.Request([("A", "1")], 1000, 10, trigger=("EXT", "high", 1.5))
    with pytest.raises(ValueError):
        sources.run("nosuch:x", sources.Request([("A", "1")], 1000, 10))


@pytest.mark.skipif(shutil.which("sigrok-cli") is None, reason="sigrok-cli not installed")
def test_sigrok_demo_through_the_cli(tmp_path):
    out = tmp_path / "d.wireskein"
    r = subprocess.run([sys.executable, "-m", "wireskein", "capture", "--source", "sigrok:demo", "--channels", "A=D0,B=D1",
                        "--rate", "1M", "--samples", "20k", "--note", "demo", "-o", str(out)], capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    head, chans = fileformat.read(out)
    assert [c.name for c in chans] == ["A", "B"] and all(c.n == 20_000 for c in chans)
    assert head["tick_hz"] == [1_000_000, 1]
    meta = head["meta"]
    if "probe" in meta:                  # the Rust core's capture (wireskein-rs capture's file): meta.probe
        assert meta["probe"]["driver"] == "sigrok:demo" and meta["probe_channels"] == {"A": "D0", "B": "D1"}
    else:                                # the Python sources' (WIRESKEIN_RUST=none)
        assert meta["driver"] == "demo" and meta["device_channels"] == {"A": "D0", "B": "D1"}
    assert fileformat.notes(out)[0]["content"] == "demo"
    assert any(fileformat.unpack(c).count(1) not in (0, c.n) for c in chans)          # the demo pattern moves


@pytest.mark.skipif(shutil.which("sigrok-cli") is None, reason="sigrok-cli not installed")
def test_sigrok_to_sr(tmp_path):
    out = sources.capture("sigrok:demo", sources.Request([("D0", "D0")], 100_000, 1000), tmp_path / "d.sr")
    from wireskein.decode import _load as load
    assert out.suffix == ".sr" and load(out).channel("D0") and not list(tmp_path.glob("*.wireskein"))


def test_sigrok_targets_and_tools(tmp_path, monkeypatch):
    from wireskein.sources import sigrok
    assert sigrok.parse_target("fx2lafw:conn=3.40?cli=u3") == ("fx2lafw:conn=3.40", "u3")
    assert sigrok.parse_target("demo") == ("demo", None)
    for bad in ("demo?x=1", ""):
        with pytest.raises(ValueError):
            sigrok.parse_target(bad)
    # the tools file the app writes, and WIRESKEIN_SIGROK_CLI's entries; a name once
    monkeypatch.setenv("XDG_CONFIG_HOME", str(tmp_path))
    monkeypatch.setenv("HOME", str(tmp_path))
    monkeypatch.delenv("WIRESKEIN_CONFIG_DIR", raising=False)
    monkeypatch.setattr(sys, "platform", "linux")
    (tmp_path / "wireskein").mkdir()
    (tmp_path / "wireskein" / "sigrok-cli.json").write_text('{"tools": [{"name": "fork", "path": "/opt/f/cli"}]}')
    monkeypatch.setenv("WIRESKEIN_SIGROK_CLI", "other=/opt/o/cli" + __import__("os").pathsep + "/opt/x/my-cli")
    monkeypatch.setattr(sigrok.shutil, "which", lambda name: None)
    monkeypatch.setattr(sigrok, "usual_places", lambda: [])
    assert [n for n, _ in sigrok.tools()] == ["fork", "other", "my-cli"]
    # one not on PATH but where its installer puts it (Windows' leaves PATH alone), after those chosen
    exe = tmp_path / "sigrok" / "sigrok-cli"
    monkeypatch.setattr(sigrok, "usual_places", lambda: [tmp_path / "none", exe])
    assert "sigrok-cli" not in [n for n, _ in sigrok.tools()]
    exe.parent.mkdir()
    exe.write_text("")
    assert sigrok.tools()[-1] == ("sigrok-cli", str(exe))
    monkeypatch.setattr(sigrok, "usual_places", lambda: [])
    assert sigrok.tool_for("fx2lafw", "fork") == ("fork", "/opt/f/cli")
    with pytest.raises(RuntimeError, match="no sigrok-cli of that name"):
        sigrok.tool_for("fx2lafw", "none")
    with pytest.raises(RuntimeError, match="no such program"):
        sigrok.tool_for("fx2lafw", "/opt/none/cli")
    # WIRESKEIN_CONFIG_DIR (a portable app's wireskein-config) in place of <config>/wireskein
    monkeypatch.setenv("WIRESKEIN_CONFIG_DIR", str(tmp_path / "wireskein-config"))
    assert sigrok.tools_file() == tmp_path / "wireskein-config" / "sigrok-cli.json"


@pytest.mark.skipif(shutil.which("sigrok-cli") is None, reason="sigrok-cli not installed")
def test_sigrok_demo_by_its_tool_and_short_of_samples(tmp_path, monkeypatch):
    exe = shutil.which("sigrok-cli")
    res = sources.run(f"sigrok:demo?cli={exe}", sources.Request([("A", "D0")], 100_000, 1000))
    assert res.complete and res.meta["sigrok_cli"] == "sigrok-cli" and res.meta["driver"] == "demo"
    # a device that gives fewer samples than asked: a loss, what came kept
    from wireskein._engine import srio
    orig = srio.read_sr

    def short(path):
        cap = orig(path)
        cap.n_samples = 400
        return cap
    monkeypatch.setattr(srio, "read_sr", short)
    res = sources.run("sigrok:demo?cli=sigrok-cli", sources.Request([("A", "D0")], 100_000, 1000))
    assert not res.complete and "400 of the 1000" in res.lost[0]["reason"]


def _acquire_stand_in(calls, res):
    """oep_client.acquire as far as the oep source uses it: its types, and capture_at answering `res`."""
    from oep_client import acquire as real
    mod = types.ModuleType("oep_client.acquire")
    for name in ("Request", "Result", "Part", "Bits", "Reduced", "Analog", "OnDisk", "analog_raw", "pack"):
        setattr(mod, name, getattr(real, name))

    def capture_at(address, req, fast=None, owner=None):
        calls.append((address, req, fast, owner))
        return res
    mod.capture_at = capture_at
    return mod


def _client_with_reductions():
    """oep-client-python with capture format 1's reductions (acquire.Reduced)."""
    pytest.importorskip("oep_client")
    from oep_client import acquire as acq
    if not hasattr(acq, "Reduced"):
        pytest.skip("oep-client-python before capture format 1's reductions")
    return acq


def test_oep_source_writes_the_clients_result_one_to_one(tmp_path, monkeypatch):
    monkeypatch.setenv("WIRESKEIN_RUST", "none")      # oep-client-python's acquire (stood in for here), not the Rust client
    acq = _client_with_reductions()
    a = acq.Bits("SDA", acq.pack(bytes([0, 1, 1, 0, 1])), 5, acquisition={"pin": 47})
    # SCL 0 1 1 0 0 in intervals of 2 (the last cut at the part's 5 ticks): changed to 1, changed to 0, still 0
    b = acq.Reduced("SCL", "change_latch", fileformat.reduced("SCL", "change_latch", [3, 2, 0], 2).data, 3, 2,
                    acquisition={"pin": 48})
    v = acq.analog_raw("VBUS", [100, 200], 1000, width=16, value_bits=12, zero=0, scale_nv=805_860, pin=17)
    parts = [acq.Part([a, b, v], {"start_ns": 123_000, "start_uncertainty_ns": 500}, 0),
             acq.Part([a, b, v], {"start_ns": 999_000}, 40)]
    res = acq.Result(Fraction(20_000_000), parts[0].channels, {"start_ns": 123_000, "probe": {"boot_id": 9}}, parts,
                     [{"after_part": 0, "reason": "probe dropped a segment", "ticks": 30}])
    calls = []
    monkeypatch.setitem(sys.modules, "oep_client.acquire", _acquire_stand_in(calls, res))
    import oep_client
    monkeypatch.setattr(oep_client, "acquire", sys.modules["oep_client.acquire"], raising=False)
    req = sources.Request([("SDA", "47"), ("SCL", "48")], 20_000_000, 5, trigger=("SCL", "fall"), pretrigger=3,
                          analog=[("VBUS", "17", None)], fast=[])
    out = sources.capture("oep:oep://30eda0123456?via=usb", req, tmp_path / "o.wireskein")
    (address, areq, fast, owner), = calls
    assert address == "oep://30eda0123456?via=usb" and fast == [] and owner == "wireskein capture"
    assert (areq.channels, areq.trigger, areq.pretrigger, areq.analog) == (req.channels, req.trigger, 3, req.analog)
    cap = capture.read(out)
    assert cap.tick_hz == 20_000_000 and cap.lost[0]["ticks"] == 30 and [p.tick0 for p in cap.parts] == [0, 40]
    p0 = cap.parts[0]
    assert p0.meta["start_ns"] == 123_000 and cap.meta["source"] == "oep:oep://30eda0123456?via=usb"
    sda, scl, vbus = p0.channels
    assert isinstance(sda, capture.Channel) and sda.changes()[1].tolist() == [1, 3, 4] and sda.acquisition["pin"] == 47
    assert isinstance(scl, capture.Reduced) and scl.encoding == "change_latch" and scl.values().tolist() == [3, 2, 0]
    assert scl.changes()[1].tolist() == [1, 3] and scl.acquisition == {"pin": 48}
    assert [p.ticks for p in cap.parts] == [5, 5]               # SDA's, not SCL's last interval (to tick 6)
    assert isinstance(vbus, capture.Analog) and vbus.values() == [100, 200] and vbus.scale_nv == 805_860


def test_an_acquire_result_on_a_held_session_joins_a_run(tmp_path):
    pytest.importorskip("oep_client")
    from oep_client import acquire as acq
    from wireskein.runlog import Recorder
    from wireskein.sources.oep import capture_of
    a = acq.Bits("SDA", acq.pack(bytes([0, 1, 1, 0])), 4, acquisition={"pin": 47})
    res = acq.Result(Fraction(1_000_000), [a], {"start_ns": 5, "trigger_tick": 1, "probe": {"address": "oep://p"}})
    cap = capture_of(res)
    assert cap.meta == {"probe": {"address": "oep://p"}} and cap.parts[0].meta == {"start_ns": 5, "trigger_tick": 1}
    rec = Recorder(tmp_path / "run")
    name = rec.add(rec.armed(), cap)
    got = capture.read(rec.close().parent / name)
    assert got.parts[0].channel("SDA").changes()[1].tolist() == [1, 3] and got.meta["probe"]["address"] == "oep://p"


def test_fast_is_this_sources_option():
    assert sources.parse_fast(None) is None and sources.parse_fast("1") is None
    assert sources.parse_fast("0") == [] and sources.parse_fast("1500000,921600") == [1_500_000, 921_600]
    with pytest.raises(ValueError, match="--fast x"):
        sources.parse_fast("x")


def test_fewer_samples_than_asked_are_named(tmp_path, capsys):
    from wireskein.cli import _fewer
    out = tmp_path / "c.wireskein"
    fileformat.write(out, 1000, [fileformat.Channel("A", fileformat.pack(bytes(64)), 64),
                                 fileformat.analog_volts("V", [1.0] * 10, 100)])
    _fewer(fileformat.read_header(out), sources.Request([("A", "0")], 1000, 400, analog_samples=10))
    assert capsys.readouterr().out == "note: A: 64 samples of the 400 asked (the probe's limit)\n"
    # fewer before an early trigger is said as that
    fileformat.write(out, 1000, [fileformat.Channel("A", fileformat.pack(bytes(330)), 330)])
    raw = fileformat.read_header(out)
    raw["parts"][0]["meta"] = {"trigger_tick": 30}
    _fewer(raw, sources.Request([("A", "0")], 1000, 400, trigger=("A", "rise"), pretrigger=100))
    assert capsys.readouterr().out == "note: the trigger came early: 30 samples before it of the 100 asked\n"


def test_a_probe_error_ends_in_one_line(monkeypatch, capsys):
    from oep_client.message import OepError

    class Expired(OepError):                          # stands for oep_client.host.Expired (OEP v1)
        pass

    def fail(*a, **k):
        raise Expired("the lease (5000 ms) ran out")
    monkeypatch.setattr(sources, "capture", fail)
    monkeypatch.setattr(_rust, "capture_file", fail)      # (the Rust core's capture, where it takes the route)
    from wireskein import cli
    monkeypatch.setattr(sys, "argv", ["wireskein", "capture", "--source", "oep:/dev/null", "--channels", "A=0",
                                      "--rate", "1M", "--samples", "10", "-o", "x.wireskein"])
    with pytest.raises(SystemExit) as e:
        cli.main()
    assert str(e.value) == "wireskein capture: Expired: the lease (5000 ms) ran out"


def test_link_line():
    from wireskein.cli import _link_line
    line = _link_line({"open_s": 4.3, "read_bytes": 64000, "read_s": 6.1, "asked": [1_500_000], "rate": 115200,
                       "raised": False, "trials": [{"rate": 1_500_000, "result": "verify broke", "broken_in": 3,
                                                    "broken_out": 0}]})
    assert line == "115200 baud (the boot speed), tried 1500000 verify broke, opened in 4.30 s, read 64.0 KB in 6.10 s (10.5 KB/s)"
    line = _link_line({"open_s": 0.5, "read_bytes": 64000, "read_s": 0.8, "rate": 500_000, "raised": True,
                       "trials": [{"rate": 500_000, "result": "committed"}], "skipped": [1_500_000, 921_600],
                       "remembered": True})
    assert "skipped 1500000, 921600 (failed before)" in line and "what this port and probe did before" in line


def test_a_busy_port_ends_in_one_line(monkeypatch):
    """A port name that is no device: were the capture ever routed past the stand-in, nothing real is opened."""
    class PortBusy(OSError):                          # stands for oep_client.link.PortBusy
        pass

    def fail(*a, **k):
        raise PortBusy("/dev/wireskein-test-no-port is open in another program")
    monkeypatch.setattr(sources, "capture", fail)
    monkeypatch.setattr(_rust, "capture_file", fail)      # (the Rust core's capture, where it takes the route)
    from wireskein import cli
    monkeypatch.setattr(sys, "argv", ["wireskein", "capture", "--source", "oep:/dev/wireskein-test-no-port", "--channels", "A=0",
                                      "--rate", "1M", "--samples", "10", "-o", "x.wireskein"])
    with pytest.raises(SystemExit) as e:
        cli.main()
    assert str(e.value) == "wireskein capture: PortBusy: /dev/wireskein-test-no-port is open in another program"




def test_a_reduced_line_keeps_its_part_to_the_probes_length(tmp_path):
    """A part of reduced lines only: its length is the probe's (Part.samples) when the client gives it, not the last
    interval's end."""
    acq = _client_with_reductions()
    from wireskein.sources.oep import capture_of
    cs = acq.Reduced("CS", "any_low", fileformat.reduced("CS", "any_low", [1, 0, 1], 4).data, 3, 4)
    part = acq.Part([cs], {}, 0)
    part.samples = 10                      # what the probe says (an attribute the client may carry)
    res = acq.Result(Fraction(1_000_000), [cs], {"probe": {}}, [part])
    cap = capture_of(res)
    assert cap.parts[0].ticks == 10
    out = tmp_path / "r.wireskein"
    capture.write(out, cap)
    got = capture.read(out)
    assert got.parts[0].ticks == 10 and got.parts[0].channel("CS").changes()[1].tolist() == [4, 8]


def test_a_stream_whose_link_failed_part_way_is_said_and_kept(monkeypatch, tmp_path, capsys):
    """oep-client-python 0.0.65 returns what a stream took before its link failed: meta.stream has no frames or
    read time then, only the bytes and why it failed. The summary says it, keeps the file and fails (exit 1). (The
    Python sources' capture: the Rust core's says it as wireskein-capture's said::stream_line does.)"""
    monkeypatch.setenv("WIRESKEIN_RUST", "none")
    monkeypatch.setattr(_rust, "capture_file", _no_rust_capture)
    out = tmp_path / "s.wireskein"

    def took(source, req, output):
        fileformat.write(out, 1000, [fileformat.Channel("A", fileformat.pack(bytes(64)), 64)],
                         lost=[{"after_part": 0, "reason": "link failed: ShortPayload", "stopped": True}],
                         stream={"bytes": 8000, "failed": "ShortPayload: TLV 0x24: truncated value"})
        return out
    monkeypatch.setattr(sources, "capture", took)
    from wireskein import cli
    monkeypatch.setattr(sys, "argv", ["wireskein", "capture", "--source", "oep:/dev/null", "--channels", "A=0",
                                      "--rate", "1k", "--mode", "stream", "--duration", "1", "-o", str(out)])
    with pytest.raises(SystemExit) as e:
        cli.main()
    assert e.value.code == 1
    got = capsys.readouterr()
    assert "stream: 8.0 KB; the link failed: ShortPayload" in got.out
    assert "kept what was taken; the capture failed" in got.err
