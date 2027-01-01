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
import queue
import re
import shlex
import subprocess
import sys
import tempfile
import threading
import urllib.error
import urllib.parse
from pathlib import Path
from typing import Any, Callable

from . import __version__
from . import given, gui_remote

__all__ = ["PROMPTS", "RESOURCE_TEMPLATES", "Server", "TOOLS", "main", "serve"]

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
gui_ tool takes `tab` (an index of gui_tabs; the tab in front by default). Without the app, on a file: start with
summarize_file (the recording, the buses, how well they read, the verdict; a run's directory too), then read_items
(a bus's items a page at a time), analyze_file / decode_file (narrowed: select, window), survey_file, verify_run,
measure_file. To record: list_devices, then capture (it drives the device and writes a new file; the client may ask
the user first), which answers with the recording's summary. Resources: the app's tabs, each tab's state, claims and
picture, and a file's overview or analysis without the app (wireskein://file/survey?path=...,
wireskein://file/analysis?path=...); subscribe to one to be told when it changes, and the templates' arguments (tab,
path, mode) complete. Prompts: analyze_recording, find_pattern, check_timing.
"""

LOG_LEVELS = ("debug", "info", "notice", "warning", "error", "critical", "alert", "emergency")


class Image:
    """A tool's picture: its PNG bytes and what to say with it (JSON)."""

    def __init__(self, png: bytes, meta: dict):
        self.png = png
        self.meta = meta


class ToolError(Exception):
    """A tool that could not do what it was asked: said to the agent as the tool's result (isError)."""


class ResourceNotFound(Exception):
    """No resource (or prompt) of that name: JSON-RPC error -32002 for a resource, -32602 for a prompt."""


def _log(*a: Any) -> None:
    print("wireskein mcp:", *a, file=sys.stderr, flush=True)


def _why(p) -> str:
    """Why a command failed, as it says it: a usage error without the usage before it."""
    said = (p.stderr or p.stdout).strip()
    if p.returncode == 2 and said.startswith("usage:"):
        said = said.splitlines()[-1]
    return said[-4000:] or f"exit {p.returncode}"


# ---------------------------------------------------------------------------------------------------------------
# JSON schemas

TAB = {"type": "integer", "minimum": 0, "description": "The app's tab (an index of gui_tabs); the one in front "
       "when left out."}
TIME = {"type": "string", "description": 'A time from the part\'s start as typed: "1ms", "250 us", "0.002" (seconds).'}
WINDOW = {"type": "array", "items": {"type": ["number", "string"]}, "minItems": 2, "maxItems": 2,
          "description": "[from, to] from the part's start: seconds, or times as typed (\"1.5ms\")."}
TICK = {"type": "integer", "description": "A tick of the part (an integer)."}
PANEL = {"type": "string", "description": "One of the desktop app's panels, as the web app names them: persist, xy, "
         "spectrum, stats (the measurements table), periods, delays, pattern, measure, markers, channels, claims, "
         "search, jobs, info, run, decode, keys, capture, perf, compare, analysis, terminal-ID."}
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


def _lasts(text: str) -> float:
    """A capture's duration in seconds: as `parse_seconds`, and "10m" (or "10min"), "1h"."""
    m = re.fullmatch(r"\s*(\d+\.?\d*|\.\d+)\s*(m|min|h)\s*", str(text))
    return float(m.group(1)) * (3600.0 if m.group(2) == "h" else 60.0) if m else parse_seconds(text)


KINDS = {"string": str, "integer": int, "number": (int, float), "boolean": bool, "array": list, "object": dict}
SAID = {"string": "a text", "integer": "a whole number", "number": "a number", "boolean": "true or false",
        "array": "a list", "object": "an object"}


def _is(v: Any, kind: str) -> bool:
    return isinstance(v, KINDS[kind]) and (kind == "boolean" or not isinstance(v, bool))


def _value(name: str, schema: dict, v: Any) -> Any:
    """An argument as its schema has it. What is meant without a doubt is taken: a list or an object written as JSON
    text, names in one text ("SCL,SDA"), one item for a list of them, a number in quotes."""
    kinds = schema.get("type")
    if kinds is None:
        return v
    kinds = kinds if isinstance(kinds, list) else [kinds]
    if not any(_is(v, k) for k in kinds):
        v = _meant_value(schema, kinds, v)
        if not any(_is(v, k) for k in kinds):
            raise ToolError(f"{name}: {' or '.join(SAID[k] for k in kinds)}, not {json.dumps(v, ensure_ascii=False)}. "
                            f"{schema.get('description', '')}".rstrip(" ."))
    if isinstance(v, list) and "array" in kinds:
        items = schema.get("items") or {}
        v = [_value(f"{name}[{i}]", items, x) for i, x in enumerate(v)]
        lo, hi = schema.get("minItems", 0), schema.get("maxItems", len(v))
        if not lo <= len(v) <= hi:
            raise ToolError(f"{name}: {lo} items, not {len(v)}. {schema.get('description', '')}".strip())
    there = schema.get("enum")
    if there and v not in there:
        raise ToolError(f"{name}: no {v}{given.meant(str(v), there)} (those there are: {', '.join(map(str, there))})")
    if "minimum" in schema and _is(v, "number") and v < schema["minimum"]:
        raise ToolError(f"{name}: {schema['minimum']} at least, not {v}")
    return v


def _meant_value(schema: dict, kinds: list, v: Any) -> Any:
    if isinstance(v, str):
        for k in kinds:
            if k == "integer" and re.fullmatch(r"[-+]?\d+", v.strip()):
                return int(v)
            if k == "boolean" and v.lower() in ("true", "false"):
                return v.lower() == "true"
            try:
                got = json.loads(v)
            except ValueError:
                got = None
            if got is not None and _is(got, k) and k != "string":
                return got
        if "array" in kinds and (schema.get("items") or {}).get("type") == "string" and v.strip():
            return [x.strip() for x in v.split(",") if x.strip()]
    elif isinstance(v, float) and "integer" in kinds and v.is_integer():
        return int(v)
    elif isinstance(v, (int, float)) and not isinstance(v, bool) and "string" in kinds:
        return repr(v)
    elif isinstance(v, dict) and "array" in kinds and (schema.get("items") or {}).get("type") == "object":
        return [v]
    return v


def arguments(schema: dict, args: dict) -> dict:
    """A tool's arguments as its schema has them; one it has not is refused (the tool would pass it by without a word
    and answer something else than was asked). null: not given."""
    props = schema.get("properties") or {}
    for k in args:
        if k not in props:
            raise ToolError(f"no argument {k}{given.meant(k, props)} (those there are: {', '.join(props)})")
    missing = [k for k in schema.get("required", []) if args.get(k) is None]
    if missing:
        raise ToolError(f"missing: {', '.join(missing)}")
    return {k: _value(k, props[k], v) for k, v in args.items() if v is not None}


def _fields(fields: list, items: list) -> None:
    """The keys asked for, one of them at least in the items."""
    there = list(dict.fromkeys(k for x in items if isinstance(x, dict) for k in x))
    if there and not any(f in there for f in fields):
        raise ToolError(f"fields: no {', '.join(fields)} (those there are: {', '.join(there)})")


def _abs(p: str | None) -> str | None:
    """A path as the app (another working directory) needs it."""
    return None if p is None else os.path.abspath(os.path.expanduser(p))


def _to(p: str | None, a: dict) -> str | None:
    """Where an answer is saved (none: nowhere): not over a recording, which would be lost, nor over another file unless
    `overwrite` says so."""
    from . import _fileformat
    if not p:
        return None
    if (at := Path(_abs(p))).is_file() and _fileformat.sniff(at) not in (None, "csv"):
        raise ToolError(f"{at} is a recording: it is not written over, name another file")
    if at.exists() and not a.get("overwrite"):
        raise ToolError(f"{at} is there already: another path, or overwrite true")
    return str(at)


def _known(d: dict, keys, what: str) -> None:
    """Every key of an object is one of these."""
    for k in d:
        if k not in keys:
            raise ToolError(f"{what}: no {k}{given.meant(k, list(keys))} (those there are: {', '.join(keys)})")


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


def _rows(v: Any) -> list:
    """A layer's items as rows: a list as it is, a layer in columns ({"s": [...], "hex": ...}) a row an item."""
    if isinstance(v, list):
        return v
    if isinstance(v, dict):
        key = "s" if isinstance(v.get("s"), list) else "t" if isinstance(v.get("t"), list) else None
        if key is None:
            return [v]
        n = len(v[key])
        rows = [{} for _ in range(n)]
        for k, col in v.items():
            if isinstance(col, list) and len(col) == n:
                for i in range(n):
                    rows[i][k] = col[i]
            elif k == "hex" and isinstance(col, str) and len(col) >= 2 * n:
                for i in range(n):
                    rows[i]["hex"] = col[2 * i:2 * i + 2]
        return rows
    return []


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
                                       "reading", "device", "bus", "reads_as") if k in c}
                e["layers"] = _layers(c.get("result") if "result" in c else c.get("layers"), max_items)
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
        # the command line a request waits for, and whether the request was cancelled
        self._child: subprocess.Popen | None = None
        self._gone = False
        # the app's events, followed from a thread of their own while something needs them: sent as
        # notifications/message while the client's log level lets "info" through (`watch_kinds`: those kinds only),
        # told as notifications/resources/updated for the resources subscribed to, and as
        # notifications/resources/list_changed once the client is initialized
        self._watching: threading.Event | None = None
        self.watch_kinds: list | None = None
        self._log_events = False
        self._initialized = False
        self.subscribed: set = set()
        # the files subscribed to, looked at every FILE_POLL seconds: their stamps (mtime, size) last seen
        self._file_stamps: dict = {}
        self._files_thread: threading.Event | None = None
        # the files' overviews and analyses read as resources, by (what, path, mode, mtime, size)
        self._file_docs: dict = {}
        # whether the app answers (None: not asked yet): the tools and prompts that need it are listed while it does,
        # notifications/tools/list_changed and prompts/list_changed sent when that changes (`_app_seen`)
        self._app_up: bool | None = None

    def send(self, msg: Any) -> None:
        if self.out is None:
            return
        with self._lock:
            self.out.write(json.dumps(msg, ensure_ascii=False) + "\n")
            self.out.flush()

    def watch_events(self, on: bool) -> None:
        """The app's events sent to the client as `notifications/message` (logger "wireskein.events", level info,
        data: the event), or no more."""
        self._log_events = on
        self._follow()

    def _follow(self) -> None:
        """The app's events followed while the log, a subscription to the app's resources or the list's changes
        need them; no more once none does."""
        want = self._log_events or self._initialized or any(u.startswith("wireskein://app/") for u in self.subscribed)
        if want and self._watching is not None:
            return
        if self._watching is not None:
            self._watching.set()
            self._watching = None
        if not want:
            return
        stop = threading.Event()
        self._watching = stop

        def run() -> None:
            since = None
            while not stop.is_set():
                try:
                    r = self.app().events(since=since, timeout=20)
                except (ToolError, gui_remote.RemoteError, OSError, ValueError):
                    # the app not serving (yet): asked again in a while
                    self._client = None
                    self._app_seen(False)
                    if stop.wait(APP_RETRY):
                        return
                    continue
                self._app_seen(True)
                since = r.get("next", since)
                for e in r.get("events", []):
                    if stop.is_set():
                        return
                    self.on_event(e)

        threading.Thread(target=run, name="wireskein-mcp-events", daemon=True).start()

    def _app_seen(self, up: bool) -> None:
        """Whether the app answers, as last seen: the client told that the tools and prompts listed changed when it
        starts or stops answering (once initialized)."""
        was, self._app_up = self._app_up, up
        if was is not None and was != up and self._initialized:
            self.send({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"})
            self.send({"jsonrpc": "2.0", "method": "notifications/prompts/list_changed"})

    def app_up(self) -> bool:
        """Whether the app answers: as last seen, else asked now (its `/api/info`, briefly)."""
        if self._app_up is None:
            try:
                self.app().request("GET", "/api/info", timeout=2)
                up = True
            except (ToolError, gui_remote.RemoteError, OSError, ValueError):
                self._client = None
                up = False
            self._app_seen(up)
        return bool(self._app_up)

    def on_event(self, e: dict) -> None:
        """An event of the app told the client: as a log message, the resources it changed that were subscribed to,
        the resources' list when it changed what is listed."""
        kind = e.get("kind") if isinstance(e, dict) else None
        if self._log_events and (not self.watch_kinds or kind in self.watch_kinds):
            self.send({"jsonrpc": "2.0", "method": "notifications/message",
                       "params": {"level": "info", "logger": "wireskein.events", "data": e}})
        tab = e.get("tab") if isinstance(e, dict) else None
        whats = EVENT_RESOURCES.get(kind, ())
        for uri in sorted(self.subscribed):
            if uri == "wireskein://app/tabs":
                hit = kind in LIST_EVENTS or kind == "capture_end"
            else:
                m = re.fullmatch(r"wireskein://app/tab/(\d+)/(\w+)", uri)
                hit = bool(m) and m.group(2) in whats and (not isinstance(tab, int) or int(m.group(1)) == tab)
            if hit:
                self.send({"jsonrpc": "2.0", "method": "notifications/resources/updated", "params": {"uri": uri}})
        if self._initialized and kind in LIST_EVENTS:
            self.send({"jsonrpc": "2.0", "method": "notifications/resources/list_changed"})

    # ---- subscriptions
    def subscribe(self, uri: str, on: bool) -> None:
        """A resource subscribed to (or no more): the app's told by its events, a file's by its stamp on the disk.
        ResourceNotFound: no such resource."""
        if not resource_known(uri):
            raise ResourceNotFound(uri)
        if on:
            self.subscribed.add(uri)
            if uri.startswith("wireskein://file/"):
                self._file_stamps[uri] = _stamp(_file_path(uri))
        else:
            self.subscribed.discard(uri)
            self._file_stamps.pop(uri, None)
        self._follow()
        self._follow_files()

    def _follow_files(self) -> None:
        """The files subscribed to looked at every FILE_POLL seconds while there are any."""
        want = any(u.startswith("wireskein://file/") for u in self.subscribed)
        if want == (self._files_thread is not None):
            return
        if not want:
            self._files_thread.set()
            self._files_thread = None
            return
        stop = threading.Event()
        self._files_thread = stop

        def run() -> None:
            while not stop.wait(FILE_POLL):
                self.files_changed()

        threading.Thread(target=run, name="wireskein-mcp-files", daemon=True).start()

    def files_changed(self) -> list:
        """The files subscribed to that changed since last looked at, told the client (their URIs)."""
        out = []
        for uri in sorted(u for u in self.subscribed if u.startswith("wireskein://file/")):
            st = _stamp(_file_path(uri))
            if st != self._file_stamps.get(uri):
                self._file_stamps[uri] = st
                out.append(uri)
                self.send({"jsonrpc": "2.0", "method": "notifications/resources/updated", "params": {"uri": uri}})
        return out

    def stop(self) -> None:
        """Every thread of its own let go."""
        self._log_events = self._initialized = False
        self.subscribed.clear()
        self._follow()
        self._follow_files()

    # ---- completion
    def complete(self, ref: dict, name: str, value: str) -> list:
        """The values an argument of a resource template or a prompt may take that start as typed."""
        if ref.get("type") == "ref/resource":
            tpl = ref.get("uri")
            if not any(t["uriTemplate"] == tpl for t in RESOURCE_TEMPLATES):
                raise ResourceNotFound(str(tpl))
        elif ref.get("type") == "ref/prompt":
            p = PROMPTS.get(ref.get("name"))
            if p is None or not any(x["name"] == name for x in p["arguments"]):
                raise ResourceNotFound(str(ref.get("name")))
        else:
            raise ValueError("ref: ref/resource or ref/prompt")
        if name == "tab":
            vals = [str(t["index"]) for t in self._tabs() if isinstance(t.get("index"), int)]
        elif name == "path":
            vals = [f for f in (t.get("file") for t in self._tabs()) if isinstance(f, str) and f]
            vals += [v for v in complete_path(value) if v not in vals]
        elif name == "mode":
            vals = ["final", "all"]
        elif name == "quantity":
            vals = ["period", "high", "low", "duty", "frequency"]
        elif name == "lines":
            vals = []
            for t in self._tabs():
                if t.get("front"):
                    try:
                        st = self.req("GET", "/api/state", {"tab": t.get("index")}, timeout=min(self.timeout, 3.0))
                        vals = list((st.get("recording") or {}).get("lines") or [])
                    except ToolError:
                        pass
        else:
            vals = []
        return [v for v in vals if v.startswith(value)]

    def _tabs(self) -> list:
        """The app's tabs, or none when it does not answer."""
        try:
            tabs = self.req("GET", "/api/tabs", timeout=min(self.timeout, 3.0))
        except ToolError:
            return []
        return [t for t in tabs if isinstance(t, dict)] if isinstance(tabs, list) else []

    # ---- the app
    def app(self) -> gui_remote.Client:
        if self._client is None:
            try:
                self._client = gui_remote.connect(self.file, timeout=self.timeout)
            except gui_remote.RemoteError as e:
                raise ToolError(f"the desktop app is not serving its API ({e.message})") from None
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
            body["save_to"] = save_to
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
                         save_to=_to(a.get("save_to"), a))
        if isinstance(r, dict) and (r.get("outcomes") or r.get("deliveries")):
            r = dict(r)
            texts = _texts(r, int(a.get("max_chars", MAX_CHARS)))
            r.pop("outcomes", None)
            r.pop("deliveries", None)
            r["results"] = texts
        return r

    def t_screenshot(self, a: dict) -> Any:
        to = _to(a.get("save_to"), a)
        q = {"view": a.get("view"), "t0": a.get("t0"), "t1": a.get("t1"), "from": a.get("from"),
             "to": a.get("to"), "width": a.get("width"), "height": a.get("height"), "scale": a.get("scale"),
             "tab": a.get("tab"), "panel": a.get("panel")}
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
        if to:
            Path(to).write_bytes(raw)
            meta["saved"] = to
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
        from .cli import parse_hint
        h = a.get("hints") or {}
        try:
            h = parse_hint(h if isinstance(h, str) else json.dumps(h))
        except ValueError as e:                     # a protocol there is not: no bus found would be said of it
            raise ToolError(str(e).removeprefix("--hint: ")) from None
        r = self.command([{"Analyze": {"hints": h}}], a.get("tab"), wait=True,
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
        if a.get("line") and marker is not None:
            self.command([{"SetMarkerLine": {"id": marker["id"], "line": a["line"]}}], tab)
            marker = dict(marker, line=a["line"])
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
                         save_to=_to(a.get("save_to"), a))
        out = _texts(r, int(a.get("max_chars", MAX_CHARS)))
        failed = [o for o in out if o.get("kind") == "failed"]
        if failed and not any("chars" in o or "size" in o for o in out):
            raise ToolError(f"the export failed: {failed[0].get('error')}")
        return {"ok": True, "exports": out}

    # ---- without the app
    def cli(self) -> list:
        # (-P: a `wireskein` in the directory the server was started in is not taken for this one)
        env = os.environ.get("WIRESKEIN_MCP_CLI")
        return shlex.split(env) if env else [sys.executable, "-P", "-m", "wireskein"]

    def _cli(self, args: list, timeout: float) -> subprocess.CompletedProcess:
        cmd = self.cli() + args
        try:
            p = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
                                 stdin=subprocess.DEVNULL)
        except OSError as e:
            raise ToolError(f"the command line could not run: {e}") from None
        with p:
            self._child = p
            if self._gone:                                      # (cancelled just before)
                p.kill()
            try:
                out, err = p.communicate(timeout=timeout)
            except subprocess.TimeoutExpired:
                p.kill()
                p.communicate()
                raise ToolError(f"not done in {timeout:g} s (timeout)") from None
            finally:
                self._child = None
        return subprocess.CompletedProcess(cmd, p.returncode, out, err)

    def begin(self) -> None:
        """A request begun: none of it is cancelled yet."""
        self._gone = False

    def let_go(self) -> None:
        """The request running was cancelled: the program it waits for is stopped."""
        self._gone = True
        if (p := self._child) is not None:
            p.kill()

    def _cli_json(self, args: list, timeout: float) -> tuple[Any, str, list]:
        """The command line run with `args`: its JSON document, its output as written and its notes (stderr). Exit
        1 with a document on stdout is an answer (a recording that lost data: its INCOMPLETE lines in the notes; a
        summary whose verdict fails); without one, an error."""
        p = self._cli(args, timeout)
        doc = None
        if p.returncode in (0, 1):
            try:
                doc = json.loads(p.stdout)
            except ValueError:
                if p.returncode == 0:
                    raise ToolError("the command line's output is not JSON: " + p.stdout[:400]) from None
        if doc is None:
            raise ToolError(_why(p))
        return doc, p.stdout, [ln for ln in p.stderr.splitlines() if ln.strip()]

    def _run_cli(self, args: list, a: dict) -> Any:
        to = _to(a.get("out"), a)
        doc, stdout, notes = self._cli_json(args, float(a.get("timeout", 600)))
        if to:
            Path(to).write_text(stdout, encoding="utf-8")
        if a.get("detail") == "full":
            text, cut = _truncate(stdout, int(a.get("max_chars", MAX_CHARS)))
            if not cut:
                return {"document": doc, "notes": notes, "saved": _abs(a.get("out"))}
            return {"document_text": text, "truncated": f"the first {len(text)} of {len(stdout)} characters "
                    "(`out` writes it all)", "notes": notes, "saved": _abs(a.get("out"))}
        return {"summary": summarize(doc, int(a.get("max_items", 20))), "notes": notes, "saved": _abs(a.get("out"))}

    @staticmethod
    def _narrow(a: dict) -> list:
        """The command line's arguments for what narrows a reading: hints, part, window, pins, thresholds, segment."""
        args = []
        if a.get("hints"):
            h = a["hints"]                                       # (names, JSON or `saved` as --hint takes them)
            args += [f"--hint={h if isinstance(h, str) else json.dumps(h, ensure_ascii=False)}"]
        if a.get("part") is not None:
            args += ["--part", str(int(a["part"]))]
        if a.get("window"):
            args += ["--window", *(repr(parse_seconds(x)) for x in a["window"])]
        if a.get("pins"):
            args += ["--pins", ",".join(a["pins"])]
        th = a.get("threshold") or {}
        for name, v in (th.items() if isinstance(th, dict) else ()):
            v = ",".join(map(str, v)) if isinstance(v, (list, tuple)) else str(v)
            args += ["--threshold", f"{name}={v}"]
        if a.get("segment"):
            args += ["--segment", str(a["segment"])]
        return args

    def t_analyze_file(self, a: dict) -> Any:
        mode = "select" if a.get("select") else a.get("mode", "final")
        args = ["analyze", _abs(a["path"]), "--mode", mode, *self._narrow(a)]
        if a.get("select"):
            if bad := next((x for x in a["select"] if str(x).startswith("-")), None):
                raise ToolError(f"select: {bad} is no PROTOCOL.LAYER")
            args += ["--select", *a["select"]]
        if a.get("depth"):
            args += ["--depth", a["depth"]]
        return self._run_cli(args, a)

    def t_summarize_file(self, a: dict) -> Any:
        """`wireskein summary --json`: the recording's (or a run's) wireskein-summary/1."""
        args = ["summary", _abs(a["path"]), "--json"]
        if a.get("allow_unchecked"):
            args.append("--allow-unchecked")
        doc, _, notes = self._cli_json(args + self._narrow({k: a.get(k) for k in ("hints", "part", "window", "pins", "threshold")}),
                                       float(a.get("timeout", 600)))
        notes = [n for n in notes if not n.startswith(("INCOMPLETE", "  after part", "  ..."))]
        return {**doc, **({"notes": notes} if notes else {})}

    def t_list_devices(self, a: dict) -> Any:
        """`wireskein capture --list`: the devices seen now."""
        p = self._cli(["capture", "--list", *([f"--source={a['source']}"] if a.get("source") else [])],
                      float(a.get("timeout", 60)))
        if p.returncode:
            raise ToolError(_why(p))
        rows = [ln.split("\t", 1) for ln in p.stdout.splitlines() if ln.strip()]
        notes = [ln for ln in p.stderr.splitlines() if ln.strip()]
        return {"devices": [{"source": r[0], "label": r[1] if len(r) > 1 else ""} for r in rows],
                **({"notes": notes} if notes else {})}

    def t_capture(self, a: dict) -> Any:
        """`wireskein capture`: a recording taken into a new file, then its summary."""
        out = Path(_abs(a["path"]))
        if out.exists() and not a.get("overwrite"):
            raise ToolError(f"{out} is there already: another path, or overwrite true")
        if not out.parent.is_dir():
            raise ToolError(f"no directory {out.parent}")
        args = ["capture", *self._capture_args(a, out)]
        beside = []                                             # the devices taken at the same time
        for d in a.get("together") or []:
            if not (isinstance(d, dict) and d.get("source") and d.get("path")):
                raise ToolError("together: each device's source and path, with its own channels, rate and so on")
            _known(d, ("source", "path", *CAPTURE_OPTIONS), "together")
            to = Path(_abs(d["path"]))
            if to.exists() and not a.get("overwrite"):
                raise ToolError(f"{to} is there already: another path, or overwrite true")
            beside.append(to)
            args += ["--and", *self._capture_args(d, to)]
        # (the command line ends by itself, at its own timeout: this one is for a command that hangs)
        long = [_lasts(d["duration"]) for d in (a, *(a.get("together") or [])) if d.get("duration")]
        wait = float(a.get("timeout") or 10) + max(long, default=0)
        p = self._cli(args, wait + 120)
        said = [ln for ln in (p.stdout + "\n" + p.stderr).splitlines() if ln.strip()]
        lost = any(ln.startswith("INCOMPLETE") for ln in said)
        if p.returncode and not (lost and out.exists()):
            raise ToolError(_why(p))
        r = {"path": str(out), "complete": not lost, "said": said}
        if a.get("summary", True):
            try:
                r["summary"] = self.t_summarize_file({"path": str(out)})
            except ToolError as e:                              # (the recording is there all the same)
                r["summary_error"] = str(e)
        if beside:
            r["together"] = [str(to) for to in beside]
        return r

    @staticmethod
    def _capture_args(a: dict, out: Path) -> list[str]:
        """One device's options of `wireskein capture`."""
        if not (a.get("channels") or a.get("analog") or str(a["source"]).partition(":")[0] in OWN_LINES):
            raise ToolError("channels (or analog): which of the device's lines to take, e.g. {\"SCL\": \"D0\"}")
        kind, _, query = str(a["source"]).partition("?")
        if kind.startswith("sigrok:") and re.search(r"(^|&)cli=[^&]*[/\\]", query):
            raise ToolError(f"{a['source']}: a program is not run by its path from here; cli= the name of one the user "
                            "has set up (the app's settings, or the tools file)")
        args = [f"--source={a['source']}", f"--output={out}"]
        for k in CAPTURE_OPTIONS:
            v = a.get(k)
            if v is None or v == "" or v == {} or v == []:
                continue
            if isinstance(v, dict):                             # {name: line}
                v = ",".join(f"{n}={i}" for n, i in v.items())
            elif isinstance(v, (list, tuple)):
                v = ",".join(map(str, v))
            args.append(f"--{k.replace('_', '-')}={v}")
        return args

    def t_gui_summary(self, a: dict) -> Any:
        return self.req("GET", "/api/summary", {"tab": a.get("tab")})

    def t_verify_run(self, a: dict) -> Any:
        """`wireskein verify --json`: the report, only what is not OK by default."""
        with tempfile.TemporaryDirectory() as d:
            out = Path(d) / "report.json"
            args = ["verify", _abs(a["path"]), "--json", str(out)]
            if a.get("checks") is not None:          # one capture against a list of checks
                args += [f"--checks={json.dumps(a['checks'], ensure_ascii=False)}"]
            p = self._cli(args, float(a.get("timeout", 600)))
            if not out.exists():
                raise ToolError(_why(p))
            rep = json.loads(out.read_text(encoding="utf-8"))
        s = rep.get("summary") or {}
        allow = bool(a.get("allow_unchecked"))
        results = rep.get("results") or []
        if a.get("detail", "summary") != "full":
            results = [r for r in results if r.get("status") != "ok"]
        fields = a.get("fields")
        if fields:
            _fields(fields, results)
            results = [{k: r[k] for k in fields if k in r} for r in results]
        notes = [ln for ln in p.stderr.splitlines() if ln.startswith("note:")]
        return {"run": rep.get("run"), "summary": s,
                "passed": not (s.get("ng") or (s.get("unchecked") and not allow)), "results": results,
                **({"notes": notes} if notes else {})}

    def t_read_items(self, a: dict) -> Any:
        """A claim's layer's items, a page at a time: {"total", "first", "items"}."""
        name = a.get("layer")                          # (none: the claim's final layer, what the summary counts)
        args = ["analyze", _abs(a["path"]), "--mode", "final" if name is None else "all"]
        lo, hi = a.get("from"), a.get("to")
        w = None
        if lo is not None or hi is not None:
            w = [parse_seconds(lo) if lo is not None else 0.0, parse_seconds(hi) if hi is not None else 1e9]
        args += self._narrow({**{k: a.get(k) for k in ("hints", "part", "pins", "threshold")}, "window": w})
        doc, _, _ = self._cli_json(args, float(a.get("timeout", 600)))
        parts = doc.get("parts") or []
        want = a.get("part")
        p = next((x for x in parts if want is None or x.get("part") == want), None)
        claims = (p or {}).get("claims") or []
        k = int(a.get("claim", 0))
        if not 0 <= k < len(claims):
            there = ", ".join(f"{i} {x.get('protocol')}({', '.join(map(str, (x.get('roles') or {}).values()))})"
                              for i, x in enumerate(claims))
            raise ToolError(f"claim {k}: " + (f"the part's are {there}" if there else "no bus was found in the part"))
        c = claims[k]
        lay = {**(c.get("layers") or {}), **(c.get("result") or {})}
        if name not in lay:
            names = [n for n, v in lay.items() if isinstance(v, (list, dict))]
            if name is None and names:
                name = next((n for n in names if n != "errors"), names[0])
            elif name is None:
                raise ToolError(f"claim {k}: nothing was read of it at its last layer: name a layer, bits or frames")
            else:
                raise ToolError(f"layer {name!r}{given.meant(str(name), names)}: the claim's layers are "
                                f"{', '.join(names)}")
        items = _rows(lay[name])
        first, count = int(a.get("first", 0)), int(a.get("count", 50))
        page = items[first:first + count]
        fields = a.get("fields")
        if fields:
            _fields(fields, page)
            page = [{f: x[f] for f in fields if f in x} if isinstance(x, dict) else x for x in page]
        return {"claim": k, "protocol": c.get("protocol"), "layer": name, "total": len(items), "first": first,
                "items": page}

    def t_survey_file(self, a: dict) -> Any:
        args = ["survey", _abs(a["path"]), "--json", "--bins", str(int(a.get("bins", 20))),
                "--top", str(int(a.get("top", 5)))]
        if a.get("pins"):
            args += ["--pins", ",".join(a["pins"])]
        if a.get("part") is not None:
            args += ["--part", str(int(a["part"]))]
        doc, _, notes = self._cli_json(args, float(a.get("timeout", 600)))
        return {**doc, **({"notes": notes} if notes else {})}

    def t_measure_file(self, a: dict) -> Any:
        """`wireskein measure --json`: the measurements a recording keeps, worked out, with their limits."""
        args = ["measure", _abs(a["path"]), "--json"]
        if a.get("part") is not None:
            args += ["--part", str(int(a["part"]))]
        for k in ("from", "to"):
            if a.get(k) is not None:
                args += [f"--{k}", repr(parse_seconds(a[k]))]
        if a.get("sections"):
            args.append("--sections")
        if a.get("section"):
            args += ["--section", a["section"]]
        if a.get("setup"):
            if not os.path.isfile(_abs(a["setup"])):
                raise ToolError(f"setup: {_abs(a['setup'])}: no such file")
            args += ["--setup", _abs(a["setup"])]
        doc, _, notes = self._cli_json(args, float(a.get("timeout", 600)))
        if not (doc.get("items") or doc.get("sections")) and not a.get("setup"):
            notes = [*notes, "the recording keeps no measurements: setup names a file of them "
                             "(wireskein-view-measures/1), or the desktop app sets them up"]
        return {**doc, **({"notes": notes} if notes else {})}

    def t_decode_file(self, a: dict) -> Any:
        spec = a["spec"]
        if isinstance(spec, str):                                    # (as --spec takes it: `i2c(SCL,SDA)`)
            return self._run_cli(["decode", _abs(a["path"]), f"--spec={spec}"], a)
        with tempfile.NamedTemporaryFile("w", suffix=".json", delete=False, encoding="utf-8") as f:
            json.dump(spec, f)
        try:
            return self._run_cli(["decode", _abs(a["path"]), "--spec", "@" + f.name], a)
        finally:
            os.unlink(f.name)

    # ---- resources (what an agent may read without a tool: the app's tabs, a tab's state / claims / picture,
    #      a file's overview and analysis)
    def resources(self) -> list:
        """The resources there are now: the app's tabs and, while the app answers, each tab's state, claims and
        picture and its file's overview and analysis."""
        out = [{"uri": "wireskein://app/tabs", "name": "tabs", "title": "The app's tabs",
                "description": "The desktop app's tabs and the app (gui_tabs as a resource).",
                "mimeType": "application/json"}]
        try:
            tabs = self.req("GET", "/api/tabs", timeout=min(self.timeout, 3.0))
        except ToolError:
            return out
        files = set()
        for t in tabs if isinstance(tabs, list) else []:
            i = t.get("index") if isinstance(t, dict) else None
            if not isinstance(i, int):
                continue
            title = t.get("title") or t.get("name") or f"tab {i}"
            for what, mime, desc in (("state", "application/json", "what the tab shows: view, cursors, selection, "
                                      "markers, the recording"),
                                     ("claims", "application/json", "the analysis's claims (the buses found)"),
                                     ("screenshot", "image/png", "a picture of the waveform as shown")):
                out.append({"uri": f"wireskein://app/tab/{i}/{what}", "name": f"tab-{i}-{what}",
                            "title": f"{title}: {what}", "description": f"Tab {i} ({title}): {desc}.",
                            "mimeType": mime})
            f = t.get("file")
            if isinstance(f, str) and f and f not in files:
                files.add(f)
                for what, desc in FILE_RESOURCES.items():
                    out.append({"uri": file_uri(what, f), "name": f"{what}-{Path(f).name}",
                                "title": f"{Path(f).name}: {what}", "description": f"{f}: {desc}.",
                                "mimeType": "application/json"})
        return out

    def read_resource(self, uri: str) -> list:
        """A resource's contents ([{uri, mimeType, text | blob}]). ResourceNotFound: no such resource; ToolError:
        it could not be read."""
        u = urllib.parse.urlsplit(uri)
        if u.scheme != "wireskein":
            raise ResourceNotFound(uri)
        parts = [p for p in u.path.split("/") if p]
        if u.netloc == "app":
            if parts == ["tabs"]:
                return [_json_content(uri, self.t_tabs({}))]
            if len(parts) == 3 and parts[0] == "tab" and parts[1].isdigit():
                tab = int(parts[1])
                if parts[2] == "state":
                    return [_json_content(uri, self.req("GET", "/api/state", {"tab": tab}))]
                if parts[2] == "claims":
                    return [_json_content(uri, self.req("GET", "/api/claims", {"tab": tab}))]
                if parts[2] == "screenshot":
                    img = self.t_screenshot({"tab": tab})
                    return [{"uri": uri, "mimeType": "image/png", "blob": base64.b64encode(img.png).decode("ascii")}]
        if u.netloc == "file" and len(parts) == 1 and parts[0] in FILE_RESOURCES:
            q = urllib.parse.parse_qs(u.query)
            path = (q.get("path") or [None])[0]
            if not path:
                raise ToolError(f"{uri}: ?path= is needed (the recording's file)")
            return [_json_content(uri, self.file_doc(parts[0], _abs(path), (q.get("mode") or ["final"])[0]))]
        raise ResourceNotFound(uri)

    def file_doc(self, what: str, path: str, mode: str = "final") -> Any:
        """A file's overview (survey) or its analysis's summary, kept while the file stays as it was."""
        try:
            st = os.stat(path)
        except OSError as e:
            raise ToolError(f"{path}: {e.strerror}") from None
        key = (what, path, mode, st.st_mtime_ns, st.st_size)
        if key in self._file_docs:
            return self._file_docs[key]
        if what == "survey":
            doc, _, _ = self._cli_json(["survey", "--json", "--bins", "20", "--top", "5", path], 600)
            v = _shorten(doc, 20)
        else:
            if mode not in ("final", "all"):
                raise ToolError("mode: final or all")
            doc, _, notes = self._cli_json(["analyze", "--mode", mode, path], 600)
            v = {"summary": summarize(doc), "notes": notes}
        self._file_docs[key] = v
        return v

    # ---- prompts
    def get_prompt(self, name: str, args: dict) -> dict:
        p = PROMPTS.get(name)
        if p is None:
            raise ResourceNotFound(name)
        missing = [x["name"] for x in p["arguments"] if x.get("required") and not args.get(x["name"])]
        if missing:
            raise ToolError(f"missing: {', '.join(missing)}")
        return {"description": p["description"],
                "messages": [{"role": "user", "content": {"type": "text",
                                                          "text": prompt_text(p["text"], args)}}]}

    # ---- JSON-RPC
    def handle(self, msg: Any) -> dict | None:
        """One message: its answer (None for a notification)."""
        if not isinstance(msg, dict) or msg.get("jsonrpc") != "2.0" or not isinstance(msg.get("method"), str):
            return _error(msg.get("id") if isinstance(msg, dict) else None, -32600, "not a JSON-RPC 2.0 request")
        mid = msg.get("id")
        method = msg["method"]
        params = msg.get("params") or {}
        if "id" not in msg:              # a notification: nothing answered
            if method == "notifications/initialized":
                # the resources' list's changes told from now on
                self._initialized = True
                self._follow()
            return None
        try:
            if method == "initialize":
                v = params.get("protocolVersion")
                self.protocol = v if v in PROTOCOL_VERSIONS else DEFAULT_PROTOCOL
                return _result(mid, {
                    "protocolVersion": self.protocol,
                    "capabilities": {"tools": {"listChanged": True}, "logging": {}, "completions": {},
                                     "resources": {"subscribe": True, "listChanged": True},
                                     "prompts": {"listChanged": True}},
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
                # (the app's tools while it answers; the files' always - a call is taken whatever was listed)
                up = self.app_up()
                return _result(mid, {"tools": [
                    {"name": n, "title": t["title"], "description": t["description"],
                     "inputSchema": t["schema"], "annotations": t.get("annotations", {})}
                    for n, t in TOOLS.items() if up or not needs_app(n)]})
            if method == "tools/call":
                if not isinstance(params, dict) or not isinstance(params.get("name"), str):
                    return _error(mid, -32602, "tools/call needs name")
                args = params.get("arguments") or {}
                if not isinstance(args, dict):
                    return _error(mid, -32602, "arguments: an object")
                tool = TOOLS.get(params["name"])
                if tool is None:
                    name = params["name"]
                    return _result(mid, _tool_result(
                        {"error": f"no tool {name}{given.meant(name, TOOLS)} (those there are: {', '.join(TOOLS)})"},
                        True))
                return _result(mid, self.call(tool, args))
            if method == "resources/list":
                return _result(mid, {"resources": self.resources()})
            if method == "resources/templates/list":
                return _result(mid, {"resourceTemplates": RESOURCE_TEMPLATES})
            if method == "resources/read":
                uri = params.get("uri") if isinstance(params, dict) else None
                if not isinstance(uri, str):
                    return _error(mid, -32602, "resources/read needs uri")
                try:
                    return _result(mid, {"contents": self.read_resource(uri)})
                except ResourceNotFound:
                    return {"jsonrpc": "2.0", "id": mid,
                            "error": {"code": -32002, "message": "Resource not found", "data": {"uri": uri}}}
                except ToolError as e:
                    return _error(mid, -32603, str(e))
            if method in ("resources/subscribe", "resources/unsubscribe"):
                uri = params.get("uri") if isinstance(params, dict) else None
                if not isinstance(uri, str):
                    return _error(mid, -32602, f"{method} needs uri")
                try:
                    self.subscribe(uri, method == "resources/subscribe")
                except ResourceNotFound:
                    return {"jsonrpc": "2.0", "id": mid,
                            "error": {"code": -32002, "message": "Resource not found", "data": {"uri": uri}}}
                return _result(mid, {})
            if method == "completion/complete":
                ref = params.get("ref") if isinstance(params, dict) else None
                arg = params.get("argument") if isinstance(params, dict) else None
                if not isinstance(ref, dict) or not isinstance(arg, dict) or not isinstance(arg.get("name"), str):
                    return _error(mid, -32602, "completion/complete needs ref and argument {name, value}")
                try:
                    vals = self.complete(ref, arg["name"], str(arg.get("value") or ""))
                except (ResourceNotFound, ValueError) as e:
                    return _error(mid, -32602, f"nothing to complete: {e}")
                return _result(mid, {"completion": {"values": vals[:100], "total": len(vals),
                                                    "hasMore": len(vals) > 100}})
            if method == "prompts/list":
                up = self.app_up()
                return _result(mid, {"prompts": [
                    {"name": n, "title": p["title"], "description": p["description"], "arguments": p["arguments"]}
                    for n, p in PROMPTS.items() if up or not p.get("app")]})
            if method == "prompts/get":
                name = params.get("name") if isinstance(params, dict) else None
                args = (params.get("arguments") or {}) if isinstance(params, dict) else {}
                if not isinstance(name, str) or not isinstance(args, dict):
                    return _error(mid, -32602, "prompts/get needs name (and arguments: an object)")
                try:
                    return _result(mid, self.get_prompt(name, args))
                except ResourceNotFound:
                    return _error(mid, -32602, f"no prompt {name}")
                except ToolError as e:
                    return _error(mid, -32602, str(e))
            return _error(mid, -32601, f"no method {method}")
        except Exception as e:           # noqa: BLE001 - an answer, whatever happened
            _log(f"{method}: {type(e).__name__}: {e}")
            return _error(mid, -32603, f"{type(e).__name__}: {e}")

    def call(self, tool: dict, args: dict) -> dict:
        try:
            v = tool["fn"](self, arguments(tool["schema"], args))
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

def needs_app(tool: str) -> bool:
    """Whether a tool asks the desktop app (`gui_*`): listed while the app answers."""
    return tool.startswith("gui_")


# how often the app is asked again while it does not answer (seconds)
APP_RETRY = float(os.environ.get("WIRESKEIN_MCP_APP_RETRY") or 5.0)

RO = {"readOnlyHint": True, "openWorldHint": False}
RW = {"readOnlyHint": False, "destructiveHint": False, "openWorldHint": False}
OVERWRITE = {"type": "boolean", "default": False, "description": "Replace a file that is there."}

# what `capture` hands to the command line's options of the same names
# the kinds that say themselves what they take when not told (their lines, rate, length)
OWN_LINES = ("demo", "scope", "meter", "readings")
CAPTURE_OPTIONS = ("channels", "analog", "rate", "samples", "analog_rate", "analog_samples", "mode", "duration",
                   "segments", "trigger", "pretrigger", "soft_trigger", "post", "threshold", "on_loss", "timeout",
                   "note")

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
    "gui_summary": _tool(
        "Summary of the tab's results",
        "The summary the app's Summary panel shows (wireskein-summary/1, as summarize_file's): the recording, the "
        "buses found, how well they read, the verdict (a run open, the measurements' limits, the protocol tables).",
        _obj({}), Server.t_gui_summary, RO),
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
              "save_to": {"type": "string"}, "overwrite": OVERWRITE,
              "max_chars": {"type": "integer", "default": MAX_CHARS}},
             ["command"]), Server.t_command, RW),
    "gui_screenshot": _tool(
        "A picture of the waveform",
        "A waveform view drawn as PNG (an image content): the focused view as the app shows it, or another view, "
        "a range (t0 / t1 ticks, or from / to times) and a size (width / height in points, scale pixels a point); "
        "panel draws one of the app's panels instead (persist, xy, spectrum, stats, ...: the names as the web app's). "
        "The app draws it on its own, so it works while its window is hidden or minimised. save_to also writes "
        "the file.",
        _obj({"view": {"type": "integer", "minimum": 1}, "t0": TICK, "t1": TICK, "from": TIME, "to": TIME,
              "width": {"type": "number", "minimum": 200, "maximum": 8192},
              "height": {"type": "number", "minimum": 80, "maximum": 8192},
              "scale": {"type": "number", "minimum": 0.5, "maximum": 4},
              "panel": PANEL,
              "save_to": {"type": "string"}, "overwrite": OVERWRITE}), Server.t_screenshot, RW),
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
        _obj({"hints": {"description": "As analyze_file's.", "default": {}}, "timeout": {"type": "number", "default": 600}}),
        Server.t_analyze, RW),
    "gui_marker": _tool(
        "Add a marker",
        "A marker at a tick (t) or a time (at: \"1.5ms\" from the part's start); with t1 / end, a span. A name, a "
        "note on it; line: the channel it is on (framed there alone; else over every one); save: the markers written "
        "to the file.",
        _obj({"t": TICK, "at": TIME, "t1": TICK, "end": TIME, "name": {"type": "string"},
              "note": {"type": "string"}, "line": {"type": "string"},
              "save": {"type": "boolean", "default": False}}), Server.t_marker, RW),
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
              "save_to": {"type": "string"}, "overwrite": OVERWRITE,
              "max_chars": {"type": "integer", "default": MAX_CHARS},
              "timeout": {"type": "number", "default": 600}}, ["what"]), Server.t_export, RW),
    "analyze_file": _tool(
        "Analyze a file (no app)",
        "Finds the buses in a recording and decodes them, without the app (`wireskein analyze`). Returns a summary "
        "(each part's claims: protocol, verdict, roles, params, layers with their item counts and first max_items "
        "items; mode all: every layer), or detail full: the whole wireskein-analysis/1 document (max_chars); out: "
        "the document written there. Narrow with select, window, pins, part, segment.",
        _obj({"path": {"type": "string"},
              "hints": {"description": "What to try: {\"protocols\": [\"i2c\"], \"pins\": {\"TX\": {\"protocol\": "
                                       "\"uart\", \"baud\": 9600}}}, names (\"i2c,uart\"), buses "
                                       "(\"uart(TX,9600)\"), or \"saved\" (the hints the recording keeps)."},
              "mode": {"type": "string", "enum": ["final", "all"], "default": "final"},
              "part": {"type": "integer", "minimum": 0},
              "window": WINDOW,
              "pins": {"type": "array", "items": {"type": "string"}},
              "depth": {"type": "string", "enum": ["transport", "frames", "protocol", "device"]},
              "select": {"type": "array", "items": {"type": "string"},
                         "description": "Only these layers, PROTOCOL.LAYER with wildcards (i2c.transactions, "
                                        "uart.lines, *.final): only the buses they name."},
              "threshold": {"type": "object", "description": "Analog channels also read as logic: {name: volts} or "
                            "{name: [low, high]}; {name: \"off\"}: not read. The others that are digital signals are "
                            "read at a threshold found from their samples (thresholds_found)."},
              "segment": {"type": "string", "description": "Only a marker segment (its path, a glob)."},
              "detail": {"type": "string", "enum": ["summary", "full"], "default": "summary"},
              "max_items": {"type": "integer", "minimum": 0, "default": 20},
              "max_chars": {"type": "integer", "default": MAX_CHARS}, "out": {"type": "string"}, "overwrite": OVERWRITE,
              "timeout": {"type": "number", "default": 600}}, ["path"], tab=False),
        Server.t_analyze_file, RW),
    "summarize_file": _tool(
        "Summarize a recording or a run (no app)",
        "Start here. The summary of a recording (wireskein-summary/1, `wireskein summary --json`): the recording "
        "(length, rate, parts, channels, complete / lost), each bus found (claim: its index for read_items; "
        "protocol, roles, verdict, score, params, items a layer, errors, unread, restored, off_usual: a UART's rate off the "
        "usual one, no_answer: the I2C addresses or the CAN frames nobody acknowledged), the reading's quality "
        "(undersampled with the rates to capture at, noisy, stopped lines) and, for a test run's directory, the "
        "verdict (counts and the results that failed). About 1 KB whatever the recording's length. A recording that "
        "lost data is a failed capture (recording.complete false).",
        _obj({"path": {"type": "string", "description": "A recording, or a test run's directory."},
              "part": {"type": "integer", "minimum": 0},
              "window": WINDOW,
              "hints": {"description": "As analyze_file's, or \"saved\" (the hints the recording keeps)."},
              "pins": {"type": "array", "items": {"type": "string"}, "description": "These channels alone."},
              "threshold": {"type": "object", "description": "As analyze_file's."},
              "allow_unchecked": {"type": "boolean", "default": False},
              "timeout": {"type": "number", "default": 600}}, ["path"], tab=False),
        Server.t_summarize_file, RO),
    "verify_run": _tool(
        "Verify a test run (no app)",
        "Checks a recorded run's captures against what each step should look like (`wireskein verify`): the counts "
        "(ok, ng, unchecked, measured, notices), passed, and the results (path, check, capture, status, reason, "
        "measured, notices): detail summary (default) only those that are not OK, full every one; fields keeps "
        "those keys of each (e.g. [\"path\", \"check\", \"reason\"]). With checks, path is one capture file "
        "judged against them (`verify CAPTURE --checks`).",
        _obj({"path": {"type": "string", "description": "The run's directory (with run.json), or a capture file "
                                                         "with checks."},
              "checks": {"type": "array", "items": {"type": "object"},
                         "description": "Checks as the run format's (kind, pins, ...; a key left out: its default): "
                                        '{"kind": "uart", "pin": "TX", "baud": 115200, "text": "ok\\r\\n"} (or '
                                        '"data" in hex), {"kind": "i2c", "scl": "SCL", "sda": "SDA", "transactions": '
                                        '[{"addr": 80, "rw": "read", "bytes": [18, 52]}]}, {"kind": "only_moving", '
                                        '"pins": ["TX"]}.'},
              "allow_unchecked": {"type": "boolean", "default": False},
              "detail": {"type": "string", "enum": ["summary", "full"], "default": "summary"},
              "fields": {"type": "array", "items": {"type": "string"}},
              "timeout": {"type": "number", "default": 600}}, ["path"], tab=False),
        Server.t_verify_run, RO),
    "read_items": _tool(
        "Read a bus's items, a page at a time (no app)",
        "The items of a claim's layer (claim: summarize_file's bus index; layer: its name, transactions, lines, "
        "frames, bits, ...; by default the one the summary's items counts) in a range (from / to: times from the "
        "part's start), a page at a time (first, count: 50 by default); fields keeps those keys of each item. "
        "Answers {total, first, items}. hints, pins and threshold as given to summarize_file, so the claims are the same.",
        _obj({"path": {"type": "string"}, "claim": {"type": "integer", "minimum": 0, "default": 0},
              "layer": {"type": "string"}, "from": TIME, "to": TIME, "part": {"type": "integer", "minimum": 0},
              "first": {"type": "integer", "minimum": 0, "default": 0},
              "count": {"type": "integer", "minimum": 1, "default": 50},
              "fields": {"type": "array", "items": {"type": "string"}},
              "hints": {"description": "As summarize_file's."},
              "pins": {"type": "array", "items": {"type": "string"}, "description": "As summarize_file's."},
              "threshold": {"type": "object", "description": "As analyze_file's."},
              "timeout": {"type": "number", "default": 600}}, ["path"], tab=False),
        Server.t_read_items, RO),
    "survey_file": _tool(
        "How each line moves (no app)",
        "A recording of any length read once, no decoding (`wireskein survey --json`): each line's changes, its "
        "activity over `bins` stretches of time (20 by default), its longest stills (`top`, 5), free-running lines "
        "and trembling ones; each analog channel's range (`analog`), those that are digital signals as lines too. A "
        "recording of several parts: one `part` at a time.",
        _obj({"path": {"type": "string"}, "bins": {"type": "integer", "minimum": 1, "default": 20},
              "top": {"type": "integer", "minimum": 0, "default": 5},
              "pins": {"type": "array", "items": {"type": "string"}},
              "part": {"type": "integer", "minimum": 0},
              "timeout": {"type": "number", "default": 600}}, ["path"], tab=False),
        Server.t_survey_file, RO),
    "measure_file": _tool(
        "Measurements and their limits (no app)",
        "The measurements a recording keeps (its view/measures.json, or setup: a file of the same "
        "wireskein-view-measures/1) worked out as the apps do, with their limits (`wireskein measure --json`: "
        "wireskein-measures/1): over the part or from / to; by section (sections: the recording's sections, "
        "section: those matching a glob; a run's directory too). Without any kept: each line's frequency, pulse widths "
        "and voltages (lines, in SI units).",
        _obj({"path": {"type": "string"}, "part": {"type": "integer", "minimum": 0}, "from": TIME, "to": TIME,
              "sections": {"type": "boolean", "default": False}, "section": {"type": "string"},
              "setup": {"type": "string", "description": "A wireskein-view-measures/1 file used instead of the "
                        "recording's own."},
              "timeout": {"type": "number", "default": 600}}, ["path"], tab=False),
        Server.t_measure_file, RO),
    "decode_file": _tool(
        "Decode a file with a spec (no app)",
        "Decodes the buses a spec names with exactly those roles (`wireskein decode`): spec {\"buses\": "
        "[{\"protocol\", \"pins\": {role: line}, \"params\"}], \"lines\": [...], \"thresholds\": {line: V or "
        "[LOW, HIGH]}}. An analog line named is read as logic, at `thresholds` or at one found from its samples. Summary or full as "
        "analyze_file.",
        _obj({"path": {"type": "string"},
              "spec": {"type": ["string", "object"],
                       "description": "The buses, as text, \"i2c(SCL,SDA) uart(TX,115200) "
                                      "spi(clk=SCK,mosi=MOSI,cs=CS,mode=0)\" (lines in the order of the protocol's "
                                      "roles or as ROLE=LINE, then settings), or as an object: {\"buses\": "
                                      "[{\"protocol\": \"i2c\", \"pins\": {\"scl\": \"SCL\", \"sda\": \"SDA\"}}]}"},
              "detail": {"type": "string", "enum": ["summary", "full"], "default": "summary"},
              "max_items": {"type": "integer", "minimum": 0, "default": 20},
              "max_chars": {"type": "integer", "default": MAX_CHARS}, "out": {"type": "string"}, "overwrite": OVERWRITE,
              "timeout": {"type": "number", "default": 600}}, ["path", "spec"], tab=False),
        Server.t_decode_file, RW),
    "list_devices": _tool(
        "Devices to record with (no app)",
        "The logic analyzers and probes seen now (`wireskein capture --list`): each one's source (what capture "
        "takes) and label. source: only a kind's (oep, sigrok, saleae, scope, picoscope, digilent, ikalogic, ppk2, demo; an oscilloscope on the network and a meter are not listed: scope:HOST, meter:NAME@PORT). The demo device (demo:...) needs no hardware.",
        _obj({"source": {"type": "string", "description": "A kind: oep, sigrok, saleae, picoscope, digilent, ikalogic, ppk2, demo."},
              "timeout": {"type": "number", "default": 60}}, [], tab=False),
        Server.t_list_devices, {"readOnlyHint": True, "openWorldHint": True}),
    "capture": _tool(
        "Record from a device (no app)",
        "Takes a recording with a logic analyzer or a probe (`wireskein capture`) into a new file, and answers with "
        "its path, complete, what was said and its summary (as summarize_file's). It drives the device: only one the "
        "user means to be used. Give the lines (channels; a wrong one's error names the device's lines), the rate (5 "
        "samples at least in the fastest clock's shortest high or low; summary's undersampled tells when it was too "
        "slow) and how long: samples, or a duration (into the device's memory; with mode stream sent as it is taken, so "
        "longer than that memory). trigger waits for an edge or a level. complete false: "
        "data was lost, the capture failed (what was taken is kept): a lower rate or fewer lines.",
        _obj({"source": {"type": "string", "description": "As list_devices gives it, e.g. demo:buses (the demo device needs no "
                                                              "more: its lines, rate and length are chosen)."},
              "path": {"type": "string", "description": "The file to write, .wireskein (or .sr)."},
              "channels": {"type": ["object", "array", "string"],
                           "description": "Logic lines: {name: the device's line}, e.g. {\"SCL\": \"D0\"}, or the "
                                          "device's lines alone, [\"D0\", \"D1\"]."},
              "analog": {"type": ["object", "array", "string"],
                         "description": "Analog lines, as channels ({name: \"LINE@RANGE\"})."},
              "rate": {"type": ["string", "number"], "description": "Samples a second: \"20M\", \"500k\"."},
              "samples": {"type": ["string", "number"], "description": "How many samples: \"1M\", 200000."},
              "analog_rate": {"type": ["string", "number"], "description": "The analog lines' (rate by default)."},
              "analog_samples": {"type": ["string", "number"]},
              "mode": {"type": "string", "enum": ["oneshot", "stream", "repeat"],
                       "description": "oneshot (the default): samples or duration, in the device's memory; stream: "
                                      "duration, sent as it is taken; repeat: segments acquisitions of samples or "
                                      "duration."},
              "duration": {"type": "string", "description": "How long, instead of samples: \"500ms\", \"2s\", \"10m\"."},
              "segments": {"type": "integer", "minimum": 0},
              "trigger": {"type": "string", "description": "NAME:rise|fall|both|high|low, or an analog line's "
                                                           "NAME:rise|fall|high|low:VOLTS, or EXT:rise|fall[:VOLTS] on "
                                                           "the device's own trigger input."},
              "pretrigger": {"type": ["string", "number"], "description": "Samples kept before the trigger."},
              "soft_trigger": {"type": "string", "description": "A stream's trigger looked for on the host: "
                               "'A=rise,B=1', 'A=fall,pulse(A)>10us', 'uart(RX,115200)=0x55', "
                               "'i2c(SCL,SDA)=0x50/w'; with pretrigger, post and segments."},
              "post": {"type": ["string", "number"], "description": "soft_trigger: samples or a time kept after."},
              "threshold": {"type": ["string", "number"], "description": "The logic threshold in volts, for a "
                                                                         "device that sets one."},
              "on_loss": {"type": "string", "enum": ["stop", "continue"]},
              "note": {"type": "string", "description": "A note kept in the recording."},
              "together": {"type": "array", "items": {"type": "object"}, "description":
                           "Other devices taken at the same time, each {source, path, and its own channels, analog, rate, "
                           "samples, mode, duration, trigger as above}, into a file of its own, laid onto this one's time by "
                           "the computer's clock (said: by how much, and how sure). A stream without a duration runs "
                           "until the others are done."},
              "overwrite": OVERWRITE,
              "summary": {"type": "boolean", "default": True},
              "timeout": {"type": "number", "default": 10, "description": "Seconds to wait for the trigger and the "
                                                                          "capture."}},
             ["source", "path"], tab=False),
        Server.t_capture, {"readOnlyHint": False, "destructiveHint": False, "openWorldHint": True}),
}


