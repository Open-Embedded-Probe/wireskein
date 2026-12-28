# Device definitions

[日本語](README.ja.md)

A definition lives at `<protocol>/<maker or category>/<model>.toml` (e.g. `i2c/sensirion/sht30.toml`, `spi/flash/spi_nor.toml`).

The chips' knowledge is kept in EmbedBenchDeviceData (`knowledge/<chip>.yaml`, the addresses in `chips/<chip>.yaml`); the I²C definitions here are generated from it by wireskein's `tools/knowledge_decl.py` (each names the DeviceData commit in its first line). Correct the knowledge and generate again rather than edit a generated file: `uv run python tools/knowledge_decl.py --devicedata DIR` (a clone of it, or `WIRESKEIN_DEVICEDATA`); `--check` tells any drift between these files and the knowledge (`tests/test_knowledge_decl.py` runs it when `WIRESKEIN_DEVICEDATA` is set). A definition whose first line names no DeviceData commit is hand-written, from the part's data sheet (`spi/flash/spi_nor.toml`, `i2c/bosch/bme280.toml`, ...).

- The top folder is the protocol and must equal `device.bus` in the file; a mismatch is an error when loading.
- The definitions to use are chosen by path patterns relative to this folder; a pattern starting with `!` excludes.
  - CLI: `wireskein analyze CAPTURE --depth device --devices "i2c/**" "!i2c/qst/**"`
  - Hint: `{"devices": ["i2c/sensirion/**"]}`
  - Without a pattern, all (`**`) are used.
- Each file starts with `format = "wireskein-device/1"` (a file without it is refused).
- At start only each file's `[device]` header is read. The headers are cached in `~/.cache/wireskein/device-headers.json` (under `XDG_CACHE_HOME` when set), keyed by the file's modification time. A table itself is read only when it is needed: for I²C when its address is seen, for SPI when an SPI bus is found. This keeps start-up and matching fast with thousands of definitions.
- When several definitions are identified by the same evidence (e.g. SHT30 and SHT31 share their commands and CRC), they are returned as one claim, `"SHT30 | SHT31"`.
- Definitions that only match an address, without evidence, are gathered into one candidate list per address. Those that have the registers or commands used come first; one whose identity was read and is another is left out.
- A `register_map` names its chip by `[[identify]]`: `register` and the `value` read from it, compared over the whole register (`register_bytes`). Take the part's own number, not its maker's, which other parts give too.

There are five types, and forty-seven kinds of chip read by code of their own (below). `register_map`, `command_table`, `blocks` and `reading` (both below) live in this folder; message frames (NMEA, Modbus, SCPI, ...) are in `_engine/analyzers/`. A match has one of three strengths: `identified` (an identifier value or a check such as a CRC matches), `consistent` (fits the table, nothing to check), `address_only` (no claim, only the candidate list). Why: [design decisions](../../../../docs/design.md) §3.4.

