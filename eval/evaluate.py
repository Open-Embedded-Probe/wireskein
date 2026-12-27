"""Evaluate what analyze claims against the ground truth (the real records, a frozen set, or seeded scenarios).

    uv run python evaluate.py --set heldout --tag NAME

Writes work/eval-<tag>.json with one record per case and prints a summary. Reads only what analyze exports
(wireskein.decode.analyze and export, mode "all"): each claim's roles, verdict, params, evidence and layers.
"""

from __future__ import annotations

import argparse
import sys
import json
import multiprocessing as mp
import time
from collections import Counter
from difflib import SequenceMatcher

import numpy as np

from wireskein import decode

import corpus
import synth

IN_SCOPE = {"uart", "i2c", "spi", "lin", "dmx512", "rvswd", "swio", "swd", "can", "onewire", "rgb_led", "ir_nec",
            "cec", "swim", "dali", "dcc", "sent", "j1850", "wiegand", "ps2", "usb", "usb_pd", "spdif", "sdmmc", "jtag",
            "mdio", "i2s", "dht", "hx711", "microwire", "dshot", "ook", "hd44780", "lcd8080", "parallel",
            "caliper", "sht1x", "joybus", "hub75", "ssi", "i3c"}
WORK = corpus.WORK


def _ratio(a, b) -> float:
    if a == b:
        return 1.0
    return SequenceMatcher(None, a, b, autojunk=False).ratio()


def in_order(want: list, got: list) -> int:
    """How many of `want` are found in `got` in order: the longest common subsequence's length (bit-parallel, Allison
    and Dix's: a column of `want` as one integer). difflib's matching blocks are not that: they take the longest run
    first and the rest on either side of it, and over a periodic sequence (a pattern of i mod 256 bytes repeats every
    64 words) with a burst missing, that run lines up a period off and leaves most words unmatched (the L103's
    read_pattern4k taken every 20th sample: 989 of the 1024 words read in order, scored 0.374)."""
    masks: dict = {}
    for i, x in enumerate(want):
        masks[x] = masks.get(x, 0) | (1 << i)
    full = (1 << len(want)) - 1
    v = full
    for y in got:
        u = v & masks.get(y, 0)
        v = ((v + u) | (v - u)) & full
    return len(want) - bin(v).count("1")


def decoded(claim: dict) -> object:
    lay = claim["layers"]
    if claim["protocol"] == "uart":
        return list(bytes.fromhex(lay["bytes"]["hex"]))
    if claim["protocol"] == "i2c":
        return [(t["addr"], t["rw"], tuple(bytes.fromhex(t["bytes"]))) for t in lay["transactions"]]
    if claim["protocol"] == "spi":
        pins = [v for k, v in claim["roles"].items() if k.startswith("data") or k in ("mosi", "miso")]
        return {ch: [t.get(ch, "") for t in lay["transfers"]] for ch in pins}
    return None


def _tup(x):
    """A value made comparable: lists as tuples (deeply), "" as None (a field left out or empty)."""
    if isinstance(x, (list, tuple)):
        return tuple(_tup(v) for v in x)
    return None if x == "" else x


def _match_fields(bus: dict, claim: dict) -> dict:
    """A truth that names its layer and fields (eval/synth.py's protocols of 2026-11): the roles all as given, the
    params in `check` equal, and the layer's items compared on those fields in order."""
    ex, pm = bus["expect"], claim["params"]
    r = {"roles": claim["roles"] == bus["roles"],
         "params": all(pm.get(k) == v for k, v in bus["params"].get("check", {}).items())}
    alias = ex.get("alias", {})
    got = []
    for x in claim["layers"].get(ex["layer"], []):
        if bus["params"].get("ok_only") and not x.get("ok", True):
            continue
        got.append(tuple(_tup(x.get(f) if x.get(f) is not None else x.get(alias.get(f, ""))) for f in ex["fields"]))
    r["decode"] = _ratio([_tup(i) for i in ex["items"]], got)
    return r


