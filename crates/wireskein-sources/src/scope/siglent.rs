//! Siglent's commands since its guide EN11: SDS800X HD, SDS1000X HD, SDS2000X Plus / HD and later.

use super::*;

pub(super) struct Siglent;

impl Maker for Siglent {
    fn name(&self) -> &'static str {
        "Siglent"
    }

    fn state(&self, l: &mut Link, model: &str) -> Result<State> {
        let mut s = State::default();
        s.analog_on(l, channels(model), |l, n| l.ask(&format!(":CHANnel{n}:SWITch?")))?;
        let rate = l.number(":ACQuire:SRATe?")?;
        let n = l.number(":ACQuire:POINts?")?;
        s.analog = (!s.on.is_empty()).then_some((rate, n.round() as u64));
        if l.maybe(":DIGital?")?.is_some_and(|x| is_on(&x)) {
            for d in 0..LOGIC {
                if is_on(&l.ask(&format!(":DIGital:D{d}?"))?) {
                    s.on.push(format!("D{d}"));
                }
            }
            let rate = l.number(":DIGital:SRATe?")?;
            s.logic = Some((rate, l.number(":DIGital:POINts?")?.round() as u64));
        }
        Ok(s)
    }

    fn single(&self, l: &mut Link) -> Result<()> {
        l.say(":TRIGger:MODE SINGle")
    }
    fn stop(&self, l: &mut Link) -> Result<()> {
        l.say(":TRIGger:STOP")
    }
    fn stopped(&self, l: &mut Link) -> Result<bool> {
        Ok(l.ask(":TRIGger:STATus?")?.eq_ignore_ascii_case("stop"))
    }

    fn read(&self, l: &mut Link, id: &str, n: u64, _pods: &mut Pods, told: &mut Told) -> Result<Line> {
        let logic = id.starts_with('D');
        l.say(&format!(":WAVeform:SOURce {}", id.replace("CH", "C")))?;
        l.say(":WAVeform:INTerval 1")?;
        l.say(":WAVeform:STARt 0")?;
        if !logic {
            l.say(":WAVeform:WIDTh BYTE")?;
        }
        let described = |l: &mut Link| -> Result<Vec<u8>> {
            let d = l.block(":WAVeform:PREamble?", Ok)?;
            if d.len() < 346 || !d.starts_with(b"WAVEDESC") {
                return Err(Error::Protocol("the scope's :WAVeform:PREamble? is no WAVEDESC".into()));
            }
            Ok(d)
        };
        let mut d = described(l)?;
        let f32_at = |d: &[u8], k: usize| f32::from_le_bytes(d[k..k + 4].try_into().expect("4 bytes")) as f64;
        let i16_at = |d: &[u8], k: usize| i16::from_le_bytes(d[k..k + 2].try_into().expect("2 bytes"));
        let (gain, offset, per_div) = (f32_at(&d, 156), f32_at(&d, 160), f32_at(&d, 164));
        let (dx, probe) = (f32_at(&d, 176), f32_at(&d, 328));
        let delay = f64::from_le_bytes(d[180..188].try_into().expect("8 bytes"));
        let wide = !logic && i16_at(&d, 172) > 8;
        if wide {
            l.say(":WAVeform:WIDTh WORD")?;
            d = described(l)?;
        }
        let high_first = i16_at(&d, 34) == 1;
        let screen = l.number(":TIMebase:SCALe?")? * DIVISIONS;
        let piece = (l.number(":WAVeform:MAXPoint?")? as u64 / 8 * 8).max(8);
        let mut line = Line::volts(delay - screen / 2.0, rate_of(dx)?, vec![], n);
        let (gain, offset) = (gain * probe / per_div, offset * probe);
        let mut at = 0;
        while at < n {
            let points = piece.min(n - at);
            l.say(&format!(":WAVeform:STARt {at}"))?;
            l.say(&format!(":WAVeform:POINt {points}"))?;
            // (its header counts points or bytes: fewer than asked for is what there is)
            let size = |points: u64| {
                if logic {
                    points.div_ceil(8)
                } else {
                    points * (1 + wide as u64)
                }
            };
            let whole = size(points);
            let b = l.block(":WAVeform:DATA?", |said| {
                Ok(if said == points || said == whole {
                    whole
                } else if said < whole {
                    size(said).min(whole)
                } else {
                    return Err(Error::Protocol(format!(
                        "the scope sends {said} for the {points} samples asked for"
                    )));
                })
            })?;
            if b.is_empty() {
                break;
            }
            told.on(b.len())?;
            if logic {
                let bits = b.iter().flat_map(|x| (0..8).map(move |k| x >> k & 1));
                line.levels.extend(bits.take(points as usize));
            } else if wide {
                line.volts.extend(b.as_chunks::<2>().0.iter().map(|w| {
                    let code = if high_first {
                        i16::from_be_bytes(*w)
                    } else {
                        i16::from_le_bytes(*w)
                    };
                    code as f64 * gain - offset
                }));
            } else {
                line.volts.extend(b.iter().map(|x| *x as i8 as f64 * gain - offset));
            }
            if (b.len() as u64) < whole {
                break;
            }
            at += points;
        }
        Ok(line)
    }
}
