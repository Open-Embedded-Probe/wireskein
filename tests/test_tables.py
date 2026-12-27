"""Protocol tables written in an app run on its analysis (wireskein.tables, gui-study §18.140): the same messages as
the table in a definitions directory gives `wireskein --definitions DIR analyze`, from the buses' lowest layers only.
The truth is what an OEP probe sent with ESP-IDF's drivers (examples/protocols/*_p4.truth.json), as in
test_protocols.py and test_demo_cmd.py."""

import importlib.util
import io
import json
import subprocess
import sys
from pathlib import Path

import pytest

from wireskein import plugins, tables
from wireskein.decode import analyze_file

EX = Path(__file__).parents[1] / "examples"
LOW = ("bytes", "transfers", "transactions", "frames", "packets")


def request(path, texts):
    """The request an app makes: the tables, and the buses of the analysis ("all" mode) with their lowest layers."""
    doc = analyze_file(path, mode="all")
    (part,) = doc["parts"]
    claims = [{"protocol": c["protocol"], "roles": c["roles"], "params": c.get("params"), "score": c["score"],
               "layers": {k: v for k, v in c["layers"].items() if k in LOW}} for c in part["claims"]]
    num, den = doc["capture"]["tick_hz"]
    return {"format": tables.FORMAT, "tables": [{"path": p, "text": t} for p, t in texts], "tick_hz": num / den,
            "claims": claims}


def text(name):
    return (EX / "protocols" / name).read_text()


def test_a_table_gives_what_the_directory_gives():
    req = request(EX / "protocols/demo_link_p4.wireskein", [("protocols/link.toml", text("demo_link.toml"))])
    got = tables.run(req)
    assert got["tables"] == [{"path": "protocols/link.toml", "name": "examples.demo_link"}]
    mine = [(c["protocol"], u["examples.demo_link"]) for c, u in zip(req["claims"], got["claims"]) if u]
    plugins.add_definitions(EX)
    try:
        doc = analyze_file(EX / "protocols/demo_link_p4.wireskein")
    finally:
        plugins.remove_definitions(EX)
    (c,) = [c for c in doc["parts"][0]["claims"] if c["protocol"] == "uart"]
    want = c["result"]["examples.demo_link"]
    (uart,) = [m for p, m in mine if p == "uart"]
    assert uart["messages"] == want["messages"] and uart["checks_failed"] == 0
    assert uart["checks_passed"] == want["checks_passed"] > 0 and uart["score"] >= 0.3


def test_a_table_on_a_uart_pair_gives_its_exchanges():
    req = request(EX / "protocols/demo_cmd_p4.wireskein", [("protocols/cmd.toml", text("demo_cmd.toml"))])
    got = tables.run(req)
    (r,) = got["relations"]
    assert r["protocol"] == "examples.demo_cmd" and r["user"]
    assert (r["checks_passed"], r["checks_failed"]) == (4, 0), r
    # what the probe sent (the truth's steps, as test_demo_cmd checks the directory's table)
    assert [m["text"] for m in r["messages"]] == ["#1e PING -> OK", "#1f LED 1 -> OK", "!BUTTON 1",
                                                  "#20 READ TEMP -> OK 23.5", "#21 MOTOR 9 -> ERR 3"]


def test_tables_in_error_are_said_and_the_others_run():
    link = text("demo_link.toml")
    req = request(EX / "protocols/demo_link_p4.wireskein", [
        ("protocols/a.toml", link),
        ("protocols/b.toml", link),                                   # its name twice
        ("protocols/c.toml", link.replace('"crc8"', '"crc9"').replace("demo_link", "other")),
        ("protocols/d.toml", "format = "),
    ])
    got = tables.run(req)
    said = got["tables"]
    assert said[0] == {"path": "protocols/a.toml", "name": "examples.demo_link"}
    assert "declared twice" in said[1]["error"]
    assert "check kind 'crc9'" in said[2]["error"]
    assert "error" in said[3]
    assert any(u.get("examples.demo_link") for u in got["claims"])
    assert tables.run({"format": "x"}) == {"error": "not a wireskein-tables/1 request"}


def test_the_directory_protocols_are_not_used_meanwhile():
    plugins.add_definitions(EX)
    try:
        req = request(EX / "protocols/demo_link_p4.wireskein", [])
        got = tables.run(req)
        assert not any(got["claims"]) and got["relations"] == []
        assert "examples.demo_link" in plugins.protocols()            # given back after
    finally:
        plugins.remove_definitions(EX)


def test_serve_answers_a_line_each():
    req = request(EX / "protocols/demo_link_p4.wireskein", [("protocols/link.toml", text("demo_link.toml"))])
    out = io.StringIO()
    tables.serve(io.StringIO(json.dumps(req) + "\n\nnot json\n"), out)
    a, b = [json.loads(x) for x in out.getvalue().splitlines()]
    assert a["tables"][0]["name"] == "examples.demo_link"
    assert b["error"].startswith("JSONDecodeError")


