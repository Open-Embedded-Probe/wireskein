//! Lines recorded twice (Python's `_engine/copies.py`): one signal at two places, before and after a level shifter or a
//! buffer, or handed back (JTAG's RTCK). A bus read on either is the same bus, so neither reading is surer than the
//! other and both came out ambiguous. Where a claim holds one line of such a pair and not the other, the part is read
//! again without the second; the seconds that make a whole bus of their own are that bus again, a claim of
//! theirs. Where nothing of this is there, nothing is read twice.

use crate::claim::Claim;
use crate::view::{Channel, View};
use serde_json::Value;
use std::collections::BTreeMap;

pub const FEWEST: usize = 16; // changes of a line, at least, to be told a copy by itself
pub const NEAR: f64 = 0.25; // of the line's median run: a copy's changes come no later than this ...
pub const NEAR_TICKS: i64 = 2; // ... or this many ticks, the longer
pub const APART: f64 = 0.01; // the share of changes with none of the other's beside them, at most (a spike on one side)

/// How far `b`'s changes come after `a`'s (the median, in ticks), where the two are one signal: the same levels, each
/// change of one beside the other's.
pub fn lag(a: &Channel, b: &Channel) -> Option<i64> {
    let (x, y) = (a.edges, b.edges);
    if x.len() < 2 || x.len().abs_diff(y.len()) > 2 + x.len().max(y.len()) / 50 {
        return None;
    }
    let runs: Vec<f64> = x.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let near = NEAR_TICKS.max((NEAR * crate::kernels::median(&runs)) as i64);
    let (mut i, mut j, mut alone) = (0usize, 0usize, 0usize);
    let mut lags = Vec::with_capacity(x.len());
    while i < x.len() && j < y.len() {
        let same = a.initial ^ (i as u8 & 1) == b.initial ^ (j as u8 & 1);
        if same && (y[j] - x[i]).abs() <= near {
            lags.push(y[j] - x[i]);
            i += 1;
            j += 1;
        } else {
            alone += 1;
            if x[i] <= y[j] { i += 1 } else { j += 1 }
        }
    }
    alone += (x.len() - i) + (y.len() - j);
    if alone as f64 > (APART * x.len() as f64).max(if x.len() >= FEWEST { 2.0 } else { 0.0 }) {
        return None;
    }
    lags.sort_unstable();
    lags.get(lags.len() / 2).copied()
}

/// The lines that are one signal, in sets (each in the part's order, its first the one kept): those of `FEWEST` changes
/// or more, and, where there are such, those of fewer.
fn sets(view: &View, not: &dyn Fn(&str) -> bool) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = vec![];
    for (j, c) in view.channels.iter().enumerate() {
        if not(c.name) {
            continue;
        }
        match out.iter_mut().find(|s| lag(&view.channels[s[0]], c).is_some()) {
            Some(s) => s.push(j),
            None => out.push(vec![j]),
        }
    }
    out.retain(|s| s.len() > 1);
    if out.iter().all(|s| view.channels[s[0]].edges.len() < FEWEST) {
        out.clear();
    }
    if let [one] = out.as_mut_slice() {
        // (one line alone recorded twice: the one it leaves from first, a clock before its return)
        let first = view.channels[one[0]];
        one.sort_by_key(|&j| lag(&first, &view.channels[j]).unwrap_or(0));
    }
    out
}

/// How sure a claim is (an unknown framing not at all).
fn rank(c: &Claim) -> usize {
    match c.verdict.as_str() {
        "confirmed" => 2,
        "likely" => 1,
        _ => 0,
    }
}

