"""Result export for different consumers.

    final   the top interpretation of every claim only (CLI, scripts, AI)
    all     every layer of every claim down to sample positions (GUI annotations)
    select  only the layers/fields named by paths such as "i2c.transactions",
            "uart.lines", "*.final", "spi.frames", "rvswd.dm"

Times are given in samples ("s", "e") and the capture's sample rate is in the
header, so a consumer can convert without re-reading the capture.
"""

from __future__ import annotations

import fnmatch
import json

import numpy as np

from . import typed
from .obd import said as obd_said
from .onewire_said import said as onewire_said
from .riscv_dm import NAMES as DM_NAMES


def _hex(vals) -> str:
    return bytes(int(v) & 0xFF for v in vals).hex()


def _ninth_bits(n, vals) -> str | None:
    """A UART of 9 data bits: each character's ninth bit ("0" / "1", in order) beside `hex`'s low eight (in
    multidrop use the address flag). 9 data bits where the parity check says so, or characters of 11 bits without
    parity whose ninth bit varies (one always 1 is an 8N2's second stop bit); None otherwise."""
    p = getattr(n, "params", {}) or {}
    v = np.asarray(vals, np.int64)
    if not len(v):
        return None
    if p.get("data_bits") == 9:
        pass
    elif p.get("data_bits") is None and p.get("L") == 11 and len(set(((v >> 8) & 1).tolist())) > 1:
        pass
    else:
        return None
    return "".join(str(int(x)) for x in ((v >> 8) & 1))


# ---------------- layer serializers (claim node -> {layer: data}) ----------------

def _sync_layers(n) -> dict:
    lay = getattr(n, "layers", None) or {}
    sb, fr = lay.get("bits"), lay.get("frames")
    out = {}
    if sb is not None:
        out["bits"] = {"clock": sb.clock, "data": list(sb.data), "sample_edge": sb.sample_edge,
                       "t": sb.t.tolist(), "values": sb.bits.tolist(),
                       "deglitch": getattr(sb, "deglitched", 0)}
    if fr is not None:
        t = sb.t
        out["frames"] = [{"s": int(t[a]), "e": int(t[b - 1]), "bits": int(b - a)} for a, b in fr.bounds.tolist() if b > a]
        if fr.events:
            out["conditions"] = [{"kind": k, "s": int(x)} for k, x in fr.events]
    return out


REV8 = [int(f"{v:08b}"[::-1], 2) for v in range(256)]     # a byte's bits the other way round


def _bits_hex(bits) -> str:
    """Bits in hex, the first the highest."""
    return f"{int(''.join('1' if b else '0' for b in bits), 2):0{(len(bits) + 3) // 4}x}"


def first_bit_dc(out: dict, pins) -> None:
    """Words of nine bits as a display on three wires means them: the first of them tells a command (0) from data
    (`dc`), the others are the byte; a transfer's bytes, and `dc` 00 or ff beside each, as a line of its own gives it
    (the Rust core's claim::first_bit_dc)."""
    for w in out["words"]:
        w["value"], w["dc"] = w["value"] & 0xFF, w["value"] >> 8
    i = 0
    for t in out["transfers"]:
        mine = []
        while i < len(out["words"]) and out["words"][i]["s"] <= t["e"]:
            mine.append(out["words"][i])
            i += 1
        for pin in pins:
            t[pin] = "".join(f"{w['value']:02x}" for w in mine)
        t["dc"] = "".join("ff" if w["dc"] else "00" for w in mine)


def rev_word(v: int, size: int) -> int:
    """A word of `size` bits, its bits the other way round."""
    return int(f"{v:0{size}b}"[::-1], 2) if 0 < size <= 64 else v


def rev_transfer(hexs: str, size: int) -> str:
    """A transfer's bytes on a line with each word of `size` bits least significant bit first, where a word is whole
    bytes (each word's bytes the other way round, each byte's bits too; a part word at its end as it is); else as on
    the wire."""
    if size % 8:
        return hexs
    b, k = bytes.fromhex(hexs), size // 8
    out = bytearray()
    for i in range(0, len(b), k):
        c = b[i:i + k]
        out += bytes(REV8[x] for x in reversed(c)) if len(c) == k else c
    return out.hex()


