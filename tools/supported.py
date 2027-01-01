"""docs/supported.md and docs/supported.ja.md: what WireSkein reads, in one list. The parts on I2C and SPI come from their
definitions (src/wireskein/decl/devices), the words around them from here. Run after adding a protocol, a part, a
module or a meter (tests/test_supported.py says when the lists are behind): python tools/supported.py"""
from __future__ import annotations

import re
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DECL = ROOT / "src/wireskein/decl"
OUT = {"en": ROOT / "docs/supported.md", "ja": ROOT / "docs/supported.ja.md"}

# (the group, (the registry's names of a row, its name, what it is))
BUSES = [
    (("Between chips", "部品どうしの通信"), [
        ("uart", ("UART", "UART"), ("Its speed is found from its edges; 5 to 9 bits, parity, inverted lines, IrDA's pulses",
                                    "速度はエッジから求める。5〜9 ビット、パリティ、反転した線、パルスで送る IrDA も")),
        ("i2c", ("I2C", "I2C"), ("7 and 10 bit addresses, SMBus and PMBus", "7 ビットと 10 ビットのアドレス、SMBus、PMBus")),
        ("spi", ("SPI", "SPI"), ("Every mode, with or without a select; a serial flash's dual and quad commands, displays "
                                 "on three wires", "すべてのモード、CS なしも。フラッシュメモリーの dual・quad のコマンド、3 線の液晶も")),
        ("i3c", ("I3C", "I3C"), ("With I2C parts on the same bus", "同じ線に I2C の部品があるものも")),
        ("onewire", ("1-Wire", "1-Wire"), ("Thermometers such as the DS18B20", "DS18B20 などの温度計")),
        ("microwire", ("Microwire", "Microwire"), ("Serial EEPROMs, 93C46 to 93C86", "93C46〜93C86 の EEPROM")),
        ("ssi", ("SSI, BiSS C", "SSI、BiSS C"), ("Absolute encoders", "アブソリュートエンコーダー")),
        ("parallel", ("Parallel", "並列バス"), ("Eight lines or more taken together by a clock or a strobe",
                                                "クロックかストローブでまとめて取り込む 8 本以上の線")),
    ]),
    (("Debugging and programming", "デバッグと書き込み"), [
        ("swd", ("SWD", "SWD"), ("ARM", "ARM")),
        ("jtag", ("JTAG, cJTAG", "JTAG、cJTAG"), ("The chain's identities, scans", "つながったチップの ID、スキャン")),
        ("rvswd swio riscv_dm", ("RVSWD, SWIO", "RVSWD、SWIO"),
         ("WCH's CH32, up to the debug module's commands", "WCH の CH32。デバッグモジュールのコマンドまで")),
        ("swim", ("SWIM", "SWIM"), ("STM8", "STM8")),
    ]),
    (("Vehicles, buildings and industry", "車、建物、産業機器"), [
        ("can", ("CAN, CAN FD", "CAN、CAN FD"), ("A car's diagnostics (OBD-II) on it", "その上の車の診断（OBD-II）も")),
        ("lin", ("LIN", "LIN"), ("Windows, seats and lights in a car", "車の窓、座席、ライトなど")),
        ("sent", ("SENT", "SENT"), ("Sensors in a car", "車のセンサー")),
        ("j1850", ("SAE J1850 VPW", "SAE J1850 VPW"), ("Older cars", "古い車")),
        ("dmx512", ("DMX512", "DMX512"), ("Stage lights, RDM too", "舞台照明。RDM も")),
        ("dali", ("DALI", "DALI"), ("Lights in a building", "建物の照明")),
        ("dcc", ("DCC", "DCC"), ("Model railways", "鉄道模型")),
        ("wiegand", ("Wiegand", "Wiegand"), ("Card readers at doors", "入退室のカードリーダー")),
        ("mdio", ("MDIO", "MDIO"), ("An Ethernet PHY's registers", "イーサネット PHY のレジスター")),
    ]),
    (("Computers, sound and pictures", "パソコン、音、映像"), [
        ("usb", ("USB", "USB"), ("Low and full speed", "Low Speed と Full Speed")),
        ("usb_pd", ("USB Power Delivery", "USB Power Delivery"), ("On the CC line", "CC 線")),
        ("ps2", ("PS/2", "PS/2"), ("Keyboards and mice", "キーボードとマウス")),
        ("sdmmc sd", ("SD", "SD"), ("The CMD line in SD mode, and cards in SPI mode", "SD モードの CMD 線と、SPI モードのカード")),
        ("i2s", ("I2S, TDM", "I2S、TDM"), ("Digital sound between chips", "部品どうしのデジタル音声")),
        ("spdif", ("S/PDIF", "S/PDIF"), ("Digital sound between machines", "機器どうしのデジタル音声")),
        ("cec", ("HDMI CEC", "HDMI CEC"), ("What a television and its players tell each other", "テレビと再生機器の連動")),
    ]),
    (("Lights and displays", "光と表示"), [
        ("rgb_led", ("RGB LEDs", "RGB LED"), ("WS2812, SK6812 and their kind", "WS2812、SK6812 など")),
        ("hub75", ("HUB75", "HUB75"), ("LED matrix panels", "LED マトリクスのパネル")),
        ("hd44780", ("HD44780", "HD44780"), ("Character displays on 4 or 8 lines", "文字液晶。4 本と 8 本")),
        ("lcd8080 lcd8080_devices", ("8080", "8080"), ("Colour displays on eight data lines", "データ線 8 本のカラー液晶")),
    ]),
    (("Sensors, motors and remotes", "センサー、モーター、リモコン"), [
        ("dht", ("DHT11, DHT22", "DHT11、DHT22"), ("Temperature and humidity", "温度と湿度")),
        ("sht1x", ("SHT1x, SHT7x", "SHT1x、SHT7x"), ("Sensirion's older humidity sensors", "Sensirion の古い湿度センサー")),
        ("hx711", ("HX711", "HX711"), ("Load cells; the HX710 and ADS1232 alike", "ロードセル。HX710、ADS1232 も")),
        ("caliper", ("Calipers", "デジタルノギス"), ("24 bits, and Mitutoyo's Digimatic", "24 ビットのものと、ミツトヨの Digimatic")),
        ("dshot", ("DShot", "DShot"), ("A drone's motor drivers", "ドローンのモータードライバー")),
        ("joybus", ("Nintendo 64, GameCube", "NINTENDO 64、ゲームキューブ"), ("Controllers", "コントローラー")),
        ("ook", ("433 MHz remotes", "433 MHz のリモコン"), ("EV1527, PT2262 and their kind", "EV1527、PT2262 など")),
        ("ir_nec", ("IR remotes", "赤外線リモコン"), ("The NEC format only, experimental", "NEC フォーマットだけ。実験的")),
    ]),
]
# (the registry's names that are no row of their own: what they are read into)
NO_ROW = {"sync_unknown", "uart_pair", "lines", "markers", "modules", "i2c_devices", "spi_devices"}

