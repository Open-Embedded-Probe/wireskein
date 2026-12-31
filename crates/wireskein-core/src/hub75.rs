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
const ODD: usize = 20; // one row in so many, at most, out of turn
const FEW: usize = 128; // a number said in no more than one row in so many is noise's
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

/// Those that are no spikes from the lines beside: longer than half of the usual one.
fn pulses(ch: &Channel) -> Vec<(i64, i64)> {
    let mut all = highs(ch);
    let mut long: Vec<i64> = all.iter().map(|p| p.1 - p.0).collect();
    long.sort_unstable();
    let usual = long.get(long.len() / 2).copied().unwrap_or(0);
    all.retain(|p| 2 * (p.1 - p.0) > usual);
    all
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

/// The six lines of the colours, where the names say them (one that never moves may be missing), or there are six in the
/// recording's order.
fn colours<'b, 'a>(all: &[&'b Channel<'a>]) -> Option<Vec<(usize, &'b Channel<'a>)>> {
    let (said, lines): (Vec<(usize, u32)>, Vec<&'b Channel<'a>>) =
        (all.iter()).filter_map(|c| Some((colour(c.name)?, *c))).unzip();
    if (0..3).all(|c| said.iter().any(|x| x.0 == c)) || !said.is_empty() && said.len() == all.len() {
        let first = said.iter().map(|x| x.1).min()?;
        // (R1 alone: the upper half's, but where all are of 2)
        let first = if first > 1 { 1 } else { first };
        let at = |&(c, k): &(usize, u32)| (k <= first + 1).then_some(c + 3 * (k - first) as usize);
        return said.iter().map(at).zip(lines).map(|(k, l)| Some((k?, l))).collect();
    }
    (all.len() == 6).then(|| all.iter().copied().enumerate().collect())
}

/// The number the lines say in each row, where it goes up by one, or stays, or starts again (but for a few: noise, a
/// panel turned off), whether it does so there, and the most it is.
fn addresses(lines: &[&Channel], at: &[i64]) -> Option<(Vec<(usize, bool)>, usize)> {
    let v: Vec<usize> = (at.iter())
        .map(|t| {
            lines
                .iter()
                .enumerate()
                .map(|(k, c)| usize::from(level(c, *t)) << k)
                .sum()
        })
        .collect();
    let mut rows = vec![0usize; 1 << lines.len()];
    v.iter().for_each(|x| rows[*x] += 1);
    let top = rows.iter().rposition(|n| *n > v.len() / FEW)?;
    let on = |a: usize, b: usize| b == a || b == a + 1 || a == top && b == 0;
    let odd = v.windows(2).filter(|w| !on(w[0], w[1])).count();
    let around = v.windows(2).any(|w| w[1] == 0 && w[0] == top);
    let told = (0..v.len()).map(|k| (v[k], v[k] <= top && (k == 0 || on(v[k - 1], v[k]))));
    (odd <= v.len() / ODD && around && top >> (lines.len() - 1) == 1).then(|| (told.collect(), top))
}

fn read<'c, 'a>(clk: &Channel, lat: &Channel, others: &[&'c Channel<'a>]) -> Option<Candidate> {
    // (the clock's as they are: a clock of a sample or two is high for one or for two)
    let rises: Vec<i64> = highs(clk).iter().map(|p| p.0).collect();
    let latches = pulses(lat);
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
    // (changing once a row at most, but for a spike in some rows)
    let row = (mids[mids.len() - 1] - mids[0]) / (mids.len() as i64 - 1);
    let seldom = |c: &Channel| {
        let spikes = c.edges.windows(2).filter(|w| 8 * (w[1] - w[0]) < row).count();
        let spikes = if 4 * spikes <= latches.len() { spikes } else { 0 };
        c.edges.len() <= latches.len() + 1 + 2 * spikes
    };
    let mut slow: Vec<&'c Channel<'a>> = (others.iter().copied())
        .filter(|c| seldom(c) && colour(c.name).is_none())
        .collect();
    // (by how often a row finds them changed: a spike between is none)
    let turns = |c: &Channel| mids.windows(2).filter(|w| level(c, w[0]) != level(c, w[1])).count();
    slow.sort_by_cached_key(|c| (std::cmp::Reverse(turns(c)), c.name));
    let named = |c: &Channel| ["OE", "NOE", "OEN", "BLANK", "BLK", "EN"].contains(&plain(c.name).as_str());
    // (what lets the row light, by no name: at one level whenever a row is latched, and moving between; with every other
    // picture dark it would say one more of the rows' lines)
    let blinks = |c: &Channel| {
        let high = latches.iter().filter(|p| level(c, p.0)).count();
        high.min(latches.len() - high) <= latches.len() / ODD && c.edges.len() > turns(c) + latches.len() / 4
    };
    let mut light = None;
    if slow.iter().any(|c| named(c)) {
        slow.retain(|c| !named(c));
    } else if let Some(k) = slow.iter().position(|c| blinks(c)) {
        light = Some(slow.remove(k));
    }
    let said_by = |slow: &[&'c Channel<'a>]| {
        (ADDRESS.0..=ADDRESS.1.min(slow.len()))
            .rev()
            .find_map(|k| Some((slow[..k].to_vec(), addresses(&slow[..k], &mids)?)))
    };
    // (what lets the row light may change as seldom, some rows dark: all but one line then)
    let but = |k: usize| {
        let kept: Vec<_> = slow.iter().enumerate().filter(|x| x.0 != k).map(|x| *x.1).collect();
        said_by(&kept).map(|got| (got, light.or(Some(slow[k]))))
    };
    let ((address, said), seldom) =
        (said_by(&slow).map(|got| (got, light))).or_else(|| (0..slow.len()).find_map(but))?;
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
    let (said, top) = said;
    let half = top + 1;
    let mut items: Vec<Map<String, Value>> = vec![];
    for (i, &(a, b)) in rows.iter().enumerate() {
        // (its number is said after its latch, the next row's pixels coming in)
        let Some(&(row, turn)) = said.get(i + 1).filter(|x| x.0 <= top) else {
            continue;
        };
        // (a latch pulsed again, no pixel between: no row)
        if a == b {
            continue;
        }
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
            ("ok", json!(b - a == n && turn)),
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
    // (a pulse for each row, whatever spikes are between them)
    let most = clk.edges.len() / PIXELS + 2;
    latches.retain(|c| c.edges.len() < 2 * most && (ROWS..most.div_ceil(2)).contains(&pulses(c).len()));
    latches.retain(|c| colour(c.name).is_none());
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
        panel_with(names, lit, frames, |_, _| ())
    }
    fn panel_with(
        names: [&str; 12],
        lit: impl Fn(usize, usize) -> usize,
        frames: usize,
        noise: impl Fn(usize, &mut Vec<i64>),
    ) -> Vec<Candidate> {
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
        e.iter_mut().enumerate().for_each(|(k, e)| noise(k, e));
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
    fn a_panel_with_spikes_on_its_latch_and_its_rows_is_read() {
        // (a spike of a sample on each of the latch's, OE's and the rows' lines now and then, a line of no use beside)
        let picture = |y: usize, x: usize| (x * 3 + y * 5) % 8;
        let clean = panel(NAMES, picture, 10).remove(0);
        let noisy = |k: usize, e: &mut Vec<i64>| {
            if [7, 8, 9, 10, 11].contains(&k) {
                e.extend((0..6).flat_map(|i| [2503 + 1000 * i + 40 * k as i64, 2504 + 1000 * i + 40 * k as i64]));
                e.sort_unstable();
            }
        };
        let c = panel_with(NAMES, picture, 10, noisy).remove(0);
        assert_eq!((c.score, &c.roles), (1.0, &clean.roles));
        assert_eq!(c.params, clean.params);
    }

    #[test]
    fn a_light_that_rests_for_every_other_picture_says_no_row() {
        let picture = |y: usize, x: usize| (x * 3 + y * 5) % 8;
        let clean = panel(NAMES, picture, 10).remove(0);
        let mut names = NAMES;
        names[8] = "X";
        // (high from a row's end to the next one's in the pictures that stay dark)
        let dark = |k: usize, e: &mut Vec<i64>| {
            if k == 8 {
                let lit = |i: usize| i / 4 % 2 == 1;
                let mut n = 0;
                e.retain(|_| {
                    n += 1;
                    n == 1 || lit((n - 2) / 2)
                });
            }
        };
        let c = panel_with(names, picture, 10, dark).remove(0);
        assert_eq!((c.score, c.roles["oe"].as_str()), (1.0, "X"));
        assert_eq!((c.roles.get("c"), &c.params), (None, &clean.params));
    }

    #[test]
    fn a_clock_of_a_sample_or_two_and_a_latch_pulsed_again_are_read() {
        let picture = |y: usize, x: usize| (x * 3 + y * 5) % 8;
        let clean = panel(NAMES, picture, 10).remove(0);
        // (every other clock high for a sample alone, the next for three)
        let short = |k: usize, e: &mut Vec<i64>| {
            if k == 6 {
                let high = |(i, p): (usize, &mut [i64; 2])| p[1] = p[0] + if i % 2 == 0 { 1 } else { 3 };
                e.as_chunks_mut::<2>().0.iter_mut().enumerate().for_each(high);
            }
        };
        let c = panel_with(NAMES, picture, 10, short).remove(0);
        assert_eq!((c.score, &c.params), (1.0, &clean.params));
        // (the latch pulsed twice more once the panel has stopped)
        let again = |k: usize, e: &mut Vec<i64>| {
            if k == 7 {
                let t = e[e.len() - 1];
                e.extend([t + 40, t + 50, t + 60, t + 70]);
            }
        };
        let c = panel_with(NAMES, picture, 10, again).remove(0);
        assert_eq!(c.params, clean.params);
    }

    #[test]
    fn registers_beside_each_other_are_no_panel() {
        // (lines that say no row)
        let mut names = NAMES;
        (names[9], names[10]) = ("R3", "G3");
        assert!(panel(names, |y, x| (x * 3 + y * 5) % 8, 10).is_empty());
    }
}