I2C_TEN_BIT = 0b11110        # an address byte's high five bits naming a 10-bit address (its two highest bits after)


def ten_bit(txs: list[dict]) -> list[dict]:
    """I2C transactions with 10-bit addresses (a hint's `addr_bits`: 10): a write whose address byte is 11110xx0 takes
    its first byte for the address's low eight (addr: the ten bits, addr_ack: both acknowledged, bytes and acks after
    it); a read whose address byte is 11110xx1 at a repeated START just after such a write of the same high bits reads
    from that address. Each so read has `addr_bits`: 10; the others (7-bit addresses on the same bus) as they are."""
    out, last = [], None
    for t in txs:
        a, prev, last = t.get("addr"), last, None
        if a is not None and a >> 2 == I2C_TEN_BIT:
            hi = a & 3
            if t.get("rw") == "write" and len(t.get("bytes") or "") >= 2:
                t = {**t, "addr": hi << 8 | int(t["bytes"][:2], 16), "addr_ack": bool(t["addr_ack"] and t["acks"][0]),
                     "bytes": t["bytes"][2:], "acks": t["acks"][1:], "addr_bits": 10}
                last = t["addr"]
            elif t.get("rw") == "read" and t.get("start_cond") == "Sr" and prev is not None and prev >> 8 == hi:
                t = {**t, "addr": prev, "addr_bits": 10}
        out.append(t)
    return out


def _words(n, size: int) -> list[dict]:
    lay = n.layers
    fr, sb = lay["frames"], lay["bits"]
    rows = []
    for row, pin in enumerate(sb.data):
        w = typed.words(fr, size, row)
        for i, (v, f) in enumerate(zip(w.values.tolist(), w.frame_of.tolist())):
            a = fr.bounds[f][0] + (fr.skip if f == 0 else 0)
            k = int(np.sum(w.frame_of[:i] == f))
            rows.append({"pin": pin, "s": int(sb.t[a + k * size]), "e": int(sb.t[min(a + (k + 1) * size, len(sb.t)) - 1]),
                         "value": int(v)})
    return rows