UPPER = [
    ("nmea", ("GPS sentences (NMEA 0183)", "GPS の文（NMEA 0183）")),
    ("modbus_rtu", ("Modbus RTU and ASCII", "Modbus の RTU と ASCII")),
    ("midi", ("MIDI", "MIDI")),
    ("rc", ("Radio receivers: SBUS, iBUS, CRSF", "ラジコン受信機: SBUS、iBUS、CRSF")),
    ("scpi", ("Instruments' commands and answers (SCPI)", "計測器へのコマンドと応答（SCPI）")),
]
MODULES = [
    (("Sensors", "センサー"),
     "PMS5003, SDS011, MH-Z19, TFmini, A02YYUW, LD2410, LD2450, WT901, CSE7766, SDI-12, SML, M-Bus, DL/T 645"),
    (("Tags, cards and fingerprints", "タグ、カード、指紋"), "RDM6300, PN532, R30x, Smart card"),
    (("Positioning", "測位"), "u-blox, RTCM 3"),
    (("Motors and servos", "モーターとサーボ"), "Dynamixel, LX-16A, TMC2209"),
    (("Drones and radio control", "ドローンとラジコン"), "MAVLink, MSP, S.Port, Spektrum satellite, SUMD, SRXL2"),
    (("Radios and smart homes", "無線とスマートホーム"), "XBee, Zigbee (TI), Z-Wave, EnOcean, Bluetooth HCI, Tuya, KNX"),
    (("Batteries", "電池"), "JBD BMS, Daly BMS"),
    (("Bootloaders, programming and traces", "ブートローダー、書き込み、トレース"),
     "ESP bootloader, STM32 bootloader, STK500, STK500v2, UPDI, SWO (ITM)"),
    (("Others", "そのほか"), "DFPlayer, Nextion, K-line, Pelco-D, VISCA, PPP"),
]