# ---------------------------------------------------------------------------------------------------------------
# resources and prompts

FILE_RESOURCES = {
    "survey": "an overview read once, no analysis: how each line moves (edges, rates, activity over the time, the "
              "longest stills)",
    "analysis": "the analysis's summary: each part's buses and claims with their layers' first items",
}


def file_uri(what: str, path: str, mode: str | None = None) -> str:
    q = {"path": path}
    if mode:
        q["mode"] = mode
    return f"wireskein://file/{what}?" + urllib.parse.urlencode(q, quote_via=urllib.parse.quote)


# what the app's events change: the resources of the event's tab (`EVENT_RESOURCES`), the list (`LIST_EVENTS`)
EVENT_RESOURCES = {
    "opened": ("state", "claims", "screenshot"),
    "closed": ("state", "claims", "screenshot"),
    "analysis": ("claims", "screenshot"),
    "capture_end": ("state", "claims", "screenshot"),
    "marker": ("state", "screenshot"),
    "marker_removed": ("state", "screenshot"),
    "view": ("state", "screenshot"),
}
LIST_EVENTS = ("opened", "closed", "tabs")
# seconds between looks at the files subscribed to
FILE_POLL = 2.0
# what a path completes to: directories and recordings
RECORDING_SUFFIXES = (".wireskein", ".sr", ".vcd")


