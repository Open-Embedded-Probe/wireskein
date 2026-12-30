"""sigrok:<driver>[?cli=NAME|PATH] - any device sigrok supports, through a sigrok-cli program.

<driver> is what `sigrok-cli -d` takes, e.g. fx2lafw, demo, fx2lafw:conn=3.40,
wch-ch32h417-libusb:conn=usb/4-1.4.3. The program: `cli` names one of the tools
known (the sigrok-cli on PATH, those of the tools file <config>/wireskein/
sigrok-cli.json the app's capture panel edits, those of WIRESKEIN_SIGROK_CLI:
NAME=PATH or PATH entries split as PATH is) or gives its path; without it, the
first tool whose drivers include <driver> (a fork built for one kind of device,
its command line under another name, is chosen for its own driver). The Rust
drivers' sigrok kind (wireskein_sources::sigrok) reads the same tools.

The channel ids are sigrok's channel names: logic (D0, D1, ...) and analog
(A0, ...; stored as volts, analog-f32, at the same rate, since sigrok gives one
rate per device). The capture comes back as a .sr and keeps the rate sigrok
reports; fewer samples than asked is a loss (a failure, what came kept).
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
from fractions import Fraction
from pathlib import Path

from . import Request, Result

TRIGGER = {"rise": "r", "fall": "f", "both": "e", "high": "1", "low": "0"}
PATH_TOOL = "sigrok-cli"
ENV = "WIRESKEIN_SIGROK_CLI"
FILE = "sigrok-cli.json"


def tools_file() -> Path | None:
    """<config>/wireskein/sigrok-cli.json (Linux: $XDG_CONFIG_HOME or ~/.config; macOS: ~/Library/Application
    Support; Windows: %APPDATA%), or in WIRESKEIN_CONFIG_DIR when set, as the Rust drivers and the app find it (a
    portable app's wireskein-config beside it is the app's own: give it as WIRESKEIN_CONFIG_DIR here)."""
    env = os.environ.get("WIRESKEIN_CONFIG_DIR")
    if env:
        return Path(env) / FILE
    if sys.platform == "win32":
        base = os.environ.get("APPDATA")
    elif sys.platform == "darwin":
        base = os.environ.get("HOME") and str(Path(os.environ["HOME"]) / "Library" / "Application Support")
    else:
        base = os.environ.get("XDG_CONFIG_HOME") or (os.environ.get("HOME") and str(Path(os.environ["HOME"]) / ".config"))
    return Path(base) / "wireskein" / FILE if base else None


def usual_places() -> list[Path]:
    """Where sigrok-cli's installers put it (as the Rust driver's usual_places): Windows' under Program Files (PATH
    left alone), macOS's package managers', a host's own."""
    env = os.environ.get
    if sys.platform == "win32":
        bases = [env(k) for k in ("ProgramW6432", "ProgramFiles", "ProgramFiles(x86)")]
        bases.append(str(Path(env("LOCALAPPDATA")) / "Programs") if env("LOCALAPPDATA") else None)
        return [Path(b) / "sigrok" / "sigrok-cli" / "sigrok-cli.exe" for b in bases if b]
    dirs = [Path(d) for d in ("/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin", "/usr/bin")]
    return [d / PATH_TOOL for d in dirs + ([Path(env("HOME")) / ".local" / "bin"] if env("HOME") else [])]


def tools() -> list[tuple[str, str]]:
    """(name, path) of every tool known, each name once: sigrok-cli on PATH, the tools file's, WIRESKEIN_SIGROK_CLI's,
    then a sigrok-cli where its installer puts it."""
    out: list[tuple[str, str]] = []
    exe = shutil.which(PATH_TOOL)
    if exe:
        out.append((PATH_TOOL, exe))
    f = tools_file()
    if f is not None and f.is_file():
        try:
            out += [(t["name"], t["path"]) for t in json.loads(f.read_text(encoding="utf-8")).get("tools", [])]
        except (ValueError, KeyError, TypeError) as e:
            raise ValueError(f"{f}: {e}") from None
    for e in filter(str.strip, os.environ.get(ENV, "").split(os.pathsep)):
        n, eq, p = e.partition("=")
        out.append((n, p) if eq and "/" not in n and "\\" not in n else (Path(e).stem, e))
    out += [(PATH_TOOL, str(p)) for p in usual_places() if p.is_file()][:1]
    seen: set[str] = set()
    return [(n, p) for n, p in out if not (n in seen or seen.add(n))]


def _drivers(exe: str) -> list[str]:
    r = subprocess.run([exe, "-L"], capture_output=True, text=True, timeout=30)
    lines = r.stdout.splitlines()
    try:
        i = next(k for k, l in enumerate(lines) if l.startswith("Supported hardware drivers"))
    except StopIteration:
        return []
    out = []
    for l in lines[i + 1:]:
        if not l[:1].isspace() or not l.strip():
            break
        out.append(l.split()[0])
    return out


