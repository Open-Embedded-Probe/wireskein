"""`wireskein-rs` (crates/wireskein-cli) against `wireskein` (src/wireskein/cli.py): the same subcommands run side by
side on the repository's examples, recorded runs and synthetic captures, their stdout, stderr, exit codes and the files
they write compared (bench/notes/2026-11-24-rust-plan.ja.md §34). Skipped where wireskein-rs is not built (cargo build
-p wireskein-cli; WIRESKEIN_RS names the binary); the subcommands that analyze run only where the Rust core (wireskein._core) is
installed too (Python's side reads with the Rust engine there, WIRESKEIN_ENGINE=rust).

A JSON document on stdout is compared as data and in its keys' order (the Rust command line writes them as Python
does: wireskein-analysis's order); "analysis_seconds" is a time and left out."""
import contextlib
import importlib.util
import io
import json
import os
import re
import shutil
import subprocess
import sys
import zipfile
from fractions import Fraction
from pathlib import Path

import numpy as np
import pytest

from wireskein import _engines, _fileformat as fileformat, _rust, cli
from wireskein.decode import _load

from test_csv_tables import SHAPES, _of_i2c

ROOT = Path(__file__).resolve().parent.parent
DATA = ROOT / "tests" / "data"
EXAMPLES = sorted((DATA / "examples").glob("*.wireskein")) + sorted((ROOT / "examples" / "protocols").glob("*.wireskein"))
HAS_CORE = importlib.util.find_spec("wireskein._core") is not None


def _binary() -> str | None:
    if os.environ.get("WIRESKEIN_RS"):
        return os.environ["WIRESKEIN_RS"]
    dirs = [Path(os.environ["CARGO_TARGET_DIR"])] if os.environ.get("CARGO_TARGET_DIR") else []
    for d in [*dirs, ROOT / "target"]:
        for kind in ("release", "debug"):
            if (d / kind / "wireskein-rs").is_file():
                return str(d / kind / "wireskein-rs")
    return shutil.which("wireskein-rs")


RS = _binary()
pytestmark = pytest.mark.skipif(RS is None, reason="wireskein-rs not built (cargo build -p wireskein-cli)")
engine = pytest.mark.skipif(not HAS_CORE, reason="the Rust core (wireskein._core) not built")
CMDS = ("analyze", "decode", "segments", "survey", "states", "convert", "info", "annotate", "align", "note", "attach",
        "measure", "summary", "verify", "capture", "image")


@pytest.fixture
def env(monkeypatch):
    for k in (_rust.RUST_ENV, _engines.ENGINE_ENV):
        monkeypatch.delenv(k, raising=False)
    return monkeypatch


def py(*args) -> tuple[str, str, int]:
    """`wireskein ARGS` in this process: (stdout, stderr, exit code)."""
    out, err = io.StringIO(), io.StringIO()
    code = 0
    old = sys.argv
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
    for c in CMDS:                       # the program's name in its messages
        err = io.StringIO(err.getvalue().replace(f"wireskein {c}:", f"wireskein-rs {c}:"))
    return out.getvalue(), err.getvalue(), code


def rs(*args) -> tuple[str, str, int]:
    r = subprocess.run([RS, *map(str, args)], capture_output=True, text=True, cwd=ROOT)
    return r.stdout, r.stderr, r.returncode


def _json(text):
    try:
        d = json.loads(text)
    except ValueError:
        return None
    if isinstance(d, dict):
        d.pop("analysis_seconds", None)
    return d


def _keys(d):
    """A JSON value with each dict as the list of its items: equal only in the same keys' order."""
    if isinstance(d, dict):
        return [(k, _keys(v)) for k, v in d.items()]
    if isinstance(d, list):
        return [_keys(x) for x in d]
    return d


def same(*args, stdout_json=False):
    """Both commands' stdout (bytes, or as JSON data in the same keys' order), stderr and exit code the same."""
    p, r = py(*args), rs(*args)
    assert p[2] == r[2], (p, r)
    assert p[1] == r[1]
    if p[0] != r[0]:
        assert stdout_json and _json(p[0]) is not None and _json(p[0]) == _json(r[0]), (p[0][:2000], r[0][:2000])
        assert _keys(_json(p[0])) == _keys(_json(r[0]))
    return p


# ---------------- what reads no claims ----------------

def test_version():
    p, r = py("--version"), rs("--version")
    assert p[0].replace("wireskein ", "") == r[0].replace("wireskein-rs ", "") and p[2] == r[2] == 0


@pytest.mark.parametrize("f", EXAMPLES, ids=lambda f: f.name)
def test_info(f):
    same("info", f.relative_to(ROOT))


def _rich(tmp_path) -> Path:
    """A WireSkein file of every kind of channel (step-1 changes and bits, a line of its own step, any_high, events at
    a coarser step, change_latch, raw and volts analog with clipped samples), meta of the capture and its parts, three
    parts with a loss, attachments and notes."""
    n = 20_000
    rng = np.random.default_rng(5)
    level = np.zeros(n, np.uint8)
    level[100:200] = 1
    level[5000:5003] = 1
    clk = (np.cumsum(rng.integers(1, 3, n)) % 2).astype(np.uint8)
    chans = [fileformat.Channel("A", fileformat.pack(level.tobytes()), n, acquisition={"pin": "PA0"}),
             fileformat.Channel("CLK", fileformat.pack(clk.tobytes()), n),
             fileformat.Channel("S", fileformat.pack(bytes([1, 0, 0, 1] * 25)), 100, 32, 0),
             fileformat.analog_volts("T", np.linspace(0, 3.3, 50).tolist(), Fraction(5000), t0_ticks=Fraction(40))]
    raw = (np.arange(100) * 37 % 4096).astype("<u2")
    raw[:3] = 0
    raw[3:5] = 4095
    chans.append(fileformat.AnalogChannel("V", raw.tobytes(), 100, Fraction(10_000), Fraction(0), "analog", 16, 12,
                                          2048, 805664, "V", {"pin": "PA1"}))
    p = tmp_path / "rich.wireskein"
    fileformat.write(p, 1_000_000, chans, probe={"model": "x"}, start_ns=123_456_789, start_uncertainty_ns=2500,
                     trigger_tick=1500, time_base_slipped=True, label="ünïcode")
    fileformat.attach(p, "probe.json", {"fw": 1})
    fileformat.attach(p, "readme.txt", "hello")
    fileformat.note(p, "first")
    fileformat.note(p, {"k": [1, 2.5]}, kind="analysis")
    return p


def _parts(tmp_path) -> Path:
    """Three parts of a capture that lost data, as segments, each with meta of its own."""
    from wireskein import capture as wc
    n = 4000
    parts = [wc.Part(n, [wc.logic("D0", 0, [100 * (k + 1), 100 * (k + 1) + 50], n)], meta={"start_ns": 1000 * k})
             for k in range(3)]
    c = wc.Capture(Fraction(1_000_000), parts, layout="segments",
                   lost=[{"after_part": 0, "reason": "a test", "ticks": 7, "stopped": False},
                         {"after_part": 1, "reason": "again", "stopped": True}])
    return wc.write(tmp_path / "parts.wireskein", c)


def test_info_of_every_kind_of_channel(tmp_path):
    p = _rich(tmp_path)
    out = same("info", p)[0]
    assert "clipped" in out and "note 2" in out and "attach/readme.txt" in out and "trigger_tick" in out


def test_info_of_parts_with_a_loss(tmp_path):
    out = same("info", _parts(tmp_path))[0]
    assert "INCOMPLETE" in out and "part 2" in out


def test_info_of_what_is_not_a_wireskein_file(tmp_path):
    (tmp_path / "x.wireskein").write_text("nothing")
    p, r = py("info", tmp_path / "x.wireskein"), rs("info", tmp_path / "x.wireskein")
    assert p[2] == r[2] == 1 and p[0] == r[0] == ""


@pytest.mark.parametrize("args", [
    [], ["--json"], ["--plan"], ["--plan", "--split", "max_edges=400", "--json"], ["--pins", "D1,D2", "--bins", "50",
                                                                                     "--top", "3"]])
@pytest.mark.parametrize("f", EXAMPLES[:2] + EXAMPLES[4:5], ids=lambda f: f.name)
def test_survey(f, args):
    if "--pins" in args and f.parent.name != "examples":
        args = ["--bins", "50", "--top", "3"]
    same("survey", f.relative_to(ROOT), *args)


@pytest.mark.skipif(sys.platform == "win32", reason="a pipe closed is told otherwise there")
@pytest.mark.parametrize("cmd", [[sys.executable, "-m", "wireskein"], [RS]], ids=["python", "rust"])
def test_a_reader_that_stops_reading(cmd, tmp_path):
    """`... | head`: the output closed part way (more of it than a pipe holds) ends the command quietly."""
    from wireskein import capture as wc
    edges = np.cumsum(np.random.default_rng(1).integers(2, 90, 6000)).tolist()       # no wave: each pulse told
    f = wc.write(tmp_path / "odd.wireskein", wc.Capture(Fraction(1_000_000), [
        wc.Part(edges[-1] + 10, [wc.logic("D0", 0, edges, edges[-1] + 10)])]))
    p = subprocess.Popen([*cmd, "states", str(f), "--json", "--max-odd", "0"], stdout=subprocess.PIPE,
                         stderr=subprocess.PIPE, cwd=ROOT)
    assert p.stdout.read(10)
    p.stdout.close()
    err = p.stderr.read().decode()
    assert p.wait(60) == 141 and err == "", err


def test_survey_out(tmp_path):
    f = EXAMPLES[0].relative_to(ROOT)
    same("survey", f, "--json", "--out", tmp_path / "s.json")
    p = json.loads((tmp_path / "s.json").read_text())
    rs("survey", f, "--out", tmp_path / "r.json")
    assert json.loads((tmp_path / "r.json").read_text()) == p


@pytest.mark.parametrize("args", [[], ["--json"], ["--max-odd", "0"], ["--tol", "0.05", "--min-periods", "5"]])
@pytest.mark.parametrize("f", EXAMPLES, ids=lambda f: f.name)
def test_states(f, args):
    same("states", f.relative_to(ROOT), *args)


def test_states_pins_and_part(tmp_path):
    f = EXAMPLES[0].relative_to(ROOT)
    same("states", f, "--pin", "D1", "--pin", "D3", "--part", "0")
    same("states", _rich(tmp_path), "--json")


@pytest.mark.parametrize("args", [
    ["survey"], ["survey", "--json"], ["survey", "--json", "--pins", "SDA,AUDIO"], ["survey", "--pins", "AUDIO"],
    ["survey", "--pins", "NOPE"], ["survey", "--json", "--plan", "--split", "max_edges=60,min_edges=20"],
    ["states"], ["states", "--json"], ["states", "--pin", "SDA"], ["states", "--threshold", "off"],
    ["states", "--json", "--threshold", "SCL=1.5", "--threshold", "SDA=off"], ["states", "--threshold", "NOPE=1"],
    ["states", "--threshold", "1.5"]], ids=" ".join)
def test_survey_and_states_of_analog_channels(args):
    """An I2C bus on two analog lines beside a sound: its lines told of as logic lines are, every channel's range."""
    same(args[0], (DATA / "analog" / "i2c_voltages.wireskein").relative_to(ROOT), *args[1:])


@pytest.mark.parametrize("args", [[], ["--json"], ["--section", "*", "--json"], ["--section", "nothing*"]])
@pytest.mark.parametrize("run", sorted(p.parent for p in (DATA / "i2c_bench").glob("*/run.json"))[:3],
                         ids=lambda p: p.name)
def test_states_of_a_run(run, args):
    same("states", run.relative_to(ROOT), *args)


def _view(path):
    c = _load(path)
    meta = {k: v for k, v in c.meta.items() if k not in ("file", "sr_file", "vcd_file", "extras", "capture_id")}
    return (c.rate, c.n_samples, meta,
            [(x.name, int(x.initial), list(map(int, x.edges)), x.step, x.phase, x.acquisition) for x in c.channels],
            [(a.name, a.encoding, np.asarray(a.values, float).tolist(), a.rate_hz, a.t0_ticks) for a in c.analog],
            sorted((c.meta.get("extras") or {}).items()))


CONVERTS = [("examples/mixed-0", ".wireskein", []), ("examples/mixed-0", ".sr", []), ("examples/mixed-0", ".vcd", []),
            ("protocols/demo_link_p4", ".wireskein", ["--pins", "sck,mosi"]),
            ("protocols/demo_link_p4", ".sr", ["--from", "0.01", "--to", "0.02"]),
            ("protocols/demo_cmd_p4", ".vcd", ["--from", "0.05"]),
            ("examples/rvswd-v203-target-info", ".wireskein", ["--to", "0.001"]),
            ("examples/mixed-1", ".wireskein", ["--pins", "nope"]), ("examples/mixed-1", ".wireskein", ["--from", "5"])]


@pytest.mark.parametrize("src, suffix, args", CONVERTS, ids=lambda x: str(x))
def test_convert(tmp_path, src, suffix, args):
    f = next(e for e in EXAMPLES if f"{e.parent.name}/{e.stem}" == src).relative_to(ROOT)
    a, b = tmp_path / f"py{suffix}", tmp_path / f"rs{suffix}"
    p, r = py("convert", f, a, *args), rs("convert", f, b, *args)
    assert (p[0].replace(str(a), "OUT"), p[1], p[2]) == (r[0].replace(str(b), "OUT"), r[1], r[2])
    assert a.exists() == b.exists()
    if a.exists():
        assert _view(a) == _view(b)


@pytest.mark.parametrize("suffix", [".wireskein", ".sr", ".vcd"])
def test_convert_every_kind_of_channel(tmp_path, suffix):
    f = _rich(tmp_path)
    a, b = tmp_path / f"py{suffix}", tmp_path / f"rs{suffix}"
    p, r = py("convert", f, a), rs("convert", f, b)
    assert (p[0].replace(str(a), "OUT"), p[1], p[2]) == (r[0].replace(str(b), "OUT"), r[1], r[2])
    if suffix == ".wireskein" or p[2] == 0:
        assert _view(a) == _view(b)


@pytest.mark.parametrize("f", ["rich", "sr", *EXAMPLES], ids=lambda x: x if isinstance(x, str) else x.name)
def test_convert_to_csv(tmp_path, f):
    # the lines as CSV, logic and analog (docs/interface.md §2): the same text from both command lines
    if f == "rich":
        f = _rich(tmp_path)
    elif f == "sr":
        f = tmp_path / "m.sr"
        py("convert", EXAMPLES[0], f)
    else:
        f = f.relative_to(ROOT)
    a, b = tmp_path / "py.csv", tmp_path / "rs.csv"
    args = ["--part", "0"] if fileformat.sniff(f) == "wireskein" and len(fileformat.read_header(f)["parts"]) > 1 else []
    p, r = py("convert", f, a, *args), rs("convert", f, b, *args)
    assert (p[0].replace(str(a), "OUT"), p[2]) == (r[0].replace(str(b), "OUT"), r[2]), (p, r)
    assert a.exists() == b.exists()
    if a.exists():
        assert a.read_text() == b.read_text()
        assert a.read_text().startswith("time_s,tick,")


def test_convert_to_csv_as_the_layout_shows(tmp_path):
    # an analog line's probe, offset and unit kept by a viewer (view/layout.json, wireskein-format §5.5): convert
    # OUT.csv writes its values and unit so, the same text from both command lines
    f = _rich(tmp_path)
    plain = tmp_path / "plain.csv"
    assert py("convert", f, plain, "--part", "0")[2] == 0
    fileformat.put(f, "view/layout.json", {"format": "wireskein-view-layout/1", "layout": {"channels": [
        {"key": "T", "analog": True, "probe": 10, "offset": 0.5, "unit": "A"},
        {"key": "V", "analog": True, "unit": "mV"},
        {"key": "A", "analog": False, "probe": 3}]}})
    for args in ([], ["--every", "0.00025"]):
        a, b = tmp_path / "py.csv", tmp_path / "rs.csv"
        p, r = py("convert", f, a, "--part", "0", *args), rs("convert", f, b, "--part", "0", *args)
        assert (p[2], r[2]) == (0, 0), (p, r)
        assert a.read_text() == b.read_text()
    a = tmp_path / "py.csv"
    py("convert", f, a, "--part", "0")
    head, *rows = a.read_text().splitlines()
    cols = head.split(",")
    assert "T (A)" in cols and "V (mV)" in cols, head
    phead, *prows = plain.read_text().splitlines()
    assert [r.split(",")[:2] for r in rows] == [r.split(",")[:2] for r in prows]
    k, pk = cols.index("T (A)"), phead.split(",").index("T (V)")
    for r, q in zip(rows, prows):
        x, y = r.split(",")[k], q.split(",")[pk]
        assert (x == y == "") or abs(float(x) - (float(y) * 10 + 0.5)) < 1e-9, (r, q)
    v, pv = cols.index("V (mV)"), phead.split(",").index("V (V)")
    assert [r.split(",")[v] for r in rows] == [q.split(",")[pv] for q in prows]


