//! Lines told one after another and the lines beside them that go with each (docs/analysis-format.md §4.3; Python's
//! `_engine/matrix.py`): a keypad's rows and columns, a display's digits and segments.

use serde_json::{Value, json};
use wireskein_io::Line;

/// The changes of a line looked at, from its first.
const MOST: usize = 100_000;
/// The rows of a key matrix, told one after another: so many lines and more, so many times and more, as long as each
/// other this near (overlapping less); those as long as each other so near before others.
const ROWS: (usize, usize, f64) = (3, 8, 0.1);
const ALIKE: f64 = 0.02;
/// A column changes this near (of a row's time) a row's ends, this share of its changes; more keys at once, on the
/// average, are a display's segments.
const COLUMN: (f64, f64, f64) = (0.3, 0.8, 3.0);
/// A key let go for less is held on (it bounces).
const BREAK_S: f64 = 20e-3;
/// A display has so many segments and more that change.
const SEGMENTS: usize = 5;
/// What seven segments show (A the lowest bit).
const SHOWN: [(u8, char); 33] = [
    (0x3F, '0'),
    (0x06, '1'),
    (0x5B, '2'),
    (0x4F, '3'),
    (0x66, '4'),
    (0x6D, '5'),
    (0x7D, '6'),
    (0x7C, '6'),
    (0x07, '7'),
    (0x27, '7'),
    (0x7F, '8'),
    (0x6F, '9'),
    (0x67, '9'),
    (0x77, 'A'),
    (0x39, 'C'),
    (0x5E, 'd'),
    (0x79, 'E'),
    (0x71, 'F'),
    (0x76, 'H'),
    (0x38, 'L'),
    (0x73, 'P'),
    (0x50, 'r'),
    (0x54, 'n'),
    (0x5C, 'o'),
    (0x58, 'c'),
    (0x3E, 'U'),
    (0x1C, 'u'),
    (0x78, 't'),
    (0x74, 'h'),
    (0x6E, 'y'),
    (0x1E, 'J'),
    (0x40, '-'),
    (0x00, ' '),
];
/// This share of what is lit are such figures; a text is shown for so many rounds and more; those told at most.
const READ: f64 = 0.95;
const HELD: usize = 3;
/// A digit alone: so many different figures and more.
const FIGURES: usize = 3;
const TEXTS: usize = 16;

/// A time in s, to 0.1 us.
fn secs(ticks: f64, rate: f64) -> f64 {
    (ticks / rate * 1e7 + 0.5).floor() / 1e7
}

fn edges(l: &Line) -> &[i64] {
    &l.edges[..l.edges.len().min(MOST)]
}

fn level_at(l: &Line, t: i64) -> u8 {
    (edges(l).partition_point(|x| *x <= t) as u8 ^ l.initial) & 1
}

/// Which segment a line is by its name: "A", "seg_b", "DP".
fn segment(name: &str) -> Option<usize> {
    let name = name.to_lowercase();
    let rest = ["segment", "seg"].iter().find_map(|w| name.strip_prefix(w));
    let one = rest.map_or(&name[..], |r| r.strip_prefix(['_', ' ', '-']).unwrap_or(r));
    ["a", "b", "c", "d", "e", "f", "g", "dp"]
        .iter()
        .position(|x| *x == one || (*x == "dp" && one == "h"))
}

/// The figure of the segments lit; `six`: a 6 with its top is shown too, so one without it is a b.
fn figure(lit: u8, six: bool) -> Option<char> {
    match SHOWN.iter().find(|s| s.0 == lit & 0x7F)? {
        (0x7C, _) if six => Some('b'),
        s => Some(s.1),
    }
}

/// A line whose pulses at a level are as long as each other: the pulses, and how long they are.
struct Row<'a> {
    line: &'a Line,
    pulses: Vec<[i64; 2]>,
    width: i64,
}

