//! An analog channel: its samples and their summary (min, max, mean of 4^k samples, k = 1, 2, ...), read per pixel
//! column as a band (min to max) with the mean, or as the samples themselves when few are in view.

use crate::{MemSize, Tick, Viewport};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Band {
    pub min: f32,
    pub max: f32,
    pub mean: f32,
}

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
}

#[derive(Clone, Debug, PartialEq)]
pub enum AnalogView {
    /// few samples in view: (x, value) each
    Points(Vec<(f32, f32)>),
    /// a band a pixel (None where no sample is)
    Bands(Vec<Option<Band>>),
}

impl AnalogLine {
    pub fn new(name: &str, unit: &str, t0: f64, dt: f64, values: Vec<f32>) -> Self {
        let mut levels: Vec<Vec<Band>> = vec![];
        let mut below: Vec<Band> = values
            .iter()
            .map(|&v| Band {
                min: v,
                max: v,
                mean: v,
            })
            .collect();
        let (mut lo, mut hi) = (f32::INFINITY, f32::NEG_INFINITY);
        for &v in &values {
            if v.is_finite() {
                lo = lo.min(v);
                hi = hi.max(v);
            }
        }
        while below.len() > 1 {
            let up: Vec<Band> = below
                .chunks(4)
                .map(|c| Band {
                    min: c.iter().map(|b| b.min).fold(f32::INFINITY, f32::min),
                    max: c.iter().map(|b| b.max).fold(f32::NEG_INFINITY, f32::max),
                    mean: c.iter().map(|b| b.mean).sum::<f32>() / c.len() as f32,
                })
                .collect();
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
    /// The gain (above 0) and offset applied to its samples as shown.
    pub fn set_map(&mut self, gain: f64, offset: f64) {
        self.gain = gain as f32;
        self.offset = offset as f32;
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
            if x < 0.0 || x >= w as f64 {
                return;
            }
            let o = &mut out[x as usize];
            *o = Some(match *o {
                None => b,
                Some(a) => Band {
                    min: a.min.min(b.min),
                    max: a.max.max(b.max),
                    mean: (a.mean + b.mean) * 0.5,
                },
            });
        };
        if per == 1 {
            for i in s0..s1 {
                let v = self.values[i];
                put(
                    ((self.t0 + i as f64 * self.dt - vp.t0) / vp.tpp).floor(),
                    Band {
                        min: v,
                        max: v,
                        mean: v,
                    },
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
        self.values.capacity() * 4 + self.levels.iter().map(|l| l.capacity() * 12).sum::<usize>()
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

/// A grid's step as "500 mV/div" (an SI prefix on the unit).
pub fn per_div(step: f64, unit: &str) -> String {
    let a = step.abs();
    let (scale, prefix) = if a == 0.0 {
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
    };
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