def reading_brief(claim: dict) -> dict | None:
    """A claim's `reading` in the numbers that say how well it read (the analysis format's keys, both engines'):
    frames and those whose checks held, restored and repaired, unread stretches and their changes against the bus
    lines' changes, frames framed and read and the bits covered (a reader that frames first: decode.read_fit), the
    noise's largest share, whether every clock speed was sampled well enough."""
    r = claim.get("reading")
    if not isinstance(r, dict):
        return None
    changes = sum(int(v.get("changes", 0)) for v in (r.get("line_changes") or {}).values())
    return {k: r[k] for k in ("frames", "ok", "unanswered", "restored", "repaired", "unread", "unread_edges",
                              "rate_ok", "noisy", "framed", "fit", "bit_coverage", "dm_checked", "dm_broken",
                              "upper_checked", "upper_broken") if k in r} | {
        "changes": changes, "undersampled": bool(claim.get("undersampled")),
        "noise_share": max([r.get("glitch_share", 0.0), *(r.get("ringing_share") or {}).values()], default=0.0)} | {
        # the engine's own measures (evidence: mode "all"), where it has them: frames framed and those read, bits
        f"ev_{k}": v for k, v in (claim.get("evidence") or {}).items()
        if k in ("frames", "matched", "bit_coverage", "checked_frames", "parity_ok") and isinstance(v, (int, float))}