# the parts by what they are: the names of their files, on either bus
PARTS = [
    (("Temperature and humidity", "温度と湿度"),
     "adt7410 am2320 aht20 mcp9808 mcp9600 sht30 sht4x shtc3 si7021 ens210 hts221 stts22h hdc1080 hdc2080 tmp102 "
     "tmp1075 tmp116 tmp117 mlx90614 max31855 max31856 max31865 max6675"),
    (("Pressure", "気圧、圧力"),
     "bme280 bmp180 bmp280 bmp388 bmp390 bmp581 spa06 dps310 icp10111 icp20100 mpl3115a2 qmp6988 sdp8xx lps22df "
     "lps22hb lps22hh lps25hb ms5611"),
    (("Air quality", "空気の質"), "bme680 ccs811 ens160 scd30 scd4x sen5x sen6x sfa30 sgp30 sgp40 sps30"),
    (("Motion and orientation", "加速度、角速度、姿勢"),
     "adxl345 adxl355 adxl362 bma253 bma400 bma423 bmi088_accel bmi088_gyro bmi160 bmi270 bmi323 bno055 bno08x "
     "icm20602 icm20608 icm20948 icm42670 icm42688 mpu6000 mpu6050 mpu6500 mpu6886 mpu9250 kxtj3 fxas21002 fxos8700 "
     "mma8451 mma8452 qma6100p qma7981 qmi8658 sc7a20 ism330dhcx l3g4200d l3gd20 l3gd20h lis2dux12 lis2dw12 lis331 "
     "lis3dh lsm303d lsm6ds3 lsm6dsl lsm6dso lsm6dsv16x lsm9ds1"),
    (("Magnetism and angles", "磁気、角度"),
     "ak09916 ak09918 ak8963 as5600 as5047 bmm150 bmm350 hmc5883l ist8310 mmc5603 mmc5983 mag3110 qmc5883l qmc5883p "
     "qmc6309 lis2mdl lis3mdl lsm9ds1_mag tmag5273"),
    (("Light, colour and gestures", "明るさ、色、ジェスチャー"),
     "as7341 as7343 tcs34725 tsl2561 tsl2591 apds9960 ltr303 ltr390 ltr553 bh1745 bh1750 isl29125 si1145 opt3001 "
     "opt4048 vcnl4010 vcnl4040 vcnl4200 veml6075 veml7700 paj7620u2"),
    (("Distance and presence", "距離、人の検知"),
     "srf02 lidar_lite vl53l0x vl53l1x vl53l3cx vl53l4cd vl53l5cx vl6180x sths34pf80"),
    (("Cameras, heat cameras too", "カメラ、熱画像"),
     "gc0308 gc2145 ov2640 ov3660 ov5640 ov5647 ov7670 imx219 imx477 imx708 amg8833 mlx90640"),
    (("Other sensors", "そのほかのセンサー"),
     "as3935 max30100 max30102 nau7802 fdc1004 fdc2214 pmw3360 pmw3389 pmw3901"),
    (("Clocks", "時計（RTC）"), "am1805 rx8900 ds3231 mcp7940 rv3028 pcf85063 pcf8523 pcf8563 ds1302 ds3234"),
    (("Converters", "AD・DA 変換、可変抵抗"),
     "mcp3421 mcp4725 mcp4728 pcf8591 ads1115 ads7828 ads7830 ad7124 ads1118 ads1220 ads1256 ads129x ads131m0 mcp3008 "
     "mcp3208 mcp356x mcp41010 mcp4131 mcp4922"),
    (("Waves and frequencies made", "波形と周波数の生成"), "si5351 ad9833 ad9850 adf4351"),
    (("Power and batteries", "電源、電池"),
     "cw2015 max17048 max17055 lc709203f ina219 ina226 ina228 ina238 ina260 ina3221 pac1934 bq25895 bq27441 ip5306 "
     "axp192 axp2101 smart_battery power_supply husb238 fusb302 stusb4500 ltc6811"),
    (("Displays and LEDs", "表示器、LED"),
     "hd44780 ht16k33 is31fl3731 lp5562 ssd1306 tm1637 tm1638 monitor displays max7219 max7456 apa102 tlc59711"),
    (("Touch, keys and controllers", "タッチ、キー、ゲームのコントローラー"),
     "ft6x36 gt911 cst816 at42qt1070 cap1188 cap1203 mpr121 stmpe610 xpt2046 tca8418 seesaw nunchuk playstation"),
    (("Ports, switches and bridges", "入出力の拡張、切り替え、変換"),
     "pi4ioe5v6408 mcp23008 mcp23017 mcp23s17 pcf8574 tca9554 tca9555 aw9523 tca9548a ds2482 ls7366 max3421e"),
    (("Motors, servos and fans", "モーター、サーボ、ファン"), "pca9685 emc2101 drv2605 tmc l6470 drv83xx"),
    (("Sound and radio receivers", "音声、ラジオ"),
     "cs43l22 wm8731 wm8960 wm8978 wm8994 es7210 es8311 es8388 sgtl5000 vs1053 tea5767 si4703"),
    (("Memories", "メモリー"), "eeprom spi_nor spi_nand"),
    (("Security and NFC", "暗号、NFC"), "atecc608 pn532 mfrc522"),
    (("Radios, networks and positioning", "無線、ネットワーク、測位"),
     "cc1101 cc2500 nrf24l01 rfm69 sx1262 sx1276 sx1280 dw1000 w5500 enc28j60 mcp2515 mcp2518fd receiver"),
    (("Microcontrollers programmed", "マイコンへの書き込み"), "avr"),
]
# the names a list needs where the definition's own says too little: (English, Japanese)
NAMES = {
    "displays": ("ILI9341, ST7789, SSD1351, SSD1306, PCD8544, ST7565, e-paper (SSD1680, UC8151) and their kind",
                 "ILI9341、ST7789、SSD1351、SSD1306、PCD8544、ST7565、電子ペーパー（SSD1680、UC8151）など"),
    "hd44780": ("HD44780 on a port expander", "ポート拡張 IC につないだ HD44780"),
    "ssd1306": ("SSD1306 / SH1106", "SSD1306 / SH1106"),
    "aht20": ("AHT20 / DHT20", "AHT20 / DHT20"),
    "pcf8563": ("PCF8563 / RTC-8564 / BM8563", "PCF8563 / RTC-8564 / BM8563"),
    "max30102": ("MAX30102 / MAX30105", "MAX30102 / MAX30105"),
    "monitor": ("Monitors' settings (DDC/CI)", "モニターの設定（DDC/CI）"),
    "power_supply": ("Any supply that speaks PMBus", "PMBus の電源全般"),
    "smart_battery": ("Battery packs (SBS)", "バッテリーパック（SBS）"),
    "receiver": ("u-blox GPS", "u-blox の GPS"),
    "nunchuk": ("Wii Nunchuk", "Wii ヌンチャク"),
    "playstation": ("PlayStation controllers", "PlayStation のコントローラー"),
    "spi_nor": ("NOR flash (W25Q and their kind)", "NOR フラッシュ（W25Q など）"),
    "spi_nand": ("NAND flash (W25N and their kind)", "NAND フラッシュ（W25N など）"),
    "avr": ("AVR (ISP)", "AVR（ISP）"),
    "i2c/eeprom": ("24Cxx EEPROM, FRAM, a monitor's EDID", "24Cxx の EEPROM、FRAM、モニターの EDID"),
    "spi/eeprom": ("25LCxxx EEPROM, FRAM, RAM (23LC1024)", "25LCxxx の EEPROM、FRAM、RAM（23LC1024）"),
}