def resource_known(uri: str) -> bool:
    """Whether a URI is one of the resources (listed or by a template)."""
    u = urllib.parse.urlsplit(uri)
    if u.scheme != "wireskein":
        return False
    parts = [p for p in u.path.split("/") if p]
    if u.netloc == "app":
        return parts == ["tabs"] or (len(parts) == 3 and parts[0] == "tab" and parts[1].isdigit()
                                     and parts[2] in ("state", "claims", "screenshot"))
    return u.netloc == "file" and len(parts) == 1 and parts[0] in FILE_RESOURCES and bool(_file_path(uri))


def _file_path(uri: str) -> str | None:
    q = urllib.parse.parse_qs(urllib.parse.urlsplit(uri).query)
    p = (q.get("path") or [None])[0]
    return _abs(p) if p else None


def _stamp(path: str | None) -> tuple | None:
    try:
        st = os.stat(path) if path else None
    except OSError:
        return None
    return (st.st_mtime_ns, st.st_size) if st else None


def complete_path(value: str, most: int = 200) -> list:
    """The paths a path typed so far may go on to: the directories (with their separator) and recordings in its
    directory whose names start as its last part does (hidden ones only when that starts with a dot)."""
    d, base = os.path.split(value)
    where = os.path.expanduser(d) if d else "."
    try:
        names = sorted(os.listdir(where))
    except OSError:
        return []
    out = []
    for n in names:
        if not n.startswith(base) or (n.startswith(".") and not base.startswith(".")):
            continue
        full = os.path.join(where, n)
        shown = os.path.join(d, n) if d else n
        if os.path.isdir(full):
            out.append(shown + os.sep)
        elif n.endswith(RECORDING_SUFFIXES):
            out.append(shown)
        if len(out) >= most:
            break
    return out