def match(bus: dict, claim: dict) -> dict:
    """Compare one true bus with one claim (analyze's export, mode "all"). Returns role/param/decode agreement."""
    r = {"roles": False, "params": False, "decode": 0.0}
    if claim["protocol"] != bus["protocol"]:
        return r
    if "layer" in bus.get("expect", {}):
        return _match_fields(bus, claim)
    tr, nr, lay, pm = bus["roles"], claim["roles"], claim["layers"], claim["params"]
    if bus["protocol"] == "uart":
        r["roles"] = nr["data"] == tr["data"]
        want = bytes.fromhex(bus["expect"]["bytes"]) if "expect" in bus else None
        got = decoded(claim)
        tp = bus["params"]
        bauds = [x["baud"] for x in tp.get("baud_segments", [])] or [tp["baud"]]
        r["params"] = any(abs(pm["baud"] / b - 1) <= 0.03 for b in bauds) and pm["idle"] == tp["idle"]
        if want is not None:
            mask = 0x7F if tp["data_bits"] == 7 else 0xFF
            r["decode"] = _ratio([b & mask for b in want], [b & mask for b in got])
        else:
            r["decode"] = None
    elif bus["protocol"] == "i2c" and "transactions" not in bus["expect"] and "dut_reads" in bus["expect"]:
        # a recorded run whose truth is what the firmware said it read (EmbedBenchDeviceData's dut lines), not every
        # transaction: the share of those payloads found as the bytes of decoded reads (each used once)
        r["roles"] = nr == tr
        r["params"] = r["roles"]
        from collections import Counter
        want = Counter(bus["expect"]["dut_reads"])
        got = Counter(bytes(b).hex() for a, rw, b in decoded(claim) if rw == "read")
        n = sum(want.values())
        r["decode"] = sum(min(c, got[p]) for p, c in want.items()) / n if n else None
    elif bus["protocol"] == "i2c":
        r["roles"] = nr == tr
        r["params"] = r["roles"]
        tx = bus["expect"]["transactions"]
        want = [(t["addr"], t["rw"], tuple(t["bytes"])) for t in tx]
        got = decoded(claim)
        if bus["expect"].get("compare_ack"):
            # a truth that asks for it (a recorded bus whose device answered NACK) is matched on the address's ACK too;
            # the generated ones carry addr_ack but are not (their decode match stays what it has been)
            want = [(*w, t["addr_ack"]) for w, t in zip(want, tx)]
            got = [(*g, bool(t.get("addr_ack"))) for g, t in zip(got, claim["layers"]["transactions"])]
        r["decode"] = _ratio(want, got)
    elif bus["protocol"] in ("swio", "rvswd"):
        r["roles"] = nr == tr
        r["params"] = r["roles"]
        # a frame no target answered is a request, no access
        # a BURST (WireSkein's one access for a run of reads of one register) is each of its reads, as a reference
        # decoder lists them (wch-protocols' tools/dmi_decode.py at 419cc3d: one R line each)
        got = []
        for x in lay["dmi"]:
            if not x.get("answered", True):
                continue
            if x["op"] == "BURST" and isinstance(x["data"], list):
                got += [("R", x["addr"], v) for v in x["data"]]
            else:
                got.append((x["op"], x["addr"], tuple(x["data"]) if isinstance(x["data"], list) else x["data"]))
        if "expect" in bus and "read_bytes" in bus["expect"]:
            # what the debugger itself read (ch32rv's output: a memory dump, not a decoder's listing): the share of its
            # 32-bit words found, in order, among the values read from data0 (DMI 0x04, the word each read brings).
            # A reference decoder's listing may leave reads out (wch-protocols' dmi_decode.py at 419cc3d lists a
            # run of auto-executed reads as a few): where both are there, this is the reading's measure
            mem = bytes.fromhex(bus["expect"]["read_bytes"])
            words = [int.from_bytes(mem[i:i + 4], "little") for i in range(0, len(mem) - 3, 4)]
            vals = [g[2] for g in got if g[0] == "R" and g[1] == 0x04 and isinstance(g[2], int)]
            r["decode"] = in_order(words, vals) / len(words) if words else None
        elif bus["protocol"] == "swio" and "expect" in bus and "dmi_addr" in bus["expect"]:
            r["decode"] = _ratio([tuple(x) for x in bus["expect"]["dmi_addr"]], got)
        elif bus["protocol"] in ("rvswd", "swio") and "expect" in bus and "dmi" in bus["expect"]:
            names = {x["reg"]: x["addr"] for x in lay["dmi"] if x.get("reg")}
            addr = lambda name: names.get(name, int(name, 16) if name.startswith("0x") else -1)  # noqa: E731
            want = [(op, addr(nm), d) for op, nm, d in bus["expect"]["dmi"]]
            if bus["expect"].get("dmi_ignore_op"):
                # a reference that labels some writes R (wch-protocols' dmi_decode.py at 419cc3d splits frames by idle time:
                # its values and addresses match, its R / W does not always): compared on address and data
                want, got = [w[1:] for w in want], [g[1:] for g in got]
            # (difflib's ratio on its matching blocks, not the accesses in order: in_order)
            r["decode"] = 2 * in_order(want, got) / (len(want) + len(got)) if want or got else 1.0
        elif bus["protocol"] in ("rvswd", "swio") and "expect" in bus and "dmi_ops" in bus["expect"]:
            # the DMI operations the debugger sent over USB (ch32rv's record: one frame on the wire each), a part of
            # what the wire holds (the probe's own accesses are not on USB): the share of them found in order among
            # the accesses read, each matched on R / W, address and data
            want = [(o["op"], o["addr"], o["data"]) for o in bus["expect"]["dmi_ops"]]
            # (in_order: a greedy walk stopped at the first one not read, and counted none after it)
            r["decode"] = in_order(want, got) / len(want) if want else None
        else:
            r["decode"] = None
    elif bus["protocol"] in ("lin", "dmx512"):
        r["roles"] = nr.get("data") == tr["data"]
        r["params"] = abs(pm["baud"] / bus["params"]["baud"] - 1) <= 0.03
        # the layers hold records ({"id", "data", ...} a frame, {"start_code", "data", ...} a packet)
        if bus["protocol"] == "lin":
            r["decode"] = _ratio([tuple(f) for f in bus["expect"]["frames"]],
                                 [(f["id"], f["data"]) if isinstance(f, dict) else tuple(f) for f in lay.get("frames", [])])
        else:
            r["decode"] = _ratio(bus["expect"]["packets"],
                                 [p["data"] if isinstance(p, dict) else p for p in lay.get("packets", [])])
    elif bus["protocol"] == "onewire":
        r["roles"] = nr.get("dq") == tr["dq"]
        r["params"] = pm.get("speed") == bus["params"]["speed"]
        r["decode"] = _ratio([x["data"] for x in bus["expect"]["resets"]], [z["data"] for z in lay.get("resets", [])])
    elif bus["protocol"] == "rgb_led":
        r["roles"] = nr.get("data") == tr["data"]
        r["params"] = True                       # the bit period is read from the line, not a parameter of the claim
        r["decode"] = _ratio(bus["expect"]["frames"], [f["data"] for f in lay.get("frames", [])])
    elif bus["protocol"] == "ir_nec":
        r["roles"] = nr.get("data") == tr["data"]
        r["params"] = (pm.get("carrier_hz") is None) == (bus["params"]["carrier_hz"] is None)
        r["decode"] = _ratio([tuple(f) for f in bus["expect"]["frames"]],
                             [(f["addr"], f["cmd"]) for f in lay.get("frames", []) if not f.get("repeat") and "addr" in f])
    elif bus["protocol"] == "swd":
        r["roles"] = nr == tr
        r["params"] = r["roles"]
        ack = {1: "OK", 2: "WAIT", 4: "FAULT"}
        want = [("AP" if a else "DP", "R" if w else "W", x, ack[k], d) for a, w, x, k, d in bus["expect"]["packets"]]
        got = [(p["apndp"], p["rnw"], p["a"], p["ack"], p.get("data")) for p in lay["packets"]]
        r["decode"] = _ratio(want, got)
    elif bus["protocol"] == "can":
        r["roles"] = nr.get("data") == tr["data"]
        r["params"] = abs(pm["bitrate"] / bus["params"]["bitrate"] - 1) <= 0.03
        # (`cut`: the frames the sender's own error flag cut at the ACK delimiter, unacknowledged, their CRC whole)
        want = [(i, bool(e), d, False) for i, e, d in bus["expect"].get("cut", [])]        # (the first ones sent)
        want += [(i, bool(e), d, True) for i, e, d in bus["expect"]["frames"]]
        got = [(f["id"], bool(f["ide"]), f["data"], bool(f["ok"])) for f in lay["frames"]]   # data: hex, the DLC's bytes
        r["decode"] = _ratio(want, got)
    elif bus["protocol"] == "spi" and "flash" in bus["expect"]:
        # a serial flash over two or four data lines: its lines in their numbers (IO0 may be called MOSI, IO1 MISO;
        # lines whose order nothing tells are said so, `unordered`, and may stand either way), and each selection's
        # command, lines, address and data
        def numbered(x: dict) -> dict:
            return {{"mosi": "data0", "miso": "data1"}.get(k, k): v for k, v in x.items()}
        got_r, want_r = numbered(nr), numbered(tr)
        free = set(pm.get("unordered", []))
        r["roles"] = all(got_r.get(k) == want_r.get(k) for k in set(got_r) | set(want_r) if k not in free) \
            and sorted(got_r.get(k, "") for k in free) == sorted(want_r.get(k, "") for k in free)
        r["params"] = claim["evidence"].get("mode") == bus["params"]["mode"]
        got = [(t.get("command"), t.get("lines"), t.get("address"), t.get("data", "")) for t in lay.get("commands", [])]
        want = [tuple(x) for x in bus["expect"]["flash"]]
        if free:                                   # (the data's bits then stand either way: compared without them)
            got, want = ([x[:2] for x in y] for y in (got, want))
        r["decode"] = _ratio(want, got)
    elif bus["protocol"] == "spi":
        lines_true = {tr[x] for x in ("mosi", "miso") if x in tr}
        lines_got = {v for k, v in nr.items() if k.startswith("data") or k in ("mosi", "miso")}
        # a CS the evidence cannot show (one selection around everything: cs_optional) may be left out
        loose = bool(bus.get("cs_optional")) and "cs" not in nr
        # (and a data line of a change or two in the frames, too few to show it is the bus's: `optional`)
        may_miss = {tr[x] for x in bus.get("optional", ()) if x in tr}
        r["roles"] = nr["clk"] == tr["clk"] and (nr.get("cs") == tr.get("cs") or loose) \
            and lines_true - may_miss <= lines_got <= lines_true and bool(lines_got)
        r["params"] = claim["evidence"].get("mode") == bus["params"]["mode"]
        r["bit_order_ok"] = pm["bit_order"] == bus["params"]["bit_order"]
        got = decoded(claim)
        want = {tr[x]: bus["expect"][x] for x in ("mosi", "miso") if x in tr and (tr[x] in lines_got or tr[x] not in may_miss)}
        scores = []
        for ch, frames in want.items():
            g = got.get(ch)
            if g is None:
                scores.append(0.0)
                continue
            if not r["bit_order_ok"]:
                g = [bytes(int(f"{b:08b}"[::-1], 2) for b in bytes.fromhex(x)).hex() for x in g]
            scores.append(_ratio(["".join(frames)], ["".join(g)]) if loose else _ratio(frames, g))
        r["decode"] = float(np.mean(scores))
    return r


