"""How finely a check sees what it looks at (verify._sampling), and I2C read as an input sees it: spikes left out,
a slow edge's crossings as one. Synthetic captures (gen.i2c), the truth being what was generated."""

import numpy as np

from wireskein._engine import gen
from wireskein.runlog import i2c
from wireskein.verify import CHECKS, _notices, _sampling

F = 100e3                      # SCL at 100 kHz: gen.i2c's halves are 5 us
TX = [{"addr": 0x42, "rw": "write", "bytes": [0x5A, 0x01]}, {"addr": 0x42, "rw": "read", "bytes": [0x10]}]


def waves(data_at=0.5):
    scl, sda = gen.Wave(1), gen.Wave(1)
    end = gen.i2c(scl, sda, 20e-6, TX, F, data_at=data_at)
    return scl, sda, end


def capture(rate, scl, sda, end, phase=0.0, meta=None):
    cap = gen.quantize({"SCL": scl, "SDA": sda}, rate, end + 20e-6, np.random.default_rng(0), t_start=-phase)
    if meta:
        cap.meta.update(meta)
    return cap


def judge(cap, **k):
    x = i2c("SCL", "SDA", TX, **k)
    ok, got, why = CHECKS["i2c"](cap, x)
    ok, why = _sampling(ok, why, got, x, cap)
    ok, why, found = _notices(ok, why, got, x, cap)
    return ok, got, why, found


def test_a_clock_under_five_samples_a_half_is_still_read_and_told_with_the_rate_to_take():
    scl, sda, end = waves()
    ok, got, why, found = judge(capture(600e3, scl, sda, end))       # 3 samples a half
    assert ok is True, why                                           # read all the same
    assert got["sampling"]["lengths"][0]["samples"] == 3.0
    u = [n for n in found if n["kind"] == "under_rate" and n["whole"]]
    assert len(u) == 1 and u[0]["least_rate_hz"] == 1e6 and u[0]["best_rate_hz"] == 2e6


def test_a_test_that_wants_it_strict_limits_under_rate():
    scl, sda, end = waves()
    ok, _, why, _ = judge(capture(600e3, scl, sda, end), notices={"under_rate": "ng"})
    assert ok is False and "under_rate" in why


def test_at_ten_samples_a_half_it_answers_and_says_how_finely():
    scl, sda, end = waves()
    ok, got, why, found = judge(capture(2e6, scl, sda, end))          # 10 samples a half: 500 ns
    assert ok is True, why
    assert got["sampling"]["interval_s"] == 5e-7 and got["sampling"]["lengths"][0]["samples"] == 10.0
    # the spikes it would tell (50 ns) are a tenth of a sample: that part is not answered, and said so
    under = [n for n in found if n["kind"] == "under_rate"]
    assert len(under) == 1 and under[0]["what"].startswith("a spike") and under[0]["samples"] == 0.1


def test_a_glitch_filter_as_wide_as_the_spikes_leaves_them_unseen():
    scl, sda, end = waves()
    cap = capture(200e6, scl, sda, end, meta={"probe": {"glitch_filter_ns": 100}})
    ok, _, why, found = judge(cap)
    under = [n for n in found if n["kind"] == "under_rate"]
    assert ok is True and len(under) == 1 and abs(under[0]["glitch_filter_s"] - 1e-7) < 1e-15


def test_a_spike_on_sda_while_scl_is_high_is_left_out_as_an_input_does():
    # 20 ns low on SDA in the middle of a high SCL: a START and a STOP to a reader without a spike filter
    scl, sda, end = waves()
    at = scl.times[3] + 1e-6                                          # a while after an SCL rise inside the address
    sda.times = sorted(sda.times + [at, at + 20e-9])
    ok, got, why, found = judge(capture(200e6, scl, sda, end))
    assert ok is True, why
    assert [n["width_ticks"] for n in found if n["kind"] == "bus_glitch"] == [4]


def test_a_slow_edge_crossing_three_times_reads_as_one_and_is_told():
    # SCL's rise crossing the threshold three times over 150 ns (a weak pull-up with noise on it)
    scl, sda, end = waves(data_at=0.1)
    rise = scl.times[3]
    scl.times = sorted(scl.times + [rise + 60e-9, rise + 150e-9])     # up at rise, down 60 ns on, up 150 ns on
    ok, got, why, found = judge(capture(100e6, scl, sda, end))
    assert ok is True, why
    slow = [n for n in found if n["kind"] == "slow_edge"]
    assert len(slow) == 1 and slow[0]["line"] == "scl" and slow[0]["changes"] == 3 and slow[0]["to"] == 1


