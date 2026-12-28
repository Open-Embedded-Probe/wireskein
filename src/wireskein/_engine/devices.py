"""Device packs (declarative) matched against transactions and transfers.

Three kinds of description, following how datasheets describe devices:

  register_map   I2C/SPI register devices: pointer write then read, identity registers
  command_table  command codes with argument/response lengths and checks (SHT30, SPI NOR)
  tm1637         a chip framed as I2C is but with no address (tm1637.py)
  hd44780        a character display behind an I2C port expander (lcd.py)
  oled           a small OLED display, its commands behind a control byte (oled.py)
  display        a display on SPI, its commands told by a line of their own (display.py)
  ads1115        a converter whose range is told before its result (ads1115.py)
  eeprom         a memory: a place in it, then its bytes; a monitor's (eeprom.py)
  switch         a bus put through to one of several channels (i2cparts.py)
  ht16k33        a driver of LED digits and matrices (i2cparts.py)
  reading, blocks  parts on SPI with readings alone, with several blocks of registers (spiparts.py)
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
from . import ads1115, defs, display, eeprom, i2cparts, lcd, lcd8080, oled, spiparts, tm1637
from dataclasses import dataclass, field
from pathlib import Path

from .worth import said, values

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
            p = defs.read(self.root / rel, "device") | {"_file": str(rel)}
            # (`like`: one of WireSkein's own packs, its tables taken where this one has none: a part on another bus)
            if like := p["device"].get("like"):
                p = {k: v for k, v in defs.read(HERE / like, "device").items() if k != "device"} | p
            self._full[rel] = p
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


WAITED = 4   # so many times as long as the command took, at least, a part of one-byte commands is waited for


def _i2c_command_table(pack, txs) -> Match | None:
    d = pack["device"]
    cb = int(d.get("command_bytes", 2))
    table = {int(c["code"]): c for c in pack.get("command", []) if "mask" not in c}
    masked = [c for c in pack.get("command", []) if "mask" in c]      # (the other bits are what it is told)
    crc = d.get("crc")
    known = unknown = passed = failed = again = 0
    msgs = []
    pending = None
    # (whether each answer is as long as this part's, and a command of one byte is given time to be done, as no register
    # read is: then a part whose checks all fail is this one still)
    its_own, told = True, (0, 0)
    for t in txs:
        if t["addr"] not in d["addresses"]:
            continue
        b, sp = bytes(t["bytes"]), _span(t)
        if t["rw"] == "write" and len(b) >= cb:
            told = sp["s"], sp["e"]
            code = int.from_bytes(b[:cb], "big")
            cmd = table.get(code) or next((c for c in masked if code & int(c["mask"]) == int(c["code"])), None)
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
            waited = cb > 1 or sp["s"] - told[1] >= WAITED * (told[1] - told[0])
            its_own &= waited and len(b) == int(pending["response"])
            # (one may stop before the end: what came is checked and read)
            whole = len(b) // (int(crc["word"]) + 1) if crc and len(b) <= int(pending["response"]) else 0
            if whole:
                w, poly, init = int(crc["word"]), int(crc["poly"]), int(crc["init"])
                oks = [crc8(b[i:i + w], poly, init) == b[i + w] for i in range(0, whole * (w + 1), w + 1)]
                passed += sum(oks)
                failed += len(oks) - sum(oks)
                crc_ok = all(oks)
            vals = values(pack, int(pending["code"]), b, None) if crc_ok is not False else []
            text = f"{pending['name']}: {said(pack, vals) or b.hex(' ')}{', wrong CRC' if crc_ok is False else ''}"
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
    # (answers whose checks fail, every one: another chip's, its command the same - or two of this one at once)
    elif not passed and failed >= 3:
        level = "consistent" if its_own and not unknown else "address_only"
    elif (known + again >= 3 or passed and not failed) and known / (known + unknown) >= 0.8:
        level = "consistent"
    else:
        level = "address_only"
    return Match(d["name"], level, ev, msgs)


ASLEEP = ", all 0: still asleep"
STOPPED = ", the clock had stopped: not the right time"
FIXED_BITS = 16   # a part with no identity: so many bits of its registers as they must be, at least


def _registers(pack) -> dict[int, dict]:
    """A map's registers by their address, those told once for `count` of them, every `every`, each by itself."""
    out = {}
    for r in pack.get("register", []):
        n = int(r.get("count", 1))
        for k in range(n):
            out[int(r["address"]) + k * int(r.get("every", 1))] = r | ({"name": f"{r['name']}{k}"} if n > 1 else {})
    return out


