"""`wireskein gui`: the web app (web/, built into web/dist) on a local web server.

    wireskein gui capture.wireskein    # opens the browser on that recording (.wireskein, .sr, .vcd or a CSV of lines)
    wireskein gui runs/run1/           # a run's directory: the run (its captures, sections, OK / NG, the run panel)
    wireskein gui runs/                # another directory: a page listing the recordings and runs below it

The server listens on 127.0.0.1 only (a remote bench: `ssh -L PORT:127.0.0.1:PORT bench` and open the printed
URL). Every start makes a token; the URL printed carries it once, the browser keeps it as a cookie, and requests
without it, or with a Host other than the local one, are refused - another web page cannot read local files
through it. It serves only the web app and the WireSkein, .sr and VCD files below the directory given (told apart
by their content, not their names); the app reads all three itself. A recording opens as the app's `?file=URL`
(`&ref=URL`: a second one beside it, compared), a run as `?run=DIR`.

What the app asks of it besides (a static host has none of it: the app then downloads what it saves and opens no
runs):

    GET  /api/info                     {"wireskein", "api", "save", "runs"}: the app is served here
    PUT  /api/file?path=/files/REL     the recording's bytes written back to that WireSkein file, atomically (a
                                       temporary file beside it, then renamed over it): the markers, notes and
                                       channel layout the app wrote into them. With `If-Match: ETAG` (the ETag
                                       its GET gave) only while the file is still that one, else 412 and nothing
                                       written; `If-Match: *` (or none): written over whatever is there. The
                                       answer carries the file's new ETag
    GET  /api/run?dir=REL              a run at once: run.json's captures and their URLs
    GET  /api/run/report?dir=REL       its verification (verify's results and summary, by the engine in use) and
                                       its sections, or {"error"}, when it is done
    GET  /api/run/report?dir=REL&progress=1
                                       the same verification made in the background: {"job": ID} at once
    GET  /api/run/report?job=ID        how far it is: {"job", "phase" ("queued", "judge": the expected sections
                                       judged, "place": the run's sections placed), "done", "total" (of the phase),
                                       "judged": [done, total] of the expected sections, "progress" (0 to 1: 0.75 once
                                       judged, as the desktop app's), "finished"}; finished, the report as above in
                                       it (and the job let go)
    GET  /api/run/report?job=ID&cancel=1
                                       stopped at its next section (finished then, with {"error": "cancelled"})

Every answer carries `X-WireSkein-Gui: API` (the app's page tells it so, and it asks /api/info only then). A write
needs the token's cookie (not the URL's), the local Host and this server's own page as its Origin. A recording
(GET /files/...) comes with an ETag made of the file's inode, size and modification time (`etag`), so that a save
does not silently write over what another tool wrote into the file after the app read it.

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
import tempfile
import threading
import urllib.parse
import webbrowser
from http.cookies import SimpleCookie
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from . import __version__, formats

API = 4
COOKIE = "wireskein_token"       # and the port: a browser gives one host's cookies to each of its ports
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
        names = run_captures(run)
    except (OSError, ValueError, AttributeError):
        names = []
    for n in names:
        p = run / n
        if p.is_file() and formats.kind(p):
            return p
    for p in sorted(run.iterdir()):
        if p.is_file() and p.name != "run.json" and formats.kind(p):
            return p
    raise FileNotFoundError(f"{run}: a run with no capture to open")


def run_captures(run: Path) -> list[str]:
    """run.json's captures' files, in order (as the GUI core's run reads them)."""
    doc = json.loads((run / "run.json").read_text(encoding="utf-8"))
    return [c["file"] for c in doc.get("captures", []) if isinstance(c, dict) and isinstance(c.get("file"), str)]


def run_report(run: Path, judge=None, place=None) -> dict:
    """A run's verification as the app takes it (the GUI core's `RunVerified`): verify's results (path, capture,
    check, status, reason) and summary, by the engine in use (`verify.verify`), and the run's sections (path, file,
    part, window, why: `verify.sections` without the captures it cut). judge, place: step(done, total) callbacks of
    the expected sections judged (`verify.verify`'s step) and of the run's sections placed (`verify.sections`'); a
    false answer stops it (`verify.Cancelled`). The report is the same with them or not."""
    from . import verify
    rep = verify.verify(run, step=judge)
    keep = ("path", "capture", "check", "status", "reason")
    out = {"results": [{k: r.get(k) for k in keep} for r in rep["results"]], "summary": rep["summary"],
           "sections": [{k: s.get(k) for k in ("path", "file", "part", "window", "why")}
                        for s in verify.sections(run, step=place)]}
    return json.loads(verify.dumps(out))


JUDGED = 0.75          # the progress once the expected sections are judged (the desktop app's job::JUDGED)
JOBS_KEPT = 32         # finished jobs no one fetched, kept at most


class ReportJob:
    """A run's verification made on a thread of its own (`/api/run/report?progress=1`), its progress read meanwhile.
    One verification runs at a time (`Gui.verifying`): verify keeps the captures it read in a cache of its own while
    it runs."""

    def __init__(self, gui: "Gui", run: Path):
        self.id = secrets.token_hex(8)
        self.run = run
        self.phase = "queued"
        self.done = self.total = 0
        self.judged = (0, 0)
        self.progress = 0.0
        self.cancel = False
        self.result: dict | None = None
        self.lock = threading.Lock()
        self.thread = threading.Thread(target=self._work, args=(gui,), daemon=True)

    def _step(self, phase: str):
        def step(done: int, total: int) -> bool:
            with self.lock:
                self.phase, self.done, self.total = phase, done, total
                f = done / total if total else 1.0
                if phase == "judge":
                    self.judged = (done, total)
                    self.progress = JUDGED * f
                else:
                    self.progress = JUDGED + (1 - JUDGED) * f
                return not self.cancel
        return step

    def _work(self, gui: "Gui") -> None:
        from . import verify
        with gui.verifying:
            try:
                out = (run_report(self.run, self._step("judge"), self._step("place")) if not self.cancel
                       else {"error": "cancelled"})
            except verify.Cancelled:
                out = {"error": "cancelled"}
            except Exception as e:             # verify's own failure is the run panel's to show
                out = {"error": f"{type(e).__name__}: {e}"}
        with self.lock:
            self.result = out
            if "error" not in out:
                self.phase, self.progress = "done", 1.0

    def state(self) -> dict:
        with self.lock:
            out = {"job": self.id, "phase": self.phase, "done": self.done, "total": self.total,
                   "judged": list(self.judged), "progress": self.progress, "finished": self.result is not None}
            if self.result is not None:
                out.update(self.result)
            return out


def etag(st: os.stat_result) -> str:
    """A file's validator (an HTTP ETag, quoted): its inode, size and modification time in nanoseconds. Any write
    changes it: in place (the time, nearly always the size) or by a file renamed over it (the inode; this server's
    own writes too). Not a hash of the content: a recording can be gigabytes, read again at every fetch and every
    save; the stat is free. What it misses is a write in place of the same size within one tick of the file
    system's clock (a few milliseconds), which nothing writing a recording does."""
    return f'"{st.st_ino:x}-{st.st_size:x}-{st.st_mtime_ns:x}"'


def if_match(header: str | None, current: str) -> bool:
    """Whether a write is allowed under `If-Match` (RFC 9110 §13.1.1): none or `*` (the file exists: it is served),
    or one of the ETags given, compared strongly (a weak `W/` one never matches)."""
    if header is None or header.strip() == "*":
        return True
    return any(t.strip() == current for t in header.split(","))


# one write at a time: the check of If-Match and the rename that follows it are not split by another save here
_WRITE = threading.Lock()


def write_back(p: Path, body, n: int, expect=None) -> None:
    """`n` bytes of `body` (a stream) in place of WireSkein file `p`, atomically: written to a temporary file beside
    it, flushed to the disk, checked to be a WireSkein file this version reads, then renamed over it (its mode kept).
    A body short or not a WireSkein file leaves `p` as it was. `expect` (called with `p`'s stat, False: it changed)
    is asked again just before the rename, so that a change while the body came in is not written over either
    (`Changed`)."""
    from . import _fileformat as fileformat
    fd, tmp = tempfile.mkstemp(prefix=f".{p.name}.", suffix=".tmp", dir=p.parent)
    try:
        with os.fdopen(fd, "wb") as f:
            left = n
            while left > 0:
                chunk = body.read(min(left, 1 << 20))
                if not chunk:
                    raise ValueError(f"the body ended {left} bytes short")
                f.write(chunk)
                left -= len(chunk)
            f.flush()
            os.fsync(f.fileno())
        if fileformat.sniff(tmp) != "wireskein":
            raise ValueError("not a WireSkein file")
        fileformat.read_header(tmp)
        shutil.copymode(p, tmp)
        if expect is not None and not expect(os.stat(p)):
            raise Changed(f"{p.name} changed while it was sent")
        os.replace(tmp, p)
    except BaseException:
        os.unlink(tmp)
        raise


class Changed(Exception):
    """The file is not the one the app read (If-Match): 412, nothing written."""


class Gui:
    """The server. root: the directory whose recordings it may serve; web: the built web app."""

    def __init__(self, root: Path, host: str = "127.0.0.1", port: int = 0, web: Path | None = None):
        self.root = root.resolve()
        self.web = (web or web_dir()).resolve()
        self.token = secrets.token_urlsafe(24)
        self.jobs: dict[str, ReportJob] = {}      # run reports made in the background, by id
        self.jobs_lock = threading.Lock()
        self.verifying = threading.Lock()         # one verification at a time
        gui = self

        class Handler(_Handler):
            server_gui = gui
        self.httpd = ThreadingHTTPServer((host, port), Handler)
        self.host, self.port = self.httpd.server_address[:2]
        self.cookie = f"{COOKIE}_{self.port}"

    def url(self, path: str = "/") -> str:
        """The first URL to open: it carries the token."""
        sep = "&" if "?" in path else "?"
        return f"http://127.0.0.1:{self.port}{path}{sep}token={self.token}"

    def page_for(self, target: Path) -> str:
        """The page showing a recording (the app's ?file=), a run (?run=), or a directory's list."""
        target = target.resolve()
        rel = target.relative_to(self.root).as_posix()
        if target.is_dir() and is_run(target):
            return "/?run=" + urllib.parse.quote(rel)
        if target.is_dir():
            return "/browse" + ("?dir=" + urllib.parse.quote(rel) if target != self.root else "")
        return "/?file=" + urllib.parse.quote("/files/" + rel)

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
        name = self.server_gui.cookie
        got = [cookie[name].value if name in cookie else None, query.get("token", [None])[0]]
        return any(x is not None and secrets.compare_digest(x.encode(), self.server_gui.token.encode()) for x in got)

    def _origin_ok(self) -> bool:
        """A write comes from this server's own page (a browser sends Origin with a PUT)."""
        origin = self.headers.get("Origin")
        if origin is None:
            return False
        o = urllib.parse.urlsplit(origin)
        try:
            port = o.port
        except ValueError:
            return False
        return o.scheme == "http" and o.hostname in LOCAL and port == self.server_gui.port

    def _head(self, code: int, ctype: str, length: int, extra: dict | None = None) -> None:
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(length))
        self.send_header("Cache-Control", "no-store")
        self.send_header("X-Content-Type-Options", "nosniff")
        # every answer says it comes from here: the app asks /api/info only then (a static host has no API, and a
        # request failing there would be an error in the page's console)
        self.send_header("X-WireSkein-Gui", str(API))
        for k, v in {**ISOLATE, **(extra or {})}.items():
            self.send_header(k, v)
        self.end_headers()

    def _send(self, code: int, body: bytes, ctype: str = "text/plain; charset=utf-8", extra: dict | None = None):
        self._head(code, ctype, len(body), extra)
        if self.command != "HEAD":
            self.wfile.write(body)

    def _json(self, obj, code: int = 200) -> None:
        self._send(code, json.dumps(obj).encode(), "application/json")

    def _send_file(self, p: Path, ctype: str, tag: bool = False) -> None:
        with p.open("rb") as f:
            st = os.fstat(f.fileno())
            self._head(200, ctype, st.st_size, {"ETag": etag(st)} if tag else None)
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
                "Set-Cookie": f"{self.server_gui.cookie}={self.server_gui.token}; Path=/; HttpOnly; SameSite=Strict"})
        path = urllib.parse.unquote(url.path)
        try:
            if path.startswith("/files/"):
                return self._capture(path[len("/files/"):])
            if path == "/browse":
                return self._browse(query.get("dir", [""])[0])
            if path == "/api/info":
                return self._json({"wireskein": __version__, "api": API, "save": True, "runs": True,
                                   "run_progress": True})
            if path == "/api/run":
                return self._run(query.get("dir", [""])[0])
            if path == "/api/run/report":
                if "job" in query:
                    return self._report_job(query["job"][0], query.get("cancel", [""])[0] == "1")
                if query.get("progress", [""])[0] == "1":
                    return self._report_start(query.get("dir", [""])[0])
                return self._run_report(query.get("dir", [""])[0])
            if path.startswith("/api/"):
                raise FileNotFoundError(f"{path}: no such API")
            return self._static(path)
        except FileNotFoundError as e:
            return self._send(404, f"{e}\n".encode())
        except PermissionError as e:
            return self._send(403, f"{e}\n".encode())

    def do_PUT(self):
        url = urllib.parse.urlsplit(self.path)
        query = urllib.parse.parse_qs(url.query)
        self.close_connection = True                # a body refused is left unread
        # the cookie only (the URL's token is for the first page), the local Host, this server's page
        if not self._host_ok() or not self._token_ok({}) or not self._origin_ok():
            return self._send(403, b"writes need this server's page (its token cookie, localhost, the same origin)\n")
        if urllib.parse.unquote(url.path) != "/api/file":
            return self._send(404, b"no such API\n")
        ctype = (self.headers.get("Content-Type") or "").split(";")[0].strip()
        if ctype not in ("application/octet-stream", "application/zip"):
            return self._send(415, b"send the recording as application/octet-stream\n")
        n = self.headers.get("Content-Length") or ""
        if not n.isdigit():
            return self._send(411, b"give Content-Length\n")
        try:
            target = query.get("path", [""])[0]
            if not target.startswith("/files/"):
                raise FileNotFoundError(f"{target!r}: not a recording served here (/files/...)")
            p = self._capture_path(urllib.parse.unquote(target[len("/files/"):]))
            if formats.kind(p) != "wireskein":
                raise PermissionError(f"{p.name}: only a WireSkein file is written back (a .sr or VCD keeps no "
                                      f"markers)")
            want = self.headers.get("If-Match")
            with _WRITE:
                # refused before the body is read, and asked again just before the rename
                if not if_match(want, etag(os.stat(p))):
                    raise Changed(f"{p.name} changed since the app read it")
                write_back(p, self.rfile, int(n), expect=lambda st: if_match(want, etag(st)))
                tag = etag(os.stat(p))
            body = json.dumps({"saved": p.relative_to(self.server_gui.root).as_posix(), "bytes": int(n),
                               "etag": tag}).encode()
            return self._send(200, body, "application/json", {"ETag": tag})
        except Changed as e:
            return self._send(412, f"{e}: not written (the app asks what to do)\n".encode())
        except FileNotFoundError as e:
            return self._send(404, f"{e}\n".encode())
        except PermissionError as e:
            return self._send(403, f"{e}\n".encode())
        except (ValueError, OSError) as e:
            return self._send(422, f"{e}\n".encode())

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
            raise FileNotFoundError(f"{path}: no such file")
        ctype = TYPES.get(p.suffix.lower()) or mimetypes.guess_type(p.name)[0] or "application/octet-stream"
        self._send_file(p, ctype)

    def _capture_path(self, rel: str) -> Path:
        p = self._inside(self.server_gui.root, rel)
        if not p.is_file() or formats.kind(p) is None:
            raise FileNotFoundError(rel)
        return p

    def _capture(self, rel: str) -> None:
        """A recording as it is: the web app reads .wireskein, .sr and .vcd (by their content). Its ETag with it (a
        save back sends it as If-Match)."""
        self._send_file(self._capture_path(rel), "application/octet-stream", tag=True)

    def _run_dir(self, rel: str) -> Path:
        d = self._inside(self.server_gui.root, rel)
        if not is_run(d):
            raise FileNotFoundError(f"{rel or '.'}: not a recorded run (no run.json)")
        return d

    def _run(self, rel: str) -> None:
        """A run at once: its directory as the app names it, run.json's captures with their URLs (null for one
        outside the served directory) and the first one there to open (null: none)."""
        d = self._run_dir(rel)
        root = self.server_gui.root
        name = d.relative_to(root).as_posix() if d != root else "."
        try:
            captures = run_captures(d)
        except (OSError, ValueError, AttributeError) as e:
            return self._json({"dir": name, "error": f"run.json: {e}"}, 422)
        urls = [urllib.parse.quote("/files/" + (d / c).resolve().relative_to(root).as_posix())
                if (d / c).resolve().is_relative_to(root) else None for c in captures]
        try:
            first = captures.index(first_capture(d).relative_to(d).as_posix())
        except (FileNotFoundError, ValueError):
            first = None
        self._json({"dir": name, "captures": captures, "urls": urls, "first": first})

    def _run_report(self, rel: str) -> None:
        """The run's verification (the long part): its report and sections, or why it could not be made."""
        d = self._run_dir(rel)
        try:
            with self.server_gui.verifying:
                rep = run_report(d)
            return self._json(rep)
        except Exception as e:                 # verify's own failure is the run panel's to show
            return self._json({"error": f"{type(e).__name__}: {e}"})

    def _report_start(self, rel: str) -> None:
        """The run's verification begun in the background: its job's id at once."""
        d = self._run_dir(rel)
        gui = self.server_gui
        job = ReportJob(gui, d)
        with gui.jobs_lock:
            done = [k for k, j in gui.jobs.items() if j.result is not None]
            for k in done[:max(0, len(done) - JOBS_KEPT + 1)]:
                del gui.jobs[k]
            gui.jobs[job.id] = job
        job.thread.start()
        self._json({"job": job.id})

    def _report_job(self, jid: str, cancel: bool) -> None:
        """A background verification's progress; once finished, its report (and the job let go)."""
        gui = self.server_gui
        with gui.jobs_lock:
            job = gui.jobs.get(jid)
        if job is None:
            raise FileNotFoundError(f"{jid}: no such job")
        if cancel:
            with job.lock:
                job.cancel = True
        st = job.state()
        if st["finished"]:
            with gui.jobs_lock:
                gui.jobs.pop(jid, None)
        self._json(st)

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
                file = "/files/" + urllib.parse.quote(r)
                link = "/?file=" + urllib.parse.quote(file)
                rows.append(f'<li><input type="checkbox" value="{html.escape(file)}" title="compare"> '
                            f'<a href="{html.escape(link)}">{html.escape(r)}</a> '
                            f'<small>{p.stat().st_size:,} bytes</small></li>')
            elif p.is_file() and p.name == "run.json":
                d = p.parent.relative_to(root).as_posix() or "."
                link = "/?run=" + urllib.parse.quote(d)
                rows.append(f'<li><b><a href="{html.escape(link)}">{html.escape(d)}</a></b> '
                            f"<small>recorded run: opens with its sections, OK / NG and the run panel</small></li>")
        body = (f"<!doctype html><meta charset=utf-8><title>wireskein gui</title><link rel=icon href='data:,'>"
                f"<style>body{{font:14px system-ui;margin:20px}}small{{color:#777}}</style>"
                f"<h1>{html.escape(str(base))}</h1>"
                f"<ul>{''.join(rows) or '<li>no WireSkein, .sr or VCD files here</li>'}</ul>"
                f"<p><button id=compare disabled>Compare the two checked</button> "
                f"<small>the first checked opens, the second beside it as the comparison reference, aligned in "
                f"time (the Compare panel aligns it another way)</small></p>"
                f"<script>const boxes=[...document.querySelectorAll('input[type=checkbox]')];"
                f"const b=document.getElementById('compare');"
                f"const picked=()=>boxes.filter(x=>x.checked).map(x=>x.value);"
                f"boxes.forEach(x=>x.addEventListener('change',()=>{{b.disabled=picked().length!==2;}}));"
                f"b.addEventListener('click',()=>{{const [main,ref]=picked();"
                f"location.href='/?file='+encodeURIComponent(main)+'&ref='+encodeURIComponent(ref);}});"
                f"</script>"
                f"<p><small>wireskein {__version__}</small></p>")
        self._send(200, body.encode(), "text/html; charset=utf-8")


def main(path: Path, port: int = 0, open_browser: bool = True) -> None:
    path = path.resolve()
    if not path.exists():
        raise FileNotFoundError(f"{path}: no such file")
    web = web_dir()
    root = path if path.is_dir() else path.parent
    gui = Gui(root, port=port, web=web)
    url = gui.url(gui.page_for(path))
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