def test_i2c_reads_on_scl_rising_whatever_the_lines_suggest():
    # a target that moves SDA well before SCL's rise (0.7 into the low: 1.5 us ahead at 100 kHz, as a SoftWire
    # target does) makes the data look sampled on the falling edge; one read alone in a check's window gave the
    # lines no other say, and nothing was decoded. A clock given as I2C is read on I2C's own edge too
    tx = [{"addr": 0x42, "rw": "read", "bytes": [0x94, 0xE0, 0xAC, 0x89]}]
    scl, sda = gen.Wave(1), gen.Wave(1)
    end = gen.i2c(scl, sda, 20e-6, tx, F, data_at=0.7)
    cap = capture(100e6, scl, sda, end)
    ok, got, why = CHECKS["i2c"](cap, i2c("SCL", "SDA", tx))
    assert ok is True, why
    assert [t["bytes"] for t in got["transactions"]] == [[0x94, 0xE0, 0xAC, 0x89]]


def test_five_samples_a_half_reads_at_every_phase_of_the_sample_grid():
    # the data changing midway in SCL's low is 2 samples from one edge and 3 from the other, either way round by
    # where the grid falls: both edges are tried, and I2C reads on the rising one
    scl, sda, end = waves()
    for phase in np.linspace(0, 1e-6, 7, endpoint=False):
        ok, _, why, _ = judge(capture(1e6, scl, sda, end, phase))
        assert ok is True, (phase, why)


def test_a_clock_clipped_short_by_a_slow_rise_is_kept_as_a_clock():
    # a controller counts its high from releasing SCL: through a slow rise the line is high for a moment only (40 ns
    # here), and the devices take it as a clock all the same. A spike filter alone would drop it and lose a bit
    scl, sda, end = waves(data_at=0.1)
    rise = scl.times[5]                                               # a rise inside the address byte
    i = scl.times.index(rise)
    scl.times[i + 1] = rise + 40e-9                                   # its fall, 40 ns on
    ok, got, why, found = judge(capture(100e6, scl, sda, end))
    assert ok is True, why
    assert any(n["kind"] == "bus_glitch" and n["width_ticks"] == 4 for n in found)   # still told as short


def test_a_spike_in_the_middle_of_scl_low_is_no_clock():
    # 20 ns high on SCL halfway through a low (a neighbour's edge picked up): the low on either side is half the
    # usual one, so it is a spike, left out, not a clock clipped short
    scl, sda, end = waves(data_at=0.1)
    fall, rise = scl.times[4], scl.times[5]                           # a low inside the address byte
    mid = (fall + rise) / 2
    scl.times = sorted(scl.times + [mid, mid + 20e-9])
    ok, got, why, found = judge(capture(100e6, scl, sda, end))
    assert ok is True, why


def test_every_check_that_tells_under_rate_takes_a_limit_on_it():
    import inspect
    from wireskein import runlog, verify
    src = inspect.getsource(verify._lengths)
    for kind in verify.CHECKS:
        if f'"{kind}"' in src:
            assert "notices" in inspect.signature(getattr(runlog, kind)).parameters, kind
        for told in verify.NOTICES.get(kind, {}):
            assert "notices" in inspect.signature(getattr(runlog, kind)).parameters, (kind, told)


def test_a_check_of_limits_shows_the_shortest_it_looks_at(tmp_path):
    from wireskein.runlog import Recorder, i2c_timing
    from wireskein.verify import lines, verify
    scl, sda, end = waves()
    cap = capture(50e6, scl, sda, end)
    level = sum((c.level_at(np.arange(cap.n_samples)).astype(np.uint8) << k) for k, c in enumerate(cap.channels))
    rec = Recorder(tmp_path / "run")
    with rec.section(1, "t", expect=[i2c_timing("SCL", "SDA", "standard")]):
        rec.capture(rec.armed(), 50e6, interleaved=level.astype(np.uint8).tobytes(), names=["SCL", "SDA"])
    rec.close()
    said, = lines(verify(tmp_path / "run"), ok=True)
    assert "[t_su_dat min 250 ns: 12.5 samples of 20 ns]" in said, said
