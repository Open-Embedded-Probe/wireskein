//! What a radio receiver tells a flight controller on a UART (Python's `_engine/analyzers/rc.py`): SBUS (100000 baud),
//! iBUS and CRSF - the sticks' channels, and how the link is. Each frame with its first and last tick and in words.

use serde_json::{Value, json};

const SHARE: f64 = 0.6; // the frames hold this share of the line's bytes at least
const SBUS_BAUD: std::ops::RangeInclusive<f64> = 97e3..=103e3;
const SBUS: usize = 25; // a frame's bytes
const IBUS: usize = 32;
const GAP: f64 = 1.6; // characters: the bytes of an SBUS frame come closer than this
const CRSF_BAUD: f64 = 100e3; // CRSF is this fast at least
const CRSF_TO: [u8; 4] = [0xC8, 0xEA, 0xEC, 0xEE]; // whom a CRSF frame is for: the flight controller, the handset, ...
const CRSF_MOST: usize = 62; // its bytes after the length at most

fn crsf_type(k: u8) -> String {
    let name = match k {
        0x02 => "GPS",
        0x07 => "vertical speed",
        0x08 => "battery",
        0x09 => "altitude",
        0x0B => "heartbeat",
        0x14 => "link",
        0x16 => "channels",
        0x1E => "attitude",
        0x21 => "flight mode",
        0x28 => "ping",
        0x29 => "device",
        0x2B => "setting",
        0x2C => "setting read",
        0x2D => "setting write",
        0x32 => "command",
        0x3A => "radio",
        _ => return format!("type 0x{k:02x}"),
    };
    name.into()
}

/// Sixteen channels of 11 bits, the first in the lowest bits.
fn packed(b: &[u8]) -> Vec<u32> {
    let bit = |k: usize| (b[k / 8] >> (k % 8) & 1) as u32;
    (0..16).map(|c| (0..11).map(|k| bit(11 * c + k) << k).sum()).collect()
}

/// Channels as pulses in words: an SBUS or CRSF one's 992 is 1500 us, 172 is 988, 1811 is 2012.
fn sticks(us: impl Iterator<Item = u32>) -> String {
    us.map(|x| x.to_string()).collect::<Vec<_>>().join(" ") + " us"
}

fn us(raw: &u32) -> u32 {
    (raw * 5 + 4) / 8 + 880
}

fn crc8(b: &[u8]) -> u8 {
    b.iter().fold(0, |c, x| {
        (0..8).fold(c ^ x, |c, _| if c & 0x80 != 0 { c << 1 ^ 0xD5 } else { c << 1 })
    })
}

fn sbus(b: &[u8]) -> Option<Value> {
    if b.len() < SBUS || b[0] != 0x0F || b[24] & 0xCF != 0 || b[23] & 0xF0 != 0 {
        return None;
    }
    let (ch, lost, failsafe) = (packed(&b[1..23]), b[23] & 4 != 0, b[23] & 8 != 0);
    let mut text = format!("SBUS: {}", sticks(ch.iter().map(us)));
    let mut m = json!({"kind": "SBUS", "channels": ch});
    if lost {
        m["lost"] = true.into();
        text += ", a frame lost";
    }
    if failsafe {
        m["failsafe"] = true.into();
        text += ", failsafe";
    }
    m["text"] = text.into();
    Some(m)
}

fn ibus(b: &[u8]) -> Option<Value> {
    let two = |k: usize| u16::from_le_bytes([b[k], b[k + 1]]) as u32;
    if b.len() < IBUS || b[..2] != [0x20, 0x40] {
        return None;
    }
    if 0xFFFF - b[..30].iter().map(|&x| x as u32).sum::<u32>() != two(30) {
        return None;
    }
    let ch: Vec<u32> = (2..30).step_by(2).map(|k| two(k) & 0xFFF).collect();
    let text = format!("iBUS: {}", sticks(ch.iter().copied()));
    Some(json!({"kind": "iBUS", "channels": ch, "text": text}))
}

