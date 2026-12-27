"""Device packs (declarative) matched against transactions and transfers.

Three kinds of description, following how datasheets describe devices:

  register_map   I2C/SPI register devices: pointer write then read, identity registers
  command_table  command codes with argument/response lengths and checks (SHT30, SPI NOR)
  tm1637         a chip framed as I2C is but with no address (tm1637.py)
  hd44780        a character display behind an I2C port expander (lcd.py)
  oled           a small OLED display, its commands behind a control byte (oled.py)
  display        a display on SPI, its commands told by a line of their own (display.py)
  ads1115        a converter whose range is told before its result (ads1115.py)
  (message framing for UART upper protocols lives in analyzers/upper.py and duplex.py)

Evidence levels, from strong to weak:

  identified     an identity register/response matched, or checks (CRC) passed
  consistent     the traffic fits the command/register table, but nothing self-verifying
  address_only   only the bus address matches -- never a claim, only a candidate list

The matcher never reports a device that is not in the loaded packs, and never
turns address-only matches into claims.
"""

from __future__ import annotations

import os
import re
from . import ads1115, defs, display, lcd, oled, tm1637
from dataclasses import dataclass, field
from pathlib import Path

HERE = Path(__file__).resolve().parents[1] / "decl" / "devices"   # <bus>/<vendor or class>/<pack>.toml
# I2CDeviceDB (https://github.com/tanakamasayuki/I2CDeviceDB) chips/ folder, for
# address-only candidates; optional
I2CDB = Path(os.environ["WIRESKEIN_I2CDB"]) if os.environ.get("WIRESKEIN_I2CDB") else None


def crc8(data: bytes, poly: int, init: int) -> int:
    c = init
    for b in data:
        c ^= b
        for _ in range(8):
            c = ((c << 1) ^ poly) & 0xFF if c & 0x80 else (c << 1) & 0xFF
    return c


@dataclass
class Match:
    device: str
    level: str                 # identified / consistent / address_only
    evidence: dict
    messages: list = field(default_factory=list)
    roles: dict = field(default_factory=dict)


class PackSet:
    """The device packs selected by path patterns under decl/devices/<bus>/...

    Patterns are POSIX globs relative to the root ("i2c/**", "i2c/sensirion/*",
    "spi/flash/spi_nor.toml"); a leading "!" excludes. Only the [device] headers
    are read up front (cached by mtime); a pack's tables are parsed the first
    time its bus address or bus is seen, so a large library costs little.
    """

    def __init__(self, select: list[str] | None = None, root: Path = HERE):
        self.root = root
        inc = [x for x in (select or ["**"]) if not x.startswith("!")] or ["**"]
        exc = [x[1:] for x in (select or []) if x.startswith("!")]
        rels = [p.relative_to(root) for p in sorted(root.rglob("*.toml"))]
        self.paths = [r for r in rels if any(_match(r, g) for g in inc) and not any(_match(r, g) for g in exc)]
        self.headers = _headers(root, self.paths)
        self.by_addr: dict[int, list[Path]] = {}
        for r in self.paths:
            h = self.headers[str(r)]
            if h["bus"] == "i2c":
                for a in h.get("addresses", []):
                    self.by_addr.setdefault(int(a), []).append(r)
        self._full: dict[Path, dict] = {}

    def pack(self, rel: Path) -> dict:
        if rel not in self._full:
            self._full[rel] = defs.read(self.root / rel, "device") | {"_file": str(rel)}
        return self._full[rel]

    def i2c(self, addresses) -> list[dict]:
        rels = {r for a in addresses for r in self.by_addr.get(int(a), [])}
        return [self.pack(r) for r in sorted(rels)]

    def bus(self, bus: str) -> list[dict]:
        return [self.pack(r) for r in self.paths if self.headers[str(r)]["bus"] == bus]

    def __len__(self):
        return len(self.paths)


