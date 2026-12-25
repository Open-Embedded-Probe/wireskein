//! The amplitude spectrum of an analog line over a range (an oscilloscope's FFT): its samples as shown in the
//! range (the view's window, the selection or the whole part), a window function over them, zero-padded to a power
//! of two and transformed (a radix-2 FFT of its own here, in f64), each bin's amplitude single-sided and scaled by
//! the window's sum, so that a sine of amplitude A reads A at its bin (between bins less: the rectangle's and
//! Hann's scalloping; the flat top's least). Shown in the spectrum panel of both apps, in dB (20 log10 of the
//! amplitude in the line's unit: dBV for volts) or as it is.
//!
//! The range may be cut into equal pieces, each transformed alone and their spectra put together (`segments`):
//! their power's mean (the amplitudes' root mean square: a steady sine reads the same, noise's spread less), or each
//! bin's most (`max_hold`). The highest bin's frequency and amplitude are read between the bins too (a parabola
//! through the logarithms of it and its two neighbours, `SpectrumView::fine_peak`), and two markers on the spectrum
//! read the level at their frequencies and the difference of the two. The pieces may overlap by half (`overlap`:
//! Welch's way, each piece longer for the same count, so finer bins and the samples at the pieces' edges counted
//! twice where the window lowers them). The phase of each bin is kept too (the first piece's, from the range's start:
//! a cosine reads 0°, a sine -90°), drawn in place of the levels where a bin is no more than `PHASE_FLOOR` below the
//! peak; the frequency axis may be logarithmic (`FreqAxis`: the first bin above 0 Hz to half the rate).
//!
//! Worked out when it is asked for and kept until the line, its samples, the range, the window or the pieces change
//! (`Session::spectrum_view`).

use crate::session::Session;
use crate::stats::{Scope, scope_range};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

/// The most samples transformed: a longer range takes its first ones (`SpectrumView::truncated`).
pub const SAMPLES_MAX: usize = 1 << 20;
/// The most pieces a range is cut into (`SpectrumSet::segments`).
pub const SEGMENTS_MAX: usize = 1024;
/// A bin's phase is drawn while its amplitude is at least this share of the peak's (60 dB below it): below, its
/// phase is the noise's.
pub const PHASE_FLOOR: f64 = 1e-3;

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
    /// the pieces the range is cut into, each transformed alone (1: one transform of all of it)
    #[serde(default = "one")]
    pub segments: usize,
    /// the pieces put together by each bin's most (else their power's mean)
    #[serde(default)]
    pub max_hold: bool,
    /// the two markers' frequencies (Hz)
    #[serde(default)]
    pub markers: [Option<f64>; 2],
    /// the pieces overlapping by half (each `2 len / (segments + 1)` samples, half of one apart)
    #[serde(default)]
    pub overlap: bool,
    /// the frequency axis logarithmic (the first bin above 0 Hz to half the rate)
    #[serde(default)]
    pub log_freq: bool,
    /// the phase drawn in place of the levels
    #[serde(default)]
    pub phase: bool,
    /// each bin's most kept across the spectra worked out one after another (`Held`: the captures of a ring or a
    /// repeat, the view moved), until cleared or what the bins are changes
    #[serde(default)]
    pub hold: bool,
}

fn one() -> usize {
    1
}