def layers_of(n, up=None) -> dict:
    """All layers of a reading, lowest first, as plain data: the engine's, then the upper stage's (up: its Upper,
    wireskein._upper)."""
    if up is not None:
        return {**layers_of(n), **up.layers}
    own = getattr(n, "own_layers", None)
    if own is not None:                     # another engine's reading: its layers as the format has them
        return dict(own)
    a = n.analyzer
    out = {}
    if a in ("i2c", "spi", "sync_unknown", "rvswd"):
        out.update(_sync_layers(n))
    if a == "i2c":
        out["words"] = _words(n, 9)
        out["transactions"] = [{"s": t.get("start"), "e": t.get("end"), "addr": t.get("addr"), "rw": t.get("rw"),
                                "addr_ack": t.get("addr_ack"), "bytes": _hex(t.get("bytes", [])),
                                "acks": [bool(x) for x in t.get("acks", [])],
                                **{k: t[k] for k in ("start_cond", "end_cond", "scl_low_ticks", "scl_waits", "restored")
                                   if k in t},
                                **({"complete": False, "pending_bits": t.get("pending_bits", []),
                                    **({"clock_lost": t["clock_lost"]} if "clock_lost" in t else {})}
                                   if t.get("complete") is False else {})}
                               for t in n.output.items if "addr" in t]
        if n.params.get("addr_bits") == 10:
            out["transactions"] = ten_bit(out["transactions"])
    elif a == "spi":
        size = int(n.params.get("word_bits") or 8)        # a hint's word size (staged.spi_given)
        out["words"] = _words(n, size)
        fr, sb = n.layers["frames"], n.layers["bits"]
        tr = []
        for i, (x, y) in enumerate(fr.bounds.tolist()):
            if y <= x:
                continue
            rec = {"s": int(sb.t[x + (fr.skip if i == 0 else 0)]), "e": int(sb.t[y - 1])}
            for pin, frames in n.output.items["lines"].items():
                rec[pin] = _hex(frames[i]) if i < len(frames) else ""
            tr.append(rec)
        out["transfers"] = tr
        if n.params.get("dc") == "first_bit":
            first_bit_dc(out, n.output.items["lines"])
            size = 8
        if n.params.get("bit_order") == "lsb":
            # each word least significant bit first, as the hints say the bus sends them (staged.lsb_first)
            for w in out["words"]:
                w["value"] = rev_word(w["value"], size)
            for rec in tr:
                for pin in n.output.items["lines"]:
                    rec[pin] = rev_transfer(rec[pin], size)
        view = getattr(sb, "view", None)                  # the modes a receiver could read the lines in, from them
        if view is not None and sb.select:
            try:
                from . import timing
                clk, cs = view.channel(sb.clock), view.channel(sb.select)
                data = [view.channel(d) for d in sb.data]
                cpol = timing.spi_mode(clk, data, view.n_samples, cs)["cpol"]
                out["modes"] = timing.spi_modes(clk, data, cpol, view.rate, view.n_samples, cs)
                out["modes_ok"] = [m["mode"] for m in out["modes"] if m["readable"]]
            except (KeyError, ValueError, TypeError):
                pass
    elif a == "sync_unknown":
        out["summary"] = {"frame_bits": n.metrics.get("frame_bits"), "delimiter": n.metrics.get("delimiter")}
        fr, sb = n.layers["frames"], n.layers["bits"]
        out["transfers"] = [{"s": int(sb.t[x]), "e": int(sb.t[y - 1]), "bits": y - x,
                             **{d: _bits_hex(row[x:y]) for d, row in zip(sb.data, sb.bits)}}
                            for x, y in fr.bounds.tolist() if y > x]
    elif a in ("rvswd", "swio"):
        if a == "swio" and getattr(n, "layers", None):
            ps = n.layers["pulses"]
            out["pulses"] = {"s": ps.start.tolist(), "width": ps.width.tolist(), "short": ps.short.tolist(),
                             "split": ps.split}
        sb = (getattr(n, "layers", None) or {}).get("bits")
        view = getattr(sb, "view", None) if sb is not None else None
        if a == "rvswd" and sb is not None and view is not None:
            from .rvswd import frame_details
            details = [frame_details(x, sb, view) if "_span" in x else {} for x in n.output.items]
        else:
            details = [{} for _ in n.output.items]
        out["dmi"] = [{"s": x["t"], **({"e": x["e"]} if "e" in x else {}), "op": x["op"], "addr": x["addr"], "reg": DM_NAMES.get(x["addr"]) if x["addr"] is not None else None,
                       "data": x["data"], "ok": x.get("ok", True),
                       **({k: x[k] for k in ("form", "status", "answered", "late", "answer_delay", "answer_delay_ns", "period_ns", "bits", "repaired", "restored", "fields")
                           if k in x} if a == "rvswd" else {}),
                       **({k: x[k] for k in ("fast", "rw_low_ns", "rw_gap_ns", "short_max_ns", "long_min_ns", "short_median_ns",
                                    "long_median_ns", "space_ns", "pitch_1_ns", "pitch_0_ns") if k in x}
                          if a == "swio" else {})}
                      for x, dx in zip(n.output.items, details)]
        for row, dx in zip(out["dmi"], details):
            row.update(dx)
    elif a in ("uart", "lin", "dmx512"):
        lay = getattr(n, "layers", None) or {}
        if "blocks" in lay:
            out["blocks"] = [{"s": s0, "e": s1, "unit_samples": u} for s0, s1, u in lay["blocks"].blocks]
            chars = []
            # (a parity read: the value without it, and the characters it does not hold for told)
            d, odd = n.params.get("data_bits"), int(n.params.get("parity") == "odd")
            for (s0, s1, u), cands, ch in lay["chars"]:
                if ch is None:
                    continue
                for st, v, ok in zip(ch.start.tolist(), ch.values.tolist(), ch.ok.tolist()):
                    data = v & ((1 << d) - 1) if d else v
                    broken = ok and d and (data.bit_count() ^ v >> d) & 1 != odd
                    chars.append({"s": int(st), "value": int(data), "ok": bool(ok),
                                  **({"parity_ok": False} if broken else {})})
                out.setdefault("breaks", []).extend(int(b) for b in ch.breaks.tolist())
            out["chars"] = chars
        if a == "uart":
            it = n.output.items
            out["bytes"] = {"s": np.asarray(it["start"]).tolist(), "hex": _hex(it["value"])}
            ninth = _ninth_bits(n, it["value"])
            if ninth is not None:
                out["bytes"]["bit8"] = ninth
        elif a == "lin":
            out["frames"] = n.output.items
        else:
            out["packets"] = n.output.items
    elif a == "j1850":
        out["frames"] = list(n.output.items)
    elif a == "sent":
        out["messages"] = list(n.output.items)
    elif a == "dcc":
        out["packets"] = list(n.output.items)
    elif a == "dali":
        out["frames"] = list(n.output.items)
    elif a == "spdif":
        out["subframes"] = list(n.output.items)
    elif a == "usb_pd":
        out["packets"] = list(n.output.items)
    elif a == "cec":
        out["messages"] = list(n.output.items)
    elif a == "swim":
        out["transactions"] = list(n.output.items)
    elif a in ("wiegand", "dshot", "ook", "joybus"):
        out["frames"] = list(n.output.items)
    elif a == "usb":
        from .usb import transactions
        out["packets"] = list(n.output.items)
        out["transactions"] = transactions(out["packets"])
    elif a in ("swd", "mdio", "can", "ps2", "sdmmc") or getattr(getattr(n, "plugin", None), "external", False) or n.params.get("external"):
        rows = [{{"start": "s", "end": "e"}.get(k, k): (int(v) if isinstance(v, np.integer) else v) for k, v in x.items()}
                for x in (n.output.items or [])]
        if a == "mdio":
            _mdio_addresses(rows)
        if a == "can":
            obd_said(rows)
        out["packets" if a == "swd" else "frames"] = rows
        if n.broken:
            out["errors"] = n.broken
    elif a == "i2s":
        out["frames"] = list(n.output.items)
    elif a == "jtag":
        out["scans"] = list(n.output.items)
    elif a in ("dht", "hx711", "caliper", "sht1x"):
        out["readings"] = list(n.output.items)
    elif a == "microwire":
        out["transactions"] = list(n.output.items)
    elif a == "hd44780":
        out["messages"] = list(n.output.items)
    elif a == "lcd8080":
        out |= {"words": n.output.meta["words"], "writes": list(n.output.items)}
    elif a == "parallel":
        out |= {"bits": n.output.meta["bits"], "words": n.output.meta["words"], "transfers": list(n.output.items)}
    elif a == "rgb_led":
        out["frames"] = [{"s": f["t"], "e": f["e"], "bits": f["bits"], "data": f["data"],
                          **{k: f[k] for k in ("complete",) if k in f}}
                         for f in n.output.items["frames"]]
    elif a == "onewire":
        # (the recording ended before a device could be heard: whether one is there is not known)
        unheard = [z.get("complete") is False and not z["presence"] and not z["bits"] for z in n.output.items]
        out["resets"] = [{"s": z["t"], "e": z["e"], "reset_ticks": z["reset"],
                          **({} if u else {"presence": z["presence"]}), "data": z["data"],
                          **{k: z[k] for k in ("speed", "overdrive_after_bits", "complete") if k in z},
                          **onewire_said(bytes.fromhex(z["data"]), z["presence"] or u)}
                         for z, u in zip(n.output.items, unheard)]
    elif a == "ir_nec":
        out["frames"] = [{"s": f["t"], "e": f["e"], **{k: f[k] for k in ("repeat", "addr", "ext", "cmd", "cmd_ok", "complete") if k in f}}
                         for f in n.output.items]
    return out


