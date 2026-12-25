"""Wrong claims the bench's tuning suites showed (rust plan notes §69), each case made as the bench makes it (eval's
generator or frozen set, bench/wsbench/data.py's transforms): neither engine claims a protocol that is not on the
lines. Truth from the generator."""
import importlib.util
import os
import sys
from pathlib import Path

import pytest

from wireskein import _engines, _rust, decode

ROOT = Path(__file__).resolve().parent.parent
HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
ENGINES = [{}, {_engines.ENGINE_ENV: "rust"}] if HAS_CORE else [{}]


def _case(ref: str, source: str, chain: str):
    """The bench's case (bench/wsbench/data.py's load_case): its capture and truth."""
    sys.path.insert(0, str(ROOT / "eval"))
    data = sys.modules.get("_wsbench_data")
    if data is None:
        spec = importlib.util.spec_from_file_location("_wsbench_data", ROOT / "bench" / "wsbench" / "data.py")
        data = importlib.util.module_from_spec(spec)
        sys.modules["_wsbench_data"] = data      # (its dataclasses look their module up)
        spec.loader.exec_module(data)
    case = data.load_case(ref, source, chain)
    return case.cap, case.truth


def _claims(env: dict, cap):
    """The claims of cap with WIRESKEIN_ENGINE as env says (Python's where empty), put back after."""
    keep = {k: os.environ.pop(k, None) for k in (_rust.RUST_ENV, _engines.ENGINE_ENV)}
    os.environ.update({_rust.RUST_ENV: "none", **env} if not env else env)
    try:
        return decode.export(decode.analyze(cap), cap)["claims"]
    finally:
        for k in (_rust.RUST_ENV, _engines.ENGINE_ENV):
            os.environ.pop(k, None)
            if keep[k] is not None:
                os.environ[k] = keep[k]


def _held(claims):
    return [(c["protocol"], c["roles"]) for c in claims if c["verdict"] in ("confirmed", "likely")]


@pytest.mark.parametrize("env", ENGINES)
def test_a_select_under_a_free_clock_is_no_mdio(env):
    """spinor-5: a flash's SPI beside a free-running 12.5 MHz clock. The select's long low under that clock is 32 ones
    and then zeros: clause 45's start 00, the rest 0 - its turnaround's first bit too, which a clause 45 frame has 1
    (Python's decl/mdio.toml; the Rust core read the frame, MDIO likely on the clock and the select, the SPI without
    its select)."""
    cap, truth = _case("gen:spinor::5:0.0", "gen:spinor", "")
    (bus,) = truth["buses"]
    held = _held(_claims(env, cap))
    assert not [h for h in held if h[0] == "mdio"], held
    assert any(p == "spi" and r.get("cs") == bus["roles"]["cs"] for p, r in held), held


@pytest.mark.parametrize("env", ENGINES)
def test_no_i2c_on_a_clock_idling_low(env):
    """nack-16 + bounce:0.1: an SPI in mode 0 (its clock idling low) whose bounced MOSI changes while the clock is
    high. I2C's lines idle high, pulled up: no I2C there (Python read one of two frames, likely)."""
    cap, truth = _case("gen:mixed:nack:16:0.0", "gen:mixed/nack", "bounce:0.1")
    spi = next(b for b in truth["buses"] if b["protocol"] == "spi")
    held = _held(_claims(env, cap))
    assert not [h for h in held if h[0] == "i2c" and spi["roles"]["clk"] in h[1].values()], held


@pytest.mark.parametrize("env", ENGINES)
def test_no_i2c_on_a_clock_running_outside_its_frames(env):
    """mixed-107 + bounce:0.5: a decoy's line as SCL, the bus's SCL as its SDA, one frame of 9n bits read where the
    "SCL" runs on outside it, never resting high. A master clocks its transfers only (the Rust core's i2c rests,
    Python's clock_rests): no I2C there (Python's likely 0.7)."""
    ref = str(ROOT / "eval" / "corpus" / "synth" / "tuning" / "synth-mixed-107.wireskein")
    cap, truth = _case(ref, "set:tuning", "bounce:0.5")
    (bus,) = truth["buses"]
    held = _held(_claims(env, cap))
    assert not [h for h in held if h[0] == "i2c" and h[1] != bus["roles"]], held


@pytest.mark.parametrize("env", ENGINES)
def test_mdio_beside_crosstalk_is_mdio(env):
    """protomix-264 + xtalk:0.3: MDIO whose MDC takes a pulse of a tick inside its highs. Cleaned by dropping each
    change within a third of a half period of the one before, the pulse went with the high's first part and the rise
    moved past the PHY's next bit (a read's turnaround 11, a frame lost: MDIO 0.58, the SPI of its lines confirmed in
    the Rust core). Short runs out the shortest first, every frame reads."""
    cap, truth = _case("gen:protomix::264:0.0", "gen:protomix", "xtalk:0.3")
    bus = next(b for b in truth["buses"] if b["protocol"] == "mdio")
    held = _held(_claims(env, cap))
    assert ("mdio", bus["roles"]) in held, held
    assert not [h for h in held if h[0] == "spi"], held