def _json_content(uri: str, v: Any) -> dict:
    return {"uri": uri, "mimeType": "application/json", "text": json.dumps(v, ensure_ascii=False)}


RESOURCE_TEMPLATES = [
    {"uriTemplate": "wireskein://app/tab/{tab}/state", "name": "tab-state", "title": "A tab's state",
     "description": "What a tab of the desktop app shows (gui_state): the recording, view, cursors, selection, "
                    "markers. tab: an index of wireskein://app/tabs.", "mimeType": "application/json"},
    {"uriTemplate": "wireskein://app/tab/{tab}/claims", "name": "tab-claims", "title": "A tab's claims",
     "description": "The analysis's claims of a tab (gui_claims): the buses found, their roles and verdicts.",
     "mimeType": "application/json"},
    {"uriTemplate": "wireskein://app/tab/{tab}/screenshot", "name": "tab-screenshot", "title": "A tab's picture",
     "description": "The waveform of a tab as it shows it (PNG).", "mimeType": "image/png"},
    {"uriTemplate": "wireskein://file/survey{?path}", "name": "file-survey", "title": "A recording's overview",
     "description": "A file (.wireskein, .sr, .vcd) read once without the app: " + FILE_RESOURCES["survey"] +
                    ". path: the file (absolute, or relative to the server's working directory).",
     "mimeType": "application/json"},
    {"uriTemplate": "wireskein://file/analysis{?path,mode}", "name": "file-analysis",
     "title": "A recording's analysis",
     "description": "A file analysed without the app (`wireskein analyze`, as analyze_file's summary): " +
                    FILE_RESOURCES["analysis"] + ". mode: final (default) or all (as analyze_file). Kept while the "
                    "file is unchanged.",
     "mimeType": "application/json"},
]


