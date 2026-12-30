//! An analog channel: its samples and their summary (min, max, mean of 4^k samples, k = 1, 2, ...), read per pixel
//! column as a band (min to max) with the mean, or as the samples themselves when few are in view.

use crate::{MemSize, Tick, Viewport};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Band {
    pub min: f32,
    pub max: f32,
    pub mean: f32,
}

impl Band {
    /// No value at all: what a sample that is not a finite number is ("no value there", as a recording writes it).
    pub const NONE: Band = Band {
        min: f32::INFINITY,
        max: f32::NEG_INFINITY,
        mean: f32::NAN,
    };
    /// One sample's.
    fn of(v: f32) -> Band {
        if !v.is_finite() {
            return Band::NONE;
        }
        Band {
            min: v,
            max: v,
            mean: v,
        }
    }
    /// Bands side by side as one: the least, the most and the mean of those with a value.
    fn over(bands: &[Band]) -> Band {
        let (mut sum, mut n) = (0.0f64, 0u32);
        let mut out = Band::NONE;
        for b in bands.iter().filter(|b| b.has_value()) {
            out.min = out.min.min(b.min);
            out.max = out.max.max(b.max);
            sum += b.mean as f64;
            n += 1;
        }
        if n > 0 {
            out.mean = (sum / n as f64) as f32;
        }
        out
    }
    /// Whether a sample in it has a value.
    pub fn has_value(&self) -> bool {
        self.mean.is_finite()
    }
}

/// Where a value is in a lane showing `lo` to `hi`: 0 at its foot, 1 at its top (below and above it outside them).
pub fn place(v: f32, lo: f32, hi: f32) -> f32 {
    let at = (v as f64 - lo as f64) / (hi as f64 - lo as f64);
    if at.is_nan() { 0.0 } else { at.clamp(-10.0, 10.0) as f32 }
}

/// The samples each side of a tick `AnalogLine::period_near` reads, and the most gaps between crossings it takes
/// the median of.
pub const PERIOD_SAMPLES: usize = 1 << 20;
pub const PERIOD_GAPS: usize = 32;

/// An analog line of a recording: its samples, their summaries for drawing, and how they are shown.
pub struct AnalogLine {
    pub name: String,
    /// its unit as shown (its own, or the one set: `ChannelStyle::unit`, `set_unit`)
    pub unit: String,
    /// its unit in the recording
    pub own_unit: String,
    /// the tick of sample 0 and ticks a sample
    pub t0: f64,
    pub dt: f64,
    pub values: Vec<f32>,
    /// level k: bands of 4^(k+1) samples
    levels: Vec<Vec<Band>>,
    /// its samples' least and most, as they are (`lo` / `hi`: as shown)
    pub min: f32,
    pub max: f32,
    /// what is shown, measured and written of a sample v: v × gain + offset (a probe's attenuation and an offset,
    /// `ChannelStyle::probe` / `offset`, set by the session: `set_map`); the samples kept as they are
    pub gain: f32,
    pub offset: f32,
    /// the gain and offset as set (`set_map`), for what is written in f64
    pub map64: (f64, f64),
    /// the samples and their times as the recording has them (None: a line made here, its f32 samples all there
    /// is), for CSV to write what the command line writes to the bit (`values_f64`, `sample_tick`)
    pub exact: Option<Exact>,
}

/// A recording's analog line as it has it: its rate and first sample's tick exact, and its samples in f64.
#[derive(Clone, Debug)]
pub struct Exact {
    pub rate_hz: (i64, i64),
    pub t0_ticks: (i64, i64),
    pub values: ExactValues,
}

/// A recording's samples in f64, kept as small as they can be.
#[derive(Clone, Debug)]
pub enum ExactValues {
    /// the f32 samples are they (each the same to the bit)
    Same,
    /// raw integers and their conversion: (v - zero) × scale_nv × 1e-9 volts (`wireskein_io::Analog::volts`)
    Ints { raw: Vec<i32>, zero: f64, scale_nv: f64 },
    /// as they are
    F64(Vec<f64>),
}

