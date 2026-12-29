//! A long part looked at in a few places before it is read whole. Which bus is on which lines shows within some
//! thousand changes, and looking for it is most of an analysis' time: every protocol's reader goes over every line. So a
//! part of many changes is searched in short stretches at its start, middle and end, and the whole of it then read for
//! the buses found there without a doubt, each on its own lines and those in no bus (one of its lines may move later
//! only). What is in no bus is searched by itself too, but for clocks that never stop. Anything left open by that (a
//! bus less sure over the whole, other lines in it, two stretches telling two stories) and the part is searched whole.

use crate::Hints;
use crate::claim::Claim;
use crate::view::{Channel, View};
use std::collections::{BTreeMap, BTreeSet};

/// The fewest changes a part is scouted from: with fewer, the stretches are as long to search as the part.
const FROM: usize = 300_000;
/// The changes of a stretch.
const STRETCH: usize = 25_000;
/// Where the stretches lie, as shares of the part's changes left before and after them.
const PLACES: [f64; 3] = [0.0, 0.5, 1.0];

/// A claim's protocol and roles.
type Told = (String, BTreeMap<String, String>);

/// A line of a stretch: its name, its level at the start, its changes.
type Line<'a> = (&'a str, u8, Vec<i64>);

/// How the stretches told it: the least margin, whether it had a rival, the views its clock was read in.
struct How {
    margin: f64,
    rival: bool,
    views: u8,
}

/// What the stretches agree on.
struct Agreed {
    told: BTreeMap<Told, How>,
    /// Each bus: its protocol, its lines (an SPI's targets on one clock are one bus)
    buses: Vec<(String, BTreeSet<String>)>,
    /// The lines that move beside them, clocks that never stop left out: searched by themselves
    rest: BTreeSet<String>,
}

impl Agreed {
    /// Each bus' lines of the part, with those in no bus (one line's bus takes none), and the hints they are read
    /// under: its protocol, an SPI's clock in the views the stretches read it in. Last the lines in no bus by
    /// themselves, with nothing hinted.
    fn buses<'a>(&self, view: &View<'a>) -> impl Iterator<Item = (View<'a>, Hints)> {
        let own = |lines: &BTreeSet<String>, rest: bool| {
            let mut own = view.clone();
            own.channels
                .retain(|c| lines.contains(c.name) || rest && self.rest.contains(c.name));
            own
        };
        let rest = (!self.rest.is_empty()).then(|| (own(&self.rest, false), Hints::default()));
        let buses = self.buses.iter().map(move |(protocol, lines)| {
            let mut hints = Hints::default();
            hints.protocols.insert(protocol.clone());
            for ((p, roles), how) in &self.told {
                if let Some(clk) = roles
                    .get("clk")
                    .filter(|c| p == "spi" && lines.contains(*c) && how.views != 0)
                {
                    *hints.spi_views.entry(clk.clone()).or_default() |= how.views;
                }
            }
            (own(lines, lines.len() > 1), hints)
        });
        buses.chain(rest)
    }

    /// The whole part's claims, those the stretches told under the rivals they had there (the readers of the others were
    /// not run on their lines); None where one of these is missing or not sure any more, or another is in doubt.
    fn settle(&self, mut claims: Vec<Claim>) -> Option<Vec<Claim>> {
        let mut found = 0;
        for c in &mut claims {
            if let Some(how) = self.told.get(&told_by(c)) {
                found += 1;
                c.margin = c.margin.min(how.margin);
                c.rival |= how.rival;
                c.verdict = crate::verdict(c.score, c.margin, c.rival).into();
                if c.verdict != "confirmed" {
                    return None;
                }
            } else if c.verdict == "ambiguous" || !c.roles.values().all(|l| self.rest.contains(l)) {
                return None;
            }
        }
        (found == self.told.len()).then_some(claims)
    }
}

fn told_by(c: &Claim) -> Told {
    (c.protocol.clone(), c.roles.clone())
}

/// Whether a reading is one bus' with no more lines than the other's: a data line of it (an SPI's MISO) still
/// meanwhile, the data lines numbered as there are.
fn within(a: &Told, b: &Told) -> bool {
    let data = |role: &str| role.starts_with("data");
    let others = |t: &Told| {
        t.1.iter()
            .filter(|(r, _)| !data(r))
            .map(|(r, l)| (r.clone(), l.clone()))
            .collect::<Vec<_>>()
    };
    let on = |line: &String| b.1.iter().any(|(r, l)| data(r) && l == line);
    a.0 == b.0 && others(a) == others(b) && a.1.iter().filter(|(r, _)| data(r)).all(|(_, l)| on(l))
}