def _where(a: dict) -> str:
    """Where a prompt's recording is: a file, a tab of the app, or the tab in front."""
    if a.get("path"):
        return (f"the recording {a['path']} (with the desktop app: gui_open it; without: analyze_file, or read the "
                f"resource {file_uri('analysis', a['path'])})")
    if a.get("tab") not in (None, ""):
        return f"tab {a['tab']} of the desktop app (pass tab={a['tab']} to the gui_ tools)"
    return "the recording in the desktop app's front tab (gui_tabs shows what is open)"


# the prompts' texts: `{name}` is a slot that `_slots` fills from the arguments (wireskein-rs's server fills the same
# texts: tools/mcp_data.py)
P_ANALYZE = """\
Analyse {where} with WireSkein.{focus}

1. Find out what was recorded: the lines, the tick rate and length (gui_state, or the file's survey resource).
2. See which buses WireSkein found and how sure it is (gui_claims; analyze_file's summary). If an expected bus is \
missing, run it again with hints (gui_analyze / analyze_file: hints such as {"protocols": ["i2c"]}) or decode it with \
exactly the roles you know (decode_file).
3. Read the decoded traffic where it says something (gui_rows: a claim's layer, page it with first / count; rows with \
status warn / error first). Tell what the devices say to each other, not each byte.
4. Look for what is wrong or odd: errors, gaps, retries, timing out of the usual (gui_measure, gui_periods), lost data \
in the recording itself.
5. Mark each finding in the app (gui_marker with a name and a note) so a person can jump to it, and look at it \
(gui_screenshot of that range) when a picture helps.

Report: the buses and their settings, what the traffic does, each finding with its time, and what you are not sure of."""

