"""A test run on the demo device (no hardware) with results that fail: the run the AI guide's sizes are measured on
(docs/ai-guide.md §3.2: `verify --quiet` against the whole report, `states --section` of an I2C section).

    python examples/demo_run.py [RUN_DIR]          # RUN_DIR: demo-run by default
    wireskein verify demo-run                      # 17 results, 4 NG: exit 1
    wireskein verify demo-run --quiet              # only the NG lines and the summary line
    wireskein states demo-run --section '*eeprom*'

Four tests, each a section with a 5 ms capture of `demo:buses` (one scene: the UART banner, an I2C write and read of
an EEPROM at 0x50, a flash's JEDEC id over SPI, the `ok 42` answer): three expect what the demo sends; the fourth
expects what a broken board would send (another banner, another address, another id, a bus left held), so its four
checks fail. A test of your own has the same shape with your device's source and channels (guide-advanced §7).
"""
from __future__ import annotations

import sys

from wireskein import sources
from wireskein.runlog import Recorder, ends, i2c, only_moving, spi, starts, uart

CHANNELS = [("TX", "D0"), ("SCL", "D1"), ("SDA", "D2"), ("SCLK", "D3"),
            ("MOSI", "D4"), ("MISO", "D5"), ("CS", "D6"), ("RX", "D7")]
SOURCE = "demo:buses?lines=8"
BANNER = b"Hello, wireskein!\r\n".hex()
EEPROM = [{"addr": 0x50, "rw": "write", "bytes": [0x00]}, {"addr": 0x50, "rw": "read", "bytes": [0x12, 0x34]}]


def capture(rec: Recorder) -> None:
    """One scene of the demo (5 ms at 1 MS/s) into the run."""
    rec.capture_from(SOURCE, sources.Request(CHANNELS, rate_hz=1_000_000, samples=5_000))


def main(out: str = "demo-run") -> None:
    rec = Recorder(out, target="demo")
    with rec.section(1, "test_demo"):
        with rec.section(2, "boot", expect=[
            starts({"TX": 1, "RX": 1}),
            uart("TX", 115200, data=BANNER),
            uart("RX", 57600, data=b"ok 42\r\n".hex()),
            only_moving([name for name, _ in CHANNELS]),
            ends({"TX": 1, "RX": 1}),
        ]):
            rec.command("reset")
            capture(rec)
        with rec.section(2, "eeprom", expect=[
            i2c("SCL", "SDA", EEPROM),
            starts({"SCL": 1, "SDA": 1}),
            ends({"SCL": 1, "SDA": 1}),
            only_moving(["SCL", "SDA", "TX", "SCLK", "MOSI", "MISO", "CS", "RX"]),
        ]):
            rec.command("eeprom read 0x00 2")
            capture(rec)
        with rec.section(2, "flash", expect=[
            spi("SCLK", "MOSI", "MISO", "CS", mode=0, mosi_bytes="9f000000", miso_bytes="ffef4018"),
            starts({"CS": 1}),
            ends({"CS": 1, "SCLK": 0}),
            only_moving(["SCLK", "MOSI", "MISO", "CS", "TX", "SCL", "SDA", "RX"]),
        ]):
            rec.command("flash id")
            capture(rec)
        # what a broken board would send: each of these fails on the demo
        with rec.section(2, "expected_otherwise", expect=[
            uart("TX", 115200, data=b"Hello, world!\r\n".hex()),
            i2c("SCL", "SDA", [{"addr": 0x51, "rw": "write", "bytes": [0x00]}]),
            spi("SCLK", "MOSI", "MISO", "CS", mode=0, miso_bytes="ffc22017"),
            ends({"SDA": 0}),
        ]):
            rec.command("selftest")
            capture(rec)
    rec.close()
    print(out)


if __name__ == "__main__":
    main(*sys.argv[1:2])
