"""The GUI's bench on a machine, the same way each time (the GUI bench workflow, .github/workflows/gui-bench.yml; gui
study §18.16): the desktop app's `--bench`, the web app's bench in a headless Chrome (web/tools/bench.mjs), the core's
examples/view_bench; each scenario once to warm up (left out), then N times; every report kept as it was written, and a
summary JSON of each metric's median over the repeats, per machine and scenario, that bench/gui_compare.py compares.
Standard library only.

    python bench/gui_bench.py machine --out DIR/LABEL
    python bench/gui_bench.py desktop --out DIR/LABEL --exe target/release/wireskein-gui --scenario NAME=ARGS ... [--xvfb]
    python bench/gui_bench.py core    --out DIR/LABEL --exe target/release/examples/view_bench
    python bench/gui_bench.py web     --out DIR/LABEL --web web [--chrome /usr/bin/google-chrome] --scenario NAME=QUERY ...
    python bench/gui_bench.py summary DIR --out DIR/summary.json [--run-id ID] [--note TEXT]

DIR/LABEL/machine.json (the CPU, the OS, the runner's image, the tools' versions; the web leg's machine.web.json), DIR/LABEL/LEG/SCENARIO/warmup.txt,
r1.txt ... (the reports), r1.log ... (what the program printed), status.json (each run's exit, seconds, error). A run
that fails (no window, no adapter, a time out) is kept as failed in status.json and the summary; the command still
exits 0 so the other legs run (the summary step fails the job at the end).

The numbers here are CPU-side: on GitHub's runners there is no GPU (Mesa's lavapipe / llvmpipe on Linux, WARP on
Windows, SwiftShader in Chrome), so fps and frame times are the software renderer's, compared run to run only."""

from __future__ import annotations

import os
import sys

# bench/ holds select.py (the algorithm selector), which would hide the standard library's select (socket and
# subprocess import it): this script's directory goes after the standard library, still there for its neighbours
_HERE = os.path.dirname(os.path.abspath(__file__))
if sys.path and os.path.abspath(sys.path[0] or ".") == _HERE:
    sys.path.append(sys.path.pop(0))

import argparse
import json
import platform
import re
import shlex
import shutil
import socket
import statistics
import subprocess
import time
from datetime import datetime, timezone
from pathlib import Path

FORMAT = "wireskein-gui-bench 1"
TIMEOUT_S = 1200

# --- the machine ------------------------------------------------------------------------------------------------


def _cpu_model() -> str:
    if sys.platform.startswith("linux"):
        try:
            for ln in Path("/proc/cpuinfo").read_text().splitlines():
                if ln.startswith("model name"):
                    return ln.split(":", 1)[1].strip()
        except OSError:
            pass
    if sys.platform == "win32":
        try:
            import winreg

            k = winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0")
            return str(winreg.QueryValueEx(k, "ProcessorNameString")[0]).strip()
        except OSError:
            pass
    if sys.platform == "darwin":
        r = _out(["sysctl", "-n", "machdep.cpu.brand_string"])
        if r:
            return r
    return platform.processor() or "?"


def _memory_gb() -> float | None:
    if sys.platform.startswith("linux"):
        try:
            for ln in Path("/proc/meminfo").read_text().splitlines():
                if ln.startswith("MemTotal:"):
                    return round(int(ln.split()[1]) / 1024 / 1024, 1)
        except OSError:
            return None
    if sys.platform == "win32":
        import ctypes

        class MS(ctypes.Structure):
            _fields_ = [("dwLength", ctypes.c_ulong), ("dwMemoryLoad", ctypes.c_ulong),
                        ("ullTotalPhys", ctypes.c_ulonglong), ("ullAvailPhys", ctypes.c_ulonglong),
                        ("ullTotalPageFile", ctypes.c_ulonglong), ("ullAvailPageFile", ctypes.c_ulonglong),
                        ("ullTotalVirtual", ctypes.c_ulonglong), ("ullAvailVirtual", ctypes.c_ulonglong),
                        ("ullAvailExtendedVirtual", ctypes.c_ulonglong)]

        m = MS()
        m.dwLength = ctypes.sizeof(MS)
        if ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(m)):  # type: ignore[attr-defined]
            return round(m.ullTotalPhys / 1024**3, 1)
    return None


