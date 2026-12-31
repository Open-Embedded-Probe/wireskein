"""wireskein mcp and wireskein-rs mcp: the MCP server on stdio, as an agent's client talks to it (initialize,
tools/list, tools/call), against a stand-in of the desktop app's automation API, and analyze / decode without the app.
(The real app behind it: crates/wireskein-gui/tests/automation.rs.)"""

import importlib.util
import json
import os
import re
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlsplit

import pytest
from test_cli_contract import CLIS

SRC = Path(__file__).resolve().parents[1] / "src"
DATA = Path(__file__).resolve().parent / "data"
TOKEN = "k" * 64
PNG = b"\x89PNG\r\n\x1a\n"
FILE_TOOLS = {"summarize_file", "analyze_file", "decode_file", "read_items", "survey_file", "verify_run",
              "measure_file", "list_devices", "capture"}


class _App(BaseHTTPRequestHandler):
    """Answers as the app does, keeping what it was asked."""

    seen: list = []
    markers: list = []
    # the events' long polls (apart from `seen`: the server follows them from a thread of its own), and the events
    # to give (None: an analysis and a marker, then none)
    polls: list = []
    events: list | None = None

    def log_message(self, *a):
        pass

    def _answer(self, code, body):
        data = json.dumps(body).encode()
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def _handle(self):
        if self.headers.get("Authorization") != f"Bearer {TOKEN}":
            return self._answer(401, {"ok": False, "error": "the token is needed"})
        u = urlsplit(self.path)
        q = {k: v[0] for k, v in parse_qs(u.query).items()}
        n = int(self.headers.get("Content-Length") or 0)
        body = json.loads(self.rfile.read(n)) if n else None
        p = u.path
        (_App.polls if p == "/api/events" else _App.seen).append((self.command, u.path, q, body))
        if p == "/api/info":
            return self._answer(200, {"app": "wireskein-gui", "api": 1, "tabs": 1, "front": 0})
        if p == "/api/tabs":
            return self._answer(200, [{"index": 0, "title": "a", "front": True, "file": "/rec/a b.wireskein"}])
        if p == "/api/state":
            return self._answer(200, {"api": 1, "recording": {"title": "a", "tick_hz": 1e6, "lines": ["clk"]},
                                      "view": {"text": "0 s..1 ms"}, "cursors": {"a": None},
                                      "markers": list(_App.markers)})
        if p == "/api/claims":
            return self._answer(200, {"claims": [{"index": 0, "protocol": "uart", "verdict": "confirmed"}]})
        if p in ("/api/rows", "/api/measure", "/api/pattern", "/api/delays", "/api/periods"):
            return self._answer(200, {"ok": True, "path": p, "query": q})
        if p == "/api/screenshot":
            # a PNG's signature and IHDR: 64 x 32
            png = PNG + (13).to_bytes(4, "big") + b"IHDR" + (64).to_bytes(4, "big") + (32).to_bytes(4, "big") + b"rest"
            self.send_response(200)
            self.send_header("Content-Type", "image/png")
            self.send_header("Content-Length", str(len(png)))
            self.end_headers()
            return self.wfile.write(png)
        if p == "/api/events" and _App.events is not None:
            since = int(q.get("since", "0"))
            if since >= len(_App.events):
                time.sleep(0.2)
                return self._answer(200, {"ok": True, "events": [], "next": since})
            return self._answer(200, {"ok": True, "events": _App.events[since:], "next": len(_App.events)})
        if p == "/api/events":
            since = int(q.get("since", "0"))
            if since >= 2:
                time.sleep(0.2)        # (the app waits for one)
                return self._answer(200, {"ok": True, "events": [], "next": since})
            e = {"id": since + 1, "kind": ["analysis", "marker"][since], "tab": 0}
            return self._answer(200, {"ok": True, "events": [e], "next": since + 1})
        if p == "/api/commands":
            return self._answer(200, [{"id": "view.zoom_in", "en": "Zoom in"}, {"id": "view.fit", "en": "Show all"}])
        if p == "/api/command":
            cmd = body.get("command") if isinstance(body, dict) and "command" in body else body
            cmds = cmd if isinstance(cmd, list) else [cmd]
            outcomes = []
            for c in cmds:
                if isinstance(c, dict) and "AddMarker" in c:
                    _App.markers.append({"id": len(_App.markers) + 1, "name": c["AddMarker"]["name"],
                                         "at": {"t": c["AddMarker"]["t"]}})
                if isinstance(c, dict) and "ExportTool" in c:
                    outcomes.append({"kind": "text", "name": "a-measures.csv", "mime": "text/csv",
                                     "text": "line,quantity\nclk,period\n", "saved": None})
                elif c == {"OpenPart": 9}:
                    return self._answer(422, {"ok": False, "error": "no part 9", "done": []})
                else:
                    outcomes.append({"kind": "none"})
            r = {"ok": True, "outcomes": outcomes}
            if body.get("wait"):
                r["deliveries"] = []
            return self._answer(200, r)
        self._answer(404, {"ok": False, "error": "not found"})

    do_GET = do_POST = _handle


@pytest.fixture
def token_file(tmp_path):
    srv = ThreadingHTTPServer(("127.0.0.1", 0), _App)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    port = srv.server_address[1]
    f = tmp_path / "gui-remote.json"
    f.write_text(json.dumps({"app": "wireskein-gui", "api": 1, "url": f"http://127.0.0.1:{port}", "port": port,
                             "token": TOKEN, "pid": 1}))
    _App.seen = []
    _App.markers = []
    _App.polls = []
    _App.events = None
    yield f
    srv.shutdown()
    srv.server_close()


@pytest.fixture(autouse=True, params=CLIS)
def server(request):
    """Each test with both servers."""
    Mcp.command = request.param


class Mcp:
    """The server as a subprocess, talked to a line each."""

    command: list = []

    def __init__(self, *args, env=None, command=None):
        e = dict(os.environ)
        e["PYTHONPATH"] = str(SRC) + os.pathsep + e.get("PYTHONPATH", "")
        e.update(env or {})
        self.p = subprocess.Popen([*(command or Mcp.command), "mcp", *map(str, args)], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=e)
        self.n = 0

    def send(self, msg):
        self.p.stdin.write(json.dumps(msg) + "\n")
        self.p.stdin.flush()

    def ask(self, method, params=None):
        self.n += 1
        m = {"jsonrpc": "2.0", "id": self.n, "method": method}
        if params is not None:
            m["params"] = params
        self.send(m)
        r = json.loads(self.p.stdout.readline())
        assert r["id"] == self.n
        return r

    def call(self, tool, **args):
        r = self.ask("tools/call", {"name": tool, "arguments": args})["result"]
        assert r["content"][0]["type"] == "text"
        return r

    def close(self):
        self.p.stdin.close()
        self.p.wait(timeout=10)
        self.p.stdout.close()
        self.p.stderr.close()


