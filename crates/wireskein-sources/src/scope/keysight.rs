//! Keysight's commands of its InfiniiVision scopes (1000 X-, 2000 X-, 3000 X-, 4000 X-Series and those of the same).

use super::*;

pub(super) struct Keysight;

/// The bit of the operation status that says it runs.
const RUNS: u64 = 1 << 3;

/// Whether the model is one of these: four digits after an X (an Infiniium `DSOX92004A` has five, and other commands).
pub(super) fn is_one(model: &str) -> bool {
    let m = model.to_ascii_uppercase().replace(['-', ' '], "");
    let digits = |s: &str| s.chars().take_while(|c| c.is_ascii_digit()).count();
    ["DSOX", "MSOX", "EDUX"]
        .iter()
        .any(|p| m.strip_prefix(p).is_some_and(|x| digits(x) == 4))
}

impl Maker for Keysight {
    fn name(&self) -> &'static str {
        "Keysight"
    }

    fn state(&self, l: &mut Link, model: &str) -> Result<State> {
        let mut s = State::default();
        s.analog_on(l, channels(model), |l, n| l.ask(&format!(":CHANnel{n}:DISPlay?")))?;
        let of = (
            l.number(":ACQuire:SRATe?")?,
            l.number(":ACQuire:POINts?")?.round() as u64,
        );
        s.analog = (!s.on.is_empty()).then_some(of);
        // (only a model with logic lines answers)
        if s.logic_on(l, shown)? {
            s.logic = Some(of);
        }
        Ok(s)
    }

    fn single(&self, l: &mut Link) -> Result<()> {
        l.say(":SINGle")
    }
    fn stop(&self, l: &mut Link) -> Result<()> {
        l.say(":STOP")
    }
    fn stopped(&self, l: &mut Link) -> Result<bool> {
        Ok(l.number(":OPERegister:CONDition?")? as u64 & RUNS == 0)
    }

    fn readable(&self, l: &mut Link) -> Result<()> {
        // what its memory is given out in, by its manual
        let mode = l.ask(":TIMebase:MODE?")?;
        if !mode.to_ascii_uppercase().starts_with("MAIN") {
            return Err(Error::Value(format!(
                "the scope's time mode is {mode}: its memory is read in the normal one (no zoom, XY or roll)"
            )));
        }
        let how = l.ask(":ACQuire:TYPE?")?;
        if how.to_ascii_uppercase().starts_with("PEAK") {
            return Err(Error::Value(
                "the scope's acquisition is peak detect, two values a sample: set it to normal there".into(),
            ));
        }
        Ok(())
    }

    fn ready(&self, l: &mut Link) -> Result<()> {
        for c in [
            ":WAVeform:POINts:MODE RAW",
            ":WAVeform:FORMat BYTE",
            ":WAVeform:UNSigned 1",
        ] {
            l.say(c)?;
        }
        Ok(())
    }

    fn read(&self, l: &mut Link, id: &str, _n: u64, pods: &mut Pods, told: &mut Told) -> Result<Line> {
        let logic = logic_line(id);
        if let Some(line) = logic.and_then(|d| pods.line(d)) {
            return Ok(line);
        }
        let source = match logic {
            Some(d) => format!("POD{}", d / 8 + 1),
            None => id.replace("CH", "CHANnel"),
        };
        l.say(&format!(":WAVeform:SOURce {source}"))?;
        // (a source asked again for another's mode falls back to the screen's points)
        l.say(":WAVeform:POINts:MODE RAW")?;
        let most = l.number(":WAVeform:POINts? MAXimum")? as u64;
        l.say(&format!(":WAVeform:POINts {most}"))?;
        let words = l.ask(":WAVeform:PREamble?")?;
        let p: Vec<f64> = words.split(',').filter_map(number).collect();
        let &[_, _, points, _, dx, x0, xref, dy, y0, yref] = &p[..] else {
            return Err(Error::Protocol(format!(
                "the scope's :WAVeform:PREamble? is not of ten numbers: {words}"
            )));
        };
        let b = l.block(":WAVeform:DATA?", Ok)?;
        told.on(b.len())?;
        let (first, rate, of) = (x0 - xref * dx, rate_of(dx)?, points as u64);
        Ok(match logic {
            Some(d) => pods.add(d, Pod { first, rate, b, of }),
            None => {
                // (0: no sample was taken there)
                let volts = b.iter().map(|x| match x {
                    0 => f64::NAN,
                    x => (*x as f64 - yref) * dy + y0,
                });
                Line::volts(first, rate, volts.collect(), of)
            }
        })
    }
}

/// Whether a logic line is shown; the first is asked of a model that may have none.
fn shown(l: &mut Link, d: usize) -> Result<Option<String>> {
    let q = format!(":DIGital{d}:DISPlay?");
    if d == 0 { l.maybe(&q) } else { l.ask(&q).map(Some) }
}
