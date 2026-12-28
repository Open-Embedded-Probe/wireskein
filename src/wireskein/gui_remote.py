"""The desktop app's automation API from Python (provisional: docs/interface.md §7.1). Standard library only.

    wireskein-gui --listen capture.wireskein        # the app serves it; its token goes to gui-remote.json

    from wireskein.gui_remote import connect
    app = connect()                                 # the token file's URL and token
    app.command({"ShowRange": {"t0": 0, "t1": 100000}})
    app.command({"Analyze": {"hints": {}}}, wait=True)
    for c in app.claims()["claims"]:
        print(c["title"], c["verdict"])
    print(app.measure(scope="whole", lines=["clk"])["lines"][0]["values"]["period"])
    open("view.png", "wb").write(app.screenshot(start="1ms", end="2ms", width=1200, height=500))
    for e in app.watch(kinds=["analysis", "capture_end"]):  # what changes, as it happens
        print(e["kind"], e.get("tab"))

The commands are the app's own (the GUI core's `Command` as JSON: `"ZoomIn"`, `{"ShowRange": {"t0": 0, "t1":
1000}}`, `{"AddMarker": {"t": 1500, "name": "here"}}`, ...). Each method returns the answer's JSON; a request
refused raises `RemoteError` with its status and message.
"""

from __future__ import annotations

import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path
from typing import Any, Iterator

__all__ = ["Client", "RemoteError", "connect", "token_file"]


class RemoteError(RuntimeError):
    """A request the app refused or could not do: its HTTP status and the app's message."""

    def __init__(self, status: int, message: str):
        super().__init__(f"{status}: {message}")
        self.status = status
        self.message = message


def token_file() -> Path:
    """Where the app writes its URL and token: WIRESKEIN_GUI_REMOTE, else gui-remote.json beside its gui.json (in
    WIRESKEIN_CONFIG_DIR when set: a portable app's wireskein-config given so)."""
    env = os.environ.get("WIRESKEIN_GUI_REMOTE")
    if env:
        return Path(env)
    conf = os.environ.get("WIRESKEIN_CONFIG_DIR")
    if conf:
        return Path(conf) / "gui-remote.json"
    if sys.platform == "win32":
        base = Path(os.environ.get("APPDATA", "~"))
    elif sys.platform == "darwin":
        base = Path("~/Library/Application Support")
    else:
        base = Path(os.environ.get("XDG_CONFIG_HOME") or "~/.config")
    return base.expanduser() / "wireskein" / "gui-remote.json"


