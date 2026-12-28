"""Parts on an SPI bus, by their packs (as the Rust core's spiparts.rs): a command table (a flash's, a radio's: the
first byte a command, or one under a mask with a register's number in its other bits) and a register map (a sensor's:
the first byte a register's number and whether it is read), several blocks of registers and memory (an Ethernet
controller's) and readings of one length (a thermocouple's, a converter's). Each transfer in words, where it is."""
from __future__ import annotations

from .worth import said, values

TABLE_SELECTIVE = 0.25   # a command table fitting by chance (its share of the first byte's values) at most for
                         # "consistent"
NAMED = 0.7              # a register map's: the share of the transfers whose register it names, at least
SHOWN = 8                # bytes written, at most
BLOCK_REGISTERS = 3      # a part of several blocks: so many of its registers, at least, where none names it
READINGS = 3             # a part of readings alone: so many, at least
READING_BITS = 16        # and so many bits of them as they must be: those of different answers, what is sent once


def _hex(b: bytes) -> str:
    return b[:SHOWN].hex(" ") + (f" ... ({len(b)} bytes)" if len(b) > SHOWN else "")


def _names(pack, of: str) -> dict[int, dict]:
    return {int(r["address"]): r for r in pack.get(of, [])}


def _cover(cmds: list, names: dict) -> float:
    """How much of the first byte's 256 values the table takes: a table of registers in its low bits takes most, and any
    SPI traffic fits it."""
    n = 0
    for b in range(256):
        c = _lookup(cmds, b)
        n += c is not None and ("names" not in c or _arg(c, b) in names[c["names"]])
    return n / 256


def _lookup(cmds: list, b0: int) -> dict | None:
    """The command a first byte is: an exact code, or a code under its mask (the rest of the byte its argument)."""
    return next((c for c in cmds if b0 & int(c.get("mask", 0xFF)) == int(c["code"])), None)


def _arg(c: dict, b0: int) -> int:
    return b0 & ~int(c["mask"]) & 0xFF


def _size(code: int) -> str:
    """A flash's size as its ID tells it: a power of two."""
    kb = 1 << (code - 10)
    return f"{kb >> 10} MB" if kb >= 1024 else f"{kb} KB"


def _state(v: int, bits: dict) -> str:
    """A status byte's bits that are set, in words."""
    on = [bits[k] for k in sorted(bits, key=lambda k: int(k, 0)) if v & int(k, 0)]
    return f"0x{v:02x}" + (f" ({', '.join(on)})" if on else "")


def _command_text(c: dict, f: bytes, r: bytes, need: int, name: str | None, where: str | None, rec: dict) -> str:
    """What a command's transfer says: what was asked, of which register or address, the bytes sent or answered."""
    text = c["says"] if "says" in c else c["name"].replace("_", " ").lower()
    if name is not None:
        text = f"{text} {name}".strip()
    if "address" in rec:
        text += " " + (where or f"0x{rec['address']:0{2 * int(c['address_bytes'])}x}")
    elif "mask" in c and name is None:
        text += f" {_arg(c, f[0])}"
    b = (r if c.get("response") or c.get("answers") else f)[need:]
    if "maker" in rec:
        size = f", {_size(b[2])}" if 0x10 <= b[2] <= 0x19 else ""
        return f"{text}: {rec['maker']}{size} ({_hex(b[:3])})"
    if c.get("bits") and b:
        return f"{text}: {_state(b[-1], c['bits'])}"
    return f"{text}: {_hex(b)}" if b else text


