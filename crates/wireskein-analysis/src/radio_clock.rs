//! What a radio clock's receiver puts out (docs/analysis-format.md §4.3, `radio_clock`; Python's
//! `_engine/radio_clock.py`): the carrier of a time station keyed once a second, a minute a frame. DCF77 (Germany), MSF
//! (Britain), JJY (Japan), WWVB (USA). Told by the seconds and the minute's marks; the time by a whole minute whose
//! parities, fixed bits and day of the week agree. A receiver's output may be either way about: both are tried.

use serde_json::{Value, json};

/// So many seconds at least, this share of them with an edge where a second starts, and as a station keys
/// them (JJY gives its call sign for nine seconds twice an hour).
const LEAST: usize = 12;
const SHARE: f64 = 0.8;
/// An edge this near a second from the one before starts the next, in s; what is shorter than a flash is noise.
const NEAR_S: f64 = 0.06;
const FLASH_S: f64 = 0.03;
/// Changes a second at most, noise and all.
const CHANGES: f64 = 40.0;
/// And at least: a second has two, a line with fewer is mostly at rest (or its rate was not given).
const FEW: f64 = 0.5;
/// Marks a tenth of a minute apart, seen: for a JJY or a WWVB; and others there may be, one in so many seconds.
const MARKS: usize = 2;
const STRAY: usize = 20;
/// A second on so long is no DCF77's nor MSF's: this share of them at most.
const LONG: f64 = 0.03;

/// A second: its start in ticks, whether an edge starts it, and the line at so many tenths and a half into it.
struct Second {
    at: f64,
    starts: bool,
    on: [bool; 10],
}

/// A minute read: when it starts (days from 1970-01-01 and minutes of the day), its zone, and its first second.
struct Minute {
    day: i64,
    minute: i64,
    zone: &'static str,
    k: usize,
}

/// The line's times on (`up`: at 1), what is shorter than a flash left out.
fn times_on(edges: &[i64], initial: u8, up: bool, rate: f64) -> Vec<(i64, i64)> {
    let flash = (FLASH_S * rate) as i64;
    let skip = ((initial == 1) == up) as usize;
    let mut out: Vec<(i64, i64)> = vec![];
    for p in edges[skip.min(edges.len())..].as_chunks::<2>().0 {
        match out.last_mut() {
            Some(l) if p[0] - l.1 < flash => l.1 = p[1],
            _ => out.push((p[0], p[1])),
        }
    }
    out.retain(|p| p.1 - p.0 >= flash);
    out
}

/// The seconds, from one of the first few edges: of the starts tried, the one most others keep to.
fn seconds(on: &[(i64, i64)], rate: f64) -> Vec<Second> {
    let mut best: Vec<(f64, bool)> = vec![];
    for first in 0..on.len().min(5) {
        let mut at = vec![(on[first].0 as f64, true)];
        for p in &on[first + 1..] {
            let last = at[at.len() - 1].0;
            let d = (p.0 as f64 - last) / rate;
            let n = d.round();
            if n < 1.0 || (d - n).abs() > NEAR_S {
                continue;
            }
            for k in 1..n as usize {
                at.push((last + rate * k as f64, false));
            }
            at.push((p.0 as f64, true));
        }
        let kept = |v: &[(f64, bool)]| v.iter().filter(|s| s.1).count();
        if kept(&at) > kept(&best) {
            best = at;
        }
    }
    let mut j = 0;
    (best.into_iter())
        .map(|(at, starts)| Second {
            at,
            starts,
            on: std::array::from_fn(|k| {
                let t = at + (k as f64 + 0.5) / 10.0 * rate;
                while j < on.len() && (on[j].1 as f64) < t {
                    j += 1;
                }
                j < on.len() && on[j].0 as f64 <= t
            }),
        })
        .collect()
}

/// A number of the bits, each with its weight, and whether each of its digits is one; None past the recording's end.
fn digits(bit: &impl Fn(usize) -> Option<bool>, from: usize, weights: &[i64]) -> Option<i64> {
    let (mut sum, mut units) = (0, 0);
    for (k, &w) in weights.iter().enumerate() {
        if bit(from + k)? {
            sum += w;
            units += if w < 10 { w } else { 0 };
        }
    }
    (units < 10).then_some(sum)
}

/// How many of the bits are set.
fn ones(bit: &impl Fn(usize) -> Option<bool>, of: std::ops::RangeInclusive<usize>) -> Option<usize> {
    of.map(bit).try_fold(0, |n, b| Some(n + b? as usize))
}

