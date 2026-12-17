"""The app's icon, drawn here (no image tool needed): three logic traces on a dark rounded square. Writes
wireskein-{32,64,128,256,512}.png and wireskein.ico (the 256 one as PNG inside) beside this file.

    python3 packaging/icons/make_icons.py
"""

import struct
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
SS = 4  # samples per pixel along each axis (anti-aliasing)
BG = (0x1B, 0x23, 0x2E)
TRACES = [
    # colour, the levels' times (0..1) where the trace flips, starting low
    ((0x4C, 0xC9, 0xF0), [0.18, 0.34, 0.50, 0.66, 0.82]),
    ((0xF9, 0xC7, 0x4F), [0.26, 0.42, 0.74]),
    ((0x90, 0xBE, 0x6D), [0.14, 0.30, 0.58, 0.90]),
]


def draw(size: int) -> bytes:
    """RGBA rows of the icon at `size` x `size`."""
    n = size * SS
    # per sample: 0 nothing, 1 background, 2.. a trace
    grid = [bytearray(n) for _ in range(n)]
    r = int(n * 0.18)  # corner radius
    m = int(n * 0.04)  # margin
    for y in range(m, n - m):
        row = grid[y]
        for x in range(m, n - m):
            cx = min(max(x, m + r), n - m - 1 - r)
            cy = min(max(y, m + r), n - m - 1 - r)
            if (x - cx) ** 2 + (y - cy) ** 2 <= r * r:
                row[x] = 1
    w = max(SS, int(n * 0.045))  # stroke
    left, right = int(n * 0.16), int(n * 0.84)
    lane = (n - 2 * int(n * 0.2)) / len(TRACES)
    for k, (_, flips) in enumerate(TRACES):
        top = int(n * 0.2 + lane * k + lane * 0.18)
        bottom = int(n * 0.2 + lane * (k + 1) - lane * 0.18)

        def rect(x0, y0, x1, y1, v=k + 2):
            for y in range(max(0, y0), min(n, y1)):
                grid[y][max(0, x0):min(n, x1)] = bytes([v]) * (min(n, x1) - max(0, x0))

        xs = [left] + [int(left + (right - left) * f) for f in flips] + [right]
        high = False
        for i in range(len(xs) - 1):
            y = top if high else bottom
            rect(xs[i] - w // 2, y - w // 2, xs[i + 1] + w // 2, y + w // 2)
            if i + 1 < len(xs) - 1:
                rect(xs[i + 1] - w // 2, top - w // 2, xs[i + 1] + w // 2, bottom + w // 2)
            high = not high
    colours = [None, BG] + [c for c, _ in TRACES]
    out = bytearray()
    for py in range(size):
        out.append(0)  # PNG filter: none
        for px in range(size):
            acc = [0, 0, 0, 0]
            for sy in range(SS):
                row = grid[py * SS + sy]
                for sx in range(SS):
                    v = row[px * SS + sx]
                    if v:
                        c = colours[v]
                        acc[0] += c[0]
                        acc[1] += c[1]
                        acc[2] += c[2]
                        acc[3] += 255
            a = acc[3] // (SS * SS)
            if acc[3]:
                k = acc[3] // 255
                out += bytes([acc[0] // k, acc[1] // k, acc[2] // k, a])
            else:
                out += b"\0\0\0\0"
    return bytes(out)


def png(size: int, rows: bytes) -> bytes:
    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))

    ihdr = struct.pack(">IIBBBBB", size, size, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", ihdr) + chunk(b"IDAT", zlib.compress(rows, 9)) + chunk(b"IEND", b"")


def ico(png256: bytes) -> bytes:
    """An .ico holding one 256 x 256 PNG (Windows Vista and later read it)."""
    header = struct.pack("<HHH", 0, 1, 1)
    entry = struct.pack("<BBBBHHII", 0, 0, 0, 0, 1, 32, len(png256), 6 + 16)
    return header + entry + png256


def main():
    big = {}
    for size in (32, 64, 128, 256, 512):
        data = png(size, draw(size))
        (HERE / f"wireskein-{size}.png").write_bytes(data)
        big[size] = data
    (HERE / "wireskein.ico").write_bytes(ico(big[256]))


if __name__ == "__main__":
    main()
