//! Lines that are the bits of a number counted up or down (docs/analysis-format.md §4.3; Python's
//! `_engine/counter.py`): what picks a channel of a switch, a row of a display, a word of a memory.

use serde_json::{Value, json};
use wireskein_io::Line;

/// The changes of a line looked at, from its first.
const MOST: usize = 100_000;
/// So many lines and more, so many steps and more, once around at least.
const BITS: usize = 3;
const STEPS: usize = 8;
/// A bit changes with the lowest one this near, of the shortest step.
const NEAR: f64 = 0.05;

fn edges(l: &Line) -> &[i64] {
    &l.edges[..l.edges.len().min(MOST)]
}

/// The lines that change only where the lowest bit falls (or rises), the more often the lower.
fn bits<'a>(low: &Line, lines: &[&'a Line], falling: bool) -> Vec<&'a Line> {
    let e = edges(low);
    let ends: Vec<i64> = e
        .iter()
        .skip(((low.initial & 1 == 1) != falling) as usize)
        .step_by(2)
        .copied()
        .collect();
    let (Some(shortest), Some(last)) = (e.windows(2).map(|w| w[1] - w[0]).min(), e.last()) else {
        return vec![];
    };
    let near = (2.0 * low.step as f64).max(NEAR * shortest as f64);
    let mut out: Vec<(usize, &Line)> = (lines.iter())
        .filter_map(|c| {
            let x = edges(c);
            let x = &x[..x.partition_point(|t| *t as f64 <= *last as f64 + near)];
            let with = |t: &i64| {
                let k = ends.partition_point(|y| y < t);
                (k.saturating_sub(1)..=k).any(|k| ends.get(k).is_some_and(|y| (y - t).abs() as f64 <= near))
            };
            let few = x.len() >= 2 && 2 * x.len() <= e.len() + 2;
            (c.name != low.name && few && x.iter().all(with)).then_some((x.len(), *c))
        })
        .collect();
    out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
    out.into_iter().map(|x| x.1).collect()
}

/// What the lines count: the highest number, where each step is the next number and goes around at least once.
fn counts(of: &[&Line], mid: &[i64], down: bool) -> Option<u64> {
    let v: Vec<u64> = (mid.iter())
        .map(|t| {
            let bit = |c: &&Line| (edges(c).partition_point(|x| x <= t) as u64 ^ u64::from(c.initial)) & 1;
            of.iter().enumerate().map(|(k, c)| bit(c) << k).sum()
        })
        .collect();
    let top = v.iter().copied().max()?;
    let (mut around, mut all) = (false, true);
    for w in v.windows(2) {
        let (a, b) = if down { (w[1], w[0]) } else { (w[0], w[1]) };
        around |= a == top && b == 0;
        all &= b == a + 1 || a == top && b == 0;
    }
    (top >> (of.len() - 1) != 0 && around && all).then_some(top)
}

/// The bits of a counter, the lowest first, an entry for each; `lines`: those that change and are nothing else.
pub(crate) fn find(lines: &[&Line], rate: f64) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    let mut order = lines.to_vec();
    order.sort_by(|a, b| b.edges.len().cmp(&a.edges.len()).then_with(|| a.name.cmp(&b.name)));
    for low in order {
        let e = edges(low);
        let taken = |c: &Line| out.iter().any(|d| d["line"] == c.name.as_str());
        if e.len() <= STEPS || taken(low) {
            continue;
        }
        let rest: Vec<&Line> = lines.iter().filter(|c| !taken(c)).copied().collect();
        let mid: Vec<i64> = e.windows(2).map(|w| (w[0] + w[1]).div_euclid(2)).collect();
        let found = [false, true].into_iter().find_map(|down| {
            let of: Vec<&Line> = std::iter::once(low).chain(bits(low, &rest, !down)).collect();
            // (a line that only happens to change with them is left out)
            (BITS..=of.len().min(63))
                .rev()
                .find_map(|n| Some((counts(&of[..n], &mid, down)?, of[..n].to_vec(), down)))
        });
        if let Some((top, of, down)) = found {
            let mut steps: Vec<i64> = e.windows(2).map(|w| w[1] - w[0]).collect();
            steps.sort_unstable();
            let n = steps.len();
            let step = (steps[(n - 1) / 2] + steps[n / 2]) as f64 / 2.0;
            let names: Vec<&str> = of.iter().map(|c| c.name.as_str()).collect();
            for (k, name) in names.iter().enumerate() {
                out.push(
                    json!({"line": name, "does": "counter", "bit": k, "of": names, "top": top, "down": down,
                                "freq_hz": rate / step}),
                );
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(name: &str, bit: u32, number: impl Fn(i64) -> i64, n: i64) -> Line {
        let level = |k: i64| (number(k) >> bit & 1) as u8;
        Line {
            name: name.into(),
            initial: level(0),
            edges: (1..n)
                .filter(|k| level(*k) != level(k - 1))
                .map(|k| 1000 * k + i64::from(bit))
                .collect(),
            step: 1,
            phase: 0,
            reduction: None,
            acquisition: Default::default(),
        }
    }

    fn told(number: impl Fn(i64) -> i64 + Copy) -> Vec<(String, i64, i64, bool)> {
        let lines: Vec<Line> = (0..4).map(|b| line(&format!("Q{b}"), b, number, 60)).collect();
        let of = |d: &Value| {
            let n = |k: &str| d[k].as_i64().unwrap();
            assert_eq!(d["freq_hz"], 1000.0);
            (
                d["line"].as_str().unwrap().into(),
                n("bit"),
                n("top"),
                d["down"] == true,
            )
        };
        find(&lines.iter().collect::<Vec<_>>(), 1e6).iter().map(of).collect()
    }

    #[test]
    fn numbers_counted_up_and_down() {
        let bits = |top, down| (0..4).map(|k| (format!("Q{k}"), k, top, down)).collect::<Vec<_>>();
        assert_eq!(told(|k| k % 16), bits(15, false));
        assert_eq!(told(|k| k % 10), bits(9, false));
        assert_eq!(told(|k| 15 - k % 16), bits(15, true));
        // a Gray code is no number counted
        assert_eq!(told(|k| (k % 16) ^ (k % 16) >> 1), vec![]);
    }
}
