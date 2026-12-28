//! Sensirion's older humidity sensors (SHT10, 11, 15, 71, 75), a clock and a data line that look like an I2C's and are
//! none: a transaction begins with the data falling while the clock is high, a clock, and the data rising while it is
//! high again; then a command of eight bits (three 0s and five of its own), the sensor's acknowledge, and, once it has
//! measured (it takes the data low), two bytes and a check, each acknowledged by the host.

use crate::Candidate;
use crate::modules::{CELSIUS, val};
use crate::pulse::{candidate, evidence, obj, pair_views};
use crate::view::{Channel, View};
use serde_json::{Map, json};

/// The fastest clock is 10 MHz by the data sheet, by a long wire far less; a clock's half that is longer ends the start.
const START_S: f64 = 20e-3;
/// What a transaction tells, in bits: one of five commands; its check, one of three sums. One that does not hold is as
/// much against it.
const TELLS: f64 = 5.0;
const TELLS_CHECK: f64 = 6.0;
/// The bits a status never has set (7, 5, 4 and 3, the last for the maker's own tests), a humidity (of 12) and a
/// temperature (of 14).
const NEVER_STATUS: u16 = 0xB8;
const NEVER_HUMIDITY: u16 = 0xF000;
const NEVER_TEMPERATURE: u16 = 0xC000;
/// The share of the transactions that hold.
const SHARE: f64 = 0.8;
/// The share of the clock's edges that are of no transaction, at the most (with the data high: a new start's, no less).
const STRAY: f64 = 0.1;

/// The check of a transaction's bytes (x8 + x5 + x4 + 1), begun with the status's low four bits turned about; sent
/// turned about too.
fn check(bytes: &[u8], status: u8) -> u8 {
    bytes
        .iter()
        .fold((status & 15).reverse_bits(), |crc, b| {
            (0..8).fold(crc ^ b, |c, _| if c & 0x80 != 0 { c << 1 ^ 0x31 } else { c << 1 })
        })
        .reverse_bits()
}

/// A humidity's reading and a temperature's, at 3 V, by the data sheet; the coarse ones are of 8 and 12 bits.
fn celsius(raw: u16, coarse: bool) -> f64 {
    -39.6 + if coarse { 0.04 } else { 0.01 } * raw as f64
}

fn humidity(raw: u16, coarse: bool, celsius: Option<f64>) -> f64 {
    let x = raw as f64;
    let (linear, t2) = if coarse {
        (-2.0468 + 0.5872 * x - 4.0845e-4 * x * x, 0.00128)
    } else {
        (-2.0468 + 0.0367 * x - 1.5955e-6 * x * x, 0.00008)
    };
    (linear + (celsius.unwrap_or(25.0) - 25.0) * (0.01 + t2 * x)).clamp(0.0, 100.0)
}

/// The ticks the transactions begin at: the data's fall and its rise, with a whole low of the clock between them.
fn starts(clk: &Channel, dat: &Channel, rate: f64) -> Vec<(i64, i64)> {
    let e = dat.edges;
    let mut out = vec![];
    for w in e.windows(2) {
        let (fall, rise) = (w[0], w[1]);
        if dat.level_at(fall) != 0 || (rise - fall) as f64 > START_S * rate {
            continue;
        }
        let a = clk.edges.partition_point(|&t| t <= fall);
        let b = clk.edges.partition_point(|&t| t < rise);
        if b - a == 2 && clk.level_at(fall) == 1 && !clk.edges.get(a.wrapping_sub(1)).is_some_and(|&t| t == fall) {
            out.push((fall, rise));
        }
    }
    out
}

