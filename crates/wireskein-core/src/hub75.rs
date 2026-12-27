//! A panel of LEDs (HUB75): six data lines on a clock (red, green and blue of the upper half's row and of the lower
//! half's), a latch at the end of each row, the lines that say which row is lit (a number counted around and around)
//! and one that lets it light. The latch parts the rows: the clock may run on. The Python engine has none.

use serde_json::{Map, Value, json};

use crate::Candidate;
use crate::pulse::{candidate, obj};
use crate::view::{Channel, View};

const ROWS: usize = 16; // latched, at least
const PIXELS: usize = 16; // of a row, at least
const SAME: f64 = 0.9; // the share of the rows of the most common length
const SHORT: f64 = 0.25; // the part of a row a latch is high at most
const ADDRESS: (usize, usize) = (2, 5); // so many lines say the row
/// A pixel by the colours lit in it (1 red, 2 green, 4 blue): red, green, yellow, blue, magenta, cyan, white, none.
const LIT: &[u8; 8] = b".RGYBMCW";
const COLOURS: [&str; 6] = ["r1", "g1", "b1", "r2", "g2", "b2"];

fn level(ch: &Channel, t: i64) -> bool {
    (ch.edges.partition_point(|x| *x < t) & 1 == 1) != (ch.initial == 1)
}

/// A line's pulses at the high level: from and to.
fn highs(ch: &Channel) -> Vec<(i64, i64)> {
    let e = &ch.edges[usize::from(ch.initial == 1).min(ch.edges.len())..];
    e.as_chunks::<2>().0.iter().map(|p| (p[0], p[1])).collect()
}

/// A name's letters and digits.
fn plain(name: &str) -> String {
    let all: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
    all.to_uppercase()
}

/// A colour's line by its name: which (R, G, B) and its number (R1 and R2, or R0 and R1).
fn colour(name: &str) -> Option<(usize, u32)> {
    let n = plain(name);
    let (c, k) = n.split_at_checked(1)?;
    Some(("RGB".find(c)?, k.parse().ok()?))
}

/// The six lines of the colours, where the names say all that move (one that never moves may be missing), or there are
/// six in the recording's order.
fn colours<'b, 'a>(lines: &[&'b Channel<'a>]) -> Option<Vec<(usize, &'b Channel<'a>)>> {
    let said: Option<Vec<(usize, u32)>> = lines.iter().map(|c| colour(c.name)).collect();
    if let Some(said) = said {
        let first = said.iter().map(|x| x.1).min()?;
        // (R1 alone: the upper half's, but where all are of 2)
        let first = if first > 1 { 1 } else { first };
        let at = |&(c, k): &(usize, u32)| (k <= first + 1).then_some(c + 3 * (k - first) as usize);
        return said.iter().map(at).zip(lines).map(|(k, l)| Some((k?, *l))).collect();
    }
    (lines.len() == 6).then(|| lines.iter().copied().enumerate().collect())
}

/// The number the lines say in each row, where it goes up by one, or stays, or starts again.
fn addresses(lines: &[&Channel], at: &[i64]) -> Option<Vec<usize>> {
    let v: Vec<usize> = (at.iter())
        .map(|t| {
            lines
                .iter()
                .enumerate()
                .map(|(k, c)| usize::from(level(c, *t)) << k)
                .sum()
        })
        .collect();
    let top = *v.iter().max()?;
    let on = v
        .windows(2)
        .all(|w| w[1] == w[0] || w[1] == w[0] + 1 || w[0] == top && w[1] == 0);
    let around = v.windows(2).any(|w| w[1] < w[0]);
    (on && around && top >> (lines.len() - 1) == 1).then_some(v)
}

