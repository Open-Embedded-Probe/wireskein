//! Tektronix's commands: of its MDO3000, MDO4000, MSO / DPO4000B and 3 Series MDO; of its 2 Series MSO, which names its
//! lines otherwise; and of its 4, 5 and 6 Series, where any input takes a voltage or a probe of eight logic lines (the
//! first input's are D0 to D7, the third's D16 to D23). Its socket server is to be on, with the protocol "None".

use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Tektronix {
    Older,
    /// a 2 Series MSO
    Two,
    /// a 4, 5 or 6 Series
    Flex,
}
use Tektronix::{Flex, Older, Two};

/// The points read at a time.
const PIECE: u64 = 1_000_000;

/// Which of these commands a model has, if either.
pub(super) fn of(model: &str) -> Option<&'static Tektronix> {
    let m = model.to_ascii_uppercase();
    let digits: String = m.chars().skip(3).take_while(|c| c.is_ascii_digit()).collect();
    match (m.get(..3)?, digits.len(), digits.as_bytes().first()?) {
        ("MSO", 2, b'2') => Some(&Two),
        ("MSO" | "LPD", 2, b'4' | b'5' | b'6') => Some(&Flex),
        ("MDO", 2, b'3') | ("MDO", 4, b'3' | b'4') | ("MSO" | "DPO", 4, b'4') => Some(&Older),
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
        let (on, tail) = match self {
            Older => ("SELect:CH", "?"),
            _ => ("DISplay:GLObal:CH", ":STATE?"),
        };
        s.analog_on(l, channels(model), |l, n| l.bare(&format!("{on}{n}{tail}")))?;
        let rate = l.bare_number("HORizontal:SAMPLERate?")?;
        let of = (rate, l.bare_number("HORizontal:RECOrdlength?")? as u64);
        if *self == Flex {
            // an input that is on is a voltage, or the eight lines of a logic probe
            let mut logic = vec![];
            for id in std::mem::take(&mut s.on) {
                if l.bare(&format!("{id}:PROBETYPE?"))?.eq_ignore_ascii_case("DIGITAL") {
                    let first = (id[2..].parse::<usize>().unwrap_or(1) - 1) * 8;
                    logic.extend((first..first + 8).map(|d| format!("D{d}")));
                } else {
                    s.on.push(id);
                }
            }
            s.logic = (!logic.is_empty()).then_some(of);
            s.analog = (!s.on.is_empty()).then_some(of);
            s.on.extend(logic);
            return Ok(s);
        }
        s.analog = (!s.on.is_empty()).then_some(of);
        if *self == Two {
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

    fn read(&self, l: &mut Link, id: &str, n: u64, pods: &mut Pods, told: &mut Told) -> Result<Line> {
        let logic = logic_line(id);
        // (eight lines at once on a 4, 5 or 6 Series; and more than 8 bits of a voltage)
        let pod = logic.filter(|_| *self == Flex);
        if let Some(line) = pod.and_then(|d| pods.line(d)) {
            return Ok(line);
        }
        l.say(&match logic {
            Some(d) if *self == Two => format!("DATa:SOUrce DCH1_D{d}"),
            Some(d) if *self == Flex => format!("DATa:SOUrce CH{}_DAll", d / 8 + 1),
            _ => format!("DATa:SOUrce {id}"),
        })?;
        let wide = *self == Flex && logic.is_none();
        if *self == Flex {
            l.say(&format!("DATa:WIDth {}", 1 + wide as u8))?;
        }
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
        let mut all: Vec<u8> = vec![];
        let mut at = 0;
        while at < n {
            let to = (at + PIECE).min(n);
            l.say(&format!("DATa:STARt {}", at + 1))?;
            l.say(&format!("DATa:STOP {to}"))?;
            let b = l.block("CURVe?", Ok)?;
            told.on(b.len())?;
            if pod.is_some() {
                all.extend_from_slice(&b);
            } else if logic.is_some() {
                line.levels.extend(b.iter().map(|x| (*x != 0) as u8));
            } else if wide {
                let volts = |w: &[u8; 2]| (i16::from_be_bytes(*w) as f64 - yoff) * dy + y0;
                line.volts.extend(b.as_chunks::<2>().0.iter().map(volts));
            } else {
                line.volts.extend(b.iter().map(|x| (*x as i8 as f64 - yoff) * dy + y0));
            }
            if (b.len() as u64) < (to - at) << wide as u8 {
                break;
            }
            at = to;
        }
        if let Some(d) = pod {
            let (first, rate) = (line.first, line.rate);
            return Ok(pods.add(
                d,
                Pod {
                    first,
                    rate,
                    b: all,
                    of: n,
                },
            ));
        }
        Ok(line)
    }
}
