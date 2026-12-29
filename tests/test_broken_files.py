"""Files with something wrong in them: refused in words that name the file, whichever engine reads them, never with a
traceback and never read as if nothing was wrong. (The Rust readers go through many more, made at random:
crates/wireskein-io/tests/broken.rs.)"""
import io
import json
import zipfile

import numpy as np
import pytest

from wireskein import _fileformat as fileformat, capture, cli, decode


def _made(tmp_path):
    p = tmp_path / "c.wireskein"
    bits = fileformat.pack(bytes(i // 7 % 2 for i in range(1000)))
    fileformat.write(p, 1_000_000, [fileformat.Channel("A", bits, 1000), fileformat.Channel("B", bits, 1000),
                                    fileformat.events("E", [3, 10], [1, 0], [1, 1], 1000),
                                    fileformat.analog_raw("V", list(range(100)), 100_000)])
    return p


def _changed(p, head=None, entry=None, drop=None):
    """The file with its header (head(dict)) or an entry (entry(name, bytes) -> bytes) changed, or an entry out."""
    out = io.BytesIO()
    with zipfile.ZipFile(p) as z, zipfile.ZipFile(out, "w") as w:
        for n in z.namelist():
            b = z.read(n)
            if n == "capture.json" and head:
                h = json.loads(b)
                head(h)
                b = json.dumps(h).encode()
            if n != drop:
                w.writestr(n, entry(n, b) if entry else b)
    p.write_bytes(out.getvalue())
    return p


def _channel(k, **new):
    return lambda h: h["parts"][0]["channels"][k].update(new)


WRONG = {
    "its data cut short": dict(entry=lambda n, b: b[:-20] if n.endswith("0.bits") else b),
    "more data than it says": dict(entry=lambda n, b: b + b"\1" if n.endswith("0.bits") else b),
    "an analog line cut short": dict(entry=lambda n, b: b[:-2] if n.endswith(".raw") else b),
    "events cut short": dict(entry=lambda n, b: b[:-1] if n.endswith(".events") else b),
    "a channel's data not there": dict(drop="part/0/ch/1.bits"),
    "a change past the end": dict(head=lambda h: h["parts"][0].update(ticks=8)),
    "no tick rate": dict(head=lambda h: h.update(tick_hz=[0, 1])),
    "a rate over nothing": dict(head=lambda h: h.update(tick_hz=[1_000_000, 0])),
    "its rate a word": dict(head=lambda h: h.update(tick_hz="fast")),
    "longer than time": dict(head=lambda h: h["parts"][0].update(ticks=1 << 60)),
    "a length below 0": dict(head=lambda h: h["parts"][0].update(ticks=-1)),
    "a step of 0": dict(head=_channel(0, step=0)),
    "a phase below 0": dict(head=_channel(0, phase=-5)),
    "two of a name": dict(head=_channel(1, name="A")),
    "started at level 7": dict(head=_channel(2, start_level=7)),
    "an analog rate of 0": dict(head=_channel(3, rate_hz=[0, 1])),
    "channels that are none": dict(head=lambda h: h["parts"][0].update(channels=3)),
    "a part that is none": dict(head=lambda h: h.update(parts=[7])),
}


@pytest.mark.parametrize("wrong", WRONG.values(), ids=WRONG)
def test_a_capture_with_something_wrong(tmp_path, wrong):
    p = _changed(_made(tmp_path), **wrong)
    with pytest.raises(ValueError, match="c.wireskein: "):
        decode._load(p)
    with pytest.raises(ValueError, match="c.wireskein: "):
        capture.read(p).parts[0].view()


def test_what_it_was_made_from_is_read(tmp_path):
    p = _made(tmp_path)
    v = decode._load(_changed(p))
    assert [c.name for c in v.channels] == ["A", "B", "E"] and len(v.analog[0].values) == 100


def test_a_session_with_something_wrong(tmp_path):
    def sr(meta, name="c.sr"):
        p = tmp_path / name
        with zipfile.ZipFile(p, "w") as z:
            z.writestr("version", "2")
            z.writestr("metadata", "[global]\nsigrok version=0.5\n[device 1]\ncapturefile=logic-1\n" + meta)
            z.writestr("logic-1-1", bytes([0, 1, 3, 2, 0]))
        return p
    v = decode._load(sr("total probes=2\nsamplerate=1 MHz\nunitsize=1\nprobe1=50%\nprobe2=50%\n"))
    assert [c.name for c in v.channels] == ["50%", "50% (2)"]          # two probes of a name: each its own
    for meta in ("samplerate=0 Hz\n", "samplerate=fast\n", "samplerate=1 MHz\nunitsize=99\n"):
        with pytest.raises(ValueError, match="c.sr"):
            decode._load(sr(meta))


def test_a_session_without_its_sample_rate(tmp_path, monkeypatch):
    """Said in words by either engine, whether read whole or in pieces, and by convert."""
    p = tmp_path / "c.sr"
    with zipfile.ZipFile(p, "w") as z:
        z.writestr("version", "2")
        z.writestr("metadata", "[global]\nsigrok version=0.5\n[device 1]\ncapturefile=logic-1\ntotal probes=2\n"
                               "unitsize=1\nprobe1=A\nprobe2=B\n")
        z.writestr("logic-1-1", bytes([0, 1, 3, 2, 0]))
    for args in (["analyze", str(p)], ["convert", str(p), str(tmp_path / "o.wireskein")]):
        for engine in ("rust", "none"):
            if engine == "none":
                monkeypatch.setenv("WIRESKEIN_RUST", "none")
            else:
                monkeypatch.delenv("WIRESKEIN_RUST", raising=False)
            monkeypatch.setattr("sys.argv", ["wireskein", *args])
            with pytest.raises(SystemExit) as e:
                cli.main()
            assert "gives no samplerate" in str(e.value), (args, engine)


def test_a_csv_of_analog_lines_each_at_its_own_times(tmp_path):
    """Two channels of a converter taken in turn: a row at every sample of either, each read back at its own."""
    p = tmp_path / "c.csv"
    a = {3 + 10 * k: k * k % 17 / 8 for k in range(40)}
    b = {7 + 10 * k: k * 5 % 11 / 4 for k in range(40)}
    rows, va, vb = ["time_s,tick,A (V),B (V)", "0,0,,"], "", ""     # (and the end, at tick 999)
    for t in sorted({**a, **b}):
        va, vb = a.get(t, va), b.get(t, vb)
        rows.append(f"{t / 1e6:.12f},{t},{va},{vb}")
    p.write_text("\n".join([*rows, f"0.000999,999,{va},{vb}"]) + "\n")
    v = decode._load(p)
    assert v.n_samples == 1000
    va, vb = decode._load(p).analog
    assert [(v.name, v.rate_hz, v.t0_ticks) for v in (va, vb)] == [("A", 100_000, 3), ("B", 100_000, 7)]
    assert list(va.values) == list(a.values()) and list(vb.values) == list(b.values())


def test_a_csv_says_how_long_the_recording_is(tmp_path):
    """The last row is the recording's last tick, whatever changes before it: lines that never move are read back too."""
    p = tmp_path / "quiet.wireskein"
    fileformat.write(p, 1_000_000, [fileformat.Channel("A", fileformat.pack(bytes([1] * 1000)), 1000),
                                    fileformat.Channel("B", fileformat.pack(bytes([0] * 40 + [1] * 960)), 1000)])
    decode._save(tmp_path / "q.csv", decode._load(p))
    assert (tmp_path / "q.csv").read_text().splitlines()[1:] == [
        "0.000000000000,0,1,0", "0.000040000000,40,1,1", "0.000999000000,999,1,1"]
    v = decode._load(tmp_path / "q.csv")
    assert (v.n_samples, v.rate, list(v.channel("B").edges)) == (1000, 1e6, [40])


def test_a_file_that_is_none_says_which(tmp_path):
    """A path mistyped, an empty file and a download cut short are told apart from a file of another kind."""
    made = _made(tmp_path).read_bytes()
    for name, data, why in (("gone.sr", None, "no such file"), ("empty.csv", b"", "an empty file"),
                            ("cut.wireskein", made[:len(made) // 2], "cut short or damaged"),
                            ("words.csv", b"time,TX\n0.1,True\n0.2,False\n0.3,True\n", "a table, but not one of times"),
                            ("clock.csv", b"time,TX\n12:00:01,1\n12:00:02,0\n12:00:03,1\n", "a table, but not one"),
                            ("hello.txt", b"hello\n", "not a WireSkein file, a sigrok session")):
        p = tmp_path / name
        if data is not None:
            p.write_bytes(data)
        for read in (decode._load, capture.read):
            with pytest.raises(ValueError, match=f"{name}: .*{why}"):
                read(p)
    with pytest.raises(ValueError, match="a directory, not a file"):
        capture.read(tmp_path)


def test_any_name_reads_back(tmp_path):
    """Names that a form cannot hold (a space in a VCD, a new line in a .sr) are read back as they were."""
    from wireskein._engine.model import Capture, Channel
    names = ["Channel 0", "Channel_0", "", " a ", "a", "x\ny", "a=b", "$end", "a$end b", "名前", '"q", r', "D+", "bus[3]",
             "bus[7:0]", "bus[3:3]", "C:\\x", "a\u2028b", "\t"]
    cap = Capture(1e6, 20_000, [Channel(n, k % 2, np.array([100 + k, 5000]), 1, 0) for k, n in enumerate(names)],
                  meta={"tick_hz": 1_000_000})
    for ext in ("wireskein", "sr", "vcd", "csv"):
        p = tmp_path / f"c.{ext}"
        decode._save(p, cap)
        got = decode._load(p)
        assert [(c.name, int(c.initial), list(c.edges)) for c in got.channels] == \
            [(c.name, c.initial, list(c.edges)) for c in cap.channels], ext