P_PATTERN = """\
Find where this happens in {where}: {description}.{lines}

Choose how to look for it:
- Levels and edges on the lines ("cs low while clk rises", a pulse narrower than 1 us, one thing then another within \
5 ms): gui_pattern with setup terms, e.g. ["Clear", {"Term": {"line": "cs", "level": "Low", "edge": "None"}}, \
{"Term": {"line": "clk", "level": "X", "edge": "Rising"}}] and run=true; widths with {"Width": ...}, stages after one \
another with AddStage / StageTerm / StageWithin (gui_commands query "pattern" shows them).
- A decoded value (an address, a byte, a frame's id): the claim's rows (gui_rows), searched by their text and fields.
- Timing (a period, a delay between two lines, a duty out of bounds): gui_periods, gui_delays, or a limit \
(gui_set_limit) and the measurement's fails (gui_measure).

Check a few hits by eye (gui_screenshot around them). Mark each hit worth seeing (gui_marker, named), and report how \
many there are, where (times) and what they have in common."""

P_TIMING = """\
Check the timing in {where}: the {quantity} of {line}{bound}.

1. Measure the whole recording (gui_measure scope=whole, lines=["{line}"]): n, min, mean, max, sd.
2. {limit}
3. Mark the worst cases (gui_marker) and look at them (gui_screenshot).

Report pass or fail, the numbers, and where it fails."""


