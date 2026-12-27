//! The one line of a Nintendo 64's and a GameCube's controllers: at rest high, each bit a fall and a rise of about
//! 4 us (low for 1 us of them: a one, for 3: a zero), the highest first. The console says a command and a stop bit,
//! the controller answers and says its own. How long each is, the command tells. The Python engine has none.

use serde_json::{Map, Value, json};

use crate::Candidate;
use crate::kernels::runs;
use crate::pulse::{best_of_line_views, bits_hex, candidate, hex, obj};
use crate::view::{Channel, View};

const LOW_S: (f64, f64) = (0.4e-6, 4.2e-6); // a bit's low, either
const BIT_S: (f64, f64) = (2.9e-6, 6.6e-6); // a bit
const STOP_S: f64 = 2.7e-6; // a stop bit's low at most
const REST_S: f64 = 60e-6; // the line high for longer ends an exchange
const RATE: f64 = 2e6; // samples a second at least
/// The commands: their first byte, its name, the bytes said with it (itself counted) and answered.
const COMMANDS: [(u8, &str, usize, usize); 8] = [
    (0x00, "INFO", 1, 3),
    (0x01, "BUTTONS", 1, 4),
    (0x02, "READ", 3, 33),
    (0x03, "WRITE", 35, 1),
    (0x40, "BUTTONS", 3, 8),
    (0x41, "ORIGIN", 1, 10),
    (0x42, "RECALIBRATE", 3, 10),
    (0xFF, "RESET", 1, 3),
];

/// One low of an exchange and the high after it.
struct Pulse {
    at: i64,
    low: f64,
    high: f64,
}

/// The exchanges of a line: its lows between long rests, each of a bit's length.
fn exchanges(ch: &Channel, n: i64, rate: f64) -> (Vec<Vec<Pulse>>, usize) {
    let (start, length, lv) = runs(ch, n);
    let s = |k: usize| length[k] as f64 / rate;
    let (mut out, mut other, mut now, mut whole) = (vec![], 0, vec![], true);
    for k in (0..start.len()).filter(|&k| lv[k] == 0) {
        let high = if k + 1 < start.len() { s(k + 1) } else { f64::INFINITY };
        whole &= k > 0 && (LOW_S.0..=LOW_S.1).contains(&s(k));
        now.push(Pulse {
            at: start[k],
            low: s(k),
            high,
        });
        if high >= REST_S {
            let pulses = std::mem::take(&mut now);
            if whole {
                out.push(pulses);
            } else {
                other += 1;
            }
            whole = true;
        }
    }
    (out, other)
}

/// Bits of whole bytes and the stop bit after them.
fn bytes(p: &[Pulse], n: usize) -> Option<Vec<u8>> {
    let (stop, bits) = p.get(..8 * n + 1)?.split_last()?;
    if stop.low > STOP_S || bits.iter().any(|b| !(BIT_S.0..=BIT_S.1).contains(&(b.low + b.high))) {
        return None;
    }
    let of = |c: &[Pulse; 8]| c.iter().fold(0u8, |v, b| v << 1 | u8::from(b.low < b.high));
    Some(bits.as_chunks::<8>().0.iter().map(of).collect())
}

/// The names of the bits that are ones, the highest first.
fn held(b: &[u8], names: &[&str]) -> Vec<String> {
    let bit = |k: usize| b[k / 8] >> (7 - k % 8) & 1 == 1;
    (names.iter().enumerate())
        .filter(|(k, n)| !n.is_empty() && bit(*k))
        .map(|(_, n)| n.to_string())
        .collect()
}

/// An answer in words.
fn words(command: u8, a: &[u8]) -> String {
    const N64: [&str; 16] = [
        "A", "B", "Z", "Start", "up", "down", "left", "right", "", "", "L", "R", "C up", "C down", "C left", "C right",
    ];
    const CUBE: [&str; 16] = [
        "", "", "", "Start", "Y", "X", "B", "A", "", "L", "R", "Z", "up", "down", "right", "left",
    ];
    let pressed = |v: Vec<String>| {
        if v.is_empty() {
            "no button".into()
        } else {
            v.join(" + ")
        }
    };
    match command {
        0x00 | 0xFF => match (a[0], a[1]) {
            (0x05, 0) => "a Nintendo 64 controller".into(),
            (0x09, 0) => "a GameCube controller".into(),
            _ => format!("device {:02x}{:02x}", a[0], a[1]),
        },
        0x01 => {
            let (x, y) = (a[2] as i8, a[3] as i8);
            format!("{}, stick {x}, {y}", pressed(held(a, &N64)))
        }
        0x40..=0x42 => {
            let [x, y, cx, cy] = [2, 3, 4, 5].map(|k| i16::from(a[k]) - 128);
            format!("{}, stick {x}, {y}, C stick {cx}, {cy}", pressed(held(a, &CUBE)))
        }
        _ => format!("{} bytes", a.len()),
    }
}