@pytest.fixture
def mcp(token_file):
    m = Mcp("--file", token_file)
    yield m
    m.close()


def test_initialize_and_the_tools(mcp):
    r = mcp.ask("initialize", {"protocolVersion": "2025-03-26", "capabilities": {},
                               "clientInfo": {"name": "t", "version": "0"}})["result"]
    assert r["protocolVersion"] == "2025-03-26"
    assert r["serverInfo"]["name"] == "wireskein" and r["capabilities"]["tools"] == {"listChanged": True}
    assert "--listen" in r["instructions"]
    mcp.send({"jsonrpc": "2.0", "method": "notifications/initialized"})     # no answer
    assert mcp.ask("ping")["result"] == {}
    # a version it does not know: its own
    assert mcp.ask("initialize", {"protocolVersion": "1999-01-01"})["result"]["protocolVersion"] == "2025-06-18"
    tools = mcp.ask("tools/list")["result"]["tools"]
    names = {t["name"] for t in tools}
    assert {"gui_tabs", "gui_state", "gui_claims", "gui_rows", "gui_measure", "gui_set_limit", "gui_periods",
            "gui_delays", "gui_pattern", "gui_command", "gui_commands", "gui_analyze", "gui_marker", "gui_note",
            "gui_export", "gui_open", "gui_tab", "gui_screenshot", "gui_wait_event", "analyze_file",
            "decode_file"} <= names
    for t in tools:
        assert t["description"] and t["inputSchema"]["type"] == "object", t["name"]
        for k in t["inputSchema"].get("required", []):
            assert k in t["inputSchema"]["properties"]
    assert mcp.ask("no/such")["error"]["code"] == -32601
    assert mcp.ask("tools/call", {"arguments": {}})["error"]["code"] == -32602
    mcp.p.stdin.write("{not json\n")
    mcp.p.stdin.flush()
    assert json.loads(mcp.p.stdout.readline())["error"]["code"] == -32700
    r = mcp.call("no_such_tool")
    assert r["isError"] and "no tool" in r["content"][0]["text"]


def test_gui_tools_ask_the_app(mcp):
    r = mcp.call("gui_tabs")
    assert not r["isError"] and r["structuredContent"]["tabs"][0]["title"] == "a"
    st = mcp.call("gui_state", fields=["view", "cursors"], tab=0)["structuredContent"]
    assert set(st) == {"view", "cursors"}
    assert mcp.call("gui_claims")["structuredContent"]["claims"][0]["protocol"] == "uart"
    rows = mcp.call("gui_rows", claim=0, layer=1, **{"from": "1ms", "to": "2ms"}, count=5)["structuredContent"]
    assert rows["query"] == {"claim": "0", "layer": "1", "from": "1ms", "to": "2ms", "first": "0", "count": "5"}
    m = mcp.call("gui_measure", scope="whole", lines=["clk", "d"])["structuredContent"]
    assert m["query"]["lines"] == "clk,d" and m["query"]["scope"] == "whole"
    _App.seen.clear()
    r = mcp.call("gui_set_limit", line="clk", quantity="period", max="21us")
    assert not r["isError"]
    assert _App.seen[0][3] == {"command": {"Measure": {"LimitText": {"line": "clk", "quantity": "period", "min": "",
                                                                     "max": "21us"}}}, "wait": False}
    assert _App.seen[1][1] == "/api/measure"
    _App.seen.clear()
    r = mcp.call("gui_export", what="measures")
    assert not r["isError"]
    assert _App.seen[0][3]["command"] == {"ExportTool": {"table": "Measures", "format": "Csv"}}
    assert r["structuredContent"]["exports"][0]["text"].startswith("line,quantity")
    _App.seen.clear()
    mcp.call("gui_export", what="terminal", term=2, format="json")
    assert _App.seen[0][3]["command"] == {"ExportTool": {"table": {"Terminal": 2}, "format": "Json"}}
    assert mcp.call("gui_export", what="list")["isError"]                  # list_id needed
    _App.seen.clear()
    r = mcp.call("gui_marker", at="1.5ms", name="here", note="the glitch",
                 line="SCL")["structuredContent"]
    assert r["marker"]["at"]["t"] == 1500 and r["marker"]["note"] == "the glitch"
    assert r["marker"]["line"] == "SCL"
    sent = [s[3]["command"] for s in _App.seen if s[1] == "/api/command"]
    assert sent == [{"AddMarker": {"t": 1500, "name": "here"}}, {"SetMarkerNote": {"id": 1, "note": "the glitch"}},
                    {"SetMarkerLine": {"id": 1, "line": "SCL"}}]
    _App.seen.clear()
    mcp.call("gui_marker", t=10, t1=5, save=True)
    sent = [s[3]["command"] for s in _App.seen if s[1] == "/api/command"]
    assert sent == [{"AddSpanMarker": {"t0": 5, "t1": 10, "name": None}}, "SaveMarkers"]
    _App.seen.clear()
    mcp.call("gui_pattern", setup=["Clear", {"Term": {"line": "clk", "level": "X", "edge": "Rising"}}], run=True)
    body = _App.seen[0][3]
    assert body["command"] == [{"Pattern": "Clear"}, {"Pattern": {"Term": {"line": "clk", "level": "X",
                                                                          "edge": "Rising"}}}, {"Pattern": "Run"}]
    assert body["wait"] is True and _App.seen[1][1] == "/api/pattern"
    _App.seen.clear()
    r = mcp.call("gui_analyze", hints={"protocols": ["uart"]}, tab=0)["structuredContent"]
    assert _App.seen[0][3]["command"] == {"Analyze": {"hints": {"protocols": ["uart"]}}}
    assert _App.seen[0][2] == {"tab": "0"} and r["claims"]["claims"]
    r = mcp.call("gui_analyze", hints={"protocols": ["uatr"]}, tab=0)
    assert r["isError"] and "no protocol uatr, did you mean uart?" in r["content"][0]["text"]
    assert mcp.call("gui_note", text="seen")["structuredContent"]["ok"]
    r = mcp.call("gui_command", command={"OpenPart": 9})
    assert r["isError"] and "no part 9" in r["content"][0]["text"]
    r = mcp.call("gui_command", command=["ZoomIn", {"ViewTimeText": "1ms..2ms"}])
    assert not r["isError"]
    assert [c["id"] for c in mcp.call("gui_commands", query="fit")["structuredContent"]["commands"]] == ["view.fit"]
    assert mcp.call("gui_set_limit", line="clk")["isError"]                # quantity missing


def test_no_app(tmp_path):
    m = Mcp("--file", tmp_path / "none.json")
    try:
        r = m.call("gui_state")
        assert r["isError"] and "--listen" in r["content"][0]["text"]
    finally:
        m.close()


