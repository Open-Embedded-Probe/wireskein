//! Shift registers read in (a 74HC165, a CD4021, a game's pad): a pulse loads the inputs before each transfer, the
//! first of them is on the line at once and every rise of the clock brings the next. As any SPI's lines, the first bit
//! is missed where the clock rests low (the line changes at the clock's rises, so its falls look like the ones it is
//! read at), and inputs that rest say too little. The load's pulse tells both.

use serde_json::json;

use crate::Candidate;
use crate::kernels::deglitch;
use crate::spi::{AS_IS, Clock, Given, clock_of, fixed, windows};
use crate::view::{Channel, View};

/// Transfers at least, and changes of a line at the load's pulse.
const TRANSFERS: usize = 4;
const LOADED: usize = 4;
/// The changes of a line that are neither at the load nor after a rise of the clock: this share of them at most.
const ELSEWHERE: f64 = 0.02;
/// The pulse takes this share of the time between the transfers at most.
const PULSE: f64 = 0.5;
/// A select's reading this sure stands.
const SELECTED: f64 = 0.6;
/// Words counted as 1 - exp(-n / WORDS), for each line and once more for the load.
const WORDS: f64 = 5.0;

/// The one pulse of a line before each of the transfers but the first, and none in them.
fn pulses(l: &Channel, w: &[(i64, i64)]) -> Option<Vec<(i64, i64)>> {
    let within = |a: i64, b: i64| l.edges.partition_point(|&x| x < a)..l.edges.partition_point(|&x| x < b);
    if w.iter().any(|&(a, b)| !within(a, b).is_empty()) {
        return None;
    }
    w.windows(2)
        .map(|g| match l.edges[within(g[0].1, g[1].0)] {
            [a, b] if (b - a) as f64 <= PULSE * (g[1].0 - g[0].1) as f64 => Some((a, b)),
            _ => None,
        })
        .collect()
}

/// Whether a line's changes are the load's and the clock's rises'.
fn shifted(d: &Channel, ck: &Clock, loads: &[(i64, i64)]) -> bool {
    let near = (2.0 * ck.half) as i64 + 2;
    let (mut loaded, mut elsewhere) = (0, 0);
    // (from the first pulse seen on: what was before the capture's first transfer is not told)
    let seen = &d.edges[d.edges.partition_point(|&x| x < loads[0].0)..];
    for &x in seen {
        let k = loads.partition_point(|l| l.0 <= x);
        let after = |v: &[i64]| v.partition_point(|&e| e <= x).checked_sub(1).map(|i| v[i]);
        if x <= loads[k - 1].1 + near && after(&ck.edges).is_none_or(|e| e < loads[k - 1].0) {
            loaded += 1;
        } else if !after(&ck.rises).is_some_and(|r| x - r <= near && after(&ck.falls).is_none_or(|f| f < r)) {
            elsewhere += 1;
        }
    }
    loaded >= LOADED && elsewhere as f64 <= ELSEWHERE * seen.len() as f64
}

/// Whether every transfer leaves a line at one level, and not every one finds it at one: the last bit shifted out
/// is what the register's serial input rests at, the first an input.
fn first_told(d: &Channel, w: &[(i64, i64)]) -> bool {
    let ones = |at: &dyn Fn(&(i64, i64)) -> i64| w.iter().filter(|t| d.level_at(at(t)) == 1).count();
    let (first, last) = (ones(&|t| t.0 - 1), ones(&|t| t.1 - 1));
    (last == 0 || last == w.len()) && first > 1 && first + 1 < w.len()
}

