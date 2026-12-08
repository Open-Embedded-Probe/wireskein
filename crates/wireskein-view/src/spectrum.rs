//! The amplitude spectrum of an analog line over a range (an oscilloscope's FFT): its samples as shown in the
//! range (the view's window, the selection or the whole part), a window function over them, zero-padded to a power
//! of two and transformed (a radix-2 FFT of its own here, in f64), each bin's amplitude single-sided and scaled by
//! the window's sum, so that a sine of amplitude A reads A at its bin (between bins less: the rectangle's and
//! Hann's scalloping; the flat top's least). Shown in the spectrum panel of both apps, in dB (20 log10 of the
//! amplitude in the line's unit: dBV for volts) or as it is.
//!
//! Worked out when it is asked for and kept until the line, its samples, the range or the window change
//! (`Session::spectrum_view`).

use crate::session::Session;
use crate::stats::{Scope, scope_range};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

/// The most samples transformed: a longer range takes its first ones (`SpectrumView::truncated`).
pub const SAMPLES_MAX: usize = 1 << 20;

/// A window function over the samples.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Window {
    /// none: the sharpest peak, the most leakage
    Rect,
    /// raised cosine: the usual one
    #[default]
    Hann,
    Hamming,
    Blackman,
    /// the flat top: amplitudes read right between bins, the widest peak
    FlatTop,
}

impl Window {
    pub const ALL: [Window; 5] = [
        Window::Rect,
        Window::Hann,
        Window::Hamming,
        Window::Blackman,
        Window::FlatTop,
    ];
    /// The text key of its name (`text::tr`).
    pub fn text_key(self) -> &'static str {
        match self {
            Window::Rect => "spectrum.win_rect",
            Window::Hann => "spectrum.win_hann",
            Window::Hamming => "spectrum.win_hamming",
            Window::Blackman => "spectrum.win_blackman",
            Window::FlatTop => "spectrum.win_flattop",
        }
    }
    /// Its weights over `n` samples (symmetric: the first and last the same).
    pub fn weights(self, n: usize) -> Vec<f64> {
        if n < 2 || self == Window::Rect {
            return vec![1.0; n];
        }
        let m = (n - 1) as f64;
        let cos = |k: f64, i: usize| (k * 2.0 * std::f64::consts::PI * i as f64 / m).cos();
        (0..n)
            .map(|i| match self {
                Window::Rect => 1.0,
                Window::Hann => 0.5 - 0.5 * cos(1.0, i),
                Window::Hamming => 0.54 - 0.46 * cos(1.0, i),
                Window::Blackman => 0.42 - 0.5 * cos(1.0, i) + 0.08 * cos(2.0, i),
                Window::FlatTop => {
                    0.21557895 - 0.41663158 * cos(1.0, i) + 0.277263158 * cos(2.0, i) - 0.083578947 * cos(3.0, i)
                        + 0.006947368 * cos(4.0, i)
                }
            })
            .collect()
    }
}

/// The spectrum panel's settings (`Command::Spectrum`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SpectrumSet {
    /// the analog line (by name)
    pub line: Option<String>,
    pub window: Window,
    pub scope: Scope,
    /// the amplitudes in dB (else as they are)
    pub db: bool,
    /// whether a panel that is told of every change wants it (the web's, while it is shown: the state carries the
    /// spectrum only then; the desktop's works it out when it draws)
    #[serde(default)]
    pub on: bool,
}

impl Default for SpectrumSet {
    fn default() -> Self {
        SpectrumSet {
            line: None,
            window: Window::Hann,
            scope: Scope::Selection,
            db: true,
            on: false,
        }
    }
}

/// What the spectrum panel is told to do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SpectrumCmd {
    Line(Option<String>),
    Window(Window),
    Scope(Scope),
    Db(bool),
    On(bool),
}

/// A spectrum worked out.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SpectrumView {
    pub line: String,
    pub unit: String,
    /// the samples transformed, and the points of the transform (a power of two, at least them)
    pub n: usize,
    pub nfft: usize,
    /// whether the range had more than `SAMPLES_MAX` samples (the first ones taken)
    pub truncated: bool,
    /// the samples a second, and the hertz between two bins
    pub fs: f64,
    pub df: f64,
    /// each bin's amplitude, 0 Hz to fs / 2 (nfft / 2 + 1 of them)
    #[serde(skip)]
    pub amp: Vec<f64>,
    /// the highest bin above 0 Hz: its frequency and amplitude
    pub peak: Option<(f64, f64)>,
}