def _mdio_addresses(rows: list) -> None:
    """Clause 45's register address on its reads and writes (`addr`): the last ADDR frame's for the port and device,
    a read-and-increment (RINC) stepping it after its read; unknown (no ADDR seen) left out."""
    at = {}
    for r in rows:
        if "dev" not in r:
            continue
        key = (r.get("phy"), r.get("dev"))
        if r.get("op") == "ADDR":
            at[key] = r.get("data")
        elif key in at and at[key] is not None:
            r["addr"] = at[key]
            if r.get("op") == "RINC":
                at[key] = (at[key] + 1) & 0xFFFF


FINAL = {"i2c": "transactions", "spi": ("sd", "commands", "transfers"), "uart": ("nmea", "modbus_rtu", "midi", "rc", "modules", "lines", "bytes"),
         "lin": "frames", "dmx512": "packets", "rvswd": ("dm", "dmi"), "swio": ("dm", "dmi"), "sync_unknown": ("transfers", "summary"),
         "swd": "packets", "mdio": "frames", "ps2": "frames", "sdmmc": "frames", "wiegand": "frames", "joybus": "frames", "hub75": "frames", "ssi": "frames", "i3c": "frames", "swim": "transactions", "microwire": "transactions", "caliper": "readings", "sht1x": "readings", "cec": "messages", "usb_pd": "packets", "spdif": "subframes", "dali": "frames", "dcc": "packets", "sent": "messages", "j1850": "frames", "i2s": "frames", "jtag": "scans", "dshot": "frames", "ook": "frames", "dht": "readings", "hx711": "readings", "hd44780": "messages", "lcd8080": "writes", "parallel": "transfers", "can": "frames", "rgb_led": "frames", "onewire": "resets",
         "ir_nec": "frames", "usb": ("transactions", "packets")}


