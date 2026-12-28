//! Device packs (Python's `_engine/devices.py`): declarative descriptions of devices (`decl/devices/<bus>/...toml`)
//! matched against an I2C bus's transactions and an SPI bus's transfers.
//!
//! - register_map: a pointer write then a read; identity registers whose value names the chip.
//! - command_table: command codes with their response lengths and checks (SHT30's CRC, SPI NOR's JEDEC ID).
//!
//! Evidence levels: identified (an identity matched, or checks passed), consistent (the traffic fits the table),
//! address_only (only the bus address: never a claim, a candidate list). Only the packs' [device] headers are read up
//! front; a pack's tables are parsed when its bus address (or its bus) is first seen.

use serde_json::{Map, Value, json};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

macro_rules! built_in {
    ($($rel:literal),* $(,)?) => {
        &[$(($rel, include_str!(concat!("../../../src/wireskein/decl/devices/", $rel)))),*]
    };
}

/// WireSkein's own packs (src/wireskein/decl/devices), built in: every one there (a test looks).
const BUILTIN: &[(&str, &str)] = built_in![
    "i2c/abracon/am1805.toml",
    "i2c/adafruit/seesaw.toml",
    "i2c/akm/ak09916.toml",
    "i2c/akm/ak09918.toml",
    "i2c/akm/ak8963.toml",
    "i2c/ams/as3935.toml",
    "i2c/ams/as5600.toml",
    "i2c/ams/as7341.toml",
    "i2c/ams/as7343.toml",
    "i2c/ams/ccs811.toml",
    "i2c/ams/tcs34725.toml",
    "i2c/ams/tsl2561.toml",
    "i2c/ams/tsl2591.toml",
    "i2c/analog/adt7410.toml",
    "i2c/analog/adxl345.toml",
    "i2c/aosong/aht20.toml",
    "i2c/aosong/am2320.toml",
    "i2c/awinic/aw9523.toml",
    "i2c/bosch/bma253.toml",
    "i2c/bosch/bma400.toml",
    "i2c/bosch/bma423.toml",
    "i2c/bosch/bme280.toml",
    "i2c/bosch/bme680.toml",
    "i2c/bosch/bmi088_accel.toml",
    "i2c/bosch/bmi088_gyro.toml",
    "i2c/bosch/bmi160.toml",
    "i2c/bosch/bmi270.toml",
    "i2c/bosch/bmi323.toml",
    "i2c/bosch/bmm150.toml",
    "i2c/bosch/bmm350.toml",
    "i2c/bosch/bmp180.toml",
    "i2c/bosch/bmp280.toml",
    "i2c/bosch/bmp388.toml",
    "i2c/bosch/bmp390.toml",
    "i2c/bosch/bmp581.toml",
    "i2c/bosch/bno055.toml",
    "i2c/broadcom/apds9960.toml",
    "i2c/cellwise/cw2015.toml",
    "i2c/ceva/bno08x.toml",
    "i2c/cirrus/cs43l22.toml",
    "i2c/cirrus/wm8994.toml",
    "i2c/devantech/srf02.toml",
    "i2c/diodes/pi4ioe5v6408.toml",
    "i2c/epson/rx8900.toml",
    "i2c/everest/es7210.toml",
    "i2c/everest/es8311.toml",
    "i2c/everest/es8388.toml",
    "i2c/focaltech/ft6x36.toml",
    "i2c/galaxycore/gc0308.toml",
    "i2c/galaxycore/gc2145.toml",
    "i2c/garmin/lidar_lite.toml",
    "i2c/goertek/spa06.toml",
    "i2c/goodix/gt911.toml",
    "i2c/hitachi/hd44780.toml",
    "i2c/holtek/ht16k33.toml",
    "i2c/honeywell/hmc5883l.toml",
    "i2c/hynetek/husb238.toml",
    "i2c/hynitron/cst816.toml",
    "i2c/infineon/dps310.toml",
    "i2c/injoinic/ip5306.toml",
    "i2c/invensense/icm20602.toml",
    "i2c/invensense/icm20608.toml",
    "i2c/invensense/icm20948.toml",
    "i2c/invensense/icm42670.toml",
    "i2c/invensense/icm42688.toml",
    "i2c/invensense/icp10111.toml",
    "i2c/invensense/icp20100.toml",
    "i2c/invensense/mpu6050.toml",
    "i2c/invensense/mpu6500.toml",
    "i2c/invensense/mpu6886.toml",
    "i2c/invensense/mpu9250.toml",
    "i2c/isentek/ist8310.toml",
    "i2c/issi/is31fl3731.toml",
    "i2c/kionix/kxtj3.toml",
    "i2c/liteon/ltr303.toml",
    "i2c/liteon/ltr390.toml",
    "i2c/liteon/ltr553.toml",
    "i2c/maxim/ds2482.toml",
    "i2c/maxim/ds3231.toml",
    "i2c/maxim/max17048.toml",
    "i2c/maxim/max17055.toml",
    "i2c/maxim/max30100.toml",
    "i2c/maxim/max30102.toml",
    "i2c/melexis/mlx90614.toml",
    "i2c/melexis/mlx90640.toml",
    "i2c/memsic/mmc5603.toml",
    "i2c/memsic/mmc5983.toml",
    "i2c/microchip/at42qt1070.toml",
    "i2c/microchip/atecc608.toml",
    "i2c/microchip/cap1188.toml",
    "i2c/microchip/cap1203.toml",
    "i2c/microchip/eeprom.toml",
    "i2c/microchip/emc2101.toml",
    "i2c/microchip/mcp23008.toml",
    "i2c/microchip/mcp23017.toml",
    "i2c/microchip/mcp3421.toml",
    "i2c/microchip/mcp4725.toml",
    "i2c/microchip/mcp4728.toml",
    "i2c/microchip/mcp7940.toml",
    "i2c/microchip/mcp9600.toml",
    "i2c/microchip/mcp9808.toml",
    "i2c/microchip/pac1934.toml",
    "i2c/microcrystal/rv3028.toml",
    "i2c/nintendo/nunchuk.toml",
    "i2c/nuvoton/nau7802.toml",
    "i2c/nxp/fxas21002.toml",
    "i2c/nxp/fxos8700.toml",
    "i2c/nxp/mag3110.toml",
    "i2c/nxp/mma8451.toml",
    "i2c/nxp/mma8452.toml",
    "i2c/nxp/mpl3115a2.toml",
    "i2c/nxp/mpr121.toml",
    "i2c/nxp/pca9685.toml",
    "i2c/nxp/pcf85063.toml",
    "i2c/nxp/pcf8523.toml",
    "i2c/nxp/pcf8563.toml",
    "i2c/nxp/pcf8574.toml",
    "i2c/nxp/pcf8591.toml",
    "i2c/nxp/pn532.toml",
    "i2c/nxp/sgtl5000.toml",
    "i2c/nxp/tea5767.toml",
    "i2c/omnivision/ov2640.toml",
    "i2c/omnivision/ov3660.toml",
    "i2c/omnivision/ov5640.toml",
    "i2c/omnivision/ov5647.toml",
    "i2c/omnivision/ov7670.toml",
    "i2c/onsemi/fusb302.toml",
    "i2c/onsemi/lc709203f.toml",
    "i2c/panasonic/amg8833.toml",
    "i2c/pixart/paj7620u2.toml",
    "i2c/pmbus/power_supply.toml",
    "i2c/qst/qma6100p.toml",
    "i2c/qst/qma7981.toml",
    "i2c/qst/qmc5883l.toml",
    "i2c/qst/qmc5883p.toml",
    "i2c/qst/qmc6309.toml",
    "i2c/qst/qmi8658.toml",
    "i2c/qst/qmp6988.toml",
    "i2c/renesas/isl29125.toml",
    "i2c/rohm/bh1745.toml",
    "i2c/rohm/bh1750.toml",
    "i2c/sbs/smart_battery.toml",
    "i2c/sciosense/ens160.toml",
    "i2c/sciosense/ens210.toml",
    "i2c/sensirion/scd30.toml",
    "i2c/sensirion/scd4x.toml",
    "i2c/sensirion/sdp8xx.toml",
    "i2c/sensirion/sen5x.toml",
    "i2c/sensirion/sen6x.toml",
    "i2c/sensirion/sfa30.toml",
    "i2c/sensirion/sgp30.toml",
    "i2c/sensirion/sgp40.toml",
    "i2c/sensirion/sht30.toml",
    "i2c/sensirion/sht4x.toml",
    "i2c/sensirion/shtc3.toml",
    "i2c/sensirion/sps30.toml",
    "i2c/silabs/si1145.toml",
    "i2c/silabs/si4703.toml",
    "i2c/silabs/si5351.toml",
    "i2c/silabs/si7021.toml",
    "i2c/silan/sc7a20.toml",
    "i2c/solomon/ssd1306.toml",
    "i2c/sony/imx219.toml",
    "i2c/sony/imx477.toml",
    "i2c/sony/imx708.toml",
    "i2c/st/hts221.toml",
    "i2c/st/ism330dhcx.toml",
    "i2c/st/l3g4200d.toml",
    "i2c/st/l3gd20.toml",
    "i2c/st/l3gd20h.toml",
    "i2c/st/lis2dux12.toml",
    "i2c/st/lis2dw12.toml",
    "i2c/st/lis2mdl.toml",
    "i2c/st/lis331.toml",
    "i2c/st/lis3dh.toml",
    "i2c/st/lis3mdl.toml",
    "i2c/st/lps22df.toml",
    "i2c/st/lps22hb.toml",
    "i2c/st/lps22hh.toml",
    "i2c/st/lps25hb.toml",
    "i2c/st/lsm303d.toml",
    "i2c/st/lsm6ds3.toml",
    "i2c/st/lsm6dsl.toml",
    "i2c/st/lsm6dso.toml",
    "i2c/st/lsm6dsv16x.toml",
    "i2c/st/lsm9ds1.toml",
    "i2c/st/lsm9ds1_mag.toml",
    "i2c/st/sths34pf80.toml",
    "i2c/st/stmpe610.toml",
    "i2c/st/stts22h.toml",
    "i2c/st/stusb4500.toml",
    "i2c/st/vl53l0x.toml",
    "i2c/st/vl53l1x.toml",
    "i2c/st/vl53l3cx.toml",
    "i2c/st/vl53l4cd.toml",
    "i2c/st/vl53l5cx.toml",
    "i2c/st/vl6180x.toml",
    "i2c/te/ms5611.toml",
    "i2c/ti/ads1115.toml",
    "i2c/ti/ads7828.toml",
    "i2c/ti/ads7830.toml",
    "i2c/ti/bq25895.toml",
    "i2c/ti/bq27441.toml",
    "i2c/ti/drv2605.toml",
    "i2c/ti/fdc1004.toml",
    "i2c/ti/fdc2214.toml",
    "i2c/ti/hdc1080.toml",
    "i2c/ti/hdc2080.toml",
    "i2c/ti/ina219.toml",
    "i2c/ti/ina226.toml",
    "i2c/ti/ina228.toml",
    "i2c/ti/ina238.toml",
    "i2c/ti/ina260.toml",
    "i2c/ti/ina3221.toml",
    "i2c/ti/lp5562.toml",
    "i2c/ti/opt3001.toml",
    "i2c/ti/opt4048.toml",
    "i2c/ti/tca8418.toml",
    "i2c/ti/tca9548a.toml",
    "i2c/ti/tca9554.toml",
    "i2c/ti/tca9555.toml",
    "i2c/ti/tmag5273.toml",
    "i2c/ti/tmp102.toml",
    "i2c/ti/tmp1075.toml",
    "i2c/ti/tmp116.toml",
    "i2c/ti/tmp117.toml",
    "i2c/titan/tm1637.toml",
    "i2c/ublox/receiver.toml",
    "i2c/vesa/monitor.toml",
    "i2c/vishay/vcnl4010.toml",
    "i2c/vishay/vcnl4040.toml",
    "i2c/vishay/vcnl4200.toml",
    "i2c/vishay/veml6075.toml",
    "i2c/vishay/veml7700.toml",
    "i2c/wolfson/wm8731.toml",
    "i2c/wolfson/wm8960.toml",
    "i2c/wolfson/wm8978.toml",
    "i2c/xpowers/axp192.toml",
    "i2c/xpowers/axp2101.toml",
    "spi/analog/ad7124.toml",
    "spi/analog/ad9833.toml",
    "spi/analog/ad9850.toml",
    "spi/analog/adf4351.toml",
    "spi/analog/ads1118.toml",
    "spi/analog/ads1220.toml",
    "spi/analog/ads1256.toml",
    "spi/analog/ads129x.toml",
    "spi/analog/ads131m0.toml",
    "spi/analog/adxl345.toml",
    "spi/analog/adxl355.toml",
    "spi/analog/adxl362.toml",
    "spi/analog/as5047.toml",
    "spi/analog/ltc6811.toml",
    "spi/analog/max31855.toml",
    "spi/analog/max31856.toml",
    "spi/analog/max31865.toml",
    "spi/analog/max6675.toml",
    "spi/analog/max7219.toml",
    "spi/analog/mcp3008.toml",
    "spi/analog/mcp3208.toml",
    "spi/analog/mcp356x.toml",
    "spi/analog/mcp41010.toml",
    "spi/analog/mcp4131.toml",
    "spi/analog/mcp4922.toml",
    "spi/audio/vs1053.toml",
    "spi/bosch/bma400.toml",
    "spi/bosch/bma423.toml",
    "spi/bosch/bme280.toml",
    "spi/bosch/bme680.toml",
    "spi/bosch/bmi088_accel.toml",
    "spi/bosch/bmi088_gyro.toml",
    "spi/bosch/bmi160.toml",
    "spi/bosch/bmi270.toml",
    "spi/bosch/bmi323.toml",
    "spi/bosch/bmm150.toml",
    "spi/bosch/bmp280.toml",
    "spi/bosch/bmp388.toml",
    "spi/bosch/bmp390.toml",
    "spi/bosch/bmp581.toml",
    "spi/can/mcp2515.toml",
    "spi/can/mcp2518fd.toml",
    "spi/clock/ds1302.toml",
    "spi/clock/ds3234.toml",
    "spi/display/displays.toml",
    "spi/display/max7456.toml",
    "spi/display/tm1638.toml",
    "spi/display/xpt2046.toml",
    "spi/flash/spi_nand.toml",
    "spi/flash/spi_nor.toml",
    "spi/game/playstation.toml",
    "spi/invensense/icm20602.toml",
    "spi/invensense/icm20608.toml",
    "spi/invensense/icm20948.toml",
    "spi/invensense/icm42670.toml",
    "spi/invensense/icm42688.toml",
    "spi/invensense/mpu6000.toml",
    "spi/invensense/mpu6500.toml",
    "spi/invensense/mpu9250.toml",
    "spi/io/ls7366.toml",
    "spi/io/max3421e.toml",
    "spi/io/mcp23s17.toml",
    "spi/led/apa102.toml",
    "spi/led/tlc59711.toml",
    "spi/memory/eeprom.toml",
    "spi/motor/drv83xx.toml",
    "spi/motor/l6470.toml",
    "spi/motor/tmc.toml",
    "spi/net/enc28j60.toml",
    "spi/net/w5500.toml",
    "spi/pixart/pmw3360.toml",
    "spi/pixart/pmw3389.toml",
    "spi/pixart/pmw3901.toml",
    "spi/programming/avr.toml",
    "spi/radio/cc1101.toml",
    "spi/radio/cc2500.toml",
    "spi/radio/dw1000.toml",
    "spi/radio/nrf24l01.toml",
    "spi/radio/rfm69.toml",
    "spi/radio/sx1262.toml",
    "spi/radio/sx1276.toml",
    "spi/radio/sx1280.toml",
    "spi/rfid/mfrc522.toml",
    "spi/rfid/pn532.toml",
    "spi/st/ism330dhcx.toml",
    "spi/st/l3g4200d.toml",
    "spi/st/l3gd20.toml",
    "spi/st/l3gd20h.toml",
    "spi/st/lis2dw12.toml",
    "spi/st/lis2mdl.toml",
    "spi/st/lis331.toml",
    "spi/st/lis3dh.toml",
    "spi/st/lis3mdl.toml",
    "spi/st/lps22df.toml",
    "spi/st/lps22hb.toml",
    "spi/st/lps22hh.toml",
    "spi/st/lps25hb.toml",
    "spi/st/lsm6ds3.toml",
    "spi/st/lsm6dsl.toml",
    "spi/st/lsm6dso.toml",
    "spi/st/lsm6dsv16x.toml",
    "spi/st/lsm9ds1.toml",
    "spi/st/lsm9ds1_mag.toml",
];

