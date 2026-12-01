"""`wireskein gui`: the web app (web/, built into web/dist) on a local web server.

    wireskein gui capture.wireskein    # opens the browser on that recording (.wireskein, .sr or .vcd)
    wireskein gui runs/run1/           # a run's directory: its first capture (the web app does not open runs)
    wireskein gui runs/                # another directory: a page listing the recordings below it

The server listens on 127.0.0.1 only (a remote bench: `ssh -L PORT:127.0.0.1:PORT bench` and open the printed
URL). Every start makes a token; the URL printed carries it once, the browser keeps it as a cookie, and requests
without it, or with a Host other than the local one, are refused - another web page cannot read local files
through it. It serves only the web app and the WireSkein, .sr and VCD files below the directory given (told apart
by their content, not their names); the app reads all three itself. A recording opens as the app's `?file=URL`.

The web app comes with the wheel (src/wireskein/web: web/dist as the Build workflow's `web` job built it). In a
source checkout, `sh web/build.sh` builds web/dist, which is served when the package has none;
WIRESKEIN_WEB_DIR points at another build.
"""

from __future__ import annotations

import html
import json
import mimetypes
import os
import secrets
import shutil
import sys
import threading
import urllib.parse
import webbrowser
from http.cookies import SimpleCookie
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from . import __version__, formats

COOKIE = "wireskein_token"
LOCAL = {"127.0.0.1", "localhost", "::1"}
# the page cross-origin isolated, as web/vite.config.ts and web/tools/serve.mjs serve it (precise timers, memory
# measuring; SharedArrayBuffer if the wasm ever runs threads)
ISOLATE = {"Cross-Origin-Opener-Policy": "same-origin", "Cross-Origin-Embedder-Policy": "require-corp",
           "Cross-Origin-Resource-Policy": "same-origin"}
TYPES = {".html": "text/html; charset=utf-8", ".js": "text/javascript; charset=utf-8",
         ".mjs": "text/javascript; charset=utf-8", ".css": "text/css; charset=utf-8", ".wasm": "application/wasm",
         ".json": "application/json", ".svg": "image/svg+xml", ".png": "image/png", ".ico": "image/x-icon",
         ".woff2": "font/woff2", ".woff": "font/woff", ".otf": "font/otf", ".ttf": "font/ttf"}
PACKAGED = Path(__file__).resolve().parent / "web"
CHECKOUT = Path(__file__).resolve().parents[2] / "web"         # a source checkout's web/ (an editable install)


def web_dir() -> Path:
    """The built web app: WIRESKEIN_WEB_DIR, else the package's (the wheel's), else a checkout's web/dist."""
    env = os.environ.get("WIRESKEIN_WEB_DIR")
    if env:
        d = Path(env)
        if not (d / "index.html").is_file():
            raise FileNotFoundError(f"WIRESKEIN_WEB_DIR={env}: no index.html there (a built web app, web/dist)")
        return d
    for d in (PACKAGED, CHECKOUT / "dist"):
        if (d / "index.html").is_file():
            return d
    if (CHECKOUT / "build.sh").is_file():
        raise FileNotFoundError(f"the web app is not built: run `sh web/build.sh` in {CHECKOUT.parent} (it builds "
                                f"web/dist; README: 'The web app'), or set WIRESKEIN_WEB_DIR to a built one")
    raise FileNotFoundError(f"the web app is not in this installation ({PACKAGED}): a wheel carries it; set "
                            f"WIRESKEIN_WEB_DIR to a built one (web/dist of a checkout, or a release's "
                            f"wireskein-web zip's dist/)")


def is_run(d: Path) -> bool:
    return (d / "run.json").is_file()


def first_capture(run: Path) -> Path:
    """A run's first capture: the first of run.json's captures that is there, else the first recording in it."""
    try:
        doc = json.loads((run / "run.json").read_text())
        names = [c["file"] for c in doc.get("captures", []) if isinstance(c, dict) and isinstance(c.get("file"), str)]
    except (OSError, ValueError):
        names = []
    for n in names:
        p = run / n
        if p.is_file() and formats.kind(p):
            return p
    for p in sorted(run.iterdir()):
        if p.is_file() and p.name != "run.json" and formats.kind(p):
            return p
    raise FileNotFoundError(f"{run}: a run with no capture to open")