impl Exact {
    /// The form of these samples (`f64s`: in f64, as the recording gives them; `f32s`: as the line keeps them;
    /// `ints`: the raw integers and their conversion when the f64 ones are volts made from them).
    pub fn of(
        rate_hz: (i64, i64),
        t0_ticks: (i64, i64),
        f64s: &[f64],
        f32s: &[f32],
        ints: Option<(&[f64], f64, f64)>,
    ) -> Exact {
        let same = |a: f64, b: f32| (b as f64).to_bits() == a.to_bits() || (a.is_nan() && b.is_nan());
        let values = if f64s.iter().zip(f32s).all(|(&a, &b)| same(a, b)) {
            ExactValues::Same
        } else if let Some((raw, zero, scale_nv)) =
            ints.filter(|(r, _, _)| r.iter().all(|v| v.fract() == 0.0 && v.abs() <= i32::MAX as f64))
        {
            ExactValues::Ints {
                raw: raw.iter().map(|&v| v as i32).collect(),
                zero,
                scale_nv,
            }
        } else {
            ExactValues::F64(f64s.to_vec())
        };
        Exact {
            rate_hz,
            t0_ticks,
            values,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum AnalogView {
    /// few samples in view: (x, value) each (a value that is not a finite number: none there, the line broken;
    /// `runs`)
    Points(Vec<(f32, f32)>),
    /// a band a pixel (None where no sample is, or none with a value)
    Bands(Vec<Option<Band>>),
}

/// Where a value lies on a lane whose top is `top`, `h` high, that shows `range` (one beyond it at the lane's edge).
pub fn lane_y(v: f32, range: (f32, f32), top: f32, h: f32) -> f32 {
    let (lo, hi) = (range.0, range.1.max(range.0 + 1e-6));
    (top + h - 4.0 - place(v, lo, hi) * (h - 8.0)).clamp(top + 1.0, top + h - 1.0)
}

/// The points in runs to join: broken where a sample has no value.
pub fn runs(points: &[(f32, f32)]) -> impl Iterator<Item = &[(f32, f32)]> {
    points.split(|p| !p.1.is_finite()).filter(|r| !r.is_empty())
}

impl AnalogLine {
    pub fn new(name: &str, unit: &str, t0: f64, dt: f64, values: Vec<f32>) -> Self {
        let mut levels: Vec<Vec<Band>> = vec![];
        let mut below: Vec<Band> = values.iter().map(|&v| Band::of(v)).collect();
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for &v in &values {
            if v.is_finite() {
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
        while below.len() > 1 {
            let up: Vec<Band> = below.chunks(4).map(Band::over).collect();
            levels.push(up.clone());
            below = up;
        }
        AnalogLine {
            name: name.into(),
            unit: unit.into(),
            own_unit: unit.into(),
            t0,
            dt,
            values,
            levels,
            min: lo,
            max: hi,
            gain: 1.0,
            offset: 0.0,
            map64: (1.0, 0.0),
            exact: None,
        }
    }

    /// A sample's value as shown (`gain`, `offset`).
    pub fn map(&self, v: f32) -> f32 {
        v * self.gain + self.offset
    }
    /// Its least and most value as shown.
    pub fn lo(&self) -> f32 {
        self.map(self.min)
    }
    pub fn hi(&self) -> f32 {
        self.map(self.max)
    }
    /// The range its lane shows when none is set: its least to its most value; one that never changes, from 0 to it
    /// (a flat 3.3 V at the lane's top, a flat 0 V at its bottom: a range of nothing drew either at the bottom).
    pub fn scale(&self) -> (f32, f32) {
        let (lo, hi) = (self.lo(), self.hi());
        match () {
            _ if hi - lo > 1e-6 => (lo, hi),
            _ if hi > 1e-6 => (0.0, hi),
            _ if lo < -1e-6 => (lo, 0.0),
            _ => (0.0, 1.0),
        }
    }
    /// The gain (above 0) and offset applied to its samples as shown.
    pub fn set_map(&mut self, gain: f64, offset: f64) {
        self.gain = gain as f32;
        self.offset = offset as f32;
        self.map64 = (gain, offset);
    }

    /// Its samples in f64 as the recording has them (`exact`; else its f32 ones), as shown in f64 when `shown`
    /// (`wireskein_io::csv::as_shown` with `map64`: what the command line's CSV writes).
    pub fn values_f64(&self, shown: bool) -> Vec<f64> {
        let mut v: Vec<f64> = match self.exact.as_ref().map(|e| &e.values) {
            Some(ExactValues::Ints { raw, zero, scale_nv }) => {
                raw.iter().map(|&r| (r as f64 - zero) * scale_nv * 1e-9).collect()
            }
            Some(ExactValues::F64(v)) => v.clone(),
            _ => self.values.iter().map(|&v| v as f64).collect(),
        };
        if shown {
            wireskein_io::csv::as_shown(&mut v, self.map64.0, self.map64.1);
        }
        v
    }

    /// Sample k's tick: the first at or after its time (exact from the recording's ratios when it has them).
    pub fn sample_tick(&self, k: usize, tick_hz: (i64, i64)) -> Tick {
        match &self.exact {
            Some(e) => wireskein_io::csv::sample_tick_at(e.t0_ticks, e.rate_hz, tick_hz, k),
            None => (self.t0 + k as f64 * self.dt - 1e-9).ceil() as Tick,
        }
    }

    /// Its first sample's time and the time between two in ticks, and the seconds between two, as math lines read
    /// them (exact from the recording's ratios when it has them: `wireskein_io::csv::analog_timing`).
    pub fn timing(&self, tick_hz: (i64, i64)) -> (f64, f64, f64) {
        match &self.exact {
            Some(e) => wireskein_io::csv::analog_timing(e.t0_ticks, e.rate_hz, tick_hz),
            None => (self.t0, self.dt, self.dt * tick_hz.1 as f64 / tick_hz.0 as f64),
        }
    }
    /// The unit it is shown in (a current probe's "A"; None: its own).
    pub fn set_unit(&mut self, unit: Option<&str>) {
        self.unit = unit.unwrap_or(&self.own_unit).to_string();
    }

    /// The summary's levels, to move the line to another thread or wasm instance (`from_parts` makes it again
    /// without building them): level k's bands of 4^(k+1) samples.
    pub fn levels(&self) -> &[Vec<Band>] {
        &self.levels
    }
    /// A line from its samples and the levels `levels` gave.
    pub fn from_parts(name: &str, unit: &str, t0: f64, dt: f64, values: Vec<f32>, levels: Vec<Vec<Band>>) -> Self {
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for b in levels.last().map(|l| &l[..]).unwrap_or(&[]) {
            lo = lo.min(b.min);
            hi = hi.max(b.max);
        }
        if levels.is_empty() {
            for &v in &values {
                if v.is_finite() {
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
        }
        AnalogLine {
            name: name.into(),
            unit: unit.into(),
            own_unit: unit.into(),
            t0,
            dt,
            values,
            levels,
            min: lo,
            max: hi,
            gain: 1.0,
            offset: 0.0,
            map64: (1.0, 0.0),
            exact: None,
        }
    }

    /// The least and most value of its samples (as shown) in ticks [t0, t1] (None: no sample there).
    pub fn extent_in(&self, t0: f64, t1: f64) -> Option<(f32, f32)> {
        let n = self.values.len();
        let s0 = ((t0 - self.t0) / self.dt).floor().max(0.0) as usize;
        let s1 = (((t1 - self.t0) / self.dt).ceil().max(0.0) as usize + 1).min(n);
        let v = self.values.get(s0..s1.max(s0))?;
        let lo = v.iter().copied().filter(|x| x.is_finite()).reduce(f32::min)?;
        let hi = v.iter().copied().filter(|x| x.is_finite()).reduce(f32::max)?;
        Some((self.map(lo), self.map(hi)))
    }

    /// Its period near tick `t` (`Command::Autoset`): within `PERIOD_SAMPLES` samples each side of `t`, the rising
    /// crossings of the middle of its least and most there (with a tenth of the swing for hysteresis: the line has to
    /// go below the middle less that, then above the middle plus it), each at the sample past the middle; the
    /// median of the gaps between the (at most `PERIOD_GAPS`) crossings nearest `t`, and the crossing nearest `t`
    /// (ticks). None: fewer than three crossings, or no swing.
    pub fn period_near(&self, t: f64) -> Option<(f64, f64)> {
        let n = self.values.len();
        if n < 3 || self.dt <= 0.0 {
            return None;
        }
        let c = (((t - self.t0) / self.dt).round().max(0.0) as usize).min(n - 1);
        let (s0, s1) = (c.saturating_sub(PERIOD_SAMPLES), (c + PERIOD_SAMPLES).min(n));
        let ups: Vec<f64> = self
            .rising_crossings(s0, s1)?
            .into_iter()
            .map(|k| self.t0 + k as f64 * self.dt)
            .collect();
        if ups.len() < 3 {
            return None;
        }
        // the crossings nearest t: a window of them around the nearest
        let near = ups
            .iter()
            .enumerate()
            .min_by(|a, b| (a.1 - t).abs().total_cmp(&(b.1 - t).abs()))
            .map(|(i, _)| i)?;
        let a = near.saturating_sub(PERIOD_GAPS / 2);
        let b = (a + PERIOD_GAPS + 1).min(ups.len());
        let a = b.saturating_sub(PERIOD_GAPS + 1);
        let mut gaps: Vec<f64> = ups[a..b].windows(2).map(|w| w[1] - w[0]).collect();
        gaps.sort_by(f64::total_cmp);
        let p = gaps[gaps.len() / 2];
        (p > 0.0).then_some((ups[near], p))
    }

    /// The rising crossings of the middle of its least and most in samples [s0, s1) (with a tenth of the swing for
    /// hysteresis: the line has to go below the middle less that, then above the middle plus it), each the first
    /// sample past the middle (an index into `values`); None: no sample there, or no swing.
    pub fn rising_crossings(&self, s0: usize, s1: usize) -> Option<Vec<usize>> {
        self.crossings(s0, s1, false, None)
    }

    /// The crossings of `level` (a sample's value as it is, not as shown; None: the middle of its least and most in
    /// the samples) in samples [s0, s1), rising or `falling`, with a tenth of the swing there for hysteresis (rising:
    /// the line has to go below the level less that, then above the level plus it), each the first sample past the
    /// level (an index into `values`); None: no sample there, or no swing. A level outside the swing: none crossed.
    pub fn crossings(&self, s0: usize, s1: usize, falling: bool, level: Option<f64>) -> Option<Vec<usize>> {
        self.crossings_with(s0, s1, falling, level, None)
    }

    /// The same with the hysteresis set (`hysteresis`, as the samples are, at least 0: the line has to go that far
    /// past the level each way; None: a tenth of the swing there).
    pub fn crossings_with(
        &self,
        s0: usize,
        s1: usize,
        falling: bool,
        level: Option<f64>,
        hysteresis: Option<f64>,
    ) -> Option<Vec<usize>> {
        let v = self.values.get(s0..s1.min(self.values.len()))?;
        let lo = v.iter().copied().filter(|x| x.is_finite()).reduce(f32::min)? as f64;
        let hi = v.iter().copied().filter(|x| x.is_finite()).reduce(f32::max)? as f64;
        if hi <= lo {
            return None;
        }
        let h = hysteresis
            .filter(|h| h.is_finite() && *h >= 0.0)
            .unwrap_or((hi - lo) / 10.0);
        // falling: the same on the samples turned upside down
        let s = if falling { -1.0 } else { 1.0 };
        let mid = s * level.unwrap_or((lo + hi) / 2.0);
        let mut low = false;
        let mut ups = vec![];
        for (i, &x) in v.iter().enumerate() {
            let x = s * x as f64;
            if !x.is_finite() {
                continue;
            }
            if x < mid - h {
                low = true;
            } else if low && x > mid + h {
                low = false;
                // where it passed the level: back to the last sample at or below it
                let mut k = i;
                while k > 0 && s * (v[k - 1] as f64) > mid {
                    k -= 1;
                }
                ups.push(s0 + k);
            }
        }
        Some(ups)
    }

    pub fn end_tick(&self) -> Tick {
        (self.t0 + self.dt * self.values.len() as f64).ceil() as Tick
    }

    pub fn read_view(&self, vp: &Viewport) -> AnalogView {
        let n = self.values.len();
        let s0 = ((vp.t0 - self.t0) / self.dt).floor().max(0.0) as usize;
        let s1 = (((vp.t1() - self.t0) / self.dt).ceil().max(0.0) as usize).min(n);
        let w = vp.width.max(1.0) as usize;
        if s1 <= s0 {
            return AnalogView::Bands(vec![None; w]);
        }
        if s1 - s0 <= 2 * w {
            // one point before and after the view too, so the line reaches its edges
            let a = s0.saturating_sub(1);
            let b = (s1 + 1).min(n);
            return AnalogView::Points(
                (a..b)
                    .map(|i| (vp.x_of(self.t0 + i as f64 * self.dt), self.map(self.values[i])))
                    .collect(),
            );
        }
        let spp = vp.tpp / self.dt; // samples a pixel
        // the coarsest level whose bands are at most a pixel wide
        let mut k: Option<usize> = None;
        let mut size = 4.0;
        for i in 0..self.levels.len() {
            if size <= spp {
                k = Some(i);
            }
            size *= 4.0;
        }
        let mut out: Vec<Option<Band>> = vec![None; w];
        let (src, per): (&[Band], usize) = match k {
            Some(i) => (&self.levels[i], 4usize.pow(i as u32 + 1)),
            None => (&[], 1),
        };
        let mut put = |x: f64, b: Band| {
            if x < 0.0 || x >= w as f64 || !b.has_value() {
                return;
            }
            let o = &mut out[x as usize];
            *o = Some(match *o {
                None => b,
                Some(a) => Band {
                    min: a.min.min(b.min),
                    max: a.max.max(b.max),
                    mean: a.mean * 0.5 + b.mean * 0.5,
                },
            });
        };
        if per == 1 {
            for i in s0..s1 {
                put(
                    ((self.t0 + i as f64 * self.dt - vp.t0) / vp.tpp).floor(),
                    Band::of(self.values[i]),
                );
            }
        } else {
            let (a, b) = (s0 / per, s1.div_ceil(per).min(src.len()));
            for (j, &band) in src.iter().enumerate().take(b).skip(a) {
                let t = self.t0 + (j * per) as f64 * self.dt;
                put(((t - vp.t0) / vp.tpp).floor(), band);
            }
        }
        if self.gain != 1.0 || self.offset != 0.0 {
            for b in out.iter_mut().flatten() {
                *b = Band {
                    min: self.map(b.min),
                    max: self.map(b.max),
                    mean: self.map(b.mean),
                };
            }
        }
        AnalogView::Bands(out)
    }
}

impl MemSize for AnalogLine {
    fn mem_bytes(&self) -> usize {
        let exact = match self.exact.as_ref().map(|e| &e.values) {
            Some(ExactValues::Ints { raw, .. }) => raw.capacity() * 4,
            Some(ExactValues::F64(v)) => v.capacity() * 8,
            _ => 0,
        };
        self.values.capacity() * 4 + self.levels.iter().map(|l| l.capacity() * 12).sum::<usize>() + exact
    }
}

/// The grid of an analog lane `height` pixels tall showing values `lo` to `hi`: the step of its divisions (1, 2 or 5
/// times a power of ten, about 20 pixels or more each, at least two divisions) and the values of its lines in the
/// lane, from the foot up.
pub fn grid(lo: f64, hi: f64, height: f32) -> (f64, Vec<f64>) {
    let span = hi - lo;
    if !(span.is_finite() && span > 0.0) {
        return (0.0, vec![]);
    }
    let divs = (height as f64 / 20.0).floor().max(2.0);
    let raw = span / divs;
    let p = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * p)
        .find(|s| *s >= raw * (1.0 - 1e-9))
        .unwrap_or(10.0 * p);
    let first = (lo / step).ceil() as i64;
    let last = (hi / step).floor() as i64;
    let lines = (first..=last).take(64).map(|k| k as f64 * step).collect();
    (step, lines)
}

/// An analog lane's scale, for its label: its grid's step and the range it shows ("1 V/div  0.10…3.29 V"; written on
/// the plot, a line at its top runs through it).
pub fn scale_said((lo, hi): (f32, f32), step: f64, unit: &str) -> String {
    // (a current of a few mA, a ripple of a few mV, some MOhm: in their own prefix, not as 0.00 or 2200000.00)
    let (by, prefix) = match lo.abs().max(hi.abs()) {
        a if (0.1..1e4).contains(&a) => (1.0, ""),
        a => prefix_of(f64::from(a), unit),
    };
    let (lo, hi) = (f64::from(lo) / by, f64::from(hi) / by);
    let range = format!("{lo:.2}\u{2026}{hi:.2} {prefix}{unit}");
    match step > 0.0 {
        true => format!("{}  {range}", per_div(step, unit)),
        false => range,
    }
}

/// The SI prefix a value of this size is said with, and what one of it is (none on a unit that takes none: 21.5 °C).
fn prefix_of(a: f64, unit: &str) -> (f64, &'static str) {
    if a == 0.0 || matches!(unit, "°C" | "°F" | "%" | "dB" | "") {
        (1.0, "")
    } else if a < 1e-6 {
        (1e-9, "n")
    } else if a < 1e-3 {
        (1e-6, "µ")
    } else if a < 1.0 {
        (1e-3, "m")
    } else if a < 1e3 {
        (1.0, "")
    } else if a < 1e6 {
        (1e3, "k")
    } else {
        (1e6, "M")
    }
}

/// A grid's step as "500 mV/div" (an SI prefix on the unit).
pub fn per_div(step: f64, unit: &str) -> String {
    let (scale, prefix) = prefix_of(step.abs(), unit);
    let v = (step / scale * 1e6).round() / 1e6;
    format!("{v} {prefix}{unit}/div")
}

/// An analog lane's scale `[lo, hi]` zoomed by `zoom` (above 1: in) about the value at `at` (0 the lane's foot, 1 its
/// top), then moved by `pan` lane heights (positive: the waveform up).
pub fn scaled(lo: f64, hi: f64, zoom: f64, at: f64, pan: f64) -> [f64; 2] {
    let span = (hi - lo).max(f64::MIN_POSITIVE);
    let z = if zoom.is_finite() && zoom > 0.0 { zoom } else { 1.0 };
    let pivot = lo + at.clamp(0.0, 1.0) * span;
    let (lo, hi) = (pivot - (pivot - lo) / z, pivot + (hi - pivot) / z);
    let d = pan * (hi - lo);
    tidy([lo - d, hi - d])
}

/// A scale's ends rounded to a ten-thousandth of its span or finer (a short text to show and type: `layout::range_text`).
pub fn tidy(r: [f64; 2]) -> [f64; 2] {
    let span = (r[1] - r[0]).abs();
    if !(span.is_finite() && span > 0.0) {
        return r;
    }
    let d = (-(span / 10000.0).log10().floor()).clamp(0.0, 15.0) as usize;
    let f = |v: f64| format!("{v:.d$}").parse().unwrap_or(v);
    [f(r[0]), f(r[1])]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sample of no value (NaN: how a recording writes it) breaks the line, and spoils no mean beside it.
    #[test]
    fn a_sample_without_a_value() {
        let n = 4096;
        let mut v = vec![2.0f32; n];
        v[10] = f32::NAN;
        v[12] = f32::INFINITY;
        v[1024..3072].fill(f32::NAN);
        let a = AnalogLine::new("A0", "V", 0.0, 1.0, v);
        assert_eq!((a.min, a.max), (2.0, 2.0));
        assert!(
            a.levels()
                .iter()
                .flatten()
                .all(|b| !b.has_value() || (b.min, b.max, b.mean) == (2.0, 2.0, 2.0))
        );
        let view = |t0: f64, tpp: f64| a.read_view(&Viewport::new(t0, tpp, 64.0));
        // each sample: 0 to 9, 11 alone, 13 on
        let AnalogView::Points(p) = view(0.0, 0.5) else {
            panic!("few samples: points")
        };
        let r: Vec<usize> = runs(&p).map(|r| r.len()).collect();
        assert_eq!(r, [10, 1, p.len() - 13]);
        // the whole of it, 64 samples a pixel: nothing where there is none, the one value elsewhere
        let AnalogView::Bands(b) = view(0.0, 64.0) else {
            panic!("many samples: bands")
        };
        for (x, b) in b.iter().enumerate() {
            assert_eq!(b.map(|b| b.mean), (!(16..48).contains(&x)).then_some(2.0), "pixel {x}");
        }
    }

    #[test]
    fn a_place_in_a_lane_is_always_one() {
        assert_eq!(place(1.0, 0.0, 4.0), 0.25);
        assert_eq!(place(5.0, 5.0, 5.0), 0.0);
        assert_eq!(place(f32::NAN, 0.0, 1.0), 0.0);
        assert_eq!(place(f32::MAX, f32::MIN, f32::MAX), 1.0);
    }
}