@pytest.mark.parametrize("env", ENGINES)
def test_an_ir_receiver_under_crosstalk_has_no_carrier(env):
    """protomix-133 + xtalk:0.3: an IR receiver's output (no carrier) beside a JTAG clock's crosstalk, ticks-wide
    pulses outnumbering its marks. Modulated is told by the active pulses' time as well as their count: no carrier of
    6.7 MHz."""
    cap, truth = _case("gen:protomix::133:0.0", "gen:protomix", "xtalk:0.3")
    bus = next(b for b in truth["buses"] if b["protocol"] == "ir_nec")
    claims = [c for c in _claims(env, cap) if c["protocol"] == "ir_nec" and c["verdict"] in ("confirmed", "likely")]
    assert claims and all(c["roles"] == bus["roles"] and c["params"].get("carrier_hz") is None for c in claims), claims


@pytest.mark.parametrize("env", ENGINES)
def test_can_fd_nominal_rate_refit_under_bounces(env):
    """protocols-665 + bounce:0.1: CAN FD at 1 Mb/s (4 Mb/s data). The nominal bit time fit to the whole line took
    the data phase's runs and the bounces' falls (Python 1.031 Mb/s, a wrong confirmed claim); refit to the frames'
    nominal phases, as the Rust core's can::nominal_refit, both read 1.002 Mb/s."""
    cap, truth = _case("gen:protocols::665:0.0", "gen:protocols", "bounce:0.1")
    (c,) = [c for c in _claims(env, cap) if c["protocol"] == "can"]
    assert abs(c["params"]["bitrate"] / 1e6 - 1) < 0.01, c["params"]


@pytest.mark.parametrize("env", ENGINES)
def test_a_flat_line_of_crosstalk_is_no_spi_data(env):
    """spixtalk-47: an SPI beside a decoy clock aliased flat at the rate, the SPI clock's crosstalk pulses on it at its
    edges. Python read it as one more data line (its bits the pulses at the sampling edges), confirmed: a data line's
    bits are held from before the edge (data_held), and the bus is read again without the line that holds none."""
    cap, truth = _case("gen:spixtalk::47:0.0", "gen:spixtalk", "")
    (bus,) = truth["buses"]
    held = _held(_claims(env, cap))
    assert not [h for h in held if h[0] == "spi" and set(h[1].values()) - set(bus["roles"].values())], held


@pytest.mark.parametrize("env", ENGINES)
def test_a_data_line_under_crosstalk_stays_in_its_bus(env):
    """mixed-256 + xtalk:0.3: an SPI's MOSI with the crosstalk of its own clock on 30 % of the clock's edges misses
    its level at as many sampling edges (held 0.7). It changes no more often than the clock, so data_held lets it
    be; weighed by it, the bus was confirmed without its MOSI, its roles wrong."""
    cap, truth = _case("gen:mixed::256:0.0", "gen:mixed", "xtalk:0.3")
    bus = next(b for b in truth["buses"] if b["roles"]["clk"] == "D7")
    spi = [r for p, r in _held(_claims(env, cap)) if p == "spi" and r.get("clk") == "D7"]
    assert spi and all(set(r.values()) == set(bus["roles"].values()) for r in spi), spi


@pytest.mark.parametrize("env", ENGINES)
def test_can_fd_nominal_rate_where_data_bits_outnumber(env):
    """canfd-38: CAN FD at 250 kb/s (1 Mb/s data), its data phases' runs of 3 and 5 bits (0.75 and 1.25 nominal bits)
    outnumbering the nominal ones: the whole line's fit 5 % short, the refit to the nominal phases at a tolerance of
    0.15 left with too few intervals (both engines confirmed 264 kb/s). Refit in passes, the first wide."""
    cap, truth = _case("gen:canfd::38:0.0", "gen:canfd", "")
    (bus,) = truth["buses"]
    (c,) = [c for c in _claims(env, cap) if c["protocol"] == "can"]
    assert abs(c["params"]["bitrate"] / bus["params"]["bitrate"] - 1) < 0.01, c["params"]


@pytest.mark.parametrize("env", ENGINES)
def test_tdm_padding_through_bounces(env):
    """audio-53 + bounce:0.1: TDM of 4 slots of 16 bits, 12-bit words, at 8 samples a bit with bounces. A bounce read
    at a sampling edge flips a padding bit in a slot now and then: padding taken as the bits the same in every slot
    was none, the words read as 16 bits (the Rust core confirmed). The padding is the bits most slots hold, above
    chance."""
    cap, truth = _case("gen:audio::53:0.0", "gen:audio", "bounce:0.1")
    (bus,) = truth["buses"]
    want = bus["params"]["check"]
    claims = [c for c in _claims(env, cap) if c["protocol"] == "i2s" and c["verdict"] in ("confirmed", "likely")]
    assert claims and all(c["params"].get(k) == v for c in claims for k, v in want.items()), claims