METERS = {
    "dtm0660": "DTM0660 というチップのマルチメーター（PeakTech 3415 など）",
    "fs9721": "FS9721 というチップのマルチメーター（Voltcraft VC-820、UNI-T UT60E など）",
    "metex-14": "Metex など、1 回に 14 文字を送るマルチメーター",
    "owon-xdm": "OWON XDM1041 / XDM1241 / XDM2041（据え置きのマルチメーター）",
    "rd6006": "Riden RD6006（安定化電源）",
    "ut61e": "UNI-T UT61E（マルチメーター）",
    "xy-fz25": "XY-FZ25 / XY-FZ35（電子負荷）",
}

LINES = [
    (("Buttons and knobs", "ボタン、つまみ"),
     ("a contact that bounces, a rotary encoder, a keypad", "接点のばたつき、ロータリーエンコーダー、キーパッド"),
     "contact encoder keys"),
    (("Motors", "モーター"),
     ("PWM, servos, a stepper's four phases or STEP / DIR, Hall sensors, a half bridge and its dead time",
      "PWM、サーボ、ステッピングモーターの 4 相や STEP / DIR、ホールセンサー、ハーフブリッジとデッドタイム"),
     "clock servo phases steps halls bridge"),
    (("Sensors", "センサー"),
     ("an ultrasonic distance sensor, a microphone's PDM, a radio clock (DCF77, MSF, JJY, WWVB), a DHT or a 1-Wire part "
      "that does not answer",
      "超音波距離センサー、PDM マイク、電波時計（JJY、DCF77、MSF、WWVB）、応答のない DHT や 1-Wire の部品"),
     "ultrasonic pdm radio_clock asked"),
    (("Displays, sound and power", "表示、音、電力"),
     ("seven segments lit digit by digit, a buzzer's tune, a dimmer",
      "桁を順番に点灯する 7 セグメント表示、ブザーのメロディ、調光器"),
     "digits tones dimmer"),
    (("Beside a bus", "バスの隣の線"),
     ("a shift register's latch, an RS-485 driver's enable, flow control (RTS / CTS), the same signal at a second place, "
      "an I2S's clocks without data",
      "シフトレジスターのラッチ、RS-485 の送信の許可（DE）、フロー制御（RTS / CTS）、同じ信号をもう 1 か所で取った線、"
      "データのない I2S のクロック"),
     "latch enable flow same i2s_clocks"),
    (("Others", "そのほか"),
     ("the bits of a counter, a radio receiver's PPM, an infrared carrier",
      "カウンターの各ビット、ラジコン受信機の PPM、赤外線の搬送波"),
     "counter ppm bursts"),
]
# (what a line does that is no kind of thing to read)
PLAIN = {"still", "pulses", "fast", "moves", "voltage"}