impl Default for SpectrumSet {
    fn default() -> Self {
        SpectrumSet {
            line: None,
            window: Window::Hann,
            scope: Scope::Selection,
            db: true,
            on: false,
            segments: 1,
            max_hold: false,
            markers: [None, None],
            overlap: false,
            log_freq: false,
            phase: false,
            hold: false,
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
    /// the pieces the range is cut into (1 to `SEGMENTS_MAX`)
    Segments(usize),
    MaxHold(bool),
    /// marker 0 or 1 put at a frequency (Hz), or taken away
    Marker {
        which: usize,
        freq: Option<f64>,
    },
    /// marker 0 or 1 put at the highest bin's frequency read between bins
    MarkerAtPeak(usize),
    /// the pieces overlapping by half
    Overlap(bool),
    /// the frequency axis logarithmic
    LogFreq(bool),
    /// the phase drawn in place of the levels
    Phase(bool),
    /// each bin's most kept across the spectra worked out one after another (off: let go)
    Hold(bool),
    /// what is held let go: the next spectrum starts it again
    ClearHold,
}

/// How the pieces are cut and put together (`spectrum_of`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pieces {
    /// how many (1: one transform of all of it)
    pub segments: usize,
    /// put together by each bin's most (else their power's mean)
    pub max_hold: bool,
    /// overlapping by half
    pub overlap: bool,
}

impl Default for Pieces {
    fn default() -> Self {
        Pieces {
            segments: 1,
            max_hold: false,
            overlap: false,
        }
    }
}

/// The frequency axis of a plot: linear from 0 Hz, or logarithmic from the first bin above 0 Hz, to half the rate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FreqAxis {
    pub lo: f64,
    pub hi: f64,
    pub log: bool,
}

impl FreqAxis {
    /// Where `f` Hz is across the plot, 0 to 1 (outside its ends: at them).
    pub fn u_of(&self, f: f64) -> f64 {
        let u = if self.log {
            (f.max(self.lo) / self.lo).ln() / (self.hi / self.lo).ln()
        } else {
            (f - self.lo) / (self.hi - self.lo)
        };
        if u.is_finite() { u.clamp(0.0, 1.0) } else { 0.0 }
    }
    /// The frequency at `u` across the plot (0 to 1).
    pub fn f_at(&self, u: f64) -> f64 {
        let u = u.clamp(0.0, 1.0);
        if self.log {
            self.lo * (self.hi / self.lo).powf(u)
        } else {
            self.lo + (self.hi - self.lo) * u
        }
    }
    /// The frequencies written under the plot, each with where it is (0 to 1): the ends and the middle; on a
    /// logarithmic axis the ends and each power of ten between them at least a tenth of the width from them.
    pub fn ticks(&self) -> Vec<(f64, f64)> {
        if !self.log {
            return [0.0, 0.5, 1.0].iter().map(|&u| (u, self.f_at(u))).collect();
        }
        let mut out = vec![(0.0, self.lo)];
        let mut d = 10f64.powf(self.lo.log10().floor() + 1.0);
        while d < self.hi {
            let u = self.u_of(d);
            if u > 0.1 && u < 0.9 {
                out.push((u, d));
            }
            d *= 10.0;
        }
        out.push((1.0, self.hi));
        out
    }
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
    /// the pieces transformed (each of `n` samples), whether they were put together by the most, whether they
    /// overlap by half
    pub segments: usize,
    pub max_hold: bool,
    pub overlap: bool,
    /// the samples a second, and the hertz between two bins
    pub fs: f64,
    pub df: f64,
    /// each bin's amplitude, 0 Hz to fs / 2 (nfft / 2 + 1 of them)
    #[serde(skip)]
    pub amp: Vec<f64>,
    /// each bin's phase in radians, -π to π (the first piece's, from the range's start: a cosine 0)
    #[serde(skip)]
    pub phase: Vec<f64>,
    /// the highest bin above 0 Hz: its frequency and amplitude
    pub peak: Option<(f64, f64)>,
    /// the same read between the bins (`fine_peak`)
    pub fine: Option<(f64, f64)>,
    /// the spectra whose bins' most this is (`SpectrumSet::hold`; 0: not held, this one alone)
    pub held: usize,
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

    /// The bin nearest `f` Hz: its frequency and amplitude (None: past fs / 2 or before 0 Hz by more than a bin).
    pub fn at(&self, f: f64) -> Option<(f64, f64)> {
        let k = (f / self.df).round();
        if !k.is_finite() || k < 0.0 || k as usize >= self.amp.len() {
            return None;
        }
        let k = k as usize;
        Some((k as f64 * self.df, self.amp[k]))
    }