/// A long part's claims read as its stretches tell, `search` finding those of a view; None for a short part, or where
/// the part is to be searched whole.
pub fn claims(view: &View, search: impl Fn(&View) -> Vec<Claim>) -> Option<Vec<Claim>> {
    let all: usize = view.channels.iter().map(|c| c.edges.len()).sum();
    (all >= FROM).then(|| claims_in(view, STRETCH, search)).flatten()
}

/// `claims`, in stretches of `long` changes.
fn claims_in(view: &View, long: usize, search: impl Fn(&View) -> Vec<Claim>) -> Option<Vec<Claim>> {
    let agreed = agreed_in(view, long, search)?;
    let read = |(lines, hints): (View, Hints)| {
        let mut of = crate::candidates_of(&lines, &hints);
        of.retain(|c| hints.allows(c));
        of
    };
    agreed.settle(crate::choose(agreed.buses(view).flat_map(read).collect()))
}

/// What the stretches of `long` changes agree on; None where the part is to be searched whole.
fn agreed_in(view: &View, long: usize, search: impl Fn(&View) -> Vec<Claim>) -> Option<Agreed> {
    let all: usize = view.channels.iter().map(|c| c.edges.len()).sum();
    let mut told: BTreeMap<Told, How> = BTreeMap::new();
    let mut unsure: Vec<Told> = vec![];
    for place in PLACES {
        let from = ((all - long) as f64 * place) as usize;
        let (lines, n) = stretch(view, from, from + long);
        let channels = lines.iter().map(|(name, level, e)| Channel::new(name, *level, e));
        let claims = search(&View::new(view.rate, n, channels.collect()).ok()?);
        for c in claims {
            if c.verdict != "confirmed" {
                unsure.push(told_by(&c));
                continue;
            }
            let views = c
                .params
                .get("clean")
                .and_then(|v| v.as_str())
                .map_or(0, crate::spi::view_named);
            let how = told.entry(told_by(&c)).or_insert(How {
                margin: c.margin,
                rival: false,
                views: 0,
            });
            how.margin = how.margin.min(c.margin);
            how.rival |= c.rival;
            how.views |= views;
        }
    }
    // (told with a line still in one stretch, with it in another: the bus is the one of more lines)
    let fuller = |of: &Told| {
        told.keys()
            .filter(|t| *t != of && within(of, t))
            .max_by_key(|t| t.1.len())
    };
    let less: Vec<(Told, Told)> = told
        .keys()
        .filter_map(|t| Some((t.clone(), fuller(t)?.clone())))
        .collect();
    for (t, full) in less {
        if let (Some(how), Some(of)) = (told.remove(&t), told.get_mut(&full)) {
            of.margin = of.margin.min(how.margin);
            of.rival |= how.rival;
            of.views |= how.views;
        }
    }
    let mut buses: Vec<(String, BTreeSet<String>)> = vec![];
    for (protocol, roles) in told.keys() {
        let clk = roles.get("clk").filter(|_| protocol == "spi");
        match buses
            .iter_mut()
            .find(|(p, ls)| p == protocol && clk.is_some_and(|c| ls.contains(c)))
        {
            Some((_, ls)) => ls.extend(roles.values().cloned()),
            None => buses.push((protocol.clone(), roles.values().cloned().collect())),
        }
    }
    // (in the order a whole search reads them, which two readings as good as each other are told in)
    buses.sort_by_key(|(p, ls)| {
        let first = view.channels.iter().position(|c| ls.contains(c.name));
        (
            crate::GENERIC
                .iter()
                .position(|g| g == p)
                .unwrap_or(crate::GENERIC.len()),
            first,
        )
    });
    // (a line in two of the buses: the stretches disagree on it, or the bus on it changes on the way)
    let on = |name: &str| buses.iter().filter(|(_, ls)| ls.contains(name)).count();
    if view.channels.iter().any(|c| on(c.name) > 1) {
        return None;
    }
    let mut beside: Vec<&Channel> = (view.channels.iter())
        .filter(|c| !c.edges.is_empty() && on(c.name) == 0)
        .collect();
    let all_beside = beside.len();
    beside.retain(|c| !crate::halved::steady_clock(c));
    // (nothing told and no clock to leave out: the rest is the part)
    if buses.is_empty() && (beside.len() == all_beside || beside.is_empty()) {
        return None;
    }
    let rest: BTreeSet<String> = beside.iter().map(|c| c.name.to_string()).collect();
    // (a reading in doubt in one stretch: sure in another, clocked bits of no protocol known there where another
    // stretch tells theirs, or of the lines in no bus)
    let open = |of: &Told| {
        let on = |ls: &BTreeSet<String>| of.1.values().all(|l| ls.contains(l));
        let told_elsewhere = of.0 == "sync_unknown" && buses.iter().any(|(_, ls)| on(ls));
        !(told.keys().any(|t| within(of, t)) || told_elsewhere || on(&rest))
    };
    (!unsure.iter().any(open)).then_some(Agreed { told, buses, rest })
}