/// Its bytes, and what it says.
fn crsf(b: &[u8]) -> Option<(usize, Value)> {
    if b.len() < 4 || !CRSF_TO.contains(&b[0]) || !(2..=CRSF_MOST).contains(&(b[1] as usize)) {
        return None;
    }
    let n = b[1] as usize + 2;
    if b.len() < n || crc8(&b[2..n - 1]) != b[n - 1] {
        return None;
    }
    let (k, d) = (b[2], &b[3..n - 1]);
    let be = |a: usize, z: usize| d[a..z].iter().fold(0u32, |s, &x| s << 8 | x as u32);
    let mut m = json!({"kind": "CRSF"});
    let said = match (k, d.len()) {
        (0x16, 22) => {
            let ch = packed(d);
            let said = sticks(ch.iter().map(us));
            m["channels"] = ch.into();
            said
        }
        (0x14, 10) => {
            let near = d[0].min(if d[1] == 0 { d[0] } else { d[1] });
            format!("link: quality {} %, -{near} dBm, SNR {} dB", d[2], d[3] as i8)
        }
        (0x08, 8) => {
            let (v, a) = (be(0, 2), be(2, 4));
            let (used, left) = (be(4, 7), d[7]);
            format!(
                "battery: {}.{} V, {}.{} A, {used} mAh used, {left} % left",
                v / 10,
                v % 10,
                a / 10,
                a % 10
            )
        }
        (0x21, _) => {
            let end = d.iter().rposition(|&x| x != 0).map_or(0, |e| e + 1);
            let shown = |&x: &u8| if (32..127).contains(&x) { x as char } else { '.' };
            format!("flight mode: {}", d[..end].iter().map(shown).collect::<String>())
        }
        (_, 0) => crsf_type(k),
        _ => format!("{}: {}", crsf_type(k), crate::serial::spaced(d)),
    };
    m["text"] = format!("CRSF: {said}").into();
    Some((n, m))
}

/// The frames in a line's bytes (`st`: their ticks, `cs`: a character's); none where they hold few of the bytes.
pub fn frames(v: &[u8], st: &[i64], cs: f64, baud: f64) -> Vec<Value> {
    let (mut out, mut k, mut held) = (vec![], 0, 0);
    let near = |k: usize| (st[k + SBUS - 1] - st[k]) as f64 <= GAP * cs * (SBUS - 1) as f64;
    while k < v.len() {
        let got = match v[k] {
            0x0F if SBUS_BAUD.contains(&baud) && k + SBUS <= v.len() && near(k) => sbus(&v[k..]).map(|m| (SBUS, m)),
            0x20 => ibus(&v[k..]).map(|m| (IBUS, m)),
            _ if baud >= CRSF_BAUD => crsf(&v[k..]),
            _ => None,
        };
        let Some((n, mut m)) = got else {
            k += 1;
            continue;
        };
        m["s"] = st[k].into();
        m["e"] = crate::serial::last(st[k + n - 1], cs).into();
        out.push(m);
        (k, held) = (k + n, held + n);
    }
    if held as f64 >= SHARE * v.len() as f64 {
        out
    } else {
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_by_its_own_checks() {
        // (a frame of CRSF's own documents: 1500 us on every channel is 992)
        let mut b = vec![0xC8, 24, 0x16];
        let bits = |k: usize| 992u32 >> (k % 11) & 1;
        b.extend((0..22).map(|x| (0..8).map(|k| (bits(8 * x + k) as u8) << k).sum::<u8>()));
        b.push(crc8(&b[2..]));
        let st: Vec<i64> = (0..b.len() as i64).map(|k| 10 * k).collect();
        let got = frames(&b, &st, 10.0, 420e3);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0]["channels"], json!(vec![992; 16]));
        assert_eq!((got[0]["s"].as_i64(), got[0]["e"].as_i64()), (Some(0), Some(259)));
        assert!(frames(&b, &st, 10.0, 9600.0).is_empty());
        b[5] ^= 1;
        assert!(frames(&b, &st, 10.0, 420e3).is_empty());
        // (a register of bits: 0xD5 of one byte 1)
        assert_eq!((crc8(&[1]), crc8(b"123456789")), (0xD5, 0xBC));
    }
}
