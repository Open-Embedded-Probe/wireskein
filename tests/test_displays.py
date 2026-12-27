"""Displays on SPI (_engine/display.py): a colour one of the MIPI command set, a small OLED, an e-paper; what they
are told is in words, each where its bytes are. Waveforms made here."""
import numpy as np
import pytest
import rust_upper

from wireskein import decode
from wireskein._engine import gen

CLOCK = 4e6
# (each: its commands' byte, what it takes)
ILI9341 = [(0x01, b""), (0xCB, b"\x39\x2c\x00\x34\x02"), (0xCF, b"\x00\xc1\x30"), (0xC0, b"\x23"), (0x36, b"\x48"),
           (0x3A, b"\x55"), (0xB1, b"\x00\x18"), (0x11, b""), (0x29, b"")]
OLED = bytes([0xAE, 0xD5, 0x80, 0xA8, 0x3F, 0xD3, 0x00, 0x40, 0x8D, 0x14, 0x20, 0x00, 0xA1, 0xC8, 0xDA, 0x12, 0x81,
              0xCF, 0xA4, 0xA6, 0xAF])
EPAPER = [(0x12, b""), (0x01, b"\xf9\x00\x00"), (0x11, b"\x03"), (0x44, b"\x00\x0f"), (0x45, b"\x00\x00\xf9\x00"),
          (0x3C, b"\x05"), (0x18, b"\x80"), (0x4E, b"\x00"), (0x4F, b"\x00\x00"), (0x24, bytes(range(200))),
          (0x22, b"\xf7"), (0x20, b"")]


def window(x0, y0, x1, y1, pixels):
    def pair(a, b):
        return a.to_bytes(2, "big") + b.to_bytes(2, "big")
    return [(0x2A, pair(x0, x1)), (0x2B, pair(y0, y1)), (0x2C, pixels)]


def lines(parts, one_select=False, rest=20e-6):
    """The waves of `parts`, each a list of (whether data, bytes) under one select; `one_select`: all of them."""
    w = {"SCK": gen.Wave(0), "SDA": gen.Wave(0), "CS": gen.Wave(1), "DC": gen.Wave(1)}
    t, h = 1e-3, 0.5 / CLOCK
    if one_select:
        w["CS"].set(t - 1e-6, 0)
    for part in parts:
        if not one_select:
            w["CS"].set(t, 0)
        t += 1e-6
        for data, sent in part:
            w["DC"].set(t, int(data))
            t += 0.5e-6
            for b in sent:
                for k in range(7, -1, -1):
                    w["SDA"].set(t, b >> k & 1)
                    w["SCK"].set(t + h, 1)
                    w["SCK"].set(t + 2 * h, 0)
                    t += 2 * h
                t += 0.3e-6
        t += 1e-6
        if not one_select:
            w["CS"].set(t, 1)
        t += rest
    if one_select:
        w["CS"].set(t, 1)
    return w, t


def split(commands):
    return [[(False, bytes([c])), *([(True, a)] if a else [])] for c, a in commands]


def read(waves, t):
    cap = gen.quantize(waves, 24e6, t + 1e-3, np.random.default_rng(1))
    claims = decode.export(decode.analyze(cap), cap, "all")["claims"]
    rust_upper.same(cap, claims)
    (c,) = [c for c in claims if c["protocol"] == "spi"]
    return c


def said(c):
    (d,) = c["layers"]["devices"]
    return d, [m["text"] for m in d["messages"]]


PIXELS = np.random.default_rng(4).integers(0, 256, 8 * 4 * 2, dtype=np.uint8).tobytes()


