"""`wireskein mcp`: an MCP server (Model Context Protocol, stdio) for AI agents (provisional: docs/interface.md §7.2).

It bridges an agent to the desktop app serving its automation API (`wireskein-gui --listen`, §7.1) through
`wireskein.gui_remote`, and analyses files without the app through the command line's own `analyze` / `decode`.
Standard library only: newline-delimited JSON-RPC 2.0 on stdin / stdout, logs on stderr.

    wireskein mcp [--file gui-remote.json] [--timeout S]
    python -m wireskein.mcp ...                         # the same, without the command line's imports
"""

from __future__ import annotations

import argparse
import base64
import json
import os
import re
import shlex
import subprocess
import sys
import tempfile
import threading
import urllib.error
from pathlib import Path
from typing import Any, Callable

from . import __version__
from . import gui_remote

__all__ = ["Server", "TOOLS", "main", "serve"]

PROTOCOL_VERSIONS = ("2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05")
DEFAULT_PROTOCOL = "2025-06-18"
MAX_CHARS = 200_000

INSTRUCTIONS = """\
WireSkein reads logic-analyzer recordings: it finds the buses on its own (UART, I2C, SPI, CAN, ...) and decodes them.
Tools starting with gui_ drive the desktop app (wireskein-gui started with --listen): what it shows (gui_state:
the view, cursors, selection, markers), the analysis's claims (gui_claims) and their rows (gui_rows), measurements
with pass / fail limits (gui_measure, gui_set_limit), every period, the delay between two lines, pattern searches,
markers and notes, exports, and any core command (gui_command; the catalogue in gui_commands). gui_screenshot gives
a picture of the waveform (PNG) and gui_wait_event waits for what changes (an analysis done, a capture's end, a
marker, the view moved). Times: ticks of the part (integers) or times typed like "1ms" from the part's start. Each
gui_ tool takes `tab` (an index of gui_tabs; the tab in front by default). analyze_file and decode_file work without
the app, on a file.
"""

LOG_LEVELS = ("debug", "info", "notice", "warning", "error", "critical", "alert", "emergency")


class Image:
    """A tool's picture: its PNG bytes and what to say with it (JSON)."""

    def __init__(self, png: bytes, meta: dict):
        self.png = png
        self.meta = meta


class ToolError(Exception):
    """A tool that could not do what it was asked: said to the agent as the tool's result (isError)."""


def _log(*a: Any) -> None:
    print("wireskein mcp:", *a, file=sys.stderr, flush=True)


# ---------------------------------------------------------------------------------------------------------------
# JSON schemas

TAB = {"type": "integer", "minimum": 0, "description": "The app's tab (an index of gui_tabs); the one in front "
       "when left out."}
TIME = {"type": "string", "description": 'A time from the part\'s start as typed: "1ms", "250 us", "0.002" (seconds).'}
TICK = {"type": "integer", "description": "A tick of the part (an integer)."}
CMD = {"description": "A core command as JSON: a name (\"ZoomIn\") or {\"Name\": value}."}


def _obj(props: dict, required: list | None = None, tab: bool = True) -> dict:
    p = dict(props)
    if tab:
        p["tab"] = TAB
    s: dict = {"type": "object", "properties": p, "additionalProperties": False}
    if required:
        s["required"] = required
    return s


# ---------------------------------------------------------------------------------------------------------------
# helpers

_UNITS = {"": 1.0, "s": 1.0, "ms": 1e-3, "us": 1e-6, "µs": 1e-6, "ns": 1e-9, "ps": 1e-12}


def parse_seconds(text: str) -> float:
    """ "1ms", "250 us", "2e-3" -> seconds."""
    m = re.fullmatch(r"\s*([-+]?(?:\d+\.?\d*|\.\d+)(?:[eE][-+]?\d+)?)\s*(s|ms|us|µs|ns|ps)?\s*", str(text))
    if not m:
        raise ToolError(f"not a time: {text!r} (a number with s, ms, us, ns or ps)")
    return float(m.group(1)) * _UNITS[m.group(2) or ""]


def _abs(p: str | None) -> str | None:
    """A path as the app (another working directory) needs it."""
    return None if p is None else os.path.abspath(os.path.expanduser(p))


def _truncate(text: str, max_chars: int) -> tuple[str, bool]:
    if max_chars and len(text) > max_chars:
        return text[:max_chars], True
    return text, False


def _texts(answer: dict, max_chars: int) -> list:
    """The texts and files an answer of /api/command carries (outcomes, then what its jobs delivered)."""
    out = []
    for o in [*(answer.get("outcomes") or []), *(answer.get("deliveries") or [])]:
        if not isinstance(o, dict):
            continue
        k = o.get("kind")
        if k == "text":
            e = {"name": o.get("name"), "mime": o.get("mime"), "saved": o.get("saved")}
            text = o.get("text") or ""
            e["chars"] = len(text)
            if not o.get("saved"):
                e["text"], cut = _truncate(text, max_chars)
                if cut:
                    e["truncated"] = f"the first {max_chars} of {len(text)} characters (save_to writes it all)"
            out.append(e)
        elif k == "file":
            out.append({"name": o.get("name"), "mime": o.get("mime"), "size": o.get("size"), "saved": o.get("saved")})
        elif k in ("failed", "notice"):
            out.append(o)
    return out


def _shorten(v: Any, n: int, depth: int = 0) -> Any:
    """A document made short: lists to their first n (and how many there were), long strings cut."""
    if isinstance(v, list):
        head = [_shorten(x, n, depth + 1) for x in v[:n]]
        if len(v) > n:
            head.append(f"... {len(v) - n} more ({len(v)} in all)")
        return head
    if isinstance(v, dict):
        if depth > 6:
            return "{...}"
        return {k: _shorten(x, n, depth + 1) for k, x in v.items()}
    if isinstance(v, str) and len(v) > 400:
        return v[:400] + f"... ({len(v)} characters)"
    return v


