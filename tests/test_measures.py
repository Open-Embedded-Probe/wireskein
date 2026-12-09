"""wireskein.measures: Python's functions for the GUI's items of one's own (provider python), the request
(wireskein-measure/1) answered as the desktop app sends it (crates/wireskein-view/src/custom_process.rs; the
Rust side's own test runs it through the app's core: tests/custom.rs python_s_provider)."""

import json
import math
import subprocess
import sys

import pytest

from wireskein import measures
from wireskein.measures import FORMAT, measure, run


@pytest.fixture(autouse=True)
def _clean():
    before = dict(measures._FUNCS)
    yield
    measures._FUNCS.clear()
    measures._FUNCS.update(before)


def request(function, lines, windows, data, table=None):
    return {"format": FORMAT, "function": function, "lines": lines, "windows": windows, "data": data,
            "table": table or {}}


# an analog line: a sample each ms from 0 s, 0 1 2 ... 9; a digital line low at 0, rising at 2.5 and 6.5 ms,
# falling at 4.5 ms
A = {"kind": "analog", "unit": "V", "t0": 0.0, "dt": 1e-3, "values": [float(k) for k in range(10)]}
D = {"kind": "digital", "level": 0, "edges": [2.5e-3, 4.5e-3, 6.5e-3]}


def test_windows_cut_the_lines():
    seen = []

    @measure
    def look(w, a, d):
        seen.append((w.index, w.span, list(a.values), d.level, list(d.edges), list(d.rises()), list(d.falls())))
        return a.values.mean()

    r = run(request("look", ["A0", "D0"], [[0.0, 0.004], [0.004, 0.008]], {"A0": A, "D0": D}))
    assert r["values"] == [1.5, 5.5]
    assert seen[0][:5] == (0, 0.004, [0.0, 1.0, 2.0, 3.0], 0, [2.5e-3])
    assert seen[0][5:] == ([2.5e-3], [])
    # the second window starts high (one change before it)
    assert seen[1][2:] == ([4.0, 5.0, 6.0, 7.0], 1, [4.5e-3, 6.5e-3], [6.5e-3], [4.5e-3])


def test_names_values_and_errors():
    @measure("named")
    def f(w):
        return w.table["A0.top"] * 2

    @measure
    def none(w):
        return None if w.index == 0 else math.nan

    @measure
    def bad(w):
        return "x"

    @measure
    def boom(w):
        raise ValueError("no")

    assert "named" in measures.functions() and "f" not in measures.functions()
    assert run(request("named", [], [[0, 1]], {}, {"A0.top": 1.5})) == {"values": [3.0]}
    assert run(request("none", [], [[0, 1], [1, 2]], {})) == {"values": [None, None]}
    assert run(request("bad", [], [[0, 1]], {}))["error"] == "bad: not a number: 'x'"
    assert run(request("boom", [], [[0, 1]], {}))["error"] == "boom: ValueError: no"
    assert run(request("gone", [], [[0, 1]], {}))["error"].startswith("no function gone")
    assert run(request("named", ["A9"], [[0, 1]], {}))["error"] == "no line A9 in the request"
    assert "not a wireskein-measure/1 request" in run({"format": "x"})["error"]


def test_the_program(tmp_path):
    f = tmp_path / "m.py"
    f.write_text("import numpy as np\nfrom wireskein.measures import measure\n"
                 "@measure\n"
                 "def swing(w, a):\n    return np.nanmax(a.values) - np.nanmin(a.values)\n")
    cmd = [sys.executable, "-m", "wireskein.measures", str(f)]
    out = subprocess.run(cmd + ["--list"], capture_output=True, text=True, check=True)
    assert out.stdout.split() == ["swing"]
    req = request("swing", ["A0"], [[0.0, 0.01]], {"A0": dict(A, values=[None] + A["values"][1:])})
    out = subprocess.run(cmd, input=json.dumps(req), capture_output=True, text=True, check=True)
    assert json.loads(out.stdout) == {"values": [8.0]}     # null a not a number (nanmax: 1 to 9)
    # a file that does not run: its reason as the answer
    g = tmp_path / "bad.py"
    g.write_text("raise RuntimeError('broken')\n")
    out = subprocess.run([sys.executable, "-m", "wireskein.measures", str(g)], input="{}", capture_output=True,
                         text=True, check=True)
    assert "RuntimeError: broken" in json.loads(out.stdout)["error"]


def test_serving_answers_a_line_each_and_reads_a_changed_file_again(tmp_path):
    import io
    import os

    f = tmp_path / "m.py"
    f.write_text("from wireskein.measures import measure\n"
                 "@measure\n"
                 "def k(w):\n    print('to standard error, not the answers')\n    return 1\n")
    req = json.dumps(request("k", [], [[0, 1]], {}))
    out = io.StringIO()
    measures.serve([str(f)], io.StringIO(req + "\n\n" + "not json\n" + req + "\n"), out)
    lines = out.getvalue().splitlines()
    assert [json.loads(x) for x in lines[::2]] == [{"values": [1.0]}, {"values": [1.0]}]
    assert json.loads(lines[1])["error"].startswith("not a request")

    # the file changed between two requests: read again (its new function, the old one gone)
    def changing():
        yield req + "\n"
        st = os.stat(f)
        f.write_text("from wireskein.measures import measure\n@measure\ndef k2(w):\n    return 2\n")
        os.utime(f, ns=(st.st_atime_ns, st.st_mtime_ns + 10**9))
        yield json.dumps(request("k2", [], [[0, 1]], {})) + "\n"
        yield req + "\n"
        f.write_text("raise RuntimeError('broken')\n")
        os.utime(f, ns=(st.st_atime_ns, st.st_mtime_ns + 2 * 10**9))
        yield req + "\n"

    out = io.StringIO()
    measures.serve([str(f)], changing(), out)
    a = [json.loads(x) for x in out.getvalue().splitlines()]
    assert a[0] == {"values": [1.0]} and a[1] == {"values": [2.0]}
    assert a[2]["error"].startswith("no function k ")
    assert "RuntimeError: broken" in a[3]["error"]


def test_the_program_serving(tmp_path):
    f = tmp_path / "m.py"
    f.write_text("from wireskein.measures import measure\n@measure\ndef n(w):\n    return w.index\n")
    p = subprocess.Popen([sys.executable, "-m", "wireskein.measures", str(f), "--serve"], stdin=subprocess.PIPE,
                         stdout=subprocess.PIPE, text=True)
    try:
        for _ in range(3):
            p.stdin.write(json.dumps(request("n", [], [[0, 1], [1, 2]], {})) + "\n")
            p.stdin.flush()
            assert json.loads(p.stdout.readline()) == {"values": [0.0, 1.0]}
        # its standard input closed: it ends by itself
        p.stdin.close()
        assert p.wait(timeout=30) == 0
    finally:
        p.kill()
        p.wait()
