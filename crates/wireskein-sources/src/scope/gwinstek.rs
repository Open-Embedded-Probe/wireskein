//! GW Instek's commands: GDS-1000B and those of the same, whose samples come after a header of words that says all of
//! them (`Memory Length,10000;...;Sampling Period,4.000e-07;...;Waveform Data;`).

use super::*;

pub(super) struct GwInstek;

/// What the header ends with, before its block.
const MARK: &str = "Waveform Data;";
/// A sample's counts to a division, 0 at the ground.
const PER_DIVISION: f64 = 25.0;

/// One of those that keep their samples so (the older ones have no such command, and stay silent).
pub(super) fn is_one(l: &mut Link) -> Result<bool> {
    let n = l.maybe(":ACQuire:RECOrdlength?")?;
    Ok(n.and_then(|x| number(&x)).is_some_and(|n| n >= 1.0))
}

/// A field of the header (`Vertical Scale,5.000e-02`).
fn field<'a>(head: &'a str, name: &str) -> Result<&'a str> {
    let all = head.split(';').filter_map(|f| f.split_once(','));
    let of = all.map(|(k, v)| (k.trim(), v.trim())).find(|f| f.0 == name);
    of.map(|f| f.1)
        .ok_or_else(|| Error::Protocol(format!("the scope's samples come without their {name}")))
}

fn value(head: &str, name: &str) -> Result<f64> {
    let v = field(head, name)?;
    number(v).ok_or_else(|| Error::Protocol(format!("the scope gives {name} as {v:?}, no number")))
}

/// The samples as numbers. Which byte of one is first its manual does not say: it is told by the samples themselves,
/// which are small numbers one way round (a screen is 200 counts high) and multiples of 256 the other.
fn codes(b: &[u8]) -> Vec<i16> {
    let words = b.as_chunks::<2>().0;
    let read = |of: fn([u8; 2]) -> i16| words.iter().map(|w| of(*w)).collect::<Vec<_>>();
    let far = |v: &[i16]| v.iter().map(|x| x.unsigned_abs() as u64).sum::<u64>();
    let (high, low) = (read(i16::from_be_bytes), read(i16::from_le_bytes));
    if far(&low) < far(&high) { low } else { high }
}

impl Maker for GwInstek {
    fn name(&self) -> &'static str {
        "GW Instek"
    }

    fn state(&self, l: &mut Link, model: &str) -> Result<State> {
        let mut s = State::default();
        s.analog_on(l, channels(model), |l, n| l.ask(&format!(":CHANnel{n}:DISPlay?")))?;
        // (no command says its rate: its memory is the screen's width, as its manual has it "normally"; the samples'
        // own header says what it was)
        let n = l.number(":ACQuire:RECOrdlength?")?;
        let rate = rate_of(l.number(":TIMebase:SCALe?")? * DIVISIONS / n)?;
        s.analog = (!s.on.is_empty()).then_some((rate, n.round() as u64));
        Ok(s)
    }

    fn single(&self, l: &mut Link) -> Result<()> {
        l.say(":SINGle")
    }
    fn stop(&self, l: &mut Link) -> Result<()> {
        l.say(":STOP")
    }
    fn stopped(&self, l: &mut Link) -> Result<bool> {
        let s = l.ask(":TRIGger:STATe?")?.to_ascii_uppercase();
        Ok(matches!(s.trim_start_matches('*'), "STOP" | "SAVE"))
    }
    fn ready(&self, l: &mut Link) -> Result<()> {
        l.say(":HEADer ON")
    }

    fn read(&self, l: &mut Link, id: &str, n: u64, _pods: &mut Pods, told: &mut Told) -> Result<Line> {
        let from = id.replace("CH", ":ACQuire");
        let t0 = Instant::now();
        while l.number(&format!("{from}:STATe?"))? != 1.0 {
            if t0.elapsed() > ANSWER {
                return Err(Error::Runtime(format!(
                    "the scope holds nothing for {id}: it has taken nothing since it was set as it is now"
                )));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let (head, b) = l.headed(&format!("{from}:MEMory?"), MARK)?;
        told.on(b.len())?;
        let unit = field(&head, "Vertical Units")?;
        if !unit.eq_ignore_ascii_case("V") {
            return Err(Error::Value(format!(
                "{id}: it is in {unit}, set to a current probe at the scope: only voltages are read"
            )));
        }
        let every = value(&head, "Sampling Period")?;
        let rate = rate_of(every)?;
        let one = value(&head, "Vertical Scale")? / PER_DIVISION;
        let mut volts: Vec<f64> = codes(&b).iter().map(|c| *c as f64 * one).collect();
        let whole = value(&head, "Memory Length")?.round() as u64;
        volts.truncate(whole.max(1) as usize);
        let first = -value(&head, "Trigger Address")? * every;
        Ok(Line::volts(first, rate, volts, n.min(whole)))
    }
}