def _layers(result: Any, n: int) -> list:
    """A bus's or claim's `result` as its layers: name, how many items, the first n."""
    out = []
    if not isinstance(result, dict):
        return out
    for name, v in result.items():
        if isinstance(v, list):
            out.append({"layer": name, "items": len(v), "first": _shorten(v[:n], n)})
        elif isinstance(v, dict) and isinstance(v.get("s"), list):     # {"s": [...], "hex": ...}
            out.append({"layer": name, "items": len(v["s"]), "first": _shorten(v, n)})
        else:
            out.append({"layer": name, "value": _shorten(v, n)})
    return out


def summarize(doc: dict, max_items: int = 20) -> dict:
    """An analysis document (wireskein-analysis/1) made short for an agent: each part's buses and claims."""
    out: dict = {k: doc.get(k) for k in ("format", "wireskein", "analysis_seconds") if k in doc}
    cap = doc.get("capture")
    if isinstance(cap, dict):
        out["capture"] = {k: cap[k] for k in ("file", "tick_hz", "complete", "lost", "layout", "parts") if k in cap}
    parts = []
    for p in doc.get("parts") or []:
        if not isinstance(p, dict):
            continue
        sp: dict = {k: p[k] for k in ("part", "parts", "ticks", "tick0", "start_ns") if k in p}
        for key in ("buses", "claims"):
            items = []
            for c in p.get(key) or []:
                if not isinstance(c, dict):
                    continue
                e = {k: c[k] for k in ("protocol", "verdict", "score", "roles", "pins", "decoded", "params", "fit",
                                       "reading", "device", "bus") if k in c}
                e["layers"] = _layers(c.get("result"), max_items)
                if c.get("uninterpreted"):
                    e["uninterpreted"] = len(c["uninterpreted"])
                items.append(e)
            if items or key in p:
                sp[key] = items
        if p.get("undeclared"):
            sp["undeclared"] = _shorten(p["undeclared"], max_items)
        parts.append(sp)
    out["parts"] = parts
    return out


# ---------------------------------------------------------------------------------------------------------------
# the server