WORDS = {
    "en": {
        "head": """# What WireSkein reads

[日本語](supported.ja.md)

Everything `wireskein analyze` and the app find by themselves, in one list: to see whether your bus, your part or your file is among them. How each result looks is in [the analysis' format](analysis-format.md).

- No protocol, pin or speed needs to be set. What the recording does not settle is said to be *likely* or *ambiguous*, or left out.
- What is not here can be added without building WireSkein: a protocol on a bus, a part, a meter ([your own analysis](extending.md)).
""",
        "buses": "## 1. Buses and signals", "bus": ("Protocol", "What"),
        "upper": "## 2. On a UART",
        "upper_text": "Besides text, a UART's bytes are read as these:",
        "modules": "And as the frames of modules that join by a UART. What each one tells is in the [format](analysis-format.md#34-modules-on-a-uart):",
        "module": ("Kind", "Modules"),
        "parts": "## 3. Parts on I2C and SPI",
        "parts_text": "{i2c} on I2C and {spi} on SPI, {both} of them on either (`A / B`: parts that read the same). Their registers and commands are named, and what was measured is given in its unit where it can be worked out.\n\nA part is named where the recording settles it: by its identity read, a check that holds, or how it is used. Where only an address fits, the parts at that address are listed as candidates.",
        "part": ("Kind", "I2C", "SPI"),
        "lines": "## 4. Lines that are no bus",
        "lines_text": "What a line that is in no bus does is told from how it moves. The figures given with each are in the [format](analysis-format.md#43-the-lines-in-no-bus-other_lines).",
        "line": ("Kind", "What is told"),
        "files": """## 5. Files

| Opens | Extension | Written too |
| --- | --- | --- |
| WireSkein's recordings | `.wireskein` | yes |
| sigrok, PulseView | `.sr` | yes |
| VCD: GTKWave, Saleae, DSView, simulators | `.vcd` | yes |
| CSV: WireSkein's, other analyzers', oscilloscopes' | `.csv` | yes |
| Tektronix oscilloscopes | `.isf` | no |
| LeCroy oscilloscopes | `.trc` | no |
| Keysight, RIGOL and Siglent oscilloscopes; Logic 2's binary export | `.bin` | no |

A file is told by what is in it, not by its name. Voltages that are a digital signal are read as logic by themselves. How to convert: [Recordings as files](files.md).
""",
        "devices": """## 6. Devices to capture from

OEP probes, every device of sigrok-cli, Saleae, oscilloscopes on the network or USB, PicoScope, Digilent, Ikalogic, the Power Profiler Kit II, and meters and supplies on a serial port. Which one needs what: [Choosing a device](tutorial.md#31-the-devices-you-can-use) and the [table by model](devices.md#6-which-devices-can-be-captured-from-directly).

The meters, supplies and loads there is a definition for:
""",
        "sep": ", ",
    },
    "ja": {
        "head": """# 読めるもの一覧

[English](supported.md)

`wireskein analyze` とアプリが自分で見つけて読むものを、1 つにまとめた一覧です。手元のバス、部品、ファイルが読めるかを、ここで確かめられます。結果の形は[解析結果の形式](analysis-format.ja.md)にあります。

- プロトコル、ピン、速度を指定する必要はありません。記録だけでは決まらないものは、「有力」「あいまい」と示すか、何も言いません。
- ここにないものも、WireSkein をビルドせずに足せます。バスの上のプロトコル、部品、測定器が対象です（[独自の解析を追加する](extending.ja.md)）。
""",
        "buses": "## 1. バスと信号", "bus": ("プロトコル", "内容"),
        "upper": "## 2. UART の上のもの",
        "upper_text": "UART で送られたものは、文字のほかに、次のものとしても読みます。",
        "modules": "UART でつなぐモジュールのフレームも読みます。それぞれ何が分かるかは、[解析結果の形式](analysis-format.ja.md#34-uart-のモジュール)にあります。",
        "module": ("種類", "モジュール"),
        "parts": "## 3. I2C と SPI の部品",
        "parts_text": "I2C が {i2c} 種類、SPI が {spi} 種類です。うち {both} 種類は、どちらのバスでも読みます（`A / B` は、読み方が同じ部品です）。レジスターやコマンドを名前で示し、測った値は、計算できるものを単位付きで示します。\n\n部品の名前を出すのは、記録から決まるときです。読み出した識別番号、合っている検査値、使われ方で決めます。アドレスが合うだけのときは、そのアドレスの部品を候補として並べます。",
        "part": ("種類", "I2C", "SPI"),
        "lines": "## 4. バスではない線",
        "lines_text": "どのバスにも入らない線は、動き方から何かを見分けます。それぞれに付く数値は、[解析結果の形式](analysis-format.ja.md#43-バスに入らない線other_lines)にあります。",
        "line": ("種類", "分かるもの"),
        "files": """## 5. ファイル

| 開けるもの | 拡張子 | 書き出し |
| --- | --- | --- |
| WireSkein の記録 | `.wireskein` | できる |
| sigrok、PulseView | `.sr` | できる |
| VCD。GTKWave、Saleae、DSView、シミュレーター | `.vcd` | できる |
| CSV。WireSkein、ほかのロジアナ、オシロスコープ | `.csv` | できる |
| Tektronix のオシロスコープ | `.isf` | できない |
| LeCroy のオシロスコープ | `.trc` | できない |
| Keysight、RIGOL、Siglent のオシロスコープ。Logic 2 のバイナリ書き出し | `.bin` | できない |

ファイルの種類は、名前ではなく中身で見分けます。電圧の記録でも、デジタルの信号なら、そのままロジックとして読みます。変換のしかたは[記録ファイルを扱う](files.ja.md)にあります。
""",
        "devices": """## 6. 取り込める機材

OEP プローブ、sigrok-cli が対応する機材、Saleae、LAN か USB につないだオシロスコープ、PicoScope、Digilent、Ikalogic、Power Profiler Kit II、シリアルポートの測定器です。それぞれに必要なものは、[使える機材](tutorial.ja.md#31-使える機材)と[機種別の表](devices.ja.md#6-機種別-直接取り込めるか)にあります。

定義を用意してある測定器は、次のとおりです。
""",
        "sep": "、",
    },
}