@pytest.mark.parametrize("env", ENGINES)
def test_one_wire_through_bounces_is_no_uart(env):
    """pulse-lowrate-40 + bounce:0.5: 1-Wire at 1 MS/s (a write-1 low of some 10 samples) whose bounces of 1-3
    samples take its slots apart. Its lines are read with wider pulses out (up to half its short lows), its 1-Wire
    reading sure, and no UART is read of its slots (Python's UART likely; the Rust core's lib.rs `taken`, now in both)."""
    cap, truth = _case("gen:pulse:lowrate:40:0.0", "gen:pulse/lowrate", "bounce:0.5")
    ow = {b["roles"]["dq"] for b in truth["buses"] if b["protocol"] == "onewire"}
    held = _held(_claims(env, cap))
    assert not [h for h in held if h[0] == "uart" and set(h[1].values()) & ow], held


@pytest.mark.parametrize("env", ENGINES)
def test_a_slow_pwm_is_no_sd_card_data(env):
    """sdspi-lowrate-38: an SD card's SPI at 5 samples a clock period beside a 29 kHz PWM, its select low nearly
    throughout. The Rust core took the PWM as data for changing inside the select's windows (98 % of its changes)
    and read the bus with it as a third data line, confirmed; a line is held by the windows when it changes outside
    them at most 5 % as often as the time they leave would have it."""
    cap, truth = _case("gen:sdspi:lowrate:38:0.0", "gen:sdspi/lowrate", "")
    (bus,) = truth["buses"]
    held = _held(_claims(env, cap))
    assert not [h for h in held if h[0] == "spi" and set(h[1].values()) - set(bus["roles"].values())], held


def _spi_on(env, cap, clk):
    return [r for p, r in _held(_claims(env, cap)) if p == "spi" and r.get("clk") == clk]


@pytest.mark.parametrize("env", ENGINES)
def test_a_data_line_under_a_fast_neighbours_crosstalk_is_read(env):
    """spivar-121 + xtalk:0.3:01: an SPI at 8 samples a clock period whose MISO lies beside a free 1 MHz clock (a run
    of 2 samples): the crosstalk's pulses of 1-3 samples outnumber the line's own changes 25 to 1, no cleaning at a
    share of the clock's half period takes them out, and the line was no data of the bus - both engines confirmed it
    without its MISO. Each line is also read in the view of its role, a data line's runs shorter than 3/4 of a period
    out: its changes fall in the frames, away from the sampling edges, and the bus is read whole (rust plan notes
    §71)."""
    cap, truth = _case("gen:spivar::121:0.0", "gen:spivar", "xtalk:0.3:01")
    (bus,) = truth["buses"]
    spi = _spi_on(env, cap, bus["roles"]["clk"])
    assert spi and all(set(r.values()) == set(bus["roles"].values()) for r in spi), spi


@pytest.mark.parametrize("env", ENGINES)
def test_a_select_under_crosstalk_is_read(env):
    """spivar-185 + xtalk:0.3: an SPI's select, 4 changes of its own, beside a line whose crosstalk puts 420 pulses on
    it: Python's survey took it as a line too busy to select, and the bus was confirmed without it. In the view of a
    select (runs shorter than a period out) its windows hold the frames, each inside one and snug at its start."""
    cap, truth = _case("gen:spivar::185:0.0", "gen:spivar", "xtalk:0.3")
    (bus,) = truth["buses"]
    spi = _spi_on(env, cap, bus["roles"]["clk"])
    assert spi and all(set(r.values()) == set(bus["roles"].values()) for r in spi), spi


@pytest.mark.parametrize("env", ENGINES)
def test_a_free_clock_is_no_select_in_its_role_view(env):
    """spivar-14: an SPI with no select beside a 12 MHz clock that runs in one stretch. In a select's view its runs go
    and two long ones are left, framing the bus's transfers - read so, the bus's frames were two, none whole, and
    Python confirmed the clock as the select. A select found by the frames reads them as the reading did (its fit
    against the reading's) and is snug round them."""
    cap, truth = _case("gen:spivar::14:0.0", "gen:spivar", "")
    (bus,) = truth["buses"]
    spi = _spi_on(env, cap, bus["roles"]["clk"])
    assert spi and all(set(r.values()) == set(bus["roles"].values()) for r in spi), spi