/// The part from its `from`th change to its `to`th (over all the lines), each end where the lines are still the
/// longest near it: each line's name, level and changes, and the ticks it is long.
fn stretch<'a>(view: &View<'a>, from: usize, to: usize) -> (Vec<Line<'a>>, i64) {
    let before = |t: i64| -> usize { view.channels.iter().map(|c| c.edges.partition_point(|&e| e < t)).sum() };
    // the tick the kth change is at
    let tick = |k: usize| {
        let (mut lo, mut hi) = (0, view.n_samples);
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if before(mid) > k { hi = mid } else { lo = mid + 1 }
        }
        lo
    };
    let near = (to - from) / 10;
    // the middle of the longest still from the kth change to the `near`th after it
    let still = |k: usize| {
        let (a, b) = (tick(k), tick(k + near));
        let mut at: Vec<i64> = (view.channels.iter())
            .flat_map(|c| &c.edges[c.edges.partition_point(|&e| e < a)..c.edges.partition_point(|&e| e < b)])
            .copied()
            .collect();
        at.sort_unstable();
        let longest = at.windows(2).max_by_key(|w| w[1] - w[0]);
        longest.map_or(a, |w| w[0] + (w[1] - w[0] + 1) / 2)
    };
    let s = if from == 0 { 0 } else { still(from) };
    let all = before(view.n_samples);
    let e = if to >= all { view.n_samples } else { still(to - near) };
    let of = |c: &Channel<'a>| {
        let (i, j) = (c.edges.partition_point(|&x| x < s), c.edges.partition_point(|&x| x < e));
        (
            c.name,
            c.initial ^ (i as u8 & 1),
            c.edges[i..j].iter().map(|&x| x - s).collect(),
        )
    };
    (view.channels.iter().map(of).collect(), e - s)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line's changes as it is set.
    #[derive(Default)]
    struct Pen {
        level: u8,
        edges: Vec<i64>,
    }

    impl Pen {
        fn set(&mut self, t: i64, level: u8) {
            if level != self.level {
                self.level = level;
                self.edges.push(t);
            }
        }
    }

    /// Bytes of no pattern.
    fn bytes(n: usize) -> impl Iterator<Item = u8> {
        let mut x = 0x1234_5678u32;
        (0..n).map(move |_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            (x >> 8) as u8
        })
    }

    /// [CS, SCK, MOSI] of transfers of five bytes from tick t on, 20 ticks a clock; where it ends.
    fn spi(of: &mut [Pen; 3], mut t: i64, transfers: usize) -> i64 {
        let all: Vec<u8> = bytes(5 * transfers).collect();
        for five in all.chunks(5) {
            of[0].set(t, 0);
            t += 20;
            for bit in five.iter().flat_map(|b| (0..8).rev().map(move |k| b >> k & 1)) {
                of[2].set(t, bit);
                of[1].set(t + 10, 1);
                of[1].set(t + 20, 0);
                t += 20;
            }
            of[0].set(t + 20, 1);
            t += 220;
        }
        t
    }

    /// A UART's characters from tick t on, 87 ticks a bit.
    fn uart(of: &mut Pen, mut t: i64, text: &[u8]) -> i64 {
        for &b in text {
            let bits = std::iter::once(0).chain((0..8).map(|k| b >> k & 1)).chain([1]);
            for bit in bits {
                of.set(t, bit);
                t += 87;
            }
        }
        t
    }

    fn high() -> Pen {
        Pen {
            level: 1,
            ..Default::default()
        }
    }

    fn lines_of<'a>(lines: &[(&'a str, u8, &'a Pen)], n: i64) -> View<'a> {
        let of = lines
            .iter()
            .map(|(name, level, pen)| Channel::new(name, *level, &pen.edges));
        View::new(10e6, n, of.collect()).unwrap()
    }

    fn told(lines: &[(&str, u8, &Pen)], n: i64) -> Option<Vec<String>> {
        let view = lines_of(lines, n);
        let whole = |v: &View| crate::choose(crate::readings(v, &serde_json::Value::Null));
        let agreed = agreed_in(&view, 2500, whole)?;
        let joined = |ls: &BTreeSet<String>| ls.iter().cloned().collect::<Vec<_>>().join(" ");
        let buses = agreed.buses.iter().map(|(p, ls)| format!("{p} {}", joined(ls)));
        let rest = (!agreed.rest.is_empty()).then(|| joined(&agreed.rest));
        Some(buses.chain(rest).collect())
    }

    /// The claims read as the stretches tell (their protocols and verdicts), in the order of their protocols.
    fn claims_of(lines: &[(&str, u8, &Pen)], n: i64) -> Vec<String> {
        let whole = |v: &View| crate::choose(crate::readings(v, &serde_json::Value::Null));
        let view = lines_of(lines, n);
        let said_whole = || {
            let all = whole(&view);
            let agreed = agreed_in(&view, 2500, whole).map(|a| a.told.into_keys().collect::<Vec<_>>());
            panic!(
                "not settled: {agreed:?}, searched whole: {:?}",
                all.iter()
                    .map(|c| (told_by(c), &c.verdict, c.score, c.margin))
                    .collect::<Vec<_>>()
            )
        };
        let claims = claims_in(&view, 2500, whole).unwrap_or_else(said_whole);
        let mut said: Vec<String> = claims.iter().map(|c| format!("{} {}", c.protocol, c.verdict)).collect();
        said.sort();
        said
    }

    #[test]
    fn the_buses_all_the_stretches_tell_are_taken() {
        let mut s = [high(), Pen::default(), Pen::default()];
        let mut tx = high();
        let n = spi(&mut s, 100, 160) + 1000;
        let mut t = 300;
        while t < n - 20_000 {
            t = uart(&mut tx, t, b"temp 21.5 ok\r\n") + 900;
        }
        let of = [("CS", 1, &s[0]), ("SCK", 0, &s[1]), ("MOSI", 0, &s[2]), ("TX", 1, &tx)];
        // (few of TX's changes in a stretch: a bus told, or a line left to be searched by itself)
        assert!(told(&of, n).unwrap().contains(&"spi CS MOSI SCK".to_string()));
        let claims = claims_of(&of, n);
        assert_eq!(claims, ["spi confirmed", "uart confirmed"]);
        // (a line of no bus, a display's D/C, is no reason to search it all)
        let pin = Pen {
            level: 0,
            edges: vec![n / 3, n / 2 + 77],
        };
        let of = [of[0], of[1], of[2], of[3], ("DC", 0, &pin)];
        assert_eq!(claims_of(&of, n), ["spi confirmed", "uart confirmed"]);
    }

    #[test]
    fn a_bus_told_with_a_line_still_in_one_stretch_is_the_one_with_it() {
        let mut s = [high(), Pen::default(), Pen::default()];
        let n = spi(&mut s, 100, 160) + 1000;
        // (MISO answers in the second half: a bit at each falling clock)
        let mut miso = Pen::default();
        let falls: Vec<i64> = s[1]
            .edges
            .chunks(2)
            .map(|c| c[1])
            .filter(|&t| t > n / 2 - 3000)
            .collect();
        for (&t, bit) in falls.iter().zip(bytes(falls.len()).skip(7)) {
            miso.set(t + 1, bit & 1);
        }
        let of = [
            ("CS", 1, &s[0]),
            ("SCK", 0, &s[1]),
            ("MOSI", 0, &s[2]),
            ("MISO", 0, &miso),
        ];
        assert_eq!(told(&of, n).unwrap(), ["spi CS MISO MOSI SCK"]);
        assert_eq!(claims_of(&of, n), ["spi confirmed"]);
    }

    #[test]
    fn a_line_heard_between_the_stretches_only_is_searched_by_itself() {
        let mut s = [high(), Pen::default(), Pen::default()];
        let mut tx = high();
        let n = spi(&mut s, 100, 160) + 1000;
        uart(&mut tx, n / 4, b"boot 1.2\r\n");
        let of = [("CS", 1, &s[0]), ("SCK", 0, &s[1]), ("MOSI", 0, &s[2]), ("TX", 1, &tx)];
        assert_eq!(told(&of, n).unwrap(), ["spi CS MOSI SCK", "TX"]);
        assert_eq!(told(&of[..3], n).unwrap(), ["spi CS MOSI SCK"]);
        // (a clock that never stops is left out)
        let clock: Vec<i64> = (3..n).step_by(25).collect();
        let mclk = Pen { level: 0, edges: clock };
        let of = [of[0], of[1], of[2], of[3], ("MCLK", 0, &mclk)];
        assert_eq!(claims_of(&of, n), ["spi confirmed", "uart likely"]);
    }

    #[test]
    fn a_line_of_two_buses_one_after_the_other_has_the_part_searched_whole() {
        let mut s = [high(), Pen::default(), Pen::default()];
        let mut t = spi(&mut s, 100, 80) + 5000;
        // (MOSI's line a UART's from here on)
        s[2].set(t, 1);
        for _ in 0..60 {
            t = uart(&mut s[2], t + 2000, b"now a UART 0123456789\r\n");
        }
        assert_eq!(
            told(&[("CS", 1, &s[0]), ("SCK", 0, &s[1]), ("MOSI", 0, &s[2])], t + 1000),
            None
        );
    }
}