class _Fixed:
    """The bits of a part's registers that must be so: those never set (`clear`), a setting that is its usual one
    (`usual`). A part with no identity is told by them, where all it is asked is its own."""

    def __init__(self, regs: dict[int, dict], step: int):
        self.regs, self.step = regs, step
        self.wanted = any("clear" in r or "usual" in r for r in regs.values())
        self.bits: dict = {}
        self.strange = self.wrong = 0

    def add(self, reg: int, b: bytes) -> None:
        x = 0
        while x < len(b):
            r = self.regs.get(reg + x // self.step, {})
            size = int(r.get("bytes", self.step)) or len(b) - x                  # (none: as many as there are)
            v = b[x:x + size]
            if not r or len(v) < size:
                self.strange += 1
            elif int.from_bytes(v, "big") & int(r.get("clear", "0"), 16):
                self.wrong += 1
            elif v.hex() in r.get("usual", []):
                self.bits[reg + x // self.step] = 8 * size + 8                   # (the register's number as well)
            elif any(v):                                         # (nothing at all is anyone's)
                self.bits[reg + x // self.step, v] = int(r.get("clear", "0"), 16).bit_count()
            x += size

    def tells(self) -> bool:
        return not self.strange and not self.wrong and sum(self.bits.values()) >= FIXED_BITS


def _i2c_register_map(pack, txs) -> Match | None:
    d = pack["device"]
    pb = int(d.get("pointer_bytes", 1))
    table = _registers(pack)
    regs = {a: r["name"] for a, r in table.items()}
    step = int(d.get("register_bytes", 1))
    skip = int(d.get("skip", 0))                       # (bytes with nothing in them before what is read)
    ident: dict[tuple, set] = {}                       # {(register, its bytes): the values that are this part's}
    for i in pack.get("identify", []):
        ident.setdefault((int(i["register"]), int(i.get("bytes", step))), set()).add(int(i["value"]))
    fixed, pec, passed, failed = _Fixed(table, step), bool(d.get("pec")), 0, 0
    clock = pack.get("clock")
    hits = misses = accesses = times = strange = 0
    msgs = []
    stays = bool(d.get("stays"))                       # (read again, the same register: its number need not be sent)
    ptr = 0 if stays else None

    def told(reg: int, b: bytes, what: str) -> dict:
        """The time, where this access ends with it (a longer one is no clock's: a memory's page)."""
        nonlocal times, strange
        at = clock["first"] - reg if clock else -1
        if at < 0 or len(b) != at + len(clock["order"]):
            return {}
        got = _time(b[at:], clock["order"])
        times, strange = times + (got is not None), strange + (got is None)
        return {"time": got, "text": f"{what}: {got}"} if got else {}

    # (a part that measures nothing until it is told to: the register that wakes it, and where its measurements are)
    sleeps, woken = pack.get("asleep"), False

    def wakes(reg: int, b: bytes) -> bool:
        at = sleeps["register"] - reg if sleeps else -1
        return b[at] & sleeps["bits"] != sleeps["value"] if 0 <= at < len(b) else woken

    def had_stopped(reg: int, b: bytes) -> bool:
        """A bit of its registers says it had stopped since it was set: no battery, say. (Set here, it is only not
        cleared yet)"""
        if any("write" in m and "time" in m for m in msgs):
            return False
        return any(0 <= r - reg < len(b) and b[r - reg] & mask for r, mask in (clock or {}).get("stopped", []))
    for t in txs:
        if t["addr"] not in d["addresses"]:
            continue
        b = bytes(t["bytes"])
        if t["rw"] == "write" and len(b) == pb:
            ptr = int.from_bytes(b, "big")
        elif t["rw"] == "write" and len(b) > pb:
            reg, whole = int.from_bytes(b[:pb], "big"), b
            accesses += 1
            if pec and len(b) == pb + step + 1:            # (the last byte checks the rest, the address too)
                b, right = b[:-1], crc8(bytes([2 * t["addr"]]) + b[:-1], 0x07, 0) == b[-1]
                passed, failed = passed + right, failed + (not right)
            fixed.add(reg, b[pb:])
            name, vals = regs.get(reg, f"0x{reg:02x}"), values(pack, reg, b[pb:], step, written=True)
            msgs.append({**_span(t), "write": name, "value": whole[pb:].hex(), **({"values": vals} if vals else {}),
                         "text": f"write {name}: {whole[pb:].hex(' ')}" + (f" ({said(pack, vals)})" if vals else ""),
                         **told(reg, b[pb:], "set the time")})
            woken = wakes(reg, b[pb:])
        elif t["rw"] == "read" and len(b) > skip and ptr is not None:
            b = b[skip:]
            accesses += 1
            for (reg, size), of in ident.items():
                if reg == ptr and len(b) >= size:              # (its whole register: a maker's many parts begin alike)
                    if int.from_bytes(b[:size], "big") in of:
                        hits += 1
                    else:
                        misses += 1
            if pec and len(b) == step + 1:
                head = bytes([2 * t["addr"]]) + ptr.to_bytes(pb, "big") + bytes([2 * t["addr"] + 1])
                right = crc8(head + b[:-1], 0x07, 0) == b[-1]
                passed, failed = passed + right, failed + (not right)
            fixed.add(ptr, b[:step] if pec else b)
            name, vals = regs.get(ptr, f"0x{ptr:02x}"), values(pack, ptr, b, step)
            msgs.append({**_span(t), "read": name, "value": b.hex(), **({"values": vals} if vals else {}),
                         "text": f"read {name}: {b.hex(' ')}" + (f" ({said(pack, vals)})" if vals else ""),
                         **told(ptr, b, "read the time")})
            woken = wakes(ptr, b)
            measured = sleeps and sleeps["first"] <= ptr and ptr + len(b) - 1 <= sleeps["last"] and len(b) >= 6
            if measured and not woken and not any(b):
                msgs[-1] |= {"text": msgs[-1]["text"] + ASLEEP, "asleep": True}
            if had_stopped(ptr, b):
                msgs[-1] |= {"text": msgs[-1]["text"] + STOPPED, "stopped": True}
            ptr = ptr if stays else None
    if accesses == 0:
        return None
    ev = {"identity_hits": hits, "identity_misses": misses, "accesses": accesses}
    if clock:
        ev |= {"times": times, "not_times": strange}
    if pec:
        ev = {"crc_passed": passed, "crc_failed": failed} | ev
    if fixed.wanted:                               # (bits that are otherwise: another part)
        ev |= {"identity_misses": misses + fixed.wrong, "fixed_bits": sum(fixed.bits.values())}
    level = ("identified" if hits >= 1 and misses == 0 or passed >= 2 and not failed
             else "consistent" if times and not strange or fixed.tells() else "address_only")
    return Match(d["name"], level, ev, msgs)


def _fit(m: Match) -> float | None:
    """How much of what was asked at an address a part has (its registers, its commands); None: it is not this part, its
    identity was read and is another."""
    if m.evidence.get("identity_misses"):
        return None
    asked = [x.get("read", x.get("write", x.get("command"))) for x in m.messages if "response_to" not in x]
    return sum(not n.startswith("0x") for n in asked) / max(1, len(asked))


# (read by the Rust core alone: i2cframes.rs, i2cmore.rs, i2csmbus.rs, i2chub.rs)
FRAMED = ("pn532", "key_chip", "satellites", "onewire_bridge", "thermometer_modbus", "adc_settings", "adc_dac",
          "adc_commands", "dac_four", "barometer", "radio", "radio_ring", "heat_camera", "audio_nine_bits", "plain_port",
          "power_supply", "monitor", "motion_hub")


def match_i2c(txs: list[dict], packs: PackSet, addr_db: dict | None = None) -> list[Match]:
    """The packs on an I2C bus's transactions (`_on_one_bus`), those behind a switch each on its channel."""
    out = _on_one_bus(txs, packs, addr_db)
    switches = {m.evidence["address"] for m in out if "channels" in m.evidence}
    if not switches:
        return out
    return i2cparts.behind(out, switches, txs, lambda ts: _on_one_bus(ts, packs, addr_db))


def _on_one_bus(txs: list[dict], packs: PackSet, addr_db: dict | None = None) -> list[Match]:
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
        if kind in ("tm1637", *FRAMED):
            continue
        if kind == "hd44780":
            for a in sorted(set(p["device"]["addresses"]) & set(seen)):
                if (got := lcd.read([t for t in txs if t["addr"] == a])):
                    claims.append(Match(p["device"]["name"], "identified", got[0] | {"address": a, "pack": p["_file"]},
                                        got[1]))
            continue
        if kind in ("ads1115", "switch", "ht16k33"):
            for a in sorted(set(p["device"]["addresses"]) & set(seen)):
                own = [t for t in txs if t["addr"] == a]
                got = (i2cparts.switch(a, txs) if kind == "switch" else
                       i2cparts.ht16k33(own) if kind == "ht16k33" else ads1115.read(own) or True)
                if isinstance(got, tuple):
                    claims.append(Match(p["device"]["name"], "consistent", got[0] | {"address": a, "pack": p["_file"]},
                                        got[1]))
                elif got:
                    cands[a][p["device"]["name"]] = 0.0
            continue
        if kind == "eeprom":
            for a in sorted(set(p["device"]["addresses"]) & set(seen)):
                if (got := eeprom.read([t for t in txs if t["addr"] == a])):
                    claims.append(Match(got[0], got[1], got[2] | {"address": a, "pack": p["_file"]}, got[3]))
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
    # (a check tells whose rules it follows, not which part: one that gave its identity, then the one that has all that
    # is asked)
    def tells(m: Match) -> tuple[bool, float]:
        return m.evidence["identity_hits"] > 0, _fit(m) or 0.0
    checked = [m for m in claims if m.level == "identified" and {"crc_passed", "identity_hits"} <= m.evidence.keys()]
    best = {}
    for m in checked:
        a = m.evidence["address"]
        best[a] = max(best.get(a, (False, 0.0)), tells(m))
    claims = [m for m in claims if m not in checked or tells(m) == best[m.evidence["address"]]]
    # (a part told surely: no other whose use fits as well)
    sure = {m.evidence["address"] for m in claims if m.level == "identified"}
    out = _merge_indistinguishable([m for m in claims if m.level == "identified" or m.evidence["address"] not in sure])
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

# (read by the Rust core alone: max7219.rs, spiframes.rs, spichips.rs, spimore.rs, spiextra.rs, spimotor.rs)
SPI_FRAMED = ("max7219", "led_strip", "touch", "spi_ports", "digits_keys", "nfc_spi", "motor_driver", "rtd",
              "ethernet_banks", "game_pad", "clock_3wire", "spi_memory", "adc_ranges", "dac", "adjustable", "angle",
              "wave_generator", "thermocouple", "adc_registers", "adc_inputs", "clock_spi", "sound_decoder",
              "synthesizer", "avr_programming", "adjustable_registers", "sine_generator", "led_driver", "video_text",
              "uwb", "can_fd", "adc_frames", "adc_body", "battery_cells", "stepper_commands",
              "gate_driver", "adc_status")


def match_spi(lines: dict, spans: list, packs: PackSet) -> list[Match]:
    """lines: {pin: [each transfer's bytes]} of one SPI bus, spans: where each transfer is (its start and end). The
    parts whose packs fit what is sent (spiparts.py)."""
    out = []
    for p in packs.bus("spi"):
        if p["device"].get("kind") in ("display", *SPI_FRAMED):
            continue
        if (got := spiparts.read(p, lines, spans)) is not None:
            level, ev, msgs = got
            out.append(Match(p["device"]["name"], level, ev, msgs, {"mosi": ev.get("command_pin")}))
    # (what the only line answers are no commands)
    if len(lines) == 1:
        from .._engines import _named_direction
        out = [m for m in out if _named_direction(m.evidence.get("command_pin") or "") != "miso"]
    # (commands come on one line: none told by a single answer, or by commands that may be anything, on the line that is
    # still while the other sends; nor by those on another line than a part told surely)
    if len(lines) == 2:
        from .._engines import sender
        names = list(lines)
        way = sender([({n: b.hex() for n, b in zip(names, both)}, False) for both in zip(*lines.values())], names)
        out = [m for m in out if way in (None, m.evidence.get("command_pin", way)) or not (
            m.evidence.get("identity_hits") == 1 or m.level != "identified" and "unknown_commands" in m.evidence)]
    known = {m.evidence.get("command_pin") for m in out if m.level == "identified"} - {None}
    out = [m for m in out if m.level == "identified" or not known or m.evidence.get("command_pin") in {None, *known}]
    # (a part told surely, or by all that it is sent: no other whose commands fit as well)
    first = [m for m in out if m.level == "identified" or "readings" in m.evidence]
    sure = {m.evidence.get("command_pin") for m in first}
    out = [m for m in out if any(m is x for x in first) or m.evidence["command_pin"] not in sure]
    # (of tables of commands that fit, those that know the most of what is sent)
    least: dict = {}
    for m in out:
        if (n := m.evidence.get("unknown_commands")) is not None:
            least[m.evidence.get("command_pin")] = min(n, least.get(m.evidence.get("command_pin"), n))
    return [m for m in out if m.level == "identified" or "unknown_commands" not in m.evidence
            or m.evidence["unknown_commands"] == least[m.evidence.get("command_pin")]]


def displays(layers: dict, params: dict, packs: PackSet) -> list[Match]:
    """A display on an SPI bus, by what it is told (display.py), where its pack is wanted."""
    if not any(p["device"].get("kind") == "display" for p in packs.bus("spi")):
        return []
    got = display.read(layers, params)
    return [Match(*got[:2], got[2], got[3], {"mosi": got[2]["command_pin"]})] if got else []


def displays8080(layers: dict, packs: PackSet) -> list[Match]:
    """A display on eight data lines, the same (lcd8080.py)."""
    if not any(p["device"].get("kind") == "display" for p in packs.bus("spi")):
        return []
    got = lcd8080.read(layers.get("writes") or [])
    return [Match(*got[:4], {})] if got else []
