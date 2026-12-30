//! RIGOL's commands: DS1000Z / MSO1000Z, MSO5000, DHO800 / 900 and those of the same.

use super::*;

pub(super) struct Rigol;

/// The most points read at a time (a DS1000Z's limit; the others take more).
pub(super) const PIECE: u64 = 250_000;

impl Maker for Rigol {
    fn name(&self) -> &'static str {
        "RIGOL"
    }

    fn state(&self, l: &mut Link, model: &str) -> Result<State> {
        let mut s = State::default();
        s.analog_on(l, channels(model), |l, n| l.ask(&format!(":CHANnel{n}:DISPlay?")))?;
        let rate = l.number(":ACQuire:SRATe?")?;
        let deep = l.ask(":ACQuire:MDEPth?")?;
        let n = match number(&deep) {
            Some(n) => n,
            // (AUTO: as long as the screen)
            None => rate * l.number(":TIMebase:SCALe?")? * DIVISIONS,
        };
        let of = (rate, n.round() as u64);
        s.analog = (!s.on.is_empty()).then_some(of);
        if l.maybe(":LA:STATe?")?.is_some_and(|x| is_on(&x)) {
            s.on.extend((0..LOGIC).map(|d| format!("D{d}")));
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
        Ok(l.ask(":TRIGger:STATus?")?.eq_ignore_ascii_case("stop"))
    }

    fn read(&self, l: &mut Link, id: &str, n: u64, pods: &mut Pods, told: &mut Told) -> Result<Line> {
        let logic = logic_line(id);
        if let Some(line) = logic.and_then(|d| pods.line(d)) {
            return Ok(line);
        }
        let source = id.replace("CH", "CHANnel");
        for c in [
            format!(":WAVeform:SOURce {source}"),
            ":WAVeform:MODE RAW".into(),
            ":WAVeform:FORMat BYTE".into(),
        ] {
            l.say(&c)?;
        }
        let words = l.ask(":WAVeform:PREamble?")?;
        let p: Vec<f64> = words.split(',').filter_map(number).collect();
        let &[_, _, _, _, dx, x0, xref, dy, y0, yref] = &p[..] else {
            return Err(Error::Protocol(format!(
                "the scope's :WAVeform:PREamble? is not of ten numbers: {words}"
            )));
        };
        let mut b: Vec<u8> = vec![];
        while (b.len() as u64) < n {
            let at = b.len() as u64;
            l.say(&format!(":WAVeform:STARt {}", at + 1))?;
            l.say(&format!(":WAVeform:STOP {}", (at + PIECE).min(n)))?;
            let got = l.block(":WAVeform:DATA?", Ok)?;
            if got.is_empty() {
                break;
            }
            told.on(got.len())?;
            b.extend(got);
        }
        b.truncate(n as usize);
        let (first, rate) = (x0 + xref * dx, rate_of(dx)?);
        Ok(match logic {
            Some(d) => pods.add(d, Pod { first, rate, b, of: n }),
            None => {
                let volts = b.iter().map(|x| (*x as f64 - y0 - yref) * dy).collect();
                Line::volts(first, rate, volts, n)
            }
        })
    }
}
