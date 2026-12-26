//! The demo device's waveform `buses`: real buses on its first lines, a scene of SCENE_NS repeated without end, laid
//! in time (the buses keep their speeds whatever the rate; at 1 MHz, the least that shows them all, every bit is 8
//! samples or more):
//!
//! | lines | bus | what it carries |
//! |---|---|---|
//! | D0 | UART 115200 8N1 | `Hello, wireskein!\r\n` |
//! | D1 SCL, D2 SDA | I2C 100 kHz | a write of 0x00 to device 0x50, then a read of 2 bytes back (0x12 0x34) after a repeated start |
//! | D3 SCLK, D4 MOSI, D5 MISO, D6 CS | SPI mode 0, 50 kHz | 0x9F out, 0xEF 0x40 0x18 back (a flash's JEDEC id) |
//! | D7 | UART 57600 8N1 | `ok 42\r\n`, the answer |
//!
//! Lines from D8 on stay low. The truth of the analysis's tests on it (the demo's buses are wireskein's own, not a
//! device's).

/// The scene's length (it repeats).
pub const SCENE_NS: u64 = 5_000_000;
/// How many lines it drives.
pub const LINES: usize = 8;

pub const UART_TEXT: &[u8] = b"Hello, wireskein!\r\n";
pub const UART_BAUD: f64 = 115_200.0;
pub const UART2_TEXT: &[u8] = b"ok 42\r\n";
pub const UART2_BAUD: f64 = 57_600.0;
pub const I2C_ADDR: u8 = 0x50;
pub const I2C_HZ: f64 = 100_000.0;
pub const SPI_MOSI: [u8; 4] = [0x9F, 0x00, 0x00, 0x00];
pub const SPI_MISO: [u8; 4] = [0xFF, 0xEF, 0x40, 0x18];
pub const SPI_HZ: f64 = 50_000.0;

/// Changes of one line: (ns into the scene, level).
pub(crate) type Edges = Vec<(f64, bool)>;

fn uart(at: f64, baud: f64, text: &[u8]) -> Edges {
    let bit = 1e9 / baud;
    let mut e = vec![];
    let mut t = at;
    for &c in text {
        let bits = std::iter::once(false)
            .chain((0..8).map(|k| (c >> k) & 1 == 1))
            .chain(std::iter::once(true));
        for b in bits {
            e.push((t, b));
            t += bit;
        }
    }
    e
}

/// I2C: SCL's and SDA's changes, a write of one byte then a read of two after a repeated start.
fn i2c(at: f64) -> (Edges, Edges) {
    let p = 1e9 / I2C_HZ;
    let (mut scl, mut sda) = (vec![], vec![]);
    let mut t = at;
    // start: SDA falls while SCL is high
    sda.push((t, false));
    scl.push((t + p / 2.0, false));
    t += p / 2.0;
    let byte = |scl: &mut Edges, sda: &mut Edges, t: &mut f64, v: u8, ack: bool| {
        let bits = (0..8).rev().map(|k| (v >> k) & 1 == 1).chain(std::iter::once(!ack));
        for b in bits {
            sda.push((*t + p / 4.0, b));
            scl.push((*t + p / 2.0, true));
            scl.push((*t + p, false));
            *t += p;
        }
    };
    byte(&mut scl, &mut sda, &mut t, I2C_ADDR << 1, true);
    byte(&mut scl, &mut sda, &mut t, 0x00, true);
    // repeated start
    sda.push((t + p / 4.0, true));
    scl.push((t + p / 2.0, true));
    sda.push((t + 3.0 * p / 4.0, false));
    scl.push((t + p, false));
    t += p;
    byte(&mut scl, &mut sda, &mut t, (I2C_ADDR << 1) | 1, true);
    byte(&mut scl, &mut sda, &mut t, 0x12, true);
    byte(&mut scl, &mut sda, &mut t, 0x34, false);
    // stop: SDA rises while SCL is high
    sda.push((t + p / 4.0, false));
    scl.push((t + p / 2.0, true));
    sda.push((t + 3.0 * p / 4.0, true));
    (scl, sda)
}

/// SPI mode 0: SCLK's, MOSI's, MISO's and CS's changes.
fn spi(at: f64) -> [Edges; 4] {
    let p = 1e9 / SPI_HZ;
    let (mut sclk, mut mosi, mut miso, mut cs) = (vec![], vec![], vec![], vec![]);
    cs.push((at, false));
    let mut t = at + p / 2.0;
    for (o, i) in SPI_MOSI.iter().zip(SPI_MISO) {
        for k in (0..8).rev() {
            mosi.push((t, (o >> k) & 1 == 1));
            miso.push((t, (i >> k) & 1 == 1));
            sclk.push((t + p / 2.0, true));
            sclk.push((t + p, false));
            t += p;
        }
    }
    mosi.push((t, false));
    miso.push((t, false));
    cs.push((t + p / 2.0, true));
    [sclk, mosi, miso, cs]
}