def _slots(a: dict) -> dict:
    """What a prompt's arguments put in its text's slots."""
    q = a.get("quantity") or "period"
    lim = [f"{said} {a[k]}" for k, said in (("min", "at least"), ("max", "at most")) if a.get(k)]
    limit = "".join([f"Set the limit (gui_set_limit line={a.get('line')}, quantity={q}",
                     *(f", {k}={a[k]}" for k in ("min", "max") if a.get(k)),
                     ") and read the fails with their times (gui_measure)."])
    return {"where": _where(a), "description": a.get("description"), "line": a.get("line"), "quantity": q,
            "focus": f"\nWhat matters most here: {a['focus']}." if a.get("focus") else "",
            "lines": f" Lines to look at: {a['lines']}." if a.get("lines") else "",
            "bound": f" should be {' and '.join(lim)}" if lim else "",
            "limit": limit if lim else
            "Say what range the values keep to and what falls outside it (gui_periods for each period)."}


def prompt_text(text: str, a: dict) -> str:
    """A prompt's text for its arguments (each slot filled once: what is put in is not looked at again)."""
    slots = _slots(a)
    return re.sub(r"\{([a-z]+)\}", lambda m: str(slots[m[1]]) if m[1] in slots else m[0], text)


def _arg(name: str, description: str, required: bool = False) -> dict:
    return {"name": name, "description": description, "required": required}