def bus_channels(bus):
    return set(bus["roles"].values())


def _label(c: dict) -> str:
    return f"{c['protocol']}({', '.join(f'{k}={v}' for k, v in sorted(c['roles'].items()))})"


def evaluate_case(args):
    kind, ref = args
    cap, truth = corpus.load(ref) if kind == "file" else synth.scenario(*ref)
    t0 = time.perf_counter()
    res = decode.analyze(cap)
    seconds = time.perf_counter() - t0
    claims = decode.export(res, cap, mode="all", alternatives=True)["claims"]
    return judge(cap, truth, claims, seconds)


def judge(cap, truth: dict, claims: list[dict], seconds: float = 0.0) -> dict:
    """One case's record: each true bus's outcome against the claims (analyze's export, mode "all")."""
    rec = {"id": truth["id"], "rate": cap.rate, "seconds": seconds, "buses": [], "claims": []}
    claimed_correct = set()
    for bus in truth["buses"]:
        chans = bus_channels(bus)
        b = {"protocol": bus["protocol"], "in_scope": bus["protocol"] in IN_SCOPE, "outcome": "missed"}
        if all(len(cap.channel(ch).edges) == 0 for ch in chans):
            # nothing of this bus is in the capture (e.g. it ended before a mid-stream start)
            b["outcome"], b["in_scope"] = "absent", False
            rec["buses"].append(b)
            continue
        for ci, c in enumerate(claims):
            if not (set(c["roles"].values()) & chans):
                continue
            if not b["in_scope"] and c["protocol"] == "sync_unknown" and chans <= set(c["roles"].values()):
                b["outcome"] = "unknown-sync"
                b["frame_bits"] = c["evidence"].get("frame_bits")
                claimed_correct.add(ci)
                continue
            m = match(bus, c) if b["in_scope"] else {"roles": False, "params": False}
            if m["roles"] and m["params"]:
                b["outcome"] = c["verdict"]
                b["decode"] = m["decode"]
                if isinstance(c.get("reading"), dict) and "unread" in c["reading"]:
                    b["unread"] = c["reading"]["unread"]     # what the claim said it did not read (RVSWD, SWIO)
                if isinstance(c.get("reading"), dict):
                    b["reading"] = reading_brief(c)          # how the claim said it read (bench: what predicts a bad read)
                b["margin"] = c["margin"]
                b["bit_order_ok"] = m.get("bit_order_ok")
                claimed_correct.add(ci)
            elif b["outcome"] == "missed":
                b["outcome"] = "wrong"
                b["wrong_claim"] = {"label": _label(c), "roles": c["roles"], "verdict": c["verdict"]}
        rec["buses"].append(b)
    decoy_ch = {d["channel"] for d in truth.get("decoys", [])}
    for ci, c in enumerate(claims):
        rec["claims"].append({
            "protocol": c["protocol"], "roles": c["roles"], "label": _label(c), "verdict": c["verdict"],
            "total": c["score"], "margin": c["margin"], "correct": ci in claimed_correct,
            "on_decoy": bool(set(c["roles"].values()) & decoy_ch),
            "runner_up": _label(c["runner_up"]) if c.get("runner_up") else None,
        })
    return rec