def test_convert_to_csv_with_the_layouts_math(tmp_path):
    # the analog lines a viewer makes by an expression (view/layout.json's `math`, on the values shown, with the
    # functions): convert OUT.csv writes them after the recording's analog lines, the same text from both command
    # lines to the bit (T and V at other rates: V read between its samples); one named as a line of the recording's,
    # that does not read or names a line that is not one, left out; a threshold may be from one
    f = _rich(tmp_path)
    fileformat.put(f, "view/layout.json", {"format": "wireskein-view-layout/1", "layout": {
        "channels": [{"key": "T", "analog": True, "probe": 10, "offset": 0.5}],
        "math": [{"name": "Df", "expr": "T - V * 2"},
                 {"name": "I", "expr": "integ(abs(Df))"},
                 {"name": "D", "expr": "deriv(T) / 1e3"},
                 {"name": "M", "expr": "avg(V, 0.0007) + sqrt(T - 20)"},
                 {"name": "Q", "expr": "`Df` * \"I\" / -3.5e-1"},
                 {"name": "L", "expr": "lowpass(T, 2e3)"},
                 {"name": "H", "expr": "highpass(Df, 500)"},
                 {"name": "Md", "expr": "median(V * T, 0.0005)"},
                 {"name": "Mw", "expr": "median(V - T, 0.009)"},
                 {"name": "T", "expr": "V"},
                 {"name": "bad", "expr": "V +"},
                 {"name": "nofn", "expr": "lowpass(V)"},
                 {"name": "nofn2", "expr": "nope(V)"},
                 {"name": "noline", "expr": "NOPE * 2"}],
        "derived": [{"name": "Df_d", "from": "Df", "low": 0, "high": 1}]}})
    for args in ([], ["--every", "0.00025"]):
        a, b = tmp_path / "py.csv", tmp_path / "rs.csv"
        p, r = py("convert", f, a, "--part", "0", *args), rs("convert", f, b, "--part", "0", *args)
        assert (p[2], r[2]) == (0, 0), (p, r)
        assert a.read_text() == b.read_text()
    a = tmp_path / "py.csv"
    py("convert", f, a, "--part", "0")
    head, *rows = a.read_text().splitlines()
    cols = head.split(",")
    for c in ("Df (V)", "I (V·s)", "D (V/s)", "M (?)", "Q (V·V·s)", "L (V)", "H (V)", "Md (V·V)", "Mw (V)", "Df_d"):
        assert c in cols, head
    assert not any(c.startswith(("bad", "nofn", "noline")) for c in cols) and cols.count("T (V)") == 1, head
    assert cols.index("T (V)") < cols.index("Df (V)") < cols.index("I (V·s)")
    assert "nan" in {r.split(",")[cols.index("M (?)")] for r in rows}         # sqrt below 0


def test_convert_to_csv_math_lines_as_their_rows_show(tmp_path):
    # a math line's own row's probe, offset and unit (view/layout.json's channels) apply to it as to any analog line:
    # its values written so, a later math line and a threshold read it so; a median of zero written 0.0 (never -0.0,
    # an odd window and an even one over -0.0 values): the same text from both command lines
    f = _rich(tmp_path)
    math = [{"name": "Df", "expr": "T - V * 2"},
            {"name": "Q", "expr": "Df * 1"},
            {"name": "Z", "expr": "-(V - V)"},
            {"name": "Zo", "expr": "median(Z, 0.0003)"},
            {"name": "Ze", "expr": "median(Z, 0.0004)"}]
    fileformat.put(f, "view/layout.json", {"format": "wireskein-view-layout/1", "layout": {"math": math}})
    plain = tmp_path / "plain.csv"
    assert py("convert", f, plain, "--part", "0")[2] == 0
    fileformat.put(f, "view/layout.json", {"format": "wireskein-view-layout/1", "layout": {
        "channels": [{"key": "Df", "analog": True, "probe": 2, "offset": -1, "unit": "W"}],
        "math": math,
        "derived": [{"name": "Df_d", "from": "Df", "low": 1, "high": 3}]}})
    for args in ([], ["--every", "0.00025"]):
        a, b = tmp_path / "py.csv", tmp_path / "rs.csv"
        p, r = py("convert", f, a, "--part", "0", *args), rs("convert", f, b, "--part", "0", *args)
        assert (p[2], r[2]) == (0, 0), (p, r)
        assert a.read_text() == b.read_text()
    a = tmp_path / "py.csv"
    py("convert", f, a, "--part", "0")
    head, *rows = a.read_text().splitlines()
    cols = head.split(",")
    assert "Df (W)" in cols and "Q (W)" in cols, head
    d, q, th = cols.index("Df (W)"), cols.index("Q (W)"), cols.index("Df_d")
    z = {r.split(",")[cols.index(c)] for r in rows for c in ("Zo (V)", "Ze (V)")}
    assert z == {"0.0", ""} or z == {"0.0"}, z
    assert "-0.0" in {r.split(",")[cols.index("Z (V)")] for r in rows}
    phead, *prows = plain.read_text().splitlines()
    pd = phead.split(",").index("Df (V)")
    assert [r.split(",")[:2] for r in rows] == [r.split(",")[:2] for r in prows]
    for r, p in zip(rows, prows):
        c, x = r.split(","), p.split(",")[pd]
        assert c[q] == c[d], r
        if x not in ("", "nan"):
            assert abs(float(c[d]) - (float(x) * 2 - 1)) < 1e-9, (r, p)
    assert {r.split(",")[th] for r in rows} == {"0", "1"}


def test_convert_to_csv_with_the_layouts_thresholds(tmp_path):
    # the digital lines a viewer makes from analog ones by a threshold (view/layout.json's `derived`, in the unit
    # shown): convert OUT.csv writes them after the recording's lines, the same text from both command lines; one
    # named as a line of the recording's, or from a line that is not an analog one, left out
    f = _rich(tmp_path)
    plain = tmp_path / "plain.csv"
    assert py("convert", f, plain, "--part", "0")[2] == 0
    phead, *prows = plain.read_text().splitlines()
    pk = phead.split(",").index("T (V)")
    tv = [float(r.split(",")[pk]) * 10 + 0.5 for r in prows if r.split(",")[pk] != ""]
    lo, hi = min(tv), max(tv)
    low, high = lo + (hi - lo) * 0.4, lo + (hi - lo) * 0.6
    fileformat.put(f, "view/layout.json", {"format": "wireskein-view-layout/1", "layout": {
        "channels": [{"key": "T", "analog": True, "probe": 10, "offset": 0.5}],
        "derived": [{"name": "T_d", "from": "T", "low": low, "high": high},
                    {"name": "A", "from": "T", "low": 0, "high": 0},
                    {"name": "x", "from": "A", "low": 0, "high": 0}]}})
    for args in ([], ["--every", "0.00025"]):
        a, b = tmp_path / "py.csv", tmp_path / "rs.csv"
        p, r = py("convert", f, a, "--part", "0", *args), rs("convert", f, b, "--part", "0", *args)
        assert (p[2], r[2]) == (0, 0), (p, r)
        assert a.read_text() == b.read_text()
    a = tmp_path / "py.csv"
    py("convert", f, a, "--part", "0")
    head, *rows = a.read_text().splitlines()
    cols = head.split(",")
    assert cols.count("A") == 1 and "x" not in cols, head
    d, k = cols.index("T_d"), cols.index("T (V)")
    assert d < k and all(not c.endswith(")") for c in cols[2:d]), head
    seen = set()
    for r in rows:
        c = r.split(",")
        seen.add(c[d])
        if c[k] != "":
            x = float(c[k])
            assert not (x > high and c[d] != "1") and not (x < low and c[d] != "0"), r
    assert seen == {"0", "1"}


def _csv_of(tmp_path, f):
    """A file of the examples (or "rich") as Python's convert writes its CSV; None where it writes none."""
    if f == "rich":
        f = _rich(tmp_path)
    else:
        f = f.relative_to(ROOT)
    out = tmp_path / "in.csv"
    args = ["--part", "0"] if fileformat.sniff(f) == "wireskein" and len(fileformat.read_header(f)["parts"]) > 1 else []
    return f, args, (out if py("convert", f, out, *args)[2] == 0 else None)


@pytest.mark.parametrize("every", ["1e-6", "0.00025", "0.01"])
@pytest.mark.parametrize("f", ["rich", *EXAMPLES[:4]], ids=lambda x: x if isinstance(x, str) else x.name)
def test_convert_to_csv_every(tmp_path, f, every):
    # a row at each interval (--every): the same text from both command lines, each row at the interval
    if f == "rich":
        f = _rich(tmp_path)
    else:
        f = f.relative_to(ROOT)
    a, b = tmp_path / "py.csv", tmp_path / "rs.csv"
    args = ["--part", "0"] if fileformat.sniff(f) == "wireskein" and len(fileformat.read_header(f)["parts"]) > 1 else []
    p, r = py("convert", f, a, "--every", every, *args), rs("convert", f, b, "--every", every, *args)
    assert (p[0].replace(str(a), "OUT"), p[1], p[2]) == (r[0].replace(str(b), "OUT"), r[1], r[2]), (p, r)
    if a.exists():
        assert a.read_text() == b.read_text()
        ticks = [int(x.split(",")[1]) for x in a.read_text().splitlines()[1:]]
        assert len(set(np.diff(ticks).tolist())) <= 1


def test_convert_every_only_to_csv(tmp_path):
    f = EXAMPLES[0].relative_to(ROOT)
    for args in (["--every", "1e-3"], ["--every", "1e-12"]):
        out = tmp_path / ("x.wireskein" if args[1] == "1e-3" else "x.csv")
        p, r = py("convert", f, out, *args), rs("convert", f, out, *args)
        assert (p[1], p[2]) == (r[1], r[2]) and p[2] != 0, (p, r)


@pytest.mark.parametrize("f", ["rich", *EXAMPLES], ids=lambda x: x if isinstance(x, str) else x.name)
def test_convert_from_csv(tmp_path, f):
    # a CSV of lines read back (convert IN.csv): the same capture from both command lines, and written again as CSV
    # the same text as it was read from
    _, _, src = _csv_of(tmp_path, f)
    if src is None:
        return
    assert fileformat.sniff(src) == "csv"
    a, b = tmp_path / "py.wireskein", tmp_path / "rs.wireskein"
    p, r = py("convert", src, a), rs("convert", src, b)
    assert (p[0].replace(str(a), "OUT"), p[1], p[2]) == (r[0].replace(str(b), "OUT"), r[1], r[2]), (p, r)
    if p[2] != 0:
        return
    assert _view(a) == _view(b)
    c, d = tmp_path / "py2.csv", tmp_path / "rs2.csv"
    p, r = py("convert", src, c), rs("convert", src, d)
    assert (p[2], r[2]) == (0, 0), (p, r)
    assert c.read_text() == d.read_text() == src.read_text()


@pytest.mark.parametrize("text", [
    "time_s,tick,A\n0.0,0,1\n",                              # one row: no tick rate
    "a,b,c\n0,0,1\n1,1,0\n",                                # not this form
    "time_s,tick,A\n0.0,0,1\n0.001,0,0\n",                   # ticks not going forward
    "time_s,tick,A,V (V)\n0.0,0,1,0.5\n0.001,1,0,\n",        # a value then none
    "time_s,tick,V (V)\n0.0,0,\n0.001,1,0.5\n0.004,4,1.5\n0.006,6,1.0\n0.009,9,3\n",  # not evenly spaced
    "time_s,tick,A\n0.0,0,1\n0.001,1,0,1\n",                 # a field too many
])
def test_convert_from_a_bad_csv(tmp_path, text):
    f = tmp_path / "bad.csv"
    f.write_text(text)
    p, r = py("convert", f, tmp_path / "py.wireskein"), rs("convert", f, tmp_path / "rs.wireskein")
    assert (p[1], p[2]) == (r[1], r[2]) and p[2] != 0, (p, r)


# other tools' CSV of lines, in the forms their public documents and users show (Logic 2's raw export, digital and
# analog; DSView's with its comment lines, a row a sample and a row a change)
OTHER_CSVS = {
    "logic2-digital": "Time [s],Channel 0,Channel 1,Ch2\n0.000000000,0,1,X\n0.125000000,0,0,X\n0.250000000,1,1,X\n"
                      "0.500000000,0,0,1\n0.625000000,1,1,0\n0.750000000,0,1,0\n0.875000000,1,0,1\n1.000000000,X,X,X\n",
    "logic2-analog": "Trigger [s],Time [s],Ch0,Ch1\n" + "".join(
        f"{(k - 3) * 2e-6:.9f},{k * 2e-6:.9f},{0.1 * k:.4f},{'' if k == 0 else f'{3.3 - 0.01 * k:.4f}'}\n"
        for k in range(40)),
    "dsview-raw": "; CSV, generated by libsigrok4DSL 0.2.0 on 2024-07-24 18:28:57\n; Channels (3/16)\n"
                  "; Sample rate: 250 MHz\n; Sample count: 12 Samples\nTime(s), SCK, MISO, 2\n" + "".join(
                      f"{k * 4e-9:g},{k % 2},{(k // 3) % 2},{int(k > 7)}\n" for k in range(12)),
    "dsview-changes": "; CSV, generated by libsigrok4DSL 0.2.0 on 2024-07-24 18:28:57\n; Channels (2/16)\n"
                      "; Sample rate: 1 MHz\n; Sample count: 1 K Samples\nTime(s), A, B\n"
                      "0,0,1\n1e-05,1,1\n2.5e-05,1,0\n0.000125,0,0\n0.000999,0,0\n",
}


# (tables of numbers with their times first: an oscilloscope's)
OTHER_CSVS |= SHAPES


@pytest.mark.parametrize("name", list(OTHER_CSVS))
def test_convert_from_other_tools_csv(tmp_path, name):
    # read by content in both command lines: the same capture, written again as the same CSV
    src = tmp_path / f"{name.replace(' ', '-')}.csv"
    src.write_text(OTHER_CSVS[name], encoding="utf-8", newline="")
    assert fileformat.sniff(src) == "csv"
    a, b = tmp_path / "py.wireskein", tmp_path / "rs.wireskein"
    p, r = py("convert", src, a), rs("convert", src, b)
    assert (p[0].replace(str(a), "OUT"), p[1], p[2]) == (r[0].replace(str(b), "OUT"), r[1], r[2]), (p, r)
    assert p[2] == 0, p
    assert _view(a) == _view(b)
    c, d = tmp_path / "py.csv", tmp_path / "rs.csv"
    p, r = py("convert", src, c), rs("convert", src, d)
    assert (p[2], r[2]) == (0, 0), (p, r)
    assert c.read_text() == d.read_text()


def test_other_tools_csv_read_as_their_lines(tmp_path):
    f = tmp_path / "l.csv"
    f.write_text(OTHER_CSVS["logic2-digital"])
    c = _load(f)
    assert c.rate == 8.0 and c.n_samples == 9
    assert [(x.name, int(x.initial), list(map(int, x.edges))) for x in c.channels] == [
        ("Channel 0", 0, [2, 4, 5, 6, 7]), ("Channel 1", 1, [1, 2, 4, 5, 7]), ("Ch2", 1, [5, 7])]
    f.write_text(OTHER_CSVS["dsview-changes"])
    c = _load(f)
    assert c.rate == 1e6 and c.n_samples == 1000
    assert [(x.name, list(map(int, x.edges))) for x in c.channels] == [("A", [10, 125]), ("B", [25])]
    f.write_text(OTHER_CSVS["logic2-analog"])
    c = _load(f)
    assert [(a.name, a.unit, len(a.values)) for a in c.analog] == [("Ch0", "V", 40), ("Ch1", "V", 39)]


@pytest.mark.parametrize("text", [
    "Time [s],A\n0.1,0\n0.0,1\n",                                    # times going back
    "; Sample rate: 1 kHz\nTime(s),A\n0,0\n0.0001,1\n",               # too coarse for its rate
    "; Sample rate: fast\nTime(s),A\n0,0\n1,1\n",                     # a rate not read
    "Trigger [s],A\n0,0\n1,1\n",                                      # no time after the trigger's
    "Time [s],A\n0.0000000001,0\n0.0000000002,1\n",                   # the same to the nanosecond
    "Time,V\n0,1.5\n0.1,2.5\n0.2,1.5\n0.3,x\n",                       # a table's: no number,
    "Time,V\n0,1.5\n0.1,2.5\n0.2,1.5\n0.3\n",                         # fields missing,
    "Time,V\n0,1.5\n0.1,2.5\n0.2,1.5\n0.1,1.5\n",                     # going back
    "Time,A\n0,0\n0.1,1\n0.1000000001,0\n0.4,1\n",                    # the same to the nanosecond
])
def test_convert_from_a_bad_other_csv(tmp_path, text):
    f = tmp_path / "bad.csv"
    f.write_text(text)
    p, r = py("convert", f, tmp_path / "py.wireskein"), rs("convert", f, tmp_path / "rs.wireskein")
    assert (p[1], p[2]) == (r[1], r[2]) and p[2] != 0, (p, r)