fn read(clk: &Channel, dat: &Channel, rate: f64, k: i64) -> Option<Candidate> {
    let begins = starts(clk, dat, rate);
    if begins.is_empty() {
        return None;
    }
    let rises: Vec<i64> = (clk.edges.iter().enumerate())
        .filter(|(i, _)| (clk.initial as usize + i).is_multiple_of(2))
        .map(|(_, &t)| t)
        .collect();
    let (mut rows, mut told, mut cut, mut held) = (vec![], 0.0, 0, 0);
    let (mut status, mut warm) = (0u8, None);
    // (the clocks before the first, those after each one's end)
    let idle = |from: usize, to: usize| rises[from..to].iter().filter(|&&t| dat.level_at(t) == 0).count();
    let mut stray = idle(0, rises.partition_point(|&t| t < begins[0].0));
    for (i, &(s, from)) in begins.iter().enumerate() {
        let until = begins.get(i + 1).map_or(i64::MAX, |b| b.0);
        let a = rises.partition_point(|&t| t <= from);
        let b = rises.partition_point(|&t| t < until);
        let bits: Vec<u8> = rises[a..b].iter().map(|&t| dat.level_at(t)).collect();
        if bits.len() < 9 {
            // (the recording's end, or no start of this kind)
            cut += (until == i64::MAX) as usize;
            stray += bits.len();
            continue;
        }
        let byte = |k: usize| Some(bits.get(9 * k..9 * k + 8)?.iter().fold(0u8, |a, x| a << 1 | x));
        let command = byte(0)?;
        // (the acknowledge: some time in the ninth clock's high)
        let high = clk.edges.partition_point(|&t| t <= rises[a + 8]);
        let answered = bits[8] == 0 || clk.edges.get(high).is_some_and(|&t| dat.level_at(t - 1) == 0);
        let (of, long) = match command {
            0x03 => ("temperature", 2),
            0x05 => ("humidity", 2),
            0x07 => ("read status", 1),
            0x06 => ("write status", 1),
            0x1E => ("reset", 0),
            _ => {
                stray += bits.len();
                continue;
            }
        };
        held += 1;
        told += if answered { TELLS } else { TELLS / 2.0 };
        let got: Vec<u8> = (1..=long).map_while(byte).collect();
        let whole = answered && got.len() == long;
        // (the status is of the last one read or written; one not seen: the sensor's own, or the coarse one)
        let sum = byte(1 + long).filter(|_| whole && long > 0);
        let sent: Vec<u8> = [command].into_iter().chain(got.iter().copied()).collect();
        let raw = got.iter().fold(0u16, |a, &x| a << 8 | x as u16);
        let never = match (whole, of) {
            (true, "read status" | "write status") => NEVER_STATUS,
            (true, "humidity") => NEVER_HUMIDITY,
            (true, "temperature") => NEVER_TEMPERATURE,
            _ => 0,
        };
        // (a value no sensor gives: two clocks side by side now and then have a check that holds)
        let known = [status, 0, 1]
            .into_iter()
            .find(|&st| raw & never == 0 && sum == Some(check(&sent, st)));
        if let Some(st) = known {
            told += TELLS_CHECK;
            status = st;
        } else if sum.is_some() {
            told -= TELLS_CHECK;
        }
        let ends = 9 * (1 + if whole { long } else { 0 } + sum.is_some() as usize);
        let end = rises[a + ends.min(bits.len()) - 1];
        stray += idle((a + ends).min(b), b);
        let e = clk.edges[clk.edges.partition_point(|&t| t <= end).min(clk.edges.len() - 1)].max(end);
        let mut row = obj(vec![("s", json!(s)), ("e", json!(e)), ("command", json!(of))]);
        let text = if !answered {
            format!("{of}: no answer")
        } else if !whole {
            format!("{of}: not measured")
        } else {
            if long > 0 {
                row.insert("raw".into(), json!(raw));
            }
            let two = |v: f64| (v * 100.0).round() / 100.0;
            match of {
                "temperature" => {
                    let v = two(celsius(raw, status & 1 == 1));
                    warm = Some(v);
                    row.insert("values".into(), json!([val("temperature", v, CELSIUS)]));
                    format!("{v:.1} \u{b0}C")
                }
                "humidity" => {
                    let v = two(humidity(raw, status & 1 == 1, warm));
                    row.insert("values".into(), json!([val("humidity", v, "%")]));
                    format!("{v:.1} %")
                }
                "reset" => {
                    status = 0;
                    of.into()
                }
                _ => {
                    status = raw as u8;
                    format!("{of}: 0x{raw:02x}")
                }
            }
        };
        row.insert("text".into(), json!(text));
        row.insert(
            "ok".into(),
            json!(whole && raw & never == 0 && (sum.is_none() || known.is_some())),
        );
        rows.push(row);
    }
    let share = held as f64 / (begins.len() - cut).max(1) as f64;
    // (none answered as a sensor does: another bus's, or no sensor there)
    let good = rows.iter().filter(|r| r["ok"] == true).count();
    if good == 0 || share < SHARE || stray as f64 > STRAY * rises.len() as f64 {
        return None;
    }
    Some(candidate(
        "sht1x",
        &[("clk", clk.name), ("data", dat.name)],
        share * evidence(told.max(0.0)),
        Map::new(),
        obj(vec![("readings", json!(rows.len())), ("ok", json!(good))]),
        "readings",
        &rows,
        k,
    ))
}

