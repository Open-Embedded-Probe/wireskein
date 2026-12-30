//! Tektronix's commands: of its MDO3000, MDO4000, MSO / DPO4000B and 3 Series MDO, and of its 2 Series MSO, which names
//! its lines otherwise. Its socket server is to be on, with the protocol "None".

use super::*;

/// `two`: a 2 Series MSO.
pub(super) struct Tektronix {
    pub(super) two: bool,
}

/// The points read at a time.
const PIECE: u64 = 1_000_000;

/// Which of these commands a model has, if either.
pub(super) fn of(model: &str) -> Option<&'static Tektronix> {
    let m = model.to_ascii_uppercase();
    let digits: String = m.chars().skip(3).take_while(|c| c.is_ascii_digit()).collect();
    match (m.get(..3)?, digits.len(), digits.as_bytes().first()?) {
        ("MSO", 2, b'2') => Some(&Tektronix { two: true }),
        ("MDO", 2, b'3') | ("MDO", 4, b'3' | b'4') | ("MSO" | "DPO", 4, b'4') => Some(&Tektronix { two: false }),
        _ => None,
    }
}

impl Maker for Tektronix {
    fn name(&self) -> &'static str {
        "Tektronix"
    }

    fn state(&self, l: &mut Link, model: &str) -> Result<State> {
        // (answers without the command before them)
        l.say("HEADer 0")?;
        let mut s = State::default();
        let on = if self.two { "DISplay:GLObal:CH" } else { "SELect:CH" };
        let tail = if self.two { ":STATE?" } else { "?" };
        s.analog_on(l, channels(model), |l, n| l.bare(&format!("{on}{n}{tail}")))?;
        let rate = l.bare_number("HORizontal:SAMPLERate?")?;
        let of = (rate, l.bare_number("HORizontal:RECOrdlength?")? as u64);
        s.analog = (!s.on.is_empty()).then_some(of);
        if self.two {
            if l.maybe("DISplay:GLObal:DCH1:STATE?")?.is_some_and(|x| x.ends_with('1')) {
                s.on.extend((0..LOGIC).map(|d| format!("D{d}")));
                s.logic = Some(of);
            }
        } else if s.logic_on(l, |l, d| match d {
            0 => l.maybe("SELect:D0?"),
            d => l.bare(&format!("SELect:D{d}?")).map(Some),
        })? {
            let rate = l.bare_number("HORizontal:DIGital:SAMPLERate:MAIn?")?;
            let n = l.bare_number("HORizontal:DIGital:RECOrdlength:MAIn?")?;
            s.logic = Some((rate, n as u64));
        }
        Ok(s)
    }

    fn single(&self, l: &mut Link) -> Result<()> {
        l.say("ACQuire:STOPAfter SEQuence")?;
        l.say("ACQuire:STATE RUN")
    }
    fn stop(&self, l: &mut Link) -> Result<()> {
        l.say("ACQuire:STATE STOP")
    }
    fn stopped(&self, l: &mut Link) -> Result<bool> {
        Ok(l.bare_number("ACQuire:STATE?")? == 0.0)
    }

    fn ready(&self, l: &mut Link) -> Result<()> {
        l.say("DATa:ENCdg RIBinary")?;
        l.say("DATa:WIDth 1")
    }

    fn read(&self, l: &mut Link, id: &str, n: u64, _pods: &mut Pods, told: &mut Told) -> Result<Line> {
        let logic = logic_line(id);
        l.say(&match logic {
            Some(d) if self.two => format!("DATa:SOUrce DCH1_D{d}"),
            _ => format!("DATa:SOUrce {id}"),
        })?;
        l.say("DATa:STARt 1")?;
        l.say(&format!("DATa:STOP {n}"))?;
        let form = l.bare("WFMOutpre:PT_Fmt?")?;
        if form.to_ascii_uppercase().starts_with("ENV") {
            return Err(Error::Value(format!(
                "{id}: the scope keeps two values a sample (an envelope): set its acquisition to sample there"
            )));
        }
        let mut of = |what: &str| l.bare_number(&format!("WFMOutpre:{what}?"));
        let (dx, x0, at_trigger) = (of("XINcr")?, of("XZEro")?, of("PT_Off")?);
        let (dy, yoff, y0) = if logic.is_some() {
            (1.0, 0.0, 0.0)
        } else {
            (of("YMUlt")?, of("YOFf")?, of("YZEro")?)
        };
        let mut line = Line::volts(x0 - at_trigger * dx, rate_of(dx)?, vec![], n);
        let mut at = 0;
        while at < n {
            let to = (at + PIECE).min(n);
            l.say(&format!("DATa:STARt {}", at + 1))?;
            l.say(&format!("DATa:STOP {to}"))?;
            let b = l.block("CURVe?", Ok)?;
            told.on(b.len())?;
            if logic.is_some() {
                line.levels.extend(b.iter().map(|x| (*x != 0) as u8));
            } else {
                line.volts.extend(b.iter().map(|x| (*x as i8 as f64 - yoff) * dy + y0));
            }
            if (b.len() as u64) < to - at {
                break;
            }
            at = to;
        }
        Ok(line)
    }
}