def test_files_of_one_time_are_joined(tmp_path):
    a, b = _of_i2c(tmp_path, ("F0001CH1.CSV", "F0001CH2.CSV"), ("V", "V"))
    out = []
    for run, name in ((py, "py"), (rs, "rs")):
        o = tmp_path / f"{name}.wireskein"
        r = run("convert", a, b, o)
        assert r[1:] == ("", 0) and ": 2 analog channels, 1750 ticks at 2 MS/s" in r[0], r
        out.append((r[0].replace(str(o), "OUT"), _view(o)))
    assert out[0] == out[1]
    c = tmp_path / "c.csv"
    c.write_text("TIME,V\n0,1.5\n1,2.5\n2,1\n")
    p, r = py("convert", a, c, tmp_path / "x.wireskein"), rs("convert", a, c, tmp_path / "x.wireskein")
    assert p == r and p[2] == 1 and "its times are not those of" in p[1]
    # the output not named: the last of the files stays
    was, p, r = b.read_bytes(), py("convert", a, b), rs("convert", a, b)
    assert p == r and p[2] == 1 and "is not written over" in p[1] and b.read_bytes() == was


def test_a_file_without_a_command_is_its_summary(tmp_path):
    for args in ([EXAMPLES[0]], [EXAMPLES[0], "--json"], [tmp_path / "gone.sr"]):
        p, r, full = py(*args), rs(*args), py("summary", *args)
        assert p == full and (p[1], p[2]) == (r[1], r[2])
        assert p[0] == r[0]
    p, r = py(), rs()
    assert p[2] == r[2] == 2 and p[1].startswith("Start here:") and r[1].startswith("Start here:")
    end = " capture --source demo:buses -o demo.wireskein\n"
    assert p[1].endswith(end) and r[1].endswith(end)


def test_what_cannot_be_done_is_said_plainly(tmp_path):
    f = EXAMPLES[0]
    (tmp_path / "run").mkdir()
    for args, said in ((["sumary", f], "no such command: 'sumary', did you mean summary? (choose from analyze, "),
                       (["frobnicate"], "no such command: 'frobnicate' (choose from analyze, "),
                       (["image", f, "-o", tmp_path / "a.png"], "a.png: the picture is an SVG, not a PNG"),
                       (["image", f, "-o", "-", "--from", "5"], "nothing at 5 s: the recording ends at 0.0"),
                       (["image", f, "-o", "-", "--from", "2ms", "--to", "1ms"], "from 0.002 s to 0.001 s"),
                       (["convert", f, tmp_path / "a.sr", "--from", "1 apple"], "--from: not a time: 1 apple"),
                       (["summary", f, "--window", "0", "x"], "--window: not a time: "),
                       (["summary", tmp_path / "run"], "no run.json in it"),
                       (["summary", tmp_path / "gone.csv"], "gone.csv: no such file"),
                       (["survey", f, "--part", "7"], ": no part 7 (its parts: 0)"),
                       (["summary", f, "--part", "7"], ": no part 7 (its parts: 0)"),
                       (["analyze", f, "--pins", "NOPE"], "pins not in the capture: NOPE (those there are: "),
                       (["survey", f, "--pins", "NOPE"], "pins not in the capture: NOPE (those there are: "),
                       (["analyze", f, "--hint", '{"protocol": ["i2c"]}'], "no key protocol, did you mean protocols? ("),
                       (["analyze", f, "--hint", '["i2c"]'], '--hint: not an object: {"protocols": '),
                       (["analyze", f, "--hint", '{"protocols": "i2c"}'], "--hint: protocols: not a list"),
                       (["analyze", f, "--hint", '{"pins": {"TX": "uart"}}'], "--hint: pins: not {line: {"),
                       (["analyze", f, "--hint", '{"buses": [{"protocol": "i2cc"}]}'], "no protocol i2cc, did you mean"),
                       (["analyze", f, "--select", "i2cc.final"], "--select: no protocol i2cc, did you mean i2c? ("),
                       (["decode", f, "--spec", '{"protocol": "i2c"}'], '--spec: names no bus: {"buses": [{'),
                       (["decode", f, "--spec", '{"buses": {}}'], "--spec: buses: not a list of buses: "),
                       (["survey", f, "--top", "-1"], "argument --top: 0 or more"),
                       (["decode", f, "--spec", '{"buses": [], "windw": 1}'], "--spec: no key windw (those there are: "),
                       (["decode", f, "--spec", '{"buses": [{"protocol": "i2c", "pin": {}}]}'],
                        "--spec: a bus: no key pin, did you mean pins? (")):
        for out, err, code in (py(*args), rs(*args)):
            assert code and said in err and not out, (args, err)


def test_an_option_mistyped_is_told_with_the_one_meant():
    f = EXAMPLES[0]
    for args, said in ((["summary", f, "--windw", "0", "1"], "--windw, did you mean --window?"),
                       (["analyze", "--hnt=uart", f], "--hnt, did you mean --hint?"),
                       (["decode", f, "--sepc", "x"], "--sepc, did you mean --spec?"),
                       (["capture", "--chanels", "A=D0"], "--chanels, did you mean --channels?")):
        for out, err, code in (py(*args), rs(*args)):
            assert code == 2 and err.endswith(f"error: unrecognized arguments: {said}\n") and not out, (args, err)
    p, r = py("summary", f, "--frobnicate"), rs("summary", f, "--frobnicate")
    assert p[2] == r[2] == 2 and "did you mean" not in p[1] + r[1]


def test_what_changes_nothing_is_noted(tmp_path):
    """A setting or a layer a protocol has not, a role a bus cannot have: the document written, and why on stderr."""
    f = EXAMPLES[0]
    line = json.loads(py("survey", f, "--json")[0])["lines"][0]["name"]

    def bus(protocol, pins, **params):
        return json.dumps({"buses": [{"protocol": protocol, "pins": pins, "params": params}]})

    for args, said in ((["analyze", f, "--select", "i2c.transaction"],
                        "note: --select: i2c has no layer transaction, did you mean transactions? ("),
                       (["analyze", f, "--hint", json.dumps({"pins": {line: {"protocol": "uart", "baudrate": 9600}}})],
                        "note: --hint: uart has no setting baudrate (those there are: baud, "),
                       (["decode", f, "--spec", bus("uart", {"data": line}, buad=9600)],
                        "note: --spec: uart has no setting buad, did you mean baud? ("),
                       (["decode", f, "--spec", bus("uart", {"rx": line})], "rx not a role of uart (its roles: data)"),
                       (["decode", f, "--spec", bus("i2c", {"scl": line})], "not read: i2c needs sda too"),
                       (["decode", f, "--spec", bus("parallel", {"clk": line})], "not read: parallel needs data too")):
        p, r = py(*args), rs(*args)
        assert p[2] == r[2] and said in p[1] and p[1] == r[1], (args, p[1], r[1])


def test_a_time_is_written_with_its_unit_or_in_seconds(tmp_path):
    f, a, b = EXAMPLES[0], tmp_path / "a.csv", tmp_path / "b.csv"
    for run in (py, rs):
        assert run("convert", f, a, "--from", "1ms", "--to", "1500us")[2] == 0
        assert run("convert", f, b, "--from", "1e-3", "--to", "0.0015")[2] == 0
        assert a.read_text() == b.read_text() and len(a.read_text().splitlines()) > 2


def test_convert_from_sr_and_a_part(tmp_path):
    f = EXAMPLES[0]
    sr = tmp_path / "m.sr"
    py("convert", f, sr)
    a, b = tmp_path / "a.wireskein", tmp_path / "b.wireskein"
    p, r = py("convert", sr, a), rs("convert", sr, b)
    assert (p[0].replace(str(a), "OUT"), p[2]) == (r[0].replace(str(b), "OUT"), r[2])
    assert _view(a)[3] == _view(b)[3]
    parts = _parts(tmp_path)
    for args in ([], ["--part", "1"]):
        a, b = tmp_path / "pa.wireskein", tmp_path / "pb.wireskein"
        p, r = py("convert", parts, a, *args), rs("convert", parts, b, *args)
        assert (p[0].replace(str(a), "OUT"), p[1], p[2]) == (r[0].replace(str(b), "OUT"), r[1], r[2])
        if p[2] == 0:
            assert _view(a) == _view(b)


def _close(a, b, tol=1e-6):
    if isinstance(a, dict):
        return a.keys() == b.keys() and all(_close(a[k], b[k], tol) for k in a)
    if isinstance(a, list):
        return len(a) == len(b) and all(_close(x, y, tol) for x, y in zip(a, b))
    if isinstance(a, float):
        return a == b or abs(a - b) <= tol * max(1.0, abs(a))
    return a == b


def test_align(tmp_path):
    from test_align import make, two_probes
    p = make(tmp_path, 200, 0)
    q = tmp_path / "q.wireskein"
    shutil.copy(p, q)
    out = same("align", p, "--reference", "SYNC", "--via", "SYNC_A", "--threshold", "1.0,2.3", "--save")[0]
    rs("align", q, "--reference", "SYNC", "--via", "SYNC_A", "--threshold", "1.0,2.3", "--save")
    assert "applies to: SYNC_A, VBUS" in out
    assert _close(json.loads(fileformat.attachments(p)["alignment.json"]),
                  json.loads(fileformat.attachments(q)["alignment.json"]))
    same("align", p, "--reference", "SYNC", "--via", "SYNC_A", "--threshold", "1.65", "--max-offset", "300us",
         "--apply-to", "SYNC_A")
    for bad in (["--via", "VBUS"], ["--via", "NOPE", "--threshold", "1.6"], ["--via", "SYNC_A"]):
        p_, r_ = py("align", p, "--reference", "SYNC", *bad), rs("align", p, "--reference", "SYNC", *bad)
        assert p_[2] == r_[2] == 1 and p_[0] == r_[0]
    a, b = two_probes(tmp_path, start_us=-1200.0, ppm=-40.0)
    b2 = tmp_path / "B2.wireskein"
    shutil.copy(b, b2)
    same("align", b, "--to", a, "--reference", "SYNC", "--via", "SYNC", "--save")
    rs("align", b2, "--to", a, "--reference", "SYNC", "--via", "SYNC", "--save")
    assert _close(json.loads(fileformat.attachments(b)["alignment.json"]),
                  json.loads(fileformat.attachments(b2)["alignment.json"]))


TIME = re.compile(r'"time": "(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d[+-]\d\d:\d\d)"')


def _entries(f: Path) -> dict:
    """A file's entries, a note's time (the local time with its offset, Python's isoformat) taken out."""
    import zipfile
    with zipfile.ZipFile(f) as z:
        out = {n: z.read(n) for n in z.namelist()}
    for n, v in out.items():
        if n.startswith("notes/"):
            text = v.decode()
            assert TIME.search(text), text
            out[n] = TIME.sub('"time": "T"', text)
    return out


def test_note_and_attach(tmp_path):
    """note and attach on copies of one file, one by Python and one by Rust: the same output, errors and exit codes,
    and the same entries (a note's time as Python writes it, the local time with its offset from UTC)."""
    a, b = tmp_path / "a.wireskein", tmp_path / "b.wireskein"
    shutil.copy(EXAMPLES[0], a)
    shutil.copy(EXAMPLES[0], b)
    src = tmp_path / "blob.bin"
    src.write_bytes(bytes(range(256)) * 3)
    vcd = tmp_path / "x.vcd"
    vcd.write_text("$timescale 1 us $end\n$scope module x $end\n$var wire 1 ! A $end\n$upscope $end\n"
                   "$enddefinitions $end\n#0\n0!\n#5\n1!\n#9\n")
    for args in (["note", "F", "first note"], ["note", "F", '{"x": [1, 2.5, "\u00e9"], "y": null}', "--json"],
                 ["note", "F", "set up", "--kind", "setup"], ["note", "F", "no kind", "--kind", ""],
                 ["attach", "F", "readme.txt", "--text", "hello \u00e9"], ["attach", "F", "readme.txt", "--text", "again"],
                 ["attach", "F", "readme.txt", "--text", "replaced", "--replace"], ["attach", "F", "d/blob.bin", src],
                 ["attach", "F", "../up", "--text", "x"], ["attach", "F", "", "--text", "x"], ["attach", "F", "x"],
                 ["attach", "F", "x", src, "--text", "y"], ["attach", "F", "x", tmp_path / "missing"],
                 ["note", tmp_path / "missing.wireskein", "x"], ["note", src, "x"], ["attach", "F", "x", tmp_path],
                 ["note", tmp_path, "x"], ["note", vcd, "x"], ["attach", vcd, "x", "--text", "y"]):
        p = py(*[a if x == "F" else x for x in args])
        r = rs(*[b if x == "F" else x for x in args])
        assert (p[0], p[1].replace(str(a), "F"), p[2]) == (r[0], r[1].replace(str(b), "F"), r[2]), (args, p, r)
        assert "Errno" not in p[1] and "Error" not in p[1], p[1]
    said = py("attach", a, "readme.txt", "--text", "again")[1]
    assert said.endswith(f" attach: {a}: attach/readme.txt is there already "
                         "(--replace puts the new one in its place)\n")
    ea, eb = _entries(a), _entries(b)
    assert ea == eb
    assert len([n for n in ea if n.startswith("notes/")]) == 4
    assert fileformat.notes(b)[2]["kind"] == "setup" and fileformat.attachments(b)["readme.txt"] == b"replaced"
    va, vb = _view(a), _view(b)
    assert vb[:5] == va[:5]
    # the notes' times too: the two are written one after the other, at times in different seconds
    assert [(n, TIME.sub('"time": "T"', str(v))) for n, v in vb[5]] == \
        [(n, TIME.sub('"time": "T"', str(v))) for n, v in va[5]]


def test_values_mistyped_are_told_alike(tmp_path):
    """What stops, by both in the same words; hints that name another recording's lines go on, with a note."""
    f, o = EXAMPLES[0], tmp_path / "o.wireskein"
    demo = ("capture", "--source", "demo:buses", "-o", o)
    for args, why, stops in (
            (("analyze", f, "--threshold", "TX=abc"), "--threshold 'TX=abc': give NAME=V", 1),
            (("analyze", f, "--window", "0.2", "0.1"), "its end is not after its start: 0.2 0.1", 2),
            (("analyze", f, "--require", "i2x"), "argument --require: no protocol i2x, did you mean i2c?", 2),
            (("analyze", f, "--hint", '{"pins": {"NOPE": {"protocol": "uart"}}}'),
             "note: --hint: lines not in the capture: NOPE (those there are: ", 0),
            (("analyze", f, "--devices", "BME280", "i2c/**"), "note: --devices: no device definition at BME280 (", 0),
            ((*demo, "--rate", "0"), "--rate 0: more than 0 is needed", 1),
            ((*demo, "--samples", "0"), "--samples 0: more than 0 is needed", 1),
            (("capture", "--source", "nope:x", "-o", o), "unknown source 'nope' (known: demo, ", 1),
            (("capture", "--source", "oep", "-o", o), "oep: a source is KIND:ADDRESS", 1)):
        p, r = py(*args), rs(*args)
        assert p[2] == r[2] == stops and why in p[1] and why in r[1], (args, p[1:], r[1:])
        assert stops == 2 or p[1] == r[1], args
    good = ("capture", "--source", "demo", "--rate", "1MHz", "--samples", "1e3", "-o", o)
    p, r = py(*good), rs(*good)
    # (how long the link took is each run's own)
    line = [[x for x in q[0].splitlines() if not x.startswith("link: ")] for q in (p, r)]
    assert line[0] == line[1] and line[0] and p[1:] == r[1:] and p[2] == 0, (p, r)


def test_states_of_a_line_or_a_part_that_is_not_there():
    """Nothing was said, and the exit was 0."""
    f = EXAMPLES[0]
    for args, why in ((("--pin", "NOPE"), "(those there are: "), (("--part", "9"), "no part 9 (its parts: 0")):
        _, err, code = same("states", f, *args)
        assert code == 1 and why in err, err


