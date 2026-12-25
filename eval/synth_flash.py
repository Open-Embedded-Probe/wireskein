"""A serial flash read and written over two and four data lines (dual and quad SPI), for eval/synth.py's `spiflash`:
the commands of the JEDEC-style parts (their datasheets' tables), phase by phase - the command on IO0, the address and
the mode bits on one, two or four lines, dummy clocks, the data on its own number of lines."""

from __future__ import annotations

import numpy as np

# what the capture holds, in turn: reads with the data alone on more lines; address and data both; the start of a boot
# (identity, status, then fast reads); an MCU running from the flash (continuous reads: the command sent once); a page
# programmed; and a bus that is no flash, its register numbers a flash's multi-line commands (an IMU's 0xBB: read 0x3B)
KINDS = ("output", "io", "boot", "xip", "program", "clash")

# code: (lines of the address, of the data; address bytes, mode clocks, dummy clocks)
READS = {0x3B: (1, 2, 3, 0, 8), 0xBB: (2, 2, 3, 4, 0), 0x6B: (1, 4, 3, 0, 8), 0xEB: (4, 4, 3, 2, 4),
         0x3C: (1, 2, 4, 0, 8), 0xBC: (2, 2, 4, 4, 0), 0x6C: (1, 4, 4, 0, 8), 0xEC: (4, 4, 4, 2, 4)}
CLASH = (0xBB, 0x3B, 0xEB, 0x6B, 0x32)
IDENT = (b"\xef\x40\x18", b"\xc2\x20\x17", b"\xc8\x40\x16", b"\x9d\x60\x18")