def _table_with(pack, f_of, r_of, spans, cmd_pin):
    cmds = pack.get("command", [])
    names = {c[k]: _names(pack, c[k]) for c in cmds for k in ("names", "address_names") if k in c}
    makers = {int(k, 16): v for k, v in pack.get("jedec_manufacturers", {}).items()}
    known = unknown = consistent = own = other = 0
    # (a command or a register that is this part's alone is wanted too)
    owned = any(c.get("own") for c in cmds) or any(r.get("own") for m in names.values() for r in m.values())
    # (asked: what was asked, each counted once: a command, a memory's by the place it is of as well. One transfer sent
    # again and again fits a table by chance as often as its first byte is in it)
    ident, asked, msgs = set(), set(), []
    for i, f in enumerate(f_of):
        if not f:
            continue
        c = _lookup(cmds, f[0])
        reg = names[c["names"]].get(_arg(c, f[0])) if c is not None and "names" in c else None
        if c is None or "names" in c and reg is None:
            unknown += 1
            msgs.append({"s": spans[i][0], "e": spans[i][1], "frame": i, "command": f"0x{f[0]:02x}", "known": False,
                         "text": f"unknown command 0x{f[0]:02x}"})
            continue
        known += 1
        need = 1 + int(c.get("address_bytes", 0)) + int(c.get("dummy_bytes", 0))
        if reg is not None and "bytes" in reg:
            ok = len(f) == need + int(reg["bytes"])
        else:
            ok = len(f) == int(c["length"]) if "length" in c else len(f) >= need + (1 if c.get("response") else 0)
        ok = ok and len(f) <= int(c.get("most", len(f)))
        consistent += ok
        own += ok and bool(c.get("own") or reg is not None and reg.get("own"))
        rec = {"s": spans[i][0], "e": spans[i][1], "frame": i, "command": c["name"], "length_ok": bool(ok)}
        if "mask" in c:
            rec[c.get("arg", "arg")] = _arg(c, f[0])
        if c.get("address_bytes") and len(f) >= need:
            rec["address"] = int.from_bytes(f[1:1 + int(c["address_bytes"])], "big")
        if ok:
            asked.add((f[0], rec.get("address", -1) if int(c.get("address_bytes", 0)) > 1 else -1))
        r = r_of[i] if r_of is not None and i < len(r_of) else b""
        maker = None
        if c.get("identify") == "jedec" and len(r) >= 4 and r[1] in makers and r[2:4] not in (b"\0\0", b"\xff\xff"):
            ident.add(f"{makers[r[1]]} {r[1:4].hex()}")
            rec["jedec_id"], maker = r[1:4].hex(), makers[r[1]]
        if c.get("identify") == "sfdp" and len(r) >= need + 4 and r[need:need + 4] == b"SFDP":
            ident.add("SFDP signature")
        # a register whose value names the chip, read: [[identify_read]] first byte, the answer's byte after it (`at`, 1
        # by default) among `values`; another one there is another chip's
        for idr in pack.get("identify_read", []):
            at = int(idr.get("at", 1))
            if f[0] != int(idr["byte"]) or len(r) <= at:
                continue
            if r[at] in [int(v) for v in idr["values"]]:
                ident.add(f'{idr["name"]} {r[at]:#04x}')
                rec["identity"] = idr["name"]
            else:
                other += 1
        name = None if reg is None else reg["name"]
        where = names[c["address_names"]].get(rec.get("address"), {}).get("name") if "address_names" in c else None
        rec["text"] = _command_text(c, f, r, need, name, where, {**rec, **({"maker": maker} if maker else {})})
        msgs.append(rec)
    if known + unknown == 0:
        return None
    ev = {"known_commands": known, "unknown_commands": unknown, "length_consistent": consistent,
          "identity": sorted(ident), "command_pin": cmd_pin}
    ratio = known / (known + unknown)
    if ident and ratio >= 0.5 and not other:
        level = "identified"
    elif (known >= 3 and ratio >= 0.8 and consistent >= 0.8 * known and (own or not owned)
          and len(asked) > 1 and _cover(cmds, names) <= TABLE_SELECTIVE):
        level = "consistent"
    else:
        return None
    return (2 if level == "identified" else 1, known), (level, ev, msgs)