const FORMAT: &str = "wireskein-device/1";

#[derive(Debug, Clone)]
struct Header {
    bus: String,
    addresses: Vec<i64>,
}

enum Source {
    Text(&'static str),
    File(PathBuf),
    /// a pack's text given in memory (`device_packs`: the web app's definitions read in the browser)
    Owned(String),
}

struct Entry {
    rel: String,
    header: Header,
    source: Source,
}

/// The packs selected (by path patterns relative to their root: "i2c/**", "!i2c/qst/**"), their tables parsed when
/// first needed.
pub struct PackSet {
    entries: Vec<Entry>,
    full: RefCell<BTreeMap<usize, toml::Table>>,
}

pub(crate) fn int(v: &toml::Value) -> Option<i64> {
    v.as_integer()
}

/// The [device] header of a pack's text, read alone (the tables after it are not parsed).
fn header_of(text: &str) -> Option<Header> {
    let mut sect = String::new();
    let mut inside = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if inside {
                break;
            }
            inside = t == "[device]";
        }
        if inside || t.starts_with("format") {
            sect.push_str(line);
            sect.push('\n');
        }
    }
    let d: toml::Table = toml::from_str(&sect).ok()?;
    if d.get("format").and_then(|v| v.as_str()) != Some(FORMAT) {
        return None;
    }
    let dev = d.get("device")?.as_table()?;
    Some(Header {
        bus: dev.get("bus")?.as_str()?.to_string(),
        addresses: dev
            .get("addresses")
            .and_then(|v| v.as_array())
            .map(|a| a.iter().filter_map(int).collect())
            .unwrap_or_default(),
    })
}