/// The transactions of a part: each line that begins them, with each other line as its clock, the best of its views.
pub fn candidates(view: &View) -> Vec<Candidate> {
    let mut out = vec![];
    for a in view.channels.iter().filter(|c| c.edges.len() >= 20) {
        for b in view.channels.iter().filter(|c| c.name != a.name && c.edges.len() >= 2) {
            // (most pairs have no start at all: told before their views are made)
            let best = pair_views(a, b, view.n_samples)
                .into_iter()
                .filter_map(|(ea, eb, k)| {
                    let (clk, dat) = (
                        Channel::new(a.name, a.initial, &ea),
                        Channel::new(b.name, b.initial, &eb),
                    );
                    read(&clk, &dat, view.rate, k)
                })
                .reduce(|x, y| if y.score > x.score { y } else { x });
            out.extend(best);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    /// A bus at 1 MS/s: 100 us a half of the clock.
    #[derive(Default)]
    struct Bus {
        t: i64,
        clk: Vec<i64>,
        dat: Vec<i64>,
        low: bool,
    }

    impl Bus {
        fn set(&mut self, up: bool) {
            if up == self.low {
                self.dat.push(self.t);
                self.low = !up;
            }
        }

        fn bit(&mut self, up: bool) {
            self.t += 50;
            self.set(up);
            self.clk.extend([self.t + 50, self.t + 150]);
            self.t += 150;
        }

        /// The start, the bytes, each with its acknowledge (the last's as told), the time it measures after the first.
        fn send(&mut self, bytes: &[u8], last: bool) {
            self.t += 1000;
            self.set(true);
            self.clk
                .extend([self.t + 100, self.t + 300, self.t + 400, self.t + 600]);
            self.dat.extend([self.t + 200, self.t + 500]);
            self.t += 700;
            for (i, b) in bytes.iter().enumerate() {
                for k in (0..8).rev() {
                    self.bit(b >> k & 1 == 1);
                }
                self.bit(i + 1 == bytes.len() && last);
                self.t += if i == 0 { 5000 } else { 100 };
            }
            self.set(true);
        }

        fn rows(&self) -> Option<Vec<Value>> {
            let (clk, dat) = (Channel::new("SCK", 0, &self.clk), Channel::new("DATA", 1, &self.dat));
            let v = View::new(1e6, self.t + 1000, vec![dat, clk]).unwrap();
            let c = candidates(&v).into_iter().next()?;
            assert_eq!(c.roles["clk"], "SCK");
            let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
            lay["readings"].as_array().cloned()
        }
    }

    fn whole(b: &mut Bus, bytes: &[u8], status: u8) {
        let sent = [bytes, &[check(bytes, status)]].concat();
        b.send(&sent, true);
    }

    #[test]
    fn the_check_of_the_note() {
        // (the humidity of the maker's note on the check: 1011 1100 before it is turned about)
        assert_eq!(check(&[5, 0x09, 0x13], 0).reverse_bits(), 0xBC);
    }

    #[test]
    fn a_temperature_and_a_humidity() {
        let mut b = Bus::default();
        whole(&mut b, &[3, 0x19, 0x9A], 0);
        whole(&mut b, &[5, 0x03, 0x6A], 0);
        let rows = b.rows().unwrap();
        assert_eq!(rows[0]["text"], "25.9 \u{b0}C");
        assert_eq!(rows[1]["text"], "28.9 %");
        assert!(rows.iter().all(|r| r["ok"] == true));
        // (a check that does not hold, a sensor that is not there)
        let mut b = Bus::default();
        whole(&mut b, &[3, 0x19, 0x9A], 0);
        b.send(&[5, 0x03, 0x6A, 0], true);
        b.send(&[3], true);
        let rows = b.rows().unwrap();
        assert_eq!([0, 1, 2].map(|k| rows[k]["ok"] == true), [true, false, false]);
        assert_eq!(rows[2]["text"], "temperature: no answer");
    }

    #[test]
    fn what_no_sensor_says() {
        // (a status with bits that are never set, whose check holds: two clocks side by side)
        let mut b = Bus::default();
        whole(&mut b, &[7, 0xC1], 0);
        whole(&mut b, &[7, 0xC1], 0);
        assert!(b.rows().is_none());
        // (the battery's end and the heater)
        let mut b = Bus::default();
        whole(&mut b, &[7, 0x44], 0);
        assert_eq!(b.rows().unwrap()[0]["text"], "read status: 0x44");
    }

    #[test]
    fn the_coarse_ones() {
        let mut b = Bus::default();
        b.send(&[6, 1], false);
        whole(&mut b, &[3, 0x06, 0x60], 1);
        whole(&mut b, &[5, 0x00, 0x40], 1);
        let rows = b.rows().unwrap();
        assert_eq!(rows[0]["text"], "write status: 0x01");
        assert_eq!(rows[1]["text"], "25.7 \u{b0}C");
        assert_eq!(rows[2]["text"], "33.9 %");
    }

    #[test]
    fn an_i2c_is_none() {
        // (a start, eight bits, an acknowledge, a stop: no data line rises after one clock)
        let (mut clk, mut dat) = (vec![], vec![]);
        for i in 0..20 {
            let t = 1000 + 4000 * i;
            dat.push(t);
            clk.push(t + 50);
            for k in 0..9 {
                clk.extend([t + 150 + 200 * k, t + 250 + 200 * k]);
            }
            dat.extend([t + 100 + 600, t + 100 + 800]);
            clk.push(t + 2050);
            dat.push(t + 2150);
        }
        let v = View::new(
            1e6,
            90_000,
            vec![Channel::new("SCL", 1, &clk), Channel::new("SDA", 1, &dat)],
        )
        .unwrap();
        assert!(candidates(&v).is_empty());
    }
}
