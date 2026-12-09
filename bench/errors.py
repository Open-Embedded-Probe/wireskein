"""The errors of one run, for a person to see at once: every case's and algorithm's error, the timeouts, and a shard
stopped early (too many timeouts, or a worker that died and a case that never came back).

    uv run python bench/errors.py RUN_ID DIR [--summary FILE]   # DIR holding the run's *.jsonl and *.meta.json

Prints a Markdown section (appended to FILE, e.g. $GITHUB_STEP_SUMMARY, when given) and, on GitHub Actions, one
annotation for each kind of error on standard output so the run's page shows them. Exit 0 always: the errors are results; the person decides.
"""
import argparse
import json
import os
import sys
from collections import Counter
from pathlib import Path


def collect(run_id: str, d: Path) -> tuple[list[str], list[str], list[str]]:
    errors, timeouts, stops = [], [], []
    for f in sorted(d.glob(f"{run_id}*.jsonl")):
        if f.name.endswith(".ledger.jsonl"):
            continue
        for ln in f.read_text().splitlines():
            if not ln.strip():
                continue
            out = json.loads(ln)
            if "error" in out:
                errors.append(f"{out.get('case')}: {out['error']}")
            for r in out.get("results", []):
                if "error" not in r:
                    continue
                (timeouts if r.get("timeout") else errors).append(f"{out.get('case')} {r['stage']}/{r['algo']}: {r['error']}")
    for f in sorted(d.glob(f"{run_id}*.meta.json")):
        m = json.loads(f.read_text())
        where = f.name.removesuffix(".meta.json")
        if m.get("aborted"):
            stops.append(f"{where}: {m['aborted']}")
        if m.get("stalled"):
            st = m["stalled"]
            stops.append(f"{where}: no case back in {st['seconds']:g} s after {st['after']} (a worker died?); "
                         f"not back: {', '.join(st['cases'][:10])}")
    return errors, timeouts, stops


def kind(e: str) -> str:
    """The error's kind: its algorithm and its exception's name (the first word after the colon)."""
    head, _, msg = e.partition(": ")
    algo = head.split(" ", 1)[1] if " " in head else ""
    return f"{algo} {msg.split(':', 1)[0]}".strip()


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("run_id")
    ap.add_argument("dir")
    ap.add_argument("--summary", default=None, help="append the Markdown here (else to standard output)")
    args = ap.parse_args()
    errors, timeouts, stops = collect(args.run_id, Path(args.dir))
    gh = os.environ.get("GITHUB_ACTIONS") == "true"
    md = []
    if not (errors or timeouts or stops):
        md.append("### Errors\n\nnone\n")
    else:
        md.append(f"### Errors: {len(errors)} errors, {len(timeouts)} timeouts, {len(stops)} stopped shards\n")
    for title, xs in (("Stopped", stops), ("Errors", errors), ("Timeouts", timeouts)):
        if not xs:
            continue
        md.append(f"**{title}**\n")
        by = Counter(kind(x) for x in xs)
        for k, n in by.most_common():
            first = next(x for x in xs if kind(x) == k).splitlines()[0][:200]
            md.append(f"- {n} × `{k}` (first: {first})")
            if gh:
                level = "warning" if title == "Timeouts" else "error"
                print(f"::{level} title=bench {title.lower()}::{n} x {k}; first: {first}")
        md.append("")
    text = "\n".join(md) + "\n"
    if args.summary:
        with open(args.summary, "a") as fh:
            fh.write(text)
    else:
        sys.stdout.write(text)


if __name__ == "__main__":
    main()
