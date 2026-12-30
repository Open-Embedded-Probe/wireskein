//! Teledyne LeCroy's scopes of the MAUI kind (WaveSurfer, HDO, WaveRunner, WavePro, WaveMaster), by their remote
//! control manual: the IEEE 488.2 commands, framed by VICP (`link`). Their logic lines are not reached by these.

use super::*;

pub(super) struct LeCroy;

/// The points read at a time, two bytes each.
const PIECE: u64 = if cfg!(test) { 100_000 } else { 2_000_000 };
/// How long its description of a waveform is.
const DESCRIBED: usize = 346;

/// Whether the model is one of these: a T3DSO, a WaveJet and a WaveAce are other makers' inside.
pub(super) fn is_one(model: &str) -> bool {
    let m = model.to_ascii_uppercase().replace([' ', '-'], "");
    let ace = m
        .strip_prefix("WA")
        .is_some_and(|x| x.starts_with(|c: char| c.is_ascii_digit()));
    !(ace || ["T3", "WJ", "WAVEJET", "WAVEACE"].iter().any(|k| m.starts_with(k)))
}

/// What the scope says of a channel's samples (WAVEDESC, low byte first).
struct Described {
    points: u64,
    segments: u32,
    kind: u16,
    gain: f64,
    offset: f64,
    interval: f64,
    first: f64,
}

fn described(l: &mut Link, id: &str) -> Result<Described> {
    let d = l.block(&format!("{}:WF? DESC", id.replace("CH", "C")), Ok)?;
    if d.len() < DESCRIBED || !d.starts_with(b"WAVEDESC") {
        return Err(Error::Protocol(
            "the scope's description of its waveform is no WAVEDESC".into(),
        ));
    }
    let u16_at = |k: usize| u16::from_le_bytes(d[k..k + 2].try_into().expect("2 bytes"));
    let u32_at = |k: usize| u32::from_le_bytes(d[k..k + 4].try_into().expect("4 bytes"));
    let f32_at = |k: usize| f32::from_bits(u32_at(k)) as f64;
    if (u16_at(32), u16_at(34)) != (1, 1) {
        return Err(Error::Protocol(
            "the scope does not send words, low byte first, as it was told to".into(),
        ));
    }
    Ok(Described {
        points: u32_at(116) as u64,
        segments: u32_at(144),
        kind: u16_at(316),
        gain: f32_at(156),
        offset: f32_at(160),
        interval: f32_at(176),
        first: f64::from_le_bytes(d[180..188].try_into().expect("8 bytes")),
    })
}

impl Maker for LeCroy {
    fn name(&self) -> &'static str {
        "LeCroy"
    }

    fn state(&self, l: &mut Link, model: &str) -> Result<State> {
        // (answers without the command before them; whole words, low byte first; every point)
        for c in ["CHDR OFF", "CORD LO", "CFMT DEF9,WORD,BIN", "WFSU SP,0,NP,0,FP,0,SN,0"] {
            l.say(c)?;
        }
        let mut s = State::default();
        s.analog_on(l, channels(model), |l, n| l.bare(&format!("C{n}:TRA?")))?;
        let Some(ch) = s.on.first() else { return Ok(s) };
        let d = described(l, ch)?;
        let no = |what: &str| Err(Error::Value(format!("the scope {what}")));
        if d.points == 0 {
            return no("has taken nothing yet as it is set: let it trigger once");
        }
        if d.segments > 1 {
            return no("is in sequence mode: turn that off there, or save the waveform as a .trc file and open it");
        }
        if d.kind != 0 {
            return no("puts its samples together from several acquisitions, or keeps peaks: set real time sampling");
        }
        s.analog = Some((rate_of(d.interval)?, d.points));
        Ok(s)
    }

    fn single(&self, l: &mut Link) -> Result<()> {
        // (some take SINGLE while armed as "trigger now")
        l.say("STOP")?;
        l.say("TRMD SINGLE")
    }
    fn stop(&self, l: &mut Link) -> Result<()> {
        l.say("STOP")
    }
    fn stopped(&self, l: &mut Link) -> Result<bool> {
        Ok(l.bare("TRMD?")?.eq_ignore_ascii_case("stop"))
    }
    fn ready(&self, l: &mut Link) -> Result<()> {
        // (the acquisition brought into its main memory)
        l.ask("WAIT 3;*OPC?").map(|_| ())
    }

    fn read(&self, l: &mut Link, id: &str, n: u64, _pods: &mut Pods, told: &mut Told) -> Result<Line> {
        let d = described(l, id)?;
        let mut line = Line::volts(d.first, rate_of(d.interval)?, vec![], n);
        let mut at = 0;
        while at < n {
            let points = PIECE.min(n - at);
            l.say(&format!("WFSU SP,0,NP,{points},FP,{at},SN,0"))?;
            let b = l.block(&format!("{}:WF? DAT1", id.replace("CH", "C")), |said| {
                if said > 2 * points || said % 2 == 1 {
                    return Err(Error::Protocol(format!(
                        "the scope sends {said} bytes for the {points} samples asked for"
                    )));
                }
                Ok(said)
            })?;
            if b.is_empty() {
                break;
            }
            told.on(b.len())?;
            let volts = |w: &[u8; 2]| i16::from_le_bytes(*w) as f64 * d.gain - d.offset;
            line.volts.extend(b.as_chunks::<2>().0.iter().map(volts));
            at += b.len() as u64 / 2;
        }
        l.say("WFSU SP,0,NP,0,FP,0,SN,0")?;
        Ok(line)
    }
}