def _out(cmd: list[str]) -> str:
    try:
        r = subprocess.run(cmd, capture_output=True, text=True, timeout=60)
        return (r.stdout or r.stderr).strip().splitlines()[0] if (r.stdout or r.stderr).strip() else ""
    except (OSError, subprocess.SubprocessError):
        return ""


def _os_name() -> str:
    if sys.platform.startswith("linux"):
        try:
            for ln in Path("/etc/os-release").read_text().splitlines():
                if ln.startswith("PRETTY_NAME="):
                    return ln.split("=", 1)[1].strip().strip('"') + f" (kernel {platform.release()})"
        except OSError:
            pass
    return platform.platform()


def machine(out: Path, chrome: str | None = None, name: str = "machine.json") -> dict:
    m = {
        "cpu": _cpu_model(),
        "cores": os.cpu_count(),
        "memory_gb": _memory_gb(),
        "os": _os_name(),
        "arch": platform.machine(),
        # GitHub's runner image (empty elsewhere)
        "runner": {k: os.environ[k] for k in ("RUNNER_OS", "RUNNER_ARCH", "ImageOS", "ImageVersion", "RUNNER_NAME")
                   if os.environ.get(k)},
        "host": "github" if os.environ.get("GITHUB_ACTIONS") == "true" else "local",
        "tools": {"rustc": _out(["rustc", "--version"]), "python": platform.python_version()},
    }
    if shutil.which("node"):
        m["tools"]["node"] = _out(["node", "--version"])
    if chrome and Path(chrome).exists():
        m["tools"]["chrome"] = _out([chrome, "--version"])
    if sys.platform.startswith("linux"):
        try:
            m["load_at_start"] = [round(x, 2) for x in os.getloadavg()]
        except OSError:
            pass
    out.mkdir(parents=True, exist_ok=True)
    p = out / name
    old = json.loads(p.read_text()) if p.exists() else {}
    old.update({k: v for k, v in m.items() if k != "tools"})
    old.setdefault("tools", {}).update({k: v for k, v in m["tools"].items() if v})
    p.write_text(json.dumps(old, indent=1) + "\n")
    return old


# --- running -----------------------------------------------------------------------------------------------------


def _run(cmd: list[str], log: Path, cwd: Path | None = None, env: dict | None = None) -> dict:
    t = time.monotonic()
    try:
        with log.open("w", encoding="utf-8", errors="replace") as f:
            f.write("$ " + " ".join(shlex.quote(c) for c in cmd) + "\n")
            f.flush()
            r = subprocess.run(cmd, stdout=f, stderr=subprocess.STDOUT, cwd=cwd, env=env, timeout=TIMEOUT_S)
        rc, err = r.returncode, None
    except subprocess.TimeoutExpired:
        rc, err = None, f"timed out after {TIMEOUT_S} s"
    except OSError as e:
        rc, err = None, str(e)
    return {"rc": rc, "seconds": round(time.monotonic() - t, 1), "error": err}


def _tail(log: Path, n: int = 12) -> str:
    try:
        return "\n".join(log.read_text(encoding="utf-8", errors="replace").splitlines()[-n:])
    except OSError:
        return ""


def _repeat(name: str, d: Path, repeats: int, warmup: bool, one) -> None:
    """`one(report, log)` runs once and returns _run's dict; warm-up first, then the repeats; status.json."""
    d.mkdir(parents=True, exist_ok=True)
    runs = []
    if warmup:
        s = one(d / "warmup.txt", d / "warmup.log")
        s["run"] = "warmup"
        if s["error"] or s["rc"] != 0 or not (d / "warmup.txt").exists():
            s["error"] = s["error"] or f"no report (exit {s['rc']})"
            s["tail"] = _tail(d / "warmup.log")
        runs.append(s)
        print(f"{name}: warm-up {s['seconds']} s{' FAILED: ' + s['error'] if s.get('error') else ''}", flush=True)
    for k in range(1, repeats + 1):
        rep = d / f"r{k}.txt"
        s = one(rep, d / f"r{k}.log")
        s["run"] = f"r{k}"
        if s["error"] or s["rc"] != 0 or not rep.exists():
            s["error"] = s["error"] or (f"exit {s['rc']}" if rep.exists() else f"no report (exit {s['rc']})")
            s["tail"] = _tail(d / f"r{k}.log")
        print(f"{name}: r{k} {s['seconds']} s{' FAILED: ' + s['error'] if s.get('error') else ''}", flush=True)
        runs.append(s)
    (d / "status.json").write_text(json.dumps({"scenario": name, "runs": runs}, indent=1) + "\n")