@pytest.mark.parametrize("env", ENGINES)
def test_selects_sharing_a_clocks_frames_are_read(env):
    """spimulti-3 + xtalk:0.3:01: one SPI clock with a target on each of its selects, one select under its neighbour's
    crosstalk read by no reading - the frames of its target were read without a select and confirmed so (Python). No
    one line's windows hold the frames, the selects' between them do, each frame in one only: each of them is read as
    a select of the bus (rust plan notes §72, spivar-1037's shape)."""
    cap, truth = _case("gen:spimulti::3:0.0", "gen:spimulti", "xtalk:0.3:01")
    spi = _spi_on(env, cap, truth["buses"][0]["roles"]["clk"])
    assert spi and {r.get("cs") for r in spi} == {b["roles"]["cs"] for b in truth["buses"]}, spi


@pytest.mark.parametrize("env", ENGINES)
def test_a_select_split_by_a_fast_neighbours_crosstalk_is_read(env):
    """spicsx/lowrate-3: an SPI at 3-4 samples a clock period whose selects lie beside a fast line in bursts: their
    crosstalk's pulses run on past a clock period and split each select's windows, and both engines confirmed the bus
    without them. A select's view is also taken at twice and four times the period (up to a frame), where its windows
    hold the frames whole (rust plan notes §72, spivar-1035's shape)."""
    cap, truth = _case("gen:spicsx:lowrate:3:0.0", "gen:spicsx/lowrate", "")
    spi = _spi_on(env, cap, truth["buses"][0]["roles"]["clk"])
    assert spi and {r.get("cs") for r in spi} == {b["roles"]["cs"] for b in truth["buses"]}, spi


@pytest.mark.parametrize("env", ENGINES)
def test_a_free_clocks_burst_away_from_the_frames_is_no_targets_data(env):
    """spimulti-107 + xtalk:0.3: one SPI clock with a target on each of three selects, beside a free 1 MHz clock that
    runs in one burst away from the transfers. Read without a select it kept to the clock as a third data line (flat
    through the frames), and with the selects found from the frames each target was read with it - Python confirmed
    all three so. A line moving as captured that its data view leaves with no data in the frames is none of the bus's,
    in no reading of its clock (rust plan notes §73, spimulti-1053's shape)."""
    cap, truth = _case("gen:spimulti::107:0.0", "gen:spimulti", "xtalk:0.3")
    spi = _spi_on(env, cap, truth["buses"][0]["roles"]["clk"])
    want = {frozenset(b["roles"].values()) for b in truth["buses"]}
    assert spi and {frozenset(r.values()) for r in spi} == want, spi


@pytest.mark.parametrize("env", ENGINES)
def test_a_select_with_empty_selections_is_found_from_the_frames(env):
    """spicsx-59: an SPI of four transfers (88 bits) whose select also makes two selections with no clock in them, a
    fast burst line beside the select. Its view at two and four periods changes 12 times, more than an eighth as often
    as the frames' bits, and the role step left it out: the bus was confirmed without its select. A select found from
    the frames needs half of its windows at the level, at least, to hold frames - 4 of 6 here (rust plan notes §74)."""
    cap, truth = _case("gen:spicsx::59:0.0", "gen:spicsx", "")
    (bus,) = truth["buses"]
    spi = _spi_on(env, cap, bus["roles"]["clk"])
    assert spi and all(r.get("cs") == bus["roles"]["cs"] for r in spi), spi


@pytest.mark.parametrize("env", ENGINES)
def test_i2s_through_bounces_whose_clock_gains_edges(env):
    """audio-31 + bounce:0.1: right-justified I2S, 24-bit words in 32-bit slots, at 8.5 samples a bit with bounces.
    The bit clock rebuilt through them gains or loses an edge now and then, WS's runs 31 to 34 sampling edges where
    32 were sent, under 90 % of one length: no I2S (the Rust core's SPI likely in its place). WS's runs are counted
    in time, within an edge and half a bit of the slot, each change at WS's own; the reading as sure as the share of
    exactly the slot (0.69 here: Python's ambiguous, the Rust core's likely) (rust plan notes §74)."""
    cap, truth = _case("gen:audio::31:0.0", "gen:audio", "bounce:0.1")
    (bus,) = truth["buses"]
    claims = _claims(env, cap)
    assert [c for c in claims if c["protocol"] == "i2s" and c["roles"] == bus["roles"]], claims
    held = _held(claims)
    assert not [h for h in held if h[0] == "spi" and set(h[1].values()) & set(bus["roles"].values())], held


@pytest.mark.parametrize("env", ENGINES)
def test_another_buss_line_at_a_slower_frames_pace_is_no_data(env):
    """mixed-freqhop-16: an SPI whose clock's rate changes frame by frame, an I2C beside it. In the slowest frame the
    I2C's SCL changes about twice a sampled bit, past chance in the frames and away from the sampling edges at the
    frames' pace (the median's): the role step took it as the SPI's data, and Python confirmed the bus so (the I2C's
    clock with it). A data line changes once between two sampling edges at most (rust plan notes §75)."""
    ref = str(ROOT / "eval" / "corpus" / "synth" / "freqhop" / "synth-mixed-freqhop-16.wireskein")
    cap, truth = _case(ref, "set:freqhop", "")
    bus = next(b for b in truth["buses"] if b["protocol"] == "spi")
    spi = _spi_on(env, cap, bus["roles"]["clk"])
    assert spi and all(set(r.values()) <= set(bus["roles"].values()) for r in spi), spi