/// A path pattern matching a relative path: "**" any number of folders, "*" and "?" inside one name; "x/**"
/// everything below x.
fn glob(pat: &str, path: &str) -> bool {
    fn seg(p: &[u8], s: &[u8]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some(b'*'), _) => seg(&p[1..], s) || (!s.is_empty() && s[0] != b'/' && seg(p, &s[1..])),
            (Some(b'?'), Some(&c)) if c != b'/' => seg(&p[1..], &s[1..]),
            (Some(&a), Some(&b)) if a == b => seg(&p[1..], &s[1..]),
            _ => false,
        }
    }
    fn parts(p: &[&str], s: &[&str]) -> bool {
        match p.first() {
            None => s.is_empty(),
            Some(&"**") => (0..=s.len()).any(|k| parts(&p[1..], &s[k..])),
            Some(x) => !s.is_empty() && seg(x.as_bytes(), s[0].as_bytes()) && parts(&p[1..], &s[1..]),
        }
    }
    if let Some(dir) = pat.strip_suffix("/**")
        && path.starts_with(&format!("{dir}/"))
    {
        return true;
    }
    let p: Vec<&str> = pat.split('/').collect();
    let s: Vec<&str> = path.split('/').collect();
    parts(&p, &s)
}

fn selected(rel: &str, select: &[String]) -> bool {
    let inc: Vec<&str> = select
        .iter()
        .filter(|x| !x.starts_with('!'))
        .map(|x| x.as_str())
        .collect();
    let inc = if inc.is_empty() { vec!["**"] } else { inc };
    inc.iter().any(|g| glob(g, rel)) && !select.iter().filter_map(|x| x.strip_prefix('!')).any(|g| glob(g, rel))
}

impl PackSet {
    /// WireSkein's own packs, selected.
    pub fn builtin(select: &[String]) -> PackSet {
        let entries = BUILTIN
            .iter()
            .filter(|(rel, _)| selected(rel, select))
            .filter_map(|&(rel, text)| {
                Some(Entry {
                    rel: rel.into(),
                    header: header_of(text)?,
                    source: Source::Text(text),
                })
            })
            .collect();
        PackSet::in_order(entries)
    }

    /// One root's packs in the order Python's `PackSet` tries them: by their paths, folder by folder (Python's
    /// `sorted` of `Path`s: "i2c/a/x.toml" before "i2c/a-b/x.toml").
    fn in_order(mut entries: Vec<Entry>) -> PackSet {
        entries.sort_by(|a, b| a.rel.split('/').cmp(b.rel.split('/')));
        PackSet {
            entries,
            full: Default::default(),
        }
    }

    /// The packs under a directory (<bus>/.../<pack>.toml), selected: their headers read now, their tables later.
    pub fn from_dir(root: &Path, select: &[String]) -> PackSet {
        fn walk(d: &Path, out: &mut Vec<PathBuf>) {
            let Ok(rd) = std::fs::read_dir(d) else { return };
            let mut es: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
            es.sort();
            for p in es {
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "toml") {
                    out.push(p);
                }
            }
        }
        let mut files = vec![];
        walk(root, &mut files);
        let entries = files
            .into_iter()
            .filter_map(|p| {
                let rel = p.strip_prefix(root).ok()?.to_string_lossy().replace('\\', "/");
                if !selected(&rel, select) {
                    return None;
                }
                let header = header_of(&std::fs::read_to_string(&p).ok()?)?;
                // the bus must be the top folder's
                (rel.split('/').next() == Some(header.bus.as_str())).then_some(Entry {
                    rel,
                    header,
                    source: Source::File(p),
                })
            })
            .collect();
        PackSet::in_order(entries)
    }

    /// The packs a caller picks (Python's `_upper._device_packs`): WireSkein's own and those under each directory
    /// (a definitions directory's `devices/`), all selected by the same patterns; no patterns (or none given) is
    /// "**", every pack. They are tried as Python's `PackSets` tries them: WireSkein's first, then each directory's
    /// in the order given, each root's by its paths.
    pub fn chosen<P: AsRef<Path>>(select: &[String], dirs: &[P]) -> PackSet {
        let all = ["**".to_string()];
        let select = if select.is_empty() { &all[..] } else { select };
        let mut set = PackSet::builtin(select);
        for d in dirs {
            set.entries.extend(PackSet::from_dir(d.as_ref(), select).entries);
        }
        set
    }

    /// Packs given as texts by their paths relative to a root (`<bus>/.../<pack>.toml`), selected, in the order
    /// [`PackSet::from_dir`] tries a directory's: a definitions directory read somewhere without a disk (the web app).
    /// A text that is no pack, or whose bus is not its top folder's, is left out.
    pub fn from_texts(files: &[(String, String)], select: &[String]) -> PackSet {
        let entries = files
            .iter()
            .filter(|(rel, _)| rel.ends_with(".toml") && selected(rel, select))
            .filter_map(|(rel, text)| {
                let header = header_of(text)?;
                (rel.split('/').next() == Some(header.bus.as_str())).then(|| Entry {
                    rel: rel.clone(),
                    header,
                    source: Source::Owned(text.clone()),
                })
            })
            .collect();
        PackSet::in_order(entries)
    }

    /// The packs a hints object names (`analyze`'s): `devices` the patterns (Python's `hints["devices"]`),
    /// `device_dirs` the directories of packs beside WireSkein's (each definitions directory's `devices/`),
    /// `device_packs` packs given as texts after those (`[{"rel": "i2c/acme/x.toml", "text": ...}]`, each list
    /// of them a root of its own: `[[...], [...]]` or one list). None given: every built-in pack, as before.
    pub fn from_hints(hints: &Value) -> PackSet {
        let strs = |x: &Value| -> Vec<String> {
            x.as_array()
                .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
                .unwrap_or_default()
        };
        let select = strs(&hints["devices"]);
        let mut set = PackSet::chosen(&select, &strs(&hints["device_dirs"]));
        let all = ["**".to_string()];
        let select = if select.is_empty() { &all[..] } else { &select[..] };
        for root in device_pack_roots(&hints["device_packs"]) {
            set.entries.extend(PackSet::from_texts(&root, select).entries);
        }
        set
    }

    /// The packs' paths (relative to their roots), in the order they are tried.
    pub fn names(&self) -> Vec<&str> {
        self.entries.iter().map(|e| e.rel.as_str()).collect()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn pack(&self, k: usize) -> Option<toml::Table> {
        let e = &self.entries[k];
        if let Some(t) = self.full.borrow().get(&k) {
            return Some(t.clone());
        }
        let text = match &e.source {
            Source::Text(t) => t.to_string(),
            Source::File(p) => std::fs::read_to_string(p).ok()?,
            Source::Owned(t) => t.clone(),
        };
        let mut t: toml::Table = toml::from_str(&text).ok()?;
        t.insert("_file".into(), toml::Value::String(e.rel.clone()));
        // (`like`: one of WireSkein's own packs, its tables taken where this one has none: a part on another bus)
        let like = device(&t).get("like").and_then(|v| v.as_str());
        let like = like.and_then(|l| BUILTIN.iter().find(|(rel, _)| *rel == l));
        if let Some(more) = like.and_then(|(_, text)| toml::from_str::<toml::Table>(text).ok()) {
            for (k, v) in more {
                t.entry(k).or_insert(v);
            }
        }
        self.full.borrow_mut().insert(k, t.clone());
        Some(t)
    }

    /// The I2C packs of any of these addresses, in the order the packs are tried.
    fn i2c(&self, addresses: &BTreeSet<i64>) -> Vec<toml::Table> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.header.bus == "i2c" && e.header.addresses.iter().any(|a| addresses.contains(a)))
            .filter_map(|(k, _)| self.pack(k))
            .collect()
    }

    fn bus(&self, bus: &str) -> Vec<toml::Table> {
        self.entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.header.bus == bus)
            .filter_map(|(k, _)| self.pack(k))
            .collect()
    }
}

