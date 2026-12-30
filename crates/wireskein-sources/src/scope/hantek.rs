//! Hantek's commands: MPO6000 / DPO6000. One question brings the samples of every line that is on, a packet each time it
//! is asked, the first with a header of 128 bytes (`:WAVeform:DATA:ALL?`).
//!
//! Its programming guide (V1.1) leaves open what a sample's counts are: how many to a division, from where, and which
//! way the offset goes. The guides of Hantek's later series say 24 to a division from 128, the offset taken off. What
//! holds is told by the scope: it measures each channel's highest and lowest voltage itself (`VMAX`, `VMIN`), and the
//! reading that gives those is taken. Where none does, the samples are not what they are thought to be, and nothing is
//! made of them.

use super::*;

pub(super) struct Hantek;

const ALL: &str = ":WAVeform:DATA:ALL?";
/// The header of the first packet, and of each after it.
const HEAD: [usize; 2] = [128, 29];
/// The screen's divisions at the most, which it keeps where its memory is set to AUTO.
const WIDE: f64 = 12.0;
/// The digital lines of a group (LA1 to LA4, D10 to D13 ... D40 to D43 on its screen): a byte a sample.
const GROUP: usize = 4;

/// One of those of these commands, by who it says it is (some say no more than `ODM`).
pub(super) fn is_one(maker: &str, model: &str) -> bool {
    let model = model.to_ascii_uppercase();
    (maker.contains("HANTEK") || maker == "ODM") && (model.starts_with("MPO6") || model.starts_with("DPO6"))
}

/// A field of a packet's header, a number written out.
fn field(p: &[u8], at: std::ops::Range<usize>) -> Result<usize> {
    let s = p.get(at).map(|b| String::from_utf8_lossy(b).trim().to_string());
    s.and_then(|s| s.parse().ok()).ok_or_else(|| {
        Error::Protocol("the scope's samples come with a header of another form than its guide's".into())
    })
}

fn rate(l: &mut Link) -> Result<f64> {
    // (its guide writes it `2,500,000`)
    let s = l.ask(":ACQuire:SRATe?")?.replace(',', "");
    number(&s)
        .filter(|r| *r > 0.0)
        .ok_or_else(|| Error::Protocol(format!("the scope answers :ACQuire:SRATe? with {s:?}, no rate")))
}

/// Every line that is on, by its name (`CH2`; a group of digital ones `LA3`), a byte a sample.
fn every(l: &mut Link, told: &mut Told) -> Result<HashMap<String, Vec<u8>>> {
    let mut over = vec![];
    let mut p = l.packet(ALL, &mut over)?;
    // (a program before this one may have left off in the middle: on to the next beginning)
    let begins = |p: &[u8]| Ok::<bool, Error>(matches!(field(p, 20..29)?, n if n == 0 || n == field(p, 2..11)?));
    while !begins(&p)? {
        told.on(0)?;
        p = l.packet(ALL, &mut over)?;
    }
    if p.len() < HEAD[0] {
        return Err(Error::Protocol(format!(
            "the scope's samples begin with {} bytes, less than their header is",
            p.len()
        )));
    }
    let total = field(&p, 11..20)?;
    let on = |at: usize| (p[at] & 2 != 0, p[at] & 1 != 0);
    let mut lines = vec![];
    for (at, name, first) in [(75, "CH", 1), (76, "CH", 3), (77, "LA", 1), (78, "LA", 3)] {
        let (a, b) = on(at);
        lines.extend(a.then(|| format!("{name}{first}")));
        lines.extend(b.then(|| format!("{name}{}", first + 1)));
    }
    let mut all = p[HEAD[0]..].to_vec();
    told.on(all.len())?;
    let mut none = 0;
    while all.len() < total && none < 2 {
        let p = l.packet(ALL, &mut over)?;
        if !all.is_empty() && field(&p, 20..29)? == 0 {
            // (from its beginning again: that was all)
            break;
        }
        let more = p.get(HEAD[1]..).unwrap_or_default();
        none = if more.is_empty() { none + 1 } else { 0 };
        all.extend_from_slice(more);
        told.on(more.len())?;
    }
    if lines.is_empty() || all.is_empty() {
        return Err(Error::Runtime("the scope holds no samples of a line".into()));
    }
    if !all.len().is_multiple_of(lines.len()) {
        return Err(Error::Protocol(format!(
            "the scope sends {} bytes for {} lines ({}), not as many of each",
            all.len(),
            lines.len(),
            lines.join(", ")
        )));
    }
    let n = all.len() / lines.len();
    Ok(lines.into_iter().zip(all.chunks(n).map(<[u8]>::to_vec)).collect())
}