def broken_of(n, lay: dict) -> dict:
    """What a result has beside a CAN bus's frames: those an error flag broke (`errors`)."""
    return {"errors": lay["errors"]} if n.analyzer == "can" and lay.get("errors") else {}


def final_of(n, lay: dict, up=None) -> dict:
    from .._upper import final_user
    best = final_user(up)
    if best is not None:                       # a protocol of others whose checks held is the bus's final reading
        return {best: lay[best]}
    want = FINAL.get(n.analyzer, ("frames",) if n.params.get("external") else ())
    want = (want,) if isinstance(want, str) else want
    for k in want:
        if lay.get(k):
            return {k: lay[k], **broken_of(n, lay)}
    return broken_of(n, lay)


def lines_of_bytes(b) -> list[tuple[int, str]] | None:
    """A UART's bytes ({"s": [...], "hex": ...}) as its text lines, each with its first byte's tick: split at "\\n",
    a "\\r" before it dropped, the text after the last left out (as its `lines` are made)."""
    if not (isinstance(b, dict) and isinstance(b.get("s"), list) and isinstance(b.get("hex"), str)):
        return None
    try:
        data = bytes.fromhex(b["hex"])
    except ValueError:
        return None
    if len(data) != len(b["s"]):
        return None
    out, cur, first = [], bytearray(), None
    for x, t in zip(data, b["s"]):
        if first is None:
            first = int(t)
        if x == 0x0A:
            if cur[-1:] == b"\r":
                cur = cur[:-1]
            out.append((first, cur.decode("latin-1")))
            cur, first = bytearray(), None
        else:
            cur.append(x)
    return out