class Server:
    """The tools and the JSON-RPC methods. `client`: a gui_remote.Client to use (else connected on the first call
    from `file`)."""

    def __init__(self, file: str | os.PathLike | None = None, timeout: float = 30.0,
                 client: gui_remote.Client | None = None):
        self.file = file
        self.timeout = timeout
        self._client = client
        self.protocol = DEFAULT_PROTOCOL
        # what is written on stdout (`serve` sets it), one message at a time: answers and the events' notifications
        self.out = None
        self._lock = threading.Lock()
        # the app's events sent as notifications/message while the client's log level lets "info" through
        self._watching: threading.Event | None = None
        self.watch_kinds: list | None = None

    def send(self, msg: Any) -> None:
        if self.out is None:
            return
        with self._lock:
            self.out.write(json.dumps(msg, ensure_ascii=False) + "\n")
            self.out.flush()

    def watch_events(self, on: bool) -> None:
        """The app's events sent to the client as `notifications/message` (logger "wireskein.events", level info,
        data: the event) from a thread of their own, or no more."""
        if self._watching is not None:
            self._watching.set()
            self._watching = None
        if not on:
            return
        stop = threading.Event()
        self._watching = stop

        def run() -> None:
            since = None
            while not stop.is_set():
                try:
                    r = self.app().events(since=since, kinds=self.watch_kinds, timeout=20)
                except (ToolError, gui_remote.RemoteError, OSError, ValueError):
                    # the app not serving (yet): asked again in a while
                    self._client = None
                    if stop.wait(5):
                        return
                    continue
                since = r.get("next", since)
                for e in r.get("events", []):
                    if stop.is_set():
                        return
                    self.send({"jsonrpc": "2.0", "method": "notifications/message",
                               "params": {"level": "info", "logger": "wireskein.events", "data": e}})

        threading.Thread(target=run, name="wireskein-mcp-events", daemon=True).start()

    # ---- the app
    def app(self) -> gui_remote.Client:
        if self._client is None:
            try:
                self._client = gui_remote.connect(self.file, timeout=self.timeout)
            except gui_remote.RemoteError as e:
                raise ToolError(f"the desktop app is not serving its API ({e.message}): start it with "
                                "`wireskein-gui --listen` (or File -> Serve the local API)") from None
            except (OSError, ValueError, KeyError) as e:
                raise ToolError(f"the app's token file could not be read: {e}; start `wireskein-gui --listen`") \
                    from None
        return self._client

    def req(self, method: str, path: str, query: dict | None = None, body: Any = None,
            timeout: float | None = None) -> Any:
        c = self.app()
        try:
            return c.request(method, path, query, body, timeout=timeout)
        except gui_remote.RemoteError as e:
            raise ToolError(f"the app refused it ({e.status}): {e.message}") from None
        except (urllib.error.URLError, OSError) as e:
            self._client = None          # the app may have started again with another port and token
            raise ToolError(f"the app does not answer ({e}): is `wireskein-gui --listen` running?") from None

    def command(self, cmds: list, tab: int | None, wait: bool = False, timeout: float = 600.0,
                save_to: str | None = None) -> dict:
        body: dict = {"command": cmds if len(cmds) != 1 else cmds[0], "wait": wait}
        if wait:
            body["timeout"] = timeout
        if save_to:
            body["save_to"] = _abs(save_to)
        return self.req("POST", "/api/command", {"tab": tab}, body, timeout=timeout + 10 if wait else None)

    # ---- the tools
    def t_tabs(self, a: dict) -> Any:
        return {"info": self.req("GET", "/api/info"), "tabs": self.req("GET", "/api/tabs")}

    def t_open(self, a: dict) -> Any:
        wait = a.get("wait", True)
        t = float(a.get("timeout", 600))
        return self.req("POST", "/api/open", body={"path": _abs(a["path"]), "wait": wait}, timeout=t + 10)

    def t_tab(self, a: dict) -> Any:
        act = a["action"]
        if act == "new":
            body: dict = {"new": True}
        elif act in ("switch", "close", "detach", "attach"):
            body = {act: self._need(a, "index")}
        elif act == "rename":
            body = {"rename": self._need(a, "index"), "name": a.get("name", "")}
        elif act == "move":
            body = {"move": self._need(a, "index"), "to": self._need(a, "to")}
        else:
            raise ToolError(f"action: new, switch, close, rename, move, detach or attach, not {act}")
        return self.req("POST", "/api/tab", body=body)

    @staticmethod
    def _need(a: dict, k: str) -> Any:
        if a.get(k) is None:
            raise ToolError(f"{k} is needed")
        return a[k]

    def t_state(self, a: dict) -> Any:
        st = self.req("GET", "/api/state", {"tab": a.get("tab")})
        f = a.get("fields")
        if f and isinstance(st, dict):
            return {k: st.get(k) for k in f}
        return st

    def t_claims(self, a: dict) -> Any:
        return self.req("GET", "/api/claims", {"tab": a.get("tab")})

    def t_rows(self, a: dict) -> Any:
        q: dict = {"first": a.get("first", 0), "count": a.get("count", 200), "tab": a.get("tab")}
        if a.get("list_id") is not None:
            q["list"] = a["list_id"]
        else:
            if a.get("claim") is None:
                raise ToolError("claim (an index of gui_claims) or list_id is needed")
            q.update({"claim": a["claim"], "layer": a.get("layer", 0), "t0": a.get("t0"), "t1": a.get("t1"),
                      "from": a.get("from"), "to": a.get("to")})
        return self.req("GET", "/api/rows", q)

    def t_measure(self, a: dict) -> Any:
        return self.req("GET", "/api/measure", {"scope": a.get("scope"), "t0": a.get("t0"), "t1": a.get("t1"),
                                                "from": a.get("from"), "to": a.get("to"),
                                                "lines": a.get("lines"), "tab": a.get("tab")})

    def t_set_limit(self, a: dict) -> Any:
        cmd = {"Measure": {"LimitText": {"line": a["line"], "quantity": a["quantity"],
                                         "min": str(a.get("min") or ""), "max": str(a.get("max") or "")}}}
        r = self.command([cmd], a.get("tab"))
        if a.get("measure", True):
            r["measure"] = self.t_measure({"scope": a.get("scope", "whole"), "lines": [a["line"]],
                                           "tab": a.get("tab")})
        return r

    def _setup(self, kind: str, a: dict, extra: list | None = None) -> dict | None:
        cmds = [{kind: x} for x in (a.get("setup") or [])] + (extra or [])
        if not cmds:
            return None
        return self.command(cmds, a.get("tab"), wait=True, timeout=float(a.get("timeout", 600)))

    def t_periods(self, a: dict) -> Any:
        done = self._setup("Periods", a)
        return {"setup": done, "periods": self.req("GET", "/api/periods", {"tab": a.get("tab")})} if done else \
            self.req("GET", "/api/periods", {"tab": a.get("tab")})

    def t_delays(self, a: dict) -> Any:
        done = self._setup("Delays", a)
        d = self.req("GET", "/api/delays", {"first": a.get("first", 0), "count": a.get("count", 200),
                                            "tab": a.get("tab")})
        return {"setup": done, "delays": d} if done else d

    def t_pattern(self, a: dict) -> Any:
        done = self._setup("Pattern", a, [{"Pattern": "Run"}] if a.get("run") else None)
        p = self.req("GET", "/api/pattern", {"tab": a.get("tab")})
        return {"setup": done, "pattern": p} if done else p

    def t_command(self, a: dict) -> Any:
        c = a["command"]
        cmds = c if isinstance(c, list) else [c]
        r = self.command(cmds, a.get("tab"), wait=bool(a.get("wait")), timeout=float(a.get("timeout", 600)),
                         save_to=a.get("save_to"))
        if isinstance(r, dict) and (r.get("outcomes") or r.get("deliveries")):
            r = dict(r)
            texts = _texts(r, int(a.get("max_chars", MAX_CHARS)))
            r.pop("outcomes", None)
            r.pop("deliveries", None)
            r["results"] = texts
        return r

    def t_screenshot(self, a: dict) -> Any:
        q = {"view": a.get("view"), "t0": a.get("t0"), "t1": a.get("t1"), "from": a.get("from"),
             "to": a.get("to"), "width": a.get("width"), "height": a.get("height"), "scale": a.get("scale"),
             "tab": a.get("tab")}
        c = self.app()
        try:
            raw, kind = c.request_raw("GET", "/api/screenshot", q, timeout=max(self.timeout, 60))
        except gui_remote.RemoteError as e:
            raise ToolError(f"the app refused it ({e.status}): {e.message}") from None
        except (urllib.error.URLError, OSError) as e:
            self._client = None
            raise ToolError(f"the app does not answer ({e}): is `wireskein-gui --listen` running?") from None
        if not kind.startswith("image/png"):
            raise ToolError(f"the app gave {kind}, not a PNG")
        w = int.from_bytes(raw[16:20], "big") if len(raw) > 24 else None
        h = int.from_bytes(raw[20:24], "big") if len(raw) > 24 else None
        meta: dict = {"width": w, "height": h, "bytes": len(raw)}
        if a.get("save_to"):
            Path(_abs(a["save_to"])).write_bytes(raw)
            meta["saved"] = _abs(a["save_to"])
        return Image(raw, meta)

    def t_wait_event(self, a: dict) -> Any:
        t = min(max(float(a.get("timeout", 30)), 0.0), 300.0)
        kinds = a.get("kinds") or None
        r = self.req("GET", "/api/events", {"since": a.get("since"), "kinds": kinds, "timeout": t}, timeout=t + 15)
        ev = r.get("events") or []
        return {"events": ev, "next": r.get("next"), "timeout": not ev}

    def t_commands(self, a: dict) -> Any:
        cat = self.req("GET", "/api/commands")
        q = (a.get("query") or "").lower()
        if q:
            cat = [c for c in cat if q in json.dumps(c, ensure_ascii=False).lower()]
        return {"commands": cat}

    def t_analyze(self, a: dict) -> Any:
        r = self.command([{"Analyze": {"hints": a.get("hints") or {}}}], a.get("tab"), wait=True,
                         timeout=float(a.get("timeout", 600)))
        out = {k: r.get(k) for k in ("ok", "busy", "error", "jobs_failed") if k in r}
        out["claims"] = self.t_claims(a)
        return out

    def _ticks(self, a: dict, tick: str, at: str) -> int | None:
        if a.get(tick) is not None:
            return int(a[tick])
        if a.get(at) is None:
            return None
        st = self.req("GET", "/api/state", {"tab": a.get("tab")})
        hz = ((st or {}).get("recording") or {}).get("tick_hz")
        if not hz:
            raise ToolError("no recording open")
        return round(parse_seconds(a[at]) * hz)

    def t_marker(self, a: dict) -> Any:
        tab = a.get("tab")
        t = self._ticks(a, "t", "at")
        t1 = self._ticks(a, "t1", "end")
        before = {json.dumps(m.get("id")) for m in (self.req("GET", "/api/state", {"tab": tab}).get("markers") or [])}
        if t1 is not None:
            if t is None:
                raise ToolError("a span needs its start: t or at")
            cmd: dict = {"AddSpanMarker": {"t0": min(t, t1), "t1": max(t, t1), "name": a.get("name")}}
        else:
            cmd = {"AddMarker": {"t": t, "name": a.get("name")}}
        r = self.command([cmd], tab)
        after = self.req("GET", "/api/state", {"tab": tab}).get("markers") or []
        new = [m for m in after if json.dumps(m.get("id")) not in before]
        marker = new[-1] if new else None
        if a.get("note") and marker is not None:
            self.command([{"SetMarkerNote": {"id": marker["id"], "note": a["note"]}}], tab)
            marker = dict(marker, note=a["note"])
        if a.get("save"):
            self.command(["SaveMarkers"], tab)
        return {"ok": r.get("ok", True), "marker": marker, "saved": bool(a.get("save"))}

    def t_note(self, a: dict) -> Any:
        return self.command([{"AddNote": {"text": a["text"]}}], a.get("tab"))

    TABLES = {"measures": "Measures", "limit_fails": "LimitFails", "periods": "Periods", "delays": "Delays",
              "pattern": "PatternHits"}

    def t_export(self, a: dict) -> Any:
        what = a["what"]
        fmt = {"csv": "Csv", "json": "Json"}[(a.get("format") or "csv").lower()]
        wait = False
        if what == "analysis":
            cmd: Any = "ExportAnalysis"
            wait = True
        elif what == "list":
            cmd = {"ExportTable": {"list": self._need(a, "list_id"), "format": fmt}}
        elif what in self.TABLES:
            cmd = {"ExportTool": {"table": self.TABLES[what], "format": fmt}}
        elif what == "terminal":
            cmd = {"ExportTool": {"table": {"Terminal": self._need(a, "term")}, "format": fmt}}
        elif what == "png":
            raise ToolError("a picture of the view: gui_screenshot")
        else:
            raise ToolError(f"what: analysis, list, measures, limit_fails, periods, delays, pattern or terminal, "
                            f"not {what}")
        r = self.command([cmd], a.get("tab"), wait=wait, timeout=float(a.get("timeout", 600)),
                         save_to=a.get("save_to"))
        out = _texts(r, int(a.get("max_chars", MAX_CHARS)))
        failed = [o for o in out if o.get("kind") == "failed"]
        if failed and not any("chars" in o or "size" in o for o in out):
            raise ToolError(f"the export failed: {failed[0].get('error')}")
        return {"ok": True, "exports": out}

    # ---- without the app
    def cli(self) -> list:
        env = os.environ.get("WIRESKEIN_MCP_CLI")
        return shlex.split(env) if env else [sys.executable, "-m", "wireskein"]

    def _run_cli(self, args: list, a: dict) -> Any:
        timeout = float(a.get("timeout", 600))
        try:
            p = subprocess.run(self.cli() + args, capture_output=True, text=True, timeout=timeout,
                               stdin=subprocess.DEVNULL)
        except subprocess.TimeoutExpired:
            raise ToolError(f"not done in {timeout:g} s (timeout)") from None
        except OSError as e:
            raise ToolError(f"the command line could not run: {e}") from None
        if p.returncode != 0:
            raise ToolError((p.stderr or p.stdout).strip()[-4000:] or f"exit {p.returncode}")
        try:
            doc = json.loads(p.stdout)
        except ValueError:
            raise ToolError("the command line's output is not JSON: " + p.stdout[:400]) from None
        if a.get("out"):
            Path(_abs(a["out"])).write_text(p.stdout, encoding="utf-8")
        notes = [ln for ln in p.stderr.splitlines() if ln.strip()]
        if a.get("detail") == "full":
            text, cut = _truncate(p.stdout, int(a.get("max_chars", MAX_CHARS)))
            if not cut:
                return {"document": doc, "notes": notes, "saved": _abs(a.get("out"))}
            return {"document_text": text, "truncated": f"the first {len(text)} of {len(p.stdout)} characters "
                    "(`out` writes it all)", "notes": notes, "saved": _abs(a.get("out"))}
        return {"summary": summarize(doc, int(a.get("max_items", 20))), "notes": notes, "saved": _abs(a.get("out"))}

    def t_analyze_file(self, a: dict) -> Any:
        args = ["analyze", _abs(a["path"]), "--mode", a.get("mode", "final")]
        if a.get("hints"):
            args += ["--hint", json.dumps(a["hints"])]
        if a.get("part") is not None:
            args += ["--part", str(int(a["part"]))]
        if a.get("window"):
            w = a["window"]
            if len(w) != 2:
                raise ToolError("window: [from, to] in seconds")
            args += ["--window", repr(float(w[0])), repr(float(w[1]))]
        if a.get("pins"):
            args += ["--pins", ",".join(a["pins"])]
        if a.get("depth"):
            args += ["--depth", a["depth"]]
        return self._run_cli(args, a)

    def t_decode_file(self, a: dict) -> Any:
        spec = a["spec"]
        with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False, encoding="utf-8") as f:
            json.dump(spec, f)
        try:
            return self._run_cli(["decode", _abs(a["path"]), "--spec", "@" + f.name], a)
        finally:
            os.unlink(f.name)

    # ---- JSON-RPC
    def handle(self, msg: Any) -> dict | None:
        """One message: its answer (None for a notification)."""
        if not isinstance(msg, dict) or msg.get("jsonrpc") != "2.0" or not isinstance(msg.get("method"), str):
            return _error(msg.get("id") if isinstance(msg, dict) else None, -32600, "not a JSON-RPC 2.0 request")
        mid = msg.get("id")
        method = msg["method"]
        params = msg.get("params") or {}
        if "id" not in msg:              # a notification: nothing answered
            return None
        try:
            if method == "initialize":
                v = params.get("protocolVersion")
                self.protocol = v if v in PROTOCOL_VERSIONS else DEFAULT_PROTOCOL
                return _result(mid, {
                    "protocolVersion": self.protocol,
                    "capabilities": {"tools": {"listChanged": False}, "logging": {}},
                    "serverInfo": {"name": "wireskein", "title": "WireSkein", "version": __version__},
                    "instructions": INSTRUCTIONS,
                })
            if method == "ping":
                return _result(mid, {})
            if method == "logging/setLevel":
                level = params.get("level") if isinstance(params, dict) else None
                if level not in LOG_LEVELS:
                    return _error(mid, -32602, f"level: one of {', '.join(LOG_LEVELS)}")
                # the app's events go as "info": sent while the level lets it through
                self.watch_events(LOG_LEVELS.index(level) <= LOG_LEVELS.index("info"))
                return _result(mid, {})
            if method == "tools/list":
                return _result(mid, {"tools": [
                    {"name": n, "title": t["title"], "description": t["description"],
                     "inputSchema": t["schema"], "annotations": t.get("annotations", {})}
                    for n, t in TOOLS.items()]})
            if method == "tools/call":
                if not isinstance(params, dict) or not isinstance(params.get("name"), str):
                    return _error(mid, -32602, "tools/call needs name")
                args = params.get("arguments") or {}
                if not isinstance(args, dict):
                    return _error(mid, -32602, "arguments: an object")
                tool = TOOLS.get(params["name"])
                if tool is None:
                    return _result(mid, _tool_result({"error": f"no tool {params['name']}"}, True))
                return _result(mid, self.call(tool, args))
            return _error(mid, -32601, f"no method {method}")
        except Exception as e:           # noqa: BLE001 - an answer, whatever happened
            _log(f"{method}: {type(e).__name__}: {e}")
            return _error(mid, -32603, f"{type(e).__name__}: {e}")

    def call(self, tool: dict, args: dict) -> dict:
        missing = [k for k in tool["schema"].get("required", []) if k not in args]
        if missing:
            return _tool_result({"error": f"missing: {', '.join(missing)}"}, True)
        try:
            v = tool["fn"](self, args)
            if isinstance(v, Image):
                return {"content": [{"type": "image", "data": base64.b64encode(v.png).decode("ascii"),
                                     "mimeType": "image/png"},
                                    {"type": "text", "text": json.dumps(v.meta, ensure_ascii=False)}],
                        "structuredContent": v.meta, "isError": False}
            return _tool_result(v, False)
        except ToolError as e:
            return _tool_result({"error": str(e)}, True)
        except (KeyError, TypeError, ValueError) as e:
            return _tool_result({"error": f"{type(e).__name__}: {e}"}, True)