/// `device_packs` of a hints object as its roots, each its packs' (path, text).
fn device_pack_roots(v: &Value) -> Vec<Vec<(String, String)>> {
    let one = |a: &Value| -> Option<(String, String)> {
        Some((a["rel"].as_str()?.to_string(), a["text"].as_str()?.to_string()))
    };
    let Some(list) = v.as_array() else { return vec![] };
    if list.iter().all(|x| x.is_array()) {
        list.iter()
            .map(|r| r.as_array().into_iter().flatten().filter_map(one).collect())
            .collect()
    } else {
        vec![list.iter().filter_map(one).collect()]
    }
}

/// The bus a device pack's text says it is for (its [device] header), or None when it is not a pack.
pub fn pack_bus(text: &str) -> Option<String> {
    header_of(text).map(|h| h.bus)
}

/// A device pack's match.
#[derive(Debug, Clone)]
pub struct Match {
    pub device: String,
    pub level: &'static str,
    pub evidence: Map<String, Value>,
    pub messages: Vec<Value>,
}

pub(crate) fn crc8(data: &[u8], poly: u8, init: u8) -> u8 {
    let mut c = init;
    for &b in data {
        c ^= b;
        for _ in 0..8 {
            c = if c & 0x80 != 0 { (c << 1) ^ poly } else { c << 1 };
        }
    }
    c
}

/// An I2C transaction as the packs read it.
#[derive(Clone)]
pub struct Tx {
    pub s: Value,
    pub e: Value,
    pub addr: i64,
    pub read: Option<bool>,
    pub ack: bool,
    pub bytes: Vec<u8>,
}

pub(crate) fn device(p: &toml::Table) -> &toml::Table {
    p.get("device").and_then(|v| v.as_table()).expect("a pack's [device]")
}

pub(crate) fn list<'a>(p: &'a toml::Table, k: &str) -> Vec<&'a toml::Table> {
    p.get(k)
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_table()).collect())
        .unwrap_or_default()
}

pub(crate) fn get_i(t: &toml::Table, k: &str, d: i64) -> i64 {
    t.get(k).and_then(int).unwrap_or(d)
}

pub(crate) fn be(b: &[u8]) -> i64 {
    b.iter().fold(0i64, |a, &x| (a << 8) | x as i64)
}

fn addresses(d: &toml::Table) -> Vec<i64> {
    d.get("addresses")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(int).collect())
        .unwrap_or_default()
}

pub(crate) fn name(d: &toml::Table) -> String {
    d.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string()
}

fn get_f(t: &toml::Table, k: &str, d: f64) -> f64 {
    let v = t.get(k);
    v.and_then(|v| v.as_float().or(int(v).map(|i| i as f64))).unwrap_or(d)
}

/// A number written at so many bytes ([[value]]'s `type`), as it is or a float in two words with a check after each.
fn number(kind: &str, b: &[u8]) -> Option<f64> {
    if kind == "f32crc" {
        let v = f32::from_be_bytes([*b.first()?, *b.get(1)?, *b.get(3)?, *b.get(4)?]);
        return v.is_finite().then_some(f64::from(v));
    }
    raw(kind, b).map(|v| v as f64)
}

/// A whole number at so many bytes.
fn raw(kind: &str, b: &[u8]) -> Option<i64> {
    let two = || Some([*b.first()?, *b.get(1)?]);
    Some(match kind {
        "u8" => *b.first()? as i64,
        "s8" => *b.first()? as i8 as i64,
        "u16" => u16::from_be_bytes(two()?) as i64,
        "s16" => i16::from_be_bytes(two()?) as i64,
        "u16le" => u16::from_le_bytes(two()?) as i64,
        "s16le" => i16::from_le_bytes(two()?) as i64,
        // (twenty bits, at the top or at the bottom of three bytes)
        "u20" => be(b.get(..3)?) >> 4,
        "u20low" => be(b.get(..3)?) & 0xF_FFFF,
        "u24le" => be(&[*b.get(2)?, b[1], b[0]]),
        "s24" => (be(b.get(..3)?) << 40) >> 40,
        // (the lowest seven: a bit of another meaning above them)
        "u7" => i64::from(b.first()? & 0x7F),
        // (the highest thirteen bits)
        "u13hi" => u16::from_be_bytes(two()?) as i64 >> 3,
        // (the lowest thirteen, signed)
        "s13" => ((u16::from_be_bytes(two()?) << 3) as i16 >> 3) as i64,
        _ => return None,
    })
}

/// What an answer's bytes are worth ([[value]]: raw * scale / per + offset, in its unit), and in words; of: the command
/// answered, or the register read from, `step` bytes each (a read goes on into the next ones).
pub(crate) fn values(p: &toml::Table, of: i64, b: &[u8], step: Option<i64>, written: bool) -> (Vec<Value>, String) {
    let (mut out, mut said) = (vec![], vec![]);
    let told = |v: &&toml::Table| !written || v.get("written").and_then(|x| x.as_bool()).unwrap_or(false);
    for v in list(p, "value").into_iter().filter(told) {
        let text = |k: &str, d: &'static str| v.get(k).and_then(|x| x.as_str()).unwrap_or(d).to_string();
        let ats = v
            .get("of")
            .and_then(|x| x.as_array())
            .into_iter()
            .flatten()
            .filter_map(int);
        let at = ats.filter_map(|x| match step {
            Some(step) => Some((x - of) * step),
            None => (x == of).then_some(0),
        });
        let kind = text("type", "u16");
        let read = |at: i64| number(&kind, b.get(usize::try_from(at + get_i(v, "at", 0)).ok()?..)?);
        let Some(n) = at.filter_map(read).next() else { continue };
        let got = n * get_f(v, "scale", 1.0) / get_f(v, "per", 1.0) + get_f(v, "offset", 0.0);
        let shown = format!("{got:.0$}", get_i(v, "digits", 0).clamp(0, 9) as usize);
        let (name, unit) = (text("name", ""), text("unit", ""));
        said.push(format!("{name} {shown} {unit}").trim_end().to_string());
        out.push(json!({"name": name, "value": shown.parse::<f64>().unwrap_or(got), "unit": unit}));
    }
    (out, said.join(", "))
}

/// A clock's register, binary coded decimal ([clock]'s `order`): the bits that count, the least and the most.
pub(crate) fn clock_range(k: &str) -> Option<(u8, u8, u8)> {
    Some(match k {
        "second" | "minute" => (0x7F, 0, 59),
        "hour" => (0x3F, 0, 23),
        "weekday" => (0x07, 0, 7),
        "day" => (0x3F, 1, 31),
        "month" => (0x1F, 1, 12),
        "year" => (0xFF, 0, 99),
        _ => return None,
    })
}