def summarize(records: list[dict]) -> dict:
    s = Counter()
    per_proto = {}
    for r in records:
        for b in r["buses"]:
            if b["outcome"] == "absent":
                continue
            key = b["protocol"] if b["in_scope"] else "out-of-scope"
            per_proto.setdefault(key, Counter())[b["outcome"]] += 1
            if b["in_scope"] and b["outcome"] in ("confirmed", "likely"):
                s["decode_sum"] += b.get("decode") or 0
                s["decode_n"] += b.get("decode") is not None
                s["decode_exact"] += (b.get("decode") or 0) >= 0.999
        for c in r["claims"]:
            s["claims"] += 1
            s[f"claims_{c['verdict']}"] += 1
            if not c["correct"]:
                s[f"false_{c['verdict']}"] += 1
    n_bus = sum(sum(v.values()) for k, v in per_proto.items() if k != "out-of-scope")
    conf_ok = sum(v["confirmed"] for k, v in per_proto.items() if k != "out-of-scope")
    likely_ok = sum(v["likely"] for k, v in per_proto.items() if k != "out-of-scope")
    return {
        "cases": len(records),
        "skipped": [r["id"] for r in records if r.get("skipped")],
        "buses_in_scope": n_bus,
        "per_protocol": {k: dict(v) for k, v in per_proto.items()},
        "confirmed_correct_rate": conf_ok / n_bus if n_bus else None,
        "confirmed_or_likely_rate": (conf_ok + likely_ok) / n_bus if n_bus else None,
        "false_confirm_rate": s["false_confirmed"] / s["claims_confirmed"] if s["claims_confirmed"] else 0.0,
        "false_confirmed": s["false_confirmed"],
        "false_likely": s["false_likely"],
        "claims": dict((k, v) for k, v in s.items() if k.startswith("claims")),
        "decode_mean": s["decode_sum"] / s["decode_n"] if s["decode_n"] else None,
        "decode_exact": s["decode_exact"],
        "seconds_total": sum(r["seconds"] for r in records),
    }


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--synth", type=int, default=100)
    ap.add_argument("--start", type=int, default=0)
    ap.add_argument("--profile", default="mixed")
    ap.add_argument("--stress", default=None)
    ap.add_argument("--no-real", action="store_true")
    ap.add_argument("--large", action="store_true", help="include large real captures")
    ap.add_argument("--tag", default="run")
    ap.add_argument("--set", default=None, help="a frozen set under corpus/synth (replaces --synth)")
    ap.add_argument("-j", type=int, default=max(1, mp.cpu_count() - 2))
    args = ap.parse_args()
    jobs = []
    if not args.no_real:
        jobs += [("file", p) for p in corpus.cases(corpus.REAL) if args.large or not corpus.large(p)]
    if args.set:
        jobs += [("file", p) for p in corpus.cases(corpus.SETS / args.set)]
    else:
        jobs += [("synth", (s, args.profile, args.stress))
                 for s in range(args.start, args.start + args.synth)]
    t0 = time.time()
    records = []
    with mp.Pool(args.j) as pool:
        for rec in pool.imap_unordered(evaluate_case, jobs, chunksize=1):
            records.append(rec)
            print(f"[{len(records)}/{len(jobs)}] {rec['id']} {rec['seconds']:.1f}s", file=sys.stderr, flush=True)
    records.sort(key=lambda r: r["id"])
    summary = summarize(records)
    summary["wall_seconds"] = time.time() - t0
    summary["args"] = {k: v for k, v in vars(args).items()}
    WORK.mkdir(parents=True, exist_ok=True)
    out = WORK / f"eval-{args.tag}.json"
    out.write_text(json.dumps({"summary": summary, "records": records}, indent=1, default=str))
    print(json.dumps(summary, indent=1, default=str))
    print("written", out)


if __name__ == "__main__":
    main()
