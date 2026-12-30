#!/usr/bin/env python3
"""A device report (docs/device-report.md: what was said between WireSkein and a device that could not be used), for
whoever is to put WireSkein right:

    python tools/device_report.py show REPORT.zip [--all]
    python tools/device_report.py replay REPORT.zip [--port N] [--once]

`show` prints what went wrong and what was said last. `replay` stands in for the device on 127.0.0.1: it answers what
WireSkein asks as the device did, so the same failure is had without the device. For the kinds spoken to by text or
bytes: `scope`, `ppk2`, `meter`, `readings`. Those by a maker's library (`picoscope`, `digilent`) have each call with
what it gave in the report, to be written into a test's stand-in.
"""

import argparse
import json
import socket
import sys
import time
import zipfile
from dataclasses import dataclass, field
from pathlib import Path

FORMAT = "wireskein-device-report/1"
PORT_OF = {"scope": "scope:127.0.0.1:{port}", "ppk2": "ppk2:tcp:127.0.0.1:{port}",
           "meter": "meter:DEFINITION@tcp:127.0.0.1:{port}", "readings": "readings:tcp:127.0.0.1:{port}"}
BIGGEST = 256 << 20                    # (a file of a report from a stranger, unpacked)


def load(path) -> tuple[dict, list[dict]]:
    """(report.json, the lines of talk.jsonl, each way's bytes under "data")."""
    with zipfile.ZipFile(path) as z:
        def read(name: str) -> bytes:
            if z.getinfo(name).file_size > BIGGEST:
                raise ValueError(f"{path}: {name} is too big")
            return z.read(name)
        doc = json.loads(read("report.json"))
        if doc.get("format") != FORMAT:
            raise ValueError(f"{path}: {doc.get('format')!r}, this reads {FORMAT!r}")
        talk = [json.loads(line) for line in read("talk.jsonl").splitlines() if line.strip()]
        for e in talk:
            if e["way"] in "<>":
                e["data"] = read(e["file"]) if "file" in e else bytes.fromhex(e["hex"]) if "hex" in e \
                    else e.get("text", "").encode()
    return doc, talk


@dataclass
class Exchange:
    """What was sent to the device (None: nothing yet), what came after it, and how often the same again."""
    asked: bytes | None
    answers: list[tuple[float, bytes, int]] = field(default_factory=list)      # (seconds after, bytes, how many)
    left: int = 1


def exchanges(talk: list[dict], of: str) -> list[Exchange]:
    out = [Exchange(None)]
    at = None
    for e in talk:
        if e["of"] != of or e["way"] not in "<>" or e.get("part") in ("fact", "before"):
            continue
        at = e["t"] if at is None else at
        if e["way"] == ">":
            out.append(Exchange(e["data"], left=1 + e.get("again", 0)))
            at = e["t"]
        else:
            out[-1].answers.append((max(e["t"] - at, 0.0), e["data"], e["bytes"]))
    return out