def _scenarios(items: list[str]) -> list[tuple[str, str]]:
    out = []
    for s in items:
        name, _, rest = s.partition("=")
        if not name or not rest:
            raise SystemExit(f"--scenario NAME=ARGS: {s!r}")
        out.append((name, rest))
    return out


def desktop(a) -> None:
    out = Path(a.out)
    exe = str(Path(a.exe).resolve())
    wrap: list[str] = []
    if a.xvfb:
        # one X server for each run (xvfb-run -a: a free display), the screen larger than the window
        wrap = ["xvfb-run", "-a", "-s", "-screen 0 1920x1080x24"]
    for i, (name, args) in enumerate(_scenarios(a.scenario)):
        def one(rep: Path, log: Path, args=args) -> dict:
            cmd = wrap + [exe, *shlex.split(args), "--size", a.size, "--no-config", "--bench", str(rep.resolve())]
            env = dict(os.environ)
            env.pop("WAYLAND_DISPLAY", None)
            return _run(cmd, log, env=env)

        _repeat(f"desktop/{name}", out / "desktop" / name, a.repeats, warmup=not a.no_warmup and (i == 0 or a.warm_each), one=one)
    machine(out)


def core(a) -> None:
    out = Path(a.out)
    exe = str(Path(a.exe).resolve())

    def one(rep: Path, log: Path) -> dict:
        s = _run([exe, *shlex.split(a.args)], log)
        # the example prints its report: kept as the report (the log less the command line)
        text = log.read_text(encoding="utf-8", errors="replace").split("\n", 1)[-1] if log.exists() else ""
        if s["rc"] == 0 and text.strip():
            rep.write_text(text, encoding="utf-8")
        return s

    _repeat("core/view_bench", out / "core" / "view_bench", a.repeats, warmup=not a.no_warmup, one=one)
    machine(out)


