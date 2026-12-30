//! Rohde & Schwarz's commands of the RTB2000 and the RTM3000.

use super::*;

pub(super) struct Rohde;

pub(super) fn is_one(model: &str) -> bool {
    ["RTB", "RTM"].iter().any(|p| model.to_ascii_uppercase().starts_with(p))
}

impl Maker for Rohde {
    fn name(&self) -> &'static str {
        "Rohde & Schwarz"
    }

    fn state(&self, l: &mut Link, model: &str) -> Result<State> {
        let mut s = State::default();
        s.analog_on(l, channels(model), |l, n| l.ask(&format!("CHANnel{n}:STATe?")))?;
        // what is on its screen: the memory may hold more, before it and after
        let rate = l.number("ACQuire:SRATe?")?;
        let across = l.number("TIMebase:SCALe?")? * l.number("TIMebase:DIVisions?")?;
        let of = (rate, (rate * across).round() as u64);
        s.analog = (!s.on.is_empty()).then_some(of);
        for pod in 0..LOGIC / 8 {
            // (only one with the mixed signal option answers)
            if !l.maybe(&format!("LOGic{}:STATe?", pod + 1))?.is_some_and(|x| is_on(&x)) {
                continue;
            }
            for d in pod * 8..(pod + 1) * 8 {
                if is_on(&l.ask(&format!("DIGital{d}:DISPlay?"))?) {
                    s.on.push(format!("D{d}"));
                    s.logic = Some(of);
                }
            }
        }
        Ok(s)
    }

    fn single(&self, l: &mut Link) -> Result<()> {
        l.say("SINGle")
    }
    fn stop(&self, l: &mut Link) -> Result<()> {
        l.say("STOP")
    }
    fn stopped(&self, l: &mut Link) -> Result<bool> {
        Ok(!l.ask("ACQuire:STATe?")?.eq_ignore_ascii_case("run"))
    }

    fn ready(&self, l: &mut Link) -> Result<()> {
        l.say("FORMat:BORDer LSBFirst")
    }

    fn read(&self, l: &mut Link, id: &str, _n: u64, _pods: &mut Pods, told: &mut Told) -> Result<Line> {
        let logic = logic_line(id);
        let source = match logic {
            Some(d) => format!("DIGital{d}"),
            None => id.replace("CH", "CHANnel"),
        };
        l.say(if logic.is_some() {
            "FORMat UINT,8"
        } else {
            "FORMat REAL,32"
        })?;
        // every sample of what its screen shows
        l.say(&format!("{source}:DATA:POINts DMAXimum"))?;
        let words = l.ask(&format!("{source}:DATA:HEADer?"))?;
        let p: Vec<f64> = words.split(',').filter_map(number).collect();
        let &[first, _, of, each] = &p[..] else {
            return Err(Error::Protocol(format!(
                "the scope's {source}:DATA:HEADer? is not of four numbers: {words}"
            )));
        };
        if each != 1.0 {
            return Err(Error::Value(format!(
                "{id}: the scope keeps {each} values a sample (an envelope): set its acquisition to sample there"
            )));
        }
        let rate = rate_of(l.number(&format!("{source}:DATA:XINCrement?"))?)?;
        let b = l.block(&format!("{source}:DATA?"), Ok)?;
        told.on(b.len())?;
        Ok(if logic.is_some() {
            let levels = b.iter().map(|x| (*x != 0) as u8).collect();
            Line::levels(first, rate, levels, of as u64)
        } else {
            let volts = b
                .as_chunks::<4>()
                .0
                .iter()
                .map(|w| match f32::from_le_bytes(*w) as f64 {
                    // (what SCPI writes for no number)
                    v if v.abs() > 1e30 => f64::NAN,
                    v => v,
                });
            Line::volts(first, rate, volts.collect(), of as u64)
        })
    }
}
