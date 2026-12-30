//! The commands Siglent's scopes had before (SDS1000X-E, SDS1000X, SDS2000X, SDS2000X-E): a scope of these stays silent
//! to the others.

use super::*;

pub(super) struct SiglentX;

/// Its screen is wider than the later ones', and its samples are 25 codes a division.
const ACROSS: f64 = 14.0;
const CODES: f64 = 25.0;
/// The points read at a time: of the logic lines, whole bytes.
const PIECE: u64 = 1_000_000;

/// Whether the model is one of these: an X after its number (an SDS1102CML's screen is of another width).
pub(super) fn is_one(model: &str) -> bool {
    let after = model.trim_start_matches(|c: char| !c.is_ascii_digit());
    let after = after.trim_start_matches(|c: char| c.is_ascii_digit());
    after.trim_start().starts_with(['X', 'x'])
}

impl Maker for SiglentX {
    fn name(&self) -> &'static str {
        "Siglent"
    }

    fn state(&self, l: &mut Link, model: &str) -> Result<State> {
        // (answers without the command before them)
        l.say("CHDR OFF")?;
        let mut s = State::default();
        s.analog_on(l, channels(model), |l, n| l.bare(&format!("C{n}:TRA?")))?;
        if let Some(ch) = s.on.first() {
            let n = l.bare_number(&format!("SANU? {}", ch.replace("CH", "C")))?;
            s.analog = Some((l.bare_number("SARA?")?, n.round() as u64));
        }
        if l.maybe("DGST?")?.is_some_and(|x| x.ends_with("ON")) {
            for d in 0..LOGIC {
                if is_on(&l.bare(&format!("D{d}:DGCH?"))?) {
                    s.on.push(format!("D{d}"));
                }
            }
            // (how many there are is not told: a screen of them)
            let rate = l.bare_number("DI:SARA?")?;
            let n = rate * l.bare_number("TDIV?")? * ACROSS;
            s.logic = Some((rate, n.round() as u64));
        }
        Ok(s)
    }

    fn single(&self, l: &mut Link) -> Result<()> {
        l.say("TRMD SINGLE")?;
        l.say("ARM")
    }
    fn stop(&self, l: &mut Link) -> Result<()> {
        l.say("STOP")
    }
    fn stopped(&self, l: &mut Link) -> Result<bool> {
        Ok(l.bare("SAST?")?.eq_ignore_ascii_case("stop"))
    }

    fn read(&self, l: &mut Link, id: &str, n: u64, _pods: &mut Pods, told: &mut Told) -> Result<Line> {
        let logic = logic_line(id).is_some();
        let source = id.replace("CH", "C");
        let (tdiv, delay) = (l.bare_number("TDIV?")?, l.bare_number("TRDL?")?);
        let rate = l.bare_number(if logic { "DI:SARA?" } else { "SARA?" })?;
        let (gain, offset) = if logic {
            (0.0, 0.0)
        } else {
            let gain = l.bare_number(&format!("{source}:VDIV?"))? / CODES;
            (gain, l.bare_number(&format!("{source}:OFST?"))?)
        };
        let mut line = Line::volts(delay - tdiv * ACROSS / 2.0, rate, vec![], n);
        let mut at = 0;
        while at < n {
            let points = PIECE.min(n - at);
            l.say(&format!("WFSU SP,0,NP,{points},FP,{at}"))?;
            // (a logic line's header counts its points, eight of them in a byte)
            let b = l.block(&format!("{source}:WF? DAT2"), |said| match said {
                _ if said > points => Err(Error::Protocol(format!(
                    "the scope sends {said} for the {points} samples asked for"
                ))),
                _ if logic => Ok(said.div_ceil(8)),
                _ => Ok(said),
            })?;
            if b.is_empty() {
                break;
            }
            told.on(b.len())?;
            let have = if logic {
                let bits = b.iter().flat_map(|x| (0..8).map(move |k| x >> k & 1));
                line.levels.extend(bits.take(points as usize));
                b.len() as u64 * 8
            } else {
                line.volts.extend(b.iter().map(|x| *x as i8 as f64 * gain - offset));
                b.len() as u64
            };
            if have < points {
                break;
            }
            at += points;
        }
        Ok(line)
    }
}