PATH_ARG = _arg("path", "A recording's file; left out: what the desktop app shows.")
TAB_ARG = _arg("tab", "A tab of the desktop app (an index); left out: the one in front.")

PROMPTS: dict[str, dict] = {
    "analyze_recording": {
        "title": "Analyse a recording",
        "description": "Find the buses on a recording, read what they say and point at what is wrong.",
        "arguments": [PATH_ARG, TAB_ARG, _arg("focus", "What to look at first (a device, an error seen, a time).")],
        "text": P_ANALYZE},
    "find_pattern": {
        "title": "Find a pattern",
        "description": "Find where something happens on a recording: levels and edges, a decoded value or a "
                       "timing, and mark the hits.",
        "arguments": [_arg("description", "What to find, in words.", True), _arg("lines", "Lines it is on."),
                      PATH_ARG, TAB_ARG],
        "text": P_PATTERN, "app": True},
    "check_timing": {
        "title": "Check a timing",
        "description": "Measure a line's period / high / low / duty / frequency over a recording and check it "
                       "against limits.",
        "arguments": [_arg("line", "The line.", True),
                      _arg("quantity", "period (default), high, low, duty or frequency."),
                      _arg("min", "The least allowed (\"9us\", \"0.4\")."), _arg("max", "The most allowed."),
                      PATH_ARG, TAB_ARG],
        "text": P_TIMING, "app": True},
}


class Turns:
    """The messages answered one after another by a thread of its own, so that a ping is answered and a cancelled
    request is let go while a long one runs."""

    def __init__(self, server: Server):
        self.server = server
        self.queue: queue.Queue = queue.Queue()
        self.lock = threading.Lock()
        self.waiting: set[str] = set()                          # the requests' ids, not begun
        self.running: str | None = None
        self.dropped: set[str] = set()
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()

    def add(self, msg: Any) -> None:
        if isinstance(msg, dict) and "id" in msg:
            with self.lock:
                self.waiting.add(json.dumps(msg["id"]))
        self.queue.put(msg)

    def cancel(self, mid: Any) -> None:
        """A request given up by the client: not begun, or its program stopped; no answer is sent."""
        k = json.dumps(mid)
        with self.lock:
            if k == self.running or k in self.waiting:
                self.dropped.add(k)
            if k == self.running:
                self.server.let_go()

    def _run(self) -> None:
        while (msg := self.queue.get()) is not None:
            if isinstance(msg, list):
                out = [r for r in (self.server.handle(m) for m in msg) if r is not None] or None
            elif "id" not in msg:
                out = self.server.handle(msg)
            else:
                k = json.dumps(msg["id"])
                with self.lock:
                    self.waiting.discard(k)
                    if k in self.dropped:
                        self.dropped.discard(k)
                        continue
                    self.running = k
                    self.server.begin()
                out = self.server.handle(msg)
                with self.lock:
                    self.running = None
                    if k in self.dropped:
                        self.dropped.discard(k)
                        out = None
            if out is not None:
                self.server.send(out)

    def end(self) -> None:
        """Every message answered."""
        self.queue.put(None)
        self.thread.join()


def serve(server: Server, stdin=None, stdout=None) -> None:
    """Messages read a line each until stdin ends; answers written a line each."""
    stdin = stdin or sys.stdin
    stdout = stdout or sys.stdout
    server.out = stdout
    turns = Turns(server)
    for line in stdin:
        line = line.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except ValueError as e:
            server.send(_error(None, -32700, f"not JSON: {e}"))
            continue
        method = msg.get("method") if isinstance(msg, dict) else None
        if method == "ping":
            if (out := server.handle(msg)) is not None:
                server.send(out)
        elif method == "notifications/cancelled":
            turns.cancel((msg.get("params") or {}).get("requestId"))
        elif isinstance(msg, (dict, list)):
            turns.add(msg)
        else:
            server.send(server.handle(msg))
    turns.end()
    server.stop()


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