@pytest.mark.parametrize("env", ENGINES)
def test_two_buses_at_one_pace_keep_their_own_data(env):
    """mixed-baudhop-10: two SPI buses at about 500 kHz whose transfers overlap in part. Each one's data lines change
    between the other's sampling edges, as data does, inside its frames past chance: the role step added the first
    bus's MOSI and MISO to the second's reading, as sure as its own (both ambiguous in Python, the second in the Rust
    core). A line the role step finds is no reading's where another clock's reading has it as its data and keeps it
    to its frames better (rust plan notes §76)."""
    ref = str(ROOT / "eval" / "corpus" / "synth" / "baudhop" / "synth-mixed-baudhop-10.wireskein")
    cap, truth = _case(ref, "set:baudhop", "")
    held = _held(_claims(env, cap))
    for bus in (b for b in truth["buses"] if b["protocol"] == "spi"):
        assert [r for p, r in held if p == "spi" and set(r.values()) == set(bus["roles"].values())], held


@pytest.mark.parametrize("env", ENGINES)
def test_an_open_drain_bus_rising_slowly_keeps_its_conditions(env):
    """nack-67 + odslow:1000: an I2C at 400 kHz taken at 4 MS/s whose lines rise over a microsecond. Its clock's highs
    are a sample or two: gated at a quarter of its period (a spike's measure) they went as pulses, and its START and
    STOP conditions were near no clock edge but the far ones of a run many bits long - 2 of 17 clear, Python's I2C
    0.117 and a reading of another line as its SDA claimed (the Rust core's 0.869). The conditions are measured
    against the clock as the reading's view has it, as the Rust core's (rust plan notes §76)."""
    cap, truth = _case("gen:mixed:nack:67:0.0", "gen:mixed/nack", "odslow:1000")
    bus = next(b for b in truth["buses"] if b["protocol"] == "i2c")
    held = _held(_claims(env, cap))
    assert [r for p, r in held if p == "i2c" and r == bus["roles"]], held
    assert not [r for p, r in held if p == "i2c" and r["scl"] == bus["roles"]["scl"] and r != bus["roles"]], held


@pytest.mark.parametrize("env", ENGINES)
def test_a_select_found_reads_the_frames_it_holds(env):
    """nack-50 + spike:0.1: an SPI beside two I2C buses. The role step found the second I2C's SDA a select holding
    the SPI's frames, and its reading with it read 3 frames of 14, as sure as the reading it came from (the Rust
    core's 0.999, the SPI ambiguous). A reading of the lines found is as sure as the share of the bits it reads of
    those (rust plan notes §76)."""
    cap, truth = _case("gen:mixed:nack:50:0.0", "gen:mixed/nack", "spike:0.1")
    bus = next(b for b in truth["buses"] if b["protocol"] == "spi")
    held = _held(_claims(env, cap))
    assert [r for p, r in held if p == "spi" and set(r.values()) == set(bus["roles"].values())], held


@pytest.mark.parametrize("env", ENGINES)
def test_windows_the_capture_cuts_every_one_are_no_select_seen(env):
    """mixed-189 + xtalk:0.3:01: an SPI beside an I2C. The I2C's SCL, busy in the middle of the capture only, frames
    all of the SPI's transfers in its two windows, one from the capture's start and one to its end: read as the SPI's
    select with no frame whole, 0.9 on four lines over the reading without it at 0.996 on three (the Rust core's claim,
    confirmed). A select whose windows the capture cuts, every one, weighs as a single window does (rust plan notes
    §77)."""
    cap, truth = _case("gen:mixed::189:0.0", "gen:mixed", "xtalk:0.3:01")
    bus = next(b for b in truth["buses"] if b["protocol"] == "spi")
    held = _held(_claims(env, cap))
    spi = [r for p, r in held if p == "spi"]
    assert spi and all(set(r.values()) == set(bus["roles"].values()) for r in spi), held


@pytest.mark.parametrize("env", ENGINES)
@pytest.mark.parametrize("chain", ["", "bounce:0.1"])
def test_a_pwm_near_whole_frames_is_no_frame_sync(env, chain):
    """audio-302: TDM of 8 slots of 32 bits, its frame sync a slot wide, beside a PWM whose period is by chance
    280.006 bits, active 18 of them: read as TDM frames of 35 slots of 8 bits, as sure as the real frame sync's
    (Python's ambiguous, the Rust core's claim confirmed). A frame sync active for a bit, a slot or half the frame is a
    usual one; another weighs as an odd I2S slot does (rust plan notes §77)."""
    cap, truth = _case("gen:audio::302:0.0", "gen:audio", chain)
    (bus,) = truth["buses"]
    held = _held(_claims(env, cap))
    assert [r for p, r in held if p == "i2s" and r == bus["roles"]], held
    assert not [r for p, r in held if p == "i2s" and r != bus["roles"]], held