def _map_with(pack, f_of, r_of, spans, cmd_pin):
    """A register map: a transfer's first byte is a register's number (`shift`ed, with `high` set in it), a bit of it
    whether it is read (`read_bit`; `write_bit` where it is set in a writing) and perhaps one that more bytes come
    (`burst_bit`); then its bytes, those read after `skip` more. `high` goes while `page_bit` is set in `page_register`,
    which is in both halves."""
    d = pack["device"]
    write_bit = int(d.get("write_bit", 0))
    way = write_bit or int(d.get("read_bit", 0x80))
    rest = 0xFF & ~(way | int(d.get("burst_bit", 0)))
    shift, high, skip = int(d.get("shift", 0)), int(d.get("high", 0)), int(d.get("skip", 0))
    regs, step = _names(pack, "register"), int(d.get("register_bytes", 1))
    ident: dict[int, set] = {}
    for i in pack.get("identify", []):
        ident.setdefault(int(i["register"]), set()).add(int(i["value"]))
    page_register, page_bit, half = int(d.get("page_register", -1)), int(d.get("page_bit", 0)), high
    hits = misses = accesses = named = 0
    # (early: what was read before the first that is its own: a part may still wake up, a Bosch sensor's first read, and
    # says nothing or one thing by then; two are another part's)
    early, msgs = set(), []
    for i, f in enumerate(f_of):
        if not f:
            continue
        accesses += 1
        read = bool(f[0] & way) != bool(write_bit)
        reg = (f[0] & rest) >> shift
        if reg != page_register:
            reg |= half
        elif not read and len(f) > 1:
            half = 0 if f[1] & page_bit else high
        r = r_of[i] if r_of is not None and i < len(r_of) else b""
        b = r[1 + skip:] if read else f[1:]
        known = reg in regs and len(f) > 1 + (skip if read else 0)
        named += known
        if read and reg in ident and len(b) >= step:
            if int.from_bytes(b[:step], "big") in ident[reg]:
                hits += 1
            elif hits:
                misses += 1
            elif not set(b[:step]) <= {0, 0xFF}:
                early.add(b[:step])
        what, name = "read" if read else "write", regs[reg]["name"] if reg in regs else f"0x{reg:02x}"
        vals = values(pack, reg, b, step) if read else []
        msgs.append({"s": spans[i][0], "e": spans[i][1], "frame": i, what: name, "value": b.hex(),
                     **({"values": vals} if vals else {}),
                     "text": f"{what} {name}" + (f": {_hex(b)}" if b else "")
                     + (f" ({said(pack, vals)})" if vals else "")})
    if not hits or misses or len(early) > 1 or named < NAMED * accesses:
        return None
    ev = {"identity_hits": hits, "identity_misses": misses, "accesses": accesses, "command_pin": cmd_pin}
    return (2, named), ("identified", ev, msgs)


def _field(v: int, bits: list, signed: bool = False) -> int:
    """The bits [highest, lowest] of a number."""
    hi, lo = bits
    x = v >> lo & (1 << hi - lo + 1) - 1
    return x - (1 << hi - lo + 1) if signed and x >> hi - lo else x


def _readings_with(pack, f_of, r_of, spans) -> tuple | None:
    """Readings, each of `length` bytes and nothing else: the bits of an answer that are never set (`clear`), one that
    is set where any of others is (`together`), what is sent for one (`sent` under `sent_mask`; none given: nothing, a
    line at rest), the values and faults its bits are."""
    d = pack["device"]
    n, clear = int(d["length"]), int(d.get("clear", "0"), 16)
    mask, sent = int(d.get("sent_mask", "0"), 16), int(d.get("sent", "0"), 16)
    if len(r_of) < READINGS or any(len(r) != n for r in r_of) or mask and f_of is None:
        return None
    ask = [int.from_bytes(f, "big") for f in f_of] if f_of is not None else [0] * len(r_of)
    got = [int.from_bytes(r, "big") for r in r_of]
    rest = (0, (1 << 8 * n) - 1)
    if any(a & mask != sent for a in ask) or not mask and (len(set(ask)) > 1 or ask[0] not in rest):
        return None
    if any(v & clear for v in got) or not set(got) - set(rest):
        return None
    both = d.get("together")                       # [a bit, the mask of the others]
    if both and any(bool(v >> int(both[0]) & 1) != bool(v & int(both[1], 16)) for v in got):
        return None
    if mask.bit_count() + len(set(got)) * (clear.bit_count() + bool(both)) < READING_BITS:
        return None
    msgs = []
    for a, v, (s, e) in zip(ask, got, spans):
        rec = {"s": s, "e": e, "frame": len(msgs)}
        text = ""
        if arg := d.get("arg"):
            rec[arg["name"]] = _field(a, arg["bits"])
            text = f"{arg['name']} {rec[arg['name']]}"
        faults = [x["text"] for x in pack.get("fault", []) if v >> int(x["bit"]) & 1]
        vals = []
        for x in [] if faults else pack.get("value", []):
            worth = _field(v, x["bits"], bool(x.get("signed"))) * float(x.get("scale", 1))
            vals.append({"name": x["name"], "value": float(f"{worth:.{int(x.get('digits', 0))}f}"),
                         "unit": x.get("unit", "")})
        if vals:
            rec["values"] = vals
        words = ", ".join(faults) or said(pack, vals)
        msgs.append({**rec, "text": f"{text}: {words}" if text else words})
    return ("consistent", {"readings": len(got), "different": len(set(got))}, msgs)