def _result(mid: Any, result: dict) -> dict:
    return {"jsonrpc": "2.0", "id": mid, "result": result}


def _error(mid: Any, code: int, message: str) -> dict:
    return {"jsonrpc": "2.0", "id": mid, "error": {"code": code, "message": message}}


def _tool_result(v: Any, is_error: bool) -> dict:
    obj = v if isinstance(v, dict) else {"result": v}
    text = obj["error"] if is_error and "error" in obj else json.dumps(obj, ensure_ascii=False)
    return {"content": [{"type": "text", "text": text}], "structuredContent": obj, "isError": is_error}


# ---------------------------------------------------------------------------------------------------------------
# the tools' table

RO = {"readOnlyHint": True, "openWorldHint": False}
RW = {"readOnlyHint": False, "destructiveHint": False, "openWorldHint": False}

SETUP_NOTE = ("`setup`: the core's commands for this panel applied first, in turn (each the inner value: "
              "{X: value} is sent as {\"%s\": {X: value}})")


def _tool(title: str, description: str, schema: dict, fn: Callable, annotations: dict) -> dict:
    return {"title": title, "description": description, "schema": schema, "fn": fn, "annotations": annotations}


TOOLS: dict[str, dict] = {
    "gui_tabs": _tool(
        "Tabs of the app",
        "The desktop app's tabs (each: index, title, name, recording, file, front, busy, unsaved) and the app "
        "(version, API, language). Use first to see what is open.",
        _obj({}, tab=False), Server.t_tabs, RO),
    "gui_open": _tool(
        "Open a recording",
        "Opens a recording (.wireskein, .sr, .vcd) or a test run's directory in the app, as the app opens one (a tab "
        "of its own unless the one in front is empty). With wait (the default), answered once read and analysed.",
        _obj({"path": {"type": "string", "description": "The file or run directory (relative to this server's "
                       "working directory)."},
              "wait": {"type": "boolean", "default": True},
              "timeout": {"type": "number", "default": 600}}, ["path"], tab=False), Server.t_open, RW),
    "gui_tab": _tool(
        "Change the tabs",
        "A new tab, another brought forward (switch), one closed (something unsaved: the app's question waits in "
        "that tab, answer with gui_command {\"Unsaved\": \"Discard\"}), renamed, moved, put in a window of its own "
        "(detach) or back into the main window (attach).",
        _obj({"action": {"type": "string", "enum": ["new", "switch", "close", "rename", "move", "detach",
                                                    "attach"]},
              "index": {"type": "integer", "minimum": 0, "description": "The tab acted on."},
              "name": {"type": "string", "description": "rename: the new name (empty: the recording's)."},
              "to": {"type": "integer", "minimum": 0, "description": "move: where to."}}, ["action"], tab=False),
        Server.t_tab, RW),
    "gui_state": _tool(
        "What the app shows",
        "The tab's state: the recording (title, file, part, ticks, tick_hz, lines, analog), the time base, the view "
        "(each view's from / to as {t, s, label}, its span as text), the cursors A / B and their delta, the "
        "selection, the markers, the item chosen, the search's and pattern's hits, the measurements' setup and "
        "failures, the analysis, hints, lists, jobs, busy, unsaved, a question waiting (confirm), the last error. "
        "`fields` picks top-level keys (e.g. [\"view\", \"cursors\", \"selection\"]).",
        _obj({"fields": {"type": "array", "items": {"type": "string"}}}), Server.t_state, RO),
    "gui_claims": _tool(
        "Claims of the analysis",
        "What the analysis found: each claim's index, title, protocol, verdict (confirmed / likely / ambiguous / "
        "declared), score, roles (role -> line), params, confidence (unread, restored, repaired, errors) and its "
        "layers (index, name, rows, columns). Read rows with gui_rows.",
        _obj({}), Server.t_claims, RO),
    "gui_rows": _tool(
        "Rows of a claim's layer",
        "A claim's layer's rows (decoded items) in a time range: ticks t0..t1, or from / to as times (\"1ms\"), or "
        "all; first / count page them (count up to 100000). Each row: row, t0, t1, s0, s1 (seconds), label, status "
        "(ok / note / warn / error / unread), text and fields. Or list_id: a results list's rows as it shows them.",
        _obj({"claim": {"type": "integer", "minimum": 0}, "layer": {"type": "integer", "minimum": 0, "default": 0},
              "t0": TICK, "t1": TICK, "from": TIME, "to": TIME,
              "first": {"type": "integer", "minimum": 0, "default": 0},
              "count": {"type": "integer", "minimum": 1, "default": 200},
              "list_id": {"type": "integer", "minimum": 0}}), Server.t_rows, RO),
    "gui_measure": _tool(
        "Measure a range",
        "The measurements of a range, worked out at once in SI units (seconds, hertz, shares 0..1, the channel's "
        "unit): per line edges, frequency, high_share, period / high / low / duty (n, min, mean, max, sd); analog "
        "min, max, mean, rms, pp, rise, fall. The limits set are checked (checks, fails with their ticks). Range: "
        "scope view / selection / whole, or t0 / t1 ticks, or from / to times. `lines` narrows.",
        _obj({"scope": {"type": "string", "enum": ["view", "selection", "whole"]}, "t0": TICK, "t1": TICK,
              "from": TIME, "to": TIME, "lines": {"type": "array", "items": {"type": "string"}}}),
        Server.t_measure, RO),
    "gui_set_limit": _tool(
        "Set a pass / fail limit",
        "A limit on a line's measured quantity, typed in its unit (\"20us\", \"45 %\", \"50 kHz\", \"3.3 V\"); an "
        "empty min / max: none (both empty clears the limit). Quantities: edges, frequency, high_share, period, "
        "high, low, duty (digital); min, max, mean, rms, pp, frequency, period, rise, fall (analog). Then measures "
        "the line over `scope` (whole by default) so the checks and failures come back.",
        _obj({"line": {"type": "string"},
              "quantity": {"type": "string", "enum": ["edges", "frequency", "high_share", "period", "high", "low",
                                                      "duty", "min", "max", "mean", "rms", "pp", "rise", "fall"]},
              "min": {"type": "string", "default": ""}, "max": {"type": "string", "default": ""},
              "measure": {"type": "boolean", "default": True},
              "scope": {"type": "string", "enum": ["view", "selection", "whole"], "default": "whole"}},
             ["line", "quantity"]), Server.t_set_limit, RW),
    "gui_periods": _tool(
        "Every period of a line",
        "Every period of a digital line: statistics (period, high, low: n, min, mean, max, sd), the histogram and "
        "its outliers. " + SETUP_NOTE % "Periods" + ", e.g. [{\"Line\": \"clk\"}, {\"Scope\": \"Whole\"}].",
        _obj({"setup": {"type": "array", "items": CMD}, "timeout": {"type": "number", "default": 600}}),
        Server.t_periods, RW),
    "gui_delays": _tool(
        "Delay between two lines",
        "The delay from each edge of line A to the next edge of line B (setup / hold): statistics, histogram, a "
        "limit and its failures, rows as [from, to] ticks (first / count). " + SETUP_NOTE % "Delays" +
        ", e.g. [{\"From\": {\"line\": \"data\", \"edge\": \"Any\"}}, {\"To\": {\"line\": \"clk\", \"edge\": "
        "\"Rising\"}}, {\"LimitText\": {\"min\": \"10ns\", \"max\": \"\"}}].",
        _obj({"setup": {"type": "array", "items": CMD}, "first": {"type": "integer", "minimum": 0, "default": 0},
              "count": {"type": "integer", "minimum": 1, "default": 200},
              "timeout": {"type": "number", "default": 600}}), Server.t_delays, RW),
    "gui_pattern": _tool(
        "Search a pattern on the waveform",
        "A pattern of levels and edges on the lines (and widths, stages after one another) searched over the "
        "lines' own changes; its hits (t0, t1, at; end for stages). " + SETUP_NOTE % "Pattern" +
        ", e.g. [\"Clear\", {\"Term\": {\"line\": \"cs\", \"level\": \"Low\", \"edge\": \"None\"}}, {\"Term\": "
        "{\"line\": \"clk\", \"level\": \"X\", \"edge\": \"Rising\"}}]; run: search (waited for) before answering.",
        _obj({"setup": {"type": "array", "items": CMD}, "run": {"type": "boolean", "default": False},
              "timeout": {"type": "number", "default": 600}}), Server.t_pattern, RW),
    "gui_command": _tool(
        "Run a core command",
        "Any command the app's buttons and keys give, as the core's JSON (a name, or {\"Name\": value}); a list is "
        "applied in turn. E.g. {\"ViewTimeText\": \"1ms..2ms\"}, {\"ShowRange\": {\"t0\": 0, \"t1\": 100000}}, "
        "\"Fit\", {\"SetCursor\": {\"which\": \"A\", \"t\": 1000}}, {\"SelectRange\": {\"t0\": 0, \"t1\": 5000}}, "
        "{\"Search\": \"nack\"}, \"NextError\", {\"SetTimeBase\": \"Start\"}, \"SaveMarkers\", {\"Unsaved\": "
        "\"Discard\"}. wait: answered once the jobs it started are done (with what they made); save_to: an export "
        "or file it makes written there. gui_commands lists the catalogue.",
        _obj({"command": {"description": "A command, or a list of them."},
              "wait": {"type": "boolean", "default": False}, "timeout": {"type": "number", "default": 600},
              "save_to": {"type": "string"}, "max_chars": {"type": "integer", "default": MAX_CHARS}},
             ["command"]), Server.t_command, RW),
    "gui_screenshot": _tool(
        "A picture of the waveform",
        "A waveform view drawn as PNG (an image content): the focused view as the app shows it, or another view, "
        "a range (t0 / t1 ticks, or from / to times) and a size (width / height in points, scale pixels a point). "
        "The app draws it on its own, so it works while its window is hidden or minimised. save_to also writes "
        "the file.",
        _obj({"view": {"type": "integer", "minimum": 1}, "t0": TICK, "t1": TICK, "from": TIME, "to": TIME,
              "width": {"type": "number", "minimum": 200, "maximum": 8192},
              "height": {"type": "number", "minimum": 80, "maximum": 8192},
              "scale": {"type": "number", "minimum": 0.5, "maximum": 4},
              "save_to": {"type": "string"}}), Server.t_screenshot, RO),
    "gui_wait_event": _tool(
        "Wait for something to change",
        "Waits (up to timeout seconds) for the app's events and returns them with `next` (pass it as since to "
        "get the ones after; left out: from now). Kinds: opened, closed (a recording), analysis (done), jobs "
        "(progress), jobs_done, capture (progress), capture_end, marker, marker_removed, view (moved), confirm "
        "(a question waits), error, tabs. Each has its tab. A client that sets its log level to info or below "
        "(logging/setLevel) gets them as notifications/message too.",
        _obj({"kinds": {"type": "array", "items": {"type": "string", "enum": [
                  "opened", "closed", "analysis", "jobs", "jobs_done", "capture", "capture_end", "marker",
                  "marker_removed", "view", "confirm", "error", "tabs"]}},
              "since": {"type": "integer", "minimum": 0},
              "timeout": {"type": "number", "minimum": 0, "maximum": 300, "default": 30}}, tab=False),
        Server.t_wait_event, RO),
    "gui_commands": _tool(
        "The command catalogue",
        "The commands a user calls by name or key (id, English and Japanese labels, keys); `query` filters.",
        _obj({"query": {"type": "string"}}, tab=False), Server.t_commands, RO),
    "gui_analyze": _tool(
        "Analyze again with hints",
        "The tab's part analysed again, steered by hints (as `wireskein analyze --hint` takes them: protocols, "
        "pins {line: {protocol, role, baud}}, buses, exclude_pins, reject [{protocol, lines}], groups [[lines]]), "
        "waited for; answers with the claims.",
        _obj({"hints": {"type": "object", "default": {}}, "timeout": {"type": "number", "default": 600}}),
        Server.t_analyze, RW),
    "gui_marker": _tool(
        "Add a marker",
        "A marker at a tick (t) or a time (at: \"1.5ms\" from the part's start); with t1 / end, a span. A name, a "
        "note on it; save: the markers written to the file.",
        _obj({"t": TICK, "at": TIME, "t1": TICK, "end": TIME, "name": {"type": "string"},
              "note": {"type": "string"}, "save": {"type": "boolean", "default": False}}), Server.t_marker, RW),
    "gui_note": _tool(
        "Add a note to the recording",
        "A note appended to the recording's log (append-only, kept in the file).",
        _obj({"text": {"type": "string"}}, ["text"]), Server.t_note, RW),
    "gui_export": _tool(
        "Export a table or the analysis",
        "A table as CSV or JSON: measures (the measurements with pass / fail), limit_fails, periods (every period), "
        "delays, pattern (its hits), terminal (term: its id), list (list_id: a results list as shown); analysis: "
        "the analysis as `wireskein analyze --mode all` writes it. Returns the text (max_chars) or, with save_to, "
        "where it was written.",
        _obj({"what": {"type": "string", "enum": ["measures", "limit_fails", "periods", "delays", "pattern",
                                                  "terminal", "list", "analysis"]},
              "format": {"type": "string", "enum": ["csv", "json"], "default": "csv"},
              "list_id": {"type": "integer", "minimum": 0}, "term": {"type": "integer", "minimum": 0},
              "save_to": {"type": "string"}, "max_chars": {"type": "integer", "default": MAX_CHARS},
              "timeout": {"type": "number", "default": 600}}, ["what"]), Server.t_export, RW),
    "analyze_file": _tool(
        "Analyze a file (no app)",
        "Finds the buses in a recording and decodes them, without the app (`wireskein analyze`). Returns a summary "
        "(each part's claims: protocol, verdict, roles, params, layers with their item counts and first max_items "
        "items), or detail full: the whole wireskein-analysis/1 document (max_chars); out: the document written "
        "there.",
        _obj({"path": {"type": "string"}, "hints": {"type": "object"},
              "mode": {"type": "string", "enum": ["final", "all"], "default": "final"},
              "part": {"type": "integer", "minimum": 0},
              "window": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2,
                         "description": "[from, to] seconds from the part's start."},
              "pins": {"type": "array", "items": {"type": "string"}},
              "depth": {"type": "string", "enum": ["transport", "frames", "protocol", "device"]},
              "detail": {"type": "string", "enum": ["summary", "full"], "default": "summary"},
              "max_items": {"type": "integer", "minimum": 0, "default": 20},
              "max_chars": {"type": "integer", "default": MAX_CHARS}, "out": {"type": "string"},
              "timeout": {"type": "number", "default": 600}}, ["path"], tab=False),
        Server.t_analyze_file, {"readOnlyHint": True, "openWorldHint": False}),
    "decode_file": _tool(
        "Decode a file with a spec (no app)",
        "Decodes the buses a spec names with exactly those roles (`wireskein decode`): spec {\"buses\": "
        "[{\"protocol\", \"pins\": {role: line}, \"params\"}], \"lines\": [...]}. Summary or full as analyze_file.",
        _obj({"path": {"type": "string"}, "spec": {"type": "object"},
              "detail": {"type": "string", "enum": ["summary", "full"], "default": "summary"},
              "max_items": {"type": "integer", "minimum": 0, "default": 20},
              "max_chars": {"type": "integer", "default": MAX_CHARS}, "out": {"type": "string"},
              "timeout": {"type": "number", "default": 600}}, ["path", "spec"], tab=False),
        Server.t_decode_file, {"readOnlyHint": True, "openWorldHint": False}),
}