@pytest.mark.skipif(sys.platform == "win32", reason="the module run as a program on its pipes")
def test_the_module_serves_until_its_input_ends():
    req = request(EX / "protocols/demo_link_p4.wireskein", [("protocols/link.toml", text("demo_link.toml"))])
    p = subprocess.run([sys.executable, "-m", "wireskein.tables", "--serve"], input=f"{json.dumps(req)}\n{json.dumps(req)}\n", capture_output=True, text=True, timeout=120)
    lines = p.stdout.splitlines()
    assert p.returncode == 0 and len(lines) == 2
    assert all(json.loads(x)["tables"][0]["name"] == "examples.demo_link" for x in lines)


# ---------------- the Rust core's tables (wireskein-core's declared: both apps run them) against Python's ----------------

HAS_CORE = importlib.util.find_spec("wireskein._core") is not None
rust_only = pytest.mark.skipif(not HAS_CORE, reason="the Rust core (wireskein._core) not built")


def _close(a, b, where="") -> None:
    """Python's answer and Rust's the same: numbers to 1e-9, keys and lists alike."""
    if isinstance(a, float) or isinstance(b, float):
        assert a == pytest.approx(b, abs=1e-9), where
    elif isinstance(a, dict) and isinstance(b, dict):
        assert set(a) == set(b), f"{where}: {sorted(a)} / {sorted(b)}"
        for k in a:
            _close(a[k], b[k], f"{where}.{k}")
    elif isinstance(a, list) and isinstance(b, list):
        assert len(a) == len(b), f"{where}: {len(a)} / {len(b)}"
        for i, (x, y) in enumerate(zip(a, b)):
            _close(x, y, f"{where}[{i}]")
    else:
        assert a == b, f"{where}: {a!r} / {b!r}"


def _both(req: dict) -> tuple[dict, dict]:
    from wireskein import _core
    req = json.loads(json.dumps(req))      # as the app sends it
    py = json.loads(json.dumps(tables.run(req)))
    rs = json.loads(_core.tables_run(json.dumps(req)))
    return py, rs


def _same(req: dict) -> dict:
    """Python's and Rust's answers to a request alike (a table in error said by both, each in its own words)."""
    py, rs = _both(req)
    if "error" in py:
        assert "error" in rs, rs
        return rs
    assert [("error" in t, t.get("name")) for t in py["tables"]] == [("error" in t, t.get("name")) for t in rs["tables"]]
    assert len(py["claims"]) == len(rs["claims"])
    for i, (p, r) in enumerate(zip(py["claims"], rs["claims"])):
        assert set(p) == set(r), i
        for name in p:
            assert ("error" in p[name]) == ("error" in r[name]), (i, name, p[name].get("error"), r[name].get("error"))
            if "error" not in p[name]:
                _close(p[name], r[name], f"claims[{i}].{name}")
    _close(py["relations"], rs["relations"], "relations")
    assert len(rs["scores"]) == len(req.get("claims") or [])
    return rs


@rust_only
@pytest.mark.parametrize("capture,table", [("demo_link_p4.wireskein", "demo_link.toml"),
                                           ("demo_cmd_p4.wireskein", "demo_cmd.toml"),
                                           ("demo_telemetry_p4_can.wireskein", "demo_telemetry.toml"),
                                           ("demo_telemetry_p4_lin.wireskein", "demo_telemetry.toml")])
def test_rusts_tables_give_what_pythons_give(capture, table):
    req = request(EX / "protocols" / capture, [("protocols/t.toml", text(table))])
    rs = _same(req)
    found = [m for u in rs["claims"] for m in u.values()] + rs["relations"]
    assert found and all(f["checks_passed"] > f["checks_failed"] for f in found if f.get("score", 0) >= 0.3)
    # the buses the tables held on raised (a UART pair's both lines, each bus its own; a whole score has no higher)
    assert any(s > c["score"] or s == c["score"] == 1 for s, c in zip(rs["scores"], req["claims"]))


@rust_only
def test_rusts_tables_in_error_as_pythons():
    link = text("demo_link.toml")
    _same(request(EX / "protocols/demo_link_p4.wireskein", [
        ("protocols/a.toml", link),
        ("protocols/b.toml", link),
        ("protocols/c.toml", link.replace('"crc8"', '"crc9"').replace("demo_link", "other")),
        ("protocols/d.toml", "format = "),
        ("protocols/e.toml", link.replace("demo_link", "e1").replace('"spi"', '"usb"')),
        ("protocols/f.toml", link.replace("demo_link", "f1").replace('of = "cmd"', 'of = "nope"')),
        ("protocols/g.toml", link.replace("demo_link", "g1").replace('size = "len"', 'size = "later"')),
    ]))
    _, rs = _both({"format": "x"})
    assert rs == {"error": "not a wireskein-tables/1 request"}


