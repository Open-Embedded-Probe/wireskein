//! A driver of LED digits and of 8 x 8 matrices on SPI (MAX7219, MAX7221), one or several in a chain: 16 bits for each,
//! a register and its value. Its pack is `spi/analog/max7219.toml`; the Python engine has no reader of it.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::devices::Match;
use crate::spiparts::Lines;

/// The chips in a chain at most.
const CHAIN: usize = 32;
const DIGITS: std::ops::RangeInclusive<u8> = 1..=8;
const DECODE: u8 = 0x09;
const BRIGHTNESS: u8 = 0x0A;
const SHOWN: u8 = 0x0B;
const POWER: u8 = 0x0C;
const TEST: u8 = 0x0F;
/// Of what sets it up, so many of the five: enough to tell it.
const SET_UP: usize = 3;
const FONT: [&str; 16] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "-", "E", "H", "L", "P", " ",
];

fn fits(register: u8, value: u8) -> bool {
    match register {
        0 | DECODE | 1..=8 => true,
        BRIGHTNESS => value < 0x10,
        SHOWN => value < 8,
        POWER | TEST => value < 2,
        _ => false,
    }
}

/// What one chip is told; `decoded`: the digits it has a font for, where that was told.
fn says(register: u8, value: u8, decoded: &mut Option<u8>) -> Option<String> {
    Some(match register {
        0 => return None,
        DECODE => {
            *decoded = Some(value);
            match value {
                0 => "no font".into(),
                0xFF => "a font for all digits".into(),
                _ => format!("a font for digits {value:08b}"),
            }
        }
        BRIGHTNESS => format!("brightness {}/16", value + 1),
        SHOWN => format!("{} digits", value + 1),
        POWER => ["off", "on"][value as usize].into(),
        TEST => ["no test", "test: all lit"][value as usize].into(),
        n if decoded.is_some_and(|d| d >> (n - 1) & 1 != 0) => {
            let point = if value & 0x80 != 0 { "." } else { "" };
            format!("digit {n}: \"{}{point}\"", FONT[(value & 0xF) as usize])
        }
        n => {
            let dots: String = (0..8)
                .rev()
                .map(|k| if value >> k & 1 != 0 { '#' } else { '.' })
                .collect();
            format!("row {n}: {dots}")
        }
    })
}

/// The transfers as such a chain of chips is told, where every one of them fits.
pub(crate) fn read(device: &str, lines: &Lines, spans: &[(i64, i64)]) -> Option<Match> {
    lines
        .iter()
        .find_map(|(pin, transfers)| on(device, pin, transfers, spans))
}

fn on(device: &str, pin: &str, transfers: &[Vec<u8>], spans: &[(i64, i64)]) -> Option<Match> {
    let mut seen = BTreeSet::new();
    let mut decoded = [None; CHAIN];
    let mut messages: Vec<Value> = vec![];
    for (i, (b, (s, e))) in transfers.iter().zip(spans).enumerate() {
        let (pairs, []) = b.as_chunks::<2>() else {
            return None;
        };
        if pairs.is_empty() || pairs.len() > CHAIN || !pairs.iter().all(|p| fits(p[0], p[1])) {
            return None;
        }
        seen.extend(pairs.iter().map(|p| p[0]));
        // (what is sent first goes to the chip farthest away)
        let n = pairs.len();
        let said: Vec<String> = (pairs.iter().enumerate())
            .filter_map(|(k, p)| {
                let t = says(p[0], p[1], &mut decoded[n - 1 - k])?;
                Some(if n > 1 { format!("{}: {t}", n - k) } else { t })
            })
            .collect();
        // (a chain told the same throughout)
        let one = said.iter().map(|t| t.split_once(": ").map_or("", |x| x.1));
        let text = match one.clone().collect::<BTreeSet<_>>().len() {
            1 if n > 1 && said.len() == n => format!("all: {}", one.clone().next().unwrap_or("")),
            _ if said.is_empty() => "nothing".into(),
            _ => said.join(", "),
        };
        let value: String = b.iter().map(|x| format!("{x:02x}")).collect();
        messages.push(json!({"s": s, "e": e, "frame": i, "write": "registers", "value": value, "text": text}));
    }
    let set_up = [DECODE, BRIGHTNESS, SHOWN, POWER, TEST]
        .iter()
        .filter(|r| seen.contains(r));
    if set_up.count() < SET_UP && !DIGITS.clone().all(|d| seen.contains(&d)) {
        return None;
    }
    let evidence = json!({"command_pin": pin, "readings": messages.len(), "known_commands": seen.len()});
    Some(Match {
        device: device.into(),
        level: "consistent",
        evidence: evidence.as_object()?.clone(),
        messages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn told(transfers: &[&[u8]]) -> Option<Vec<String>> {
        let lines = Lines::from([("DIN".to_string(), transfers.iter().map(|t| t.to_vec()).collect())]);
        let spans: Vec<(i64, i64)> = (0..transfers.len() as i64).map(|k| (10 * k, 10 * k + 9)).collect();
        let m = read("MAX7219", &lines, &spans)?;
        Some(
            m.messages
                .iter()
                .map(|m| m["text"].as_str().unwrap().to_string())
                .collect(),
        )
    }

    #[test]
    fn digits_a_matrix_and_a_chain() {
        let clock = told(&[
            &[0x0F, 0],
            &[0x0C, 1],
            &[0x0B, 7],
            &[0x0A, 7],
            &[0x09, 0xFF],
            &[1, 0x82],
            &[2, 0x0A],
        ]);
        assert_eq!(
            clock.unwrap(),
            [
                "no test",
                "on",
                "8 digits",
                "brightness 8/16",
                "a font for all digits",
                "digit 1: \"2.\"",
                "digit 2: \"-\""
            ]
        );
        // (a matrix drawn, row after row)
        let rows: Vec<[u8; 2]> = (1..=8).map(|n| [n, 0x3C]).collect();
        let rows: Vec<&[u8]> = rows.iter().map(|r| &r[..]).collect();
        assert_eq!(told(&rows).unwrap()[2], "row 3: ..####..");
        let chain = told(&[
            &[0x0C, 1, 0x0C, 1],
            &[0x0A, 3, 0x0A, 3],
            &[0x0B, 7, 0x0B, 7],
            &[1, 0xFF, 0, 0],
        ]);
        assert_eq!(
            chain.unwrap(),
            ["all: on", "all: brightness 4/16", "all: 8 digits", "2: row 1: ########"]
        );
        // others: a register's number of more, a value it does not take, too few to tell
        assert!(told(&[&[0x0C, 1], &[0x0B, 7], &[0x0A, 3], &[0x20, 1]]).is_none());
        assert!(told(&[&[0x0C, 1], &[0x0B, 7], &[0x0A, 0x30]]).is_none());
        assert!(told(&[&[1, 1], &[2, 1]]).is_none());
        assert!(told(&[&[0x0C, 1, 0]]).is_none());
    }
}