fn read(ch: &Channel, n: i64, rate: f64, k: i64) -> Option<Candidate> {
    if ch.initial == 0 {
        return None;
    }
    let (all, mut other) = exchanges(ch, n, rate);
    let (mut rows, mut answered, mut cube): (Vec<Map<String, Value>>, usize, bool) = (vec![], 0, false);
    for p in &all {
        let first = bytes_loose(p);
        let known = first.and_then(|c| COMMANDS.iter().find(|x| x.0 == c));
        let read = known.and_then(|&(_, name, said, answers)| {
            let sent = bytes(p, said)?;
            let rest = &p[8 * said + 1..];
            let got = if rest.is_empty() {
                None
            } else {
                Some(bytes(rest, answers)?)
            };
            (rest.is_empty() || rest.len() == 8 * answers + 1).then_some((name, sent, got))
        });
        let Some((name, sent, got)) = read else {
            other += 1;
            continue;
        };
        let last = &p[p.len() - 1];
        let mut row = obj(vec![
            ("s", json!(p[0].at)),
            ("e", json!(last.at + (last.low * rate).round() as i64)),
            ("command", json!(name)),
            ("data", json!(hex(&sent))),
            ("ok", json!(got.is_some())),
        ]);
        if let Some(a) = &got {
            answered += 1;
            cube |= sent[0] >= 0x40 && sent[0] < 0xFF || a[..2] == [9, 0] && matches!(sent[0], 0 | 0xFF);
            row.insert("answer".into(), json!(hex(a)));
        }
        let text = got.map_or("no answer".into(), |a| words(sent[0], &a));
        row.insert("text".into(), json!(text));
        rows.push(row);
    }
    if answered == 0 {
        return None;
    }
    // (an exchange is some thirty bits and more, each of its length, as many as its command wants)
    let share = rows.len() as f64 / (rows.len() + other) as f64;
    let score = share * (1.0 - 0.5f64.powi(4 * answered.min(16) as i32));
    let ev = obj(vec![("frames", json!(rows.len())), ("answered", json!(answered))]);
    let of = if cube { "gamecube" } else { "n64" };
    let params = obj(vec![("console", json!(of))]);
    Some(candidate(
        "joybus",
        &[("data", ch.name)],
        score,
        params,
        ev,
        "frames",
        &rows,
        k,
    ))
}

/// The first byte, whatever follows.
fn bytes_loose(p: &[Pulse]) -> Option<u8> {
    let bits: Vec<u8> = p.get(..8)?.iter().map(|b| u8::from(b.low < b.high)).collect();
    u8::from_str_radix(&bits_hex(&bits), 16).ok()
}

/// The controllers' lines of a part.
pub fn candidates(view: &View) -> Vec<Candidate> {
    if view.rate < RATE {
        return vec![];
    }
    (view.channels.iter())
        .filter(|ch| ch.edges.len() >= 2 * (8 + 1 + 24 + 1))
        .filter_map(|ch| best_of_line_views(ch, |c, k| read(c, view.n_samples, view.rate, k)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Exchanges at 8 MS/s: what is said, and answered (none: nobody there).
    fn line(all: &[(&[u8], &[u8])]) -> (Vec<i64>, i64) {
        let (mut e, mut t) = (vec![], 1000);
        let mut say = |b: &[u8], stop: i64, t: &mut i64| {
            for k in 0..8 * b.len() {
                let one = b[k / 8] >> (7 - k % 8) & 1 == 1;
                e.extend([*t, *t + if one { 8 } else { 24 }]);
                *t += 32;
            }
            e.extend([*t, *t + stop]);
            *t += stop + 24;
        };
        for (c, a) in all {
            say(c, 8, &mut t);
            if !a.is_empty() {
                say(a, 16, &mut t);
            }
            t += 8000;
        }
        (e, t)
    }

    fn texts(all: &[(&[u8], &[u8])]) -> Vec<(String, String)> {
        let (e, n) = line(all);
        let view = View::new(8e6, n, vec![Channel::new("DATA", 1, &e)]).unwrap();
        let c = candidates(&view);
        assert!(c.iter().all(|c| c.score > 0.9));
        let rows = |c: &Candidate| -> Vec<(String, String)> {
            let l: Value = serde_json::from_str(c.layers.get()).unwrap();
            let of = |x: &Value, k: &str| x[k].as_str().unwrap().to_string();
            (l["frames"].as_array().unwrap().iter())
                .map(|x| (of(x, "command"), of(x, "text")))
                .collect()
        };
        c.first().map(rows).unwrap_or_default()
    }

    #[test]
    fn two_consoles() {
        let n64 = texts(&[
            (&[0], &[5, 0, 2]),
            (&[1], &[0x90, 0x01, 10, 0xF6]),
            (&[1], &[0, 0, 0, 0]),
            (&[1], &[]),
        ]);
        let told: Vec<(&str, &str)> = n64.iter().map(|x| (&x.0[..], &x.1[..])).collect();
        assert_eq!(
            told,
            [
                ("INFO", "a Nintendo 64 controller"),
                ("BUTTONS", "A + Start + C right, stick 10, -10"),
                ("BUTTONS", "no button, stick 0, 0"),
                ("BUTTONS", "no answer")
            ]
        );
        let cube = texts(&[(&[0x40, 3, 0], &[0x01, 0x88, 130, 128, 128, 120, 0, 0])]);
        assert_eq!(cube[0].1, "A + up, stick 2, 0, C stick 0, -8");
        // (an answer of another length is none)
        assert!(texts(&[(&[1], &[1, 2, 3])]).is_empty());
    }
}