@pytest.mark.parametrize("env", ENGINES)
def test_a_line_framing_one_transfer_of_three_windows_is_no_select(env):
    """audio-98 + bounce:0.1: TDM beside a line changing six times at random. One of its windows holds all of the bit
    clock's run, the other two none: Python read it as an SPI's select of one frame of 801 bytes and confirmed it
    (its select_used asked four windows or more, inside the capture). A select's windows are counted as the Rust core
    counts them, those the capture cuts too, however few (rust plan notes §77)."""
    cap, truth = _case("gen:audio::98:0.0", "gen:audio", "bounce:0.1")
    (bus,) = truth["buses"]
    held = _held(_claims(env, cap))
    assert not [r for p, r in held if p == "spi" and set(r.values()) & set(bus["roles"].values())], held


@pytest.mark.parametrize("env", ENGINES)
def test_a_select_found_is_read_at_the_level_holding_the_frames(env):
    """spixtalk/multi-280: three targets on one clock; one select selects its target twice, a byte each, and stays
    idle round the other targets' six transfers. The role step found it by its low windows each holding a frame;
    read again, Python decided its level anew by how much of each window the clock fills, and the one idle window
    filled as much of itself (0.82) as the two selections did: high taken as active, the target lost to a reading
    without a select. A select the role step finds is read at the level of its windows holding the frames (rust plan
    notes §78)."""
    cap, truth = _case("gen:spixtalk:multi:280:0.0", "gen:spixtalk/multi", "")
    held = _held(_claims(env, cap))
    want = sorted(tuple(sorted(b["roles"].values())) for b in truth["buses"])
    got = sorted(tuple(sorted(r.values())) for p, r in held if p == "spi")
    assert got == want, held


@pytest.mark.parametrize("env", ENGINES)
@pytest.mark.parametrize("seed,clk", [(132, "D9"), (571, "D1"), (766, "D9")])
def test_a_line_holding_every_burst_leaves_the_targets_set_its_place(env, seed, clk):
    """spimultimix-132, -571, -766: one SPI clock with a target on each of two or three selects, among a UART's and an
    I2C's lines. A line of another bus whose wide windows held every burst of the clock was the best set of selects
    (the Rust core's `shared`), alone no bus, and the targets' own set was never tried; or the select of a target of
    a few transfers was past the selects framing best (Python's GROUP_SELECTS) and its transfers went to the reading
    without one: the bus confirmed with no select. The sets are taken in turn, the first making a bus taken, and the
    lines of every set of selects holding the bursts are read (rust plan notes §83, spimultimix-1022's shape)."""
    cap, truth = _case(f"gen:spimultimix::{seed}:0.0", "gen:spimultimix", "")
    want = sorted(tuple(sorted(b["roles"].values())) for b in truth["buses"]
                  if b["protocol"] == "spi" and b["roles"]["clk"] == clk)
    held = _held(_claims(env, cap))
    got = sorted(tuple(sorted(r.values())) for p, r in held if p == "spi" and r.get("clk") == clk)
    assert len(want) >= 2 and got == want, held


@pytest.mark.parametrize("env", ENGINES)
def test_a_select_s_own_edge_on_the_clock_cuts_no_transfer(env):
    """spimulti-802 + xtalk:0.3:01: two targets on one clock; a select's rise coupled into the clock a tick after
    its last transfer, a pulse the clock's last burst ran on into past the window: the select seemed to cut a
    transfer and was no target (the Rust core's shared, SHARED_CUT), its transfers read without a select (rust plan
    notes §87, holdout spimulti-1122 + xtalk:0.3's shape). The bursts are taken as the clock is and with its pulses of
    a sample out, a select cutting them in both."""
    cap, truth = _case("gen:spimulti::802:0.0", "gen:spimulti", "xtalk:0.3:01")
    held = _held(_claims(env, cap))
    want = sorted(tuple(sorted(b["roles"].values())) for b in truth["buses"] if b["protocol"] == "spi")
    got = sorted(tuple(sorted(r.values())) for p, r in held if p == "spi")
    assert got == want, held


@pytest.mark.parametrize("env", ENGINES)
def test_a_free_clock_s_lone_burst_is_no_rival_to_sd(env):
    """protocols-317 + bounce:0.1: SD's CMD line on its clock beside a free-running 1 MHz decoy clock. Python framed
    the decoy's run through the capture as a whole burst between two the capture's ends cut (a view taking a few of
    its pulses out) and read it as an SPI of the CMD line at 0.81, a rival leaving SD likely; a lone burst beside the
    pieces the capture cuts is a lone burst (single_frame_penalty; the Rust core's SINGLE_BURST, rust plan notes §87)."""
    cap, truth = _case("gen:protocols::317:0.0", "gen:protocols", "bounce:0.1")
    claims = _claims(env, cap)
    sd = [c for c in claims if c["protocol"] == "sdmmc"]
    assert [c["verdict"] for c in sd] == ["confirmed"], claims