impl SpectrumView {
    /// An amplitude in the panel's terms: dB (20 log10, at least -400) or as it is.
    pub fn level(a: f64, db: bool) -> f64 {
        if db {
            (20.0 * a.max(1e-20).log10()).max(-400.0)
        } else {
            a
        }
    }

    /// The unit of a level: "dB" and the line's ("dBV") in dB, else the line's.
    pub fn level_unit(&self, db: bool) -> String {
        if db {
            format!("dB{}", self.unit)
        } else {
            self.unit.clone()
        }
    }

    /// A level as text (`level`'s: 0.1 dB, else the value in the size that fits).
    pub fn level_text(&self, x: f64, db: bool) -> String {
        if db {
            format!("{x:.1} {}", self.level_unit(true))
        } else {
            crate::stats::fmt_value(x, &self.unit)
        }
    }

    /// The highest bin above 0 Hz as text ("1.0010 kHz: -0.0 dBV").
    pub fn peak_text(&self, db: bool) -> String {
        match self.peak {
            Some((f, a)) => format!(
                "{}: {}",
                crate::time::fmt_freq(f),
                self.level_text(Self::level(a, db), db)
            ),
            None => "–".into(),
        }
    }

    /// The plot over `cols` columns, 0 Hz to fs / 2: each column the most of its bins (in dB or as they are), and
    /// the range to draw them in (dB: 120 dB below the most; else 0 to the most).
    pub fn columns(&self, cols: usize, db: bool) -> (Vec<f64>, [f64; 2]) {
        let nb = self.amp.len();
        if cols == 0 || nb == 0 {
            return (vec![], [0.0, 1.0]);
        }
        let out: Vec<f64> = (0..cols)
            .map(|c| {
                let lo = c * nb / cols;
                let hi = ((c + 1) * nb / cols).max(lo + 1).min(nb);
                let a = self.amp[lo.min(nb - 1)..hi].iter().copied().fold(0.0, f64::max);
                Self::level(a, db)
            })
            .collect();
        let top = out.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let range = if db {
            let top = (top / 10.0).ceil() * 10.0;
            [top - 120.0, top]
        } else {
            [0.0, if top > 0.0 { top * 1.05 } else { 1.0 }]
        };
        (out, range)
    }
}

/// The amplitude spectrum of `values` (`fs` samples a second) through `window` (module doc); values that are not
/// numbers taken as 0.
pub fn spectrum(line: &str, unit: &str, values: &[f64], fs: f64, window: Window, truncated: bool) -> SpectrumView {
    let n = values.len();
    let nfft = n.max(2).next_power_of_two();
    let w = window.weights(n);
    let sum: f64 = w.iter().sum();
    let mut re = vec![0.0f64; nfft];
    let mut im = vec![0.0f64; nfft];
    for (i, (&v, &wi)) in values.iter().zip(&w).enumerate() {
        re[i] = if v.is_finite() { v * wi } else { 0.0 };
    }
    fft(&mut re, &mut im);
    let half = nfft / 2;
    let scale = if sum > 0.0 { 1.0 / sum } else { 0.0 };
    let amp: Vec<f64> = (0..=half)
        .map(|k| {
            let m = re[k].hypot(im[k]) * scale;
            if k == 0 || k == half { m } else { 2.0 * m }
        })
        .collect();
    let df = fs / nfft as f64;
    let peak = (1..amp.len())
        .max_by(|&a, &b| amp[a].total_cmp(&amp[b]))
        .map(|k| (k as f64 * df, amp[k]));
    SpectrumView {
        line: line.into(),
        unit: unit.into(),
        n,
        nfft,
        truncated,
        fs,
        df,
        amp,
        peak,
    }
}

