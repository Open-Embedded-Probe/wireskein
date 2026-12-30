"""Analog channels in a .wireskein (wireskein-format §4.2, §4.3): raw values with their
linear conversion, volts, own rates and start times, acquisition settings,
and the .sr round trip."""

import shutil
import subprocess
import sys
from fractions import Fraction

import numpy as np
import pytest

from wireskein import _fileformat as fileformat
from wireskein._engine import fileio
from wireskein.decode import _load as load, _save as save

TICK = 20_000_000
ADC_RATE = Fraction(80_000_000, 1667)          # 47990.4... Hz: 416.75 ticks of 20 MHz per sample
PROBE = {"model": "esp32-p4-devkit", "firmware": "0.0.9", "chip": "ESP32-P4", "chip_revision": "1.0",
         "calibration": {"scheme": "curve-fitting-v1", "raw": "0a1b2c3d"}}


def logic(n=4000):
    lv = ((np.arange(n) // 100) & 1).astype(np.uint8)
    return fileformat.Channel("CLK", fileformat.pack(lv.tobytes()), n, acquisition={"pin": 47})


def test_raw_analog_keeps_values_settings_and_probe_info(tmp_path):
    raw = [0, 100, 4095, 2048, 7]
    a = fileformat.analog_raw("VBUS", raw, ADC_RATE, width=16, t0_ticks=Fraction(104_000, 3), value_bits=12, zero=12,
                       scale_nv=805_860, pin=22, attenuation_db=12, reference={"source": "internal", "mv": 1100},
                       vrefint_raw=1489)
    fileformat.write(tmp_path / "a.wireskein", TICK, [logic(), a], probe=PROBE)
    head, (c, b) = fileformat.read(tmp_path / "a.wireskein")
    assert head["meta"]["probe"] == PROBE
    assert isinstance(b, fileformat.AnalogChannel) and b.values() == raw and b.rate_hz == ADC_RATE
    assert b.t0_ticks == Fraction(104_000, 3) and (b.width, b.value_bits, b.zero, b.scale_nv) == (16, 12, 12, 805_860)
    assert b.acquisition == {"pin": 22, "attenuation_db": 12, "reference": {"source": "internal", "mv": 1100},
                             "vrefint_raw": 1489}
    assert c.acquisition == {"pin": 47}
    assert b.volts()[2] == pytest.approx((4095 - 12) * 805_860e-9)
    # ticks covers the analog channel's end: t0 + n * tick / rate
    assert head["ticks"] == max(4000, -(-(Fraction(104_000, 3) + 5 * TICK / ADC_RATE) // 1))


def test_model_and_wsc_round_trip(tmp_path):
    a = fileformat.analog_raw("VBUS", list(range(50)), ADC_RATE, t0_ticks=Fraction(7, 2), pin=22)
    f = fileformat.analog_volts("SINE", [0.0, 0.5, -0.25, float("nan")], 1_000_000)
    fileformat.write(tmp_path / "a.wireskein", TICK, [logic(), a, f])
    cap = load(tmp_path / "a.wireskein")
    assert [t.name for t in cap.analog] == ["VBUS", "SINE"] and cap.channel("CLK").acquisition == {"pin": 47}
    vb = cap.analog[0]
    assert vb.ticks(TICK)[1] == pytest.approx(3.5 + TICK / float(ADC_RATE)) and vb.volts() is None   # no conversion
    save(tmp_path / "b.wireskein", cap)
    _, chans = fileformat.read(tmp_path / "b.wireskein")
    assert chans[1].values() == list(range(50)) and chans[1].t0_ticks == Fraction(7, 2)
    assert np.isnan(chans[2].values()[3]) and chans[2].values()[:3] == [0.0, 0.5, -0.25]


def test_sr_round_trip_restores_raw_analog(tmp_path):
    a = fileformat.analog_raw("VBUS", [10, 20, 30, 40], 2_000_000, t0_ticks=5, zero=0, scale_nv=1_000_000, pin=3)
    f = fileformat.analog_volts("SINE", [0.25, -0.5], 5_000_000)
    fileformat.write(tmp_path / "a.wireskein", TICK, [logic(80), a, f])
    r = subprocess.run([sys.executable, "-m", "wireskein", "convert", str(tmp_path / "a.wireskein"), str(tmp_path / "b.sr")],
                       capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    assert "1 logic + 2 analog channels" in r.stdout
    back = load(tmp_path / "b.sr")
    vb, sn = back.analog
    assert (vb.encoding, list(vb.values), vb.t0_ticks, vb.rate_hz, vb.acquisition) == \
        ("analog", [10, 20, 30, 40], 5, 2_000_000, {"pin": 3})
    assert (sn.encoding, list(sn.values), sn.rate_hz) == ("analog-f32", [0.25, -0.5], 5_000_000)
    if shutil.which("sigrok-cli"):                  # a plain .sr for sigrok: volts, repeated to the tick rate
        out = subprocess.run(["sigrok-cli", "-i", str(tmp_path / "b.sr"), "--show"], capture_output=True, text=True).stdout
        assert "VBUS: analog" in out and "SINE: analog" in out


@pytest.mark.parametrize("chan,why", [
    (fileformat.analog_raw("ADC", [1, 2, 3], ADC_RATE, zero=0, scale_nv=1), "does not land on"),
    (fileformat.analog_raw("ADC", [1, 2, 3], 1_000_000), "no conversion to volts"),
])
def test_sr_refuses_what_it_cannot_hold(tmp_path, chan, why):
    fileformat.write(tmp_path / "a.wireskein", TICK, [logic(), chan])
    r = subprocess.run([sys.executable, "-m", "wireskein", "convert", str(tmp_path / "a.wireskein"), str(tmp_path / "b.sr")],
                       capture_output=True, text=True)
    assert r.returncode != 0 and why in r.stderr and not (tmp_path / "b.sr").exists()


def test_info_lists_analog(tmp_path):
    a = fileformat.analog_raw("VBUS", [1, 2], ADC_RATE, value_bits=12, zero=0, scale_nv=805_860, attenuation_db=12)
    fileformat.write(tmp_path / "a.wireskein", TICK, [logic(), a], probe=PROBE)
    out = subprocess.run([sys.executable, "-m", "wireskein", "info", str(tmp_path / "a.wireskein")],
                         capture_output=True, text=True, check=True).stdout
    assert "VBUS" in out and "analog" in out and "12 valid" in out and "attenuation_db" in out and "calibration" in out


def test_logic_checks_ignore_analog_channels(tmp_path):
    from wireskein.runlog import Recorder, level
    from wireskein.verify import verify
    rec = Recorder(tmp_path)
    with rec.section(1, "t", expect=[level("P0", 0), level("VBUS", 0)]):
        rec.capture(rec.armed(), 1e6, channels=[fileformat.Channel("P0", fileformat.pack(bytes(100)), 100),
                                                fileformat.analog_volts("VBUS", [3.3] * 10, 100_000)])
    rec.close()
    rep = verify(tmp_path)
    assert [(r["check"], r["ok"]) for r in rep["results"]] == [("level", True), ("level", None)]


@pytest.mark.skipif(shutil.which("sigrok-cli") is None, reason="sigrok-cli not installed")
def test_sigrok_demo_logic_and_analog_together(tmp_path):
    out = tmp_path / "m.wireskein"
    r = subprocess.run([sys.executable, "-m", "wireskein", "capture", "--source", "sigrok:demo",
                        "--channels", "CLK=D0,SQ=A0,SINE=A1", "--rate", "1M", "--samples", "2000", "-o", str(out)],
                       capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    cap = fileio.load(out)
    assert [c.name for c in cap.channels] == ["CLK"] and [a.name for a in cap.analog] == ["SQ", "SINE"]
    sq, sine = (a.volts() for a in cap.analog)
    assert set(np.round(sq, 3)) <= {-10.0, 10.0} and len(set(np.round(sq, 3))) == 2      # the demo's square wave
    assert sine.max() == pytest.approx(10, abs=0.1) and sine.min() == pytest.approx(-10, abs=0.1)


def test_info_explains_the_meta_flags(tmp_path):
    fileformat.write(tmp_path / "s.wireskein", 2_000_000, [logic()], time_base_slipped=True, trigger_tick=2000,
                     start_ns=5_000, start_uncertainty_ns=2_000)
    out = subprocess.run([sys.executable, "-m", "wireskein", "info", str(tmp_path / "s.wireskein")],
                         capture_output=True, text=True, check=True).stdout
    assert "time_base_slipped: the probe knows some samples were taken late" in out
    assert "trigger_tick 2000: the trigger at tick 2000 (1000.000 us from the start)" in out
    assert "+- 2 us" in out and ", id " in out


# ---------------- read as logic without being asked ----------------

def _bits(rng, n=1500, per=20):
    return np.repeat(rng.integers(0, 2, n), per).astype(float)


def test_the_threshold_a_digital_signal_asks_for():
    """The middle of the two levels, with a hysteresis after the noise (the same signals as wireskein-analysis's)."""
    from wireskein._engine.analog import auto_threshold
    rng = np.random.default_rng(9)
    b = _bits(rng)
    assert auto_threshold(b * 3.3) == (1.32, 1.98)
    for noise in (0.1, 0.26, 0.5):
        low, high = auto_threshold(b * 3.3 + rng.normal(0, noise, len(b)))
        assert 0.4 < low < high < 2.9
    low, high = auto_threshold(b * 4 - 2)                       # RS-485's difference
    assert -1 < low < high < 1
    x, v = 0.0, []
    for i in range(20_000):                                     # an open drain with a weak pull-up
        x += (3.3 - x) / 6.6 if (i // 10) % 2 else -x * 0.95
        v.append(x)
    low, high = auto_threshold(np.array(v))
    assert 0.1 < low < high < 2.5
    x, v = 0.0, []
    for i in range(20_000):                                     # a busy clock whose rises never level off
        x += (3.3 - x) / 30 if (i // 50) % 2 else -x * 0.3
        v.append(x)
    low, high = auto_threshold(np.array(v) + rng.normal(0, 0.03, len(v)))
    assert 0.3 < low < high < 2.0
    select = np.where(np.arange(20_000) // 3000 == 2, 0.0, 3.3) + rng.normal(0, 0.03, 20_000)
    low, high = auto_threshold(select)                          # a chip select's one window: two changes
    assert 1.0 < low < high < 2.3
    i = np.arange(20_000)                                       # the supply sags by 15 % now and then
    for share in (0.05, 0.3):
        up = np.where((i % 4000 < 4000 * share) & (i // 7 % 3 == 1), 0.0, 1.0)
        low, high = auto_threshold(up * np.where(i // 2500 % 2, 2.8, 3.3) + rng.normal(0, 0.03, len(i)))
        assert 0.8 < low < high < 2.4
    low, high = auto_threshold(np.where(i // 1500 == 2, 0.0, np.where(i // 2500 % 2, 2.8, 3.3)))    # and a select
    assert 0.8 < low < high < 2.4


def test_what_is_no_digital_signal_gets_no_threshold():
    from wireskein._engine.analog import auto_threshold
    t = np.arange(20_000)
    rng = np.random.default_rng(5)
    for what, v in {"a sine": 1.65 + 1.65 * np.sin(t / 50), "a ramp": 3.3 * (t % 200) / 200,
                    "a sound": np.sin(t / 13) + np.sin(t / 29) + np.sin(t / 57), "a supply": np.full(len(t), 3.3),
                    "a ripple of 50 mV": 3.3 + 0.05 * (t % 40 < 20), "noise": rng.normal(0, 1, len(t)),
                    "a supply switched on": 3.3 * (1 - np.exp(-np.maximum(t - 5000, 0) / 800)),
                    "a supply that dips": np.where((t > 5000) & (t < 7000), 2.2, 3.3),
                    "four levels": np.floor(t / 20) * 7 % 4, "nothing": np.full(100, np.nan)}.items():
        assert auto_threshold(v) is None, what


def test_a_current_keeps_its_unit_and_is_no_digital_signal(tmp_path):
    from wireskein._engine import analog, srio
    from wireskein._engine.model import AnalogTrace, Capture, Channel
    # a board that sleeps and wakes, in nA above a zero of 1 mA
    raw = np.tile(np.repeat(np.array([1_005_000, 21_000_000], np.uint32), 50), 10)
    a = AnalogTrace("I", raw, Fraction(100_000), Fraction(0), "analog", 32, 30, 1_000_000, 1, "A")
    cap = Capture(100_000.0, len(raw), [Channel("D0", 0, np.array([500]), 1)], {}, [a])
    assert analog.auto_logic(a, 100_000, []) is None
    a.unit = "V"
    assert analog.auto_threshold(a.volts() * 1000) is not None
    a.unit = "A"
    p = tmp_path / "i.sr"
    srio.write_sr(p, cap)
    for back in (srio.read_sr(p), load(p)):
        assert (back.analog[0].unit, list(back.analog[0].values[49:51])) == ("A", [1_005_000, 21_000_000])


def test_the_commands_words_for_a_threshold():
    from wireskein.cli import _thresholds
    assert _thresholds(["RX=1.65", "SDA=1.0,2.3", "AUX=off"]) == {"RX": 1.65, "SDA": (1.0, 2.3), "AUX": None}
    assert _thresholds(["off", "RX=1.65"]) == {"*": None, "RX": 1.65}
    with pytest.raises(ValueError, match="NAME=off or off"):
        _thresholds(["1.65"])


def test_a_recording_of_voltages_alone_is_read(monkeypatch):
    """An I2C bus on two analog lines (spikes, slow rises) beside a sound: read by the file's name alone; the sound no
    line of it; not read when told so."""
    from pathlib import Path
    from wireskein import decode
    f = Path(__file__).parent / "data" / "analog" / "i2c_voltages.wireskein"
    for rust in ("none", None):
        monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
        if rust:
            monkeypatch.setenv("WIRESKEIN_RUST", rust)
        p = decode.analyze_file(f)["parts"][0]
        (c,) = p["claims"]
        assert (c["protocol"], c["verdict"], c["roles"]) == ("i2c", "confirmed", {"scl": "SCL", "sda": "SDA"})
        assert [t["bytes"].replace(" ", "") for t in c["result"]["transactions"]] == ["00", "1980"]
        assert set(p["thresholds_found"]) == {"SCL", "SDA"}
        p = decode.analyze_file(f, thresholds={"*": None})["parts"][0]
        assert not p["claims"] and "thresholds_found" not in p
    assert [c.name for c in decode.as_logic(f).channels] == ["SCL", "SDA"]


@pytest.mark.parametrize("rust", ["none", None], ids=["python", "default"])
def test_an_overview_and_the_states_tell_of_voltages(monkeypatch, rust):
    """survey and states of a recording of voltages alone: they had nothing to say, as if nothing had moved. The
    bus's two lines as logic lines are, the sound by its range only."""
    from pathlib import Path
    from wireskein import states, survey
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    if rust:
        monkeypatch.setenv("WIRESKEIN_RUST", rust)
    f = Path(__file__).parent / "data" / "analog" / "i2c_voltages.wireskein"
    doc = survey.survey_file(f)
    lines = {x["name"]: x["edges"] for x in doc["lines"]}
    assert set(lines) == {"SCL", "SDA"} and lines["SCL"] > 2 * 27              # three bytes of nine clocks at least
    of = {a["name"]: a for a in doc["analog"]}
    assert set(of) == {"SCL", "SDA", "AUDIO"} and "read_at" not in of["AUDIO"]
    assert all(-0.1 < of[k]["min"] < of[k]["read_at"][0] < of[k]["read_at"][1] < of[k]["max"] < 3.6 for k in lines)
    assert any("AUDIO" in x and " V" in x for x in survey.text(doc))
    only = survey.survey_file(f, pins=["AUDIO"])
    assert only["lines"] == [] and [a["name"] for a in only["analog"]] == ["AUDIO"]
    (p,) = states.of_file(f)["parts"]
    assert set(p["lines"]) == set(p["thresholds_found"]) == {"SCL", "SDA"} and p["lines"]["SCL"][0]["level"] == 1
    (p,) = states.of_file(f, thresholds={"*": None, "SDA": 1.5})["parts"]
    assert set(p["lines"]) == {"SDA"} and "thresholds_found" not in p
    # a recording with logic lines alone: nothing more than before
    logic_only = Path(__file__).parent / "data" / "examples" / "mixed-0.wireskein"
    assert "analog" not in survey.survey_file(logic_only)
    assert all("thresholds_found" not in p for p in states.of_file(logic_only)["parts"])


def test_a_ringing_voltage_is_the_signal_its_logic_line_has():
    """An analog channel beside the logic line of the same wire: one signal, though it rings at the thresholds and so
    changes three times as often on one of the two; another wire's is not."""
    from wireskein._engine.analog import same_signal
    from wireskein._engine.model import Channel
    line = lambda edges, initial=1: Channel("X", initial, np.array(edges, np.int64))
    own = line([i * 100 for i in range(1, 100)])
    rings = [i * 100 + k for i in range(1, 100) for k in (0, 3, 5)]
    assert same_signal(line(rings), own, 1.0) and same_signal(own, line(rings), 1.0)
    assert not same_signal(line([e + 33 for e in rings]), own, 1.0)
    assert not same_signal(line(rings, 0), own, 1.0)
    assert not same_signal(line([]), own, 1.0) and not same_signal(own, line([5]), 1.0)


@pytest.mark.parametrize("rust", ["none", None], ids=["python", "default"])
def test_a_meter_s_readings_with_gaps(tmp_path, monkeypatch, rust):
    """A line held from reading to reading, with no value where none came: its range is that of the values there, in
    its own unit and as small as it is; a line with none at all is not told of."""
    from wireskein import _fileformat as fileformat
    from wireskein import decode
    monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
    if rust:
        monkeypatch.setenv("WIRESKEIN_RUST", rust)
    volts, charge = np.full(1000, 3.25, np.float32), np.full(1000, 0.00412, np.float32)
    volts[:7] = volts[300:400] = np.nan
    volts[500:], charge[600:] = 1.25, 0.0049
    lines = (("Voltage", volts, "V"), ("Charge", charge, "Ah"), ("None", np.full(1000, np.nan, np.float32), "A"))
    p = tmp_path / "m.wireskein"
    fileformat.write(p, 100, [fileformat.AnalogChannel(name, v.tobytes(), 1000, Fraction(100), Fraction(0), "analog-f32",
                                                       32, None, None, None, unit, {}) for name, v, unit in lines])
    (part,) = decode.analyze_file(p)["parts"]
    told = {d["line"]: (d["does"], d["low"], d["high"], d["unit"]) for d in part["other_lines"]}
    assert told == {"Voltage": ("voltage", 1.25, 3.25, "V"), "Charge": ("voltage", 0.00412, 0.0049, "Ah")}
