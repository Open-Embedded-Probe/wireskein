//! Hantek's commands: MPO6000 / DPO6000, and HRDO2000. One question brings the samples of every line that is on, a
//! packet each time it is asked, the first with a header of 128 bytes (`:WAVeform:DATA:ALL?`).
//!
//! The MPO6000's programming guide (V1.1) leaves open what a sample's counts are: how many to a division, from where,
//! and which way the offset goes. The guides of Hantek's later series say 24 to a division from 128, the offset taken off. What
//! holds is told by the scope: it measures each channel's highest and lowest voltage itself (`VMAX`, `VMIN`), and the
//! reading that gives those is taken. Where none does, the samples are not what they are thought to be, and nothing is
//! made of them.
//!
//! The HRDO2000's says what a count is, and where the trigger was in the first packet's header; the lengths of a
//! packet that the MPO6000 has there it calls reserved, so a packet ends where nothing more comes.

use super::*;

pub(super) struct Hantek {
    /// an HRDO2000: what differs from an MPO6000
    hrdo: bool,
}

const ALL: &str = ":WAVeform:DATA:ALL?";
/// The header of the first packet, and of each after it.
const HEAD: [usize; 2] = [128, 29];
const RATE: &str = "Sa/s with the samples";
/// The first packet's header, kept beside the lines' samples.
const FIRST: &str = "first";
/// The screen's divisions at the most, which it keeps where its memory is set to AUTO.
const WIDE: f64 = 12.0;
/// The digital lines of a group (LA1 to LA4, D10 to D13 ... D40 to D43 on its screen): a byte a sample.
const GROUP: usize = 4;

/// The one of these commands that it is, by who it says it is (some say no more than `ODM`).
pub(super) fn of(maker: &str, model: &str) -> Option<&'static Hantek> {
    let model = model.to_ascii_uppercase();
    let known = |k: &[&str]| k.iter().any(|k| model.starts_with(k));
    match maker.contains("HANTEK") || maker == "ODM" {
        true if known(&["MPO6", "DPO6"]) => Some(&Hantek { hrdo: false }),
        true if known(&["HRDO2"]) => Some(&Hantek { hrdo: true }),
        _ => None,
    }
}

/// Whether a packet is a first one, or the first again: by how far it says it is; an HRDO2000's, where that is
/// reserved, and any that is to be `sure`, by the lines that are on and the rate its header has.
fn begins(p: &[u8], hrdo: bool, sure: bool) -> Result<bool> {
    if !hrdo {
        let n = field(p, 20..29)?;
        if n > 0 && n != field(p, 2..11)? {
            return Ok(false);
        }
        // (so says one after a first without samples, too, or after one as long as itself: which lines are on tells)
        if !sure || p.len() < HEAD[0] {
            return Ok(true);
        }
    }
    field(p, 11..20)?;
    let rate = p.get(79..88).map(|b| String::from_utf8_lossy(b).replace(',', ""));
    Ok(p.len() >= HEAD[0]
        && p[75..79].iter().all(|b| (b'0'..=b'3').contains(b))
        && rate.and_then(|r| number(&r)).is_some_and(|r| r > 0.0))
}