def content(r: np.random.Generator, n: int) -> bytes:
    """What lies in a flash: code (any bytes), text, a table of small numbers, erased bytes, as they come."""
    out = b""
    while len(out) < n:
        k = int(r.integers(4, 33))
        kind = r.random()
        if kind < 0.55:
            out += bytes(r.integers(0, 256, k, dtype=np.uint8))
        elif kind < 0.75:
            out += bytes(r.integers(0x20, 0x7F, k, dtype=np.uint8))
        elif kind < 0.9:
            out += b"".join(int(x).to_bytes(2, "little") for x in r.integers(0, 600, k // 2 + 1))
        else:
            out += b"\xff" * k
    return out[:n] if len(set(out[:n])) > 2 or n < 4 else content(r, n)     # (lines that never move show nothing)


def phases_of(code: int | None, width_a: int, width_d: int, addr: bytes, mode: bytes, dummy: int, data: bytes,
              back: bool) -> list:
    """One selection as (width, first line, bytes) and ("dummy", clocks): `back`: the part answers (one line of data
    is IO1 then, IO0 where the host sends it)."""
    out = [] if code is None else [(1, 0, bytes([code]))]
    if addr:
        out.append((width_a, 0, addr))
    if mode:
        out.append((width_a, 0, mode))
    if dummy:
        out.append(("dummy", dummy))
    if data:
        out.append((width_d, 1 if back and width_d == 1 else 0, data))
    return out


def clocks(phases: list) -> list[list]:
    """Each clock's level on IO0..IO3 (None: driven by nobody)."""
    out = []
    for p in phases:
        if p[0] == "dummy":
            out += [[None] * 4 for _ in range(p[1])]
            continue
        w, first, data = p
        bits = np.unpackbits(np.frombuffer(data, np.uint8))
        for k in range(0, len(bits), w):
            v = [None] * 4
            for j in range(w):                       # (the highest bit on the highest line)
                v[first + w - 1 - j] = int(bits[k + j])
            out.append(v)
    return out


def drive(clk, io, cs, t: float, window: list[list], freq: float, mode: int, rest: list) -> float:
    """One selection's clocks on the lines, mode 0 or 3: set after the falling edge, sampled on the rising one. `rest`:
    each line's level where nobody drives it (None: it stays as it was)."""
    h = 0.5 / freq
    cs.set(t, 0)
    t += h
    if mode == 3:
        clk.set(t, 0)
    for k, c in enumerate(window):
        for w, v, idle in zip(io, c, rest):
            if v is None:
                v = idle
            if v is not None:
                w.set(t + 0.05 * h, v)
        clk.set(t + h, 1)
        t += 2 * h
        if mode == 0 or k + 1 < len(window):
            clk.set(t, 0)
    t += h
    cs.set(t, 1)
    for w, idle in zip(io, rest):                     # (let go by whoever drove them)
        if idle is not None:
            w.set(t + 0.1 * h, idle)
    return t


def add(b, idx: int, kind: str) -> None:
    """A flash's bus put into the scenario `b` (eval/synth.py's Builder), with its truth: `expect.flash`, one entry a
    selection: [command (None: a continuous read's, sent no more), "1-4-4", address, data]."""
    r = b.rng
    freq = float(r.choice([1e6, 4e6, 10e6, 20e6, 40e6])) * (1 + r.uniform(-0.02, 0.02))
    mode = int(r.choice([0, 0, 3]))
    pull = [None if r.random() < 0.5 else int(r.integers(0, 2)) for _ in range(2)] + [1 if r.random() < 0.8 else None] * 2
    names = [f"flash{idx}_{x}" for x in ("clk", "cs", "io0", "io1", "io2", "io3")]
    first = [int(r.integers(0, 2)) if p is None else p for p in pull]
    clk, cs = b.wave(names[0], mode >> 1), b.wave(names[1], 1)
    io = [b.wave(n, v) for n, v in zip(names[2:], first)]
    gap = r.uniform(3, 40) / freq
    t = r.uniform(5, 40) / freq
    if kind == "clash":                                # a register's burst read: MOSI still after the command, MISO alone
        code = int(CLASH[int(r.integers(len(CLASH)))])
        n, k = int(r.choice([1, 2, 4, 8])), int(r.choice([2, 6, 12, 14, 20]))
        both = r.random() < 0.3                        # (or data both ways)
        frames = []
        for _ in range(n):
            tx = bytes([code]) + (bytes(r.integers(0, 256, k, dtype=np.uint8)) if both else bytes(k))
            rx = b"\0" + bytes(r.integers(0, 256, k, dtype=np.uint8))
            frames.append((tx, rx))
            c = [[x, y, None, None] for x, y in zip(np.unpackbits(np.frombuffer(tx, np.uint8)).tolist(),
                                                    np.unpackbits(np.frombuffer(rx, np.uint8)).tolist())]
            t = drive(clk, io, cs, t, c, freq, mode, [None] * 4) + gap
        b.buses.append({"protocol": "spi", "roles": dict(zip(("clk", "cs", "mosi", "miso"), names)),
                        "params": {"clock_hz": freq, "mode": mode, "bit_order": "msb"},
                        "expect": {"mosi": [f[0].hex() for f in frames], "miso": [f[1].hex() for f in frames]},
                        "shape": f"{kind} {code:02x} x{n}"})
    else:
        wide = kind == "boot" or r.random() < 0.75
        four = r.random() < 0.15                       # a part over 16 MB: four address bytes
        size = 1 << (int(r.choice([25, 26])) if four else int(r.choice([20, 21, 22, 23, 24])))
        n = int(r.choice([1, 1, 2, 3, 6, 12]))
        line = int(r.choice([4, 8, 16, 32]))            # what one read fetches: a cache's line
        at = int(r.integers(0, size // line)) * line
        seen = []                                      # [code, lines, address, data] and the phases of each

        def read(code: int | None, like: int, on: bytes) -> None:
            nonlocal at
            wa, wd, na, nm, nd = READS[like]
            addr = at.to_bytes(na, "big")
            data = content(r, line)
            m = b"" if not nm else on
            seen.append(([None if code is None else f"{code:02x}", f"{0 if code is None else 1}-{wa}-{wd}", addr.hex(),
                          data.hex()], phases_of(code, wa, wd, addr, m, nd, data, True)))
            at = at + line if r.random() < 0.7 and at + 2 * line <= size else int(r.integers(0, size // line)) * line

        def one(code: int, sent: bytes = b"", back: bytes = b"", addr: bytes = b"", dummy: int = 0) -> None:
            seen.append(([f"{code:02x}", "1-1-1" if addr else "1-0-1" if sent or back else "1-0-0", addr.hex() or None,
                          (sent or back).hex()], phases_of(code, 1, 1, addr, b"", dummy, sent or back, bool(back))))

        out, both = {(True, False): (0x6B, 0xEB), (True, True): (0x6C, 0xEC),
                     (False, False): (0x3B, 0xBB), (False, True): (0x3C, 0xBC)}[wide, four]
        off = b"\xff" if r.random() < 0.5 else b"\0"
        if kind == "output":
            for _ in range(n):
                read(out, out, b"")
        elif kind == "io":
            for _ in range(n):
                read(both, both, off)
        elif kind == "xip":                            # (mode bits 5 and 4 = 10: the next read comes without a command)
            for k in range(n + 1):
                read(both if k == 0 else None, both, b"\xa0")
        elif kind == "boot":
            one(0x9F, back=IDENT[int(r.integers(len(IDENT)))])
            if r.random() < 0.5:
                one(0x5A, back=b"SFDP\x06\x01\x01\xff", addr=bytes(3), dummy=8)
            one(0x05, back=b"\0")
            one(0x35, back=b"\x02")
            for _ in range(n):
                code = both if r.random() < 0.7 else out
                read(code, code, off)
        else:                                          # program
            page = at & ~0xFF
            na = 4 if four else 3
            for k in range(min(n, 3)):
                data = content(r, int(r.choice([16, 32, 64])))
                addr = (page + 256 * k).to_bytes(na, "big")
                one(0x06)
                code = 0x34 if four else 0x32
                seen.append(([f"{code:02x}", "1-1-4", addr.hex(), data.hex()], phases_of(code, 1, 4, addr, b"", 0, data, False)))
                for s in range(int(r.integers(1, 4)), -1, -1):
                    one(0x05, back=bytes([0x03 if s else 0]))
            if r.random() < 0.5:
                at = page
                code = 0x6C if four else 0x6B
                read(code, code, b"")
            wide = True
        for _, ph in seen:
            t = drive(clk, io, cs, t, clocks(ph), freq, mode, pull) + gap
        k = 4 if wide else 2
        b.buses.append({"protocol": "spi", "roles": dict(zip(("clk", "cs", "data0", "data1", "data2", "data3")[:2 + k], names)),
                        "params": {"clock_hz": freq, "mode": mode, "bit_order": "msb"},
                        "expect": {"flash": [x for x, _ in seen]}, "shape": f"{kind} x{len(seen)}"})
    b.fastest = max(b.fastest, freq)
    b.t_end = max(b.t_end, t)