/// An in-place radix-2 FFT (decimation in time) of a length that is a power of two.
pub fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    debug_assert!(n.is_power_of_two() && im.len() == n);
    if n < 2 {
        return;
    }
    // bit-reversed order
    let bits = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - bits);
        if j > i {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f64::consts::PI / len as f64;
        let half = len / 2;
        // the twiddles of this stage, each from its angle (not by repeated products: no drift)
        let tw: Vec<(f64, f64)> = (0..half)
            .map(|k| ((ang * k as f64).cos(), (ang * k as f64).sin()))
            .collect();
        for start in (0..n).step_by(len) {
            for (k, &(wr, wi)) in tw.iter().enumerate() {
                let (a, b) = (start + k, start + k + half);
                let xr = re[b] * wr - im[b] * wi;
                let xi = re[b] * wi + im[b] * wr;
                re[b] = re[a] - xr;
                im[b] = im[a] - xi;
                re[a] += xr;
                im[a] += xi;
            }
        }
        len <<= 1;
    }
}

/// What a spectrum was worked out from: the recording's generation, the line, its samples' map, the range, the
/// window.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub generation: u64,
    pub line: String,
    pub map: (u64, u64),
    pub range: (i64, i64),
    pub window: Window,
}

/// The last spectrum worked out, kept until what it was made from changes.
#[derive(Default)]
pub struct Cache(Mutex<Option<(Key, Arc<SpectrumView>)>>);