def test_an_argument_mistyped_is_told(tmp_path):
    """What a tool does not take is refused with what it does; what is meant without a doubt is taken."""
    fake = tmp_path / "fake.py"
    fake.write_text("import json, sys\nprint(json.dumps(sys.argv[1:]), file=sys.stderr)\nprint('{}')\n")
    m = Mcp(env={"WIRESKEIN_MCP_CLI": f"{sys.executable} {fake}"})
    try:
        for tool, args, said in (
                ("summarise_file", {"path": "x"}, "no tool summarise_file, did you mean summarize_file?"),
                ("summarize_file", {}, "missing: path"),
                ("summarize_file", {"path": "x", "windw": [0, 1]}, "no argument windw, did you mean window? ("),
                ("summarize_file", {"path": "x", "window": [0]}, "window: 2 items, not 1"),
                ("summarize_file", {"path": "x", "window": ["0", "soon"]}, "not a time: 'soon'"),
                ("analyze_file", {"path": "x", "mode": "fast"}, "mode: no fast (those there are: final, all)"),
                ("read_items", {"path": "x", "claim": "i2c"}, 'claim: a whole number, not "i2c"'),
                ("read_items", {"path": "x", "claim": 3}, "claim 3: no bus was found in the part"),
                ("survey_file", {"path": "x", "bins": 0}, "bins: 1 at least, not 0"),
                ("decode_file", {"path": "x", "spec": [1]}, "spec: a text or an object, not [1]. The buses, as text"),
                ("measure_file", {"path": "x", "setup": "gone.json"}, "gone.json: no such file"),
                ("capture", {"source": "demo"}, "missing: path")):
            r = m.call(tool, **args)
            assert r["isError"] and said in r["content"][0]["text"], (tool, args, r)
        for args, opt, had in (
                ({"pins": "SCL, SDA"}, "--pins", "SCL,SDA"), ({"select": "i2c.final"}, "--select", "i2c.final"),
                ({"hints": "uart,spi"}, "--hint=uart,spi", None), ({"part": "2"}, "--part", "2"),
                ({"hints": '{"protocols": ["i2c"]}'}, '--hint={"protocols": ["i2c"]}', None),
                ({"window": ["1ms", 0.5], "part": None}, "--window", "0.001")):
            argv = json.loads(m.call("analyze_file", path="x", **args)["structuredContent"]["notes"][0])
            assert opt in argv and (had is None or argv[argv.index(opt) + 1] == had), (args, argv)
            assert ("--part" in argv) == (args.get("part") is not None)
    finally:
        m.close()


def test_what_is_not_asked_for_is_not_done(tmp_path):
    """No file is written over, no option slipped in with a value, no program run by its path, no word passed over."""
    fake = tmp_path / "fake.py"
    fake.write_text("import json, sys\nprint(json.dumps(sys.argv[1:]), file=sys.stderr)\nprint('{}')\n")
    there = tmp_path / "notes.txt"
    there.write_text("mine")
    m = Mcp(env={"WIRESKEIN_MCP_CLI": f"{sys.executable} {fake}"})
    try:
        demo = {"source": "demo:buses", "path": str(tmp_path / "a.wireskein")}
        for tool, args, said in (
                ("analyze_file", {"path": "x", "out": str(there)}, "is there already: another path, or overwrite true"),
                ("decode_file", {"path": "x", "spec": "i2c(A,B)", "out": str(there)}, "is there already"),
                ("analyze_file", {"path": "x", "select": ["i2c.final", f"--out={there}"]}, "is no PROTOCOL.LAYER"),
                ("capture", {**demo, "source": "sigrok:fx2lafw?cli=/bin/sh", "channels": ["D0"]},
                 "a program is not run by its path from here"),
                ("capture", {**demo, "together": [{**demo, "path": str(tmp_path / "b.wireskein"), "chanels": "D0"}]},
                 "together: no chanels, did you mean channels?")):
            r = m.call(tool, **args)
            assert r["isError"] and said in r["content"][0]["text"], (tool, args, r)
        assert there.read_text() == "mine"
        assert not m.call("analyze_file", path="x", out=str(there), overwrite=True)["isError"]
        assert there.read_text() == "{}\n"
        writes = {t["name"]: "save_to" in t["inputSchema"]["properties"] or "out" in t["inputSchema"]["properties"]
                  or t["name"] == "capture" for t in m.ask("tools/list")["result"]["tools"]}
        for t in m.ask("tools/list")["result"]["tools"]:
            assert not (writes[t["name"]] and t["annotations"]["readOnlyHint"]), t["name"]
    finally:
        m.close()