/// The time a clock's registers tell; None where one of them tells none.
pub(crate) fn time(b: &[u8], order: &[&str]) -> Option<String> {
    let mut got = BTreeMap::new();
    for (&x, &k) in b.iter().zip(order) {
        let (bits, least, most) = clock_range(k)?;
        let half = k == "hour" && x & 0x40 != 0; // (of twelve hours: bit 5 is the afternoon's)
        let v = x & if half { 0x1F } else { bits };
        let n = (v >> 4) * 10 + (v & 15);
        if v & 15 > 9 || !(least..=most).contains(&n) || half && !(1..=12).contains(&n) {
            return None;
        }
        let afternoon = if x & 0x20 != 0 { 12 } else { 0 };
        got.insert(k, if half { n % 12 + afternoon } else { n });
    }
    let at = |k: &str| got.get(k).copied();
    Some(format!(
        "20{:02}-{:02}-{:02} {:02}:{:02}:{:02}",
        at("year")?,
        at("month")?,
        at("day")?,
        at("hour")?,
        at("minute")?,
        at("second")?
    ))
}

/// Bytes as they are written in a sentence.
pub(crate) fn spaced(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

/// So many times as long as the command took, at least, a part of one-byte commands is waited for.
const WAITED: i64 = 4;

fn i2c_command_table(p: &toml::Table, addr: i64, txs: &[Tx]) -> Option<Match> {
    let d = device(p);
    let cb = get_i(d, "command_bytes", 2) as usize;
    // (under a `mask`, the other bits are what it is told)
    let (masked, exact): (Vec<_>, Vec<_>) = list(p, "command").into_iter().partition(|c| c.contains_key("mask"));
    let table: BTreeMap<i64, &toml::Table> = exact.into_iter().map(|c| (get_i(c, "code", -1), c)).collect();
    let find = |code: i64| {
        let under = |c: &&&toml::Table| code & get_i(c, "mask", -1) == get_i(c, "code", -1);
        table.get(&code).or_else(|| masked.iter().find(under)).copied()
    };
    let crc = d.get("crc").and_then(|v| v.as_table());
    let (mut known, mut unknown, mut passed, mut failed, mut again) = (0, 0, 0, 0, 0);
    let mut msgs = vec![];
    let mut pending: Option<&toml::Table> = None;
    // (whether each answer is as long as this part's, and a command of one byte is given time to be done, as no
    // register read is: then a part whose checks all fail is this one still)
    let tick = |v: &Value| v.as_i64().unwrap_or(0);
    let (mut its_own, mut told) = (true, (0, 0));
    for t in txs.iter().filter(|t| t.addr == addr) {
        let b = &t.bytes;
        if t.read == Some(false) && b.len() >= cb {
            told = (tick(&t.s), tick(&t.e));
            let code = be(&b[..cb]);
            // (where words go with a check, a command's own do too: other bytes after it are another chip's)
            let args = b.len() - cb;
            let whole = |c: &toml::Table| match c.get("args").and_then(int) {
                Some(n) => args as i64 == n,
                None => crc.is_none_or(|c| args.is_multiple_of(get_i(c, "word", 2) as usize + 1)),
            };
            match find(code).filter(|c| whole(c)) {
                None => {
                    unknown += 1;
                    let name = format!("0x{code:0w$x}", w = 2 * cb);
                    let text = format!("unknown command {name}");
                    msgs.push(json!({"s": t.s, "e": t.e, "command": name, "known": false, "text": text}));
                    pending = None;
                }
                Some(c) => {
                    known += 1;
                    let mut text = name(c);
                    if b.len() > cb {
                        text += &format!(": {}", spaced(&b[cb..]));
                    }
                    msgs.push(json!({"s": t.s, "e": t.e, "command": name(c), "text": text}));
                    pending = (get_i(c, "response", 0) > 0).then_some(c);
                }
            }
        } else if t.read == Some(true)
            && !b.is_empty()
            && let Some(c) = pending
        {
            let want = get_i(c, "response", 0) as usize;
            its_own &= b.len() == want && (cb > 1 || tick(&t.s) - told.1 >= WAITED * (told.1 - told.0));
            let mut crc_ok = Value::Null;
            // (one may stop before the end: what came is checked and read)
            let mut checked = false;
            if let Some(cr) = crc.filter(|_| b.len() <= want) {
                let w = get_i(cr, "word", 2).max(1) as usize;
                let (poly, init) = (get_i(cr, "poly", 0x31) as u8, get_i(cr, "init", 0xFF) as u8);
                let words = b.chunks_exact(w + 1);
                let (n, good) = (words.len(), words.filter(|x| crc8(&x[..w], poly, init) == x[w]).count());
                if n > 0 {
                    checked = true;
                    passed += good;
                    failed += n - good;
                    crc_ok = json!(good == n);
                }
            }
            let bad = crc_ok == json!(false);
            let (vals, said) = if bad {
                Default::default()
            } else {
                values(p, get_i(c, "code", -1), b, None, false)
            };
            // (it measures on: each read, one more answer; else it was asked whether it is ready)
            if c.get("again").and_then(|v| v.as_bool()) == Some(true) {
                again += usize::from(b.len() == want);
            } else if !vals.is_empty() || checked || b.len() >= want {
                pending = None;
            }
            let said = if vals.is_empty() { spaced(b) } else { said };
            let text = format!("{}: {said}{}", name(c), if bad { ", wrong CRC" } else { "" });
            let mut m = json!({"s": t.s, "e": t.e, "response_to": name(c), "bytes": crate::pulse::hex(b),
                               "crc_ok": crc_ok, "text": text});
            if !vals.is_empty() {
                m["values"] = vals.into();
            }
            msgs.push(m);
        }
    }
    if known + unknown == 0 {
        return None;
    }
    let level = if passed >= 2 && failed == 0 {
        "identified"
    } else if passed == 0 && failed >= 3 {
        // (answers whose checks fail, every one: another chip's, its command the same - or two of this one at once)
        if its_own && unknown == 0 {
            "consistent"
        } else {
            "address_only"
        }
    } else if (known + again >= 3 || passed > 0 && failed == 0) && known as f64 / (known + unknown) as f64 >= 0.8 {
        "consistent"
    } else {
        "address_only"
    };
    let ev = json!({"known_commands": known, "unknown_commands": unknown, "crc_passed": passed, "crc_failed": failed});
    Some(Match {
        device: name(d),
        level,
        evidence: ev.as_object().unwrap().clone(),
        messages: msgs,
    })
}

const ASLEEP: &str = ", all 0: still asleep";
const STOPPED: &str = ", the clock had stopped: not the right time";
const FIXED_BITS: u32 = 16; // a part with no identity: so many bits of its registers as they must be, at least

/// A register of a map, its name (those told once for `count` of them, every `every`, each by itself).
type Registers<'a> = BTreeMap<i64, (String, &'a toml::Table)>;

fn registers(p: &toml::Table) -> Registers<'_> {
    let mut out = BTreeMap::new();
    for r in list(p, "register") {
        let (n, name) = (get_i(r, "count", 1), name(r));
        for k in 0..n.clamp(0, 256) {
            let name = if n > 1 { format!("{name}{k}") } else { name.clone() };
            out.insert(get_i(r, "address", -1) + k * get_i(r, "every", 1), (name, r));
        }
    }
    out
}

/// The bits of a part's registers that must be so: those never set (`clear`), a setting that is its usual one (`usual`).
/// A part with no identity is told by them, where all it is asked is its own.
struct Fixed<'a> {
    regs: &'a Registers<'a>,
    step: usize,
    wanted: bool,
    bits: BTreeMap<(i64, Vec<u8>), u32>,
    strange: usize,
    wrong: i64,
}

impl<'a> Fixed<'a> {
    fn new(regs: &'a Registers<'a>, step: usize) -> Self {
        let wanted = regs
            .values()
            .any(|(_, r)| r.contains_key("clear") || r.contains_key("usual"));
        Fixed {
            regs,
            step,
            wanted,
            bits: BTreeMap::new(),
            strange: 0,
            wrong: 0,
        }
    }

    fn add(&mut self, reg: i64, b: &[u8]) {
        let mut x = 0;
        while x < b.len() {
            let at = reg + (x / self.step) as i64;
            let r = self.regs.get(&at).map(|r| r.1);
            // (none: as many as there are)
            let size = match r.map_or(self.step as i64, |r| get_i(r, "bytes", self.step as i64)) {
                n if n > 0 => n as usize,
                _ => b.len() - x,
            };
            let v = &b[x..(x + size).min(b.len())];
            let clear = r
                .and_then(|r| u64::from_str_radix(r.get("clear")?.as_str()?, 16).ok())
                .unwrap_or(0);
            let usual = r.and_then(|r| r.get("usual")?.as_array());
            let hex = crate::pulse::hex(v);
            if r.is_none() || v.len() < size {
                self.strange += 1;
            } else if clear != 0 && v.iter().fold(0, |a, &x| a << 8 | x as u64) & clear != 0 {
                self.wrong += 1;
            } else if usual.is_some_and(|u| u.iter().any(|u| u.as_str() == Some(&hex))) {
                self.bits.insert((at, vec![]), 8 * size as u32 + 8); // (its number as well)
            } else if v.iter().any(|&x| x != 0) {
                // (nothing at all is anyone's)
                self.bits.insert((at, v.to_vec()), clear.count_ones());
            }
            x += size;
        }
    }