def serve(server: Server, stdin=None, stdout=None) -> None:
    """Messages read a line each until stdin ends; answers written a line each."""
    stdin = stdin or sys.stdin
    stdout = stdout or sys.stdout
    server.out = stdout
    for line in stdin:
        line = line.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except ValueError as e:
            out: Any = _error(None, -32700, f"not JSON: {e}")
        else:
            if isinstance(msg, list):
                out = [r for r in (server.handle(m) for m in msg) if r is not None] or None
            else:
                out = server.handle(msg)
        if out is not None:
            server.send(out)
    server.watch_events(False)


def main(argv: list | None = None, args: argparse.Namespace | None = None) -> None:
    if args is None:
        ap = argparse.ArgumentParser(prog="wireskein mcp")
        add_arguments(ap)
        args = ap.parse_args(argv)
    # answers only on stdout: text the tools' code might print goes to stderr
    out = sys.stdout
    sys.stdout = sys.stderr
    try:
        serve(Server(args.file, args.timeout), sys.stdin, out)
    finally:
        sys.stdout = out


def add_arguments(ap: argparse.ArgumentParser) -> None:
    ap.add_argument("--file", type=Path, default=None,
                    help="the desktop app's token file (default: gui-remote.json beside its gui.json, or "
                         "WIRESKEIN_GUI_REMOTE)")
    ap.add_argument("--timeout", type=float, default=30.0, help="seconds a request to the app may take (default 30; "
                    "a command that waits has its own)")


if __name__ == "__main__":
    main()