class Device:
    """The device as its report has it."""

    def __init__(self, talk: list[dict], of: str):
        self.all = exchanges(talk, of)
        self.vicp = of == "scope" and any("port 1861: connected" in e.get("text", "") for e in talk)
        self.text = of == "scope"          # (a line is a question whole; its answers' times do not matter)
        self.asked: list[tuple[bytes, bool]] = []            # what WireSkein sent, and whether the report has it

    def answer(self, sent: bytes) -> Exchange | None:
        """The exchange of the report that begins with `sent`: the first not used up, else the last."""
        same = [e for e in self.all if e.asked == sent]
        self.asked.append((sent, bool(same)))
        if not same:
            return None
        e = next((e for e in same if e.left > 0), same[-1])
        e.left -= 1
        return e

    def longest(self, got: bytes) -> int:
        """How many bytes at the head of `got` are one thing that was sent (0: it is not whole yet)."""
        if self.text:
            return got.find(b"\n") + 1
        known = [len(e.asked) for e in self.all if e.asked and got.startswith(e.asked)]
        return max(known, default=0 if any(e.asked and e.asked.startswith(got) for e in self.all) else len(got))

    def serve(self, c: socket.socket) -> None:
        """One connection, until it is closed."""
        self._send(c, self.all[0], 1)
        got, number = b"", 1
        while True:
            try:
                b = c.recv(65536)
            except OSError:
                return
            if not b:
                return
            got += b
            while got:
                if self.vicp:
                    n = 8 + int.from_bytes(got[4:8], "big")
                    if len(got) < max(n, 8):
                        break
                    sent, number, got = got[8:n], got[2], got[n:]
                else:
                    n = self.longest(got)
                    if not n:
                        break
                    sent, got = got[:n], got[n:]
                e = self.answer(sent)
                if e:
                    self._send(c, e, number)

    def _send(self, c: socket.socket, e: Exchange, number: int) -> None:
        t0 = time.monotonic()
        for after, data, n in e.answers:
            if not self.text:
                time.sleep(max(0.0, after - (time.monotonic() - t0)))
            # (of a long answer the beginning alone may be there: zeros for the rest)
            b = data + bytes(n - len(data))
            if self.vicp:
                b = b.removesuffix(b"\n")
                b = bytes([0x81, 1, number, 0]) + len(b).to_bytes(4, "big") + b
            try:
                c.sendall(b)
            except OSError:
                return


def replay(path, port: int = 0, once: bool = False, ready=None) -> Device:
    """Stands in for the device of a report on 127.0.0.1:`port`, until it is ended (`once`: one connection)."""
    doc, talk = load(path)
    of = next((e["of"] for e in talk if e["way"] in "<>" and e["of"] in PORT_OF), None)
    if of is None:
        raise ValueError(f"{path}: nothing was sent to a device of a kind this can stand in for ({', '.join(PORT_OF)})")
    d = Device(talk, of)
    with socket.create_server(("127.0.0.1", port)) as s:
        port = s.getsockname()[1]
        at = PORT_OF[of].format(port=port) + ("?by=vicp" if d.vicp else "")
        print(f"capture --source {at}", flush=True)
        print(f"  (it was: {' '.join(doc['command']) or doc['by']})", flush=True)
        if ready:
            ready(port)
        while True:
            c, _ = s.accept()
            c.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            with c:
                n = len(d.asked)
                d.serve(c)
            for sent, known in d.asked[n:]:
                if not known:
                    print(f"  not in the report: {sent[:200]!r}", flush=True)
            if once:
                return d


def show(path, whole: bool = False) -> None:
    load(path)                                        # (its format)
    with zipfile.ZipFile(path) as z:
        lines = z.read("report.txt").decode("utf-8", "replace").splitlines()
    head = next((k for k, line in enumerate(lines) if line.startswith("== ")), len(lines))
    if not whole and len(lines) > head + 80:
        lines = [*lines[:head + 30], f"... {len(lines) - head - 70} lines (--all)", *lines[-40:]]
    # (a stranger's file: nothing of it is a command to the terminal)
    print("\n".join("".join(c if c.isprintable() else "?" for c in line) for line in lines))


def main() -> None:
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("show", help="what went wrong, and what was said")
    p.add_argument("report", type=Path)
    p.add_argument("--all", action="store_true", help="every line")
    p = sub.add_parser("replay", help="stand in for the device")
    p.add_argument("report", type=Path)
    p.add_argument("--port", type=int, default=0, help="the port to listen on (default: a free one)")
    p.add_argument("--once", action="store_true", help="end after one connection")
    a = ap.parse_args()
    try:
        if a.cmd == "show":
            show(a.report, a.all)
        else:
            replay(a.report, a.port, a.once)
    except (ValueError, OSError, KeyError, zipfile.BadZipFile) as e:
        sys.exit(f"device_report: {e}")
    except KeyboardInterrupt:
        pass


if __name__ == "__main__":
    main()