    fn sum(&self) -> u32 {
        self.bits.values().sum()
    }

    fn tells(&self) -> bool {
        self.strange == 0 && self.wrong == 0 && self.sum() >= FIXED_BITS
    }
}

fn i2c_register_map(p: &toml::Table, addr: i64, txs: &[Tx]) -> Option<Match> {
    let d = device(p);
    let pb = get_i(d, "pointer_bytes", 1) as usize;
    let regs = registers(p);
    let step = get_i(d, "register_bytes", 1).max(1);
    // (bytes with nothing in them before what is read)
    let skip = get_i(d, "skip", 0).max(0) as usize;
    // {(register, its bytes): the values that are this part's}
    let mut ident: BTreeMap<(i64, usize), BTreeSet<i64>> = BTreeMap::new();
    for i in list(p, "identify") {
        let size = get_i(i, "bytes", step).max(1) as usize;
        let of = ident.entry((get_i(i, "register", -1), size)).or_default();
        of.insert(get_i(i, "value", -1));
    }
    let on = |k: &str| d.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    let (pec, stays) = (on("pec"), on("stays"));
    let (mut fixed, mut passed, mut failed) = (Fixed::new(&regs, step as usize), 0, 0);
    let mut check = |head: &[u8], b: &[u8]| {
        let mut all = head.to_vec();
        all.extend(&b[..b.len() - 1]);
        if crc8(&all, 0x07, 0) == b[b.len() - 1] {
            passed += 1;
        } else {
            failed += 1;
        }
    };
    let clock = p.get("clock").and_then(|v| v.as_table());
    let order: Vec<&str> = (clock.and_then(|c| c.get("order")?.as_array()).into_iter().flatten())
        .filter_map(|x| x.as_str())
        .collect();
    let (mut times, mut strange) = (0, 0);
    // the time, where this access ends with it (a longer one is no clock's: a memory's page)
    let mut told = |m: &mut Value, reg: i64, b: &[u8], what: &str| {
        let at = clock.and_then(|c| usize::try_from(get_i(c, "first", 0) - reg).ok());
        let Some(at) = at.filter(|at| b.len() == at + order.len()) else {
            return;
        };
        match time(&b[at..], &order) {
            Some(got) => {
                times += 1;
                m["text"] = format!("{what}: {got}").into();
                m["time"] = got.into();
            }
            None => strange += 1,
        }
    };
    // (the bits of its registers that say it had stopped since it was set: no battery, say. Set here, they are only not
    // cleared yet)
    let mut set = false;
    let stopped: Vec<(i64, i64)> = (clock.and_then(|c| c.get("stopped")?.as_array()).into_iter().flatten())
        .filter_map(|x| Some((x.get(0)?.as_integer()?, x.get(1)?.as_integer()?)))
        .collect();
    let had_stopped = |reg: i64, b: &[u8]| {
        let bits = |r: i64| {
            usize::try_from(r - reg)
                .ok()
                .and_then(|k| b.get(k))
                .map_or(0, |&x| x as i64)
        };
        stopped.iter().any(|&(r, mask)| bits(r) & mask != 0)
    };
    // (a part that measures nothing until it is told to: the register that wakes it, and where its measurements are)
    let sleeps = p.get("asleep").and_then(|v| v.as_table());
    let mut woken = false;
    let wakes = |reg: i64, b: &[u8]| {
        let z = sleeps?;
        let at = usize::try_from(get_i(z, "register", -1) - reg).ok()?;
        Some(*b.get(at)? as i64 & get_i(z, "bits", 0) != get_i(z, "value", 0))
    };
    let reg_name = |r: i64| {
        regs.get(&r)
            .map(|r| r.0.clone())
            .unwrap_or_else(|| format!("0x{r:02x}"))
    };
    let (mut hits, mut misses, mut accesses) = (0, 0, 0);
    let mut msgs = vec![];
    // (`stays`: read again, the same register, its number need not be sent)
    let mut ptr: Option<i64> = stays.then_some(0);
    for t in txs.iter().filter(|t| t.addr == addr) {
        let b = &t.bytes;
        if t.read == Some(false) && b.len() == pb {
            ptr = Some(be(b));
        } else if t.read == Some(false) && b.len() > pb {
            let reg = be(&b[..pb]);
            accesses += 1;
            let (name, all, mut b) = (reg_name(reg), b, &b[pb..]);
            // (the last byte checks the rest, the address too)
            if pec && b.len() == step as usize + 1 {
                check(&[2 * addr as u8], all);
                b = &b[..step as usize];
            }
            fixed.add(reg, b);
            let (vals, said) = values(p, reg, b, Some(step), true);
            let mut text = format!("write {name}: {}", spaced(&all[pb..]));
            if !vals.is_empty() {
                text += &format!(" ({said})");
            }
            let mut m =
                json!({"s": t.s, "e": t.e, "write": name, "value": crate::pulse::hex(&all[pb..]), "text": text});
            if !vals.is_empty() {
                m["values"] = vals.into();
            }
            told(&mut m, reg, b, "set the time");
            set |= m.get("time").is_some();
            woken = wakes(reg, b).unwrap_or(woken);
            msgs.push(m);
        } else if t.read == Some(true)
            && let Some(b) = b.get(skip..).filter(|b| !b.is_empty())
            && let Some(pt) = ptr
        {
            accesses += 1;
            for (&(reg, size), of) in &ident {
                // (its whole register: a maker's many parts begin alike)
                if reg == pt
                    && let Some(b) = b.get(..size)
                {
                    if of.contains(&be(b)) {
                        hits += 1;
                    } else {
                        misses += 1;
                    }
                }
            }
            if pec && b.len() == step as usize + 1 {
                let mut head = vec![2 * addr as u8];
                head.extend(&pt.to_be_bytes()[8 - pb.min(8)..]);
                head.push(2 * addr as u8 + 1);
                check(&head, b);
            }
            fixed.add(pt, if pec { &b[..b.len().min(step as usize)] } else { b });
            let (name, (vals, said)) = (reg_name(pt), values(p, pt, b, Some(step), false));
            let mut text = format!("read {name}: {}", spaced(b));
            if !vals.is_empty() {
                text += &format!(" ({said})");
            }
            let mut m = json!({"s": t.s, "e": t.e, "read": name, "value": crate::pulse::hex(b), "text": text});
            if !vals.is_empty() {
                m["values"] = vals.into();
            }
            told(&mut m, pt, b, "read the time");
            woken = wakes(pt, b).unwrap_or(woken);
            let of = |k: &str| sleeps.map_or(-1, |z| get_i(z, k, -1));
            let measured = of("first") <= pt && pt + b.len() as i64 - 1 <= of("last") && b.len() >= 6;
            if !woken && measured && b.iter().all(|&x| x == 0) {
                m["text"] = format!("{}{ASLEEP}", m["text"].as_str().unwrap_or("")).into();
                m["asleep"] = true.into();
            }
            if !set && had_stopped(pt, b) {
                m["text"] = format!("{}{STOPPED}", m["text"].as_str().unwrap_or("")).into();
                m["stopped"] = true.into();
            }
            msgs.push(m);
            ptr = ptr.filter(|_| stays);
        }
    }
    if accesses == 0 {
        return None;
    }
    let level = if hits >= 1 && misses == 0 || passed >= 2 && failed == 0 {
        "identified"
    } else if times > 0 && strange == 0 || fixed.tells() {
        "consistent"
    } else {
        "address_only"
    };
    let mut ev = json!({"identity_hits": hits, "identity_misses": misses, "accesses": accesses});
    if clock.is_some() {
        ev["times"] = times.into();
        ev["not_times"] = strange.into();
    }
    if pec {
        ev["crc_passed"] = passed.into();
        ev["crc_failed"] = failed.into();
    }
    // (bits that are otherwise: another part)
    if fixed.wanted {
        ev["identity_misses"] = (misses + fixed.wrong).into();
        ev["fixed_bits"] = fixed.sum().into();
    }
    Some(Match {
        device: name(d),
        level,
        evidence: ev.as_object().unwrap().clone(),
        messages: msgs,
    })
}