def table(head, rows) -> str:
    return "\n".join(["| " + " | ".join(head) + " |", "|" + " --- |" * len(head)]
                     + ["| " + " | ".join(r) + " |" for r in rows])


def parts() -> dict[tuple[str, str], str]:
    """Each definition's name, by (its bus, its file's name)."""
    got = {}
    for p in sorted((DECL / "devices").glob("**/*.toml")):
        with open(p, "rb") as f:
            d = tomllib.load(f)["device"]
        got[d["bus"], p.stem] = d["name"]
    return got


def part_rows(at: int):
    there = parts()
    for title, stems in PARTS:
        cells = []
        for bus in ("i2c", "spi"):
            names = []
            for s in stems.split():
                if (bus, s) in there:
                    own = NAMES.get(f"{bus}/{s}") or NAMES.get(s)
                    name = own[at] if own else there[bus, s]
                    if at:
                        name = re.sub(r" accelerometer$", " の加速度", name)
                        name = re.sub(r" gyroscope$", " の角速度", re.sub(r" magnetometer$", " の磁気", name))
                    names.append(name)
            cells.append(WORDS[("en", "ja")[at]]["sep"].join(sorted(names, key=str.casefold)) or "-")
        yield [title[at], *cells]


def meters(at: int):
    for p in sorted((DECL / "meters").glob("*.toml")):
        with open(p, "rb") as f:
            yield p.stem, METERS[p.stem] if at else tomllib.load(f)["title"]


