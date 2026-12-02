"""wireskein.gui_remote: the desktop app's automation API from Python, against a stand-in of the app's server (the
app's own end-to-end test is crates/wireskein-gui/tests/automation.rs)."""

import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from urllib.parse import parse_qs, urlsplit

import pytest

from wireskein import gui_remote
from wireskein.gui_remote import Client, RemoteError, connect

TOKEN = "t" * 64


class _Stand(BaseHTTPRequestHandler):
    """Answers as the app does: the token checked, each request given back as it came."""

    seen: list = []

    def log_message(self, *a):
        pass

    def _answer(self, code: int, body):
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
        n = int(self.headers.get("Content-Length") or 0)
        body = json.loads(self.rfile.read(n)) if n else None
        _Stand.seen.append((self.command, u.path, parse_qs(u.query), body))
        if u.path == "/api/command" and body and body.get("command") == {"OpenPart": 9}:
            return self._answer(422, {"ok": False, "error": "no part 9", "done": []})
        self._answer(200, {"ok": True, "path": u.path})

    do_GET = do_POST = _handle


@pytest.fixture
def app(tmp_path, monkeypatch):
    srv = ThreadingHTTPServer(("127.0.0.1", 0), _Stand)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    f = tmp_path / "gui-remote.json"
    port = srv.server_address[1]
    f.write_text(json.dumps({"app": "wireskein-gui", "api": 1, "url": f"http://127.0.0.1:{port}", "port": port,
                             "token": TOKEN, "pid": 1}))
    monkeypatch.setenv("WIRESKEIN_GUI_REMOTE", str(f))
    _Stand.seen = []
    yield connect()
    srv.shutdown()
    srv.server_close()


def test_connect_reads_the_token_file(app, tmp_path):
    assert gui_remote.token_file() == tmp_path / "gui-remote.json"
    assert app.token == TOKEN and app.url.startswith("http://127.0.0.1:")
    assert app.info() == {"ok": True, "path": "/api/info"}
    with pytest.raises(RemoteError) as e:
        connect(tmp_path / "none.json")
    assert "no token file" in str(e.value)


def test_requests_as_the_api_takes_them(app):
    app.state(tab=1)
    app.rows(2, 1, start="1ms", end="2ms", count=5)
    app.rows(list_id=1)
    app.measure("whole", lines=["clk", "data"])
    app.command({"ShowRange": {"t0": 0, "t1": 1000}})
    app.command("ZoomIn", "ZoomOut")
    app.command({"Analyze": {"hints": {}}}, wait=True, timeout=20)
    app.command("ExportAnalysis", wait=True, save_to="a.json")
    app.tab(rename=1, name="x")
    app.open("rec.wireskein")
    seen = _Stand.seen
    assert seen[0][:3] == ("GET", "/api/state", {"tab": ["1"]})
    assert seen[1][2] == {"first": ["0"], "count": ["5"], "claim": ["2"], "layer": ["1"], "from": ["1ms"],
                          "to": ["2ms"]}
    assert seen[2][2] == {"first": ["0"], "count": ["1000"], "list": ["1"]}
    assert seen[3][2] == {"scope": ["whole"], "lines": ["clk,data"]}
    assert seen[4][3] == {"command": {"ShowRange": {"t0": 0, "t1": 1000}}, "wait": False}
    assert seen[5][3] == {"command": ["ZoomIn", "ZoomOut"], "wait": False}
    assert seen[6][3] == {"command": {"Analyze": {"hints": {}}}, "wait": True, "timeout": 20}
    assert seen[7][3]["save_to"] == "a.json"
    assert seen[8][:2] == ("POST", "/api/tab") and seen[8][3] == {"rename": 1, "name": "x"}
    assert seen[9][3] == {"path": "rec.wireskein", "wait": True}


def test_refusals_raise(app):
    with pytest.raises(RemoteError) as e:
        app.command({"OpenPart": 9})
    assert (e.value.status, e.value.message) == (422, "no part 9")
    bad = Client(app.url, "nope")
    with pytest.raises(RemoteError) as e:
        bad.state()
    assert e.value.status == 401