/// What a sample's byte is: signed or from 128, how many counts a division has, and whether the offset is added.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Reading {
    signed: bool,
    per: f64,
    plus: bool,
}

impl Reading {
    /// The later guides' first, then those of other makers of such commands.
    fn all() -> impl Iterator<Item = Reading> {
        [false, true].into_iter().flat_map(|signed| {
            [24.0, 25.0, 25.6]
                .into_iter()
                .flat_map(move |per| [false, true].map(|plus| Reading { signed, per, plus }))
        })
    }
    fn volts(&self, code: u8, scale: f64, offset: f64) -> f64 {
        let c = if self.signed {
            code as i8 as f64
        } else {
            code as f64 - 128.0
        };
        c * scale / self.per + if self.plus { offset } else { -offset }
    }
    /// How far the lowest and highest of `codes` are from those measured.
    fn off(&self, codes: &[u8], scale: f64, offset: f64, measured: (f64, f64)) -> f64 {
        // (a signed one's order: 128 is the least)
        let turned = |c: &u8| if self.signed { c ^ 0x80 } else { *c };
        let low = codes.iter().copied().min_by_key(turned).unwrap_or(0);
        let high = codes.iter().copied().max_by_key(turned).unwrap_or(0);
        let v = |c| self.volts(c, scale, offset);
        (v(low) - measured.0).abs().max((v(high) - measured.1).abs())
    }
}

/// The reading of `codes` that gives what the scope measures, from the lowest to the highest voltage.
fn reading(id: &str, codes: &[u8], scale: f64, offset: f64, measured: (f64, f64)) -> Result<Reading> {
    // (which bytes there are is enough: not all of a long memory for each)
    let mut there = [false; 256];
    codes.iter().for_each(|c| there[*c as usize] = true);
    let codes: Vec<u8> = (0..=255).filter(|c| there[*c as usize]).collect();
    let mut best = (f64::MAX, Reading::all().next().expect("some"));
    for r in Reading::all() {
        let off = r.off(&codes, scale, offset, measured);
        // (of two as good, the one before)
        if off < best.0 - 0.01 * scale {
            best = (off, r);
        }
    }
    // (it measures what is on its screen, perhaps not every sample: a few counts, or a little of the whole)
    if best.0 > 0.16 * scale + 0.06 * (measured.1 - measured.0).abs() {
        let r = Reading::all().next().expect("some");
        let v: Vec<f64> = codes.iter().map(|c| r.volts(*c, scale, offset)).collect();
        let (low, high) = v.iter().fold((f64::MAX, f64::MIN), |a, v| (a.0.min(*v), a.1.max(*v)));
        return Err(Error::Protocol(format!(
            "{id}: the scope measures {:.4} to {:.4} V, its samples read as {low:.4} to {high:.4} V: they are of another \
             form than is known here, and nothing is made of them",
            measured.0, measured.1
        )));
    }
    Ok(best.1)
}

/// What the scope measures of a channel, where it has an answer (one it cannot give is a number past all volts).
fn measured(l: &mut Link, channel: &str) -> Result<Option<(f64, f64)>> {
    let mut one = |what: &str| -> Result<Option<f64>> {
        let s = l.maybe(&format!(":MEASure:ITEM? {what},{channel}"))?;
        Ok(s.and_then(|s| number(&s)).filter(|v| v.abs() < 1e6))
    };
    let (low, high) = (one("VMIN")?, one("VMAX")?);
    Ok(low.zip(high).filter(|(a, b)| a <= b))
}

