# 読めるもの一覧

[English](supported.md)

`wireskein analyze` とアプリが自分で見つけて読むものを、1 つにまとめた一覧です。手元のバス、部品、ファイルが読めるかを、ここで確かめられます。結果の形は[解析結果の形式](analysis-format.ja.md)にあります。

- プロトコル、ピン、速度を指定する必要はありません。記録だけでは決まらないものは、「有力」「あいまい」と示すか、何も言いません。
- ここにないものも、WireSkein をビルドせずに足せます。バスの上のプロトコル、部品、測定器が対象です（[独自の解析を追加する](extending.ja.md)）。

## 1. バスと信号

### 部品どうしの通信

| プロトコル | 内容 |
| --- | --- |
| UART | 速度はエッジから求める。5〜9 ビット、パリティ、反転した線、パルスで送る IrDA も |
| I2C | 7 ビットと 10 ビットのアドレス、SMBus、PMBus |
| SPI | すべてのモード、CS なしも。フラッシュメモリーの dual・quad のコマンド、3 線の液晶も |
| I3C | 同じ線に I2C の部品があるものも |
| 1-Wire | DS18B20 などの温度計 |
| Microwire | 93C46〜93C86 の EEPROM |
| SSI、BiSS C | アブソリュートエンコーダー |
| 並列バス | クロックかストローブでまとめて取り込む 8 本以上の線 |

### デバッグと書き込み

| プロトコル | 内容 |
| --- | --- |
| SWD | ARM |
| JTAG、cJTAG | つながったチップの ID、スキャン |
| RVSWD、SWIO | WCH の CH32。デバッグモジュールのコマンドまで |
| SWIM | STM8 |

### 車、建物、産業機器

| プロトコル | 内容 |
| --- | --- |
| CAN、CAN FD | その上の車の診断（OBD-II）も |
| LIN | 車の窓、座席、ライトなど |
| SENT | 車のセンサー |
| SAE J1850 VPW | 古い車 |
| DMX512 | 舞台照明。RDM も |
| DALI | 建物の照明 |
| DCC | 鉄道模型 |
| Wiegand | 入退室のカードリーダー |
| MDIO | イーサネット PHY のレジスター |

### パソコン、音、映像

| プロトコル | 内容 |
| --- | --- |
| USB | Low Speed と Full Speed |
| USB Power Delivery | CC 線 |
| PS/2 | キーボードとマウス |
| SD | SD モードの CMD 線と、SPI モードのカード |
| I2S、TDM | 部品どうしのデジタル音声 |
| S/PDIF | 機器どうしのデジタル音声 |
| HDMI CEC | テレビと再生機器の連動 |

### 光と表示

| プロトコル | 内容 |
| --- | --- |
| RGB LED | WS2812、SK6812 など |
| HUB75 | LED マトリクスのパネル |
| HD44780 | 文字液晶。4 本と 8 本 |
| 8080 | データ線 8 本のカラー液晶 |

### センサー、モーター、リモコン

| プロトコル | 内容 |
| --- | --- |
| DHT11、DHT22 | 温度と湿度 |
| SHT1x、SHT7x | Sensirion の古い湿度センサー |
| HX711 | ロードセル。HX710、ADS1232 も |
| デジタルノギス | 24 ビットのものと、ミツトヨの Digimatic |
| DShot | ドローンのモータードライバー |
| NINTENDO 64、ゲームキューブ | コントローラー |
| 433 MHz のリモコン | EV1527、PT2262 など |
| 赤外線リモコン | NEC フォーマットだけ。実験的 |

## 2. UART の上のもの

UART で送られたものは、文字のほかに、次のものとしても読みます。

- GPS の文（NMEA 0183）
- Modbus の RTU と ASCII
- MIDI
- ラジコン受信機: SBUS、iBUS、CRSF
- 計測器へのコマンドと応答（SCPI）