def _lines_inside(lay: dict, s0: int, s1: int) -> list[str] | None:
    """A UART's text lines whose first byte is inside [s0, s1) (lines_of_bytes); None when its lines are not those
    of its bytes (left as they are)."""
    lines, every = lay.get("lines"), lines_of_bytes(lay.get("bytes"))
    if not isinstance(lines, list) or every is None or [t for _, t in every] != lines:
        return None
    return [t for s, t in every if s0 <= s < s1]


def _window(lay: dict, s0: int, s1: int) -> dict:
    """Keep only the items inside [s0, s1): what a GUI needs for the visible range; a UART's text lines those that
    start inside (_lines_inside)."""
    lines = _lines_inside(lay, s0, s1)
    out = _window_items(lay, s0, s1)
    if lines is not None:
        out["lines"] = lines
    return out


def _window_items(lay: dict, s0: int, s1: int) -> dict:
    out = {}
    for k, v in lay.items():
        if isinstance(v, list) and v and isinstance(v[0], dict) and "s" in v[0]:
            out[k] = [x for x in v if x.get("s") is not None and s0 <= x["s"] < s1]
        elif isinstance(v, dict) and "t" in v and isinstance(v["t"], list):
            t = np.asarray(v["t"])
            sel = (t >= s0) & (t < s1)
            w = dict(v)
            w["t"] = t[sel].tolist()
            if "values" in v:
                w["values"] = [list(np.asarray(row)[sel]) for row in v["values"]]
            out[k] = w
        elif isinstance(v, dict) and "s" in v and isinstance(v["s"], list):
            st = np.asarray(v["s"])
            sel = (st >= s0) & (st < s1)
            w = {kk: (list(np.asarray(vv)[sel]) if isinstance(vv, list) and len(vv) == len(st) else vv) for kk, vv in v.items()}
            if "hex" in v:
                b = bytes.fromhex(v["hex"])
                w["hex"] = bytes(x for x, m in zip(b, sel) if m).hex()
            out[k] = w
        else:
            out[k] = v
    return out


DEPTHS = ("transport", "frames", "protocol", "device")
LOWER = {"i2c": "transactions", "spi": "transfers", "uart": "bytes", "lin": "frames", "dmx512": "packets",
         "rvswd": "dmi", "swio": "dmi", "swd": "packets", "mdio": "frames", "ps2": "frames", "sdmmc": "frames", "wiegand": "frames", "joybus": "frames", "hub75": "frames", "ssi": "frames", "i3c": "frames", "swim": "transactions", "microwire": "transactions", "caliper": "readings", "sht1x": "readings", "cec": "messages", "usb_pd": "packets", "spdif": "subframes", "dali": "frames", "dcc": "packets", "sent": "messages", "j1850": "frames", "i2s": "frames", "jtag": "scans", "dshot": "frames", "ook": "frames", "dht": "readings", "hx711": "readings", "hd44780": "messages", "lcd8080": "writes", "parallel": "transfers", "can": "frames", "sync_unknown": "transfers", "rgb_led": "frames", "onewire": "resets",
         "ir_nec": "frames", "usb": "packets"}


def devices_of(up, with_candidates: bool) -> list[dict]:
    """The device packs' matches the upper stage gave a reading (up: its Upper)."""
    out = []
    for m in getattr(up, "devices", None) or []:
        if m.level in ("identified", "consistent") or (with_candidates and m.level == "address_only"):
            out.append({"device": m.device, "level": m.level, "evidence": m.evidence,
                        **({"messages": m.messages} if m.level != "address_only" else {})})
    return out


def last_values(rows) -> list[dict]:
    """The last of each value some readings give (`values`: name, value, unit), in the order they first came, with the
    converter's `channel` or the thermometer's `rom` it is of; one whose check does not hold gives none."""
    out = {}
    for r in rows or ():
        if r.get("ok") is False or r.get("checksum_ok") is False:
            continue
        of = {k: r[k] for k in ("channel", "rom") if r.get(k) is not None}
        for v in r.get("values") or ():
            out[v.get("name"), of.get("channel"), of.get("rom")] = {**v, **of}
    return list(out.values())