@pytest.mark.parametrize("env", ENGINES)
def test_conditions_on_a_fast_bus_s_clock_edges_are_told_by_the_gated_clock(env):
    """An ESP32-P4's 1 MHz I2C (EmbedBenchDeviceData's ENV III, nack answers) taken at 5 MS/s: SDA changes in the same
    sample as SCL rises read as STOPs, 86 % of the conditions clear of SCL's edges as the reading's view has it, the
    bus 0.55 in Python (ambiguous; the Rust core weighs the share softly). Python keeps the better share of that clock
    and the clock gated, every condition clear (rust plan notes §87)."""
    run = next((ROOT / "bench" / "data" / "embedbench-device-data-50m" / "runs").glob(
        "esp32p4-i2c-nack-answers__i2c-1000k__*"))
    cap, truth = _case(f"ebdd:{run}", "ebdd:embedbench-device-data-50m/tune", "decimate:10")
    held = _held(_claims(env, cap))
    assert [p for p, _ in held] == ["i2c"], held


@pytest.mark.parametrize("env", ENGINES)
@pytest.mark.parametrize("ref,source", [("gen:spimulti::506:0.0", "gen:spimulti"),
                                        ("gen:spimulti::653:0.0", "gen:spimulti"),
                                        ("gen:spixtalk:multi:255:0.0", "gen:spixtalk/multi")])
def test_a_reading_with_a_data_line_less_frees_no_line_for_chance(env, ref, source):
    """spimulti-506 / -653, spixtalk/multi-255: a shared SPI bus beside a free clock or a PWM. The reading of the bus
    with one data line less is as sure as the whole one and freed the other data line for a protocol on the decoy's
    line that found its frames there by chance (SWD on the free clock in the Rust core, MDIO on the PWM in Python),
    the pair tying the whole bus. A reading whose transfers gather a line it does not read, where a reading of the
    same clock and select reads it as surely, is that reading of a part of the bus (rust plan notes §89)."""
    cap, truth = _case(ref, source, "")
    held = _held(_claims(env, cap))
    want = sorted(tuple(sorted(b["roles"].values())) for b in truth["buses"] if b["protocol"] == "spi")
    got = sorted(tuple(sorted(r.values())) for p, r in held if p == "spi")
    assert got == want and all(p == "spi" for p, _ in held), held


@pytest.mark.parametrize("env", ENGINES)
def test_a_pulse_on_a_select_inside_another_target_s_burst_keeps_no_target_out(env):
    """spimulti-519 + xtalk:0.3:01: a select takes a neighbour's edges as pulses of a few samples, inside another
    target's transfer: a window there cut that transfer and overlapped the other target's selection, and the target
    was left out of the bus, its transfers read without a select (the Rust core's claim confirmed, wrong; holdout
    1125's shape). A window opening and closing inside one burst of the clock is a pulse, no selection (rust plan notes
    §89)."""
    cap, truth = _case("gen:spimulti::519:0.0", "gen:spimulti", "xtalk:0.3:01")
    held = _held(_claims(env, cap))
    want = sorted(tuple(sorted(b["roles"].values())) for b in truth["buses"] if b["protocol"] == "spi")
    got = sorted(tuple(sorted(r.values())) for p, r in held if p == "spi")
    assert got == want, held


@pytest.mark.parametrize("env", ENGINES)
@pytest.mark.parametrize("ref,chain", [("gen:mixed::2459:0.0", "xtalk:0.3"), ("gen:mixed::2500:0.0", "xtalk:0.3:01")])
def test_another_clock_s_select_is_no_target_of_pulses(env, ref, chain):
    """mixed-2459 + xtalk:0.3, -2500 + xtalk:0.3:01: two SPI buses, each on its own clock and select. The other bus's
    select opens and closes inside this clock's bursts where their transfers meet - pulses here, by §89's rule - so it
    overlapped no selection of this bus, and with the windows that held this clock's bursts all pulses it made a bus
    with this clock's target as a target of nothing (0.69, 0.86 in the Rust core), the right claim's margin 0.67 ->
    0.22-0.24 (holdout 1010 + xtalk:0.3 and 1086 + xtalk:0.3:01 ambiguous so). A target selects: its windows that are
    no pulses hold a burst (rust plan notes §93)."""
    cap, truth = _case(ref, "gen:mixed", chain)
    claims = [c for c in _claims(env, cap) if c["protocol"] == "spi"]
    want = sorted(tuple(sorted(b["roles"].values())) for b in truth["buses"] if b["protocol"] == "spi")
    assert sorted(tuple(sorted(c["roles"].values())) for c in claims if c["verdict"] == "confirmed") == want, claims
    assert all(c["margin"] > 0.5 for c in claims), claims