@rust_only
def test_rusts_tables_on_made_buses_as_pythons():
    """Frames on SPI, I2C and a UART with each kind of check, whole frames with a sequence, text formats, lines with
    and without a pair: made here (not a device's output), each run by both."""
    from wireskein import _declared

    def frame(seq, payload, kind):
        body = bytes([len(payload), seq, 1]) + bytes(payload)
        if kind in _declared.CRC:
            width = _declared.CRC[kind][0]
            return b"\xa5" + body + _declared.crc(body, *_declared.CRC[kind]).to_bytes(width // 8, "big")
        return b"\xa5" + body + bytes([_declared._check_value({"kind": kind}, body, {})])

    for kind in [*_declared.CRC, "sum8", "xor8"]:
        width = _declared.CRC[kind][0] // 8 if kind in _declared.CRC else 1
        t = f"""format = "wireskein-protocol/1"
name = "my.k{kind}"
over = ["spi", "i2c", "uart"]
[frame]
fields = [{{ name = "sof", equals = 0xA5 }}, {{ name = "len", max = 8 }}, {{ name = "seq" }}, {{ name = "cmd" }},
          {{ name = "p", size = "len", as = "hex" }},
          {{ name = "c", size = {width}, check = {{ kind = "{kind}", over = ["len", "seq", "cmd", "p"] }} }}]
text = "{{seq:02x}}/{{cmd:#06b}} {{p|none}} {{@addr}} {{line}}"
"""
        bad = frame(3, [9], kind)
        data = frame(1, [1, 2], kind) + b"\x00" + frame(2, [], kind) + bad[:-1] + bytes([bad[-1] ^ 1]) + frame(4, [7], kind)
        req = {"format": tables.FORMAT, "tick_hz": 1e6, "tables": [{"path": "protocols/k.toml", "text": t}], "claims": [
            {"protocol": "spi", "roles": {"clk": "C"}, "score": 0.6, "layers": {"transfers": [
                {"s": 10, "e": 90, "MISO": frame(5, [5], kind).hex(), "MOSI": data.hex()}, {"s": 100, "e": 120, "MOSI": ""}]}},
            {"protocol": "i2c", "roles": {"scl": "A", "sda": "B"}, "score": 0.7, "layers": {"transactions": [
                {"s": 5, "addr": 0x40, "bytes": data.hex()}, {"s": 9, "addr": 0x41, "bytes": ""}]}},
            {"protocol": "uart", "roles": {"data": "D"}, "params": {"baud": 9600}, "score": 0.2,
             "layers": {"bytes": {"hex": data.hex(), "s": list(range(0, 10 * len(data), 10))}}}]}
        rs = _same(req)
        assert rs["claims"][0][f"my.k{kind}"]["checks_passed"] == 4, kind

    tele = text("demo_telemetry.toml")
    frames = []
    for i, seq in enumerate([1, 2, 4, 5, 255, 0]):
        for node in (0x10, 0x20):
            data = bytes([seq, i, node])
            chk = ((node + sum(data)) & 0xFF) ^ 0x5A
            frames.append({"s": 100 * len(frames), "e": 100 * len(frames) + 50, "id": node, "ext": False,
                           "data": (data + bytes([chk if i != 3 else chk ^ 1])).hex()})
    frames.append({"s": 9999, "id": 1, "data": "", "ok": False})
    rs = _same({"format": tables.FORMAT, "tick_hz": 1e6, "tables": [{"path": "protocols/t.toml", "text": tele}],
                "claims": [{"protocol": "can", "roles": {"data": "C"}, "score": 0.5, "layers": {"frames": frames}},
                           {"protocol": "lin", "roles": {"data": "L"}, "score": 0.5,
                            "layers": {"frames": [], "packets": frames[:4]}}]})
    assert any(m.get("level") == "warn" for m in rs["claims"][0]["examples.demo_telemetry"]["messages"])

    cmd = text("demo_cmd.toml")
    sent = [("TX", 0, "#01 PING\r\n"), ("RX", 300, "#01 OK\r\n"), ("TX", 600, "#02 READ A B\r\n"),
            ("RX", 900, "!BUTTON 1\r\n"), ("RX", 1200, "#02 ERR 3\r\n"), ("TX", 1500, "#03 LED 1\r\n"),
            ("TX", 1800, "#04 LED 0\r\n"), ("RX", 2100, "#09 OK\r\n"), ("TX", 2400, "#05 X\r\n"),
            ("RX", 2700, "#05 OK 1 2\r\n")]
    chars = [(pin, s + 10 * k, x) for pin, s, t in sent for k, x in enumerate(t.encode())]

    def uart(pin):
        mine = [(s, x) for p, s, x in chars if p == pin]
        return {"protocol": "uart", "roles": {"data": pin}, "params": {"baud": 1e6, "L": 10}, "score": 0.9,
                "layers": {"bytes": {"hex": bytes(x for _, x in mine).hex(), "s": [s for s, _ in mine]}}}
    for variant in (cmd, cmd.replace('pair = "seq"', ""), cmd.replace('answered = "{command} -> {status}{values}"', "")):
        rs = _same({"format": tables.FORMAT, "tick_hz": 1e6, "tables": [{"path": "protocols/c.toml", "text": variant}],
                    "claims": [uart("TX"), uart("RX")]})
        assert rs["relations"] and rs["relations"][0]["checks_passed"] >= 2