| `kind` | on | what | read by |
|---|---|---|---|
| `hd44780` | I²C | a character display behind a port expander | `_engine/lcd.py` |
| `oled` | I²C | a small OLED display | `_engine/oled.py` |
| `ads1115` | I²C | a converter whose range is set before its result | `_engine/ads1115.py` |
| `eeprom` | I²C | a memory of the 24Cxx kind, and a monitor's | `_engine/eeprom.py` |
| `switch` | I²C | a switch between channels of a bus | `_engine/i2cparts.py` |
| `ht16k33` | I²C | a driver of LED digits | `_engine/i2cparts.py` |
| `tm1637` | I²C | framed as I²C is, but with no address and each byte its lowest bit first | `_engine/tm1637.py` |
| `pn532` | I²C | an NFC reader | `i2cframes.rs` |
| `key_chip` | I²C | chips that keep keys | `i2cframes.rs` |
| `satellites` | I²C | a satellite receiver | `i2cframes.rs` |
| `onewire_bridge` | I²C | a bridge to 1-Wire | `i2cframes.rs` |
| `thermometer_modbus` | I²C | a thermometer that speaks as Modbus does (AM2320) | `i2cmore.rs` |
| `adc_settings` | I²C | converters whose answers end with their settings (MCP3421 to MCP3428) | `i2cmore.rs` |
| `adc_dac` | I²C | four inputs and an output of eight bits (PCF8591) | `i2cmore.rs` |
| `adc_commands` | I²C | eight inputs, each asked for by a command (ADS7830, ADS7828) | `i2cmore.rs` |
| `dac_four` | I²C | four outputs (MCP4728) | `i2cmore.rs` |
| `barometer` | I²C | a barometer and its calibration (MS5611, MS5607) | `i2cmore.rs` |
| `radio` | I²C | an FM radio (TEA5767) | `i2cmore.rs` |
| `radio_ring` | I²C | an FM radio whose registers go round (Si4703) | `i2cmore.rs` |
| `heat_camera` | I²C | a camera for heat (MLX90640) | `i2cmore.rs` |
| `audio_nine_bits` | I²C | audio converters with settings of nine bits (WM8960, WM8978, WM8731) | `i2cmore.rs` |
| `plain_port` | I²C | eight plain lines, with no register (PCF8574) | `i2cmore.rs` |
| `power_supply` | I²C | a power supply on PMBus | `i2csmbus.rs` |
| `monitor` | I²C | a monitor's settings (DDC/CI) | `i2csmbus.rs` |
| `motion_hub` | I²C | a motion sensor with messages of its own (BNO085) | `i2chub.rs` |
| `display` | SPI | a display: a colour one, an OLED, a one-colour liquid crystal, an e-paper | `_engine/display.py` |
| `max7219` | SPI | a driver of LED digits and matrices, alone or in a chain | `max7219.rs` |
| `led_strip` | SPI | LEDs with a clock line (APA102) | `spiframes.rs` |
| `touch` | SPI | a touch panel's controller (XPT2046) | `spiframes.rs` |
| `spi_ports` | SPI | a port expander (MCP23S17) | `spiframes.rs` |
| `digits_keys` | SPI | LED digits and keys on three wires (TM1638) | `spiframes.rs` |
| `nfc_spi` | SPI | an NFC reader (PN532) | `spiframes.rs` |
| `motor_driver` | SPI | stepper motor drivers (TMC2130, TMC5160) | `spiframes.rs` |
| `rtd` | SPI | a platinum thermometer's converter (MAX31865) | `spiframes.rs` |
| `ethernet_banks` | SPI | an Ethernet controller with banks of registers (ENC28J60) | `spiframes.rs` |
| `game_pad` | SPI | a PlayStation's controller | `spiframes.rs` |
| `clock_3wire` | SPI | a clock with memory on three wires (DS1302) | `spichips.rs` |
| `spi_memory` | SPI | an EEPROM, an FRAM or a RAM: by what is read back, its addresses are not a flash's (25LC256, 23LC1024) | `spichips.rs` |
| `adc_ranges` | SPI | a converter whose range is set with each result (ADS1118) | `spichips.rs` |
| `dac` | SPI | a converter to a voltage (MCP4921, MCP4922) | `spichips.rs` |
| `adjustable` | SPI | an adjustable resistor (MCP41010) | `spichips.rs` |
| `angle` | SPI | a magnet's angle (AS5047, AS5048) | `spichips.rs` |
| `wave_generator` | SPI | a wave made to order (AD9833) | `spichips.rs` |
| `thermocouple` | SPI | a thermocouple's converter with registers (MAX31856) | `spimore.rs` |
| `adc_registers` | SPI | a converter of 24 bits with four registers (ADS1220) | `spimore.rs` |
| `adc_inputs` | SPI | a converter of 24 bits with eight inputs (ADS1256) | `spimore.rs` |
| `clock_spi` | SPI | a clock (DS3234, DS1306) | `spimore.rs` |
| `synthesizer` | SPI | a synthesizer of radio frequencies (ADF4351) | `spimore.rs` |
| `avr_programming` | SPI | an AVR as a programmer writes it (ISP) | `spimore.rs` |
| `sound_decoder` | SPI | a decoder of sound (VS1053) | `spimore.rs` |
| `adjustable_registers` | SPI | an adjustable resistor with registers (MCP4131, MCP4251) | `spiextra.rs` |
| `sine_generator` | SPI | a sine made to order (AD9850, AD9851) | `spiextra.rs` |
| `led_driver` | SPI | a driver of twelve LEDs of 16 bits (TLC59711) | `spiextra.rs` |
| `video_text` | SPI | characters over a video picture (MAX7456) | `spiextra.rs` |
| `uwb` | SPI | an ultra-wideband radio (DW1000) | `spiextra.rs` |
| `can_fd` | SPI | a CAN FD controller (MCP2518FD) | `spiextra.rs` |
| `adc_frames` | SPI | a converter of 24 bits whose answers have a check (ADS131M04) | `spiextra.rs` |
| `adc_body` | SPI | a converter for the body's signals (ADS1299) | `spiextra.rs` |
| `battery_cells` | SPI | a monitor of a battery's cells (LTC6811) | `spiextra.rs` |
| `stepper_commands` | SPI | a stepper motor driver told by commands (L6470) | `spimotor.rs` |
| `gate_driver` | SPI | gate drivers for motors of three phases (DRV8323, DRV8301) | `spimotor.rs` |
| `adc_status` | SPI | converters that answer each transfer with their state (MCP3564) | `spimotor.rs` |