UART でつなぐモジュールのフレームも読みます。それぞれ何が分かるかは、[解析結果の形式](analysis-format.ja.md#34-uart-のモジュール)にあります。

| 種類 | モジュール |
| --- | --- |
| センサー | PMS5003、SDS011、MH-Z19、TFmini、A02YYUW、LD2410、LD2450、WT901、CSE7766、SDI-12、SML、M-Bus、DL/T 645 |
| タグ、カード、指紋 | RDM6300、PN532、R30x、Smart card |
| 測位 | u-blox、RTCM 3 |
| モーターとサーボ | Dynamixel、LX-16A、TMC2209 |
| ドローンとラジコン | MAVLink、MSP、S.Port、Spektrum satellite、SUMD、SRXL2 |
| 無線とスマートホーム | XBee、Zigbee (TI)、Z-Wave、EnOcean、Bluetooth HCI、Tuya、KNX |
| 電池 | JBD BMS、Daly BMS |
| ブートローダー、書き込み、トレース | ESP bootloader、STM32 bootloader、STK500、STK500v2、UPDI、SWO (ITM) |
| そのほか | DFPlayer、Nextion、K-line、Pelco-D、VISCA、PPP |

## 3. I2C と SPI の部品

I2C が 239 種類、SPI が 103 種類です。うち 42 種類は、どちらのバスでも読みます（`A / B` は、読み方が同じ部品です）。レジスターやコマンドを名前で示し、測った値は、計算できるものを単位付きで示します。

部品の名前を出すのは、記録から決まるときです。読み出した識別番号、合っている検査値、使われ方で決めます。アドレスが合うだけのときは、そのアドレスの部品を候補として並べます。

| 種類 | I2C | SPI |
| --- | --- | --- |
| 温度と湿度 | ADT7410 / ADT7420、AHT20 / DHT20、AM2320、ENS210、HDC1080、HDC2080、HTS221、LM75 / TMP102、MCP9600、MCP9808、MLX90614、SHT30、SHT4x、SHTC3 / SHTC1、Si7021 / HTU21D / SHT21、STTS22H、TMP1075、TMP116、TMP117 | MAX31855、MAX31856、MAX31865、MAX6675 |
| 気圧、圧力 | BME280、BMP180 / BMP085、BMP280、BMP388、BMP390、BMP581、DPS310、ICP-10111 / ICP-10125、ICP-20100、LPS22DF / LPS28DFW、LPS22HB、LPS22HH、LPS25HB、MPL3115A2、MS5611、QMP6988、SDP8xx、SPA06-003 | BME280、BMP280、BMP388、BMP390、BMP581、LPS22DF / LPS28DFW、LPS22HB、LPS22HH、LPS25HB |
| 空気の質 | BME680 / BME688、CCS811、ENS160、SCD30、SCD4x、SEN54 / SEN55、SEN63C / SEN65 / SEN66 / SEN68、SFA30、SGP30、SGP40 / SGP41、SPS30 | BME680 / BME688 |
| 加速度、角速度、姿勢 | ADXL345、BMA253 / BMA250E / BMX055 の加速度、BMA400、BMA423、BMI088 / BMI055 の角速度、BMI088 の加速度、BMI160、BMI270、BMI323、BNO055、BNO085 / BNO080、FXAS21002C、FXOS8700、ICM-20602、ICM-20608、ICM-20948、ICM-42670-P、ICM-42688-P、ISM330DHCX、KXTJ3、L3G4200D、L3GD20、L3GD20H、LIS2DUX12 / LIS2DUXS12、LIS2DW12、LIS331 / H3LIS331、LIS3DH / LIS3DE、LSM303D、LSM6DS3、LSM6DSL / LSM6DS3TR-C、LSM6DSO / LSM6DSOX、LSM6DSV16X、LSM9DS1、MMA8451、MMA8452Q / MMA8453Q、MPU-6050、MPU-6500、MPU-6886、MPU-9250、QMA6100P、QMA7981、QMI8658、SC7A20 | ADXL345、ADXL355 / ADXL357、ADXL362、BMA400、BMA423、BMI088 / BMI055 の角速度、BMI088 の加速度、BMI160、BMI270、BMI323、ICM-20602、ICM-20608、ICM-20948、ICM-42670-P、ICM-42688-P、ISM330DHCX、L3G4200D、L3GD20、L3GD20H、LIS2DW12、LIS331 / H3LIS331、LIS3DH / LIS3DE、LSM6DS3、LSM6DSL / LSM6DS3TR-C、LSM6DSO / LSM6DSOX、LSM6DSV16X、LSM9DS1、MPU-6000、MPU-6500、MPU-9250 |
| 磁気、角度 | AK09916、AK09918、AK8963、AS5600、BMM150、BMM350、HMC5883L、IST8310、LIS2MDL / LSM303AGR の磁気、LIS3MDL、LSM9DS1 の磁気、MAG3110、MMC5603、MMC5983MA、QMC5883L、QMC5883P、QMC6309、TMAG5273 | AS5047 / AS5048、BMM150、LIS2MDL / LSM303AGR の磁気、LIS3MDL、LSM9DS1 の磁気 |
| 明るさ、色、ジェスチャー | APDS-9960、AS7341、AS7343、BH1745、BH1750、ISL29125、LTR-303 / LTR-329、LTR-553 / LTR-559、LTR390、OPT3001、OPT4001 / OPT4048、PAJ7620U2、SI1145、TCS34725、TSL2561、TSL2591、VCNL4010 / VCNL4020、VCNL4040、VCNL4200、VEML6075、VEML7700 | - |
| 距離、人の検知 | LIDAR-Lite、SRF02 / SRF08、STHS34PF80、VL53L0X、VL53L1X、VL53L3CX、VL53L4CD、VL53L5CX / VL53L7CX、VL6180X | - |
| カメラ、熱画像 | AMG8833、GC0308、GC2145、IMX219、IMX477、IMX708、MLX90640 / MLX90641、OV2640、OV3660、OV5640、OV5647、OV7670 | - |
| そのほかのセンサー | AS3935、FDC1004、FDC2214 / LDC1614、MAX30100、MAX30102 / MAX30105、NAU7802 | PMW3360、PMW3389、PMW3901 / PAA5100 |
| 時計（RTC） | AM1805 / AB1805、DS3231 / DS1307、MCP7940、PCF85063、PCF8523、PCF8563 / RTC-8564 / BM8563、RV-3028、RX8900 / RX8025T | DS1302、DS3234 / DS1306 |
| AD・DA 変換、可変抵抗 | ADS1115 / ADS1015、ADS7828、ADS7830、MCP3421 / MCP3424、MCP4725、MCP4728、PCF8591 | AD7124、ADS1118、ADS1220、ADS1256、ADS1298 / ADS1299、ADS131M0x、MCP3008、MCP3208、MCP3564、MCP41010 / MCP42010、MCP4131 / MCP4251、MCP4921 / MCP4922 |
| 波形と周波数の生成 | SI5351 | AD9833、AD9850 / AD9851、ADF4351 / ADF4350 |
| 電源、電池 | AXP192、AXP2101、BQ25895、BQ27441、CW2015、FUSB302、HUSB238、INA219、INA226、INA228、INA238、INA260、INA3221、IP5306、LC709203F、MAX17048 / MAX17049、MAX17055、PAC1934、PMBus の電源全般、STUSB4500、バッテリーパック（SBS） | LTC6811 / LTC6804 |
| 表示器、LED | HT16K33、IS31FL3731、LP5562、SSD1306 / SH1106、TM1637、ポート拡張 IC につないだ HD44780、モニターの設定（DDC/CI） | APA102 / SK9822、ILI9341、ST7789、SSD1351、SSD1306、PCD8544、ST7565、電子ペーパー（SSD1680、UC8151）など、MAX7219、MAX7456、TLC59711、TM1638 |
| タッチ、キー、ゲームのコントローラー | AT42QT1070、CAP1188、CAP1203、CST816、FT6206 / FT6236 / FT6336、GT911、MPR121、seesaw、STMPE610 / STMPE811、TCA8418、Wii ヌンチャク | PlayStation のコントローラー、XPT2046 / ADS7846 |
| 入出力の拡張、切り替え、変換 | AW9523、DS2482 / DS2484、MCP23008、MCP23017、PCF8574、PI4IOE5V6408、TCA9548A / PCA9548A、TCA9554 / PCA9554、TCA9555 / PCA9555 | LS7366R、MAX3421E、MCP23S17 |
| モーター、サーボ、ファン | DRV2605、EMC2101、PCA9685 | DRV8323 / DRV8301、L6470 / L6472、TMC2130 / TMC5160 |
| 音声、ラジオ | CS43L22、ES7210、ES8311、ES8388、SGTL5000、Si4702 / Si4703、TEA5767、WM8731、WM8960、WM8978、WM8994 | VS1053 |
| メモリー | 24Cxx の EEPROM、FRAM、モニターの EDID | 25LCxxx の EEPROM、FRAM、RAM（23LC1024）、NAND フラッシュ（W25N など）、NOR フラッシュ（W25Q など） |
| 暗号、NFC | ATECC608 / ATSHA204、PN532 | MFRC522、PN532 |
| 無線、ネットワーク、測位 | u-blox の GPS | CC1101、CC2500、DW1000、ENC28J60、MCP2515、MCP2518FD / MCP2517FD、nRF24L01、RFM69、SX1262、SX1276、SX1280、W5500 |
| マイコンへの書き込み | - | AVR（ISP） |

## 4. バスではない線

どのバスにも入らない線は、動き方から何かを見分けます。それぞれに付く数値は、[解析結果の形式](analysis-format.ja.md#43-バスに入らない線other_lines)にあります。

| 種類 | 分かるもの |
| --- | --- |
| ボタン、つまみ | 接点のばたつき、ロータリーエンコーダー、キーパッド |
| モーター | PWM、サーボ、ステッピングモーターの 4 相や STEP / DIR、ホールセンサー、ハーフブリッジとデッドタイム |
| センサー | 超音波距離センサー、PDM マイク、電波時計（JJY、DCF77、MSF、WWVB）、応答のない DHT や 1-Wire の部品 |
| 表示、音、電力 | 桁を順番に点灯する 7 セグメント表示、ブザーのメロディ、調光器 |
| バスの隣の線 | シフトレジスターのラッチ、RS-485 の送信の許可（DE）、フロー制御（RTS / CTS）、同じ信号をもう 1 か所で取った線、データのない I2S のクロック |
| そのほか | カウンターの各ビット、ラジコン受信機の PPM、赤外線の搬送波 |

## 5. ファイル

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

## 6. 取り込める機材

OEP プローブ、sigrok-cli が対応する機材、Saleae、LAN か USB につないだオシロスコープ、PicoScope、Digilent、Ikalogic、Power Profiler Kit II、シリアルポートの測定器です。それぞれに必要なものは、[使える機材](tutorial.ja.md#31-使える機材)と[機種別の表](devices.ja.md#6-機種別-直接取り込めるか)にあります。

定義を用意してある測定器は、次のとおりです。

- `meter:dtm0660`: DTM0660 というチップのマルチメーター（PeakTech 3415 など）
- `meter:fs9721`: FS9721 というチップのマルチメーター（Voltcraft VC-820、UNI-T UT60E など）
- `meter:metex-14`: Metex など、1 回に 14 文字を送るマルチメーター
- `meter:owon-xdm`: OWON XDM1041 / XDM1241 / XDM2041（据え置きのマルチメーター）
- `meter:rd6006`: Riden RD6006（安定化電源）
- `meter:ut61e`: UNI-T UT61E（マルチメーター）
- `meter:xy-fz25`: XY-FZ25 / XY-FZ35（電子負荷）