@pytest.mark.parametrize("env", ENGINES)
def test_a_captured_select_s_transfers_are_no_target_without_a_select(env):
    """mixed/nack-73 + odslow:4000: an SPI bus with its CS captured (it selects every transfer), and an I2C whose SDA
    rises late. A set of the SDA alone (one of its windows round one transfer) left the CS out, and the transfers read
    without a select made it a bus of two targets (0.86 in the Rust core): the right reading's margin 0.69 -> 0.10.
    The bursts left to a target with no CS are no target's of its own where a captured select outside the set holds
    every one of them snugly (rust plan notes §90, §94)."""
    cap, truth = _case("gen:mixed:nack:73:0.0", "gen:mixed/nack", "odslow:4000")
    claims = [c for c in _claims(env, cap) if c["protocol"] == "spi"]
    want = [tuple(sorted(b["roles"].values())) for b in truth["buses"] if b["protocol"] == "spi"]
    assert [tuple(sorted(c["roles"].values())) for c in claims if c["verdict"] == "confirmed"] == want, claims
    assert all(c["margin"] > 0.5 for c in claims), claims


@pytest.mark.parametrize("env", ENGINES)
def test_pulses_coupled_into_a_shared_clock_are_no_target(env):
    """spimulti-137 + xtalk:0.3:01: two targets on one clock, the clock taking a fast neighbour's edges as pulses of
    two samples. Outside every select they made bursts of their own, and the lines read without a select a target of
    those (likely, wrong, in both engines). The bursts are the clock's as its gated view has them: pulses shorter than
    a quarter period no transfer of anyone (rust plan notes §94)."""
    cap, truth = _case("gen:spimulti::137:0.0", "gen:spimulti", "xtalk:0.3:01")
    held = _held(_claims(env, cap))
    want = sorted(tuple(sorted(b["roles"].values())) for b in truth["buses"] if b["protocol"] == "spi")
    got = sorted(tuple(sorted(r.values())) for p, r in held if p == "spi")
    assert got == want, held


@pytest.mark.parametrize("env", ENGINES)
def test_a_target_read_without_its_select_is_not_confirmed_over_its_own_reading(env):
    """spimulti-473 + xtalk:0.3: one target's CS under a fast neighbour's crosstalk reads as no select, its transfers
    read without one (0.71), a target of the bus with no CS - its CS is on the probe, so the claim is wrong. Python
    confirmed it over a rival that was its own reading outside the bus (0.60 / 0.50 over a rival). A target's own
    reading is no rival of it (rust plan notes §89, §94)."""
    cap, truth = _case("gen:spimulti::473:0.0", "gen:spimulti", "xtalk:0.3")
    claims = [c for c in _claims(env, cap) if c["protocol"] == "spi"]
    assert not any(c["verdict"] == "confirmed" and "cs" not in c["roles"] for c in claims), claims


@pytest.mark.parametrize("env", ENGINES)
@pytest.mark.parametrize("seed", [174, 736])
def test_a_free_clock_under_crosstalk_is_no_data_line_of_few_changes(env, seed):
    """spimulti-174 and -736 + xtalk:0.3: targets of one SPI clock beside a free 1 MHz clock, faster than theirs. In a
    data line's view (its short runs taken out) the free clock is still but for the few places crosstalk disturbed,
    every one inside the transfers and at one place of the SPI clock's period: it was a data line of each target,
    confirmed (rust plan notes §95)."""
    cap, truth = _case(f"gen:spimulti::{seed}:0.0", "gen:spimulti", "xtalk:0.3")
    bus = {v for b in truth["buses"] for v in b["roles"].values()}
    held = [r for p, r in _held(_claims(env, cap)) if p == "spi"]
    assert held and all(set(r.values()) <= bus for r in held), held


@pytest.mark.parametrize("env", ENGINES)
def test_a_free_clock_at_the_buss_pace_is_no_data_line(env):
    """spixtalk/multi-187: targets of one SPI clock (994 kHz) beside a free 1 MHz clock at 4 MS/s. In a data line's view
    (its short runs taken out) the free clock changes 43 times in the transfers, where the bus's crosstalk stretched
    it, and hardly outside them: every target's data line, confirmed. As captured it runs on outside the transfers at
    a steady pace, as no data line does (rust plan notes §95)."""
    cap, truth = _case("gen:spixtalk:multi:187:0.0", "gen:spixtalk/multi", "")
    want = sorted(tuple(sorted(b["roles"].values())) for b in truth["buses"])
    got = sorted(tuple(sorted(r.values())) for p, r in _held(_claims(env, cap)) if p == "spi")
    assert got == want, got