/// Each line's level at the scene's start and its changes.
pub(crate) fn lines() -> Vec<(bool, Edges)> {
    let (scl, sda) = i2c(2_000_000.0);
    let [sclk, mosi, miso, cs] = spi(3_000_000.0);
    vec![
        (true, uart(100_000.0, UART_BAUD, UART_TEXT)),
        (true, scl),
        (true, sda),
        (false, sclk),
        (false, mosi),
        (false, miso),
        (true, cs),
        (true, uart(3_600_000.0, UART2_BAUD, UART2_TEXT)),
    ]
}

/// The scene at a rate: runs of the lines' packed value, each from its first sample on, one period long.
#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    /// its length in samples
    pub period: u64,
    /// (first sample, the lines' value from it on), the first at 0
    pub runs: Vec<(u64, u32)>,
}

impl Scene {
    pub fn at(rate_hz: u64) -> Scene {
        let rate = rate_hz.max(1) as f64;
        let period = ((SCENE_NS as f64 * rate / 1e9).round() as u64).max(1);
        let mut value = 0u32;
        let mut changes: Vec<(u64, usize, bool)> = vec![];
        for (k, (initial, edges)) in lines().into_iter().enumerate() {
            if initial {
                value |= 1 << k;
            }
            for (t, level) in edges {
                let at = ((t * rate / 1e9).round() as u64).min(period - 1);
                changes.push((at, k, level));
            }
        }
        // stable: a line's changes at one sample keep their order, the last wins
        changes.sort_by_key(|c| c.0);
        let mut runs = vec![(0u64, value)];
        for (at, k, level) in changes {
            value = if level { value | 1 << k } else { value & !(1 << k) };
            match runs.last_mut() {
                Some(r) if r.0 == at => r.1 = value,
                Some(r) if r.1 == value => {}
                _ => runs.push((at, value)),
            }
        }
        // the scene ends as it began: what the last run left goes back to the start's levels at the period
        Scene { period, runs }
    }

    /// The run sample `i` falls in, its index.
    fn run_of(&self, i: u64) -> usize {
        let pos = i % self.period;
        self.runs.partition_point(|r| r.0 <= pos) - 1
    }

    /// The lines' value at sample `i`.
    pub fn value(&self, i: u64) -> u32 {
        self.runs[self.run_of(i)].1
    }

    /// Samples [first, first + n) a run at a time: `f(at, len, value)`, `at` counted from `first`.
    pub fn each_run(&self, first: u64, n: u64, mut f: impl FnMut(u64, u64, u32)) {
        let mut r = self.run_of(first);
        let mut pos = first % self.period;
        let mut at = 0;
        while at < n {
            let end = self.runs.get(r + 1).map_or(self.period, |x| x.0);
            let k = (end - pos).min(n - at);
            f(at, k, self.runs[r].1);
            at += k;
            pos += k;
            if pos >= self.period {
                pos = 0;
                r = 0;
            } else {
                r += 1;
            }
        }
    }

    /// Samples [first, first + n) packed in `b` bytes each.
    pub fn bytes(&self, first: u64, n: usize, b: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(n * b);
        let mut r = self.run_of(first);
        let mut pos = first % self.period;
        let mut left = n as u64;
        while left > 0 {
            let end = self.runs.get(r + 1).map_or(self.period, |x| x.0);
            let k = (end - pos).min(left);
            let v = self.runs[r].1.to_le_bytes();
            for _ in 0..k {
                out.extend_from_slice(&v[..b]);
            }
            left -= k;
            pos += k;
            if pos >= self.period {
                pos = 0;
                r = 0;
            } else {
                r += 1;
            }
        }
        out
    }