impl Cache {
    /// The one kept for `key`, else `make`'s (kept).
    pub fn get(&self, key: Key, make: impl FnOnce() -> SpectrumView) -> Arc<SpectrumView> {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((k, v)) = g.as_ref()
            && *k == key
        {
            return v.clone();
        }
        let v = Arc::new(make());
        *g = Some((key, v.clone()));
        v
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the session's side

impl Session {
    /// The line the spectrum panel reads: the one chosen, else the first analog line.
    pub fn spectrum_line(&self) -> Option<&crate::analog::AnalogLine> {
        let d = self.doc.as_ref()?;
        match &self.spectrum.line {
            Some(n) => d.analog.iter().find(|a| &a.name == n),
            None => d.analog.first(),
        }
    }

    /// The ticks the spectrum is worked out over: its scope's (the selection's: the view's while none is selected).
    pub fn spectrum_range(&self) -> Option<(i64, i64)> {
        scope_range(self, self.spectrum.scope).or_else(|| match self.spectrum.scope {
            Scope::Selection => scope_range(self, Scope::View),
            _ => None,
        })
    }

    /// The spectrum panel's spectrum (None: no analog line, or fewer than 2 of its samples in the range); worked
    /// out again only when what it is made from changes (`Cache`).
    pub fn spectrum_view(&self) -> Option<Arc<SpectrumView>> {
        let d = self.doc.as_ref()?;
        let a = self.spectrum_line()?;
        let (t0, t1) = self.spectrum_range()?;
        if a.values.is_empty() || a.dt <= 0.0 {
            return None;
        }
        let n = a.values.len();
        let k = |t: i64| (((t as f64 - a.t0) / a.dt).ceil().max(0.0) as usize).min(n);
        let (k0, mut k1) = (k(t0), k(t1));
        if k1 < k0 + 2 {
            return None;
        }
        let truncated = k1 - k0 > SAMPLES_MAX;
        k1 = k1.min(k0 + SAMPLES_MAX);
        // the samples a second: the recording's rate where it has it
        let fs = match &a.exact {
            Some(e) => e.rate_hz.0 as f64 / e.rate_hz.1 as f64,
            None => d.tick_hz / a.dt,
        };
        if !(fs.is_finite() && fs > 0.0) {
            return None;
        }
        let key = Key {
            generation: d.generation,
            line: a.name.clone(),
            map: (a.map64.0.to_bits(), a.map64.1.to_bits()),
            range: (k0 as i64, k1 as i64),
            window: self.spectrum.window,
        };
        Some(self.spectrum_cache.get(key, || {
            let (g, o) = a.map64;
            let v: Vec<f64> = a.values[k0..k1].iter().map(|&v| v as f64 * g + o).collect();
            spectrum(&a.name, &a.unit, &v, fs, self.spectrum.window, truncated)
        }))
    }

    pub(crate) fn apply_spectrum(&mut self, c: SpectrumCmd) -> Result<(), String> {
        match c {
            SpectrumCmd::Line(l) => {
                if let Some(n) = &l {
                    let d = self.doc.as_ref().ok_or("no recording open")?;
                    if !d.analog.iter().any(|a| &a.name == n) {
                        return Err(format!("no analog line {n}"));
                    }
                }
                self.spectrum.line = l;
            }
            SpectrumCmd::Window(w) => self.spectrum.window = w,
            SpectrumCmd::Scope(s) => self.spectrum.scope = s,
            SpectrumCmd::Db(on) => self.spectrum.db = on,
            SpectrumCmd::On(on) => self.spectrum.on = on,
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sine_reads_its_amplitude_at_its_bin() {
        // 1024 samples at 1024 Hz, a 64 Hz sine of 2 V and 0.5 V of DC: bins of 1 Hz, on one
        let v: Vec<f64> = (0..1024)
            .map(|i| 0.5 + 2.0 * (2.0 * std::f64::consts::PI * 64.0 * i as f64 / 1024.0).sin())
            .collect();
        for w in Window::ALL {
            let s = spectrum("A0", "V", &v, 1024.0, w, false);
            assert_eq!((s.nfft, s.df, s.amp.len()), (1024, 1.0, 513));
            let (f, a) = s.peak.unwrap();
            assert_eq!(f, 64.0, "{w:?}");
            assert!((a - 2.0).abs() < 0.02, "{w:?} {a}");
            assert!((s.amp[0] - 0.5).abs() < 0.01, "{w:?} {}", s.amp[0]);
        }
        // the rectangle: nothing elsewhere
        let s = spectrum("A0", "V", &v, 1024.0, Window::Rect, false);
        assert!(s.amp.iter().enumerate().all(|(k, a)| k == 0 || k == 64 || *a < 1e-9));
        // between bins (64.5 Hz) the flat top still reads it, the rectangle about 36 % low
        let v: Vec<f64> = (0..1024)
            .map(|i| 2.0 * (2.0 * std::f64::consts::PI * 64.5 * i as f64 / 1024.0).sin())
            .collect();
        let ft = spectrum("A0", "V", &v, 1024.0, Window::FlatTop, false).peak.unwrap().1;
        let r = spectrum("A0", "V", &v, 1024.0, Window::Rect, false).peak.unwrap().1;
        assert!((ft - 2.0).abs() < 0.01, "{ft}");
        assert!(r < 1.4, "{r}");
    }

    #[test]
    fn padded_and_plotted() {
        let v = vec![1.0; 1000];
        let s = spectrum("A0", "V", &v, 1000.0, Window::Hann, false);
        assert_eq!((s.n, s.nfft), (1000, 1024));
        let (cols, range) = s.columns(10, true);
        assert_eq!(cols.len(), 10);
        // DC of 1 V: 0 dBV at bin 0, the first column the most of its bins (bin 1 a little above: DC's leak,
        // doubled as every bin above 0 Hz is), the range's top the next 10 dB above
        assert!(SpectrumView::level(s.amp[0], true).abs() < 1e-9);
        assert!(cols[0].abs() < 0.5 && cols[1..].iter().all(|&c| c < -100.0), "{cols:?}");
        assert_eq!(range, [-110.0, 10.0]);
        assert_eq!(s.columns(4, false).1[0], 0.0);
    }

    #[test]
    fn the_fft_is_the_sum() {
        // against the sum itself
        let x: Vec<f64> = (0..16).map(|i| ((i * 7) % 5) as f64 - 1.5).collect();
        let (mut re, mut im) = (x.clone(), vec![0.0; 16]);
        fft(&mut re, &mut im);
        for k in 0..16 {
            let (mut r, mut i) = (0.0, 0.0);
            for (n, v) in x.iter().enumerate() {
                let a = -2.0 * std::f64::consts::PI * (k * n) as f64 / 16.0;
                r += v * a.cos();
                i += v * a.sin();
            }
            assert!((re[k] - r).abs() < 1e-9 && (im[k] - i).abs() < 1e-9, "{k}");
        }
    }
}