@engine
def test_measure(env, tmp_path):
    """The items of one's own a recording keeps (view/measures.json) worked out by both command lines through the
    apps' core: the same text and JSON, a limit failed, a window, Python's functions too, an empty window refused."""
    f = tmp_path / "a.wireskein"
    shutil.copy(DATA / "examples" / "mixed-1.wireskein", f)
    same("measure", f)
    m = tmp_path / "m.py"
    m.write_text("from wireskein.measures import measure\n"
                 "@measure\n"
                 "def n_edges(w, d):\n    return len(d.edges)\n")
    fileformat.put(f, "view/measures.json", {"format": "wireskein-view-measures/1", "measures": {
        "lines": {"hi": {"limits": {"custom": {"max": 1e-6}}}},
        "custom": [{"name": "rises", "expr": "rises(D0)"},
                   {"name": "hi", "expr": "high(D0)", "each": "D0"},
                   {"name": "twice", "expr": "rises * 2"},
                   {"name": "py", "expr": "n_edges(D0)", "provider": "python"}]}})
    env.setenv("WIRESKEIN_PYTHON", sys.executable)
    text, err, code = same("measure", f, "--measures", m)
    assert "rises" in text and "each cycle of D0" in text and "FAIL" in text
    # a limit not held: said on stderr, exit 1 (the result printed all the same)
    assert code == 1 and "limits failed: hi " in err
    doc = json.loads(same("measure", f, "--measures", m, "--json")[0])
    items = {i["name"]: i for i in doc["items"]}
    assert items["twice"]["value"] == 2 * items["rises"]["value"] > 0
    assert items["py"]["error"] is None and items["py"]["value"] >= items["rises"]["value"]
    assert items["hi"]["pass"] is False and items["hi"]["n"] > 1
    # without the functions' file: its item says why, the rest worked out
    doc = json.loads(same("measure", f, "--json")[0])
    assert {i["name"]: i for i in doc["items"]}["py"]["error"]
    same("measure", f, "--from", "0.001", "--to", "0.003", "--all")
    same("measure", f, "--from", "0.003", "--to", "0.001")
    same("measure", tmp_path / "missing.wireskein")


def test_image(env, tmp_path):
    """The waveform alone as a picture: the same bytes from both command lines, in each look; what cannot be drawn
    said by both."""
    f = DATA / "examples" / "mixed-1.wireskein"
    text, _, code = same("image", f, "-o", "-", "--from", "1.1ms", "--to", "1.3ms", "--theme", "mono")
    assert code == 0 and text.startswith("<svg ") and "I2C" in text
    text, _, code = same("image", f, "-o", "-", "--from", "1.1ms", "--to", "1.3ms", "--lines", "D1,D2", "--plain")
    assert code == 0 and ">D1<" in text and "I2C" not in text and ">D0<" not in text
    assert same("image", f, "-o", "-", "--lines", "XX")[2] == 1
    assert same("image", tmp_path / "missing.wireskein", "-o", "-")[2] == 1


def test_measure_by_section(tmp_path):
    """A run's directory worked out section by section (each one's capture, part and window), and the sections a
    recording keeps (verify --mark's verdicts) with --sections: the same from both command lines; a limit that fails
    in any of them exits 1."""
    run = tmp_path / "run"
    shutil.copytree(DATA / "i2c_bench" / "h417_a", run)
    cap = run / "c0001.wireskein"
    fileformat.put(cap, "view/measures.json", {"format": "wireskein-view-measures/1", "measures": {
        "lines": {"len": {"limits": {"custom": {"max": 1e-9}}}},
        "custom": [{"name": "len", "expr": "span"}]}})
    js, err, code = same("measure", run, "--json")
    doc = json.loads(js)
    secs = doc["sections"]
    assert doc["format"] == "wireskein-measures/1" and len(secs) > 1
    for x in secs:
        assert x["file"] == "c0001.wireskein" and x["status"]
        (a, b), it = x["range"], x["items"][0]
        assert it["name"] == "len" and abs(it["value"] - (b - a)) < 1e-9 and it["pass"] is False
    assert code == 1 and "limits failed: " in err and secs[0]["path"] + ": len" in err
    text = same("measure", run / "run.json")[0]
    assert text.startswith("section ")
    # the verdicts a recording keeps, each its window
    f = tmp_path / "a.wireskein"
    shutil.copy(cap, f)
    fileformat.put(f, "verify/verdicts.json", {"format": "wireskein-verdicts/1", "by": "verify", "verdicts": [
        {"t": 0, "end": 1000, "part": 0, "path": "t/a", "status": "ok", "checks": []},
        {"t": 1000, "end": 3000, "part": 0, "path": "t/b", "status": "ng", "checks": []}]})
    doc = json.loads(same("measure", f, "--sections", "--json")[0])
    assert [x["path"] for x in doc["sections"]] == ["t/a", "t/b"]
    assert doc["sections"][1]["status"] == "ng"
    # by name (by section by itself), a window within it from its start, cut at its end
    doc = json.loads(same("measure", f, "--section", "*/b", "--from", "0", "--to", "1", "--json")[0])
    assert [x["path"] for x in doc["sections"]] == ["t/b"]
    (a, b), len_b = doc["sections"][0]["range"], doc["sections"][0]["items"][0]["value"]
    assert b > a and abs(len_b - (b - a)) < 1e-9
    whole = json.loads(same("measure", f, "--sections", "--json")[0])["sections"][1]["range"]
    assert (a, b) == tuple(whole)
    p, r = py("measure", f, "--section", "nothing*"), rs("measure", f, "--section", "nothing*")
    assert p[2] == r[2] == 1 and "nothing*" in p[1] and p[1].split(": ", 1)[1] == r[1].split(": ", 1)[1], (p, r)
    # without --sections: the whole part, as before
    assert "sections" not in json.loads(same("measure", f, "--json")[0])


def test_note_bad_json(tmp_path):
    f = tmp_path / "a.wireskein"
    shutil.copy(EXAMPLES[0], f)
    p, r = py("note", f, "{oops", "--json"), rs("note", f, "{oops", "--json")
    assert p[2] == r[2] == 1 and "JSONDecodeError" in p[1] and "JSONDecodeError" in r[1]
    assert not fileformat.notes(f)


def test_errors_and_usage(env):
    f = EXAMPLES[0].relative_to(ROOT)
    for args in (["survey", "tests/data/examples/missing.wireskein"], ["states", "tests/data/nothing"],
                 ["convert", f, "x.wireskein", "--from", "5"]):
        p, r = py(*args), rs(*args)
        assert (p[0], p[2]) == (r[0], r[2]) and p[2] != 0, (p, r)
    for args in (["analyze"], ["survey", f, "--bins", "x"], ["nothing"], ["analyze", f, "--mode", "x"]):
        p, r = py(*args), rs(*args)
        assert p[2] == r[2] == 2, (args, p, r)
    # a definitions directory that is not one: exit 1, said as Python's says it (the environment Python's command
    # line sets taken back)
    env.setenv("WIRESKEIN_DEFINITIONS", "")
    p = py("--definitions", "tests/data/nothing", "info", f)
    os.environ["WIRESKEIN_DEFINITIONS"] = ""
    r = rs("--definitions", "tests/data/nothing", "info", f)
    assert p[2] == r[2] == 1 and p[1].split(": ", 1)[1] == r[1].split(": ", 1)[1], (p, r)
    assert rs("--definitions")[2] == 2


# ---------------- what reads the claims (the Rust engine on both sides) ----------------

ANALYZE = [[], ["--mode", "all"], ["--mode", "all", "--alternatives"], ["--select", "uart.lines", "i2c.*"],
           ["--select", "*.final"], ["--mode", "select"], ["--depth", "transport"], ["--depth", "frames"],
           ["--depth", "device"], ["--select", "spi.transfers", "--depth", "frames"]]


@engine
@pytest.mark.parametrize("args", ANALYZE, ids=lambda a: " ".join(a) or "final")
@pytest.mark.parametrize("f", EXAMPLES, ids=lambda f: f.name)
def test_analyze(env, f, args):
    env.setenv(_engines.ENGINE_ENV, "rust")
    if f.name.startswith(("rvswd", "swio")) and args[:2] == ["--mode", "all"]:
        pytest.skip("RVSWD / SWIO's layers in all mode: the Python stage's and the Rust stage's differ (§30)")
    if "all" not in args:
        same("analyze", f.relative_to(ROOT), *args, stdout_json=True)
        return
    # all mode: the evidence's "_support" is Python's upper stage's (its support of the claim), not told by Rust's
    p, r = py("analyze", f.relative_to(ROOT), *args), rs("analyze", f.relative_to(ROOT), *args)
    assert (p[1], p[2]) == (r[1], r[2])
    a, b = _json(p[0]), _json(r[0])
    for part in a["parts"]:
        for c in part["claims"]:
            c["evidence"].pop("_support", None)
    assert _keys(a) == _keys(b)


@engine
def test_analyze_split_out_and_items(env, tmp_path):
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = (DATA / "examples" / "mixed-0.wireskein").relative_to(ROOT)
    for args in (["--split", "max_edges=400", "--depth", "frames"], ["--split", "off", "--pins", "D1,D2"]):
        same("analyze", f, *args, stdout_json=True)
    # (a UART's bytes and text lines over the cuts too)
    from wireskein._engine import fileio, gen
    w = gen.Wave(1)
    end = gen.uart(w, 50e-6, b"".join(b"line %d of many\r\n" % k for k in range(60)), 115200, gap_bits=2.0)
    u = tmp_path / "u.wireskein"
    fileio.save(u, gen.quantize({"TX": w}, 4e6, end + 200e-6, np.random.default_rng(0)))
    for g, cuts in ((f, "max_edges=400"), (u, "max_edges=1500,min_edges=200,overlap_edges=300")):
        for x in ("p.ndjson", "r.ndjson"):
            (tmp_path / x).unlink(missing_ok=True)
        p = py("analyze", g, "--out", tmp_path / "p.json", "--split", cuts, "--items", tmp_path / "p.ndjson")
        r = rs("analyze", g, "--out", tmp_path / "r.json", "--split", cuts, "--items", tmp_path / "r.ndjson")
        assert p[0] == r[0] == "" and p[2] == r[2] == 0
        assert p[1].replace("p.json", "X").split(" bytes ->")[0].split("\n")[:-1] == \
            r[1].replace("r.json", "X").split(" bytes ->")[0].split("\n")[:-1]
        a, b = _json((tmp_path / "p.json").read_text()), _json((tmp_path / "r.json").read_text())
        for d in (a, b):
            for part in d["parts"]:
                for c in part["claims"]:
                    c["result"].get("items", {}).pop("file", None)
        assert _keys(a) == _keys(b)
        # the same items, each line's keys in the same order
        rows = [[json.loads(x) for x in (tmp_path / f).read_text().splitlines()] for f in ("p.ndjson", "r.ndjson")]
        assert _keys(rows[0]) == _keys(rows[1])
    assert [x["item"] for x in rows[0] if x["layer"] == "lines"] == [f"line {k} of many" for k in range(60)]


TEXT = b"OK\r\n\r\nplain\n50%\r100%\r\nAT+X\r\r\nnot ended"
TEXT_LINES = ["OK", "", "plain", "50%\r100%", "AT+X\r"]


@engine
@pytest.mark.parametrize("engine_name", ["python", "rust"])
def test_text_lines_cut_alike(env, tmp_path, engine_name):
    """A UART's text lines (docs/analysis-format.md §3.2) as both engines and wireskein-rs cut them: at each LF, one
    CR before it dropped, a lone CR kept in the text, a blank line kept, the text not ended left out."""
    from wireskein._engine import fileio, gen
    w = gen.Wave(1)
    end = gen.uart(w, 50e-6, TEXT * 3, 115200, gap_bits=2.0)
    f = fileio.save(tmp_path / "text.wireskein", gen.quantize({"TX": w}, 1e6, end + 200e-6, np.random.default_rng(0)))
    args = ("analyze", f, "--select", "uart.lines")
    env.setenv(_engines.ENGINE_ENV, engine_name)
    p = py(*args)
    (c,) = [c for c in _json(p[0])["parts"][0]["claims"] if c["protocol"] == "uart"]
    # (the text three times: "not ended" runs into the next one's first line)
    again = ["not ended" + TEXT_LINES[0], *TEXT_LINES[1:]]
    want = TEXT_LINES + again + again
    assert c["result"]["lines"] == want
    if engine_name == "rust":
        same(*args, stdout_json=True)


def _spec(f) -> dict:
    t = f.with_name(f.name.replace(".wireskein", ".truth.json"))
    buses = json.loads(t.read_text()).get("buses") if t.exists() else None
    return {"buses": [{"protocol": b["protocol"], "pins": dict(reversed(b["roles"].items()))} for b in buses or []]}


@engine
@pytest.mark.parametrize("f", [e for e in EXAMPLES if not e.name.startswith(("rvswd", "swio"))],
                         ids=lambda f: f.name)
def test_decode(env, tmp_path, f):
    env.setenv(_engines.ENGINE_ENV, "rust")
    spec = _spec(f)
    if not spec["buses"]:
        pytest.skip("no buses in its truth")
    (tmp_path / "s.json").write_text(json.dumps(spec))
    rel = f.relative_to(ROOT)
    for s in (json.dumps(spec), f"@{tmp_path / 's.json'}", tmp_path / "s.json"):
        same("decode", rel, "--spec", s, stdout_json=True)
    same("decode", rel, "--spec", json.dumps({**spec, "depth": "frames"}), "--split", "max_edges=400",
         stdout_json=True)
    p = py("decode", rel, "--spec", json.dumps(spec), "--out", tmp_path / "p.json")
    r = rs("decode", rel, "--spec", json.dumps(spec), "--out", tmp_path / "r.json")
    assert p[2] == r[2] == 0 and p[0] == r[0] == ""
    assert p[1].splitlines()[:-1] == r[1].splitlines()[:-1]                  # (its last: the paths differ)
    assert _keys(_json((tmp_path / "p.json").read_text())) == _keys(_json((tmp_path / "r.json").read_text()))


@engine
def test_decode_errors(env):
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = (DATA / "examples" / "mixed-0.wireskein").relative_to(ROOT)
    for spec in ('{"buses": [{"protocol": "uart"}]}', "missing.json", '{"buses": [], "depth": "bits"}'):
        p, r = py("decode", f, "--spec", spec), rs("decode", f, "--spec", spec)
        assert p[2] == r[2] == 1 and p[0] == r[0] == "", (p, r)


