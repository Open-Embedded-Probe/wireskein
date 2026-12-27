# Device definitions

[日本語](README.ja.md)

A definition lives at `<protocol>/<maker or category>/<model>.toml` (e.g. `i2c/sensirion/sht30.toml`, `spi/flash/spi_nor.toml`).

The chips' knowledge is kept in EmbedBenchDeviceData (`knowledge/<chip>.yaml`, the addresses in `chips/<chip>.yaml`); the I²C definitions here are generated from it by wireskein's `tools/knowledge_decl.py` (each names the DeviceData commit in its first line). Correct the knowledge and generate again rather than edit a generated file: `uv run python tools/knowledge_decl.py --devicedata DIR` (a clone of it, or `WIRESKEIN_DEVICEDATA`); `--check` tells any drift between these files and the knowledge (`tests/test_knowledge_decl.py` runs it when `WIRESKEIN_DEVICEDATA` is set). `spi/flash/spi_nor.toml`, `i2c/titan/tm1637.toml` and `i2c/hitachi/hd44780.toml` are hand-written.

- The top folder is the protocol and must equal `device.bus` in the file; a mismatch is an error when loading.
- The definitions to use are chosen by path patterns relative to this folder; a pattern starting with `!` excludes.
  - CLI: `wireskein analyze CAPTURE --depth device --devices "i2c/**" "!i2c/qst/**"`
  - Hint: `{"devices": ["i2c/sensirion/**"]}`
  - Without a pattern, all (`**`) are used.
- Each file starts with `format = "wireskein-device/1"` (a file without it is refused).
- At start only each file's `[device]` header is read. The headers are cached in `~/.cache/wireskein/device-headers.json` (under `XDG_CACHE_HOME` when set), keyed by the file's modification time. A table itself is read only when it is needed: for I²C when its address is seen, for SPI when an SPI bus is found. This keeps start-up and matching fast with thousands of definitions.
- When several definitions are identified by the same evidence (e.g. SHT30 and SHT31 share their commands and CRC), they are returned as one claim, `"SHT30 | SHT31"`.
- Definitions that only match an address, without evidence, are gathered into one candidate list per address.

There are three types, and two chips read by code of their own (`kind = "hd44780"`: a character display behind an I²C port expander, `_engine/lcd.py`; `kind = "tm1637"`: framed as I²C is, but with no address and each byte its lowest bit first, `_engine/tm1637.py`; their definitions here let them be chosen or left out). `register_map` and `command_table` live in this folder; message frames (NMEA, Modbus, SCPI, ...) are in `_engine/analyzers/`. A match has one of three strengths: `identified` (an identifier value or a check such as a CRC matches), `consistent` (fits the table, nothing to check), `address_only` (no claim, only the candidate list). Why: [design decisions](../../../../docs/design.md) §3.4.

An SPI `command_table` command may take a `mask` (the first byte matches where `byte & mask == code`; its other bits are given as `arg`, e.g. `register`), and a definition may name its chip by `[[identify_read]]` (`byte`: the first byte of the read, `values`: the answer's byte at `at`, 1 by default). A table taking more than a quarter of the first byte's values is identified only by such a read, never "consistent" (any SPI traffic fits it).