class Client:
    """The app at `url` (http://127.0.0.1:PORT) with its token."""

    def __init__(self, url: str, token: str, timeout: float = 30.0):
        self.url = url.rstrip("/")
        self.token = token
        self.timeout = timeout

    def request(self, method: str, path: str, query: dict | None = None, body: Any = None,
                timeout: float | None = None) -> Any:
        """One request: its answer's JSON (RemoteError when refused)."""
        raw, _ = self.request_raw(method, path, query, body, timeout)
        return json.loads(raw or b"null")

    def request_raw(self, method: str, path: str, query: dict | None = None, body: Any = None,
                    timeout: float | None = None) -> tuple[bytes, str]:
        """One request: its answer's bytes and their type (RemoteError when refused)."""
        q = {k: (",".join(v) if isinstance(v, (list, tuple)) else v) for k, v in (query or {}).items()
             if v is not None}
        url = self.url + path + ("?" + urllib.parse.urlencode(q) if q else "")
        data = None if body is None else json.dumps(body).encode()
        req = urllib.request.Request(url, data=data, method=method)
        req.add_header("Authorization", f"Bearer {self.token}")
        if data is not None:
            req.add_header("Content-Type", "application/json")
        # (a proxy set in the environment is not for the loopback)
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
        try:
            with opener.open(req, timeout=timeout or self.timeout) as r:
                return r.read(), r.headers.get("Content-Type", "")
        except urllib.error.HTTPError as e:
            raw = e.read()
            try:
                msg = json.loads(raw).get("error", "")
            except (ValueError, AttributeError):
                msg = raw.decode(errors="replace")
            raise RemoteError(e.code, msg) from None

    # ---- the app's own
    def info(self) -> dict:
        return self.request("GET", "/api/info")

    def tabs(self) -> list:
        return self.request("GET", "/api/tabs")

    def tab(self, **action: Any) -> dict:
        """`tab(new=True)`, `tab(switch=1)`, `tab(close=1)`, `tab(rename=1, name="x")`, `tab(move=0, to=2)`,
        `tab(detach=1)` (in a window of its own), `tab(attach=1)` (back into the main window)."""
        return self.request("POST", "/api/tab", body=action)

    def events(self, since: int | None = None, kinds: list[str] | None = None, timeout: float = 30.0) -> dict:
        """One long poll: the events after `since` (from now when not given) of the kinds asked, waited for up to
        `timeout` seconds: {"events": [...], "next": N} (ask from `next` again)."""
        return self.request("GET", "/api/events", {"since": since, "kinds": kinds, "timeout": timeout},
                            timeout=timeout + 15)

    def watch(self, kinds: list[str] | None = None, since: int | None = None, poll: float = 30.0,
              until: float | None = None) -> Iterator[dict]:
        """The events as they come (kinds: "opened", "closed", "analysis", "jobs", "jobs_done", "capture",
        "capture_end", "marker", "marker_removed", "view", "confirm", "error", "tabs"), each a dict with its `kind`,
        `id`, `time`, and `tab` / `key` for a tab's; for ever, or until `until` seconds have gone by."""
        import time
        end = None if until is None else time.monotonic() + until
        while True:
            left = poll if end is None else min(poll, end - time.monotonic())
            if left <= 0:
                return
            r = self.events(since=since, kinds=kinds, timeout=left)
            since = r.get("next", since)
            yield from r.get("events", [])

    def open(self, path: str | os.PathLike, wait: bool = True, timeout: float = 600.0) -> dict:
        """A recording or a run opened as the app opens one; with `wait`, answered once read and analysed."""
        return self.request("POST", "/api/open", body={"path": os.fspath(path), "wait": wait}, timeout=timeout)

    # ---- a tab's (the one in front unless `tab` is given)
    def state(self, tab: int | None = None) -> dict:
        return self.request("GET", "/api/state", {"tab": tab})

    def claims(self, tab: int | None = None) -> dict:
        return self.request("GET", "/api/claims", {"tab": tab})

    def rows(self, claim: int | None = None, layer: int = 0, *, t0: int | None = None, t1: int | None = None,
             start: str | None = None, end: str | None = None, list_id: int | None = None, first: int = 0,
             count: int = 1000, tab: int | None = None) -> dict:
        """A claim's layer's rows over ticks [t0, t1) (or times typed: start="1ms", end="2ms"), or a results list's
        rows as it shows them (list_id)."""
        q: dict = {"first": first, "count": count, "tab": tab}
        if list_id is not None:
            q["list"] = list_id
        else:
            q.update({"claim": claim, "layer": layer, "t0": t0, "t1": t1, "from": start, "to": end})
        return self.request("GET", "/api/rows", q)

    def measure(self, scope: str | None = None, *, t0: int | None = None, t1: int | None = None,
                start: str | None = None, end: str | None = None, lines: list[str] | None = None,
                tab: int | None = None) -> dict:
        """The measurements of a range (scope "view", "selection", "whole"; or ticks; or times typed), in SI units,
        with the limits set checked."""
        return self.request("GET", "/api/measure", {"scope": scope, "t0": t0, "t1": t1, "from": start, "to": end,
                                                    "lines": lines, "tab": tab})

    def periods(self, tab: int | None = None) -> dict:
        return self.request("GET", "/api/periods", {"tab": tab})

    def delays(self, first: int = 0, count: int = 1000, tab: int | None = None) -> dict:
        return self.request("GET", "/api/delays", {"first": first, "count": count, "tab": tab})

    def pattern(self, tab: int | None = None) -> dict:
        return self.request("GET", "/api/pattern", {"tab": tab})

    def screenshot(self, *, view: int | None = None, t0: int | None = None, t1: int | None = None,
                   start: str | None = None, end: str | None = None, width: float | None = None,
                   height: float | None = None, scale: float | None = None, tab: int | None = None,
                   panel: str | None = None) -> bytes:
        """A waveform view drawn on its own as PNG bytes: the focused view as shown now unless a view, a range
        (ticks, or times typed) or a size in points (`scale`: pixels a point) is given; with `panel` ("persist",
        "xy", "stats", ...), that panel instead. It works while the app's window is hidden or minimised."""
        raw, kind = self.request_raw("GET", "/api/screenshot", {
            "view": view, "t0": t0, "t1": t1, "from": start, "to": end, "width": width, "height": height,
            "scale": scale, "tab": tab, "panel": panel})
        if not kind.startswith("image/png"):
            raise RemoteError(0, f"not a PNG: {kind}")
        return raw

    def commands(self) -> list:
        return self.request("GET", "/api/commands")

    def command(self, *cmds: Any, wait: bool = False, save_to: str | os.PathLike | None = None,
                timeout: float = 600.0, tab: int | None = None) -> dict:
        """Commands applied in turn (the core's JSON); with `wait`, answered once the jobs they started are done
        (what they made under "deliveries"); `save_to`: an export or a file they make written there."""
        body: dict = {"command": list(cmds) if len(cmds) != 1 else cmds[0], "wait": wait}
        if wait:
            body["timeout"] = timeout
        if save_to is not None:
            body["save_to"] = os.fspath(save_to)
        return self.request("POST", "/api/command", {"tab": tab}, body=body, timeout=timeout + 10 if wait else None)


def connect(file: str | os.PathLike | None = None, timeout: float = 30.0) -> Client:
    """The app serving its API, from its token file (`token_file()` when not given)."""
    p = Path(file) if file is not None else token_file()
    try:
        doc = json.loads(p.read_text(encoding="utf-8"))
    except FileNotFoundError:
        raise RemoteError(0, f"{p}: no token file (start the app with `wireskein-gui --listen`, or Settings -> Automation API)") \
            from None
    return Client(doc["url"], doc["token"], timeout=timeout)