/// Identified packs whose evidence is the same (SHT30 / SHT31) are one claim, "one of these".
fn merge_indistinguishable(ms: Vec<Match>) -> Vec<Match> {
    let (ident, mut keep): (Vec<Match>, Vec<Match>) = ms.into_iter().partition(|m| m.level == "identified");
    let mut groups: Vec<(String, Vec<Match>)> = vec![];
    for m in ident {
        let key: Vec<(String, String)> = m
            .evidence
            .iter()
            .filter(|(k, _)| *k != "pack")
            .map(|(k, v)| (k.clone(), v.to_string()))
            .collect();
        let key = format!("{key:?}");
        match groups.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.1.push(m),
            None => groups.push((key, vec![m])),
        }
    }
    for (_, g) in groups {
        if g.len() == 1 {
            keep.extend(g);
        } else {
            let mut names: Vec<String> = g.iter().map(|m| m.device.clone()).collect();
            names.sort();
            let mut ev = g[0].evidence.clone();
            ev.insert("indistinguishable".into(), json!(names));
            ev.insert(
                "pack".into(),
                json!(g.iter().map(|m| m.evidence["pack"].clone()).collect::<Vec<_>>()),
            );
            keep.push(Match {
                device: names.join(" | "),
                level: "identified",
                evidence: ev,
                messages: g[0].messages.clone(),
            });
        }
    }
    keep
}

/// How much of what was asked at an address a part has (its registers, its commands); None: it is not this part, its
/// identity was read and is another.
fn fit(m: &Match) -> Option<f64> {
    if m.evidence.get("identity_misses").and_then(|v| v.as_i64()).unwrap_or(0) > 0 {
        return None;
    }
    let asked: Vec<&str> = (m.messages.iter())
        .filter_map(|x| ["read", "write", "command"].iter().find_map(|k| x.get(k)?.as_str()))
        .collect();
    let has = asked.iter().filter(|n| !n.starts_with("0x")).count();
    Some(has as f64 / asked.len().max(1) as f64)
}

/// The packs on an I2C bus's transactions (`on_one_bus`), those behind a switch each on its channel.
pub fn match_i2c(txs: &[Tx], packs: &PackSet) -> Vec<Match> {
    let out = on_one_bus(txs, packs);
    let switches: BTreeSet<i64> = (out.iter().filter(|m| m.evidence.contains_key("channels")))
        .filter_map(|m| m.evidence["address"].as_i64())
        .collect();
    if switches.is_empty() {
        return out;
    }
    crate::i2cparts::behind(out, &switches, txs, |ts| on_one_bus(ts, packs))
}

/// The packs on an I2C bus's transactions: identified / consistent ones are claims; packs that only share an address
/// one candidate list per address.
fn on_one_bus(txs: &[Tx], packs: &PackSet) -> Vec<Match> {
    // (a chip framed as I2C is, with no address: what it says is its own, whether the chip answers or not)
    for p in packs.i2c(&txs.iter().map(|t| t.addr).collect()) {
        if kind(&p) == TM1637
            && let Some(mut m) = crate::tm1637::read(&name(device(&p)), txs)
        {
            m.evidence.insert("pack".into(), json!(p["_file"].as_str()));
            return vec![m];
        }
    }
    let seen: BTreeSet<i64> = txs.iter().filter(|t| t.ack).map(|t| t.addr).collect();
    let mut claims = vec![];
    let mut cands: BTreeMap<i64, Vec<(f64, String)>> = BTreeMap::new();
    for p in packs.i2c(&seen) {
        let d = device(&p);
        let (kind, addrs) = (kind(&p), addresses(d));
        if let Some(&(_, read)) = FRAMED.iter().find(|x| x.0 == kind) {
            for &a in seen.iter().filter(|a| addrs.contains(a)) {
                if let Some(mut m) = read(&name(d), a, txs) {
                    m.evidence.insert("pack".into(), json!(p["_file"].as_str()));
                    claims.push(m);
                }
            }
            continue;
        }
        if [HD44780, OLED, ADS1115, EEPROM, SWITCH, HT16K33].contains(&kind) {
            for &a in seen.iter().filter(|a| addrs.contains(a)) {
                let maybe = kind == ADS1115 || kind == EEPROM;
                let m = match kind {
                    OLED => crate::oled::read(a, txs).ok_or(maybe),
                    ADS1115 => crate::ads1115::read(&name(d), a, txs).ok_or(maybe),
                    EEPROM => crate::eeprom::read(a, txs).ok_or(maybe),
                    SWITCH => crate::i2cparts::switch(&name(d), a, txs),
                    HT16K33 => crate::i2cparts::ht16k33(&name(d), a, txs),
                    _ => crate::lcd::read(&name(d), a, txs).ok_or(maybe),
                };
                match m {
                    Ok(mut m) => {
                        m.evidence.insert("pack".into(), json!(p["_file"].as_str()));
                        claims.push(m);
                    }
                    Err(true) => cands.entry(a).or_default().push((0.0, name(d))),
                    Err(false) => {}
                }
            }
            continue;
        }
        if kind == TM1637 {
            continue;
        }
        // (each address by itself: two of a part on one bus are two)
        for &a in seen.iter().filter(|a| addrs.contains(a)) {
            let m = if kind == "command_table" {
                i2c_command_table(&p, a, txs)
            } else {
                i2c_register_map(&p, a, txs)
            };
            let Some(mut m) = m else { continue };
            if m.level == "address_only" {
                if let Some(fit) = fit(&m) {
                    cands.entry(a).or_default().push((fit, m.device.clone()));
                }
                continue;
            }
            m.evidence.insert("address".into(), json!(a));
            m.evidence.insert("pack".into(), json!(p["_file"].as_str()));
            claims.push(m);
        }
    }
    // (a check tells whose rules it follows, not which part: one that gave its identity, then what has all that is asked)
    let tells = |m: &Match| {
        let checked = m.level == "identified" && m.evidence.contains_key("crc_passed");
        let hits = m.evidence.get("identity_hits").filter(|_| checked)?.as_i64()?;
        Some((m.evidence["address"].as_i64(), hits > 0, fit(m).unwrap_or(0.0)))
    };
    let told: Vec<_> = claims.iter().filter_map(tells).collect();
    claims.retain(|m| match tells(m) {
        Some((at, hit, fit)) => !told.iter().any(|t| t.0 == at && (t.1, t.2) > (hit, fit)),
        None => true,
    });
    // (a part told surely: no other whose use fits as well)
    let sure = |m: &Match| m.level == "identified";
    let known: BTreeSet<Option<i64>> = claims
        .iter()
        .filter(|m| sure(m))
        .map(|m| m.evidence["address"].as_i64())
        .collect();
    claims.retain(|m| sure(m) || !known.contains(&m.evidence["address"].as_i64()));
    let mut out = merge_indistinguishable(claims);
    let known: BTreeSet<Option<i64>> = out.iter().map(|m| m.evidence["address"].as_i64()).collect();
    // (what it is, is told: no list of what else has its address)
    for a in seen.into_iter().filter(|a| !known.contains(&Some(*a))) {
        // (what fits best first)
        let mut names = cands.remove(&a).unwrap_or_default();
        names.sort_by(|x, y| y.0.total_cmp(&x.0).then_with(|| x.1.cmp(&y.1)));
        let names: Vec<String> = names.into_iter().map(|x| x.1).collect();
        if !names.is_empty() {
            out.push(Match {
                device: "candidates".into(),
                level: "address_only",
                evidence: json!({"address": a, "chips": names}).as_object().unwrap().clone(),
                messages: vec![],
            });
        }
    }
    out
}

/// The kinds of the packs that have a reader of their own (`tm1637`, `lcd`, `oled`, `ads1115`, `eeprom`, `i2cparts`, `display`).
const TM1637: &str = "tm1637";
const HD44780: &str = "hd44780";
const OLED: &str = "oled";
const ADS1115: &str = "ads1115";
const EEPROM: &str = "eeprom";
const SWITCH: &str = "switch";
const HT16K33: &str = "ht16k33";
const DISPLAY: &str = "display";
const MAX7219: &str = "max7219";