def text(lang: str) -> str:
    at = ("en", "ja").index(lang)
    w = WORDS[lang]
    out = [w["head"], w["buses"], ""]
    for group, rows in BUSES:
        out += [f"### {group[at]}", "", table(w["bus"], [(name[at], what[at]) for _, name, what in rows]), ""]
    out += [w["upper"], "", w["upper_text"], ""] + [f"- {name[at]}" for _, name in UPPER]
    out += ["", w["modules"], "", table(w["module"], [(k[at], m.replace(", ", w["sep"])) for k, m in MODULES]), ""]
    there = parts()
    i2c, spi = ({name for (bus, _), name in there.items() if bus == b} for b in ("i2c", "spi"))
    count = {"i2c": len(i2c), "spi": len(spi), "both": len(i2c & spi)}
    out += [w["parts"], "", w["parts_text"].format(**count), "", table(w["part"], part_rows(at)), ""]
    out += [w["lines"], "", w["lines_text"], "", table(w["line"], [(k[at], what[at]) for k, what, _ in LINES]), ""]
    out += [w["files"], w["devices"]] + [f"- `meter:{k}`: {t}" for k, t in meters(at)]
    return "\n".join(out) + "\n"


if __name__ == "__main__":
    for lang, path in OUT.items():
        path.write_text(text(lang), encoding="utf-8")
