//! Lines that are one clock halved again and again, and nothing beside them: the bits of a free-running counter (a
//! timer's outputs, a 74HC4040, the demo device's demo:counter). No bus is made of them, and the search for one is at
//! its slowest there: every line changes all the time, and fits as the clock of every slower one (Python's
//! `_engine/halved.py`).

use crate::view::{Channel, View};

/// So many lines and more, each of so many changes and more: three where each is half the one before (an I2S's MCLK,
/// BCLK and LRCK are three divided further), else four.
const LINES: usize = 3;
const CHANGES: usize = 8;

/// Whether every line of the part that changes is a bit of one counter: the fastest a clock with no gaps, each next
/// one changing at every 2nd, 4th, 8th.. of the falls (counting down: of the rises) of the one before.
pub fn one_counter(view: &View) -> bool {
    let moving: Vec<&Channel> = view.channels.iter().filter(|c| !c.edges.is_empty()).collect();
    let count = moving.iter().filter(|c| c.edges.len() >= CHANGES).count();
    if count < LINES {
        return false;
    }
    let by = |k: Option<usize>| k.is_some_and(|k| k == 1 || count > LINES);
    [0, 1].into_iter().any(|end| {
        let mut of = moving.clone();
        // (of two that change once, the one that goes to the level the next one changes at is the lower)
        let last = |c: &Channel| c.initial ^ (c.edges.len() as u8 & 1) ^ end;
        of.sort_by_key(|c| (std::cmp::Reverse(c.edges.len()), last(c), c.name));
        steady(of[0].edges) && of.windows(2).all(|w| by(halves(w[0], w[1], end)))
    })
}

/// The bits of a counter beside other lines, all but its lowest: where the line that changes the most is a clock with
/// no gaps, and three lines and more are each half the one before. (Not a display's row lines, whose clock is faster;
/// not an I2S's, divided further. The lowest may be the clock of what is beside them.)
pub fn upper_bits<'a>(view: &View<'a>) -> Vec<&'a str> {
    let Some(low) = view
        .channels
        .iter()
        .max_by_key(|c| (c.edges.len(), std::cmp::Reverse(c.name)))
    else {
        return vec![];
    };
    if low.edges.len() < CHANGES << LINES || !steady(low.edges) {
        return vec![];
    }
    let chain = |end: u8| {
        let mut of = vec![*low];
        while let Some(next) = view.channels.iter().find(|c| {
            let last = of[of.len() - 1];
            let half = c.edges.len() >= CHANGES && (2 * c.edges.len()).abs_diff(last.edges.len()) <= 2;
            half && of.iter().all(|o| o.name != c.name) && halves(&last, c, end) == Some(1)
        }) {
            of.push(*next);
        }
        of.iter().skip(1).map(|c| c.name).collect::<Vec<_>>()
    };
    let found = [0, 1]
        .map(chain)
        .into_iter()
        .max_by_key(|x| x.len())
        .unwrap_or_default();
    if found.len() >= LINES { found } else { vec![] }
}

/// Whether a line is a clock that never stops, of `CHANGES` changes or more.
pub fn steady_clock(c: &Channel) -> bool {
    c.edges.len() >= CHANGES && steady(c.edges)
}

fn steady(e: &[i64]) -> bool {
    let periods = || e.windows(3).map(|w| w[2] - w[0]);
    periods().max() <= periods().min().map(|p| 2 * p)
}

/// 2^m where `b` changes at every 2^m-th change of `a` to the level `end`, from the first to the last
/// (a quarter of `a`'s shortest level off at most: a Gray code's bits change half way between).
fn halves(a: &Channel, b: &Channel, end: u8) -> Option<usize> {
    let first = usize::from((a.initial ^ 1) != end);
    let ends: Vec<i64> = a.edges.iter().skip(first).step_by(2).copied().collect();
    let near = a.edges.windows(2).map(|w| w[1] - w[0]).min().unwrap_or(0) / 4;
    let at = |t: i64| {
        let k = ends.partition_point(|x| *x < t - near);
        ends.get(k).filter(|x| **x <= t + near).map(|_| k)
    };
    let from = at(b.edges[0])?;
    let Some(next) = b.edges.get(1) else {
        return Some(1);
    };
    let every = at(*next).map_or(0, |k| k - from);
    let fits = |(i, t): (usize, &i64)| ends.get(from + i * every).is_some_and(|x| (x - t).abs() <= near);
    let whole = every.is_power_of_two() && from < every && ends.len() <= from + b.edges.len() * every;
    (whole && b.edges.iter().enumerate().all(fits)).then_some(every)
}