/// The days from 1970-01-01 to a date (of 2000 to 2099), or None: no such date.
fn days(year: i64, month: i64, day: i64) -> Option<i64> {
    let leap = year % 4 == 0;
    let long = [31, 28 + leap as i64, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let months = usize::try_from(month - 1).ok().filter(|&m| m < 12)?;
    let ok = (0..100).contains(&year) && (1..=long[months]).contains(&day);
    ok.then(|| 10957 + 365 * year + (year + 3) / 4 + long[..months].iter().sum::<i64>() + day - 1)
}

/// A date of days from 1970-01-01, `YYYY-MM-DD`.
fn date(day: i64) -> String {
    let (mut year, mut left) = (0, day - 10957);
    while left >= 365 + (year % 4 == 0) as i64 {
        left -= 365 + (year % 4 == 0) as i64;
        year += 1;
    }
    let mut month = 1;
    while days(year, month + 1, 1).is_some_and(|d| d <= day) {
        month += 1;
    }
    let first = days(year, month, 1).unwrap_or(day);
    format!("{}-{month:02}-{:02}", 2000 + year, day - first + 1)
}

/// The day of the week of days from 1970-01-01 (a Thursday), Sunday 0.
fn weekday(day: i64) -> i64 {
    (day + 4) % 7
}

fn clock(hour: i64, minute: i64) -> Option<i64> {
    (hour < 24 && minute < 60).then_some(hour * 60 + minute)
}

const UP7: [i64; 7] = [1, 2, 4, 8, 10, 20, 40];
const UP8: [i64; 8] = [1, 2, 4, 8, 10, 20, 40, 80];
const DOWN8: [i64; 8] = [80, 40, 20, 10, 8, 4, 2, 1];
/// JJY's and WWVB's bits, a digit's four after another's: a place between them is never set.
const FIELD: [i64; 8] = [40, 20, 10, 0, 8, 4, 2, 1];

/// DCF77: a second's carrier is lowered for 0.1 s (0) or 0.2 s (1), not at all in the minute's last. Second `end` starts
/// the minute the bits before it tell.
fn dcf77(s: &[Second], end: usize) -> Option<Minute> {
    let bit = |k: usize| s.get((end + k).checked_sub(60)?).map(|s| s.on[1]);
    let even = |r| Some(ones(&bit, r)? % 2 == 0);
    let ok = bit(20)? && bit(17)? != bit(18)? && even(21..=28)? && even(29..=35)? && even(36..=58)?;
    let minute = clock(digits(&bit, 29, &UP7[..6])?, digits(&bit, 21, &UP7)?)?;
    let day = days(
        digits(&bit, 50, &UP8)?,
        digits(&bit, 45, &UP7[..5])?,
        digits(&bit, 36, &UP7[..6])?,
    )?;
    let told = digits(&bit, 42, &UP7[..3])? % 7 == weekday(day);
    (ok && told).then_some(Minute {
        day,
        minute,
        zone: if bit(17)? { "CEST" } else { "CET" },
        k: end,
    })
}

/// MSF: the carrier is off for 0.1 s, then as long again for each of two bits, 0.5 s as the minute starts (second `end`,
/// told by the bits before it).
fn msf(s: &[Second], end: usize) -> Option<Minute> {
    let at = |k: usize| s.get((end + k).checked_sub(60)?);
    let a = |k: usize| at(k).map(|s| s.on[1]);
    let b = |k: usize| at(k).map(|s| s.on[2]);
    let odd = |r, p: usize| Some((ones(&a, r)? + b(p)? as usize) % 2 == 1);
    let ok = !a(52)?
        && ones(&a, 53..=58)? == 6
        && !a(59)?
        && odd(17..=24, 54)?
        && odd(25..=35, 55)?
        && odd(36..=38, 56)?
        && odd(39..=51, 57)?;
    let minute = clock(digits(&a, 39, &DOWN8[2..])?, digits(&a, 45, &DOWN8[1..])?)?;
    let day = days(
        digits(&a, 17, &DOWN8)?,
        digits(&a, 25, &DOWN8[3..])?,
        digits(&a, 30, &DOWN8[2..])?,
    )?;
    let told = digits(&a, 36, &DOWN8[5..])? == weekday(day);
    (ok && told).then_some(Minute {
        day,
        minute,
        zone: if b(58)? { "BST" } else { "GMT" },
        k: end,
    })
}

/// JJY and WWVB, one layout but for the year and the checks: the minute that starts with second `from`. A bit is half a
/// second on; the minute, the hour and the day of the year, a place between two digits.
fn by_the_year(s: &[Second], from: usize, jjy: bool) -> Option<Minute> {
    let bit = |k: usize| s.get(from + k).map(|s| s.on[3] && !s.on[6]);
    let (m, h) = (digits(&bit, 1, &FIELD)?, digits(&bit, 11, &FIELD)?);
    let year = if jjy {
        digits(&bit, 41, &DOWN8)?
    } else {
        digits(&bit, 45, &DOWN8[..4])? + digits(&bit, 50, &DOWN8[4..])?
    };
    let of_year =
        200 * bit(22)? as i64 + 100 * bit(23)? as i64 + digits(&bit, 25, &DOWN8[..4])? + digits(&bit, 30, &DOWN8[4..])?;
    let day = days(year, 1, 1)? + of_year - 1;
    let minute = clock(h, m)?;
    let fixed = [4, 10, 11, 14, 20, 21, 24, 34, 35];
    let rests = fixed.iter().try_fold(true, |ok, &k| Some(ok && !bit(k)?))?;
    let agrees = if jjy {
        let parity = |r, p: usize| Some(ones(&bit, r)? % 2 == bit(p)? as usize);
        parity(12..=18, 36)? && parity(1..=8, 37)? && digits(&bit, 50, &DOWN8[5..])? == weekday(day)
    } else {
        // (the sign of UT1 less UTC: 101 or 010; the year a leap one or not)
        !bit(44)? && !bit(54)? && bit(36)? == bit(38)? && bit(36)? != bit(37)? && bit(55)? == (year % 4 == 0)
    };
    let length = 365 + (year % 4 == 0) as i64;
    (rests && agrees && (1..=length).contains(&of_year)).then_some(Minute {
        day,
        minute,
        zone: if jjy { "JST" } else { "UTC" },
        k: from,
    })
}

/// The marks' second of ten, where every tenth second is one and no other but the one after it as a minute starts.
fn marks(s: &[Second], mark: impl Fn(&Second) -> bool) -> Option<usize> {
    let at: Vec<bool> = s.iter().map(mark).collect();
    (0..10).find(|&m| {
        let tenth = (m..at.len()).step_by(10);
        let (n, all) = (tenth.clone().filter(|&k| at[k]).count(), tenth.count());
        let rest = at.iter().filter(|x| **x).count() - n;
        let twice = |k: usize| k > 0 && at[k] && at[k - 1];
        let starts = (0..at.len()).filter(|&k| twice(k) && (k + 9 - m) % 10 == 0).count();
        // (the first second may be a minute's: its mark before it not seen)
        let first = at[0] && m == 9;
        n >= MARKS && all - n <= all / 10 && rest <= starts + first as usize + at.len() / STRAY
    })
}

/// A line that is a radio clock's, or None: the stations it may be, its seconds, and the time of a minute's start.
pub fn read(edges: &[i64], initial: u8, rate: f64) -> Option<Value> {
    let span = (edges.last()? - edges[0]) as f64 / rate;
    if span < LEAST as f64 - 1.0 || !(FEW * span..=CHANGES * span).contains(&(edges.len() as f64)) {
        return None;
    }
    [true, false].into_iter().find_map(|up| {
        let s = seconds(&times_on(edges, initial, up, rate), rate);
        if s.len() < LEAST {
            return None;
        }
        let share = |f: &dyn Fn(&Second) -> bool| s.iter().filter(|x| f(x)).count() as f64 / s.len() as f64;
        if share(&|x| x.starts) < SHARE {
            return None;
        }
        let long = |x: &Second| x.on[..4].iter().all(|b| *b) && !x.on[6];
        let short = |x: &Second| x.on[0] && x.on[3..].iter().all(|b| !b);
        let (stations, minutes): (Vec<&str>, Vec<Minute>) = if share(&|x| x.on[6]) <= LONG {
            if share(&|x| short(x) || long(x) || !x.starts) < SHARE {
                return None;
            }
            let starts: Vec<usize> = (1..s.len()).filter(|&k| long(&s[k])).collect();
            let missed: Vec<usize> = (1..s.len()).filter(|&k| s[k].starts && !s[k - 1].starts).collect();
            if !s.iter().any(|x| x.on[1]) || s.iter().all(|x| x.on[1] || !x.starts) {
                return None;
            }
            // (which of the two: the one whose minutes read, else whose mark alone is seen; noise makes a few of either)
            let a: Vec<Minute> = starts.iter().filter_map(|&k| msf(&s, k)).collect();
            let b: Vec<Minute> = missed.iter().filter_map(|&k| dcf77(&s, k)).collect();
            match (a.len() + b.len(), starts.is_empty(), missed.is_empty()) {
                (1.., _, _) if a.len() >= b.len() => (vec!["MSF"], a),
                (1.., _, _) => (vec!["DCF77"], b),
                (_, false, true) => (vec!["MSF"], a),
                (_, true, false) => (vec!["DCF77"], b),
                _ => (vec!["DCF77", "MSF"], vec![]),
            }
        } else {
            let brief = |x: &Second| x.starts && x.on[0] && !x.on[3];
            let whole = |x: &Second| x.starts && x.on[6];
            let half = |x: &Second| x.starts && x.on[3] && !x.on[6];
            if share(&|x| (brief(x) || whole(x) || half(x)) && !x.on[9]) < SHARE {
                return None;
            }
            // (which of the two: the marks are the brief ones, or the long)
            let (jjy, m) = marks(&s, brief)
                .map(|m| (true, m))
                .or_else(|| marks(&s, whole).map(|m| (false, m)))?;
            let mark = |k: usize| if jjy { brief(&s[k]) } else { whole(&s[k]) };
            let minutes = ((m + 1) % 10..s.len())
                .step_by(10)
                .filter(|&k| mark(k))
                .filter_map(|k| by_the_year(&s, k, jjy))
                .collect();
            (vec![if jjy { "JJY" } else { "WWVB" }], minutes)
        };
        let mut d = json!({"does": "radio_clock", "stations": stations, "seconds": s.len()});
        // (minutes that disagree, one read wrong: what most of them say)
        let from = |m: &Minute| (m.day * 1440 + m.minute) as f64 - s[m.k].at / rate / 60.0;
        let agree = |m: &Minute| minutes.iter().filter(|o| (from(o) - from(m)).abs() < 0.1).count();
        if let Some(m) = minutes.iter().rev().max_by_key(|m| agree(m)) {
            let time = format!("{} {:02}:{:02}", date(m.day), m.minute / 60, m.minute % 60);
            d["time"] = json!(time);
            d["zone"] = json!(m.zone);
            d["time_s"] = json!((s[m.k].at / rate * 1e3).round() / 1e3);
            d["minutes"] = json!(agree(m));
        }
        Some(d)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The seconds' times on, in tenths ((from, for) each, none for a second without), as the line's changes at 1 kHz.
    fn line(s: &[Vec<(i64, i64)>]) -> Vec<i64> {
        let each = |(k, on): (usize, &Vec<(i64, i64)>)| -> Vec<i64> {
            let at = |t: i64| 300 + 1000 * k as i64 + 100 * t;
            on.iter().flat_map(|o| [at(o.0), at(o.0 + o.1)]).collect()
        };
        s.iter().enumerate().flat_map(each).collect()
    }

    /// A minute of bits, those of `ones` set.
    fn bits(ones: &[usize]) -> [bool; 60] {
        std::array::from_fn(|k| ones.contains(&k))
    }

    fn dcf(ones: &[usize]) -> Vec<Vec<(i64, i64)>> {
        let b = bits(ones);
        (0..60)
            .map(|k| if k == 59 { vec![] } else { vec![(0, 1 + b[k] as i64)] })
            .collect()
    }

    /// 2026-12-28 (a Monday) 10:45 CET, as sent in the minute before.
    const DCF: [usize; 18] = [18, 20, 21, 23, 27, 28, 33, 35, 39, 41, 42, 46, 49, 51, 52, 55, 5, 9];

    #[test]
    fn a_dcf77_tells_the_time_of_the_minute_after() {
        let mut s = dcf(&DCF);
        s.extend(dcf(&[]).into_iter().take(5));
        for (up, edges) in [(0, line(&s)), (1, line(&s))] {
            let d = read(&edges, up, 1000.0).unwrap();
            assert_eq!(d["stations"], json!(["DCF77"]), "{d}");
            assert_eq!(
                (&d["time"], &d["zone"]),
                (&json!("2026-12-28 10:45"), &json!("CET")),
                "{d}"
            );
            assert_eq!(d["time_s"], json!(60.3));
        }
        // (a parity wrong: the station, no time)
        let mut off = s.clone();
        off[22] = vec![(0, 2)];
        let d = read(&line(&off), 0, 1000.0).unwrap();
        assert_eq!((&d["stations"], &d["time"]), (&json!(["DCF77"]), &Value::Null));
        // (no minute's mark yet: which of the two is not told)
        let d = read(&line(&s[..30]), 0, 1000.0).unwrap();
        assert_eq!(d["stations"], json!(["DCF77", "MSF"]));
    }

    #[test]
    fn an_msf_tells_the_time_of_the_minute_after() {
        // 2026-12-28, Monday, 10:45: year 0010 0110, month 1 0010, day 10 1000, 001, hour 01 0000, minute 100 0101
        let a = [19, 22, 23, 25, 28, 30, 32, 38, 40, 45, 49, 51, 53, 54, 55, 56, 57, 58];
        let ones = |r: std::ops::RangeInclusive<usize>| a.iter().filter(|k| r.contains(k)).count();
        let (a60, mut b) = (bits(&a), [false; 60]);
        for (p, r) in [(54, 17..=24), (55, 25..=35), (56, 36..=38), (57, 39..=51)] {
            b[p] = ones(r) % 2 == 0;
        }
        let second = |k: usize| match (k, a60[k], b[k]) {
            (0, _, _) => vec![(0, 5)],
            (_, a, false) => vec![(0, 1 + a as i64)],
            (_, true, true) => vec![(0, 3)],
            (_, false, true) => vec![(0, 1), (2, 1)],
        };
        let s: Vec<_> = (0..75).map(|k| second(k % 60)).collect();
        let d = read(&line(&s), 0, 1000.0).unwrap();
        assert_eq!(d["stations"], json!(["MSF"]), "{d}");
        assert_eq!(
            (&d["time"], &d["zone"]),
            (&json!("2026-12-28 10:45"), &json!("GMT")),
            "{d}"
        );
    }

    /// A JJY's or a WWVB's minute: what is keyed for 0.2 s in one is for 0.8 s in the other.
    fn yearly(ones: &[usize], jjy: bool) -> Vec<Vec<(i64, i64)>> {
        let b = bits(ones);
        (0..60)
            .map(|k| match (k == 0 || k % 10 == 9, b[k]) {
                (true, _) => vec![(0, if jjy { 2 } else { 8 })],
                (_, true) => vec![(0, 5)],
                _ => vec![(0, if jjy { 8 } else { 2 })],
            })
            .collect()
    }

    #[test]
    fn a_jjy_and_a_wwvb_tell_the_time_of_their_minute() {
        // day 362 (2 hundreds and 1, 60, 2), 10:45; the hour's parity 1, the minute's 1; year 26, a Monday
        let jjy = [1, 6, 8, 13, 22, 23, 26, 27, 32, 36, 37, 43, 46, 47, 52];
        let wwvb = [1, 6, 8, 13, 22, 23, 26, 27, 32, 37, 47, 51, 52];
        for (ones, is, zone) in [(&jjy[..], "JJY", "JST"), (&wwvb[..], "WWVB", "UTC")] {
            // (from ten seconds before a minute's start)
            let minute = yearly(ones, is == "JJY");
            let mut s = minute[50..].to_vec();
            s.extend(minute);
            let d = read(&line(&s), 0, 1000.0).unwrap();
            assert_eq!(d["stations"], json!([is]), "{d}");
            assert_eq!(
                (&d["time"], &d["zone"]),
                (&json!("2026-12-28 10:45"), &json!(zone)),
                "{d}"
            );
            assert_eq!(d["time_s"], json!(10.3));
        }
    }

    #[test]
    fn other_lines_of_a_second_are_none() {
        let of = |f: &dyn Fn(i64) -> i64| -> Vec<Vec<(i64, i64)>> { (0..90).map(|k| vec![(0, f(k))]).collect() };
        // (a lamp's blink, two in turn, a hold that grows, a mark every fifth)
        for f in [
            &|_| 5,
            &|_| 1,
            &|k: i64| 5 + 3 * (k % 2),
            &|k: i64| 1 + k % 9,
            &|k: i64| if k % 5 == 0 { 2 } else { 8 },
        ] as [&dyn Fn(i64) -> i64; 5]
        {
            let d = read(&line(&of(f)), 0, 1000.0);
            assert!(d.is_none(), "{d:?}");
        }
    }

    #[test]
    fn dates() {
        for (y, m, d, n) in [
            (0, 1, 1, 10957),
            (24, 2, 29, 19782),
            (26, 12, 28, 20815),
            (99, 12, 31, 47481),
        ] {
            assert_eq!(days(y, m, d), Some(n));
            assert_eq!(date(n), format!("{}-{m:02}-{d:02}", 2000 + y));
        }
        assert_eq!((days(25, 2, 29), days(25, 13, 1), days(25, 1, 0)), (None, None, None));
        assert_eq!(weekday(20815), 1);
    }
}