impl<'a> Row<'a> {
    fn of(line: &'a Line, level: u8) -> Option<Row<'a>> {
        let pulses = edges(line)
            .get((line.initial == level) as usize..)?
            .as_chunks::<2>()
            .0
            .to_vec();
        let mut w: Vec<i64> = pulses.iter().map(|p| p[1] - p[0]).collect();
        w.sort_unstable();
        let (width, step) = (*w.get(w.len() / 2)?, line.step.max(1));
        let near = (ROWS.2 * width as f64).max(2.0 * step as f64);
        let odd = w.iter().filter(|x| (*x - width).abs() as f64 > near).count();
        (pulses.len() >= ROWS.1 && width >= 3 * step && 10 * odd <= w.len()).then_some(Row { line, pulses, width })
    }
}

/// Whether the pulses of two lines overlap by no more than so much, but one in twenty.
fn in_turn(a: &[[i64; 2]], b: &[[i64; 2]], most: f64) -> bool {
    let mut t = [a, b].concat();
    t.sort_unstable();
    20 * t.windows(2).filter(|w| (w[0][1] - w[1][0]) as f64 > most).count() <= t.len()
}

/// A key matrix: lines told one after another, again and again (its rows), and lines that are at the same level while
/// one of them is (its columns, a key held); none where no key was. Or a display whose digits are lit so (its segments
/// beside them). An entry for each of its lines; `lines`: those that never change too.
pub(crate) fn find(lines: &[&Line], rate: f64) -> Vec<Value> {
    for level in [0, 1] {
        let mut told: Vec<Row> = lines.iter().filter_map(|l| Row::of(l, level)).collect();
        // (a row is told, then its column answers)
        let answers = |l: &Line| l.name.starts_with(['C', 'c']) || segment(&l.name).is_some();
        told.sort_by_key(|r| (r.pulses[0][0], answers(r.line)));
        for (k, first) in told.iter().enumerate() {
            let most = ROWS.2 * first.width as f64;
            let near = (ALIKE * first.width as f64).max(1.5 * first.line.step as f64);
            let off = |r: &Row| (r.width - first.width).abs() as f64;
            let mut others: Vec<usize> = (0..told.len()).filter(|i| *i != k).collect();
            others.sort_by_key(|i| (off(&told[*i]) / near) as i64);
            let mut rows = vec![first];
            for t in others.into_iter().map(|i| &told[i]) {
                if t.pulses[0][0] >= first.pulses[0][0]
                    && off(t) <= most
                    && t.pulses.len().abs_diff(first.pulses.len()) <= 1
                    && rows.iter().all(|x| in_turn(&t.pulses, &x.pulses, most))
                {
                    rows.push(t);
                }
            }
            if rows.len() >= ROWS.0
                && let Some(d) = columns(lines, &rows, level, rate)
            {
                return d;
            }
        }
    }
    one_digit(lines, rate)
}

/// A digit alone, its segments' lines held as they are (named A to G, DP): each figure it shows for a while.
fn one_digit(lines: &[&Line], rate: f64) -> Vec<Value> {
    let mut named = [None; 8];
    for l in lines {
        if let Some(k) = segment(&l.name) {
            named[k] = Some(*l);
        }
    }
    if named[..7].iter().any(|x| x.is_none()) {
        return vec![];
    }
    let seven: Vec<&Line> = named.into_iter().flatten().collect();
    let mut t: Vec<i64> = seven.iter().flat_map(|l| edges(l)).copied().collect();
    t.sort_unstable();
    let from = std::iter::once(0).chain(t.iter().copied());
    let to = t.iter().copied().chain([i64::MAX]);
    let held = from.zip(to).filter(|(a, b)| (b - a) as f64 >= BREAK_S * rate);
    let lit: Vec<u8> = held
        .map(|(a, _)| (0..seven.len()).fold(0, |x, k| x | level_at(seven[k], a) << k))
        .collect();
    let all = ((1u16 << seven.len()) - 1) as u8;
    let mut best: Option<(usize, usize, Vec<String>)> = None;
    for off in [0, all] {
        let six = lit.iter().any(|x| (x ^ off) & 0x7F == 0x7D);
        let point = |x: &u8| if (x ^ off) & 0x80 > 0 { "." } else { "" };
        let mut told: Vec<String> = lit
            .iter()
            .filter_map(|x| Some(format!("{}{}", figure(x ^ off, six)?, point(x))))
            .collect();
        let read = told.len();
        told.retain(|x| x != " ");
        let digits = told
            .iter()
            .filter(|x| x.starts_with(|c: char| c.is_ascii_digit()))
            .count();
        if best.as_ref().is_none_or(|b| (read, digits) > (b.0, b.1)) {
            best = Some((read, digits, told));
        }
    }
    let (read, _, mut shows) = best.unwrap_or_default();
    let mut kinds: Vec<&String> = shows.iter().collect();
    kinds.sort_unstable();
    kinds.dedup();
    if (read as f64) < READ * lit.len() as f64 || kinds.len() < FIGURES {
        return vec![];
    }
    shows.truncate(TEXTS);
    let entry = |l: &&&Line| json!({"line": l.name, "does": "digits", "part": "segment", "shows": shows});
    let seven = lines.iter().filter(|l| seven.iter().any(|s| s.name == l.name));
    seven.map(|l| entry(&l)).collect()
}

/// The entries of the matrix's lines, where a column answers its rows.
fn columns(lines: &[&Line], rows: &[&Row], level: u8, rate: f64) -> Option<Vec<Value>> {
    let names: Vec<&str> = rows.iter().map(|r| r.line.name.as_str()).collect();
    let mut ends: Vec<i64> = rows.iter().flat_map(|r| r.pulses.concat()).collect();
    ends.sort_unstable();
    let n = rows.iter().map(|r| r.pulses.len()).min()?;
    let mid: Vec<Vec<i64>> = (rows.iter())
        .map(|r| r.pulses[..n].iter().map(|p| (p[0] + p[1]) / 2).collect())
        .collect();
    let period = (mid[0][n - 1] - mid[0][0]) as f64 / (n - 1) as f64;
    // (each row once in a round)
    let odd = |m: &Vec<i64>| {
        let off = |w: &&[i64]| ((w[1] - w[0]) as f64 - period).abs() > 0.5 * period;
        m.windows(2).filter(off).count()
    };
    if mid.iter().any(|m| 10 * odd(m) > n) {
        return None;
    }
    let (mut out, mut held, mut near_ends) = (vec![], 0.0, vec![]);
    for l in lines {
        let e = edges(l);
        if names.contains(&l.name.as_str()) || e.is_empty() {
            continue;
        }
        let near = (COLUMN.0 * rows[0].width as f64).max(2.0 * l.step as f64);
        let on = e.iter().filter(|&&x| {
            let k = ends.partition_point(|y| *y < x).clamp(1, ends.len() - 1);
            (ends[k] - x).abs().min((x - ends[k - 1]).abs()) as f64 <= near
        });
        if (on.count() as f64) < COLUMN.1 * e.len() as f64 {
            continue;
        }
        near_ends.push(*l);
        let mut keys = vec![];
        for (name, m) in names.iter().zip(&mid) {
            let mut spans: Vec<[i64; 2]> = vec![];
            let mut count = 0;
            for &t in m.iter().filter(|t| level_at(l, **t) == level) {
                count += 1;
                match spans.last_mut() {
                    Some(s) if (t - s[1]) as f64 <= (1.5 * period).max(BREAK_S * rate + period) => s[1] = t,
                    _ => spans.push([t, t]),
                }
            }
            held += count as f64 / n as f64;
            let long = spans.iter().map(|s| (s[1] - s[0]) as f64 + period);
            let (least, most) = long.fold((f64::INFINITY, 0.0f64), |r, x| (r.0.min(x), r.1.max(x)));
            if !spans.is_empty() {
                keys.push(
                    json!({"row": name, "presses": spans.len(), "held_s": [secs(least, rate), secs(most, rate)]}),
                );
            }
        }
        if !keys.is_empty() {
            out.push(json!({"line": l.name, "does": "keys", "part": "column", "freq_hz": rate / period, "keys": keys}));
        }
    }
    if held > COLUMN.2 {
        return digits(lines, &names, &near_ends, &mid, rate / period);
    }
    if out.is_empty() {
        return None;
    }
    let of_rows = names
        .iter()
        .map(|x| json!({"line": x, "does": "keys", "part": "row", "freq_hz": rate / period, "rows": names}));
    Some(of_rows.chain(out).collect())
}

/// A display's digits, lit one after another, and its segments: what it shows, where the seven segments' lines are
/// named (A to G, DP) or beside each other in that order.
fn digits(lines: &[&Line], rows: &[&str], near_ends: &[&Line], mid: &[Vec<i64>], hz: f64) -> Option<Vec<Value>> {
    if near_ends.len() < SEGMENTS {
        return None;
    }
    let is_row = |l: &Line| rows.iter().position(|r| *r == l.name);
    // (from left to right as they were captured)
    let at: Vec<&Vec<i64>> = lines.iter().filter_map(|l| Some(&mid[is_row(l)?])).collect();
    let others: Vec<&Line> = lines.iter().copied().filter(|l| is_row(l).is_none()).collect();
    let mut named = [None; 8];
    for l in &others {
        if let Some(k) = segment(&l.name) {
            named[k] = Some(*l);
        }
    }
    let seven: Vec<&Line> = if named[..7].iter().all(|x| x.is_some()) {
        named.into_iter().flatten().collect()
    } else {
        let place = |x: &Line| others.iter().position(|l| l.name == x.name);
        let last = near_ends.iter().next_back()?;
        others[place(near_ends[0])?..=place(last)?].to_vec()
    };
    let mut d = json!({"does": "digits", "freq_hz": hz,
                       "digits": lines.iter().filter(|l| is_row(l).is_some()).map(|l| &l.name).collect::<Vec<_>>()});
    let mut parts: Vec<&str> = near_ends.iter().map(|l| l.name.as_str()).collect();
    if seven.len() == 7 || seven.len() == 8 {
        // (a digit's segments in each round; lit high, or low)
        let lit: Vec<Vec<u8>> = (0..at[0].len())
            .map(|r| {
                at.iter()
                    .map(|m| (0..seven.len()).fold(0, |x, k| x | level_at(seven[k], m[r]) << k))
                    .collect()
            })
            .collect();
        let all = ((1u16 << seven.len()) - 1) as u8;
        let mut best: Option<(usize, Vec<String>)> = None;
        for off in [0, all] {
            if let Some(x) = shown(&lit, off)
                && best.as_ref().is_none_or(|b| x > *b)
            {
                best = Some(x);
            }
        }
        if let Some((_, texts)) = best {
            d["shows"] = json!(texts);
            parts.extend(seven.iter().map(|l| l.name.as_str()));
        }
    }
    let part = |l: &Line| match is_row(l) {
        Some(_) => Some("digit"),
        None => parts.contains(&l.name.as_str()).then_some("segment"),
    };
    let entry = |l: &&Line| {
        let mut d = d.clone();
        d["part"] = json!(part(l)?);
        d["line"] = json!(l.name);
        Some(d)
    };
    Some(lines.iter().filter_map(entry).collect())
}

/// The texts of a display from the segments lit (each round's digits; `off`: those that are high while they are not),
/// and how many figures they have; None where they are no figures.
fn shown(lit: &[Vec<u8>], off: u8) -> Option<(usize, Vec<String>)> {
    let six = lit.iter().flatten().any(|x| (x ^ off) & 0x7F == 0x7D);
    let of = |x: u8| figure(x ^ off, six);
    let all: Vec<Option<char>> = lit.iter().flatten().map(|x| of(*x)).collect();
    let read = all.iter().flatten().count();
    if (read as f64) < READ * all.len() as f64 || all.iter().flatten().all(|c| *c == ' ') {
        return None;
    }
    let mut told: Vec<String> = vec![];
    for same in lit.chunk_by(|a, b| a == b).filter(|c| c.len() >= HELD) {
        let mut text = String::new();
        for x in &same[0] {
            text.push(of(*x).unwrap_or('?'));
            text.push_str(if (x ^ off) & 0x80 > 0 { "." } else { "" });
        }
        if told.last() != Some(&text) {
            told.push(text);
        }
    }
    let figures = told
        .iter()
        .flat_map(|t| t.chars())
        .filter(|c| c.is_ascii_digit())
        .count();
    told.truncate(TEXTS);
    (figures > 0).then_some((figures, told))
}