    /// The markers read (`at`): each one's frequency, the bin's and its level in the panel's terms, and the second's
    /// less the first's (frequency, level: dB, else the amplitude's difference).
    pub fn markers(&self, m: [Option<f64>; 2], db: bool) -> MarkersRead {
        let read = |f: Option<f64>| f.and_then(|f| self.at(f)).map(|(fb, a)| (fb, Self::level(a, db)));
        let (a, b) = (read(m[0]), read(m[1]));
        MarkersRead {
            a,
            b,
            delta: a.zip(b).map(|(a, b)| (b.0 - a.0, b.1 - a.1)),
            phase: [a.and_then(|a| self.phase_at(a.0)), b.and_then(|b| self.phase_at(b.0))],
        }
    }

    /// A marker read as text ("1.0010 kHz: -6.0 dBV").
    pub fn marker_text(&self, x: Option<(f64, f64)>, db: bool) -> String {
        match x {
            Some((f, l)) => format!("{}: {}", crate::time::fmt_freq(f), self.level_text(l, db)),
            None => "–".into(),
        }
    }

    /// The difference of the markers as text ("Δ 2.000 kHz, -20.0 dB").
    pub fn delta_text(&self, d: Option<(f64, f64)>, db: bool) -> String {
        match d {
            Some((df, dl)) => {
                let sign = if df < 0.0 { "-" } else { "" };
                let l = if db {
                    format!("{dl:.1} dB")
                } else {
                    crate::stats::fmt_value(dl, &self.unit)
                };
                format!("Δ {sign}{}, {l}", crate::time::fmt_freq(df.abs()))
            }
            None => "–".into(),
        }
    }

    /// The highest bin read between the bins as text ("1.0012 kHz: -0.1 dBV").
    pub fn fine_text(&self, db: bool) -> String {
        self.marker_text(self.fine.map(|(f, a)| (f, Self::level(a, db))), db)
    }

    /// The plot over `cols` columns, 0 Hz to fs / 2: each column the most of its bins (in dB or as they are), and
    /// the range to draw them in (dB: 120 dB below the most; else 0 to the most).
    pub fn columns(&self, cols: usize, db: bool) -> (Vec<f64>, [f64; 2]) {
        self.plot(cols, db, false, false)
    }

    /// The frequency axis (`log`: logarithmic from the first bin above 0 Hz; with no such bin, linear).
    pub fn axis(&self, log: bool) -> FreqAxis {
        let hi = self.fs / 2.0;
        if log && self.df > 0.0 && self.df < hi {
            FreqAxis {
                lo: self.df,
                hi,
                log: true,
            }
        } else {
            FreqAxis {
                lo: 0.0,
                hi,
                log: false,
            }
        }
    }

    /// The bins of column `c` of `cols` on `axis` (at least one).
    fn bins_of(&self, axis: &FreqAxis, c: usize, cols: usize) -> std::ops::Range<usize> {
        let nb = self.amp.len();
        let (lo, hi) = if axis.log {
            let b = |u: f64| ((axis.f_at(u) / self.df + 0.5).floor().max(0.0) as usize).min(nb);
            (b(c as f64 / cols as f64), b((c + 1) as f64 / cols as f64))
        } else {
            (c * nb / cols, (c + 1) * nb / cols)
        };
        let lo = lo.min(nb - 1);
        lo..hi.max(lo + 1).min(nb)
    }

    /// The phase of bin `k` in degrees where it is drawn (its amplitude at least `PHASE_FLOOR` of the most of any
    /// bin's).
    pub fn phase_deg(&self, k: usize) -> Option<f64> {
        let top = self
            .peak
            .map(|p| p.1)
            .unwrap_or(0.0)
            .max(self.amp.first().copied().unwrap_or(0.0));
        let a = *self.amp.get(k)?;
        (a > 0.0 && a >= top * PHASE_FLOOR).then(|| self.phase.get(k).copied().unwrap_or(0.0).to_degrees())
    }