@engine
def test_decode_of_analog_channels(env, tmp_path):
    """A spec that names analog channels, at a threshold found, given in the spec or on the command line: alike."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = (DATA / "analog" / "i2c_voltages.wireskein").relative_to(ROOT)
    spec = {"buses": [{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}}]}
    s = json.dumps(spec)
    out, err, code = same("decode", f, "--spec", s, stdout_json=True)
    part = json.loads(out)["parts"][0]
    assert code == 0 and set(part["thresholds_found"]) == {"SCL", "SDA"}
    assert [t["bytes"] for t in part["buses"][0]["result"]["transactions"]] == ["00", "1980"]
    assert "SCL: an analog channel, read as logic at " in err and "=off" not in err
    out, err, _ = same("decode", f, "--spec", s, "--threshold", "SCL=1.2,1.8", "--threshold", "SDA=1.5",
                       stdout_json=True)
    assert json.loads(out)["spec"]["thresholds"] == {"SCL": [1.2, 1.8], "SDA": 1.5} and "found" not in err
    same("decode", f, "--spec", json.dumps({**spec, "thresholds": {"SCL": 1.5}}), "--threshold", "SDA=1.5,1.5",
         stdout_json=True)
    same("decode", f, "--spec", json.dumps({**spec, "split": {"max_edges": 60, "min_edges": 20}}), stdout_json=True)
    same("decode", f, "--spec", s, "--items", tmp_path / "items.ndjson", stdout_json=True)
    for bad in (["--threshold", "SCL=off"], ["--threshold", "off"], ["--threshold", "NO=1"], ["--threshold", "1.5"]):
        assert same("decode", f, "--spec", s, *bad)[2] == 1


@engine
@pytest.mark.parametrize("f", EXAMPLES, ids=lambda f: f.name)
def test_annotate(env, tmp_path, f):
    env.setenv(_engines.ENGINE_ENV, "rust")
    a, b = tmp_path / f"a{f.suffix}", tmp_path / f"b{f.suffix}"
    shutil.copy(f, a)
    shutil.copy(f, b)
    p, r = py("annotate", a, "--save"), rs("annotate", b, "--save")
    if f.name.startswith(("rvswd", "swio")):           # (the DM layer's detail: Python's and Rust's upper stage)
        assert p[2] == r[2] == 0 and len(p[0].splitlines()) == len(r[0].splitlines())
        return
    assert p == r
    assert json.loads(fileformat.get(a, "decode/annotations.json")) == json.loads(
        fileformat.get(b, "decode/annotations.json"))


@engine
def test_annotate_with_a_threshold(env, tmp_path):
    """An analog UART read as logic at a threshold (test_rust_parts' capture of one seen by an ADC)."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    from test_rust_parts import _adc_uart
    p = _adc_uart(tmp_path)
    env.setenv(_rust.RUST_ENV, "annotate")             # (Python's own, around the Rust engine, reads the same rows)
    a = py("annotate", p, "--threshold", "TX=1.65")
    env.delenv(_rust.RUST_ENV)
    assert a == py("annotate", p, "--threshold", "TX=1.65") == rs("annotate", p, "--threshold", "TX=1.65")
    same("annotate", p, "--threshold", "TX=1.0,2.3", "--threshold", "TX2=1.5", "--hint", "uart")


@engine
@pytest.mark.parametrize("args", [[], ["--results"], ["--events"], ["--results", "--events"]])
def test_segments(env, tmp_path, args):
    """The marker tree: Rust's part in Python (WIRESKEIN_RUST=segments) and wireskein-rs the same; against Python's
    own (its engine) the tree, the marker stream and the activity the same."""
    from test_rust_parts import _marked
    f = _marked(tmp_path)
    env.setenv(_rust.RUST_ENV, "segments")
    same("segments", f, *args, stdout_json=True)
    env.delenv(_rust.RUST_ENV)
    mine, theirs = _json(py("segments", f, *args)[0]), _json(rs("segments", f, *args)[0])

    def tree(segs):
        return [(s["path"], s["raw"], s["begin_s"], s["end_s"], s["activity"], s.get("events"), tree(s["children"]))
                for s in segs]
    assert mine["marker"] == theirs["marker"] and tree(mine["segments"]) == tree(theirs["segments"])
    assert mine.get("events_outside") == theirs.get("events_outside")


@engine
def test_segments_without_markers(env):
    env.setenv(_rust.RUST_ENV, "segments")
    f = (DATA / "examples" / "mixed-0.wireskein").relative_to(ROOT)
    same("segments", f, "--markers", '{"pin": "NOPE"}')


# ---------------- device packs picked: --devices, --definitions DIR's devices/ ----------------

DEVICES = [["--devices"], ["--devices", "i2c/**"], ["--devices", "!i2c/sensirion/**"], ["--devices", "spi/**"],
           ["--devices", "i2c/qst/*", "spi/flash/*"], ["--devices", "!**"],
           ["--hint", "i2c,spi", "--devices", "spi/**"],
           ["--hint", '{"devices": ["spi/**"], "protocols": ["i2c", "spi"]}', "--devices", "i2c/**"]]


@engine
@pytest.mark.parametrize("args", DEVICES, ids=" ".join)
def test_analyze_devices(env, tmp_path, args):
    """`analyze --devices PATTERN ...` as Python's: the packs picked (none given, every one) raise and tell the
    buses they identify; the document's hints with devices put as Python's `(hints or {}) | {"devices": ...}`."""
    from test_rust_parts import device_capture
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = device_capture(tmp_path / "dev.wireskein")
    for more in (["--depth", "device"], ["--depth", "device", "--split", "max_edges=400"], []):
        same("analyze", f, *more, *args, stdout_json=True)
    same("analyze", DATA / "examples" / "mixed-0.wireskein", "--depth", "device", *args, stdout_json=True)


def _unfound(said: str) -> str:
    """What the Rust command line said without what is worth a look: its document's alone, Python's upper stage finds none
    (docs/analysis-format.md §4.2)."""
    return "".join(x for x in said.splitlines(keepends=True) if "worth a look: " not in x)


def _defs_same(env, defs, *args):
    """`wireskein --definitions DEFS ARGS` and `wireskein-rs --definitions DEFS ARGS` the same (the definitions
    directory Python's command line adds, and the environment it sets, taken back after it)."""
    from wireskein import plugins
    env.setenv("WIRESKEIN_DEFINITIONS", "")
    try:
        p = py("--definitions", defs, *args)
    finally:
        plugins.remove_definitions(defs)
        os.environ["WIRESKEIN_DEFINITIONS"] = ""
    r = rs("--definitions", defs, *args)
    # (a recording read in pieces is the core's from both: said by both)
    assert (_unfound(p[1]), p[2]) == (_unfound(r[1]), r[2]), (p[1:], r[1:])
    # (the device matches of WireSkein's packs and the directory's in another order: test_rust_parts'
    # packs_in_any_order, §39)
    from test_rust_parts import packs_in_any_order, without_findings
    a, b = (packs_in_any_order(without_findings(_json(x[0]))) for x in (p, r))
    assert _keys(a) == _keys(b), (p[0][:2000], r[0][:2000])
    return b


@engine
def test_definitions_device_packs(env, tmp_path):
    """--definitions DIR (and WIRESKEIN_DEFINITIONS) with device packs only: its devices/ read beside WireSkein's
    packs by analyze, decode and annotate, as Python's; one declaring protocols is Python's only (a usage error)."""
    from test_rust_parts import _device_spec, _held_devices, definitions_dir, device_capture
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = device_capture(tmp_path / "dev.wireskein")
    d = definitions_dir(tmp_path)
    for more in ([], ["--devices", "!i2c/sensirion/**"], ["--devices", "i2c/acme/*", "--split", "max_edges=400"]):
        doc = _defs_same(env, d, "analyze", f, "--depth", "device", *more)
        assert any("ACME30" in x for x in _held_devices(doc)) and "device_dirs" not in json.dumps(doc["hints"])
    for devices in (None, ["!i2c/sensirion/**"]):
        spec = json.dumps(_device_spec(devices))
        _defs_same(env, d, "decode", f, "--spec", spec)
        _defs_same(env, d, "decode", f, "--spec", spec, "--split", "max_edges=400")
    a, b = tmp_path / "a.wireskein", tmp_path / "b.wireskein"
    shutil.copy(f, a)
    shutil.copy(f, b)
    env.setenv("WIRESKEIN_DEFINITIONS", "")
    from wireskein import plugins
    try:
        p = py("--definitions", d, "annotate", a, "--save", "--hint", '{"devices": ["!i2c/sensirion/**"]}')
    finally:
        plugins.remove_definitions(d)
        os.environ["WIRESKEIN_DEFINITIONS"] = ""
    assert p == rs("--definitions", d, "annotate", b, "--save", "--hint", '{"devices": ["!i2c/sensirion/**"]}')
    # (only the directory's SHT30 clone left of the two: the matches in the same order)
    assert json.loads(fileformat.get(a, "decode/annotations.json")) == json.loads(
        fileformat.get(b, "decode/annotations.json"))
    # the environment's directories, as Python's (no --definitions)
    env.setenv("WIRESKEIN_DEFINITIONS", str(d))
    plugins.load_environment()                  # (read once a process: this one read it before)
    try:
        p, r = py("analyze", f, "--depth", "device"), rs("analyze", f, "--depth", "device")
    finally:
        plugins.remove_definitions(d)
    from test_rust_parts import packs_in_any_order, without_findings
    assert (_unfound(p[1]), p[2]) == (_unfound(r[1]), r[2]) and "ACME30" in r[0]
    assert _keys(packs_in_any_order(_json(p[0]))) == _keys(packs_in_any_order(without_findings(_json(r[0]))))
    env.setenv("WIRESKEIN_DEFINITIONS", "")
    # declared protocols beside the packs: read by both (gui-study §18.150)
    p = definitions_dir(tmp_path / "p", protocols=True)
    _defs_same(env, p, "analyze", f, "--depth", "device")


# ---------------- protocol tables and marker dialects of --definitions DIR (gui-study §18.150) ----------------

PROTOCOL_EXAMPLES = sorted((ROOT / "examples" / "protocols").glob("*.wireskein"))
TABLES_ANALYZE = [[], ["--mode", "all"], ["--select", "*.final"], ["--select", "uart.examples.*", "spi.*"],
                  ["--mode", "select"], ["--depth", "frames"], ["--depth", "transport"], ["--depth", "device"],
                  ["--window", "0.05", "0.2"], ["--hint", "uart"]]


@engine
@pytest.mark.parametrize("args", TABLES_ANALYZE, ids=" ".join)
@pytest.mark.parametrize("f", PROTOCOL_EXAMPLES, ids=lambda f: f.name)
def test_definitions_protocol_tables_analyze(env, f, args):
    """`--definitions examples analyze` (its protocol tables: frames on UART and SPI, lines on a UART pair, frames in
    CAN and LIN frames, each sent by an OEP probe's ESP-IDF drivers) as Python's: the tables' layers, the final
    reading a table that holds, the buses raised, a pair's relation (Python's upper stage over the Rust engine's
    claims, wireskein-rs's the core's `declared`)."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    doc = _defs_same(env, ROOT / "examples", "analyze", f.relative_to(ROOT), *args)
    if not args:
        names = {k for p in doc["parts"] for c in p["claims"] for k in c.get("result", {})}
        names |= {r["protocol"] for p in doc["parts"] for r in p.get("relations", [])}
        assert any(n.startswith("examples.") for n in names), names


@engine
@pytest.mark.parametrize("f", PROTOCOL_EXAMPLES, ids=lambda f: f.name)
def test_definitions_protocol_tables_annotate_decode(env, tmp_path, f):
    """annotate (its rows, and --save) and decode (a spec's bus read with the tables) with a definitions directory's
    protocol tables as Python's."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    ex = ROOT / "examples"
    _defs_same(env, ex, "annotate", f.relative_to(ROOT))
    a, b = tmp_path / "a.wireskein", tmp_path / "b.wireskein"
    shutil.copy(f, a)
    shutil.copy(f, b)
    from wireskein import plugins
    env.setenv("WIRESKEIN_DEFINITIONS", "")
    try:
        p = py("--definitions", ex, "annotate", a, "--save")
    finally:
        plugins.remove_definitions(ex)
        os.environ["WIRESKEIN_DEFINITIONS"] = ""
    assert p == rs("--definitions", ex, "annotate", b, "--save")
    assert json.loads(fileformat.get(a, "decode/annotations.json")) == json.loads(
        fileformat.get(b, "decode/annotations.json"))
    claims = _json(rs("analyze", f.relative_to(ROOT))[0])["parts"][0]["claims"]
    for c in claims:
        if c.get("bus"):
            continue
        spec = json.dumps({"buses": [{"protocol": c["protocol"], "pins": c["roles"]}]})
        _defs_same(env, ex, "decode", f.relative_to(ROOT), "--spec", spec)


def _cases(tmp_path) -> Path:
    """A UART of marker lines in a dialect of one's own (docs/markers.md §4's: CASE_BEGIN / PHASE / RESULT /
    CASE_END, a case not closed by its own end), encoded here, beside a UART of plain text lines."""
    from fractions import Fraction
    from test_rust_parts import _uart_edges
    from wireskein import capture
    e, t = _uart_edges(b"boot\nCASE_BEGIN alpha\nPHASE p1\nPING\nPHASE p2\nRESULT 42\nCASE_END alpha\n"
                       b"CASE_BEGIN beta\nPHASE q\nCASE_END gamma\nbye\n")
    other, t2 = _uart_edges(b"x=1\ny=2\nz=3\n" * 3, baud=9600, t=500.0)
    n = int(max(t, t2)) + 400
    cap = capture.Capture(Fraction(2_000_000), [capture.Part(n, [capture.logic("TX", 1, e, n),
                                                                 capture.logic("LOG", 1, other, n)])])
    return capture.write(tmp_path / "cases.wireskein", cap)


def _dialect_dir(root: Path, name: str = "my.cases") -> Path:
    """A definitions directory of one marker dialect (docs/markers.md §4's, named `name`)."""
    d = root / "markers_defs"
    (d / "markers").mkdir(parents=True)
    (d / "markers" / "cases.toml").write_text(f"""format = "wireskein-marker-dialect/1"

[dialect]
name = "{name}"
levels = ["case", "phase"]

[[marker]]
pattern = '^CASE_BEGIN (?P<name>.+)$'
action = "begin"
level = "case"

[[marker]]
pattern = '^CASE_END (?P<name>.+)$'
action = "end"
level = "case"

[[marker]]
pattern = '^PHASE (?P<name>\\S+)'
action = "point"
level = "phase"

[[marker]]
pattern = '^RESULT (?P<value>.+)$'
action = "attr"
key = "result"
""")
    return d


@engine
@pytest.mark.parametrize("args", [["segments"], ["segments", "--results"], ["segments", "--events"],
                                  ["segments", "--markers", '{"pin": "TX", "dialect": "my.cases"}'],
                                  ["analyze", "--segment", "alpha"], ["analyze", "--segment", "beta/q", "--events"],
                                  ["analyze", "--segment", "*p2", "--mode", "all"], ["analyze"]], ids=" ".join)
def test_definitions_marker_dialects(env, tmp_path, args):
    """A definitions directory's marker dialect read by segments and analyze --segment as Python's (the dialects
    after WireSkein's heading, the stream the one whose lines match most)."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = _cases(tmp_path)
    d = _dialect_dir(tmp_path)
    doc = _defs_same(env, d, args[0], f, *args[1:])
    if args == ["segments"]:
        assert doc["marker"]["dialect"] == "my.cases" and doc["marker"]["pin"] == "TX"
        assert [s["path"] for s in doc["segments"]] == ["alpha", "beta"]


@engine
def test_definitions_in_error_as_python(env, tmp_path):
    """A table in error refuses the directory (exit 1, said as Python's: its path and why); a name declared twice;
    a dialect in error is said by what reads the marker lines (exit 1), not by what does not."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = (ROOT / "examples" / "protocols" / "demo_link_p4.wireskein").relative_to(ROOT)
    bad = tmp_path / "bad"
    (bad / "protocols").mkdir(parents=True)
    (bad / "protocols" / "x.toml").write_text('format = "wireskein-protocol/1"\nname = "x"\nover = ["uart"]\n')
    twice = tmp_path / "twice"
    (twice / "protocols").mkdir(parents=True)
    link = (ROOT / "examples" / "protocols" / "demo_link.toml").read_text()
    for k in ("a", "b"):
        (twice / "protocols" / f"{k}.toml").write_text(link)
    from wireskein import plugins
    for d in (bad, twice):
        env.setenv("WIRESKEIN_DEFINITIONS", "")
        try:
            p = py("--definitions", d, "analyze", f)
        finally:
            plugins.remove_definitions(d)
            os.environ["WIRESKEIN_DEFINITIONS"] = ""
        r = rs("--definitions", d, "analyze", f)
        assert p[2] == r[2] == 1 and p[0] == r[0] == "", (p, r)
        assert p[1].split(": ", 1)[1] == r[1].split(": ", 1)[1], (p[1], r[1])
    # a dialect whose name has no owner: segments refuses it, analyze without a segment does not read it
    d = _dialect_dir(tmp_path / "n", name="cases")
    c = _cases(tmp_path)
    for args in (["segments", c], ["analyze", c]):
        env.setenv("WIRESKEIN_DEFINITIONS", "")
        try:
            p = py("--definitions", d, *args)
        finally:
            plugins.remove_definitions(d)
            os.environ["WIRESKEIN_DEFINITIONS"] = ""
        r = rs("--definitions", d, *args)
        assert p[2] == r[2], (args, p[1:], r[1:])
        if p[2]:
            assert "owner.name" in p[1] and "owner.name" in r[1], (p[1], r[1])


# ---------------- --definitions DIR: a part read in pieces, verify, SCPI beside the tables (gui-study §18.153-§18.155)

def _defs_both(env, defs, *args):
    """`wireskein --definitions DEFS ARGS` and `wireskein-rs --definitions DEFS ARGS`, as they are."""
    from wireskein import plugins
    env.setenv("WIRESKEIN_DEFINITIONS", "")
    try:
        p = py("--definitions", defs, *args)
    finally:
        plugins.remove_definitions(defs)
        os.environ["WIRESKEIN_DEFINITIONS"] = ""
    return p, rs("--definitions", defs, *args)


@engine
@pytest.mark.parametrize("args", [["--split", "max_edges=100"], ["--split", "max_edges=100", "--depth", "frames"]],
                         ids=" ".join)
@pytest.mark.parametrize("f", PROTOCOL_EXAMPLES, ids=lambda f: f.name)
def test_definitions_protocol_tables_split(env, f, args):
    """A part read in pieces with a definitions directory's protocol tables as Python's: the roles from the first
    piece with the tables run on its claims (the score raised), every piece's buses read with the tables (their
    layers in the joined result, the final reading a table's); decode's spec in pieces the same."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    doc = _defs_same(env, ROOT / "examples", "analyze", f.relative_to(ROOT), *args)
    assert any("split" in p for p in doc["parts"])
    if len(args) == 2:
        names = {k for p in doc["parts"] for c in p["claims"] for k in c.get("result", {})}
        # (demo_cmd's table rides on a UART pair: a relation, which a part read in pieces does not tell)
        assert any(n.startswith("examples.") for n in names) or "demo_cmd" in f.name, names
        claims = _json(rs("analyze", f.relative_to(ROOT))[0])["parts"][0]["claims"]
        for c in claims:
            if not c.get("bus"):
                spec = json.dumps({"buses": [{"protocol": c["protocol"], "pins": c["roles"]}]})
                _defs_same(env, ROOT / "examples", "decode", f.relative_to(ROOT), "--spec", spec, "--split",
                           "max_edges=100")


RATE_V, BAUD_V = 2_000_000, 115200


def _crc8(data: bytes) -> int:
    crc = 0
    for b in data:
        crc ^= b
        for _ in range(8):
            crc = ((crc << 1) ^ 0x07) & 0xFF if crc & 0x80 else (crc << 1) & 0xFF
    return crc


def _link_frame(seq: int, cmd: int, payload: bytes = b"") -> bytes:
    """examples/protocols/demo_link.toml's frame as its sender makes it (0xA5 | len | seq | cmd | payload | crc8)."""
    body = bytes([len(payload), seq, cmd]) + payload
    return bytes([0xA5]) + body + bytes([_crc8(body)])


CMD_TALK = [("H", "#1e PING\n"), ("D", "#1e OK\n"), ("H", "#1f LED 1\n"), ("D", "#1f OK\n"), ("D", "!BUTTON 1\n"),
            ("H", "#20 READ TEMP\n"), ("D", "#20 OK 23.5\n")]
SCPI_TALK = [("S", "*IDN?\n"), ("R", "ACME,DMM-1,0042,1.0\n"), ("S", ":MEAS:VOLT:DC?\n"), ("R", "+1.234E+00\n"),
             ("S", "VOLT 5.0\n"), ("S", ":MEAS:CURR?\n"), ("R", "+2.5E-03\n")]


def _talk(waves: dict, talk, t: float, gap: float = 300e-6) -> float:
    from wireskein._engine import gen
    for pin, text in talk:
        t = gen.uart(waves[pin], t, text.encode(), BAUD_V) + gap
    return t


def _lines(names, build):
    """Lines made here (the truth: encoded by gen, no device), each idle high, quantized at RATE_V."""
    from wireskein._engine import gen
    waves = {n: gen.Wave(1) for n in names}
    end = build(waves) + 200e-6
    return gen.quantize(waves, RATE_V, end, np.random.default_rng(0))


def _levels(cap) -> bytes:
    lv = np.zeros(cap.n_samples, np.uint8)
    for k, ch in enumerate(cap.channels):
        lv |= ch.level_at(np.arange(cap.n_samples)).astype(np.uint8) << k
    return lv.tobytes()


def _protocol_run(tmp_path) -> Path:
    """A recorded run whose expectations are protocols of examples/'s tables: demo_link frames on a UART (TX, the
    last one's CRC broken), a demo_cmd exchange on a pair (H, D), a quiet line (Q); right, wrong and refused
    expectations."""
    from wireskein._engine import gen
    from wireskein.runlog import Recorder, protocol
    frames = [_link_frame(1, 0x10, b"\x01\x02"), _link_frame(2, 0x11), _link_frame(3, 0x12, bytes(range(5)))]
    bad = bytearray(_link_frame(4, 0x10, b"\xff"))
    bad[-1] ^= 0x55

    def build(w):
        gen.uart(w["TX"], 50e-6, b"\x00" + b"".join(frames) + bytes(bad), BAUD_V)
        return _talk(w, CMD_TALK, 100e-6)
    cap = _lines(["TX", "H", "D", "Q"], build)
    link, pair = {"data": "TX"}, {"a": "H", "b": "D"}
    expect = [
        protocol("examples.demo_link", "uart", link, baud=BAUD_V, checks_failed_max=1,
                 messages=[{"seq": 1, "cmd": 16, "payload": "0102"}, {"seq": 2, "cmd": 17}, {"seq": 3}]),
        protocol("examples.demo_link", "uart", link, baud=BAUD_V),
        protocol("examples.demo_link", "uart", link, checks_failed_max=1, messages=[{"seq": 1}, {"seq": 3}]),
        protocol("examples.demo_link", "uart", link, checks_failed_max=1, messages=[{"seq": 1}]),
        protocol("examples.demo_cmd", "uart_pair", pair, baud=BAUD_V,
                 messages=[{"verb": "PING", "status": "OK"}, {"verb": "LED", "args": ["1"], "status": "OK"},
                           {"event": "BUTTON"}, {"verb": "READ", "values": ["23.5"]}]),
        protocol("examples.demo_cmd", "uart_pair", {"a": "D", "b": "H"}),
        protocol("examples.demo_cmd", "uart_pair", pair, messages=[{"verb": "PING", "status": "ERR"}]),
        protocol("examples.demo_cmd", "uart_pair", {"a": "H", "c": "D"}),
        protocol("examples.demo_cmd", "uart_pair", {"a": "H", "b": "Q"}),
        protocol("examples.demo_link", "uart", {"data": "Q"}),
        protocol("examples.demo_link", "i2c", {"scl": "TX", "sda": "Q"}),
        protocol("examples.nope", "uart", link),
    ]
    rec = Recorder(tmp_path / "run")
    with rec.section(1, "protocols", expect=expect):
        rec.capture(rec.armed(), RATE_V, interleaved=_levels(cap), names=[c.name for c in cap.channels])
    rec.close()
    return tmp_path / "run"


@engine
@pytest.mark.parametrize("args", [[], ["-v"], ["--json", "-"], ["--allow-unchecked", "--json", "-"]],
                         ids=lambda a: " ".join(a) or "lines")
def test_definitions_verify_protocols(env, tmp_path, args):
    """verify's checks of a protocol of one's own with a definitions directory's tables as Python's (wireskein-rs
    reads them as its analyze does): the messages compared on the keys given, the checks that failed, a pair's
    exchange, and why a check is refused (no such protocol, another bus, a pair's roles, nothing decoded)."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    run = _protocol_run(tmp_path)
    p, r = _defs_both(env, ROOT / "examples", "verify", run, *args)
    assert p == r, (p, r)
    if "--json" in args:
        res = json.loads(r[0].splitlines()[-1])["results"]
        assert [x["status"] for x in res] == ["ok", "ng", "ng", "ng", "ok", "ok", "ng", "ng", "ng", "ng", "ng",
                                              "ng"], [(x["status"], x["reason"]) for x in res]


@engine
def test_verify_protocols_without_definitions(env, tmp_path):
    """The same run without a definitions directory: no protocol of those names, as Python's (exit 1)."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    env.setenv("WIRESKEIN_DEFINITIONS", "")
    run = _protocol_run(tmp_path)
    p, r = py("verify", run, "--json", "-"), rs("verify", run, "--json", "-")
    assert p == r and p[2] == 1


def _scpi_capture(tmp_path) -> Path:
    """Two UART pairs made here: a demo_cmd exchange (H, D: examples/'s table on a pair) and an SCPI one (S, R: the
    built-in reading of a pair), each line idle high at 115200 baud."""
    from wireskein import capture

    def build(w):
        return max(_talk(w, CMD_TALK, 100e-6), _talk(w, SCPI_TALK, 180e-6, gap=400e-6))
    cap = _lines(["H", "D", "S", "R"], build)
    chans = [capture.logic(c.name, int(c.initial), [int(x) for x in c.edges], cap.n_samples) for c in cap.channels]
    return capture.write(tmp_path / "scpi.wireskein",
                         capture.Capture(Fraction(RATE_V), [capture.Part(cap.n_samples, chans)]))


@engine
@pytest.mark.parametrize("args", [["analyze"], ["analyze", "--mode", "all"], ["analyze", "--select", "*.final"],
                                  ["analyze", "--mode", "select"], ["annotate"]], ids=" ".join)
def test_definitions_tables_beside_scpi(env, tmp_path, args):
    """A document with tables and an SCPI pair as Python's: the SCPI relation (its roles tx then rx) and the
    table's relation on the other pair, in Python's keys' order."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = _scpi_capture(tmp_path)
    if args[0] == "annotate":
        p, r = _defs_both(env, ROOT / "examples", "annotate", f)
        assert p == r
        return
    p, r = _defs_both(env, ROOT / "examples", args[0], f, *args[1:])
    assert (p[1], p[2]) == (r[1], r[2])
    a, doc = _json(p[0]), _json(r[0])
    # (a margin raised by SCPI's support the same in both: the Rust core's upper stage starts from the score as
    # written, rounded, as Python's does from the core's, rust plan notes §76)
    assert _keys(a) == _keys(doc), (p[0][:2000], r[0][:2000])
    if len(args) == 1:
        rel = {r["protocol"]: r for r in doc["parts"][0].get("relations", [])}
        assert set(rel) == {"scpi", "examples.demo_cmd"}, rel
        assert list(rel["scpi"]["roles"]) == ["tx", "rx"] and rel["scpi"]["roles"]["tx"] == "S"
        same("analyze", f, stdout_json=True)        # (without the directory: the Rust core's stage on both sides)


# ---------------- the summary, lost data, the gates, one capture judged (docs/ai-guide.md, guide-advanced.md) ----

def usage(*args) -> int:
    """A usage error from both: exit 2, the same error line (the usage line before it is each one's own, §6)."""
    p, r = py(*args), rs(*args)
    assert p[2] == r[2] == 2 and p[1].splitlines()[-1] == r[1].splitlines()[-1], (p, r)
    return 2


def _buses(tmp_path) -> Path:
    """demo:buses (the guide's capture): UART "Hello, wireskein!" on TX, I2C at 0x50 on SCL / SDA, SPI, "ok 42" on RX
    (the demo's known traffic, not a device's)."""
    from wireskein import sources
    names = ["TX", "SCL", "SDA", "SCLK", "MOSI", "MISO", "CS", "RX"]
    req = sources.Request([(n, f"D{k}") for k, n in enumerate(names)], 1_000_000, 5_000)
    return Path(sources.capture("demo:buses?lines=8", req, tmp_path / "boot.wireskein"))


@engine
@pytest.mark.parametrize("f", EXAMPLES, ids=lambda f: f.name)
def test_summary(env, f):
    """`summary` (wireskein-summary/1, the apps' core's model) alike from both command lines, as lines and JSON."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    text = same("summary", f.relative_to(ROOT))[0]
    assert text.startswith(f"{f.name}: ") and ", complete" in text.splitlines()[0]
    doc = json.loads(same("summary", f.relative_to(ROOT), "--json", stdout_json=True)[0])
    assert doc["format"] == "wireskein-summary/1" and doc["recording"]["complete"] is True


@engine
def test_summary_of_the_demo(env, tmp_path):
    """The guide's demo summarised: the buses it sends, by their names, and a quality line."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = _buses(tmp_path)
    text = same("summary", f)[0]
    assert "uart" in text and "i2c" in text and "scl=SCL sda=SDA" in text and "data=TX" in text, text
    doc = json.loads(same("summary", f, "--json", stdout_json=True)[0])
    buses = {(b["protocol"], tuple(sorted(b["roles"].values()))) for b in doc["buses"]}
    assert {("uart", ("TX",)), ("i2c", ("SCL", "SDA"))} <= buses, buses
    assert doc["recording"]["channels"] == ["TX", "SCL", "SDA", "SCLK", "MOSI", "MISO", "CS", "RX"]


@engine
def test_summary_of_several(env, tmp_path):
    """One after another, a document a line; one that is not there is said, the others go on."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = _buses(tmp_path)
    one = same("summary", f)[0]
    assert same("summary", f, f)[0] == f"{one}\n{one}"
    p, r = (x("summary", f, tmp_path / "gone.csv", f, "--json") for x in (py, rs))
    assert (p[1], p[2]) == (r[1], r[2]) and p[2] == 1 and "gone.csv: no such file" in p[1]
    docs = [json.loads(d) for x in (p, r) for d in x[0].splitlines()]
    assert len(docs) == 4 and all(d == docs[0] for d in docs)


@engine
def test_summary_says_who_does_not_answer(env, tmp_path):
    """An I2C address that never acknowledged, a CAN node alone on its bus: alike from both command lines."""
    from test_summary import i2c_file
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = i2c_file(tmp_path / "bus.wireskein", [(0x44, True), (0x48, False), (0x44, True), (0x48, False)])
    for f, want, words in ((f, {"addr": [0x48]}, "no answer from 0x48"),
                           (ROOT / "tests/data/can_truth/can_B_no_ack.wireskein", {"frames": 57},
                            "nobody acknowledges")):
        assert words in same("summary", f)[0]
        (b,) = json.loads(same("summary", f, "--json", stdout_json=True)[0])["buses"]
        assert b["no_answer"] == want, b


@engine
def test_summary_says_a_uart_off_the_usual_rate(env, tmp_path):
    """A UART 6 % slower than 115200, and one at a rate used on purpose: alike from both command lines."""
    from test_summary import uart_file
    env.setenv(_engines.ENGINE_ENV, "rust")
    for baud, usual in ((108300, 115200), (76800, None)):
        f = uart_file(tmp_path / f"tx{baud}.wireskein", baud)
        assert (" % slower than 115200" in same("summary", f)[0]) == bool(usual)
        (b,) = json.loads(same("summary", f, "--json", stdout_json=True)[0])["buses"]
        assert (b.get("off_usual") or {}).get("baud") == usual, b


@engine
def test_lost_data_is_said_and_fails(env, tmp_path):
    """A recording that lost data: summary, analyze, decode and survey say INCOMPLETE on stderr as capture does,
    and exit 1, the answer given all the same; both command lines alike."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = _parts(tmp_path)
    spec = json.dumps({"buses": [{"protocol": "uart", "pins": {"data": "D0"}}]})
    for args in (["summary"], ["summary", "--json"], ["analyze"], ["decode", "--spec", spec]):
        out, err, code = same(args[0], f, *args[1:], stdout_json=True)
        assert code == 1 and "INCOMPLETE: 2 loss" in err and out, (args, err)
    from wireskein import capture as wc
    one = wc.write(tmp_path / "stopped.wireskein", wc.Capture(Fraction(1_000_000), [
        wc.Part(4000, [wc.logic("D0", 0, [100, 150], 4000)])], lost=[{"after_part": 0, "reason": "a test",
                                                                       "stopped": True}]))
    for args in (["survey"], ["survey", "--json"], ["summary"]):
        out, err, code = same(args[0], one, *args[1:], stdout_json=True)
        assert code == 1 and "INCOMPLETE: 1 loss" in err and out, (args, err)
    doc = json.loads(same("summary", f, "--json", stdout_json=True)[0])
    assert doc["recording"]["complete"] is False and len(doc["recording"]["lost"]) == 2
    assert "part 1 of 3" in same("summary", f, "--part", "1")[0]
    assert same("summary", f, "--part", "5")[2] == 1
    # survey of several parts: INCOMPLETE first, then one part asked for (--part K)
    out, err, code = same("survey", f)
    assert code == 1 and "INCOMPLETE: 2 loss" in err and "3 parts: survey one (--part K)" in err, err
    out, err, code = same("survey", f, "--part", "1")
    assert code == 1 and "INCOMPLETE" in err and out.splitlines()[0].startswith(f"{f.name} part 1: "), out
    doc = json.loads(same("survey", f, "--part", "2", "--json", stdout_json=True)[0])
    assert doc["capture"]["part"] == 2 and doc["capture"]["parts"] == 3
    assert "no part 5 (its parts: 0 to 2)" in same("survey", f, "--part", "5")[1]


@engine
def test_items_of_a_part_read_whole(env, tmp_path):
    """`--items` on a part read whole (no chunks): its items written all the same, each bus's final layer then what
    was left uninterpreted, and the document's result says where (both command lines alike)."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = _buses(tmp_path)
    files = {}
    for name, run in (("py", py), ("rs", rs)):
        o = tmp_path / f"items-{name}.ndjson"
        out, err, code = run("analyze", f, "--items", o)
        assert code == 0, err
        rows = [json.loads(x) for x in o.read_text().splitlines()]
        assert rows and all(r["part"] == 0 for r in rows), rows[:3]
        claims = json.loads(out)["parts"][0]["claims"]
        for k, c in enumerate(claims):
            assert c["result"]["items"]["file"] == str(o), c["result"]
            for layer, n in c["result"]["items"]["counts"].items():
                assert n == sum(1 for r in rows if r["bus"] == k and r["layer"] == layer), (c["protocol"], layer)
            # (a layer not of items - an ambiguous UART's bytes, as columns - stays in the result)
            assert all(isinstance(v, dict) for v in c["result"].values()), c["result"]
        assert {r["layer"] for r in rows} >= {"transactions", "transfers", "lines"}, rows
        files[name] = sorted((r["bus"], r["layer"], r.get("s")) for r in rows)
    assert files["py"] == files["rs"]


@engine
def test_items_of_a_part_read_in_pieces_keep_its_columns(env, tmp_path):
    """`--items` on a part read in pieces: a layer not of items (an ambiguous UART's bytes, as columns) stays in the
    result as it does in a part read whole (both command lines alike)."""
    from wireskein._engine import fileio, gen
    env.setenv(_engines.ENGINE_ENV, "rust")
    # (a word at a speed of no UART's own is ambiguous)
    w = {"TX": gen.Wave(1), "RX": gen.Wave(1)}
    end = gen.uart(w["RX"], gen.uart(w["TX"], 200e-6, b"Hello, wireskein!", 115200) + 1e-3, b"ok 42", 131000)
    f = fileio.save(tmp_path / "two.wireskein", gen.quantize(w, 4e6, end + 1e-3, np.random.default_rng(0)))
    keys = {}
    for name, run in (("py", py), ("rs", rs)):
        for split in ("off", "max_edges=40"):
            out, err, code = run("analyze", f, "--split", split, "--items", tmp_path / f"{name}.ndjson")
            assert code == 0, err
            part = json.loads(out)["parts"][0]
            assert (split == "off") == ("split" not in part or part["split"].get("pieces", 1) == 1), part.get("split")
            keys[name, split] = [(c["protocol"], sorted(c["result"])) for c in part["claims"]]
            assert all(isinstance(v, dict) for c in part["claims"] for v in c["result"].values())
    assert keys["py", "off"] == keys["rs", "off"] and keys["py", "max_edges=40"] == keys["rs", "max_edges=40"], keys
    assert ("uart", ["bytes", "items"]) in keys["rs", "max_edges=40"], keys
    env.setenv(_engines.ENGINE_ENV, "python")                # Python's engine (decode._sunk_result) alike
    out, err, code = py("analyze", f, "--split", "max_edges=40", "--items", tmp_path / "python.ndjson")
    assert code == 0, err
    assert any("s" in c["result"].get("bytes", {}) for c in json.loads(out)["parts"][0]["claims"]), out


@engine
def test_spi_named_by_direction_and_its_hinted_clock(env, tmp_path):
    """SPI's data lines named mosi / miso (the demo's controller moves MOSI first after CS), the old data0 / data1
    taken in a hint; an SPI clock the hint expects too fast for the rate said as undersampled with given_hz (both
    command lines alike). A scene of 5 ms holds one transfer, its lines taken in and named as well (likely: one
    transfer is as little as tells a bus); 0.1 s holds twenty."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    doc = json.loads(same("analyze", _buses(tmp_path), stdout_json=True)[0])
    (c,) = [c for c in doc["parts"][0]["claims"] if c["protocol"] == "spi"]
    assert c["roles"] == {"clk": "SCLK", "cs": "CS", "miso": "MISO", "mosi": "MOSI"} and c["verdict"] == "likely", c
    from wireskein import sources
    names = ["TX", "SCL", "SDA", "SCLK", "MOSI", "MISO", "CS", "RX"]
    req = sources.Request([(n, f"D{k}") for k, n in enumerate(names)], 1_000_000, 100_000)
    f = Path(sources.capture("demo:buses?lines=8", req, tmp_path / "long.wireskein"))
    doc = json.loads(same("analyze", f, stdout_json=True)[0])
    (c,) = [c for c in doc["parts"][0]["claims"] if c["protocol"] == "spi"]
    assert c["roles"] == {"clk": "SCLK", "cs": "CS", "miso": "MISO", "mosi": "MOSI"}, c["roles"]
    assert "direction" not in c["params"]
    old = json.dumps({"buses": [{"protocol": "spi", "pins": {"clk": "SCLK", "cs": "CS", "data0": "MOSI",
                                                              "data1": "MISO"}}]})
    doc = json.loads(same("analyze", f, "--hint", old, stdout_json=True)[0])
    (c,) = [c for c in doc["parts"][0]["claims"] if c["protocol"] == "spi"]
    assert c["roles"]["mosi"] == "MOSI" and c["verdict"] in ("confirmed", "likely"), c
    fast = json.dumps({"buses": [{"protocol": "spi", "pins": {"clk": "SCLK", "cs": "CS", "mosi": "MOSI",
                                                               "miso": "MISO"}, "params": {"freq_hz": 2e6}}]})
    doc = json.loads(same("analyze", f, "--hint", fast, stdout_json=True)[0])
    (c,) = [c for c in doc["parts"][0]["claims"] if c["protocol"] == "spi"]
    u = c["undersampled"]
    assert u["given_hz"] == 2e6 and u["clock"] == "SCLK" and u["rate_hz"] == 1e6 and u["high_ns"] == 250, u


@engine
def test_analyze_require(env, tmp_path):
    """`analyze --require`: exit 1 with a line for each bus missing, a malformed one refused (2)."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = _buses(tmp_path)
    assert same("analyze", f, "--require", "uart", "--require", "i2c(scl=SCL,sda=SDA)", stdout_json=True)[2] == 0
    out, err, code = same("analyze", f, "--require", "can", "--require", "i2c(scl=SDA)", stdout_json=True)
    assert code == 1 and out
    assert "required bus not found: can in part 0" in err and "required bus not found: i2c(scl=SDA)" in err
    assert usage("analyze", f, "--require", "uart(")


@engine
def test_hint_saved(env, tmp_path):
    """`--hint saved`: the hints the GUI kept (view/hints.json), or a note that there are none."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = _buses(tmp_path)
    for cmd in ("analyze", "summary"):
        out, err, code = same(cmd, f, "--hint", "saved", stdout_json=True)
        assert code == 0 and f"note: no saved hints in {f}" in err
    fileformat.put(f, "view/hints.json", {"format": "wireskein-view-hints/1",
                                          "hints": {"protocols": ["uart"]}})
    doc = json.loads(same("analyze", f, "--hint", "saved", stdout_json=True)[0])
    assert doc["hints"] == {"protocols": ["uart"]}
    assert {c["protocol"] for c in doc["parts"][0]["claims"]} == {"uart"}
    same("annotate", f, "--hint", "saved")


@engine
def test_the_lines_on_stderr(env, tmp_path):
    """stderr's line per bus: its verdict, UART's characters counted by decode, a window's counts, UART's lines cut
    by the window (both command lines alike)."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = _buses(tmp_path)
    err = same("analyze", f, stdout_json=True)[1]
    assert re.search(r"^uart\(data=TX\) (confirmed|likely): ", err, re.M), err
    spec = json.dumps({"buses": [{"protocol": "uart", "pins": {"data": "TX"}, "params": {"baud": 115200}}]})
    err = same("decode", f, "--spec", spec, stdout_json=True)[1]
    assert re.search(r"\b(\d+) frames read", err) and " 0 frames" not in err, err
    out, err, _ = same("analyze", f, "--select", "uart.lines", "--window", "0", "0.002", stdout_json=True)
    assert "in the window; over the part:" in err
    lines = [c for c in json.loads(out)["parts"][0]["claims"] if c["roles"] == {"data": "TX"}][0]["result"]["lines"]
    assert lines == ["Hello, wireskein!"], lines


def _preset(tmp_path, buses, name="demo") -> Path:
    """A presets file as the app exports it (docs/app.md §3.3): the demo's eight lines named, what to measure,
    every pass condition."""
    names = ["UART", "SCL", "SDA", "SCLK", "MOSI", "MISO", "CS", "UART2"]
    settings = {"source": "demo:buses?lines=8", "rate_hz": 2_000_000, "length": {"Seconds": 0.02},
                "mode": "OneShot", "lines": [{"id": f"D{k}", "name": n, "on": True} for k, n in enumerate(names)],
                "buses": buses, "rate_auto": True,
                "conditions": {"all_found": True, "no_errors": True, "no_loss": True}}
    f = tmp_path / f"presets-{len(list(tmp_path.glob('presets-*.json')))}.json"
    f.write_text(json.dumps({"wireskein_presets": 1, "presets": [{"name": name, "settings": settings}]}))
    return f


DEMO_BUSES = [
    {"protocol": "uart", "speed": 115200.0, "pins": [["data", "D0"]]},
    {"protocol": "i2c", "speed": 100000.0, "pins": [["scl", "D1"], ["sda", "D2"]]},
    {"protocol": "spi", "speed": 50000.0, "pins": [["clk", "D3"], ["mosi", "D4"], ["miso", "D5"], ["cs", "D6"]]},
    {"protocol": "uart", "speed": 57600.0, "pins": [["data", "D7"]]},
]


def _verdict_lines(out: str) -> list[str]:
    lines = out.splitlines()
    k = next(i for i, x in enumerate(lines) if x.startswith("verdict: "))
    return lines[k:]


@engine
def test_capture_with_a_preset(env, tmp_path):
    """`capture --preset FILE` (docs/app.md §3.3): the preset's form captured, what to measure and the pass
    conditions kept in the recording (view/hints.json, view/conditions.json) and judged, exit 1 when they fail;
    both command lines alike."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    f = _preset(tmp_path, DEMO_BUSES)
    outs = {}
    for name, run in (("py", py), ("rs", rs)):
        o = tmp_path / f"{name}.wireskein"
        out, err, code = run("capture", "--preset", f, "-o", o)
        assert code == 0, (name, out, err)
        outs[name] = (out, o)
    assert _verdict_lines(outs["py"][0]) == _verdict_lines(outs["rs"][0])
    assert _verdict_lines(outs["py"][0])[0].startswith("verdict: 6 ok, 0 ng"), outs["py"][0]
    entries = {}
    for name, (_, o) in outs.items():
        with zipfile.ZipFile(o) as z:
            entries[name] = [json.loads(z.read(e)) for e in ("view/hints.json", "view/conditions.json")]
        assert fileformat.read_header(o)["parts"][0]["channels"][0]["name"] == "UART"
    assert entries["py"] == entries["rs"]
    assert entries["py"][1] == {"format": "wireskein-view-conditions/1",
                                "conditions": {"all_found": True, "no_errors": True, "no_loss": True}}
    # summary judges it as the capture did
    same("summary", outs["py"][1])
    # a bus to measure that is not there: NG, exit 1, the same lines
    g = _preset(tmp_path, [*DEMO_BUSES[:3], {"protocol": "can", "speed": 500000.0, "pins": [["data", "D7"]]}])
    res = {name: run("capture", "--preset", g, "-o", tmp_path / f"ng-{name}.wireskein") for name, run in
           (("py", py), ("rs", rs))}
    assert res["py"][2] == res["rs"][2] == 1, res
    assert _verdict_lines(res["py"][0]) == _verdict_lines(res["rs"][0])
    assert "can (UART2) not found" in res["py"][0], res["py"][0]
    # a line in two buses: refused before the capture, as the app refuses it
    g = _preset(tmp_path, [*DEMO_BUSES, {"protocol": "can", "speed": 500000.0, "pins": [["data", "D0"]]}])
    p, r = py("capture", "--preset", g, "-o", tmp_path / "x.wireskein"), rs("capture", "--preset", g, "-o",
                                                                               tmp_path / "x.wireskein")
    assert p[2] == r[2] == 1 and p[1].endswith(" capture: D0 is in two buses (uart, can)\n"), (p, r)
    assert p[1].split(": ", 1)[1] == r[1].split(": ", 1)[1]
    # the options the preset gives are refused beside it; a file of several presets wants a name
    usage("capture", "--preset", f, "--rate", "1M", "-o", tmp_path / "x.wireskein")
    h = tmp_path / "two.json"
    doc = json.loads(f.read_text())
    doc["presets"].append({**doc["presets"][0], "name": "other"})
    h.write_text(json.dumps(doc))
    p, r = py("capture", "--preset", h, "-o", tmp_path / "y.wireskein"), rs("capture", "--preset", h, "-o",
                                                                               tmp_path / "y.wireskein")
    assert p[2] == r[2] == 1 and "choose one with --preset-name" in p[1] and "choose one with --preset-name" in r[1]
    assert rs("capture", "--preset", h, "--preset-name", "other", "-o", tmp_path / "z.wireskein")[2] == 0


def _timeless(text: str, out) -> str:
    """A capture's lines with the file's name and the link's times taken out (they differ run to run)."""
    text = text.replace(str(out), "OUT")
    text = re.sub(r"opened in [0-9.]+ s", "opened", text)
    return re.sub(r" in [0-9.]+ s \([0-9.]+ [KMG]?B/s\)|over [0-9.]+ s \([0-9.]+ [KMG]?B/s\)", " (time)", text)


def _captured(o) -> dict:
    """A recording's header and its channels' data, without its id, when it was taken and the link's times."""
    with zipfile.ZipFile(o) as z:
        doc = json.loads(z.read("capture.json"))
        data = {n: z.read(n) for n in z.namelist() if n.startswith("part/")}
    doc.pop("id")
    for link in (doc["meta"]["probe"].get("link", {}), doc["meta"].get("stream", {})):
        for k in ("read_s", "open_s", "flow"):
            link.pop(k, None)
    for part in doc["parts"]:
        for k in ("start_unix_ns", "start_unix_uncertainty_ns"):
            part.get("meta", {}).pop(k, None)
    return {"doc": doc, "data": data}


@engine
@pytest.mark.parametrize("args, code", [
    (["--source", "demo:buses?lines=8", "--channels", "TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7",
      "--rate", "1M", "--samples", "100k"], 0),
    (["--source", "demo:?lines=8&drop=3", "--channels", "A=D0", "--rate", "1M", "--mode", "stream",
      "--duration", "1s", "--on-loss", "continue"], 1),
])
def test_capture_the_same(env, tmp_path, args, code):
    """`wireskein capture` is the Rust core's as `wireskein-rs capture` is (_rust.capture_file): the same lines on
    stdout and stderr, the same exit code, the
    same recording but for its id and the link's times (guide-advanced §3.2, §3.3)."""
    got = {}
    for name, run in (("py", py), ("rs", rs)):
        o = tmp_path / f"{name}.wireskein"
        out, err, c = run("capture", *args, "-o", o)
        assert c == code, (name, out, err)
        got[name] = (_timeless(out, o), _timeless(err.replace("wireskein-rs capture:", "wireskein capture:"), o),
                     _captured(o))
    assert got["py"] == got["rs"]
    if code == 0:
        assert got["py"][0].startswith("OUT: 8 logic channels, 100000 ticks"), got


@engine
def test_capture_a_soft_trigger_the_same(env, tmp_path):
    """A software trigger through either command line: the same windows kept (how many samples the evaluator
    looked at is the evaluator thread's pace, a debug build's slower: not compared)."""
    args = ["--source", "demo:buses?lines=8", "--channels", "TX=D0,SCL=D1,SDA=D2,SCLK=D3,MOSI=D4,MISO=D5,CS=D6,RX=D7",
            "--rate", "1M", "--soft-trigger", "i2c(SCL,SDA)=0x50/r", "--pretrigger", "200us", "--post", "1ms",
            "--segments", "3", "--duration", "5s"]
    firsts = []
    for name, run in (("py", py), ("rs", rs)):
        o = tmp_path / f"{name}.wireskein"
        out, err, c = run("capture", *args, "-o", o)
        assert c == 0, (name, out, err)
        firsts.append(_timeless(out, o).splitlines()[0])
        assert "soft trigger: i2c(SCL,SDA)=0x50/r: 3 windows kept, " in out, out
    assert firsts[0] == firsts[1] == ("OUT: 8 logic channels, 3 parts, 3600 ticks "
                                      "taken at 1 MS/s (0.0036 s)"), firsts


@engine
def test_verify_quiet_suite_and_one_capture(env, tmp_path):
    """verify --quiet (only what is not OK), --suite (JUnit's name; by default the run's own name, not its path), and
    one capture judged against a list of checks (--checks): the same from both command lines."""
    import demo_run
    env.setenv(_engines.ENGINE_ENV, "rust")
    run = tmp_path / "run1"
    run.mkdir()
    demo_run.main(run)
    full, quiet = same("verify", run)[0], same("verify", run, "--quiet")[0]
    assert len(quiet) < len(full) and not any(x.startswith("OK ") for x in quiet.splitlines())
    assert quiet.splitlines()[-1] == full.splitlines()[-1]
    assert '<testsuite name="wireskein verify run1"' in same("verify", run, "-q", "--junit", "-")[0]
    assert '<testsuite name="nightly"' in same("verify", run, "--junit", "-", "--suite", "nightly")[0]
    f = _buses(tmp_path)
    checks = [{"kind": "uart", "pin": "TX", "baud": 115200, "data": b"Hello, wireskein!\r\n".hex()},
              {"kind": "i2c", "scl": "SCL", "sda": "SDA",
               "transactions": [{"addr": 80, "rw": "write", "bytes": [0]},
                                {"addr": 80, "rw": "read", "bytes": [18, 52]}]}]
    (tmp_path / "checks.json").write_text(json.dumps({"checks": checks}))
    out, _, code = same("verify", f, "--checks", f"@{tmp_path / 'checks.json'}", "--json", "-", "--junit", "-")
    assert code == 0
    rep = json.loads(next(x for x in out.splitlines() if x.startswith("{")))
    assert rep["run"] == str(f) and [(r["path"], r["capture"], r["status"]) for r in rep["results"]] == [
        ("boot", str(f), "ok"), ("boot", str(f), "ok")]
    assert '<testsuite name="wireskein verify boot.wireskein"' in out
    assert same("verify", f, "--checks", json.dumps([{"kind": "uart", "pin": "TX", "baud": 9600}]))[2] == 1
    for bad in ("[1]", "x", "@" + str(tmp_path / "none.json")):
        assert same("verify", f, "--checks", bad)[2] == 1
    assert usage("verify", run, "--checks", "[]")
    # --mark writes the verdicts into the capture itself
    p, r = py("verify", f, "--checks", json.dumps(checks), "--mark"), rs("verify", f, "--checks", json.dumps(checks),
                                                                          "--mark")
    assert p == r and r[2] == 0
    assert fileformat.get(f, fileformat.VERDICTS) is not None
    # another's file is checked as well, and has no place for them
    vcd = tmp_path / "boot.vcd"
    assert same("convert", f, vcd)[2] == 0
    assert same("verify", vcd, "--checks", json.dumps(checks))[2] == 0
    out, err, code = same("verify", vcd, "--checks", json.dumps(checks), "--mark")
    assert code == 1 and "make one of it first" in out + err


@engine
def test_measure_with_a_setup_from_a_file(env, tmp_path):
    """`measure --setup FILE`: the items of a file (as unzip -p gives view/measures.json) worked out on a recording
    that keeps none, the same as on the recording set up; --save writes it in."""
    env.setenv(_engines.ENGINE_ENV, "rust")
    good, new = tmp_path / "good.wireskein", tmp_path / "new.wireskein"
    shutil.copy(DATA / "examples" / "mixed-1.wireskein", good)
    shutil.copy(good, new)
    setup = {"format": "wireskein-view-measures/1", "measures": {
        "custom": [{"name": "rises", "expr": "rises(D0)"}, {"name": "hi", "expr": "high(D0)", "each": "D0"}]}}
    fileformat.put(good, "view/measures.json", setup)
    m = tmp_path / "measures.json"
    with zipfile.ZipFile(good) as z:
        m.write_bytes(z.read("view/measures.json"))
    want = json.loads(same("measure", good, "--json")[0])["items"]
    assert [i["name"] for i in want] == ["rises", "hi"]
    assert json.loads(same("measure", new, "--setup", m, "--json")[0])["items"] == want
    assert json.loads(same("measure", new, "--json")[0])["items"] == []
    p = py("measure", new, "--setup", m, "--save")
    assert p[2] == 0
    assert json.loads(same("measure", new, "--json")[0])["items"] == want
    assert usage("measure", new, "--save")
    bad = tmp_path / "bad.json"
    bad.write_text("{}")
    _, err, code = same("measure", new, "--setup", bad)
    assert code == 1 and "not a wireskein-view-measures/1 file" in err


# ---------------- capture from an OEP probe and from sigrok-cli: the Rust core's in both ----------------
# (only stand-ins: oep-client-python's virtual bench on TCP, a sigrok-cli of this test's own; no device is opened)

@pytest.fixture
def virtual_probe():
    """oep-client-python's virtual bench on TCP (a new one per call): `oep:tcp://127.0.0.1:PORT`."""
    pytest.importorskip("oep_client")
    procs = []

    def start(profile="p4-x035"):
        p = subprocess.Popen([sys.executable, "-m", "oep_client.virtual_bench_serve", "--tcp", "0", "--framing",
                              "length", "--profile", profile], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, text=True)
        procs.append(p)
        port = re.search(r"PORT (\d+)", p.stdout.readline()).group(1)
        return f"oep:tcp://127.0.0.1:{port}"
    yield start
    for p in procs:
        p.stdin.close()
        p.wait(5)


def _probe_timeless(doc: dict) -> dict:
    """A recording's header without what an OEP probe's capture has differ run to run: the source's port, the
    probe's clock and boot, the link's and the stream's counts of what moved."""
    doc = json.loads(json.dumps(doc))
    for m in [doc["meta"], *(p.get("meta", {}) for p in doc.get("parts", []))]:
        for k in ("source", "start_ns", "start_uncertainty_ns", "capture_ns", "armed_ns"):
            m.pop(k, None)
    probe = doc["meta"].get("probe", {})
    for k in ("address", "boot_id", "link", "clock", "group_start_ns"):
        probe.pop(k, None)
    doc["meta"].pop("stream", None)
    for p in doc.get("parts", []):
        for c in p["channels"]:
            c.get("acquisition", {}).pop("vrefint_ns", None)      # (when the probe read its reference)
    return doc


@engine
@pytest.mark.parametrize("args", [
    ["--channels", "A=GPIO10,B=GPIO11,C=GPIO12", "--rate", "20M", "--samples", "1000"],
    ["--channels", "A=GPIO10", "--analog", "SQ=GPIO16,SINE=GPIO17@3", "--analog-rate", "48k", "--analog-samples",
     "64", "--rate", "20M", "--samples", "2000"],
    ["--channels", "A=GPIO10,B=GPIO11", "--rate", "1M", "--mode", "stream", "--duration", "0.05s"],
], ids=["oneshot", "analog", "stream"])
def test_capture_from_an_oep_probe_the_same(env, tmp_path, virtual_probe, args):
    """`wireskein capture --source oep:...` on a route the Rust client opens is the Rust core's (_rust.capture_file)
    as `wireskein-rs capture` is: the same lines (the link's and the stream's times and counts
    aside), exit code and recording (its id, the probe's clock and the link aside). A stream runs on until it is
    stopped, its length a little past --duration as the host's pace has it: the same lines and channels but for
    their length."""
    stream = "stream" in args
    got = {}
    for name, run in (("py", py), ("rs", rs)):
        o = tmp_path / f"{name}.wireskein"
        out, err, c = run("capture", "--source", virtual_probe(), *args, "-o", o)
        assert c == 0, (name, out, err)
        lines = [x for x in _timeless(out, o).splitlines() if not x.startswith(("link: ", "stream: "))]
        cap = _captured(o)
        cap["doc"] = _probe_timeless(cap["doc"])
        if stream:
            lines[0] = re.sub(r"\d+ ticks at (.*) \([0-9.]+ s\)", r"N ticks at \1", lines[0])
            cap.pop("data")
            for p in cap["doc"]["parts"]:
                p.pop("ticks")
                for ch in p["channels"]:
                    ch.pop("n")
        got[name] = (lines, err, cap)
        assert any(x.startswith("link: ") for x in out.splitlines()), out
    assert got["py"] == got["rs"]
    assert re.match(r"OUT: \d+ logic .*channels", got["py"][0][0]), got["py"][0]


FAKE_SIGROK = r'''
import struct, sys, zipfile
a = sys.argv[1:]
SHOW = ("fake - Fake device with 4 channels: D0 D1 A0 A1\n"
        "Channel groups:\n    Logic: channels D0 D1\n    Analog: channels A0 A1\n"
        "Supported configuration options across all channel groups:\n"
        "    samplerate (1 Hz - 100 MHz in steps of 1 Hz)\n    Supported triggers: 0 1 r f e \n")
if "-L" in a:
    print("Supported hardware drivers:\n  fake                 a stand-in for a device\n")
    sys.exit()
if "--show" in a:
    print(SHOW)
    sys.exit()
if "--scan" in a:
    print("The following devices were found:\n" + SHOW.splitlines()[0])
    sys.exit()
opt = lambda k: a[a.index(k) + 1]
rate = int(next(c.split("=")[1] for i, c in enumerate(a) if a[i - 1] == "--config" and c.startswith("samplerate=")))
n, ids, out = int(opt("--samples")), opt("-C").split(","), opt("-o")
logic, analog = [i for i in ids if i.startswith("D")], [i for i in ids if i.startswith("A")]
meta = ["[global]", "sigrok version=0.5.2", "", "[device 1]", "capturefile=logic-1", f"total probes={len(logic)}",
        f"samplerate={rate} Hz", f"total analog={len(analog)}"]
meta += [f"probe{k + 1}={c}" for k, c in enumerate(logic)]
meta += [f"analog{len(logic) + k + 1}={c}" for k, c in enumerate(analog)] + ["unitsize=1", ""]
with zipfile.ZipFile(out, "w") as z:
    z.writestr("version", "2")
    z.writestr("metadata", "\n".join(meta))
    z.writestr("logic-1-1", bytes(sum(((i >> int(c[1:])) & 1) << k for k, c in enumerate(logic)) for i in range(n)))
    for k, c in enumerate(analog):
        v = [(1.0 if (i // 50) % 2 else -1.0) if c == "A0" else (i % 100) / 100 for i in range(n)]
        z.writestr(f"analog-1-{len(logic) + k + 1}-1", struct.pack(f"<{n}f", *v))
'''


@pytest.fixture
def fake_sigrok(env, tmp_path):
    """A sigrok-cli of this test's own (its device: D0 D1 the bits of a counter, A0 a square, A1 a ramp), the only
    tool the source is given (?cli=fake): `sigrok:fake?cli=fake`."""
    exe = tmp_path / "fake-sigrok-cli"
    exe.write_text(f"#!{sys.executable}\n{FAKE_SIGROK}")
    exe.chmod(0o755)
    env.setenv("WIRESKEIN_CONFIG_DIR", str(tmp_path / "config"))
    env.setenv("WIRESKEIN_SIGROK_CLI", f"fake={exe}")
    return "sigrok:fake?cli=fake"


@engine
@pytest.mark.parametrize("channels, analog", [("CLK=D0,DAT=D1", []), ("CLK=D0,SQ=A0,RAMP=A1", ["SQ", "RAMP"])],
                         ids=["logic", "analog-among-channels"])
def test_capture_from_sigrok_the_same(env, tmp_path, fake_sigrok, channels, analog):
    """`wireskein capture --source sigrok:...` is the Rust core's as `wireskein-rs capture` is: the same lines, exit
    code and recording; an analog line among --channels (A0) taken as analog by both (wireskein-sources' sigrok
    driver), as Python's own sources take it (WIRESKEIN_RUST=none: the same channels, as volts)."""
    args = ["--source", fake_sigrok, "--channels", channels, "--rate", "1M", "--samples", "2000"]
    got = {}
    for name, run in (("py", py), ("rs", rs)):
        o = tmp_path / f"{name}.wireskein"
        out, err, c = run("capture", *args, "-o", o)
        assert c == 0, (name, out, err)
        got[name] = (_timeless(out, o), err, _captured(o))
    assert got["py"] == got["rs"]
    head = got["rs"][2]["doc"]
    names = {c["name"]: c["encoding"] for c in head["parts"][0]["channels"]}
    assert [n for n, e in names.items() if e.startswith("analog")] == analog, names
    assert head["meta"]["probe"]["driver"] == "sigrok:fake" and head["meta"]["probe"]["sigrok_cli"] == "fake"
    first = got["rs"][0].splitlines()[0]
    assert first.startswith(f"OUT: {len(channels.split(',')) - len(analog)} logic"), first
    assert (" + 2 analog channels, " in first) == bool(analog), first
    # Python's own sources (no Rust capture): the same channels, the analog ones as volts alike
    env.setenv(_rust.RUST_ENV, "none")
    o = tmp_path / "none.wireskein"
    out, err, c = py("capture", *args, "-o", o)
    assert c == 0, err
    from wireskein._engine import fileio
    a, b = fileio.load(o), fileio.load(tmp_path / "rs.wireskein")
    assert [x.name for x in a.channels] == [x.name for x in b.channels] and a.n_samples == b.n_samples
    assert [(x.name, x.volts().round(3).tolist()) for x in a.analog] == \
        [(x.name, x.volts().round(3).tolist()) for x in b.analog]
    assert [x.edges.tolist() for x in a.channels] == [x.edges.tolist() for x in b.channels]


# ---------------- a stream that fails part way, Ctrl-C, a slow disk, a tally of the losses (rust plan notes §91) ----
# (stand-ins only: the demo device, oep-client-python's virtual bench on TCP)

def _spools_left(d: Path) -> list[str]:
    return [p.name for p in d.iterdir() if p.name.startswith((".oep-acquire-stream-", ".wireskein-demo-stream-"))]


def test_a_stream_whose_probe_goes_part_way_keeps_what_came(tmp_path):
    """The probe gone part way (its virtual bench killed: the link ends under the stream): what came before is the
    record, the failure a loss there that stopped it (meta.stream.failed), exit 1, and no spool file left beside the
    output (§91: a failure after the stream had left 11 GB of them and no record)."""
    pytest.importorskip("oep_client")
    import time
    bench = subprocess.Popen([sys.executable, "-m", "oep_client.virtual_bench_serve", "--tcp", "0", "--framing",
                              "length", "--profile", "p4-x035"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                             stderr=subprocess.PIPE, text=True)
    try:
        port = re.search(r"PORT (\d+)", bench.stdout.readline()).group(1)
        o = tmp_path / "gone.wireskein"
        p = subprocess.Popen([RS, "capture", "--source", f"oep:tcp://127.0.0.1:{port}", "--channels",
                              "A=GPIO10,B=GPIO11", "--rate", "1M", "--mode", "stream", "--duration", "30s",
                              "--on-loss", "continue", "-o", str(o)],
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, cwd=ROOT)
        deadline = time.monotonic() + 15
        while time.monotonic() < deadline and not _spools_left(tmp_path):
            time.sleep(0.05)
        time.sleep(0.8)
        bench.kill()
        out, err = p.communicate(timeout=30)
    finally:
        bench.kill()
        bench.wait(5)
    assert p.returncode == 1, (out, err)
    head = fileformat.read_header(o)
    assert head["complete"] is False
    last = head["lost"][-1]
    assert last["reason"].startswith("the stream failed: ") and last.get("stopped") is True, head["lost"]
    assert head["meta"]["stream"]["failed"], head["meta"]["stream"]
    assert sum(p["ticks"] for p in head["parts"]) > 0
    assert "the stream failed: " in err and "kept what was taken; the capture failed" in err, err
    assert _spools_left(tmp_path) == []


@pytest.mark.skipif(os.name != "posix", reason="SIGINT")
def test_ctrl_c_stops_a_stream_and_writes_what_came(tmp_path):
    """The first Ctrl-C stops a stream as the app's stop does: what came is written (whole: a stop is not a loss), the
    spool's files removed, exit 0."""
    import signal
    import time
    o = tmp_path / "stopped.wireskein"
    p = subprocess.Popen([RS, "capture", "--source", "demo:?lines=8", "--channels", "A=D0,B=D1", "--rate", "1M",
                          "--mode", "stream", "--duration", "30s", "-o", str(o)],
                         stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, cwd=ROOT)
    deadline = time.monotonic() + 15
    while time.monotonic() < deadline and not _spools_left(tmp_path):
        time.sleep(0.05)
    time.sleep(0.5)
    p.send_signal(signal.SIGINT)
    out, err = p.communicate(timeout=30)
    assert p.returncode == 0, (out, err)
    assert "stopped by Ctrl-C" in err, err
    head = fileformat.read_header(o)
    assert head["complete"] is True and 0 < head["parts"][0]["ticks"] < 30_000_000
    assert _spools_left(tmp_path) == []


def test_a_slow_disk_is_a_loss_on_the_host(tmp_path):
    """A disk slower than the stream (the demo's disk=: the spool's writes paced at 3 MB/s, the stream 12 MB/s): the
    reading goes on, what the spool could not take is dropped on the host - each loss says so - and the record keeps
    the rest; exit 1."""
    o = tmp_path / "slow.wireskein"
    out, err, c = rs("capture", "--source", "demo:?lines=8&disk=3&budget=4&buffer=64M", "--channels", "A=D0,B=D5",
                     "--rate", "12M", "--mode", "stream", "--duration", "1.5s", "--on-loss", "continue", "-o", o)
    assert c == 1, (out, err)
    head = fileformat.read_header(o)
    assert head["complete"] is False and head["lost"], head
    assert all("host dropped" in x["reason"] for x in head["lost"]), head["lost"]
    link = head["meta"]["probe"]["link"]
    assert link["flow"]["dropped_bytes"] > 0 and link["held"] == 0, link
    assert _spools_left(tmp_path) == []


@engine
def test_a_tally_of_a_stream_s_losses_the_same(env, tmp_path):
    """--keep losses: no samples kept, nothing on disk while it runs - a JSON tally of what came and what was lost
    (each loss's place and length in ticks, its cause), the same from both command lines; exit 1 on a loss. A
    recording's name is refused (it is not one)."""
    args = ["--source", "demo:?lines=8&drop=3,7", "--channels", "A=D0", "--rate", "1M", "--mode", "stream",
            "--duration", "1s", "--on-loss", "continue", "--keep", "losses"]
    got = {}
    for name, run in (("py", py), ("rs", rs)):
        o = tmp_path / f"{name}.json"
        out, err, c = run("capture", *args, "-o", o)
        assert c == 1, (name, out, err)
        doc = json.loads(o.read_text())
        for k in ("read_s", "open_s", "flow"):
            doc["meta"]["probe"]["link"].pop(k, None)
            doc["meta"]["stream"].pop(k, None)
        got[name] = (_timeless(out, o), _timeless(err.replace("wireskein-rs capture:", "wireskein capture:"), o), doc)
    assert got["py"] == got["rs"]
    out, err, doc = got["rs"]
    assert doc["wireskein_tally"] == 1 and doc["complete"] is False and doc["channels"] == ["A"]
    assert [(x["after_part"], x["at_tick"], x["ticks"]) for x in doc["lost"]] == [(0, 3 * 65536, 65536),
                                                                                (1, 7 * 65536, 65536)]
    assert doc["lost_total"] == {"count": 2, "ticks": 2 * 65536, "without_length": 0}
    assert doc["received"]["ticks"] == doc["meta"]["stream"]["bytes"]
    assert out.startswith("OUT: a tally of 1 logic channel, "), out
    assert "INCOMPLETE: 2 losses" in err and "OUT: the losses tallied; the capture failed" in err, err
    assert sorted(p.name for p in tmp_path.iterdir()) == ["py.json", "rs.json"]
    out, err, c = rs("capture", *args, "-o", tmp_path / "t.wireskein")
    assert c == 1 and "name the output .json" in err, err