class Gui:
    """The server. root: the directory whose recordings it may serve; web: the built web app."""

    def __init__(self, root: Path, host: str = "127.0.0.1", port: int = 0, web: Path | None = None):
        self.root = root.resolve()
        self.web = (web or web_dir()).resolve()
        self.token = secrets.token_urlsafe(24)
        gui = self

        class Handler(_Handler):
            server_gui = gui
        self.httpd = ThreadingHTTPServer((host, port), Handler)
        self.host, self.port = self.httpd.server_address[:2]

    def url(self, path: str = "/") -> str:
        """The first URL to open: it carries the token."""
        sep = "&" if "?" in path else "?"
        return f"http://127.0.0.1:{self.port}{path}{sep}token={self.token}"

    def page_for(self, target: Path) -> str:
        """The page showing a recording (the app's ?file=), or a directory's list."""
        target = target.resolve()
        if target.is_dir():
            return "/browse" + ("?dir=" + urllib.parse.quote(str(target.relative_to(self.root)))
                                if target != self.root else "")
        return "/?file=" + urllib.parse.quote("/files/" + target.relative_to(self.root).as_posix())

    def serve(self) -> None:
        self.httpd.serve_forever()

    def start(self) -> threading.Thread:
        t = threading.Thread(target=self.serve, daemon=True)
        t.start()
        return t

    def stop(self) -> None:
        self.httpd.shutdown()
        self.httpd.server_close()