type Framed = fn(&str, i64, &[Tx]) -> Option<Match>;

/// Those told by frames or commands of their own (`i2cframes`, `i2cmore`, `i2csmbus`, `i2chub`).
const FRAMED: [(&str, Framed); 18] = [
    ("pn532", crate::i2cframes::pn532),
    ("key_chip", crate::i2cframes::key_chip),
    ("satellites", crate::i2cframes::satellites),
    ("onewire_bridge", crate::i2cframes::onewire_bridge),
    ("thermometer_modbus", crate::i2cmore::thermometer_modbus),
    ("adc_settings", crate::i2cmore::adc_settings),
    ("adc_dac", crate::i2cmore::adc_dac),
    ("adc_commands", crate::i2cmore::adc_commands),
    ("dac_four", crate::i2cmore::dac_four),
    ("barometer", crate::i2cmore::barometer),
    ("radio", crate::i2cmore::radio),
    ("radio_ring", crate::i2cmore::radio_ring),
    ("heat_camera", crate::i2cmore::heat_camera),
    ("audio_nine_bits", crate::i2cmore::audio_nine_bits),
    ("plain_port", crate::i2cmore::plain_port),
    ("power_supply", crate::i2csmbus::power_supply),
    ("monitor", crate::i2csmbus::monitor),
    ("motion_hub", crate::i2chub::motion_hub),
];

pub(crate) fn kind(p: &toml::Table) -> &str {
    device(p).get("kind").and_then(|v| v.as_str()).unwrap_or("")
}

/// A display on an SPI bus, by what it is told (`display`), where its pack is wanted.
pub fn displays(layers: &Map<String, Value>, params: &Map<String, Value>, packs: &PackSet) -> Option<Match> {
    let wanted = packs.bus("spi").iter().any(|p| kind(p) == DISPLAY);
    crate::display::read(layers, params).filter(|_| wanted)
}

/// A display on eight data lines, the same (`lcd8080`).
pub fn displays8080(layers: &Map<String, Value>, packs: &PackSet) -> Option<Match> {
    let wanted = packs.bus("spi").iter().any(|p| kind(p) == DISPLAY);
    crate::lcd8080::read(layers).filter(|_| wanted)
}

/// Of an SPI bus's two lines, the one that sends (`spi::sender`).
fn sends(lines: &crate::spiparts::Lines) -> Option<&str> {
    let mut each = lines.iter();
    let (Some((a, x)), Some((b, y)), None) = (each.next(), each.next(), each.next()) else {
        return None;
    };
    let hex = |b: &[u8]| Value::from(crate::pulse::hex(b));
    let transfers: Vec<Map<String, Value>> = (x.iter().zip(y))
        .map(|(x, y)| [(a.to_string(), hex(x)), (b.to_string(), hex(y))].into_iter().collect())
        .collect();
    let of: Vec<_> = transfers.iter().map(|t| (t, false)).collect();
    crate::spi::sender(&of, &[a, b])
}

/// The parts on an SPI bus whose packs fit what is sent (`spiparts`); lines: each one's transfers, spans: where each is.
/// `flash`: a bus read as a serial flash's (`flash`), whose commands that a pack does not name are known all the same.
pub fn match_spi(lines: &crate::spiparts::Lines, spans: &[(i64, i64)], packs: &PackSet, flash: bool) -> Vec<Match> {
    let packs = packs.bus("spi");
    let packs = packs.iter().filter(|p| kind(p) != DISPLAY);
    let mut out: Vec<Match> = packs
        .filter_map(|p| match kind(p) {
            MAX7219 => crate::max7219::read(&name(device(p)), lines, spans).map(|mut m| {
                m.evidence.insert("pack".into(), json!(p["_file"].as_str()));
                m
            }),
            k if crate::spiframes::reads(k) => crate::spiframes::read(k, p, lines, spans),
            _ => crate::spiparts::read(p, lines, spans, flash),
        })
        .collect();
    // (what the only line answers are no commands)
    if let Some((line, _)) = crate::spiframes::answers_alone(lines) {
        out.retain(|m| m.evidence.get("command_pin").is_none_or(|p| p != line));
    }
    // (commands come on one line: none told by a single answer, or by commands that may be anything, on the line that is
    // still while the other sends; nor by those on another line than a part told surely)
    let sender = sends(lines);
    out.retain(|m| {
        let once = m.evidence.get("identity_hits").is_some_and(|n| *n == json!(1));
        let weak = once || m.level != "identified" && m.evidence.contains_key("unknown_commands");
        let on = m.evidence.get("command_pin").and_then(Value::as_str);
        !weak || on.is_none() || sender.is_none() || on == sender
    });
    let known: Vec<Value> = (out.iter().filter(|m| m.level == "identified"))
        .filter_map(|m| m.evidence.get("command_pin").cloned())
        .collect();
    out.retain(|m| {
        let on = m.evidence.get("command_pin");
        m.level == "identified" || known.is_empty() || on.is_none_or(|p| known.contains(p))
    });
    // (a part told surely, or by all that it is sent: no other whose commands fit as well)
    let pin = |m: &Match| m.evidence.get("command_pin").cloned();
    let first = |m: &Match| m.level == "identified" || m.evidence.contains_key("readings");
    let sure: Vec<Option<Value>> = out.iter().filter(|m| first(m)).map(pin).collect();
    out.retain(|m| first(m) || !sure.contains(&pin(m)));
    // (of tables of commands that fit, those that know the most of what is sent)
    let strange = |m: &Match| m.evidence.get("unknown_commands").and_then(Value::as_u64);
    let least = |p: &Option<Value>| out.iter().filter(|m| pin(m) == *p).filter_map(strange).min();
    let keep: Vec<bool> = (out.iter())
        .map(|m| m.level == "identified" || strange(m).is_none() || strange(m) == least(&pin(m)))
        .collect();
    let mut keep = keep.into_iter();
    out.retain(|_| keep.next() == Some(true));
    out
}

/// The matches as the analysis exports them (candidates too).
pub fn exported(ms: &[Match]) -> Vec<Value> {
    ms.iter()
        .map(|m| {
            let mut o = json!({"device": m.device, "level": m.level, "evidence": m.evidence});
            if m.level != "address_only" {
                o["messages"] = json!(m.messages);
            }
            o
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tx(addr: i64, read: bool, bytes: &[u8]) -> Tx {
        Tx {
            e: Value::Null,
            s: json!(0),
            addr,
            read: Some(read),
            ack: true,
            bytes: bytes.to_vec(),
        }
    }

    #[test]
    fn an_sht30_by_its_crc_and_a_qmp6988_by_its_id() {
        let packs = PackSet::builtin(&["**".into()]);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/wireskein/decl/devices");
        assert_eq!(packs.names(), PackSet::from_dir(&dir, &["**".into()]).names());
        let (t, h) = ([0x66u8, 0x4C], [0x5Au8, 0x10]);
        let mut r = t.to_vec();
        r.push(crc8(&t, 0x31, 0xFF));
        r.extend(h);
        r.push(crc8(&h, 0x31, 0xFF));
        let txs = vec![
            tx(0x44, false, &[0x24, 0x00]),
            tx(0x44, true, &r),
            tx(0x70, false, &[0xD1]),
            tx(0x70, true, &[0x5C]),
        ];
        let ms = match_i2c(&txs, &packs);
        let names: Vec<(&str, &str)> = ms.iter().map(|m| (m.device.as_str(), m.level)).collect();
        assert!(names.contains(&("SHT30", "identified")), "{names:?}");
        let sht = ms.iter().find(|m| m.device == "SHT30").unwrap();
        let said = "temperature 24.93 \u{b0}C, humidity 35.18 %RH";
        assert!(
            sht.messages[1]["text"].as_str().unwrap().ends_with(said),
            "{}",
            sht.messages[1]
        );
        assert!(names.contains(&("QMP6988", "identified")), "{names:?}");
        assert!(glob("i2c/**", "i2c/qst/qmp6988.toml") && !glob("spi/*", "spi/flash/spi_nor.toml"));
        let i2c = packs.names().iter().filter(|x| x.starts_with("i2c/")).count();
        assert_eq!(
            PackSet::builtin(&["i2c/**".into(), "!i2c/qst/qmp*".into()]).len(),
            i2c - 1
        );
    }
}