    /// The first sample from `from` on at which line `k` meets `kind` (high, low, rise, fall); None if it never
    /// does (a line the scene leaves alone).
    pub fn trigger(&self, k: u32, kind: &str, from: u64) -> Option<u64> {
        let level = |v: u32| (v >> k) & 1 == 1;
        let now = level(self.value(from));
        match kind {
            "high" if now => return Some(from),
            "low" if !now => return Some(from),
            _ => {}
        }
        let want = matches!(kind, "high" | "rise");
        // the runs after `from`'s, over at most two periods
        let base = from - from % self.period;
        let mut prev = now;
        let r0 = self.run_of(from);
        for lap in 0..3u64 {
            let start = if lap == 0 { r0 + 1 } else { 0 };
            for &(at, v) in &self.runs[start.min(self.runs.len())..] {
                let l = level(v);
                if l != prev && l == want {
                    return Some(base + lap * self.period + at);
                }
                prev = l;
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line's level at each sample of one period.
    fn line(s: &Scene, k: usize) -> Vec<bool> {
        s.bytes(0, s.period as usize, 1)
            .iter()
            .map(|v| (v >> k) & 1 == 1)
            .collect()
    }

    /// The bytes a UART line carries: each start bit's middle, then its bits' middles.
    fn read_uart(l: &[bool], per_bit: f64) -> Vec<u8> {
        let mut out = vec![];
        let mut i = 1;
        while i < l.len() {
            if l[i - 1] && !l[i] {
                let at = |b: f64| l[(i as f64 + per_bit * b) as usize];
                let mut c = 0u8;
                for k in 0..8 {
                    c |= (at(1.5 + k as f64) as u8) << k;
                }
                assert!(at(9.5), "the stop bit");
                out.push(c);
                i += (per_bit * 9.6) as usize;
            } else {
                i += 1;
            }
        }
        out
    }

    #[test]
    fn its_uarts_say_their_text_at_one_mhz() {
        let s = Scene::at(1_000_000);
        assert_eq!(s.period, 5000);
        assert_eq!(read_uart(&line(&s, 0), 1e6 / UART_BAUD), UART_TEXT);
        assert_eq!(read_uart(&line(&s, 7), 1e6 / UART2_BAUD), UART2_TEXT);
    }

    #[test]
    fn its_i2c_and_spi_carry_their_bytes() {
        let s = Scene::at(4_000_000);
        // I2C: SDA sampled on SCL's rises, a start or stop where SDA moves while SCL is high
        let (scl, sda) = (line(&s, 1), line(&s, 2));
        let mut bits = vec![];
        let mut marks = vec![];
        for i in 1..scl.len() {
            if !scl[i - 1] && scl[i] {
                bits.push(sda[i]);
            }
            if scl[i] && scl[i - 1] && sda[i] != sda[i - 1] {
                marks.push((bits.len(), sda[i]));
            }
        }
        // the repeated start's and the stop's own clock rises are bits 18 and 46
        assert_eq!(marks, vec![(0, false), (19, false), (47, true)]);
        let at = [0, 9, 19, 28, 37];
        let byte = |k: usize| bits[at[k]..at[k] + 8].iter().fold(0u8, |a, &b| a << 1 | b as u8);
        let acks: Vec<bool> = (0..5).map(|k| !bits[at[k] + 8]).collect();
        assert_eq!((0..5).map(byte).collect::<Vec<_>>(), [0xA0, 0x00, 0xA1, 0x12, 0x34]);
        assert_eq!(acks, [true, true, true, true, false]);
        // SPI: MOSI and MISO sampled on SCLK's rises while CS is low
        let (sclk, mosi, miso, cs) = (line(&s, 3), line(&s, 4), line(&s, 5), line(&s, 6));
        let (mut o, mut i_) = (vec![], vec![]);
        for i in 1..sclk.len() {
            if !sclk[i - 1] && sclk[i] {
                assert!(!cs[i]);
                o.push(mosi[i]);
                i_.push(miso[i]);
            }
        }
        let bytes = |v: &[bool]| {
            v.chunks(8)
                .map(|c| c.iter().fold(0u8, |a, &b| a << 1 | b as u8))
                .collect::<Vec<_>>()
        };
        assert_eq!(bytes(&o), SPI_MOSI);
        assert_eq!(bytes(&i_), SPI_MISO);
        assert!(cs[0] && cs[s.period as usize - 1]);
    }

    #[test]
    fn it_repeats_and_packs_as_its_values_say() {
        let s = Scene::at(1_000_000);
        let one = s.bytes(0, 5000, 2);
        let two = s.bytes(4321, 7000, 2);
        for j in 0..7000 {
            let i = (4321 + j) % 5000;
            assert_eq!(two[2 * j..2 * j + 2], one[2 * i..2 * i + 2], "sample {}", 4321 + j);
            assert_eq!(
                u16::from_le_bytes([two[2 * j], two[2 * j + 1]]) as u32,
                s.value(4321 + j as u64)
            );
        }
        // idle between the scene's buses: UARTs, I2C and CS high, the rest low
        assert_eq!(s.value(0), 0b1100_0111);
        assert_eq!(s.value(4999), 0b1100_0111);
    }

    #[test]
    fn a_trigger_falls_on_its_line_or_never() {
        let s = Scene::at(1_000_000);
        // CS falls at 3 ms; from 3.5 ms on, the next period's
        assert_eq!(s.trigger(6, "fall", 0), Some(3000));
        assert_eq!(s.trigger(6, "fall", 3500), Some(8000));
        assert_eq!(s.trigger(6, "low", 3001), Some(3001));
        assert_eq!(s.trigger(0, "fall", 0), Some(100));
        let r = s.trigger(3, "rise", 0).unwrap();
        assert!(r > 3000 && s.value(r) >> 3 & 1 == 1 && s.value(r - 1) >> 3 & 1 == 0);
        assert_eq!(s.trigger(12, "rise", 0), None);
        assert_eq!(s.trigger(12, "low", 7), Some(7));
    }
}