class _Handler(BaseHTTPRequestHandler):
    server_gui: Gui
    server_version = f"wireskein/{__version__}"

    def log_message(self, format, *args):     # quiet: the terminal is the user's
        pass

    # ---- checks ----

    def _host_ok(self) -> bool:
        host = (self.headers.get("Host") or "").strip()
        name = host.rsplit(":", 1)[0].strip("[]") if host.count(":") <= 1 or host.startswith("[") else host
        return name in LOCAL

    def _token_ok(self, query: dict) -> bool:
        cookie = SimpleCookie(self.headers.get("Cookie") or "")
        got = cookie[COOKIE].value if COOKIE in cookie else query.get("token", [None])[0]
        return got is not None and secrets.compare_digest(got, self.server_gui.token)

    def _head(self, code: int, ctype: str, length: int, extra: dict | None = None) -> None:
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(length))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        for k, v in {**ISOLATE, **(extra or {})}.items():
            self.send_header(k, v)
        self.end_headers()

    def _send(self, code: int, body: bytes, ctype: str = "text/plain; charset=utf-8", extra: dict | None = None):
        self._head(code, ctype, len(body), extra)
        if self.command != "HEAD":
            self.wfile.write(body)

    def _send_file(self, p: Path, ctype: str) -> None:
        with p.open("rb") as f:
            self._head(200, ctype, os.fstat(f.fileno()).st_size)
            if self.command != "HEAD":
                shutil.copyfileobj(f, self.wfile, 1 << 20)

    # ---- routes ----

    def do_HEAD(self):
        self.do_GET()

    def do_GET(self):
        url = urllib.parse.urlsplit(self.path)
        query = urllib.parse.parse_qs(url.query)
        if not self._host_ok():
            return self._send(403, b"wireskein gui answers only to localhost\n")
        if not self._token_ok(query):
            return self._send(403, b"open the URL wireskein gui printed (it carries the token)\n")
        if "token" in query:        # first visit: keep the token as a cookie, drop it from the address bar
            rest = urllib.parse.urlencode({k: v for k, v in query.items() if k != "token"}, doseq=True)
            return self._send(303, b"", extra={
                "Location": url.path + ("?" + rest if rest else ""),
                "Set-Cookie": f"{COOKIE}={self.server_gui.token}; Path=/; HttpOnly; SameSite=Strict"})
        path = urllib.parse.unquote(url.path)
        try:
            if path.startswith("/files/"):
                return self._capture(path[len("/files/"):])
            if path == "/browse":
                return self._browse(query.get("dir", [""])[0])
            return self._static(path)
        except FileNotFoundError as e:
            return self._send(404, f"{e}\n".encode())
        except PermissionError as e:
            return self._send(403, f"{e}\n".encode())

    def _inside(self, base: Path, rel: str) -> Path:
        p = (base / rel.lstrip("/")).resolve()
        if p != base and not p.is_relative_to(base):
            raise PermissionError("outside the served directory")
        return p

    def _static(self, path: str) -> None:
        web = self.server_gui.web
        p = self._inside(web, path)
        if p.is_dir():
            p = p / "index.html"
        if not p.is_file():
            raise FileNotFoundError(path)
        ctype = TYPES.get(p.suffix.lower()) or mimetypes.guess_type(p.name)[0] or "application/octet-stream"
        self._send_file(p, ctype)

    def _capture(self, rel: str) -> None:
        """A recording as it is: the web app reads .wireskein, .sr and .vcd (by their content)."""
        p = self._inside(self.server_gui.root, rel)
        if not p.is_file() or formats.kind(p) is None:
            raise FileNotFoundError(rel)
        self._send_file(p, "application/octet-stream")

    def _browse(self, rel: str) -> None:
        root = self.server_gui.root
        base = self._inside(root, rel)
        if not base.is_dir():
            raise FileNotFoundError(rel)
        rows = []
        for p in sorted(base.rglob("*")):
            if len(p.relative_to(base).parts) > 4:
                continue
            r = p.relative_to(root).as_posix()
            if p.is_file() and p.name != "run.json" and formats.kind(p):
                link = "/?file=" + urllib.parse.quote("/files/" + r)
                rows.append(f'<li><a href="{html.escape(link)}">{html.escape(r)}</a> '
                            f'<small>{p.stat().st_size:,} bytes</small></li>')
            elif p.is_file() and p.name == "run.json":
                rows.append(f"<li><b>{html.escape(p.parent.relative_to(root).as_posix() or '.')}</b> "
                            f"<small>recorded run: its captures open one at a time here (the run itself: "
                            f"wireskein-gui or wireskein verify)</small></li>")
        body = (f"<!doctype html><meta charset=utf-8><title>wireskein gui</title>"
                f"<style>body{{font:14px system-ui;margin:20px}}small{{color:#777}}</style>"
                f"<h1>{html.escape(str(base))}</h1>"
                f"<ul>{''.join(rows) or '<li>no WireSkein, .sr or VCD files here</li>'}</ul>"
                f"<p><small>wireskein {__version__}</small></p>")
        self._send(200, body.encode(), "text/html; charset=utf-8")


def main(path: Path, port: int = 0, open_browser: bool = True) -> None:
    path = path.resolve()
    if not path.exists():
        raise FileNotFoundError(path)
    web = web_dir()
    root = path if path.is_dir() else path.parent
    target = path
    if path.is_dir() and is_run(path):
        target = first_capture(path)
        print(f"wireskein gui: {path} is a recorded run; the web app does not open runs, so it opens its first "
              f"capture, {target.name} (the others: /browse on the same server; the run with its checks: "
              f"wireskein-gui {path.name})", file=sys.stderr, flush=True)
    gui = Gui(root, port=port, web=web)
    url = gui.url(gui.page_for(target))
    print(f"wireskein gui: {url}", flush=True)
    print(f"  serving {root} on 127.0.0.1:{gui.port} (a remote bench: ssh -L {gui.port}:127.0.0.1:{gui.port} HOST)", flush=True)
    print("  Ctrl-C stops it", flush=True)
    if open_browser:
        webbrowser.open(url)
    try:
        gui.serve()
    except KeyboardInterrupt:
        pass
    finally:
        gui.httpd.server_close()