def known_devices(up, lay: dict) -> list[dict]:
    """The parts on a bus known by what they said, a line each: the name, how sure, the address where it has one, the
    last of each value it gave."""
    out = []
    for m in getattr(up, "devices", None) or []:
        if m.level in ("identified", "consistent"):
            got = last_values(m.messages) or last_values(lay.get("modules"))
            out.append({"device": m.device, "level": m.level,
                        **({"address": m.evidence["address"]} if isinstance(m.evidence.get("address"), int) else {}),
                        **({"behind": m.evidence["behind"]} if m.evidence.get("behind") else {}),
                        **({"values": got} if got else {})})
    return out


def export(res, cap, mode: str = "final", select: list[str] | None = None, alternatives: bool = False,
           window: tuple[int, int] | None = None, depth: str = "protocol") -> dict:
    doc = {"rate": cap.rate, "n_samples": cap.n_samples, "claims": []}
    if window:
        doc["window"] = list(window)
    for c in res.claims:
        n = c.node
        rec = {"protocol": c.protocol, "roles": c.roles, "verdict": c.verdict, "score": round(float(c.total), 4),
               "margin": round(float(c.margin), 4),
               "params": {k: (float(v) if isinstance(v, (np.floating, float)) else v) for k, v in c.params.items()}}
        if getattr(c, "bus", None):
            rec["bus"] = c.bus                  # a target's claim: the claims with the same bus share its lines
        up = getattr(c, "upper", None)
        lay = layers_of(n, up)
        if window:
            lay = _window(lay, *window)
        if mode == "final":
            # depth: how far up the interpretation goes; lower layers stay the reference
            if depth == "transport":
                pass
            elif depth == "frames":
                k = LOWER.get(n.analyzer)
                if k and k in lay:
                    rec["result"] = {k: lay[k], **broken_of(n, lay)}
            else:
                rec["result"] = final_of(n, lay, up)
                if depth == "device":
                    ds = devices_of(up, with_candidates=True)
                    if ds:
                        rec["devices"] = ds
                elif ds := known_devices(up, lay):
                    rec["devices"] = ds
        elif mode == "all":
            rec["layers"] = lay
            rec["evidence"] = {k: (float(v) if isinstance(v, (np.floating, float, np.integer)) else v)
                               for k, v in {**n.metrics, **(up.evidence if up else {})}.items()
                               if not isinstance(v, (dict, list))}
            if alternatives and c.runner_up is not None:
                rec["runner_up"] = {"protocol": c.runner_up.analyzer, "roles": c.runner_up.roles,
                                    "score": round(float(c.runner_up.total), 4)}
        elif mode == "select":
            picked = {}
            for path in select or []:
                proto, _, layer = path.partition(".")
                if not fnmatch.fnmatch(c.protocol, proto):
                    continue
                if layer == "final":
                    picked.update(final_of(n, lay, up))
                else:
                    for k in fnmatch.filter(lay.keys(), layer or "*"):
                        picked[k] = lay[k]
            if not picked:
                continue
            rec["result"] = picked
        doc["claims"].append(rec)
    if hasattr(res, "relations"):
        rel = []
        for r in res.relations:          # the UART pairs' (wireskein._upper.pairs): SCPI, protocols of others on a pair
            if r.get("user") and r["score"] < 0.3:
                continue
            if mode == "select" and not any(fnmatch.fnmatch(r["protocol"], p.partition(".")[0]) for p in select or []):
                continue
            rel.append({k: v for k, v in r.items() if k != "user"})
        if rel:
            doc["relations"] = rel
    return doc


def dumps(doc) -> str:
    def default(o):
        if isinstance(o, (np.integer,)):
            return int(o)
        if isinstance(o, (np.floating,)):
            return float(o)
        if isinstance(o, np.ndarray):
            return o.tolist()
        if isinstance(o, (bytes, bytearray)):
            return o.hex()
        return str(o)
    return json.dumps(doc, default=default, ensure_ascii=False, separators=(",", ":"))