/// The part's claims, or those read without the lines recorded twice (`read`: the claims of a view), where that is
/// surer: no claim less sure for it, and one more sure, a second bus found, or the two sides told apart.
pub fn settle<F: Fn(&View) -> Vec<Claim>>(view: &View, hints: &Value, claims: Vec<Claim>, read: F) -> Vec<Claim> {
    let several = |c: &&Claim| c.roles.len() > 1 && c.verdict != "unknown-sync";
    if !claims.iter().any(|c| several(&c)) {
        return claims;
    }
    // (a line the hints name is the one asked for)
    let asked = |n: &str| {
        let buses = hints["buses"].as_array().into_iter().flatten();
        let mut lines = buses.filter_map(|b| b["pins"].as_object()).flat_map(|p| p.values());
        hints["pins"].get(n).is_some() || lines.any(|l| l == n)
    };
    let sets = sets(view, &asked);
    let name = |j: usize| view.channels[j].name;
    let held = |c: &Claim, s: &[usize]| s.iter().filter(|&&j| c.roles.values().any(|l| l == name(j))).count();
    // the claims holding one line of a set and not another
    let split = |c: &&Claim| sets.iter().any(|s| (1..s.len()).contains(&held(c, s)));
    let torn: Vec<&Claim> = claims.iter().filter(several).filter(split).collect();
    if torn.is_empty() {
        return claims;
    }
    let part = |keep: &dyn Fn(usize) -> bool| View {
        rate: view.rate,
        n_samples: view.n_samples,
        channels: (0..view.channels.len())
            .filter(|&j| keep(j))
            .map(|j| view.channels[j])
            .collect(),
    };
    let touched = |c: &Claim, s: &[usize]| held(c, s) > 0;
    let mut of: Vec<&Vec<usize>> = (sets.iter()).filter(|s| torn.iter().any(|c| touched(c, s))).collect();
    let mut out;
    loop {
        out = read(&part(&|j| !of.iter().any(|s| s[1..].contains(&j))));
        // (again with those a claim held none of before: more lines than a reader looks at)
        let found: Vec<&Claim> = (out.iter().filter(several))
            .filter(|c| torn.iter().any(|t| t.protocol == c.protocol))
            .collect();
        let more: Vec<&Vec<usize>> = (sets.iter())
            .filter(|s| !of.contains(s) && found.iter().any(|c| touched(c, s)))
            .collect();
        if more.is_empty() {
            break;
        }
        of.extend(more);
    }
    let most = of.iter().map(|s| s.len()).max().unwrap_or(1);
    for k in 1..most {
        let first: BTreeMap<&str, &str> = (of.iter())
            .filter_map(|s| Some((name(*s.get(k)?), name(s[0]))))
            .collect();
        if first.len() < 2 {
            break;
        }
        for c in read(&part(&|j| first.contains_key(name(j)))) {
            // the same bus on its other lines, no reading of what is left of them
            let names: Vec<&str> = (c.roles.values())
                .filter_map(|l| first.get(l.as_str()).copied())
                .collect();
            let twin = |o: &Claim| o.protocol == c.protocol && names.iter().all(|n| o.roles.values().any(|l| l == n));
            if c.roles.len() > 1 && rank(&c) > 0 && out.iter().any(twin) {
                out.push(c);
            }
        }
    }
    let worth = |claims: &[Claim]| claims.iter().map(rank).sum::<usize>();
    let kept = (torn.iter()).all(|t| out.iter().any(|c| c.protocol == t.protocol && rank(c) >= rank(t)));
    let mixed = torn.iter().any(|c| of.iter().any(|s| held(c, s) > 1));
    let (now, was) = (worth(&out), worth(&claims));
    if kept && (now > was || mixed && now == was) {
        out
    } else {
        claims
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_told_by_its_changes() {
        let a: Vec<i64> = (0..40).map(|i| 100 + 10 * i + i % 3).collect();
        let late: Vec<i64> = a.iter().map(|x| x + 2).collect();
        let half: Vec<i64> = a.iter().map(|x| x + 5).collect();
        let c = |e| Channel::new("A", 0, e);
        assert_eq!(lag(&c(&a), &c(&late)), Some(2));
        assert_eq!(lag(&c(&a), &c(&late[1..])), None); // (its levels the other way round)
        assert_eq!(lag(&c(&a), &Channel::new("B", 1, &late[1..])), Some(2));
        assert_eq!(lag(&c(&a), &c(&half)), None); // a line in quadrature
        assert_eq!(lag(&c(&a), &Channel::new("B", 1, &late)), None); // the other line of a pair
    }
}