fn read<'c, 'a>(clk: &Channel, lat: &Channel, others: &[&'c Channel<'a>]) -> Option<Candidate> {
    let rises: Vec<i64> = highs(clk).iter().map(|p| p.0).collect();
    let latches = highs(lat);
    if latches.len() < ROWS || rises.len() < ROWS * PIXELS {
        return None;
    }
    // (a pixel for each clock since the last latch let go)
    let cut = |t: i64| rises.partition_point(|x| *x < t);
    let ends: Vec<usize> = latches.iter().map(|p| cut(p.1)).collect();
    let mut lengths: Vec<usize> = ends.windows(2).map(|w| w[1] - w[0]).collect();
    let rows: Vec<(usize, usize)> = ends.windows(2).map(|w| (w[0], w[1])).collect();
    lengths.sort_unstable();
    let n = lengths[lengths.len() / 2];
    let whole = lengths.iter().filter(|x| **x == n).count();
    if n < PIXELS || !n.is_multiple_of(8) || (whole as f64) < SAME * lengths.len() as f64 {
        return None;
    }
    let long = |p: &[(i64, i64)]| p.iter().map(|x| x.1 - x.0).sum::<i64>();
    if long(&latches) as f64 > SHORT * (latches[latches.len() - 1].1 - latches[0].0) as f64 {
        return None;
    }
    // (the row is said while its pixels wait for the next: asked in the middle of what follows its latch)
    let mids: Vec<i64> = latches.windows(2).map(|w| (w[0].1 + w[1].0) / 2).collect();
    let mut slow: Vec<&'c Channel<'a>> = (others.iter().copied())
        .filter(|c| c.edges.len() <= latches.len() + 1 && colour(c.name).is_none())
        .collect();
    slow.sort_by(|a, b| b.edges.len().cmp(&a.edges.len()).then(a.name.cmp(b.name)));
    let named = |c: &Channel| ["OE", "NOE", "OEN", "BLANK", "BLK", "EN"].contains(&plain(c.name).as_str());
    if slow.iter().any(|c| named(c)) {
        slow.retain(|c| !named(c));
    }
    let said_by = |slow: &[&'c Channel<'a>]| {
        (ADDRESS.0..=ADDRESS.1.min(slow.len()))
            .rev()
            .find_map(|k| Some((slow[..k].to_vec(), addresses(&slow[..k], &mids)?)))
    };
    // (what lets the row light may change as seldom, some rows dark: all but one line then)
    let but = |k: usize| {
        let kept: Vec<_> = slow.iter().enumerate().filter(|x| x.0 != k).map(|x| *x.1).collect();
        said_by(&kept).map(|got| (got, Some(slow[k])))
    };
    let ((address, said), seldom) =
        (said_by(&slow).map(|got| (got, None))).or_else(|| (0..slow.len()).find_map(but))?;
    let rest: Vec<&Channel> = (others.iter().copied())
        .filter(|c| !address.iter().any(|a| a.name == c.name))
        .collect();
    // (what lets the row light: by its name, else the one of seven with a pulse for each row)
    let off = |c: &&&Channel| c.edges.len().abs_diff(2 * latches.len());
    let lights = rest
        .iter()
        .find(|c| named(c) || seldom.is_some_and(|s| s.name == c.name));
    let oe = lights.or_else(|| {
        let some = rest
            .iter()
            .filter(|c| colour(c.name).is_none() && off(c) <= latches.len() / 4);
        some.min_by_key(off).filter(|_| rest.len() == 7)
    });
    let oe = oe.copied();
    let data: Vec<&Channel> = rest
        .iter()
        .filter(|c| oe.is_none_or(|o| o.name != c.name))
        .copied()
        .collect();
    let data = colours(&data)?;
    if data.len() < 3 {
        return None;
    }
    let half = said.iter().max()? + 1;
    let mut items: Vec<Map<String, Value>> = vec![];
    for (i, &(a, b)) in rows.iter().enumerate() {
        // (its number is said after its latch, the next row's pixels coming in)
        let Some(&row) = said.get(i + 1) else { continue };
        let mut halves = [String::new(), String::new()];
        for &t in &rises[a..b] {
            let bits: usize = data.iter().map(|(k, c)| usize::from(level(c, t)) << k).sum();
            halves[0].push(char::from(LIT[bits & 7]));
            halves[1].push(char::from(LIT[bits >> 3]));
        }
        let lit = halves.iter().flat_map(|h| h.bytes()).filter(|c| *c != LIT[0]).count();
        items.push(obj(vec![
            ("s", json!(rises[a])),
            ("e", json!(latches[i + 1].1)),
            ("row", json!(row)),
            ("ok", json!(b - a == n)),
            ("upper", json!(halves[0])),
            ("lower", json!(halves[1])),
            (
                "text",
                json!(format!("rows {row} and {}: {lit} of {} lit", row + half, 2 * (b - a))),
            ),
        ]));
    }
    let mut roles: Vec<(&str, &str)> = vec![("clk", clk.name), ("lat", lat.name)];
    roles.extend(oe.map(|c| ("oe", c.name)));
    roles.extend(
        ["a", "b", "c", "d", "e"]
            .into_iter()
            .zip(address.iter().map(|c| c.name)),
    );
    roles.extend(data.iter().map(|(k, c)| (COLOURS[*k], c.name)));
    let params = obj(vec![("width", json!(n)), ("height", json!(2 * half))]);
    let ev = obj(vec![("rows", json!(items.len())), ("whole", json!(whole))]);
    let score = whole as f64 / lengths.len() as f64;
    Some(candidate("hub75", &roles, score, params, ev, "frames", &items, 0))
}