@pytest.mark.parametrize("one_select, rest", [(False, 20e-6), (False, 5e-6), (True, 5e-6)])
def test_a_colour_display(one_select, rest):
    c = read(*lines(split(ILI9341 + window(16, 300, 23, 303, PIXELS)), one_select, rest))
    assert c["verdict"] == "confirmed"
    d, texts = said(c)
    assert (d["device"], d["level"]) == ("ILI9341", "identified")
    assert texts == ["reset", "setting 0xcb: 0x39 0x2c 0x00 0x34 0x02", "setting 0xcf: 0x00 0xc1 0x30",
                     "setting 0xc0: 0x23", "orientation: right to left, BGR", "colours of 16 bits",
                     "setting 0xb1: 0x00 0x18", "wakes up", "display on", "columns 16 to 23", "rows 300 to 303",
                     "8 x 4 pixels"]
    assert (c["roles"]["mosi"], c["roles"]["dc"]) == ("SDA", "DC")
    # each where its own bytes are, none over another
    ms = d["messages"]
    assert all(a["s"] < a["e"] < b["s"] for a, b in zip(ms, ms[1:]))
    byte = 8 / CLOCK * 24e6
    assert abs(ms[0]["e"] - ms[0]["s"] - byte * 7 / 8) < 3


@pytest.mark.parametrize("together", [False, True])
def test_a_small_oled(together):
    """Its commands by themselves and its pixels; or a page's place and its pixels under one select (u8g2)."""
    rng = np.random.default_rng(5)
    parts = [[(False, OLED)]]
    for page in range(8):
        place, dots = bytes([0xB0 + page, 0x10, 0x00]), rng.integers(0, 256, 32, dtype=np.uint8).tobytes()
        parts += [[(False, place), (True, dots)]] if together else [[(False, place)], [(True, dots)]]
    c = read(*lines(parts))
    d, texts = said(c)
    assert (d["device"], d["level"]) == ("SSD1306", "identified")
    assert texts[:4] == ["display off", "clock 0x80", "64 rows", "moved up 0 rows"]
    assert texts[-4:] == ["page 7", "column high 0", "column low 0", "pixels, 32 bytes"]
    assert (c["roles"]["mosi"], c["roles"]["dc"]) == ("SDA", "DC")


def test_an_e_paper():
    d, texts = said(read(*lines(split(EPAPER))))
    assert (d["device"], d["level"]) == ("SSD1680", "identified")
    assert texts == ["reset", "250 rows", "order drawn 0x03", "columns 0 to 127", "rows 0 to 249", "border 0x05",
                     "temperature sensor 0x80", "column 0", "row 0", "black and white pixels, 200 bytes",
                     "refresh steps 0xf7", "refresh"]


def test_no_display_where_another_part_is():
    """A flash read, its answers FF where nothing is written: no display, and no line of its is a D/C."""
    rng = np.random.default_rng(6)
    clk, mosi, miso, cs = gen.Wave(0), gen.Wave(0), gen.Wave(1), gen.Wave(1)
    frames = []
    for _ in range(12):
        at = rng.integers(0, 256, 3, dtype=np.uint8).tobytes()
        frames.append((b"\x03" + at + bytes(8), b"\0" * 4 + (b"\xff" * 8 if rng.random() < 0.5 else at + bytes(5))))
    t = gen.spi(clk, mosi, miso, cs, 1e-3, frames, 1e6, 0)
    c = read({"SCK": clk, "MOSI": mosi, "MISO": miso, "CS": cs}, t)
    assert "dc" not in c["roles"]
    assert not any("display" in d["device"] or d["device"].startswith("SSD") for d in c["layers"].get("devices", []))


@pytest.mark.parametrize("which", ["colour", "oled", "e-paper"])
def test_a_display_with_no_select(which):
    """A module whose select is tied low: its command line is no select, and all of it is one bus."""
    rng = np.random.default_rng(5)
    parts, name = {
        "colour": (split(ILI9341 + window(16, 300, 23, 303, PIXELS)), "ILI9341"),
        "oled": ([[(False, OLED)]] + [[(False, bytes([0xB0 + p, 0x10, 0])),
                                       (True, rng.integers(0, 256, 32, dtype=np.uint8).tobytes())] for p in range(8)],
                 "SSD1306"),
        "e-paper": (split(EPAPER), "SSD1680")}[which]
    waves, t = lines(parts)
    del waves["CS"]
    c = read(waves, t)
    assert c["roles"] == {"clk": "SCK", "mosi": "SDA", "dc": "DC"}
    assert (said(c)[0]["device"], said(c)[0]["level"]) == (name, "identified")


