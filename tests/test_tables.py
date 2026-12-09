"""Protocol tables written in an app run on its analysis (wireskein.tables, gui-study §18.140): the same messages as
the table in a definitions directory gives `wireskein --definitions DIR analyze`, from the buses' lowest layers only.
The truth is what an OEP probe sent with ESP-IDF's drivers (examples/protocols/*_p4.truth.json), as in
test_protocols.py and test_demo_cmd.py."""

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