/// The panels of a part.
pub fn candidates(view: &View) -> Vec<Candidate> {
    let moving: Vec<&Channel> = view.channels.iter().filter(|c| c.edges.len() >= 2).collect();
    // (three colours, two lines that say the row, the clock and the latch)
    if moving.len() < 7 {
        return vec![];
    }
    let Some(clk) = moving.iter().max_by_key(|c| c.edges.len()).copied() else {
        return vec![];
    };
    let mut latches: Vec<&Channel> = moving.iter().filter(|c| c.name != clk.name).copied().collect();
    let named = |c: &Channel| ["LAT", "LATCH", "STB", "STROBE", "LE"].contains(&plain(c.name).as_str());
    let high = |c: &Channel| highs(c).iter().map(|p| p.1 - p.0).sum::<i64>();
    latches.retain(|c| (2 * ROWS..clk.edges.len() / PIXELS + 2).contains(&c.edges.len()) && colour(c.name).is_none());
    latches.sort_by_key(|c| (!named(c), high(c)));
    (latches.iter())
        .find_map(|lat| {
            let others: Vec<&Channel> = (moving.iter())
                .filter(|c| c.name != clk.name && c.name != lat.name)
                .copied()
                .collect();
            read(clk, lat, &others)
        })
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A panel of 16 x 8 told four rows (of two) at a time: a pixel lit where `lit` says so (the row, the column).
    fn panel(names: [&str; 12], lit: impl Fn(usize, usize) -> usize, frames: usize) -> Vec<Candidate> {
        let mut e: Vec<Vec<i64>> = vec![vec![]; 12];
        let mut now = [false; 12];
        let mut set = |k: usize, v: bool, t: i64| {
            if now[k] != v {
                now[k] = v;
                e[k].push(t);
            }
        };
        let mut t = 1000;
        for i in 0..frames * 4 {
            let row = i % 4;
            for x in 0..16 {
                let bits = lit(row, x) | lit(row + 4, x) << 3;
                (0..6).for_each(|k| set(k, bits >> k & 1 == 1, t));
                set(6, true, t + 5);
                set(6, false, t + 10);
                t += 10;
            }
            set(8, true, t + 5);
            set(9, row & 1 == 1, t + 8);
            set(10, row & 2 == 2, t + 8);
            set(7, true, t + 10);
            set(7, false, t + 20);
            set(8, false, t + 30);
            t += 200;
        }
        set(11, true, t);
        let channels = names.iter().zip(&e).map(|(n, e)| Channel::new(n, 0, e)).collect();
        candidates(&View::new(20e6, t + 100, channels).unwrap())
    }

    const NAMES: [&str; 12] = ["R1", "G1", "B1", "R2", "G2", "B2", "CLK", "LAT", "OE", "A", "B", "x"];

    #[test]
    fn the_rows_of_a_panel() {
        let picture = |y: usize, x: usize| (x * 3 + y * 5) % 8;
        let c = panel(NAMES, picture, 10).remove(0);
        let role = |r: &str| c.roles[r].as_str();
        assert_eq!(
            (role("lat"), role("oe"), role("a"), role("b"), role("b2")),
            ("LAT", "OE", "A", "B", "B2")
        );
        assert_eq!(
            (c.score, &c.params["width"], &c.params["height"]),
            (1.0, &json!(16), &json!(8))
        );
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        let row = &lay["frames"][0];
        let said = |y: usize| (0..16).map(|x| char::from(LIT[picture(y, x)])).collect::<String>();
        assert_eq!(
            (&row["row"], &row["upper"], &row["lower"]),
            (&json!(1), &json!(said(1)), &json!(said(5)))
        );
        assert_eq!(row["text"], "rows 1 and 5: 28 of 32 lit");
    }

    #[test]
    fn registers_beside_each_other_are_no_panel() {
        // (lines that say no row)
        let mut names = NAMES;
        (names[9], names[10]) = ("R3", "G3");
        assert!(panel(names, |y, x| (x * 3 + y * 5) % 8, 10).is_empty());
    }
}