def test_a_display_on_three_wires():
    """Nine bits a word, the first telling a command from data."""
    w = {"SCK": gen.Wave(0), "SDA": gen.Wave(0), "CS": gen.Wave(1)}
    t, h = 1e-3, 0.5 / CLOCK
    for c, args in ILI9341 + window(0, 0, 7, 3, PIXELS):
        w["CS"].set(t, 0)
        t += 5e-7
        for v in [c] + [0x100 | x for x in args]:
            for k in range(8, -1, -1):
                w["SDA"].set(t, v >> k & 1)
                w["SCK"].set(t + h, 1)
                w["SCK"].set(t + 2 * h, 0)
                t += 2 * h
        w["CS"].set(t + 5e-7, 1)
        t += 2e-5
    d, texts = said(read(w, t))
    assert (d["device"], d["level"], texts[-1]) == ("ILI9341", "identified", "8 x 4 pixels")


PHONE = bytes([0x21, 0xBF, 0x04, 0x14, 0x20, 0x0C, 0x80, 0x40])
MODULE = bytes([0xE2, 0xA2, 0xA0, 0xC8, 0x40, 0x2F, 0x26, 0x81, 0x1C, 0xA4, 0xA6, 0xAF, 0xB3, 0x10, 0x00])
SMALL = [("PCD8544", [[(False, PHONE)], [(True, bytes(504))]],
          ["wakes up, settings", "contrast 63", "temperature curve 0", "bias 4", "wakes up, drawing",
           "shows what is drawn", "column 0", "page 0", "pixels, 504 bytes"]),
         ("ST7565 / UC1701", [[(False, MODULE)], [(True, bytes(range(128)))]],
          ["reset", "bias 1/9", "left to right", "bottom to top", "starts at row 0", "power: booster, regulator, follower",
           "voltage ratio 6", "contrast 28", "shows what is drawn", "not inverted", "display on", "page 3",
           "column high 0", "column low 0", "pixels, 128 bytes"]),
         ("SSD1351", split([(0xFD, b"\x12"), (0xAE, b""), (0xB3, b"\xf1"), (0xCA, b"\x7f"), (0xA2, b"\x00"),
                            (0xC1, b"\xc8\x80\xc8"), (0xA6, b""), (0xAF, b""), (0x15, b"\x08\x0f"),
                            (0x75, b"\x00\x03"), (0x5C, PIXELS)]),
          ["lock 0x12", "display off", "clock 0xf1", "128 rows", "moved up 0 rows", "contrast 0xc8 0x80 0xc8",
           "not inverted", "display on", "columns 8 to 15", "rows 0 to 3", "8 x 4 pixels"]),
         ("UC8151", split([(0x01, b"\x03\x00\x2b\x2b"), (0x04, b""), (0x00, b"\xbf"), (0x61, b"\x80\x01\x28"),
                           (0x50, b"\x97"), (0x10, bytes(200)), (0x13, bytes(range(200))), (0x12, b""), (0x02, b"")]),
          ["voltages 0x03 0x00 0x2b 0x2b", "power on", "panel 0xbf", "128 x 296 pixels", "border and data interval 0x97",
           "black or old pixels, 200 bytes", "red or new pixels, 200 bytes", "refresh", "power off"])]


@pytest.mark.parametrize("name, parts, want", SMALL, ids=[x[0] for x in SMALL])
def test_the_other_displays(name, parts, want):
    d, texts = said(read(*lines(parts)))
    assert (d["device"], d["level"], texts) == (name, "identified", want)


def test_small_numbers_are_no_display():
    """Any of them is a column's place on a small OLED: that alone names none."""
    r = np.random.default_rng(3)
    parts = [[(False, bytes([int(r.integers(16))])), (True, r.integers(0, 16, 4, dtype=np.uint8).tobytes())]
             for _ in range(20)]
    assert "devices" not in read(*lines(parts))["layers"]