def _glob(pattern: str) -> re.Pattern:
    """A path pattern as a regex: "**" is any number of folders, "*" and "?" stay inside one name
    (PurePath.full_match, which needs Python 3.13)."""
    out = []
    for i, part in enumerate(pattern.split("/")):
        last = i == len(pattern.split("/")) - 1
        if part == "**":
            out.append("(?:[^/]+/)*" if not last else "(?:[^/]+/)*[^/]*")
            continue
        out.append(re.escape(part).replace(r"\*", "[^/]*").replace(r"\?", "[^/]") + ("" if last else "/"))
    return re.compile("".join(out) + r"\Z")


def _match(rel: Path, pattern: str) -> bool:
    path = rel.as_posix()
    if pattern.endswith("/**"):          # "i2c/**": everything below that folder
        return path.startswith(pattern[:-2]) or bool(_glob(pattern + "/*").match(path))
    return bool(_glob(pattern).match(path))


CACHE = Path(os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "wireskein" / "device-headers.json"


def _headers(root: Path, rels: list[Path]) -> dict[str, dict]:
    """[device] header of each pack; the bus must match the top folder."""
    import json
    try:
        cache = json.loads(CACHE.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        cache = {}
    out, dirty = {}, False
    for r in rels:
        p = root / r
        key, mt = str(p), p.stat().st_mtime_ns
        c = cache.get(key)
        if c is None or c["mtime"] != mt:
            d = defs.read(p, "device")["device"]
            c = {"mtime": mt, "header": {k: d[k] for k in ("name", "bus", "kind", "addresses") if k in d}}
            cache[key], dirty = c, True
        h = c["header"]
        if h["bus"] != r.parts[0]:
            raise ValueError(f"{r}: device.bus = {h['bus']!r} but the pack is under {r.parts[0]}/")
        out[str(r)] = h
    if dirty:
        try:
            CACHE.parent.mkdir(parents=True, exist_ok=True)
            CACHE.write_text(json.dumps(cache), encoding="utf-8")
        except OSError:
            pass    # only a speed-up
    return out


class PackSets:
    """Several PackSets (WireSkein's and those of definition directories added from outside) read as one."""

    def __init__(self, sets: list[PackSet]):
        self.sets = sets

    def i2c(self, addresses) -> list[dict]:
        return [p for s in self.sets for p in s.i2c(addresses)]

    def bus(self, bus: str) -> list[dict]:
        return [p for s in self.sets for p in s.bus(bus)]

    def __len__(self):
        return sum(len(s) for s in self.sets)


def load_packs(select: list[str] | None = None, root: Path = HERE) -> PackSet:
    return PackSet(select, root)


def address_table() -> dict[int, list[str]]:
    """Bus address -> chip names from I2CDeviceDB (address-only candidates)."""
    out: dict[int, list[str]] = {}
    if I2CDB is None or not I2CDB.exists():
        return out
    for p in sorted(I2CDB.glob("*.yaml")):
        txt = p.read_text(encoding="utf-8")
        name = re.search(r"^name:\s*(.+)$", txt, re.M)
        for a in re.findall(r'addr:\s*"?(0x[0-9A-Fa-f]+)"?', txt):
            out.setdefault(int(a, 16), []).append(name.group(1).strip() if name else p.stem)
    return out


# ---------------- I2C ----------------

# how a value of an answer is written ([[value]]'s `type`): its bytes, their order, whether it has a sign
TYPES = {"u8": (1, "big", False), "s8": (1, "big", True), "u16": (2, "big", False), "s16": (2, "big", True),
         "u16le": (2, "little", False), "s16le": (2, "little", True), "u20": (3, "big", False),
         "u20low": (3, "big", False),               # (twenty bits, at the top or at the bottom of three bytes)
         "u24le": (3, "little", False), "s13": (2, "big", False)}       # (s13: the lowest thirteen bits, signed)


def _values(pack, of: int, b: bytes, step: int | None) -> list[dict]:
    """What an answer's bytes are worth ([[value]]: raw * scale / per + offset, in its unit); of: the command answered,
    or the register read from, `step` bytes each (a read goes on into the next ones)."""
    out = []
    for v in pack.get("value", []):
        size, order, signed = TYPES[v.get("type", "u16")]
        for x in v["of"]:
            at = int(v.get("at", 0)) + (0 if step is None else (int(x) - of) * step)
            if (step is None and int(x) != of) or not 0 <= at <= len(b) - size:
                continue
            raw = int.from_bytes(b[at:at + size], order, signed=signed)
            raw = raw >> 4 if v.get("type") == "u20" else raw & 0xFFFFF if v.get("type") == "u20low" else raw
            raw = ((raw & 0x1FFF) ^ 0x1000) - 0x1000 if v.get("type") == "s13" else raw
            got = raw * float(v.get("scale", 1)) / float(v.get("per", 1)) + float(v.get("offset", 0))
            out.append({"name": v["name"], "value": float(f"{got:.{int(v.get('digits', 0))}f}"),
                        "unit": v.get("unit", "")})
            break
    return out


def _said(pack, values: list[dict]) -> str:
    """An answer's values in words."""
    digits = {v["name"]: int(v.get("digits", 0)) for v in pack.get("value", [])}
    return ", ".join(f"{v['name']} {v['value']:.{digits[v['name']]}f} {v['unit']}".rstrip() for v in values)


# a clock's registers, binary coded decimal ([clock]'s `order`): the bits that count, the least and the most
CLOCK = {"second": (0x7F, 0, 59), "minute": (0x7F, 0, 59), "hour": (0x3F, 0, 23), "weekday": (0x07, 0, 7),
         "day": (0x3F, 1, 31), "month": (0x1F, 1, 12), "year": (0xFF, 0, 99)}


def _time(b: bytes, order: list[str]) -> str | None:
    """The time a clock's registers tell; None where one of them tells none."""
    got = {}
    for x, k in zip(b, order):
        bits, least, most = CLOCK[k]
        half = k == "hour" and x & 0x40                      # (of twelve hours: bit 5 is the afternoon's)
        v = x & (0x1F if half else bits)
        n = (v >> 4) * 10 + (v & 15)
        if v & 15 > 9 or not least <= n <= most or half and not 1 <= n <= 12:
            return None
        got[k] = n % 12 + (12 if x & 0x20 else 0) if half else n
    return (f"20{got['year']:02d}-{got['month']:02d}-{got['day']:02d} "
            f"{got['hour']:02d}:{got['minute']:02d}:{got['second']:02d}")


def _span(t: dict) -> dict:
    return {"s": t.get("start", t.get("s")), "e": t.get("end", t.get("e"))}


def _i2c_command_table(pack, txs) -> Match | None:
    d = pack["device"]
    cb = int(d.get("command_bytes", 2))
    table = {int(c["code"]): c for c in pack.get("command", [])}
    crc = d.get("crc")
    known = unknown = passed = failed = again = 0
    msgs = []
    pending = None
    for t in txs:
        if t["addr"] not in d["addresses"]:
            continue
        b = bytes(t["bytes"])
        if t["rw"] == "write" and len(b) >= cb:
            code = int.from_bytes(b[:cb], "big")
            cmd = table.get(code)
            # (where words go with a check, a command's own do too: other bytes after it are another chip's)
            args = len(b) - cb
            if cmd is None or (args != cmd["args"] if "args" in cmd else crc and args % (int(crc["word"]) + 1)):
                unknown += 1
                name = f"0x{code:0{2 * cb}x}"
                msgs.append({**_span(t), "command": name, "known": False, "text": f"unknown command {name}"})
                pending = None
                continue
            known += 1
            msgs.append({**_span(t), "command": cmd["name"],
                         "text": f"{cmd['name']}: {b[cb:].hex(' ')}" if b[cb:] else cmd["name"]})
            pending = cmd if cmd.get("response") else None
        elif t["rw"] == "read" and b and pending is not None:
            crc_ok = None
            # (one may stop before the end: what came is checked and read)
            whole = len(b) // (int(crc["word"]) + 1) if crc and len(b) <= int(pending["response"]) else 0
            if whole:
                w, poly, init = int(crc["word"]), int(crc["poly"]), int(crc["init"])
                oks = [crc8(b[i:i + w], poly, init) == b[i + w] for i in range(0, whole * (w + 1), w + 1)]
                passed += sum(oks)
                failed += len(oks) - sum(oks)
                crc_ok = all(oks)
            vals = _values(pack, int(pending["code"]), b, None) if crc_ok is not False else []
            text = f"{pending['name']}: {_said(pack, vals) or b.hex(' ')}{', wrong CRC' if crc_ok is False else ''}"
            msgs.append({**_span(t), "response_to": pending["name"], "bytes": b.hex(), "crc_ok": crc_ok,
                         **({"values": vals} if vals else {}), "text": text})
            if pending.get("again"):                                        # (it measures on: each read, one more answer)
                again += len(b) == int(pending["response"])
            elif vals or whole or len(b) >= int(pending["response"]):       # (else it was asked whether it is ready)
                pending = None
    if known + unknown == 0:
        return None
    ev = {"known_commands": known, "unknown_commands": unknown, "crc_passed": passed, "crc_failed": failed}
    if passed >= 2 and failed == 0:
        level = "identified"
    # (answers whose checks fail, every one: another chip's, its command the same)
    elif not passed and failed >= 3:
        level = "address_only"
    elif (known + again >= 3 or passed and not failed) and known / (known + unknown) >= 0.8:
        level = "consistent"
    else:
        level = "address_only"
    return Match(d["name"], level, ev, msgs)


def _i2c_register_map(pack, txs) -> Match | None:
    d = pack["device"]
    pb = int(d.get("pointer_bytes", 1))
    ident = {(int(i["register"]), int(i["value"])) for i in pack.get("identify", [])}
    regs = {int(r["address"]): r["name"] for r in pack.get("register", [])}
    step = int(d.get("register_bytes", 1))
    clock = pack.get("clock")
    hits = misses = accesses = times = strange = 0
    msgs = []
    ptr = None

    def told(reg: int, b: bytes, what: str) -> dict:
        """The time, where this access ends with it (a longer one is no clock's: a memory's page)."""
        nonlocal times, strange
        at = clock["first"] - reg if clock else -1
        if at < 0 or len(b) != at + len(clock["order"]):
            return {}
        got = _time(b[at:], clock["order"])
        times, strange = times + (got is not None), strange + (got is None)
        return {"time": got, "text": f"{what}: {got}"} if got else {}
    for t in txs:
        if t["addr"] not in d["addresses"]:
            continue
        b = bytes(t["bytes"])
        if t["rw"] == "write" and len(b) == pb:
            ptr = int.from_bytes(b, "big")
        elif t["rw"] == "write" and len(b) > pb:
            reg = int.from_bytes(b[:pb], "big")
            accesses += 1
            name = regs.get(reg, f"0x{reg:02x}")
            msgs.append({**_span(t), "write": name, "value": b[pb:].hex(), "text": f"write {name}: {b[pb:].hex(' ')}",
                         **told(reg, b[pb:], "set the time")})
        elif t["rw"] == "read" and b and ptr is not None:
            accesses += 1
            for reg, val in ident:
                if reg == ptr and len(b) >= step:                  # (its whole register: a maker's many parts begin alike)
                    if int.from_bytes(b[:step], "big") == val:
                        hits += 1
                    else:
                        misses += 1
            name, vals = regs.get(ptr, f"0x{ptr:02x}"), _values(pack, ptr, b, step)
            msgs.append({**_span(t), "read": name, "value": b.hex(), **({"values": vals} if vals else {}),
                         "text": f"read {name}: {b.hex(' ')}" + (f" ({_said(pack, vals)})" if vals else ""),
                         **told(ptr, b, "read the time")})
            ptr = None
    if accesses == 0:
        return None
    ev = {"identity_hits": hits, "identity_misses": misses, "accesses": accesses}
    if clock:
        ev |= {"times": times, "not_times": strange}
    level = ("identified" if hits >= 1 and misses == 0 else "consistent" if times and not strange else "address_only")
    return Match(d["name"], level, ev, msgs)


def _fit(m: Match) -> float | None:
    """How much of what was asked at an address a part has (its registers, its commands); None: it is not this part, its
    identity was read and is another."""
    if m.evidence.get("identity_misses"):
        return None
    asked = [x.get("read", x.get("write", x.get("command"))) for x in m.messages if "response_to" not in x]
    return sum(not n.startswith("0x") for n in asked) / max(1, len(asked))


def match_i2c(txs: list[dict], packs: PackSet, addr_db: dict | None = None) -> list[Match]:
    """Identified / consistent packs are claims; everything that only shares the bus
    address (packs without evidence, chip-DB names) is one candidate list per address."""
    # (a chip framed as I2C is, with no address: what it says is its own, whether the chip answers or not)
    for p in packs.i2c(sorted({t["addr"] for t in txs})):
        if p["device"]["kind"] == "tm1637" and (got := tm1637.read(txs)):
            return [Match(p["device"]["name"], "identified", got[0] | {"pack": p["_file"]}, got[1])]
    seen = sorted({t["addr"] for t in txs if t.get("addr_ack")})
    claims, cands = [], {a: {} for a in seen}
    for p in packs.i2c(seen):
        kind = p["device"]["kind"]
        if kind == "tm1637":
            continue
        if kind == "hd44780":
            for a in sorted(set(p["device"]["addresses"]) & set(seen)):
                if (got := lcd.read([t for t in txs if t["addr"] == a])):
                    claims.append(Match(p["device"]["name"], "identified", got[0] | {"address": a, "pack": p["_file"]},
                                        got[1]))
            continue
        if kind == "ads1115":
            for a in sorted(set(p["device"]["addresses"]) & set(seen)):
                if (got := ads1115.read([t for t in txs if t["addr"] == a])):
                    claims.append(Match(p["device"]["name"], "consistent", got[0] | {"address": a, "pack": p["_file"]},
                                        got[1]))
                else:
                    cands[a][p["device"]["name"]] = 0.0
            continue
        if kind == "oled":
            for a in sorted(set(p["device"]["addresses"]) & set(seen)):
                if (got := oled.read([t for t in txs if t["addr"] == a])):
                    claims.append(Match(got[0], got[1], got[2] | {"address": a, "pack": p["_file"]}, got[3]))
            continue
        # (each address by itself: two of a part on one bus are two)
        for a in sorted(set(p["device"]["addresses"]) & set(seen)):
            read = _i2c_command_table if kind == "command_table" else _i2c_register_map
            m = read(p, [t for t in txs if t["addr"] == a])
            if m is None:
                continue
            if m.level == "address_only":
                if (fit := _fit(m)) is not None:
                    cands[a][m.device] = fit
                continue
            m.evidence |= {"address": a, "pack": p["_file"]}
            claims.append(m)
    out = _merge_indistinguishable(claims)
    known = {m.evidence["address"] for m in out}
    for a in (a for a in seen if a not in known):          # (what it is, is told: no list of what else has its address)
        fits = {n: 0.0 for n in (addr_db or {}).get(a, [])} | cands[a]
        names = sorted(fits, key=lambda n: (-fits[n], n))           # (what fits best first)
        if names:
            out.append(Match("candidates", "address_only", {"address": a, "chips": names}))
    return out


def _merge_indistinguishable(ms: list[Match]) -> list[Match]:
    """Identified packs whose evidence is the same (e.g. SHT30/SHT31: same commands,
    same CRC) are one claim, "one of these", never a single model."""
    keep = [m for m in ms if m.level != "identified"]
    groups: dict[str, list[Match]] = {}
    for m in (m for m in ms if m.level == "identified"):
        key = repr(sorted((k, v) for k, v in m.evidence.items() if k != "pack"))
        groups.setdefault(key, []).append(m)
    for g in groups.values():
        if len(g) == 1:
            keep.append(g[0])
        else:
            names = sorted(m.device for m in g)
            keep.append(Match(" | ".join(names), "identified", g[0].evidence | {"indistinguishable": names,
                              "pack": [m.evidence["pack"] for m in g]}, g[0].messages))
    return keep


# ---------------- SPI ----------------

SPI_TABLE_SELECTIVE = 0.25   # a command table fitting by chance (its share of the first byte's values) at most for
                             # "consistent"


def match_spi(lines: dict, packs: PackSet) -> list[Match]:
    """lines: {pin: [frame bytes arrays]} of one SPI bus. Tries each pin as the command line."""
    out = []
    for p in packs.bus("spi"):
        d = p["device"]
        if d.get("kind") == "display":
            continue
        cmds = p.get("command", [])
        makers = {int(k, 16): v for k, v in p.get("jedec_manufacturers", {}).items()}

        def lookup(b0):
            """The command a first byte is: an exact code, or a code under its mask (the rest of the byte its
            argument: a register's number)."""
            for c in cmds:
                if (b0 & int(c.get("mask", 0xFF))) == int(c["code"]):
                    return c
            return None
        best = None
        pins = list(lines)
        # how much of the first byte's 256 values the table takes: a table of registers in its low bits takes most,
        # and any SPI traffic "fits" it: only a table as selective as SPI_TABLE_SELECTIVE tells by fitting
        cover = sum(lookup(b) is not None for b in range(256)) / 256
        for cmd_pin in pins:
            resp_pins = [x for x in pins if x != cmd_pin]
            known = unknown = consistent = 0
            ident, msgs = [], []
            for i, fr in enumerate(lines[cmd_pin]):
                f = bytes(int(v) & 0xFF for v in fr)
                if not f:
                    continue
                c = lookup(f[0])
                if c is None:
                    unknown += 1
                    continue
                known += 1
                need = 1 + int(c.get("address_bytes", 0)) + int(c.get("dummy_bytes", 0))
                ok = len(f) == int(c["length"]) if "length" in c else len(f) >= need + (1 if c.get("response") else 0)
                consistent += ok
                rec = {"frame": i, "command": c["name"], "length_ok": bool(ok)}
                if "mask" in c:
                    rec[c.get("arg", "arg")] = f[0] & ~int(c["mask"]) & 0xFF
                if c.get("address_bytes") and len(f) >= need:
                    rec["address"] = int.from_bytes(f[1:1 + int(c["address_bytes"])], "big")
                for rp in resp_pins:
                    r = bytes(int(v) & 0xFF for v in lines[rp][i]) if i < len(lines[rp]) else b""
                    if c.get("identify") == "jedec" and len(r) >= 4:
                        mid = r[1]
                        if mid in makers and r[2:4] not in (b"\x00\x00", b"\xff\xff"):
                            ident.append(f"{makers[mid]} {r[1:4].hex()}")
                            rec["jedec_id"] = r[1:4].hex()
                    if c.get("identify") == "sfdp" and len(r) >= need + 4 and r[need:need + 4] == b"SFDP":
                        ident.append("SFDP signature")
                    # a register whose value names the chip, read: [[identify_read]] first byte, the answer's byte
                    # after it (`at`, 1 by default) among `values`
                    for idr in p.get("identify_read", []):
                        if f[0] == int(idr["byte"]) and len(r) > int(idr.get("at", 1)) \
                                and r[int(idr.get("at", 1))] in [int(v) for v in idr["values"]]:
                            ident.append(f'{idr["name"]} {r[int(idr.get("at", 1))]:#04x}')
                            rec["identity"] = idr["name"]
                msgs.append(rec)
            if known + unknown == 0:
                continue
            ev = {"known_commands": known, "unknown_commands": unknown, "length_consistent": consistent,
                  "identity": sorted(set(ident)), "command_pin": cmd_pin}
            ratio = known / (known + unknown)
            if ident and ratio >= 0.5:
                level = "identified"
            elif known >= 3 and ratio >= 0.8 and consistent >= 0.8 * known and cover <= SPI_TABLE_SELECTIVE:
                level = "consistent"
            else:
                level = None
            score = (2 if level == "identified" else 1 if level == "consistent" else 0, known)
            if best is None or score > best[0]:
                best = (score, Match(d["name"], level or "none", ev, msgs, {"mosi": cmd_pin}))
        if best is not None and best[1].level != "none":
            out.append(best[1])
    return out


def displays(layers: dict, params: dict, packs: PackSet) -> list[Match]:
    """A display on an SPI bus, by what it is told (display.py), where its pack is wanted."""
    if not any(p["device"].get("kind") == "display" for p in packs.bus("spi")):
        return []
    got = display.read(layers, params)
    return [Match(*got[:2], got[2], got[3], {"mosi": got[2]["command_pin"]})] if got else []