def tool_for(spec: str, cli: str | None) -> tuple[str, str]:
    """The (name, path) of the program an address asks for: by its name or path, or the first that has its driver."""
    known = tools()
    if cli:
        for n, p in known:
            if n == cli:
                return n, p
        if "/" in cli or "\\" in cli:
            if Path(cli).is_file():
                return Path(cli).stem, cli
            raise RuntimeError(f"cli={cli}: no such program")
        raise RuntimeError(f"cli={cli}: no sigrok-cli of that name (known: {', '.join(n for n, _ in known) or 'none'})")
    if not known:
        raise RuntimeError(f"the sigrok source needs sigrok-cli on PATH, a tool in {tools_file()} or {ENV}")
    driver = spec.split(":")[0]
    for n, p in known:
        if driver in _drivers(p):
            return n, p
    raise RuntimeError(f"driver {driver}: none of the sigrok-cli programs has it (known: {', '.join(n for n, _ in known)})")


def parse_target(target: str) -> tuple[str, str | None]:
    """DRIVER[:KEY=VALUE...][?cli=NAME|PATH] -> (the -d spec, the tool asked for)."""
    spec, _, query = target.partition("?")
    cli = None
    for kv in filter(None, query.split("&")):
        k, _, v = kv.partition("=")
        if k != "cli" or not v:
            raise ValueError(f"sigrok:{target}: {kv}: the only option after ? is cli=NAME|PATH")
        cli = v
    if not spec:
        raise ValueError("sigrok:<driver>[?cli=NAME|PATH], e.g. sigrok:fx2lafw")
    return spec, cli


def capture(target: str, req: Request) -> Result:
    if req.soft_trigger is not None:
        raise ValueError("a software trigger rides on the Rust drivers' shared flow: sigrok's capture does not take one")
    if req.glitch_filter_ns:
        raise ValueError("a glitch filter is an OEP probe's (--glitch-filter): sigrok captures every pulse")
    if req.threshold_v is not None:
        raise ValueError("--threshold: give sigrok's own option in the driver string (e.g. sigrok:DRIVER:...)")
    if req.resolution:
        raise ValueError("sigrok keeps every channel as samples: a resolution (NAME=ID/MODE:D) needs an OEP probe with "
                         "capture format 1")
    spec, cli = parse_target(target)
    tool, exe = tool_for(spec, cli)
    from .._engine import fileio
    from .._engine.srio import read_sr
    if req.analog:                  # sigrok has one rate per device: analog ids ride with the logic ones
        if req.analog_rate_hz not in (None, req.rate_hz):
            raise ValueError("sigrok gives one rate per device: --analog-rate must be left out or equal --rate")
        req = type(req)(req.channels + [(n, c) for n, c, _ in req.analog], req.rate_hz, req.samples, req.trigger,
                        req.pretrigger, req.timeout_s)
    ids = {name: cid for name, cid in req.channels}
    with tempfile.TemporaryDirectory() as d:
        out = Path(d) / "c.sr"
        cmd = [exe, "-d", spec, "--config", f"samplerate={req.rate_hz}", "--samples", str(req.samples),
               "-C", ",".join(cid for _, cid in req.channels), "-O", "srzip", "-o", str(out)]
        if req.trigger:
            if req.trigger[0] not in ids:
                raise ValueError(f"trigger {req.trigger[0]}: this device has no external trigger input")
            cmd += ["-t", f"{ids[req.trigger[0]]}={TRIGGER[req.trigger[1]]}", "-w"]
            if req.pretrigger is not None:
                cmd[4:4] = ["--config", f"captureratio={max(0, min(100, round(100 * req.pretrigger / req.samples)))}"]
        wait = req.samples / req.rate_hz + req.timeout_s + 10
        try:
            r = subprocess.run(cmd, capture_output=True, text=True, timeout=wait)
        except subprocess.TimeoutExpired:
            if req.trigger:
                raise TimeoutError(f"{tool}: no trigger came in {req.timeout_s} s") from None
            raise
        if r.returncode == 0 and not out.exists() and req.trigger:
            raise TimeoutError(f"{tool}: no trigger came (sigrok-cli stopped waiting)")
        if r.returncode != 0 or not out.exists():
            raise RuntimeError(f"{tool} failed ({r.returncode}): {r.stderr.strip() or r.stdout.strip()}")
        cap = read_sr(out)
    by_id = {c.name: c for c in cap.channels}
    an_id = {a.name: a for a in cap.analog}
    missing = [cid for _, cid in req.channels if cid not in by_id and cid not in an_id]
    if missing:
        raise RuntimeError(f"sigrok did not return channels {missing} (got {sorted([*by_id, *an_id])})")
    chans = []
    for name, cid in req.channels:
        c = fileio.to_channel(by_id[cid], cap.n_samples) if cid in by_id else fileio.to_analog(an_id[cid])
        c.name = name
        chans.append(c)
    meta = {"driver": spec, "sigrok_cli": tool, "device_channels": ids}
    lost = []
    if cap.n_samples < req.samples:
        why = r.stderr.strip()
        lost.append({"after_part": 0, "stopped": True,
                     "reason": f"{tool} gave {cap.n_samples} of the {req.samples} samples asked for" + (f": {why}" if why else "")})
    return Result(Fraction(cap.rate).limit_denominator(10**9), chans, meta, lost=lost)