    /// The phase at the bin nearest `f` Hz in degrees (`phase_deg`).
    pub fn phase_at(&self, f: f64) -> Option<f64> {
        let k = (f / self.df).round();
        (k.is_finite() && k >= 0.0)
            .then(|| self.phase_deg(k as usize))
            .flatten()
    }

    /// A phase as text ("30.0°", "–" where it is not drawn).
    pub fn phase_text(x: Option<f64>) -> String {
        x.map(|p| format!("{p:.1}°")).unwrap_or_else(|| "–".into())
    }

    /// The plot over `cols` columns on the frequency axis (`axis(log)`): each column the most of its bins (in dB or
    /// as they are), or with `phase` the phase in degrees of its highest bin (NaN where it is not drawn,
    /// `phase_deg`); and the range to draw them in (dB: 120 dB below the most; else 0 to the most; the phase -180 to
    /// 180).
    pub fn plot(&self, cols: usize, db: bool, log: bool, phase: bool) -> (Vec<f64>, [f64; 2]) {
        let nb = self.amp.len();
        if cols == 0 || nb == 0 {
            return (vec![], [0.0, 1.0]);
        }
        let axis = self.axis(log);
        let out: Vec<f64> = (0..cols)
            .map(|c| {
                let r = self.bins_of(&axis, c, cols);
                if phase {
                    let k = r.max_by(|&a, &b| self.amp[a].total_cmp(&self.amp[b])).unwrap_or(0);
                    return self.phase_deg(k).unwrap_or(f64::NAN);
                }
                let a = self.amp[r].iter().copied().fold(0.0, f64::max);
                Self::level(a, db)
            })
            .collect();
        if phase {
            return (out, [-180.0, 180.0]);
        }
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

/// The markers of a spectrum read (`SpectrumView::markers`): each one's frequency (its bin's) and level, and the
/// second's less the first's.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MarkersRead {
    pub a: Option<(f64, f64)>,
    pub b: Option<(f64, f64)>,
    pub delta: Option<(f64, f64)>,
    /// each one's phase in degrees (`SpectrumView::phase_at`)
    pub phase: [Option<f64>; 2],
}

/// The amplitude spectrum of `values` (`fs` samples a second) through `window` (module doc); values that are not
/// numbers taken as 0.
pub fn spectrum(line: &str, unit: &str, values: &[f64], fs: f64, window: Window, truncated: bool) -> SpectrumView {
    spectrum_of(line, unit, values, fs, window, truncated, Pieces::default())
}

/// Each bin's amplitude and phase of one piece of samples (`spectrum`'s steps): windowed, zero-padded to `nfft`,
/// single-sided and scaled by the window's sum; the phase `atan2(im, re)` (a cosine starting the piece: 0).
fn amplitudes(values: &[f64], w: &[f64], nfft: usize) -> (Vec<f64>, Vec<f64>) {
    let sum: f64 = w.iter().sum();
    let mut re = vec![0.0f64; nfft];
    let mut im = vec![0.0f64; nfft];
    for (i, (&v, &wi)) in values.iter().zip(w).enumerate() {
        re[i] = if v.is_finite() { v * wi } else { 0.0 };
    }
    fft(&mut re, &mut im);
    let half = nfft / 2;
    let scale = if sum > 0.0 { 1.0 / sum } else { 0.0 };
    let amp = (0..=half)
        .map(|k| {
            let m = re[k].hypot(im[k]) * scale;
            if k == 0 || k == half { m } else { 2.0 * m }
        })
        .collect();
    let phase = (0..=half).map(|k| im[k].atan2(re[k])).collect();
    (amp, phase)
}

/// `spectrum` of the samples cut into `pieces.segments` equal pieces (the last samples that do not fill one left
/// out; as many as leave each 2 samples at least): side by side, each `len / segments` samples, or overlapping by
/// half (`overlap`: each `2 len / (segments + 1)`, the next half of one later); each transformed alone, put together
/// by each bin's most (`max_hold`) or their power's mean (the root mean square of the amplitudes). The phase is the
/// first piece's.
pub fn spectrum_of(
    line: &str,
    unit: &str,
    values: &[f64],
    fs: f64,
    window: Window,
    truncated: bool,
    pieces: Pieces,
) -> SpectrumView {
    let len = values.len();
    let (segments, n, hop) = if pieces.overlap && pieces.segments > 1 {
        let segments = pieces.segments.min(SEGMENTS_MAX).min(len.saturating_sub(1).max(1));
        let n = 2 * len / (segments + 1);
        (segments, n, n / 2)
    } else {
        let segments = pieces.segments.clamp(1, SEGMENTS_MAX).min((len / 2).max(1));
        let n = len / segments;
        (segments, n, n)
    };
    let (max_hold, overlap) = (pieces.max_hold, pieces.overlap && segments > 1);
    let nfft = n.max(2).next_power_of_two();
    let w = window.weights(n);
    let mut amp = vec![0.0f64; nfft / 2 + 1];
    let mut phase = vec![];
    for s in 0..segments {
        let (a, p) = amplitudes(&values[s * hop..s * hop + n], &w, nfft);
        if s == 0 {
            phase = p;
        }
        for (x, y) in amp.iter_mut().zip(a) {
            *x = if max_hold { x.max(y) } else { *x + y * y };
        }
    }
    if !max_hold {
        for x in &mut amp {
            *x = (*x / segments as f64).sqrt();
        }
    }
    let df = fs / nfft as f64;
    let (peak, fine) = peaks(&amp, df);
    SpectrumView {
        line: line.into(),
        unit: unit.into(),
        n,
        nfft,
        truncated,
        segments,
        max_hold,
        overlap,
        fs,
        df,
        amp,
        phase,
        peak,
        fine,
        held: 0,
    }
}

/// The highest bin above 0 Hz of `amp` (its frequency and amplitude), and the same read between the bins
/// (`fine_peak`).
type Peaks = (Option<(f64, f64)>, Option<(f64, f64)>);
fn peaks(amp: &[f64], df: f64) -> Peaks {
    let peak = (1..amp.len())
        .max_by(|&a, &b| amp[a].total_cmp(&amp[b]))
        .map(|k| (k as f64 * df, amp[k]));
    let fine = peak.map(|(f, _)| fine_peak(amp, (f / df).round() as usize, df));
    (peak, fine)
}

/// Bin `k`'s peak read between the bins: the top of the parabola through the natural logarithms of its amplitude and
/// its two neighbours' (`p = (a - c) / (2 (a - 2b + c))` bins from it, at most half a bin; the amplitude
/// `exp(b - (a - c) p / 4)`); the bin as it is at either end, or where the three are not a peak.
pub fn fine_peak(amp: &[f64], k: usize, df: f64) -> (f64, f64) {
    let at = (k as f64 * df, amp.get(k).copied().unwrap_or(0.0));
    if k == 0 || k + 1 >= amp.len() {
        return at;
    }
    let ln = |x: f64| x.max(1e-300).ln();
    let (a, b, c) = (ln(amp[k - 1]), ln(amp[k]), ln(amp[k + 1]));
    let den = a - 2.0 * b + c;
    if den.is_nan() || den >= 0.0 {
        return at;
    }
    let p = (0.5 * (a - c) / den).clamp(-0.5, 0.5);
    ((k as f64 + p) * df, (b - 0.25 * (a - c) * p).exp())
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

/// What a spectrum was worked out from: the recording's lines (`Document::lines_id`), the line, its samples' map, the range, the
/// window.
#[derive(Clone, Debug, PartialEq)]
pub struct Key {
    pub lines: (u64, u64),
    pub line: String,
    pub map: (u64, u64),
    pub range: (i64, i64),
    pub window: Window,
    pub segments: usize,
    pub max_hold: bool,
    pub overlap: bool,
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

/// What a held spectrum's bins are: two spectra are held together only when they are the same (the line, its unit,
/// the rate, the transform's points, the window and the pieces).
#[derive(Clone, Debug, PartialEq)]
struct Bins {
    line: String,
    unit: String,
    fs: u64,
    nfft: usize,
    window: Window,
    segments: usize,
    max_hold: bool,
    overlap: bool,
}

struct HeldNow {
    bins: Bins,
    /// the last spectrum taken in (one asked for again is not taken in twice)
    last: Key,
    view: Arc<SpectrumView>,
}

/// The spectrum held over time (`SpectrumSet::hold`): each bin's most of the spectra worked out one after another
/// while it is on, the phase the last one's. A spectrum whose bins are not the held one's starts it again.
#[derive(Default)]
pub struct Held(Mutex<Option<HeldNow>>);

impl Held {
    /// `v` (worked out from `key`) taken in: the held spectrum with it.
    pub fn take(&self, key: &Key, v: &Arc<SpectrumView>) -> Arc<SpectrumView> {
        let mut g = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let bins = Bins {
            line: v.line.clone(),
            unit: v.unit.clone(),
            fs: v.fs.to_bits(),
            nfft: v.nfft,
            window: key.window,
            segments: v.segments,
            max_hold: v.max_hold,
            overlap: v.overlap,
        };
        let (amp, held) = match g.as_ref() {
            Some(h) if h.bins == bins && h.last == *key => return h.view.clone(),
            Some(h) if h.bins == bins => {
                let amp = h.view.amp.iter().zip(&v.amp).map(|(a, b)| a.max(*b)).collect();
                (amp, h.view.held + 1)
            }
            _ => (v.amp.clone(), 1),
        };
        let (peak, fine) = peaks(&amp, v.df);
        let view = Arc::new(SpectrumView {
            amp,
            peak,
            fine,
            held,
            ..(**v).clone()
        });
        *g = Some(HeldNow {
            bins,
            last: key.clone(),
            view: view.clone(),
        });
        view
    }
    /// What is held let go.
    pub fn clear(&self) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = None;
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
            lines: d.lines_id(),
            line: a.name.clone(),
            map: (a.map64.0.to_bits(), a.map64.1.to_bits()),
            range: (k0 as i64, k1 as i64),
            window: self.spectrum.window,
            segments: self.spectrum.segments,
            max_hold: self.spectrum.max_hold,
            overlap: self.spectrum.overlap,
        };
        let v = self.spectrum_cache.get(key.clone(), || {
            let (g, o) = a.map64;
            let v: Vec<f64> = a.values[k0..k1].iter().map(|&v| v as f64 * g + o).collect();
            let set = &self.spectrum;
            let pieces = Pieces {
                segments: set.segments,
                max_hold: set.max_hold,
                overlap: set.overlap,
            };
            spectrum_of(&a.name, &a.unit, &v, fs, set.window, truncated, pieces)
        });
        Some(if self.spectrum.hold {
            self.spectrum_held.take(&key, &v)
        } else {
            v
        })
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
            SpectrumCmd::Segments(n) => {
                if !(1..=SEGMENTS_MAX).contains(&n) {
                    return Err(format!("{}: {n}", crate::text::tr("spectrum.segments", self.lang)));
                }
                self.spectrum.segments = n;
            }
            SpectrumCmd::MaxHold(on) => self.spectrum.max_hold = on,
            SpectrumCmd::Overlap(on) => self.spectrum.overlap = on,
            SpectrumCmd::LogFreq(on) => self.spectrum.log_freq = on,
            SpectrumCmd::Phase(on) => self.spectrum.phase = on,
            SpectrumCmd::Hold(on) => {
                self.spectrum.hold = on;
                self.spectrum_held.clear();
            }
            SpectrumCmd::ClearHold => self.spectrum_held.clear(),
            SpectrumCmd::Marker { which, freq } => {
                if which > 1 || freq.is_some_and(|f| !(f.is_finite() && f >= 0.0)) {
                    return Err("a marker is 0 or 1, at a frequency of 0 Hz or more".into());
                }
                self.spectrum.markers[which] = freq;
            }
            SpectrumCmd::MarkerAtPeak(which) => {
                if which > 1 {
                    return Err("a marker is 0 or 1".into());
                }
                let f = self.spectrum_view().and_then(|v| v.fine).map(|(f, _)| f);
                self.spectrum.markers[which] = Some(f.ok_or_else(|| crate::text::tr("spectrum.none", self.lang))?);
            }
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
    fn the_phase_of_a_cosine_from_the_ranges_start() {
        // 64 Hz on a bin: a cosine at 30° reads 30°, a sine -90°, for every window; bins far below the peak none
        let tau = std::f64::consts::TAU;
        for w in Window::ALL {
            let v: Vec<f64> = (0..1024)
                .map(|i| 2.0 * (tau * 64.0 * i as f64 / 1024.0 + 30f64.to_radians()).cos())
                .collect();
            let s = spectrum("A0", "V", &v, 1024.0, w, false);
            let p = s.phase_at(64.0).unwrap();
            assert!((p - 30.0).abs() < 0.5, "{w:?} {p}");
            let v: Vec<f64> = (0..1024).map(|i| (tau * 64.0 * i as f64 / 1024.0).sin()).collect();
            let s = spectrum("A0", "V", &v, 1024.0, w, false);
            assert!((s.phase_at(64.0).unwrap() + 90.0).abs() < 0.5, "{w:?}");
            assert_eq!(s.phase_at(300.0), None, "{w:?}");
        }
        // plotted: the column of 64 Hz at -90°, those of no level NaN, the range -180 to 180
        let v: Vec<f64> = (0..1024).map(|i| (tau * 64.0 * i as f64 / 1024.0).sin()).collect();
        let s = spectrum("A0", "V", &v, 1024.0, Window::Rect, false);
        let (cols, range) = s.plot(513, true, false, true);
        assert_eq!(range, [-180.0, 180.0]);
        assert!((cols[64] + 90.0).abs() < 0.5, "{}", cols[64]);
        assert!(cols[200].is_nan());
        assert_eq!(SpectrumView::phase_text(Some(-90.04)), "-90.0°");
        assert_eq!(SpectrumView::phase_text(None), "–");
        // a marker reads it
        let m = s.markers([Some(64.2), Some(300.0)], true);
        assert!((m.phase[0].unwrap() + 90.0).abs() < 0.5);
        assert_eq!(m.phase[1], None);
    }

    #[test]
    fn pieces_overlapping_by_half() {
        // 1000 samples in 3 pieces: side by side 333 each; overlapping by half 500 each (0, 250, 500)
        let tau = std::f64::consts::TAU;
        let v: Vec<f64> = (0..1000).map(|i| (tau * 100.0 * i as f64 / 1000.0).sin()).collect();
        let p = |overlap| Pieces {
            segments: 3,
            max_hold: false,
            overlap,
        };
        let a = spectrum_of("A0", "V", &v, 1000.0, Window::Hann, false, p(false));
        let b = spectrum_of("A0", "V", &v, 1000.0, Window::Hann, false, p(true));
        assert_eq!((a.n, a.nfft, a.overlap), (333, 512, false));
        assert_eq!((b.n, b.nfft, b.segments, b.overlap), (500, 512, 3, true));
        // a steady sine reads the same either way
        let pa = a.fine.unwrap();
        let pb = b.fine.unwrap();
        assert!(
            (pa.0 - 100.0).abs() < 1.0 && (pb.0 - 100.0).abs() < 1.0,
            "{pa:?} {pb:?}"
        );
        assert!((pa.1 - 1.0).abs() < 0.05 && (pb.1 - 1.0).abs() < 0.05, "{pa:?} {pb:?}");
        // one piece: no overlap; as many as leave 2 samples each
        let one = spectrum_of(
            "A0",
            "V",
            &v,
            1000.0,
            Window::Hann,
            false,
            Pieces {
                segments: 1,
                max_hold: false,
                overlap: true,
            },
        );
        assert_eq!((one.n, one.overlap), (1000, false));
        let many = spectrum_of(
            "A0",
            "V",
            &v[..10],
            1000.0,
            Window::Hann,
            false,
            Pieces {
                segments: 1024,
                max_hold: false,
                overlap: true,
            },
        );
        assert_eq!((many.segments, many.n), (9, 2));
        // the noise spreads less with more pieces: white noise's bins closer to their mean
        let mut x = 12345u64;
        let noise: Vec<f64> = (0..8192)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 11) as f64 / (1u64 << 53) as f64 - 0.5
            })
            .collect();
        let spread = |s: &SpectrumView| {
            let a = &s.amp[1..s.amp.len() - 1];
            let m = a.iter().sum::<f64>() / a.len() as f64;
            (a.iter().map(|v| (v - m) * (v - m)).sum::<f64>() / a.len() as f64).sqrt() / m
        };
        let side = spectrum_of(
            "x",
            "V",
            &noise,
            1.0,
            Window::Hann,
            false,
            Pieces {
                segments: 15,
                max_hold: false,
                overlap: false,
            },
        );
        let over = spectrum_of(
            "x",
            "V",
            &noise,
            1.0,
            Window::Hann,
            false,
            Pieces {
                segments: 15,
                max_hold: false,
                overlap: true,
            },
        );
        assert!(
            spread(&over) < spread(&side) * 1.2,
            "{} {}",
            spread(&over),
            spread(&side)
        );
        assert!(over.n > side.n);
    }

    #[test]
    fn a_logarithmic_frequency_axis() {
        // 1024 samples at 1024 Hz: bins of 1 Hz, the axis 1 Hz to 512 Hz
        let tau = std::f64::consts::TAU;
        let v: Vec<f64> = (0..1024).map(|i| (tau * 10.0 * i as f64 / 1024.0).sin()).collect();
        let s = spectrum("A0", "V", &v, 1024.0, Window::Rect, false);
        let ax = s.axis(true);
        assert_eq!((ax.lo, ax.hi, ax.log), (1.0, 512.0, true));
        assert_eq!(ax.u_of(1.0), 0.0);
        assert_eq!(ax.u_of(512.0), 1.0);
        assert!((ax.u_of(ax.f_at(0.3)) - 0.3).abs() < 1e-12);
        assert_eq!(ax.u_of(0.0), 0.0);
        // 10 Hz at log(10)/log(512) of the width; the ticks: the ends, 10 and 100
        let u10 = 10f64.ln() / 512f64.ln();
        assert!((ax.u_of(10.0) - u10).abs() < 1e-12);
        let t: Vec<f64> = ax.ticks().iter().map(|t| t.1).collect();
        assert_eq!(t, [1.0, 10.0, 100.0, 512.0]);
        // linear: 0, the middle, the end
        let lin = s.axis(false);
        assert_eq!(lin.ticks(), [(0.0, 0.0), (0.5, 256.0), (1.0, 512.0)]);
        // the plot: the sine's column where 10 Hz is, every column one bin at least
        let (cols, _) = s.plot(100, true, true, false);
        let top = (0..100).max_by(|&a, &b| cols[a].total_cmp(&cols[b])).unwrap();
        assert!((top as f64 / 100.0 - u10).abs() < 0.02, "{top}");
        assert!(cols.iter().all(|c| c.is_finite()));
        // the linear plot as it was (`columns`)
        assert_eq!(s.plot(64, true, false, false), s.columns(64, true));
        // no bin above 0 Hz but half the rate: linear
        let two = spectrum("A0", "V", &[1.0, -1.0], 2.0, Window::Rect, false);
        assert!(!two.axis(true).log);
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