#[cfg(test)]
mod tests {
    use super::*;

    const N: i64 = 5000;

    fn told(lines: &[(u8, Vec<i64>)]) -> bool {
        let names: Vec<String> = (0..lines.len()).map(|k| format!("D{k}")).collect();
        let channels = lines.iter().zip(&names).map(|((l, e), n)| Channel::new(n, *l, e));
        one_counter(&View::new(1e6, N, channels.collect()).unwrap())
    }

    fn upper(lines: &[(u8, Vec<i64>)]) -> Vec<String> {
        let names: Vec<String> = (0..lines.len()).map(|k| format!("D{k}")).collect();
        let channels = lines.iter().zip(&names).map(|((l, e), n)| Channel::new(n, *l, e));
        let view = View::new(1e6, N, channels.collect()).unwrap();
        upper_bits(&view).into_iter().map(str::to_string).collect()
    }

    /// The bits of a number at each tick.
    fn bits(of: &[u32], number: impl Fn(i64) -> i64) -> Vec<(u8, Vec<i64>)> {
        let level = |k: u32, t: i64| (number(t) >> k & 1) as u8;
        let changes = |k: u32| (1..N).filter(|t| level(k, *t) != level(k, t - 1)).collect();
        of.iter().map(|k| (level(*k, 0), changes(*k))).collect()
    }

    #[test]
    fn a_counter_s_bits_whatever_lines_are_taken_and_wherever_it_starts() {
        let all: Vec<u32> = (0..16).collect();
        for start in [0, 1, 777, 65_000] {
            assert!(told(&bits(&all, |t| t + start)), "from {start}");
            assert!(told(&bits(&[7, 0, 1, 3, 9, 4], |t| t + start)), "some, from {start}");
            assert!(told(&bits(&all, |t| 200_000 - t - start)), "down from {start}");
            assert!(told(&bits(&all, |t| (t + start) / 3)), "slower, from {start}");
        }
    }

    #[test]
    fn a_few_lines_or_anything_beside_them_are_not() {
        assert!(told(&bits(&[0, 1, 2], |t| t)));
        assert!(!told(&bits(&[0, 1], |t| t)));
        assert!(!told(&bits(&[0, 2, 7], |t| t))); // as an I2S's clocks
        assert!(!told(&bits(&[0, 1, 2, 3, 4], |t| t ^ t >> 1))); // a Gray code
        assert!(!told(&bits(&[0, 1, 2, 3], |t| t % 10))); // a number to 9
        let mut lines = bits(&[0, 1, 2, 3, 4], |t| t);
        lines.push((1, vec![1001, 1010, 1022]));
        assert!(!told(&lines));
        assert_eq!(upper(&lines), ["D1", "D2", "D3", "D4"]);
        // a display's rows, slower than its clock; an I2S's clocks and one more
        let mut rows = bits(&[0, 1, 2, 3], |t| t / 100);
        rows.push((
            0,
            (0..N / 100)
                .flat_map(|k| (0..32).map(move |i| 100 * k + 10 + 2 * i))
                .collect(),
        ));
        assert!(upper(&rows).is_empty());
        assert!(upper(&bits(&[0, 2, 7, 8], |t| t)).is_empty());
        // a clock in bursts of eight, as an SPI's, however its data count
        let burst = |t: i64| t / 40 * 16 + (t % 40).min(16);
        assert!(!told(&bits(&[0, 1, 2, 3], burst)));
    }
}