impl Maker for Hantek {
    fn name(&self) -> &'static str {
        "Hantek"
    }

    fn state(&self, l: &mut Link, model: &str) -> Result<State> {
        let mut s = State::default();
        s.analog_on(l, channels(model), |l, n| l.ask(&format!(":CHANnel{n}:DISPlay?")))?;
        // (a DPO without the option stays silent)
        for g in 0..LOGIC / GROUP {
            let Some(on) = l.maybe(&format!(":LA:POD{}:DISPlay?", g + 1))? else {
                break;
            };
            if is_on(&on) {
                s.on.extend((g * GROUP..(g + 1) * GROUP).map(|d| format!("D{d}")));
            }
        }
        let rate = rate(l)?;
        let deep = l.ask(":ACQuire:MDEPth?")?.replace(',', "");
        let n = match number(&deep) {
            Some(n) => n,
            // (AUTO)
            None => rate * l.number(":TIMebase:MAIN:SCALe?")? * WIDE,
        };
        let of = (rate, n.round() as u64);
        s.analog = s.on.iter().any(|id| id.starts_with('C')).then_some(of);
        s.logic = s.on.iter().any(|id| id.starts_with('D')).then_some(of);
        Ok(s)
    }

    fn single(&self, l: &mut Link) -> Result<()> {
        l.say(":SINGle")
    }
    fn stop(&self, l: &mut Link) -> Result<()> {
        l.say(":STOP")
    }
    fn stopped(&self, l: &mut Link) -> Result<bool> {
        Ok(l.ask(":TRIGger:STATus?")?.eq_ignore_ascii_case("stop"))
    }
    fn ready(&self, l: &mut Link) -> Result<()> {
        let no = |what: &str| Err(Error::Value(format!("the scope is set to {what}")));
        if !l.ask(":TIMebase:MODE?")?.to_ascii_uppercase().starts_with("MAIN") {
            return no("roll or XY: set its time base to YT");
        }
        if l.ask(":ACQuire:TYPE?")?.to_ascii_uppercase().starts_with("PEAK") {
            return no("peak detection, whose samples are two of each time: set it to normal");
        }
        Ok(())
    }

    fn read(&self, l: &mut Link, id: &str, n: u64, pods: &mut Pods, told: &mut Told) -> Result<Line> {
        let logic = logic_line(id);
        if let Some(line) = logic.and_then(|d| pods.line(d)) {
            return Ok(line);
        }
        if pods.1.is_empty() {
            pods.1 = every(l, told)?;
        }
        let off = || Error::Runtime(format!("the scope sends no samples of {id}"));
        let rate = rate(l)?;
        // (-1: before or after what it holds, -2: it has not triggered)
        let at = l.number(":TRIGger:POSition?")?;
        let first = if at >= 0.0 { -at / rate } else { 1.0 / rate };
        if let Some(d) = logic {
            let of = |k: usize| pods.1.get(&format!("LA{}", d / 8 * 2 + k + 1));
            let (low, high) = (of(0), of(1));
            let long = low.or(high).ok_or_else(off)?.len();
            let four = |g: Option<&Vec<u8>>, k: usize| g.map_or(0, |g| g[k] & 0xF);
            let b = (0..long).map(|k| four(low, k) | four(high, k) << 4).collect();
            return Ok(pods.add(
                d,
                Pod {
                    first,
                    rate,
                    b,
                    of: n.min(long as u64),
                },
            ));
        }
        let codes = pods.1.get(id).ok_or_else(off)?;
        let channel = id.replace("CH", "CHANnel");
        let scale = l.number(&format!(":{channel}:SCALe?"))?;
        let offset = l.number(&format!(":{channel}:OFFSet?"))?;
        let r = match measured(l, &channel)? {
            Some(m) => reading(id, codes, scale, offset, m)?,
            None => {
                told.notes.push(format!(
                    "{id}: its volts could not be compared with the scope's own measurement: compare them with its screen"
                ));
                Reading::all().next().expect("some")
            }
        };
        let volts: Vec<f64> = codes.iter().map(|c| r.volts(*c, scale, offset)).collect();
        let whole = volts.len() as u64;
        Ok(Line::volts(first, rate, volts, n.min(whole)))
    }
}