/// The registers' readings in place of an SPI's on the same clock and lines.
pub fn settle(view: &View, cands: &mut Vec<Candidate>) {
    let lines: Vec<&Channel> = view.channels.iter().filter(|c| c.edges.len() >= LOADED).collect();
    for clk in &lines {
        let Some(ck) = clock_of(clk, deglitch, AS_IS) else {
            continue;
        };
        let Some((w, _)) = windows(&ck, None, view.n_samples, None) else {
            continue;
        };
        let clocks =
            |&(a, b): &(i64, i64)| (ck.edges.partition_point(|&x| x < b) - ck.edges.partition_point(|&x| x < a)) / 2;
        if w.len() < TRANSFERS || !clocks(&w[0]).is_multiple_of(8) || w.iter().any(|t| clocks(t) != clocks(&w[0])) {
            continue;
        }
        let rests_low = clk.level_at(w[0].0 - 1) == 0;
        for load in lines.iter().filter(|l| l.name != clk.name) {
            let Some(at) = pulses(load, &w) else {
                continue;
            };
            let high = load.level_at(at[0].0) == 1;
            let datas: Vec<&Channel> = (lines.iter().copied())
                .filter(|d| d.name != clk.name && d.name != load.name && shifted(d, &ck, &at))
                // (a pulse up beside a clock resting low may be a select let go, of a part read at the clock's falls)
                .filter(|d| !(high && rests_low) || first_told(d, &w))
                .collect();
            if datas.is_empty() {
                continue;
            }
            // (read before the clock's rise, where the line changes with it: a tick later is never too late)
            let late: Vec<Vec<i64>> = datas.iter().map(|d| d.edges.iter().map(|x| x + 1).collect()).collect();
            let of = |c: &Channel| datas.iter().position(|d| d.name == c.name);
            let channels = view.channels.iter().map(|c| match of(c) {
                Some(i) if rests_low => Channel::new(datas[i].name, c.initial, &late[i]),
                _ => *c,
            });
            let Ok(as_read) = View::new(view.rate, view.n_samples, channels.collect()) else {
                continue;
            };
            let names: Vec<&str> = datas.iter().map(|d| d.name).collect();
            let given = Given {
                rise: Some(rests_low),
                ..Default::default()
            };
            let Some(mut c) = fixed(&as_read, clk.name, None, &names, given) else {
                continue;
            };
            let same = |o: &Candidate| {
                o.protocol == "spi"
                    && o.roles.get("clk").is_some_and(|l| l == clk.name)
                    && o.roles
                        .iter()
                        .any(|(r, l)| r.starts_with("data") && names.contains(&l.as_str()))
            };
            let selected = |o: &Candidate| {
                same(o)
                    && o.roles.get("cs").is_some_and(|l| l == load.name)
                    && o.params.get("sample_edge") == c.params.get("sample_edge")
                    && o.score >= SELECTED
            };
            if cands.iter().any(selected) {
                continue;
            }
            cands.retain(|o| !same(o));
            let words = w.len() * clocks(&w[0]) / 8;
            c.score = 1.0 - (-((words * (names.len() + 1)) as f64) / WORDS).exp();
            c.evidence.remove("reading_only");
            c.evidence.insert("load".into(), json!(load.name));
            c.params.insert("load".into(), json!(load.name));
            cands.push(c);
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line's changes and its level.
    #[derive(Default)]
    struct Wire(u8, Vec<i64>);

    impl Wire {
        fn set(&mut self, t: i64, v: u8) {
            if v != self.0 {
                self.0 = v;
                self.1.push(t);
            }
        }
    }

    /// A 74HC165's words: the clock resting at `rest`, the line changing `late` ticks after its rise.
    fn read(words: &[u8], rest: u8, late: i64) -> Vec<Candidate> {
        let (mut load, mut clk, mut q) = (Wire(1, vec![]), Wire(rest, vec![]), Wire(1, vec![]));
        let mut t = 1000;
        for v in words {
            load.set(t, 0);
            q.set(t + 1, v >> 7);
            load.set(t + 20, 1);
            t += 40;
            for k in 0..8 {
                clk.set(t + 16, 1 - rest);
                clk.set(t + 32, rest);
                let rise = t + if rest == 0 { 16 } else { 32 };
                q.set(rise + late, if k < 7 { v >> (6 - k) & 1 } else { 0 });
                t += 32;
            }
            t += 5000;
        }
        let lines = vec![
            Channel::new("PL", 1, &load.1),
            Channel::new("CP", rest, &clk.1),
            Channel::new("Q7", 1, &q.1),
        ];
        let view = View::new(4e6, t, lines).unwrap();
        let mut cands = crate::spi::candidates(&view);
        settle(&view, &mut cands);
        cands
    }

    fn words(c: &Candidate) -> Vec<String> {
        let l: serde_json::Value = serde_json::from_str(c.layers.get()).unwrap();
        let t = l["transfers"].as_array().unwrap();
        t.iter().map(|x| x["Q7"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn the_first_bit_is_the_load_s() {
        let any = [0x44u8, 0x20, 0x82, 0x3C, 0xFD, 0x91, 0x05, 0xE0];
        // (inputs that rest, one of them down now and then)
        let keys = [0xFFu8, 0xFF, 0xDF, 0xDF, 0xDF, 0xFF, 0xF7, 0xFF];
        for sent in [any, keys] {
            for (rest, late) in [(0, 1), (0, 0), (1, 1), (1, 0)] {
                let c = read(&sent, rest, late);
                let c: Vec<_> = c.iter().filter(|c| c.params.contains_key("load")).collect();
                assert_eq!(c.len(), 1, "{rest} {late}");
                assert!(c[0].score > 0.9);
                let hex: Vec<String> = sent.iter().map(|v| format!("{v:02x}")).collect();
                assert_eq!(words(c[0]), hex, "{rest} {late}");
            }
        }
    }
}