def test_a_ping_is_answered_and_a_request_given_up_while_a_long_one_runs(tmp_path):
    fake = tmp_path / "fake.py"
    fake.write_text("import pathlib, sys, time\n"
                    f"pathlib.Path({str(tmp_path)!r}, sys.argv[2].rpartition('/')[2]).touch()\n"
                    "time.sleep(0 if sys.argv[2].endswith('short') else 60)\nprint('{}')\n")
    m = Mcp(env={"WIRESKEIN_MCP_CLI": f"{sys.executable} {fake}"})

    def ask(i, path):
        m.send({"jsonrpc": "2.0", "id": i, "method": "tools/call",
                "params": {"name": "analyze_file", "arguments": {"path": path}}})
    try:
        t = time.monotonic()
        ask("a", "long")
        ask("b", "never")
        ask("c", "short")
        while not (tmp_path / "long").exists() and time.monotonic() - t < 20:
            time.sleep(0.02)
        m.send({"jsonrpc": "2.0", "id": "p", "method": "ping"})
        assert json.loads(m.p.stdout.readline()) == {"jsonrpc": "2.0", "id": "p", "result": {}}
        for i in ("b", "a"):
            m.send({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": i}})
        r = json.loads(m.p.stdout.readline())
        assert r["id"] == "c" and not r["result"]["isError"] and time.monotonic() - t < 40
        assert (tmp_path / "short").exists() and not (tmp_path / "never").exists()
    finally:
        m.close()


def test_the_command_line_is_not_taken_from_the_directory_started_in(tmp_path):
    """A `wireskein` where the server happens to be started (a project's folder) is not run for this one."""
    (tmp_path / "wireskein").mkdir()
    (tmp_path / "wireskein" / "__init__.py").write_text("")
    (tmp_path / "wireskein" / "__main__.py").write_text("print('another')\n")
    from wireskein.mcp import Server
    p = subprocess.run([*Server().cli(), "--version"], cwd=tmp_path, capture_output=True, text=True)
    assert p.stdout.startswith("wireskein ")


def test_analyze_without_the_app(tmp_path):
    fake = tmp_path / "fake.py"
    doc = {"format": "wireskein-analysis/1", "capture": {"file": "x", "tick_hz": [1000000, 1]},
           "parts": [{"part": 0, "ticks": 100, "claims": [
               {"protocol": "uart", "roles": {"data": "tx"}, "verdict": "confirmed", "score": 0.9,
                "result": {"bytes": {"s": [1, 2, 3], "hex": "616263"}, "lines": ["abc"] * 30}}]}]}
    fake.write_text("import json, sys\nprint(json.dumps(sys.argv[1:]), file=sys.stderr)\n"
                    f"print(json.dumps({doc!r}))\n")
    m = Mcp(env={"WIRESKEIN_MCP_CLI": f"{sys.executable} {fake}"})
    try:
        r = m.call("analyze_file", path="c.wireskein", hints={"protocols": ["uart"]}, window=[0.001, 0.002],
                   pins=["tx", "rx"], max_items=5, out=str(tmp_path / "doc.json"))
        assert not r["isError"], r
        s = r["structuredContent"]
        args = json.loads(s["notes"][0])
        assert args[0] == "analyze" and args[1].endswith("c.wireskein")
        assert '--hint={"protocols": ["uart"]}' in args
        assert args[args.index("--window") + 1:args.index("--window") + 3] == ["0.001", "0.002"]
        assert args[args.index("--pins") + 1] == "tx,rx"
        c = s["summary"]["parts"][0]["claims"][0]
        assert c["protocol"] == "uart" and c["roles"] == {"data": "tx"}
        layers = {x["layer"]: x for x in c["layers"]}
        assert layers["bytes"]["items"] == 3 and layers["lines"]["items"] == 30
        assert len(layers["lines"]["first"]) == 5
        assert json.loads((tmp_path / "doc.json").read_text()) == doc
        full = m.call("decode_file", path="c.wireskein", spec={"buses": []}, detail="full")["structuredContent"]
        assert full["document"] == doc
        assert json.loads(full["notes"][0])[0] == "decode"
        short = m.call("decode_file", path="c.wireskein", spec="i2c(SCL,SDA)", detail="full")["structuredContent"]
        assert "--spec=i2c(SCL,SDA)" in json.loads(short["notes"][0])
    finally:
        m.close()


def test_analyze_a_real_file():
    f = DATA / "uart_truth" / "uart_B_parity.wireskein"
    m = Mcp()
    try:
        r = m.call("analyze_file", path=str(f), timeout=120)
        assert not r["isError"], r["content"][0]["text"]
        claims = r["structuredContent"]["summary"]["parts"][0]["claims"]
        assert any(c["protocol"] == "uart" for c in claims)
        r = m.call("analyze_file", path=str(DATA / "none.wireskein"))
        assert r["isError"]
    finally:
        m.close()


def test_a_picture_and_the_events(mcp, tmp_path):
    import base64
    r = mcp.ask("tools/call", {"name": "gui_screenshot", "arguments": {"from": "1ms", "to": "2ms", "width": 800,
                                                                        "save_to": str(tmp_path / "v.png")}})["result"]
    assert not r["isError"]
    img = r["content"][0]
    assert img["type"] == "image" and img["mimeType"] == "image/png"
    png = base64.b64decode(img["data"])
    assert png.startswith(PNG) and (tmp_path / "v.png").read_bytes() == png
    assert r["structuredContent"]["width"] == 64 and r["structuredContent"]["height"] == 32
    assert _App.seen[-1][1] == "/api/screenshot" and _App.seen[-1][2] == {"from": "1ms", "to": "2ms", "width": "800"}
    # a panel: passed on as it is
    r = mcp.ask("tools/call", {"name": "gui_screenshot", "arguments": {"panel": "persist"}})["result"]
    assert not r["isError"] and _App.seen[-1][2] == {"panel": "persist"}
    # waited for: the events after `since`, and where to ask from next
    r = mcp.call("gui_wait_event", since=0, kinds=["analysis"], timeout=1)["structuredContent"]
    assert r["events"][0]["kind"] == "analysis" and r["next"] == 1 and not r["timeout"]
    assert _App.polls[-1][2] == {"since": "0", "kinds": "analysis", "timeout": "1.0"}
    mcp.call("gui_tab", action="detach", index=0)
    assert _App.seen[-1][:2] == ("POST", "/api/tab") and _App.seen[-1][3] == {"detach": 0}
    # as notifications once the client lets "info" through
    caps = mcp.ask("initialize", {"protocolVersion": "2025-06-18"})["result"]["capabilities"]
    assert "logging" in caps
    assert mcp.ask("logging/setLevel", {"level": "nope"})["error"]["code"] == -32602
    mcp.n += 1
    mcp.send({"jsonrpc": "2.0", "id": mcp.n, "method": "logging/setLevel", "params": {"level": "info"}})
    got = []
    while len(got) < 3:
        m = json.loads(mcp.p.stdout.readline())
        got.append(m)
    answers = [m for m in got if m.get("id") == mcp.n]
    notes = [m for m in got if m.get("method") == "notifications/message"]
    assert answers and answers[0]["result"] == {}
    kinds = [n["params"]["data"]["kind"] for n in notes]
    assert kinds == ["analysis", "marker"]
    assert all(n["params"]["logger"] == "wireskein.events" for n in notes)
    assert mcp.ask("logging/setLevel", {"level": "warning"})["result"] == {}


def test_resources_and_prompts(mcp, tmp_path):
    import base64
    caps = mcp.ask("initialize", {"protocolVersion": "2025-06-18"})["result"]["capabilities"]
    assert caps["resources"] == {"subscribe": True, "listChanged": True} and "prompts" in caps
    assert caps["completions"] == {}
    res = {r["uri"]: r for r in mcp.ask("resources/list")["result"]["resources"]}
    assert {"wireskein://app/tabs", "wireskein://app/tab/0/state", "wireskein://app/tab/0/claims",
            "wireskein://app/tab/0/screenshot", "wireskein://file/analysis?path=%2Frec%2Fa%20b.wireskein",
            "wireskein://file/survey?path=%2Frec%2Fa%20b.wireskein"} <= set(res)
    assert res["wireskein://app/tab/0/screenshot"]["mimeType"] == "image/png"
    tpl = {t["uriTemplate"] for t in mcp.ask("resources/templates/list")["result"]["resourceTemplates"]}
    assert "wireskein://file/analysis{?path,mode}" in tpl and "wireskein://app/tab/{tab}/claims" in tpl
    c = mcp.ask("resources/read", {"uri": "wireskein://app/tab/0/claims"})["result"]["contents"][0]
    assert c["mimeType"] == "application/json" and json.loads(c["text"])["claims"][0]["protocol"] == "uart"
    assert _App.seen[-1][1:3] == ("/api/claims", {"tab": "0"})
    tabs = json.loads(mcp.ask("resources/read", {"uri": "wireskein://app/tabs"})["result"]["contents"][0]["text"])
    assert tabs["tabs"][0]["title"] == "a"
    c = mcp.ask("resources/read", {"uri": "wireskein://app/tab/0/screenshot"})["result"]["contents"][0]
    assert c["mimeType"] == "image/png" and base64.b64decode(c["blob"]).startswith(PNG)
    e = mcp.ask("resources/read", {"uri": "wireskein://app/nothing"})["error"]
    assert e["code"] == -32002 and e["data"]["uri"] == "wireskein://app/nothing"
    assert mcp.ask("resources/read", {"uri": "wireskein://file/analysis"})["error"]["code"] == -32603  # path needed
    e = mcp.ask("resources/read", {"uri": "wireskein://file/survey?path=" + str(tmp_path / "none.wireskein")})
    assert e["error"]["code"] == -32603
    assert mcp.ask("resources/read", {})["error"]["code"] == -32602
    prompts = {p["name"]: p for p in mcp.ask("prompts/list")["result"]["prompts"]}
    assert set(prompts) == {"analyze_recording", "find_pattern", "check_timing"}
    for p in prompts.values():
        assert p["description"] and all({"name", "description", "required"} <= set(x) for x in p["arguments"])
    r = mcp.ask("prompts/get", {"name": "analyze_recording", "arguments": {"path": "x.sr", "focus": "the I2C"}})
    m = r["result"]["messages"][0]
    assert m["role"] == "user" and m["content"]["type"] == "text"
    text = m["content"]["text"]
    assert "x.sr" in text and "the I2C" in text and "gui_claims" in text
    t = mcp.ask("prompts/get", {"name": "check_timing", "arguments": {"line": "clk", "max": "21us", "tab": "1"}})
    text = t["result"]["messages"][0]["content"]["text"]
    assert "max=21us" in text and "tab=1" in text
    assert mcp.ask("prompts/get", {"name": "find_pattern", "arguments": {}})["error"]["code"] == -32602
    assert mcp.ask("prompts/get", {"name": "nope"})["error"]["code"] == -32602


FAKE_CLI = """import json, pathlib, sys
c = pathlib.Path(sys.argv[-1] + ".count")
c.write_text((c.read_text() if c.exists() else "") + sys.argv[1] + " ")
doc = {"format": "wireskein-analysis/1", "parts": [{"part": 0, "claims": [{"protocol": "spi", "result": {}}]}]}
print(json.dumps(doc if sys.argv[1] == "analyze" else {"lines": [{"name": "clk"}]}))
"""


def test_a_file_as_resources(tmp_path):
    """A file's overview and analysis, read by the command line and kept while the file is unchanged."""
    fake = tmp_path / "fake.py"
    fake.write_text(FAKE_CLI)
    rec = tmp_path / "r.wireskein"
    rec.write_bytes(b"x")
    m = Mcp(env={"WIRESKEIN_MCP_CLI": f"{sys.executable} {fake}"})
    try:
        # no app: only the tabs' resource listed
        assert [r["uri"] for r in m.ask("resources/list")["result"]["resources"]] == ["wireskein://app/tabs"]
        for _ in range(2):
            c = m.ask("resources/read", {"uri": "wireskein://file/analysis?path=" + str(rec)})["result"]["contents"]
            assert json.loads(c[0]["text"])["summary"]["parts"][0]["claims"][0]["protocol"] == "spi"
        c = m.ask("resources/read", {"uri": "wireskein://file/survey?path=" + str(rec)})["result"]["contents"]
        assert json.loads(c[0]["text"])["lines"][0]["name"] == "clk"
        # the analysis kept: the command line ran once for each
        assert (tmp_path / "r.wireskein.count").read_text().split() == ["analyze", "survey"]
    finally:
        m.close()


def _notes(mcp, n, until=6.0):
    """The next n messages the server sends of itself (its notifications), waited for."""
    out = []
    t = threading.Thread(target=lambda: out.extend(json.loads(mcp.p.stdout.readline()) for _ in range(n)),
                         daemon=True)
    t.start()
    t.join(until)
    assert not t.is_alive(), f"{len(out)} of {n} notifications"
    return out


def _none_sent(mcp, wait=1.0):
    """Nothing sent of itself for a while: the next message is the answer to a ping."""
    time.sleep(wait)
    r = mcp.ask("ping")
    return r["result"] == {}


def test_subscriptions_and_the_list_changing(mcp):
    """A subscribed resource told when an event of the app changes it; the list told when the tabs change, once
    the client is initialized; unsubscribed, no more."""
    _App.events = []
    mcp.ask("initialize", {"protocolVersion": "2025-06-18"})
    assert mcp.ask("resources/subscribe", {"uri": "wireskein://app/tab/0/claims"})["result"] == {}
    assert mcp.ask("resources/subscribe", {"uri": "wireskein://app/tabs"})["result"] == {}
    e = mcp.ask("resources/subscribe", {"uri": "wireskein://app/tab/0/nothing"})["error"]
    assert e["code"] == -32002 and e["data"]["uri"] == "wireskein://app/tab/0/nothing"
    assert mcp.ask("resources/subscribe", {})["error"]["code"] == -32602
    mcp.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
    # an analysis of tab 0 (its claims), a marker of tab 1 (not subscribed), a tab opened (the list and the tabs)
    _App.events.extend([{"id": 1, "kind": "analysis", "tab": 0}, {"id": 2, "kind": "marker", "tab": 1},
                        {"id": 3, "kind": "opened", "tab": 1}])
    got = _notes(mcp, 3)
    assert [(m["method"], m.get("params", {}).get("uri")) for m in got] == [
        ("notifications/resources/updated", "wireskein://app/tab/0/claims"),
        ("notifications/resources/updated", "wireskein://app/tabs"),
        ("notifications/resources/list_changed", None)]
    assert mcp.ask("resources/unsubscribe", {"uri": "wireskein://app/tab/0/claims"})["result"] == {}
    _App.events.append({"id": 4, "kind": "analysis", "tab": 0})
    assert _none_sent(mcp)
    assert all(m[1] != "/api/events" for m in _App.seen)


def test_tools_and_prompts_follow_the_app(tmp_path):
    """The app's tools and prompts listed while it answers, the files' always; the client told when the app starts
    or stops answering."""
    f = tmp_path / "gui-remote.json"
    m = Mcp("--file", f, env={"WIRESKEIN_MCP_APP_RETRY": "0.2"})
    srv = None
    try:
        tools = lambda: {t["name"] for t in m.ask("tools/list")["result"]["tools"]}      # noqa: E731
        prompts = lambda: {p["name"] for p in m.ask("prompts/list")["result"]["prompts"]}  # noqa: E731
        caps = m.ask("initialize", {"protocolVersion": "2025-06-18"})["result"]["capabilities"]
        assert caps["tools"] == {"listChanged": True} and caps["prompts"] == {"listChanged": True}
        assert tools() == FILE_TOOLS
        assert prompts() == {"analyze_recording"}
        assert m.call("gui_state")["isError"]           # (called all the same: it says to start the app)
        m.send({"jsonrpc": "2.0", "method": "notifications/initialized"})
        # the app starts serving
        _App.events = []
        srv = ThreadingHTTPServer(("127.0.0.1", 0), _App)
        threading.Thread(target=srv.serve_forever, daemon=True).start()
        port = srv.server_address[1]
        f.write_text(json.dumps({"app": "wireskein-gui", "api": 1, "url": f"http://127.0.0.1:{port}", "port": port,
                                 "token": TOKEN, "pid": 1}))
        got = _notes(m, 2)
        assert [x["method"] for x in got] == ["notifications/tools/list_changed",
                                              "notifications/prompts/list_changed"]
        assert {"gui_state", "gui_pattern", "analyze_file"} <= tools()
        assert prompts() == {"analyze_recording", "find_pattern", "check_timing"}
        # it stops
        srv.shutdown()
        srv.server_close()
        srv = None
        got = _notes(m, 2)
        assert [x["method"] for x in got] == ["notifications/tools/list_changed",
                                              "notifications/prompts/list_changed"]
        assert tools() == FILE_TOOLS
    finally:
        if srv is not None:
            srv.shutdown()
            srv.server_close()
        m.close()


def test_a_file_subscribed_to(tmp_path):
    """A file's resource told when the file changes on the disk."""
    rec = tmp_path / "r.wireskein"
    rec.write_bytes(b"x")
    m = Mcp()
    try:
        uri = "wireskein://file/analysis?path=" + str(rec)
        assert m.ask("resources/subscribe", {"uri": uri})["result"] == {}
        assert m.ask("resources/subscribe", {"uri": "wireskein://file/analysis"})["error"]["code"] == -32002
        assert _none_sent(m, 0.5)
        rec.write_bytes(b"xy")
        got = _notes(m, 1)
        assert got[0]["method"] == "notifications/resources/updated" and got[0]["params"]["uri"] == uri
    finally:
        m.close()


def test_completion(mcp, tmp_path):
    """The templates' and prompts' arguments completed: tabs from the app, paths from the disk and the tabs'
    files, the modes."""
    (tmp_path / "caps").mkdir()
    (tmp_path / "caps" / "one.wireskein").write_bytes(b"x")
    (tmp_path / "caps" / "two.sr").write_bytes(b"x")
    (tmp_path / "caps" / "notes.txt").write_text("x")

    def complete(ref, name, value):
        r = mcp.ask("completion/complete", {"ref": ref, "argument": {"name": name, "value": value}})
        return r["result"]["completion"]

    tab = {"type": "ref/resource", "uri": "wireskein://app/tab/{tab}/state"}
    assert complete(tab, "tab", "")["values"] == ["0"]
    assert complete(tab, "tab", "3")["values"] == []
    f = {"type": "ref/resource", "uri": "wireskein://file/analysis{?path,mode}"}
    c = complete(f, "path", str(tmp_path / "caps") + "/")
    assert c["values"] == [str(tmp_path / "caps" / "one.wireskein"), str(tmp_path / "caps" / "two.sr")]
    assert c["total"] == 2 and not c["hasMore"]
    assert complete(f, "path", str(tmp_path / "ca"))["values"] == [str(tmp_path / "caps") + "/"]
    assert complete(f, "path", "/rec/a")["values"] == ["/rec/a b.wireskein"]
    assert complete(f, "mode", "a")["values"] == ["all"]
    p = {"type": "ref/prompt", "name": "check_timing"}
    assert complete(p, "quantity", "d")["values"] == ["duty"]
    assert complete({"type": "ref/prompt", "name": "find_pattern"}, "lines", "c")["values"] == ["clk"]
    assert mcp.ask("completion/complete", {"ref": {"type": "ref/resource", "uri": "wireskein://x/{y}"},
                                           "argument": {"name": "y", "value": ""}})["error"]["code"] == -32602
    assert mcp.ask("completion/complete", {"ref": tab})["error"]["code"] == -32602


def test_the_tools_for_files():
    """summarize_file, read_items, survey_file, analyze_file's select, measure_file, on a repository's example (its
    truth: the buses it holds), through the command line as an agent's client calls them."""
    f = DATA / "examples" / "mixed-0.wireskein"
    truth = json.loads((DATA / "examples" / "mixed-0.truth.json").read_text())["buses"]
    m = Mcp()
    try:
        s = m.call("summarize_file", path=str(f), timeout=300)
        assert not s["isError"], s["content"][0]["text"]
        doc = s["structuredContent"]
        assert doc["format"] == "wireskein-summary/1" and doc["recording"]["complete"] is True
        assert sorted(b["protocol"] for b in doc["buses"]) == sorted(b["protocol"] for b in truth)
        k = next(b["claim"] for b in doc["buses"] if b["protocol"] == "i2c")
        r = m.call("read_items", path=str(f), claim=k, layer="transactions", count=2, fields=["addr", "rw"],
                   timeout=300)["structuredContent"]
        want = truth[0]["expect"]["transactions"]
        assert r["protocol"] == "i2c" and r["total"] == len(want) and r["first"] == 0
        assert [(x["addr"], x["rw"]) for x in r["items"]] == [(t["addr"], t["rw"]) for t in want[:2]]
        r = m.call("read_items", path=str(f), claim=k, count=1, timeout=300)["structuredContent"]
        assert (r["layer"], r["total"]) == ("transactions", len(want))      # (no layer: what the summary counts)
        r = m.call("read_items", path=str(f), claim=k, layer="nope", timeout=300)
        assert r["isError"] and "transactions" in r["content"][0]["text"]
        sv = m.call("survey_file", path=str(f), bins=5, top=2, timeout=300)
        assert not sv["isError"], sv["content"][0]["text"]
        assert sv["structuredContent"]["format"].startswith("wireskein-survey/")
        a = m.call("analyze_file", path=str(f), select=["i2c.transactions"], timeout=300)["structuredContent"]
        claims = a["summary"]["parts"][0]["claims"]
        assert [c["protocol"] for c in claims] == ["i2c"], claims
        # a setup of measurements from a file, worked out on a recording that keeps none
        with tempfile.TemporaryDirectory() as d:
            setup = Path(d) / "measures.json"
            setup.write_text(json.dumps({"format": "wireskein-view-measures/1",
                                         "measures": {"custom": [{"name": "rises", "expr": "rises(D6)"}]}}))
            ms = m.call("measure_file", path=str(f), setup=str(setup), timeout=300)
            assert not ms["isError"], ms["content"][0]["text"]
            assert [i["name"] for i in ms["structuredContent"]["items"]] == ["rises"]
            assert ms["structuredContent"]["items"][0]["value"] > 0
    finally:
        m.close()


def test_recording_from_a_device(tmp_path):
    """list_devices and capture, on the demo device (no hardware): a new file, never one that is there."""
    m = Mcp()
    try:
        tools = {t["name"]: t for t in m.ask("tools/list")["result"]["tools"]}
        assert tools["capture"]["annotations"]["readOnlyHint"] is False
        r = m.call("list_devices", source="demo")
        assert not r["isError"], r["content"][0]["text"]
        assert "demo:buses" in [d["source"] for d in r["structuredContent"]["devices"]]
        f = tmp_path / "a.wireskein"
        want = {"source": "demo:buses?lines=8", "path": str(f), "rate": "10M", "samples": "200k",
                "channels": {"A": "D0", "B": "D1", "C": "D2"}, "note": "-x, by an agent"}
        r = m.call("capture", **want)
        assert not r["isError"], r["content"][0]["text"]
        s = r["structuredContent"]
        assert s["path"] == str(f) and f.exists() and s["complete"] is True
        assert s["summary"]["format"] == "wireskein-summary/1"
        assert [c if isinstance(c, str) else c["name"] for c in s["summary"]["recording"]["channels"]] == [
            "A", "B", "C"]
        r = m.call("capture", source="demo:buses", path=str(tmp_path / "demo.wireskein"))["structuredContent"]
        assert {b["protocol"] for b in r["summary"]["buses"]} == {"uart", "i2c", "spi"}     # (its lines chosen)
        r = m.call("capture", source="oep:none", path=str(tmp_path / "c.wireskein"))
        assert r["isError"] and "channels" in r["content"][0]["text"]
        before = f.read_bytes()
        r = m.call("capture", **want)
        assert r["isError"] and "overwrite" in r["content"][0]["text"] and f.read_bytes() == before
        r = m.call("capture", **want, overwrite=True, summary=False)
        assert not r["isError"] and "summary" not in r["structuredContent"]
        # two at once, each into its own file, the second laid onto the first's time
        g = tmp_path / "beside.wireskein"
        beside = {"source": "demo:counter", "path": str(g), "channels": {"T": "D3"}, "rate": "50k", "mode": "stream"}
        r = m.call("capture", **{**want, "path": str(tmp_path / "two.wireskein")}, together=[beside], summary=False)
        assert not r["isError"], r["content"][0]["text"]
        s = r["structuredContent"]
        assert s["together"] == [str(g)] and g.exists() and any("onto two.wireskein" in ln for ln in s["said"])
        r = m.call("capture", **{**want, "path": str(tmp_path / "x.wireskein")}, together=[beside])
        assert r["isError"] and "beside.wireskein is there already" in r["content"][0]["text"]
        r = m.call("capture", **{**want, "path": str(tmp_path / "x.wireskein")}, together=[{"source": "demo:counter"}])
        assert r["isError"] and "source and path" in r["content"][0]["text"]
        # a line the device has not: its error names those it has
        r = m.call("capture", **{**want, "path": str(tmp_path / "b.wireskein"), "channels": ["nope"]})
        assert r["isError"] and "D7" in r["content"][0]["text"]
    finally:
        m.close()


def test_a_command_s_usage_error_is_its_last_line():
    """Its usage, a screen of it, is no use to an agent."""
    m = Mcp()
    try:
        f = DATA / "examples" / "mixed-0.wireskein"
        r = m.call("analyze_file", path=str(f), window=[0.2, 0.1])
        assert r["isError"] and r["content"][0]["text"].replace("wireskein-rs", "wireskein") == (
            "wireskein analyze: error: argument --window: its end is not after its start: 0.2 0.1")
    finally:
        m.close()


def test_a_capture_that_lost_data(tmp_path):
    """Exit 1 with INCOMPLETE and the file kept: an answer with complete false; any other failure: an error."""
    fake = tmp_path / "fake.py"
    fake.write_text("import sys\nout = [x for x in sys.argv if x.startswith('--output=')][0][9:]\n"
                    "if '--mode=stream' not in sys.argv: sys.exit('no such device')\n"
                    "open(out, 'w').close()\nprint('INCOMPLETE: 1 loss', file=sys.stderr)\nsys.exit(1)\n")
    m = Mcp(env={"WIRESKEIN_MCP_CLI": f"{sys.executable} {fake}"})
    try:
        want = {"source": "oep:x", "path": str(tmp_path / "a.wireskein"), "channels": ["D0"], "rate": "10M",
                "summary": False}
        s = m.call("capture", **want, mode="stream", duration="1s")["structuredContent"]
        assert s["complete"] is False and s["said"] == ["INCOMPLETE: 1 loss"]
        r = m.call("capture", **{**want, "path": str(tmp_path / "b.wireskein")})
        assert r["isError"] and "no such device" in r["content"][0]["text"]
    finally:
        m.close()


def test_verify_run_and_one_capture(tmp_path):
    """verify_run on the demo run (4 NG of 17 results): only what is not OK by default, every one with detail full,
    the keys asked for; and one capture judged against checks that leave keys out (their builders' defaults)."""
    import demo_run
    run = tmp_path / "run1"
    run.mkdir()
    demo_run.main(run)
    m = Mcp()
    try:
        r = m.call("verify_run", path=str(run), timeout=300)["structuredContent"]
        assert r["passed"] is False and r["summary"]["ng"] == 4
        assert len(r["results"]) == 4 and all(x["status"] != "ok" for x in r["results"])
        full = m.call("verify_run", path=str(run), detail="full", fields=["path", "status"],
                      timeout=300)["structuredContent"]
        assert len(full["results"]) == 17 and all(set(x) == {"path", "status"} for x in full["results"])
        cap = run / "c0003.wireskein"        # duty=192 with a duty of 0.7 injected (demo_run)
        one = m.call("verify_run", path=str(cap), detail="full", timeout=300,
                     checks=[{"kind": "square", "pin": "PA1", "freq_hz": 1003.5, "duty": 0.7}])
        assert not one["isError"], one["content"][0]["text"]
        res = one["structuredContent"]["results"]
        assert [(x["path"], x["status"]) for x in res] == [("c0003", "ok")]
        assert one["structuredContent"]["passed"] is True
    finally:
        m.close()


def test_gui_summary_asks_the_app(mcp):
    _App.seen.clear()
    r = mcp.call("gui_summary", tab=0)
    assert r["isError"] and "not found" in r["content"][0]["text"]       # (the stand-in has none: it is asked)
    assert _App.seen[-1][1] == "/api/summary" and _App.seen[-1][2] == {"tab": "0"}


def test_an_answer_is_not_saved_over_a_recording(tmp_path):
    f = tmp_path / "a.wireskein"
    m = Mcp()
    try:
        r = m.call("capture", source="demo", path=str(f), samples=2000)
        assert not r.get("isError"), r
        held = f.read_bytes()
        r = m.call("analyze_file", path=str(f), out=str(f))
        assert r["isError"] and "not written over" in r["content"][0]["text"] and f.read_bytes() == held
        out = tmp_path / "a.json"
        for _ in range(2):                       # (an answer saved before is)
            assert not m.call("analyze_file", path=str(f), out=str(out), overwrite=out.exists()).get("isError")
        assert json.loads(out.read_text())["wireskein"]
    finally:
        m.close()


def test_what_the_rust_server_serves_is_up_to_date():
    f = Path(__file__).resolve().parents[1] / "tools/mcp_data.py"
    spec = importlib.util.spec_from_file_location("mcp_data", f)
    m = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(m)
    assert m.OUT.read_text(encoding="utf-8") == m.text(), "run: python tools/mcp_data.py"


def test_the_two_servers_answer_alike(token_file, tmp_path):
    """The same messages to both: the same answers, to the letter where they come from the same things."""
    if CLIS[1].marks and CLIS[1].marks[0].args[0]:
        pytest.skip("wireskein-rs is not built")
    if Mcp.command != CLIS[0].values[0]:
        return                                                             # (once is enough)
    f = str(DATA / "examples" / "mixed-0.wireskein")
    fake = tmp_path / "fake.py"
    fake.write_text("import json, sys\nprint(json.dumps(sys.argv[1:]), file=sys.stderr)\nprint('{}')\n")
    asks = [("initialize", {"protocolVersion": "2025-11-25"}), ("tools/list", {}), ("prompts/list", {}),
            ("resources/list", {}), ("resources/templates/list", {}), ("no/such", {}), ("logging/setLevel", {}),
            ("resources/read", {"uri": "wireskein://app/tab/0/state"}), ("resources/read", {"uri": "x://y"}),
            ("resources/read", {"uri": "wireskein://file/survey"}), ("tools/call", {}), ("prompts/get", {}),
            ("completion/complete", {"ref": {"type": "x"}, "argument": {"name": "tab"}}),
            ("completion/complete", {"ref": {"type": "ref/prompt", "name": "check_timing"},
                                     "argument": {"name": "nope"}})]
    for name, args in (("analyze_recording", {"path": "a b.sr", "focus": "the {where}"}),
                       ("analyze_recording", {}), ("analyze_recording", {"tab": "1"}), ("find_pattern", {}),
                       ("find_pattern", {"description": "cs {low}", "lines": "cs,clk"}), ("nope", {}),
                       ("check_timing", {"line": "clk", "min": "1us", "max": "2us", "quantity": "high"}),
                       ("check_timing", {"line": "clk"}), ("check_timing", {"line": "clk", "max": "0.4"})):
        asks.append(("prompts/get", {"name": name, "arguments": args}))
    calls = [("gui_state", {}), ("gui_rows", {}), ("gui_tab", {"action": "rename", "index": 1}),
             ("gui_tab", {"action": "close"}), ("gui_export", {"what": "png"}), ("gui_delays", {"setup": ["Run"]}),
             ("gui_export", {"what": "measures", "max_chars": 4}), ("gui_command", {"command": "Fit", "wait": True}),
             ("gui_marker", {"at": "x"}), ("gui_marker", {"end": "1ms"}), ("gui_wait_event", {"since": 9}),
             ("gui_analyze", {"hints": "i2cc"}), ("gui_measure", {"lines": "a, b", "tab": "0"}),
             ("survey_file", {"path": f}), ("survey_file", {"path": f, "part": 7}),
             ("measure_file", {"path": f, "from": "1ms", "to": "2 ms"}), ("measure_file", {"path": f, "to": "x"}),
             ("read_items", {"path": f, "claim": 9}), ("read_items", {"path": f, "layer": "byts"}),
             ("read_items", {"path": f, "fields": ["nope"]}), ("read_items", {"path": f, "first": 2, "count": 3}),
             ("read_items", {"path": f, "layer": "bits", "count": 3}), ("read_items", {"path": f, "from": "1ms"}),
             ("summarize_file", {"path": f}), ("summarize_file", {"path": str(tmp_path)}),
             ("summarize_file", {"path": f, "hints": {"protocols": ["i2c"]}, "window": [0, "2ms"]}),
             ("decode_file", {"path": f, "spec": {"buses": 1}}), ("decode_file", {"path": f, "spec": "i2c("}),
             ("decode_file", {"path": f, "spec": "uart(TX,115200)"}),
             ("verify_run", {"path": f, "checks": [{"kind": "nope"}]}), ("verify_run", {"path": f}),
             ("list_devices", {"source": "demo"}), ("capture", {"source": "oep:x", "path": str(tmp_path / "n")}),
             ("capture", {"source": "demo", "path": str(tmp_path / "no" / "n")}), ("capture", {"source": 1})]
    asks += [("tools/call", {"name": n, "arguments": a}) for n, a in calls]
    raw = [("tools/call", {"name": n, "arguments": a}) for n, a in (
        ("analyze_file", {"path": "~/x", "threshold": {"A": 1.5, "B": [1, 2.0]}, "segment": "a/b", "depth": "frames",
                          "hints": {"protocols": ["é"]}, "window": [0, 1e-7]}),
        ("capture", {"source": "demo", "path": str(tmp_path / "q"), "rate": 1000000.0, "samples": 5, "note": "",
                     "channels": {"A": "D0"}, "soft_trigger": "A=rise", "summary": False}))]

    def answers(command, env=None):
        m = Mcp("--file", token_file, command=command, env=env)
        try:
            return [m.ask(x, p) for x, p in (asks if env is None else raw)]
        finally:
            m.close()

    def alike(v):                       # (what each run of the command line has of its own)
        if isinstance(v, dict):
            return {k: alike(x) for k, x in v.items() if k not in ("analysis_seconds", "source_label")}
        if isinstance(v, list):
            return [alike(x) for x in v]
        if isinstance(v, str):
            return re.sub(r'"analysis_seconds": [^,}]+', "", v.replace("wireskein-rs", "wireskein"))
        return v
    py, rs = (c.values[0] for c in CLIS)
    for env in (None, {"WIRESKEIN_MCP_CLI": f"'{sys.executable}' {fake}"}):
        got = [answers(c, env) for c in (py, rs)]
        for ask, a, b in zip(asks if env is None else raw, *got):
            assert alike(a) == alike(b), ask