/// The first sample's time from the trigger, as an HRDO2000's header has it: how long before the trigger it is, in ps.
fn before(head: &[u8], long: f64) -> Result<f64> {
    let b = head.get(103..111).and_then(|b| b.try_into().ok());
    let s = b.map(|b| i64::from_le_bytes(b) as f64 * 1e-12);
    // (a trigger far off the record is one its delay put there)
    s.filter(|s| s.abs() <= 1000.0 * long)
        .map(|s| -s)
        .ok_or_else(|| Error::Protocol("the scope does not say where its trigger was as its guide has it".into()))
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

/// How many newlines, that are no samples, each packet can end with for all of them together to be `long` bytes.
fn beyond(parts: &[Vec<u8>], long: impl Fn(usize) -> bool) -> Vec<usize> {
    let got: usize = parts.iter().map(Vec::len).sum();
    let ends = |p: &Vec<u8>, n: usize| p.len() >= n && p[p.len() - n..].iter().all(|b| *b == b'\n');
    let all = |n: &usize| parts.iter().all(|p| ends(p, *n)) && long(got - n * parts.len());
    (0..=2).filter(all).collect()
}

/// Every line that is on, by its name (`CH2`; a group of digital ones `LA3`), a byte a sample.
fn every(l: &mut Link, hrdo: bool, told: &mut Told) -> Result<HashMap<String, Vec<u8>>> {
    let mut over = vec![];
    let mut next = |l: &mut Link| if hrdo { l.unsaid(ALL) } else { l.packet(ALL, &mut over) };
    let mut p = next(l)?;
    // (a program before this one may have left off in the middle: on to the next beginning)
    let mut past = 0;
    // (once around for a header of the guide's form, and once more for one that only says it is the first)
    while !begins(&p, hrdo, past <= field(&p, 11..20)? + HEAD[0] + p.len())? {
        past += p.len();
        if past > 2 * (field(&p, 11..20)? + HEAD[0]) + p.len() * 2 {
            return Err(Error::Protocol(
                "the scope's samples come without the header they begin with".into(),
            ));
        }
        told.on(0)?;
        p = next(l)?;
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
    let mut parts = vec![p[HEAD[0]..].to_vec()];
    let mut got = parts[0].len();
    told.on(got)?;
    let mut none = 0;
    // (an HRDO2000's may each have a newline or two that are no samples)
    let whole = |parts: &[Vec<u8>], got: usize| match hrdo {
        true => !beyond(parts, |n| n == total).is_empty() || got > total + 2 * parts.len(),
        false => got >= total,
    };
    while !whole(&parts, got) && none < 2 {
        let p = next(l)?;
        let again = if hrdo {
            begins(&p, hrdo, true)?
        } else {
            field(&p, 20..29)? == 0
        };
        if parts.iter().any(|p| p.len() > 2 * hrdo as usize) && again {
            // (from its beginning again: that was all)
            break;
        }
        let more = p.get(HEAD[1]..).unwrap_or_default();
        none = if more.len() <= 2 * hrdo as usize { none + 1 } else { 0 };
        got += more.len();
        told.on(more.len())?;
        parts.push(more.to_vec());
    }
    if hrdo {
        // (where they are not as many as it says: what is as many of each line, if that is one number)
        let each = beyond(&parts, |n| n > 0 && n.is_multiple_of(lines.len().max(1)));
        let n = match (beyond(&parts, |n| n == total).first(), &each[..]) {
            (Some(n), _) | (None, [n]) => *n,
            _ => {
                return Err(Error::Protocol(format!(
                    "the scope sends {got} bytes in {} packets, not the {total} it says",
                    parts.len()
                )));
            }
        };
        parts.iter_mut().for_each(|p| p.truncate(p.len() - n));
    }
    // (whether it counts the headers is not said: with them all, with the first one's, or without)
    let full = parts.iter().filter(|p| !p.is_empty()).count().max(1);
    let heads = [
        0,
        HEAD[0],
        HEAD[0] - HEAD[1],
        HEAD[0] + HEAD[1] * (full - 1),
        HEAD[1] * full,
    ];
    if !hrdo && got < total && !heads.contains(&(total - got)) {
        if got + HEAD[0] + HEAD[1] * parts.len() < total {
            return Err(Error::Protocol(format!(
                "the scope sends {got} bytes of the {total} it says it holds"
            )));
        }
        told.notes.push(format!(
            "the scope sends {got} bytes and says it holds {total}: the end of the samples may be missing"
        ));
    }
    let all = parts.concat();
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
    let mut out: HashMap<_, _> = lines.into_iter().zip(all.chunks(n).map(<[u8]>::to_vec)).collect();
    out.insert(FIRST.into(), p[..HEAD[0]].to_vec());
    Ok(out)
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
    /// How many of `codes` are the least and the greatest a sample can be: a signal cut there goes further.
    fn ends(&self, codes: &[u8]) -> [usize; 2] {
        let (low, high) = if self.signed { (0x80, 0x7F) } else { (0, 0xFF) };
        [low, high].map(|end| codes.iter().filter(|c| **c == end).count())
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
        s.thought = number(&deep).is_none();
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
    fn unseen(&self) -> Option<&'static str> {
        Some(
            "the scope was not seen to run: it takes nothing new while its waveform recording or playback is on, and this \
             would be what it held before",
        )
    }
    fn stop(&self, l: &mut Link) -> Result<()> {
        l.say(if self.hrdo { ":RUNing OFF" } else { ":STOP" })
    }
    fn stopped(&self, l: &mut Link) -> Result<bool> {
        Ok(l.ask(":TRIGger:STATus?")?.eq_ignore_ascii_case("stop"))
    }
    fn readable(&self, l: &mut Link) -> Result<()> {
        let no = |what: &str| Err(Error::Value(format!("the scope is set to {what}")));
        // (the HRDO2000's guide names it without saying what it answers)
        let mode = match self.hrdo {
            true => l.maybe(":TIMebase:MODE?")?,
            false => Some(l.ask(":TIMebase:MODE?")?),
        };
        if mode.is_some_and(|m| !m.to_ascii_uppercase().starts_with("MAIN")) {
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
            pods.1 = every(l, self.hrdo, told)?;
        }
        let off = || Error::Runtime(format!("the scope sends no samples of {id}"));
        let rate = rate(l)?;
        // (its samples say the rate too: set anew since they were taken, they are not of this one)
        let said = pods.1[FIRST]
            .get(79..88)
            .map(|b| String::from_utf8_lossy(b).replace(',', ""));
        if let Some(own) = said.and_then(|s| number(&s)).filter(|r| *r > 0.0)
            && (own / rate - 1.0).abs() > 0.01
            && !told.notes.iter().any(|n| n.contains(RATE))
        {
            told.notes.push(format!(
                "the scope says {rate} Sa/s, and {own} {RATE}: compare the times with its screen"
            ));
        }
        let first = if self.hrdo {
            let long = pods
                .1
                .iter()
                .filter(|p| p.0 != FIRST)
                .map(|p| p.1.len())
                .max()
                .unwrap_or(0);
            before(&pods.1[FIRST], long as f64 / rate)?
        } else {
            // (-1: before or after what it holds, -2: it has not triggered)
            let at = l.number(":TRIGger:POSition?")?;
            if at >= 0.0 { -at / rate } else { 1.0 / rate }
        };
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
        for (n, end) in r.ends(codes).into_iter().zip(["bottom", "top"]) {
            // (one or two may be noise at the very end of it)
            if n > 2 {
                told.notes.push(format!(
                    "{id}: cut at the {end} of what the scope measures ({n} samples): the signal goes further; more \
                     volts a division, or another offset, show it whole"
                ));
            }
        }
        let volts: Vec<f64> = codes.iter().map(|c| r.volts(*c, scale, offset)).collect();
        let whole = volts.len() as u64;
        Ok(Line::volts(first, rate, volts, n.min(whole)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_at_the_ends_of_the_converter_are_counted() {
        let by = |signed| Reading {
            signed,
            per: 24.0,
            plus: false,
        };
        assert_eq!(by(false).ends(&[0, 1, 128, 255, 255, 254]), [1, 2]);
        assert_eq!(by(true).ends(&[0x80, 0x80, 0, 255, 0x7F]), [2, 1]);
    }
}
