"""Two GUI bench runs side by side (bench/gui_bench.py's summary.json, the artifact gui-bench-<run id> of the GUI
bench workflow): each metric's median per machine and scenario, old -> new, and its change. Standard library only.

    python bench/gui_compare.py OLD NEW [--threshold 5] [--floor 0.05] [--moved | --all] [--machine LABEL] [--scenario TEXT]

OLD and NEW: a summary.json, or a directory that holds one (an artifact's zip unpacked). By default each scenario's
headline metrics (bench/gui_bench.py HEADLINE: the opening, the frame's main-thread CPU, the waveform's CPU, memory)
and the count of the others that moved; --moved lists every metric that moved, --all every metric. A metric moved
when it changed by --threshold % or more and by --floor or more in its own unit (a 0 -> 0.005 ms is no change). '!'
marks a move past the repeats' own spread (both runs repeated at least twice and their min..max ranges apart). fps
is better higher, everything else lower. GitHub's runners are not all the same CPU: when the CPU model differs the
machine's header says so, and times compare loosely then."""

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
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from gui_bench import HEADLINE  # noqa: E402


def load(p: str) -> dict:
    path = Path(p)
    if path.is_dir():
        found = sorted(path.rglob("summary.json"))
        if not found:
            raise SystemExit(f"{p}: no summary.json in it")
        path = found[0]
    s = json.loads(path.read_text(encoding="utf-8"))
    if not str(s.get("format", "")).startswith("wireskein-gui-bench"):
        raise SystemExit(f"{path}: not a GUI bench summary")
    return s


def higher_is_better(metric: str) -> bool:
    return metric.endswith(".fps")


def fmt(x: float) -> str:
    a = abs(x)
    if a >= 1000:
        return f"{x:.0f}"
    if a >= 100:
        return f"{x:.1f}"
    if a >= 1:
        return f"{x:.2f}"
    return f"{x:.3g}"


def compare(old: dict, new: dict, threshold: float, floor: float, mode: str, machine: str | None,
            scen_filter: str | None) -> list[str]:
    shown = {"headline": "the headline metrics", "moved": "every metric that moved", "all": "every metric"}[mode]
    out = [f"old: {old.get('run') or '?'} ({str(old.get('commit') or '?')[:10]}, {old.get('made', '?')})",
           f"new: {new.get('run') or '?'} ({str(new.get('commit') or '?')[:10]}, {new.get('made', '?')})",
           f"shown: {shown}; moved = {threshold:g} % and {floor:g} or more; '!' = past both runs' repeat ranges; "
           "worse / better by the metric's direction (fps higher, the rest lower)", ""]
    worse = better = 0
    for label in sorted(set(old.get("results", {})) | set(new.get("results", {}))):
        if machine and machine != label:
            continue
        mo, mn = old.get("machines", {}).get(label, {}), new.get("machines", {}).get(label, {})
        out.append(f"## {label}")
        if mo.get("cpu") == mn.get("cpu"):
            out.append(f"   cpu {mn.get('cpu')}, {mn.get('cores')} cores; {mn.get('os')}")
        else:
            out.append(f"   cpu DIFFERS: {mo.get('cpu')} -> {mn.get('cpu')} (times compare loosely)")
            out.append(f"   os {mo.get('os')} -> {mn.get('os')}")
        if mo.get("load_at_start") or mn.get("load_at_start"):
            out.append(f"   load at start {mo.get('load_at_start')} -> {mn.get('load_at_start')}")
        ro, rn = old.get("results", {}).get(label, {}), new.get("results", {}).get(label, {})
        for scen in sorted(set(ro) | set(rn)):
            if scen_filter and scen_filter not in scen:
                continue
            if scen not in ro or scen not in rn:
                out.append(f"   {scen}: only in {'new' if scen in rn else 'old'}")
                continue
            a, b = ro[scen]["metrics"], rn[scen]["metrics"]
            io, inew = ro[scen].get("info", {}), rn[scen].get("info", {})
            head = HEADLINE.get(scen.split("/")[0], [])
            rows = []
            moved = 0
            keys = sorted(set(a) | set(b), key=lambda k: (k not in head, head.index(k) if k in head else 0, k))
            for k in keys:
                if k not in a or k not in b:
                    if mode == "all":
                        rows.append(f"     {k:<44} {'only in ' + ('new' if k in b else 'old')}")
                    continue
                x, y = a[k]["median"], b[k]["median"]
                pct = (y - x) / abs(x) * 100 if x else (0.0 if y == x else float("inf"))
                big = abs(pct) >= threshold and abs(y - x) >= floor
                repeated = a[k].get("n", 1) >= 2 and b[k].get("n", 1) >= 2
                apart = repeated and (b[k]["min"] > a[k]["max"] or b[k]["max"] < a[k]["min"])
                verdict = ""
                if big:
                    moved += 1
                    good = (pct > 0) == higher_is_better(k)
                    verdict = "better" if good else "worse"
                    if apart:
                        worse += not good
                        better += good
                if mode == "all" or (mode == "moved" and big) or (mode == "headline" and k in head):
                    rows.append(f"     {k:<44} {fmt(x):>10} -> {fmt(y):>10}  {pct:+7.1f} % {'!' if big and apart else ' '} {verdict}")
            out.append(f"   {scen}: {ro[scen]['runs']} -> {rn[scen]['runs']} runs, {moved} of {len(set(a) & set(b))} metrics moved")
            for key in ("gpu", "window", "present"):
                if io.get(key) != inew.get(key):
                    out.append(f"     ({key} differs: {io.get(key)} -> {inew.get(key)})")
            out.extend(rows)
        out.append("")
    for f in new.get("failed", []):
        out.append(f"new run failed: {f['machine']} {f['scenario']} {f['run']}: {f['error']}")
    out.append(f"moved past the repeats' spread: {worse} worse, {better} better")
    return out


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("old")
    ap.add_argument("new")
    ap.add_argument("--threshold", type=float, default=5.0, help="percent (5)")
    ap.add_argument("--floor", type=float, default=0.05, help="the least change in the metric's unit (0.05)")
    g = ap.add_mutually_exclusive_group()
    g.add_argument("--moved", action="store_true", help="every metric that moved")
    g.add_argument("--all", action="store_true", help="every metric, moved or not")
    ap.add_argument("--machine", default=None, help="one machine's label (e.g. ubuntu-24.04)")
    ap.add_argument("--scenario", default=None, help="scenarios whose name holds this text")
    a = ap.parse_args()
    mode = "all" if a.all else "moved" if a.moved else "headline"
    sys.stdout.write("\n".join(compare(load(a.old), load(a.new), a.threshold, a.floor, mode, a.machine, a.scenario)) + "\n")


if __name__ == "__main__":
    main()