Those read by a `.rs` file are read by the Rust core alone (`crates/wireskein-core/src/`). Their definitions here hold no table: they let the part be chosen or left out.

### On SPI

A `command_table` on SPI reads each transfer by its first byte. Beside `code` and `name`, a command may have:

| key | |
|---|---|
| `mask`, `arg` | the first byte matches where `byte & mask == code`; its other bits are given under the name in `arg` (`register`) |
| `names` | the list of tables (`[[register]]`, `[[strobe]]`, ...; each `address` and `name`) that names those bits; a number not in it is no command. A table's `bytes` is how many bytes it comes with |
| `address_bytes`, `dummy_bytes`, `address_names` | an address after the first byte, bytes with nothing in them, the list that names the addresses |
| `length`, `most`, `response` | the transfer's bytes, the most it has, the bytes answered |
| `answers` | `true`: what it carries is the answer's, not what is sent |
| `says` | the words shown in place of its name (`"erase 4 KB at"`) |
| `bits` | a status byte's bits in words (`{ 0x01 = "busy" }`) |
| `own` | `true` (of a named register too): no other part has it. Where a table marks any, one of them must be seen |

A definition may name its chip by `[[identify_read]]` (`byte`: the first byte of the read, `values`: the answer's byte at `at`, 1 by default), or by a command with `identify = "jedec"` or `"sfdp"`. A table taking more than a quarter of the first byte's values is identified only by such a read, never "consistent" (any SPI traffic fits it).

A `register_map` on SPI is identified by `[[identify]]` alone, as on I²C. In `[device]`, how its first byte is made:

| key | |
|---|---|
| `read_bit` | the bit set in a reading, `0x80` by default |
| `write_bit` | in its place, where the bit is set in a writing (an SX1276) |
| `burst_bit` | the bit that says that more bytes come (an ADXL345's `0x40`) |
| `shift` | how far up the register's number stands (an MFRC522's 1) |
| `high` | bits of every register's number that the first byte leaves out (a BME280's `0x80`) |
| `page_register`, `page_bit` | once this register is written with this bit set, `high` is left out: the other half of the registers (a BME680's `0x73`, `0x10`) |
| `skip` | bytes before the answer (a BMP388's 1) |

`blocks` is a part of several blocks of registers and memory, a header before the bytes saying which (a W5500). In `[device]`: `header` (its bytes), and in bits of it, 0 the last one sent, `address` and `block` (`[highest, lowest]`), `write_bit` (set in a writing) and `clear` (the bits never set, in hex).

| key of `[[block]]` | |
|---|---|
| `number`, `every`, `count` | the block's number; the same block again for every `every` numbers, `count` of them |
| `arg` | what the repeated ones are (`"socket"`): the message has its number under this name |
| `registers` | the list of tables with its registers (`[[common]]`: `address`, `name`, `bytes`, and `show`: `"ip"`, `"mac"` or `"number"`, or `names`, the words of its values) |
| `says` | in place of `registers`: memory, and what it is called |

`[[identify]]` has `of` (the list), `address` and `value`. The part is `identified` by it; `consistent` where every transfer fits and three different registers or more begin one.

A `reading` is a part with no commands: every transfer is one reading, of one length (a thermocouple's converter, an analog to digital converter). In `[device]`, all of them in bits of the whole transfer, 0 the last one sent:

| key | |
|---|---|
| `length` | the transfer's bytes, 8 at most |
| `clear` | the bits of the answer that are never set, in hex |
| `together` | `[bit, "mask"]`: a bit set where any of the others is, and only there (a fault bit) |
| `sent_mask`, `sent` | the bits of what is sent that are the same for every reading, and what they are, in hex. Without them nothing is sent: a line at rest, or none |
| `arg` | `{ name = "channel", bits = [14, 12] }`: what is asked for, highest bit first |

`[[value]]` has `name`, `bits`, `signed`, `scale`, `digits` and `unit`; `[[fault]]` a `bit` and its `text`, shown in place of the values. The part is `consistent` where three readings or more fit, and the bits that had to be so are sixteen or more: those of `sent_mask` once, those of `clear` and `together` for each different answer.

A `register_map` on I²C may have more than addresses and names. A part with no identity is told, as `consistent`, by the bits that must be so in its registers: sixteen or more over the different values seen, and nothing asked that is not in the table.

| key | |
|---|---|
| `[[register]]` `bytes` | how long it is (`register_bytes` by default; 0: any length) |
| `[[register]]` `clear` | its bits that are never set, in hex. One that is set: another part |
| `[[register]]` `usual` | the settings that nearly every program gives it, in hex (an INA219's `399f`); its number counts as eight more bits |
| `[[register]]` `count`, `every` | the same register again, `every` numbers further, `count` of them (a PCA9685's sixteen) |
| `[[identify]]` `bytes` | the identity's own length. Several values for one register: any of them |
| `[device]` `stays` | `true`: read again without its number, it is the same register (an LM75) |
| `[device]` `pec` | `true`: a word has SMBus's check after it (an MLX90614); two that are right name the part |

`like = "i2c/bosch/bme280.toml"` takes the tables (`identify`, `register`, `value`) of one of WireSkein's own definitions: a part that speaks I²C and SPI has them once.

What an I²C part answers may be given in its unit with `[[value]]`: `of` (the command codes, or the registers, it is in), `at` (its first byte in the answer, a CRC's bytes counted; 0 by default), `type` (`u8`, `s8`, `u16`, `s16`, `u16le`, `s16le`, and `u20`, `u20low`: twenty bits at the top or at the bottom of three bytes, `u24le`, and `s13`: the lowest thirteen bits of two bytes, signed; `u16` by default), then `raw * scale / per + offset` in `unit`, written with `digits` after the point (`u13hi`: the highest thirteen bits of two bytes; `s24`: three bytes, signed; `u7`: the lowest seven bits of a byte; `f32crc`: a float in two words with a check after each). `written = true` reads what is written to the register too. It is put in the message's `values` and `text` (`read measurement: CO2 612 ppm, temperature 21.40 °C, ...`), but not where the answer's CRC fails. A register's value is found inside a longer read too; `register_bytes = 2` in `[device]` says that each register is two bytes. Give only what the bytes alone tell: a value that needs a range or a calibration set elsewhere is left as bytes.

A clock's time is read with `[clock]`: `first` (the register it begins at) and `order` (`second`, `minute`, `hour`, `weekday`, `day`, `month`, `year`, as they follow), each in binary coded decimal. An access that ends with all of them says `read the time: 2026-12-27 15:31:05` and has `time`; the part is `consistent` where every one of them is a time. `stopped` (`[[register, bits], ...]`) names the bits that say the clock had stopped since it was set, for want of a battery, say: what reads one of them set has `stopped: true`.

A part that measures nothing until it is told to has `[asleep]`: the `register` that wakes it, asleep while its `bits` are `value`, and the `first` and `last` register of its measurements. Six bytes or more read there, all 0, before it is woken have `asleep: true`.

In a `command_table` with a `crc`, a command's own bytes are taken to be words with their checks, so `args` says how many bytes follow a command where they are not (`args = 2` for an AHT20's `AC 33 00`). `mask` is for a command whose other bits are what it is told (a BH1750's measuring time). `again = true` is for a command after which the part measures on, each read one more answer with no command before it (a BH1750).
