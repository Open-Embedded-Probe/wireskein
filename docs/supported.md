# What WireSkein reads

[日本語](supported.ja.md)

Everything `wireskein analyze` and the app find by themselves, in one list: to see whether your bus, your part or your file is among them. How each result looks is in [the analysis' format](analysis-format.md).

- No protocol, pin or speed needs to be set. What the recording does not settle is said to be *likely* or *ambiguous*, or left out.
- What is not here can be added without building WireSkein: a protocol on a bus, a part, a meter ([your own analysis](extending.md)).

## 1. Buses and signals

### Between chips

| Protocol | What |
| --- | --- |
| UART | Its speed is found from its edges; 5 to 9 bits, parity, inverted lines, IrDA's pulses |
| I2C | 7 and 10 bit addresses, SMBus and PMBus |
| SPI | Every mode, with or without a select; a serial flash's dual and quad commands, displays on three wires |
| I3C | With I2C parts on the same bus |
| 1-Wire | Thermometers such as the DS18B20 |
| Microwire | Serial EEPROMs, 93C46 to 93C86 |
| SSI, BiSS C | Absolute encoders |
| Parallel | Eight lines or more taken together by a clock or a strobe |

### Debugging and programming

| Protocol | What |
| --- | --- |
| SWD | ARM |
| JTAG, cJTAG | The chain's identities, scans |
| RVSWD, SWIO | WCH's CH32, up to the debug module's commands |
| SWIM | STM8 |

### Vehicles, buildings and industry

| Protocol | What |
| --- | --- |
| CAN, CAN FD | A car's diagnostics (OBD-II) on it |
| LIN | Windows, seats and lights in a car |
| SENT | Sensors in a car |
| SAE J1850 VPW | Older cars |
| DMX512 | Stage lights, RDM too |
| DALI | Lights in a building |
| DCC | Model railways |
| Wiegand | Card readers at doors |
| MDIO | An Ethernet PHY's registers |

### Computers, sound and pictures

| Protocol | What |
| --- | --- |
| USB | Low and full speed |
| USB Power Delivery | On the CC line |
| PS/2 | Keyboards and mice |
| SD | The CMD line in SD mode, and cards in SPI mode |
| I2S, TDM | Digital sound between chips |
| S/PDIF | Digital sound between machines |
| HDMI CEC | What a television and its players tell each other |

### Lights and displays

| Protocol | What |
| --- | --- |
| RGB LEDs | WS2812, SK6812 and their kind |
| HUB75 | LED matrix panels |
| HD44780 | Character displays on 4 or 8 lines |
| 8080 | Colour displays on eight data lines |

### Sensors, motors and remotes

| Protocol | What |
| --- | --- |
| DHT11, DHT22 | Temperature and humidity |
| SHT1x, SHT7x | Sensirion's older humidity sensors |
| HX711 | Load cells; the HX710 and ADS1232 alike |
| Calipers | 24 bits, and Mitutoyo's Digimatic |
| DShot | A drone's motor drivers |
| Nintendo 64, GameCube | Controllers |
| 433 MHz remotes | EV1527, PT2262 and their kind |
| IR remotes | The NEC format only, experimental |

## 2. On a UART

Besides text, a UART's bytes are read as these:

- GPS sentences (NMEA 0183)
- Modbus RTU and ASCII
- MIDI
- Radio receivers: SBUS, iBUS, CRSF
- Instruments' commands and answers (SCPI)

And as the frames of modules that join by a UART. What each one tells is in the [format](analysis-format.md#34-modules-on-a-uart):

| Kind | Modules |
| --- | --- |
| Sensors | PMS5003, SDS011, MH-Z19, TFmini, A02YYUW, LD2410, LD2450, WT901, CSE7766, SDI-12, SML, M-Bus, DL/T 645 |
| Tags, cards and fingerprints | RDM6300, PN532, R30x, Smart card |
| Positioning | u-blox, RTCM 3 |
| Motors and servos | Dynamixel, LX-16A, TMC2209 |
| Drones and radio control | MAVLink, MSP, S.Port, Spektrum satellite, SUMD, SRXL2 |
| Radios and smart homes | XBee, Zigbee (TI), Z-Wave, EnOcean, Bluetooth HCI, Tuya, KNX |
| Batteries | JBD BMS, Daly BMS |
| Bootloaders, programming and traces | ESP bootloader, STM32 bootloader, STK500, STK500v2, UPDI, SWO (ITM) |
| Others | DFPlayer, Nextion, K-line, Pelco-D, VISCA, PPP |

## 3. Parts on I2C and SPI

239 on I2C and 103 on SPI, 42 of them on either (`A / B`: parts that read the same). Their registers and commands are named, and what was measured is given in its unit where it can be worked out.

A part is named where the recording settles it: by its identity read, a check that holds, or how it is used. Where only an address fits, the parts at that address are listed as candidates.

| Kind | I2C | SPI |
| --- | --- | --- |
| Temperature and humidity | ADT7410 / ADT7420, AHT20 / DHT20, AM2320, ENS210, HDC1080, HDC2080, HTS221, LM75 / TMP102, MCP9600, MCP9808, MLX90614, SHT30, SHT4x, SHTC3 / SHTC1, Si7021 / HTU21D / SHT21, STTS22H, TMP1075, TMP116, TMP117 | MAX31855, MAX31856, MAX31865, MAX6675 |
| Pressure | BME280, BMP180 / BMP085, BMP280, BMP388, BMP390, BMP581, DPS310, ICP-10111 / ICP-10125, ICP-20100, LPS22DF / LPS28DFW, LPS22HB, LPS22HH, LPS25HB, MPL3115A2, MS5611, QMP6988, SDP8xx, SPA06-003 | BME280, BMP280, BMP388, BMP390, BMP581, LPS22DF / LPS28DFW, LPS22HB, LPS22HH, LPS25HB |
| Air quality | BME680 / BME688, CCS811, ENS160, SCD30, SCD4x, SEN54 / SEN55, SEN63C / SEN65 / SEN66 / SEN68, SFA30, SGP30, SGP40 / SGP41, SPS30 | BME680 / BME688 |
| Motion and orientation | ADXL345, BMA253 / BMA250E / BMX055 accelerometer, BMA400, BMA423, BMI088 / BMI055 gyroscope, BMI088 accelerometer, BMI160, BMI270, BMI323, BNO055, BNO085 / BNO080, FXAS21002C, FXOS8700, ICM-20602, ICM-20608, ICM-20948, ICM-42670-P, ICM-42688-P, ISM330DHCX, KXTJ3, L3G4200D, L3GD20, L3GD20H, LIS2DUX12 / LIS2DUXS12, LIS2DW12, LIS331 / H3LIS331, LIS3DH / LIS3DE, LSM303D, LSM6DS3, LSM6DSL / LSM6DS3TR-C, LSM6DSO / LSM6DSOX, LSM6DSV16X, LSM9DS1, MMA8451, MMA8452Q / MMA8453Q, MPU-6050, MPU-6500, MPU-6886, MPU-9250, QMA6100P, QMA7981, QMI8658, SC7A20 | ADXL345, ADXL355 / ADXL357, ADXL362, BMA400, BMA423, BMI088 / BMI055 gyroscope, BMI088 accelerometer, BMI160, BMI270, BMI323, ICM-20602, ICM-20608, ICM-20948, ICM-42670-P, ICM-42688-P, ISM330DHCX, L3G4200D, L3GD20, L3GD20H, LIS2DW12, LIS331 / H3LIS331, LIS3DH / LIS3DE, LSM6DS3, LSM6DSL / LSM6DS3TR-C, LSM6DSO / LSM6DSOX, LSM6DSV16X, LSM9DS1, MPU-6000, MPU-6500, MPU-9250 |
| Magnetism and angles | AK09916, AK09918, AK8963, AS5600, BMM150, BMM350, HMC5883L, IST8310, LIS2MDL / LSM303AGR magnetometer, LIS3MDL, LSM9DS1 magnetometer, MAG3110, MMC5603, MMC5983MA, QMC5883L, QMC5883P, QMC6309, TMAG5273 | AS5047 / AS5048, BMM150, LIS2MDL / LSM303AGR magnetometer, LIS3MDL, LSM9DS1 magnetometer |
| Light, colour and gestures | APDS-9960, AS7341, AS7343, BH1745, BH1750, ISL29125, LTR-303 / LTR-329, LTR-553 / LTR-559, LTR390, OPT3001, OPT4001 / OPT4048, PAJ7620U2, SI1145, TCS34725, TSL2561, TSL2591, VCNL4010 / VCNL4020, VCNL4040, VCNL4200, VEML6075, VEML7700 | - |
| Distance and presence | LIDAR-Lite, SRF02 / SRF08, STHS34PF80, VL53L0X, VL53L1X, VL53L3CX, VL53L4CD, VL53L5CX / VL53L7CX, VL6180X | - |
| Cameras, heat cameras too | AMG8833, GC0308, GC2145, IMX219, IMX477, IMX708, MLX90640 / MLX90641, OV2640, OV3660, OV5640, OV5647, OV7670 | - |
| Other sensors | AS3935, FDC1004, FDC2214 / LDC1614, MAX30100, MAX30102 / MAX30105, NAU7802 | PMW3360, PMW3389, PMW3901 / PAA5100 |
| Clocks | AM1805 / AB1805, DS3231 / DS1307, MCP7940, PCF85063, PCF8523, PCF8563 / RTC-8564 / BM8563, RV-3028, RX8900 / RX8025T | DS1302, DS3234 / DS1306 |
| Converters | ADS1115 / ADS1015, ADS7828, ADS7830, MCP3421 / MCP3424, MCP4725, MCP4728, PCF8591 | AD7124, ADS1118, ADS1220, ADS1256, ADS1298 / ADS1299, ADS131M0x, MCP3008, MCP3208, MCP3564, MCP41010 / MCP42010, MCP4131 / MCP4251, MCP4921 / MCP4922 |
| Waves and frequencies made | SI5351 | AD9833, AD9850 / AD9851, ADF4351 / ADF4350 |
| Power and batteries | Any supply that speaks PMBus, AXP192, AXP2101, Battery packs (SBS), BQ25895, BQ27441, CW2015, FUSB302, HUSB238, INA219, INA226, INA228, INA238, INA260, INA3221, IP5306, LC709203F, MAX17048 / MAX17049, MAX17055, PAC1934, STUSB4500 | LTC6811 / LTC6804 |
| Displays and LEDs | HD44780 on a port expander, HT16K33, IS31FL3731, LP5562, Monitors' settings (DDC/CI), SSD1306 / SH1106, TM1637 | APA102 / SK9822, ILI9341, ST7789, SSD1351, SSD1306, PCD8544, ST7565, e-paper (SSD1680, UC8151) and their kind, MAX7219, MAX7456, TLC59711, TM1638 |
| Touch, keys and controllers | AT42QT1070, CAP1188, CAP1203, CST816, FT6206 / FT6236 / FT6336, GT911, MPR121, seesaw, STMPE610 / STMPE811, TCA8418, Wii Nunchuk | PlayStation controllers, XPT2046 / ADS7846 |
| Ports, switches and bridges | AW9523, DS2482 / DS2484, MCP23008, MCP23017, PCF8574, PI4IOE5V6408, TCA9548A / PCA9548A, TCA9554 / PCA9554, TCA9555 / PCA9555 | LS7366R, MAX3421E, MCP23S17 |
| Motors, servos and fans | DRV2605, EMC2101, PCA9685 | DRV8323 / DRV8301, L6470 / L6472, TMC2130 / TMC5160 |
| Sound and radio receivers | CS43L22, ES7210, ES8311, ES8388, SGTL5000, Si4702 / Si4703, TEA5767, WM8731, WM8960, WM8978, WM8994 | VS1053 |
| Memories | 24Cxx EEPROM, FRAM, a monitor's EDID | 25LCxxx EEPROM, FRAM, RAM (23LC1024), NAND flash (W25N and their kind), NOR flash (W25Q and their kind) |
| Security and NFC | ATECC608 / ATSHA204, PN532 | MFRC522, PN532 |
| Radios, networks and positioning | u-blox GPS | CC1101, CC2500, DW1000, ENC28J60, MCP2515, MCP2518FD / MCP2517FD, nRF24L01, RFM69, SX1262, SX1276, SX1280, W5500 |
| Microcontrollers programmed | - | AVR (ISP) |

## 4. Lines that are no bus

What a line that is in no bus does is told from how it moves. The figures given with each are in the [format](analysis-format.md#43-the-lines-in-no-bus-other_lines).

| Kind | What is told |
| --- | --- |
| Buttons and knobs | a contact that bounces, a rotary encoder, a keypad |
| Motors | PWM, servos, a stepper's four phases or STEP / DIR, Hall sensors, a half bridge and its dead time |
| Sensors | an ultrasonic distance sensor, a microphone's PDM, a radio clock (DCF77, MSF, JJY, WWVB), a DHT or a 1-Wire part that does not answer |
| Displays, sound and power | seven segments lit digit by digit, a buzzer's tune, a dimmer |
| Beside a bus | a shift register's latch, an RS-485 driver's enable, flow control (RTS / CTS), the same signal at a second place, an I2S's clocks without data |
| Others | the bits of a counter, a radio receiver's PPM, an infrared carrier |

## 5. Files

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

## 6. Devices to capture from

OEP probes, every device of sigrok-cli, Saleae, oscilloscopes on the network or USB, PicoScope, Digilent, Ikalogic, the Power Profiler Kit II, and meters and supplies on a serial port. Which one needs what: [Choosing a device](tutorial.md#31-the-devices-you-can-use) and the [table by model](devices.md#6-which-devices-can-be-captured-from-directly).

The meters, supplies and loads there is a definition for:

- `meter:dtm0660`: DTM0660 multimeters (PeakTech 3415 and others)
- `meter:fs9721`: FS9721 multimeters (Voltcraft VC-820, UNI-T UT60E and others)
- `meter:metex-14`: Metex and alike, 14 characters a reading
- `meter:owon-xdm`: OWON XDM1041 / XDM1241 / XDM2041 bench multimeter
- `meter:rd6006`: Riden RD6006 bench supply
- `meter:ut61e`: UNI-T UT61E (ES51922)
- `meter:xy-fz25`: XY-FZ25 / XY-FZ35 electronic load