def _reading(pack, lines: dict, spans: list) -> tuple | None:
    """The same of a bus's lines: the one the answers are on, the one it is asked on where there are two."""
    for answered in reversed(lines):
        for sent in [x for x in lines if x != answered] or [None]:
            got = _readings_with(pack, lines.get(sent), lines[answered], spans)
            if got is not None:
                level, ev, msgs = got
                return level, {**ev, **({"command_pin": sent} if sent else {}), "answer_pin": answered}, msgs
    return None


def _shown(b: bytes, reg: dict) -> str:
    """A register's bytes as it is written: an address, a number, a value by its name."""
    show, name = reg.get("show"), {int(k, 0): v for k, v in reg.get("names", {}).items()}.get(int.from_bytes(b, "big"))
    if show == "ip":
        return ".".join(str(x) for x in b)
    if show == "mac":
        return b.hex(":")
    if show == "number":
        return str(int.from_bytes(b, "big"))
    return _hex(b) + (f" ({name})" if name else "")


def _blocks_with(pack, f_of, r_of, spans, cmd_pin):
    """A part of several blocks of registers and memory: a header of `header` bytes says the `address`, the `block`
    and whether it is written (`write_bit`), then its bytes, those of the registers one after another."""
    d = pack["device"]
    n, clear, write_bit = int(d["header"]), int(d.get("clear", "0"), 16), int(d["write_bit"])
    blocks = {int(b["number"]) + k * int(b.get("every", 1)): (b, k)
              for b in pack.get("block", []) for k in range(int(b.get("count", 1)))}
    regs = {b["registers"]: _names(pack, b["registers"]) for b in pack.get("block", []) if "registers" in b}
    msgs, hits, named, seen = [], 0, 0, set()
    for i, f in enumerate(f_of):
        head = int.from_bytes(f[:n], "big")
        b, k = blocks.get(_field(head, d["block"]), (None, 0))
        if len(f) <= n or head & clear or b is None:
            return None                            # (every transfer is one)
        at, write = _field(head, d["address"]), bool(head >> write_bit & 1)
        r = r_of[i] if r_of is not None and i < len(r_of) else b""
        body, what = f[n:] if write else r[n:], "write" if write else "read"
        rec = {"s": spans[i][0], "e": spans[i][1], "frame": i}
        where = ""
        if "arg" in b:
            rec[b["arg"]], where = k, f"{b['arg']} {k}: "
        if "registers" not in b:
            name = b["says"]
            text = f"{name} at 0x{at:04x}" + (f": {_hex(body)}" if body else "")
        else:
            table, parts, x = regs[b["registers"]], [], 0
            if at not in table:
                return None
            name = table[at]["name"]
            while x < len(f) - n:                  # (those that follow it in the same transfer)
                reg = table.get(at + x)
                size = int(reg.get("bytes", 1)) if reg else 1
                v = body[x:x + size]
                label = reg["name"] if reg else f"0x{at + x:04x}"
                parts.append(label + (f": {_shown(v, reg or {}) if len(v) == size else _hex(v)}" if v else ""))
                for q in pack.get("identify", []):
                    if (reg and not write and v and q["of"] == b["registers"] and int(q["address"]) == at + x):
                        if int.from_bytes(v, "big") != int(q["value"]):
                            return None
                        hits += 1
                x += size
            text = ", ".join(parts)
            named += 1
            seen.add((b["registers"], at))
        msgs.append({**rec, what: name, "value": body.hex(), "address": at, "text": f"{where}{what} {text}"})
    if not (hits or len(seen) >= BLOCK_REGISTERS):
        return None
    ev = {"identity_hits": hits, "identity_misses": 0, "accesses": len(msgs), "command_pin": cmd_pin}
    return (2 if hits else 1, named), ("identified" if hits else "consistent", ev, msgs)


def read(pack, lines: dict, spans: list) -> tuple | None:
    """(level, evidence, messages) of an SPI bus's transfers ({pin: bytes of each}, where each is), where they are this
    part's: each line tried as the one it is sent on, the answers on another."""
    if pack["device"]["kind"] == "reading":
        return _reading(pack, lines, spans)
    of = {"register_map": _map_with, "blocks": _blocks_with}.get(pack["device"]["kind"], _table_with)
    best = None
    for sent in lines:
        others = [x for x in lines if x != sent]
        got = of(pack, lines[sent], lines[others[-1]] if others else None, spans, sent)
        if got is not None and (best is None or got[0] > best[0]):
            best = got
    return best[1] if best else None