def _free_port() -> int:
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def web(a) -> None:
    out = Path(a.out)
    webdir = Path(a.web).resolve()
    if not (webdir / "dist" / "index.html").exists():
        raise SystemExit(f"no {webdir / 'dist'}: build the web app first (sh web/build.sh)")
    files = Path(a.files).resolve()
    port = _free_port()
    serve = subprocess.Popen(["node", str(webdir / "tools" / "serve.mjs"), "--port", str(port), "--files", str(files)],
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    try:
        assert serve.stdout is not None
        first = serve.stdout.readline()
        if "serving" not in first:
            raise SystemExit(f"serve.mjs did not start: {first}")
        base = f"http://127.0.0.1:{port}/"
        for i, (name, query) in enumerate(_scenarios(a.scenario)):
            def one(rep: Path, log: Path, query=query) -> dict:
                url = f"{base}?{query}&bench=1"
                cmd = ["node", str(webdir / "tools" / "bench.mjs"), url, "--bench", str(rep.resolve()),
                       "--size", a.size, "--chrome", a.chrome, "--timeout", str(TIMEOUT_S - 60)]
                return _run(cmd, log, cwd=webdir)

            _repeat(f"web/{name}", out / "web" / name, a.repeats, warmup=not a.no_warmup and (i == 0 or a.warm_each), one=one)
    finally:
        serve.terminate()
        try:
            serve.wait(10)
        except subprocess.TimeoutExpired:
            serve.kill()
    # a file of its own: the web job's and the desktop job's parts land in the same DIR/LABEL, and two artifacts holding
    # one path merged into one directory gave a machine.json of both written over each other (not JSON)
    machine(out, chrome=a.chrome, name="machine.web.json")


# --- reading the reports -----------------------------------------------------------------------------------------

_NUM = r"(-?[0-9]+(?:\.[0-9]+)?(?:e[+-]?[0-9]+)?|NaN|nan|inf)"


def _f(s: str) -> float | None:
    try:
        v = float(s)
    except ValueError:
        return None
    return v if v == v and v not in (float("inf"), float("-inf")) else None


def _table(lines: list[str], start: int) -> tuple[list[str], list[list[str]]]:
    """The markdown table whose header is lines[start]: its header cells and rows."""
    cells = lambda ln: [c.strip() for c in ln.strip().strip("|").split("|")]  # noqa: E731
    head = cells(lines[start])
    rows = []
    for ln in lines[start + 2:]:
        if not ln.startswith("|"):
            break
        rows.append(cells(ln))
    return head, rows


def _key(s: str) -> str:
    return re.sub(r"[^a-z0-9]+", "_", s.lower()).strip("_")


def parse_desktop(text: str) -> tuple[dict, dict]:
    m: dict[str, float | None] = {}
    info: dict[str, str] = {}
    lines = text.splitlines()
    for ln in lines:
        if r := re.search(rf"first paint {_NUM} ms, read {_NUM} ms, summaries {_NUM} s, analysis {_NUM} s", ln):
            m["open.first_paint_ms"], m["open.read_ms"], m["open.summaries_s"], m["open.analysis_s"] = map(_f, r.groups())
        elif ln.startswith("# ") and "first paint" in ln:
            # an opening not finished in time ("-"): what there is
            for k, pat in (("open.first_paint_ms", rf"first paint {_NUM} ms"), ("open.read_ms", rf"read {_NUM} ms"),
                           ("open.summaries_s", rf"summaries {_NUM} s"), ("open.analysis_s", rf"analysis {_NUM} s")):
                if r := re.search(pat, ln):
                    m[k] = _f(r.group(1))
        elif ln.startswith("# window "):
            info["window"] = ln[len("# window "):]
        elif ln.startswith("# gpu: "):
            info["gpu"] = ln[len("# gpu: "):]
        elif ln.startswith("# present: "):
            info["present"] = ln[len("# present: "):].split(";")[0]
        elif ln.startswith("# app: "):
            info["app"] = ln[len("# app: "):]
        elif r := re.match(rf"zoom sweep .*frame ms p50 {_NUM}, p95 {_NUM}, max {_NUM}", ln):
            m["sweep.frame_p50_ms"], m["sweep.frame_p95_ms"], m["sweep.frame_max_ms"] = map(_f, r.groups())
        elif r := re.match(rf"memory: model {_NUM} MB, rss {_NUM} MB", ln):
            m["memory.model_mb"], m["memory.rss_mb"] = map(_f, r.groups())
        elif r := re.match(rf"main thread CPU over the run: {_NUM} ms", ln):
            m["run.main_thread_cpu_ms"] = _f(r.group(1))
        elif r := re.match(rf"bench: {_NUM} s from the start", ln):
            m["run.seconds"] = _f(r.group(1))
    for i, ln in enumerate(lines):
        if ln.startswith("| ticks/px | fps"):
            _, rows = _table(lines, i)
            for z, r in enumerate(rows):
                p50, _, p95 = r[2].partition("/")
                m[f"z{z}.ticks_per_px"] = _f(r[0])
                m[f"z{z}.fps"] = _f(r[1])
                m[f"z{z}.frame_p50_ms"] = _f(p50.strip())
                m[f"z{z}.frame_p95_ms"] = _f(p95.strip())
                m[f"z{z}.wave_cpu_ms"] = _f(r[3])
        elif ln.startswith("| view | frames"):
            head, rows = _table(lines, i)
            want = {"main CPU": "main_cpu_ms", "App::ui": "app_ui_ms", "wave": "wave_ms", "minimap": "minimap_ms",
                    "tessellate": "tessellate_ms", "frame": "eframe_frame_ms", "vertices": "vertices"}
            z = 0
            for r in rows:
                pre = "sweep" if r[0] == "sweep" else f"z{z}"
                if r[0] != "sweep":
                    z += 1
                for h, k in want.items():
                    if h in head:
                        m[f"{pre}.{k}"] = _f(r[head.index(h)])
    zs = [v for k, v in m.items() if re.fullmatch(r"z[0-9]+\.main_cpu_ms", k) and v is not None]
    if zs:
        m["zooms.main_cpu_ms_mean"] = sum(zs) / len(zs)
    m.pop("z0.ticks_per_px", None)
    return {k: v for k, v in m.items() if v is not None and not k.endswith("ticks_per_px")}, info


def parse_web(text: str) -> tuple[dict, dict]:
    m: dict[str, float | None] = {}
    info: dict[str, str] = {}
    lines = text.splitlines()
    for ln in lines:
        if ln.startswith("# ") and "first paint" in ln:
            for k, pat in (("open.first_paint_ms", rf"first paint {_NUM} ms"), ("open.read_ms", rf"read {_NUM} ms"),
                           ("open.parse_ms", rf"parse {_NUM} ms"), ("open.summaries_s", rf"summaries {_NUM} s"),
                           ("open.analysis_s", rf"analysis {_NUM} s"),
                           ("open.engine_worker_s", rf"the engine's worker {_NUM} s"),
                           ("open.analysis_take_ms", rf"taken in {_NUM} ms"),
                           ("open.longest_job_step_ms", rf"longest job step {_NUM} ms")):
                if r := re.search(pat, ln):
                    m[k] = _f(r.group(1))
            if r := re.search(r"renderer (.*)$", ln):
                info["gpu"] = r.group(1)
        elif r := re.match(rf"zoom sweep .*frame ms p50 {_NUM}, p95 {_NUM}, max {_NUM}; waveform CPU ms {_NUM} avg, {_NUM} max", ln):
            (m["sweep.frame_p50_ms"], m["sweep.frame_p95_ms"], m["sweep.frame_max_ms"], m["sweep.wave_cpu_ms"],
             m["sweep.wave_cpu_max_ms"]) = map(_f, r.groups())
        elif ln.startswith("memory: summaries"):
            for k, pat in (("memory.summaries_mb", rf"summaries {_NUM} MB"), ("memory.core_wasm_mb", rf"core worker's wasm {_NUM} MB"),
                           ("memory.engine_wasm_mb", rf"engine worker's wasm {_NUM} MB"), ("memory.js_heap_mb", rf"JS heap {_NUM} MB")):
                if r := re.search(pat, ln):
                    m[k] = _f(r.group(1))
        elif r := re.match(rf"page main thread over the bench .*: {_NUM} ms busy \(script {_NUM} ms\) in {_NUM} s", ln):
            m["run.page_main_busy_ms"], m["run.page_script_ms"], m["run.seconds"] = map(_f, r.groups())
        elif r := re.match(rf"Chrome processes RSS {_NUM} MB", ln):
            m["memory.chrome_rss_mb"] = _f(r.group(1))
    for i, ln in enumerate(lines):
        if ln.startswith("| ticks/px | fps"):
            _, rows = _table(lines, i)
            for z, r in enumerate(rows):
                p50, _, p95 = r[2].partition("/")
                m[f"z{z}.fps"] = _f(r[1])
                m[f"z{z}.frame_p50_ms"] = _f(p50.strip())
                m[f"z{z}.frame_p95_ms"] = _f(p95.strip())
                w = re.match(rf"{_NUM}\s*\({_NUM}\)", r[3])
                if w:
                    m[f"z{z}.wave_cpu_ms"], m[f"z{z}.wasm_ms"] = _f(w.group(1)), _f(w.group(2))
    zs = [v for k, v in m.items() if re.fullmatch(r"z[0-9]+\.wave_cpu_ms", k) and v is not None]
    if zs:
        m["zooms.wave_cpu_ms_mean"] = sum(zs) / len(zs)
    return {k: v for k, v in m.items() if v is not None}, info


def parse_core(text: str) -> tuple[dict, dict]:
    m: dict[str, float | None] = {}
    info: dict[str, str] = {}
    lines = text.splitlines()
    pats = [
        (rf"^summary: .* built in {_NUM} s .*, {_NUM} MB \(", ("summary.build_s", "summary.mb")),
        (rf"^tiles: 200 frames of a pan in {_NUM} ms \({_NUM} µs a frame, worst {_NUM} µs\)",
         ("tiles.pan_ms", "tiles.frame_us", "tiles.worst_us")),
        (rf"^in memory: .*summary built in {_NUM} ms", ("in_memory.summary_ms",)),
        (rf"whole view, one line: summary {_NUM} µs, a binary search a pixel {_NUM} µs",
         ("in_memory.view_summary_us", "in_memory.view_bsearch_us")),
        (rf"^annotations: .* indexed in {_NUM} ms, {_NUM} MB", ("ann.index_ms", "ann.mb")),
        (rf"^analog: .* bands built in {_NUM} ms, {_NUM} MB", ("analog.build_ms", "analog.mb")),
        (rf"^session: .* in {_NUM} s", ("session.open_s",)),
        (rf"^overview at .* px: {_NUM} µs", ("session.overview_us",)),
        (rf"^rss at end: {_NUM} MB", ("memory.rss_end_mb",)),
    ]
    layout = analog = 0
    for ln in lines:
        if ln.startswith("# wireskein-view bench:"):
            info["args"] = ln[len("# wireskein-view bench: "):]
        for pat, keys in pats:
            if r := re.search(pat, ln):
                for k, v in zip(keys, r.groups()):
                    m[k] = _f(v)
        if r := re.match(rf"^(.*) in steps: {_NUM} s, {_NUM} steps, median {_NUM} ms, p99 {_NUM} ms, longest {_NUM} ms", ln):
            k = "steps." + _key(r.group(1))
            m[k + ".total_s"], m[k + ".median_ms"], m[k + ".p99_ms"], m[k + ".longest_ms"] = (
                _f(r.group(2)), _f(r.group(4)), _f(r.group(5)), _f(r.group(6)))
        if r := re.search(rf"layout at .* ticks/px: {_NUM} µs", ln):
            m[f"ann.layout{layout}_us"] = _f(r.group(1))
            layout += 1
        if r := re.search(rf"read at .* ticks/px: {_NUM} µs", ln):
            m[f"analog.read{analog}_us"] = _f(r.group(1))
            analog += 1
    for i, ln in enumerate(lines):
        if ln.startswith("| ticks/px | frame (16 lines)"):
            _, rows = _table(lines, i)
            for z, r in enumerate(rows):
                m[f"frame16.z{z}_us"] = _f(r[1])
        elif ln.startswith("| zoom | scene"):
            _, rows = _table(lines, i)
            for r in rows:
                z = _key(r[0])
                m[f"scene.{z}.first_us"], m[f"scene.{z}.next_us"] = _f(r[1]), _f(r[2])
    return {k: v for k, v in m.items() if v is not None}, info


PARSERS = {"desktop": parse_desktop, "web": parse_web, "core": parse_core}


def summarize(root: Path, run_id: str | None, note: str) -> dict:
    s: dict = {
        "format": FORMAT,
        "run": run_id,
        "commit": os.environ.get("GITHUB_SHA") or _out(["git", "rev-parse", "HEAD"]),
        "made": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "note": note,
        "how": "each scenario warmed up once (left out), then repeated; each metric's median, min and max over the "
               "repeats that wrote a report. CPU-side numbers: no GPU on the runners (software renderers), so fps "
               "and frame times compare run to run on the same runner image only.",
        "machines": {},
        "results": {},
        "failed": [],
    }
    for mdir in sorted({p.parent for p in root.glob("*/machine*.json")}):
        label = mdir.name
        # machine.json (the desktop's legs) then machine.web.json (the web's), merged; one that cannot be read is
        # said, not the end of the summary
        m: dict = {}
        for f in sorted(mdir.glob("machine*.json"), key=lambda f: (f.name != "machine.json", f.name)):
            try:
                one = json.loads(f.read_text())
            except (OSError, ValueError) as e:
                s["failed"].append({"machine": label, "scenario": f.name, "run": "-",
                                    "error": f"{type(e).__name__}: {e}"})
                continue
            tools = {**m.get("tools", {}), **one.get("tools", {})}
            m.update(one)
            m["tools"] = tools
        s["machines"][label] = m
        res = s["results"].setdefault(label, {})
        for st in sorted(mdir.glob("*/*/status.json")):
            leg, name = st.parent.parent.name, st.parent.name
            status = json.loads(st.read_text())
            per: dict[str, list[float]] = {}
            info: dict[str, str] = {}
            ok = 0
            for r in status["runs"]:
                if r["run"] == "warmup":
                    if r.get("error"):
                        s["failed"].append({"machine": label, "scenario": f"{leg}/{name}", "run": "warmup",
                                            "error": r["error"], "tail": r.get("tail", "")})
                    continue
                rep = st.parent / f"{r['run']}.txt"
                if r.get("error") or not rep.exists():
                    s["failed"].append({"machine": label, "scenario": f"{leg}/{name}", "run": r["run"],
                                        "error": r.get("error") or "no report", "tail": r.get("tail", "")})
                    continue
                m, inf = PARSERS[leg](rep.read_text(encoding="utf-8", errors="replace"))
                if not m:
                    s["failed"].append({"machine": label, "scenario": f"{leg}/{name}", "run": r["run"],
                                        "error": "a report with no numbers", "tail": ""})
                    continue
                ok += 1
                info = info or inf
                for k, v in m.items():
                    per.setdefault(k, []).append(v)
            res[f"{leg}/{name}"] = {
                "runs": ok,
                "info": info,
                "metrics": {k: {"median": round(statistics.median(v), 4), "min": min(v), "max": max(v), "n": len(v)}
                            for k, v in sorted(per.items())},
            }
    if not s["machines"]:
        # no part came (each leg failed before it kept its reports): said, so the run is not taken for a pass
        s["failed"].append({"machine": "-", "scenario": "-", "run": "-",
                            "error": f"no part's reports under {root} (every leg failed before keeping them?)",
                            "tail": ""})
    return s


def summary(a) -> None:
    root = Path(a.dir)
    s = summarize(root, a.run_id, a.note)
    out = Path(a.out)
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps(s, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    md = markdown(s)
    print(md)
    if os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(os.environ["GITHUB_STEP_SUMMARY"], "a", encoding="utf-8") as f:
            f.write(md + "\n")
    if a.fail_on_failed and s["failed"]:
        raise SystemExit(f"{len(s['failed'])} run(s) failed: see failed in {out}")


HEADLINE = {
    "desktop": ["open.first_paint_ms", "open.summaries_s", "open.analysis_s", "zooms.main_cpu_ms_mean",
                "z0.main_cpu_ms", "sweep.main_cpu_ms", "sweep.frame_p50_ms", "memory.rss_mb"],
    "web": ["open.first_paint_ms", "open.summaries_s", "open.analysis_s", "open.longest_job_step_ms",
            "zooms.wave_cpu_ms_mean", "sweep.wave_cpu_ms", "run.page_main_busy_ms", "memory.chrome_rss_mb"],
    "core": ["summary.build_s", "frame16.z0_us", "tiles.frame_us", "steps.summaries_made_up_lines.longest_ms",
             "session.open_s", "scene.1e0.next_us", "session.overview_us", "memory.rss_end_mb"],
}


def markdown(s: dict) -> str:
    out = [f"### GUI bench {s.get('run') or ''}", ""]
    for label, mach in s["machines"].items():
        out.append(f"**{label}**: {mach.get('cpu')}, {mach.get('cores')} cores, {mach.get('os')}")
        for scen, r in s["results"].get(label, {}).items():
            leg = scen.split("/")[0]
            ms = r["metrics"]
            vals = ", ".join(f"{k} {ms[k]['median']:g}" for k in HEADLINE.get(leg, []) if k in ms)
            out.append(f"- `{scen}` ({r['runs']} runs; {r['info'].get('gpu', '')}): {vals}")
        out.append("")
    if s["failed"]:
        out.append("**failed:**")
        for f in s["failed"]:
            out.append(f"- {f['machine']} `{f['scenario']}` {f['run']}: {f['error']}")
    return "\n".join(out)


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("machine")
    p.add_argument("--out", required=True)
    p.add_argument("--chrome", default=None)
    for name in ("desktop", "core", "web"):
        p = sub.add_parser(name)
        p.add_argument("--out", required=True, help="DIR/LABEL: this machine's reports")
        p.add_argument("--repeats", type=int, default=3)
        p.add_argument("--no-warmup", action="store_true")
        if name != "core":
            p.add_argument("--scenario", action="append", required=True)
            p.add_argument("--size", default="1600x960")
            p.add_argument("--warm-each", action="store_true", help="warm up before every scenario (else the first)")
    p = sub.choices["desktop"]
    p.add_argument("--exe", required=True)
    p.add_argument("--xvfb", action="store_true", help="each run in xvfb-run (Linux without a screen)")
    p = sub.choices["core"]
    p.add_argument("--exe", required=True)
    p.add_argument("--args", default="")
    p = sub.choices["web"]
    p.add_argument("--web", default="web")
    p.add_argument("--files", default="tests/data")
    p.add_argument("--chrome", default=os.environ.get("CHROME", "/usr/bin/google-chrome"))
    p = sub.add_parser("summary")
    p.add_argument("dir")
    p.add_argument("--out", required=True)
    p.add_argument("--run-id", default=None)
    p.add_argument("--note", default="")
    p.add_argument("--fail-on-failed", action="store_true")
    a = ap.parse_args()
    if a.cmd == "machine":
        print(json.dumps(machine(Path(a.out), a.chrome), indent=1))
    else:
        {"desktop": desktop, "core": core, "web": web, "summary": summary}[a.cmd](a)


if __name__ == "__main__":
    main()
