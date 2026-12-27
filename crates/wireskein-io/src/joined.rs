//! Tables saved at one time, a file a channel (an oscilloscope's `F0001CH1.CSV` and `F0001CH2.CSV`), as one CSV of all
//! their lines: apart, a bus on two of them cannot be read. The CSV is ours (`time_s,tick,...`), so whatever reads a
//! recording's bytes reads it. Python's `_engine.csvjoin` makes the same.

use crate::csv::{field, is_logic};
use crate::pyfmt::repr_f64;
use crate::table::{Read, read};

/// The part of a file's name before its last dot, without its folders.
fn stem(name: &str) -> &str {
    let n = name.rsplit(['/', '\\']).next().unwrap_or(name);
    n.rsplit_once('.').map_or(n, |(s, _)| s)
}

/// Whether a cut between two characters would part a word or a number.
fn inside(a: char, b: char) -> bool {
    a.is_alphabetic() && b.is_alphabetic() || a.is_ascii_digit() && b.is_ascii_digit()
}

/// How many characters all the names begin with, no word or number cut in two.
fn common(names: &[Vec<char>]) -> usize {
    let Some(first) = names.first() else { return 0 };
    let mut n = (0..first.len())
        .take_while(|&i| names.iter().all(|x| x.get(i) == Some(&first[i])))
        .count();
    while n > 0 && names.iter().any(|x| x.len() > n && inside(x[n - 1], x[n])) {
        n -= 1;
    }
    n
}

/// What the files' names have in common before what tells them apart, and that of each ("F0001CH", ["1", "2"]).
fn tails(names: &[&str]) -> (String, Vec<String>) {
    let all: Vec<Vec<char>> = names.iter().map(|n| stem(n).chars().collect()).collect();
    let n = common(&all);
    let back: Vec<Vec<char>> = all.iter().map(|x| x[n..].iter().rev().copied().collect()).collect();
    let m = common(&back);
    let each = back.iter().map(|x| x[m..].iter().rev().collect()).collect();
    (all.first().map_or(String::new(), |x| x[..n].iter().collect()), each)
}

/// The files' lines in one CSV, and its name. `sure`: they were named to be joined, so lines of one name are told
/// apart by their files; else only files that say they are a channel each are joined (their lines have names of their
/// own, or the files' names end in CH1, CH2, ...): two captures of one channel are as long as each other too.
pub fn csv(files: &[(&str, &str)], sure: bool) -> Result<(String, String), String> {
    let mut all: Vec<Read> = vec![];
    for (name, text) in files {
        let known = ["time_s,tick", "Time [s],", "Trigger [s],", ";"];
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let r = match known.iter().any(|k| text.starts_with(k)) {
            true => None,
            false => read(text).map_err(|e| format!("{name}: {e}"))?,
        };
        all.push(
            r.ok_or_else(|| format!("{name}: no table of numbers with their times first: only those are joined"))?,
        );
    }
    let Some(first) = all.first().filter(|_| all.len() > 1) else {
        return Err("one file: nothing to join".into());
    };
    let tick = first.tick_hz.1 as f64 / first.tick_hz.0 as f64;
    for (r, (name, _)) in all.iter().zip(files).skip(1) {
        if r.tick_hz != first.tick_hz || r.ticks != first.ticks || (r.start - first.start).abs() > tick {
            return Err(format!("{name}: its times are not those of {}", files[0].0));
        }
    }
    let (before, each) = tails(&files.iter().map(|f| f.0).collect::<Vec<_>>());
    let numbered = each
        .iter()
        .all(|t| !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit()));
    let channels = numbered && before.to_lowercase().ends_with("ch");
    let mut names: Vec<Vec<String>> = (all.iter())
        .map(|r| r.heads.iter().map(|h| h.0.clone()).collect())
        .collect();
    let mut seen = names.concat();
    seen.sort();
    if seen.windows(2).any(|w| w[0] == w[1]) {
        if !sure && !channels {
            return Err(format!("{}: a line of one name in two files", files[0].0));
        }
        for ((own, tail), (file, _)) in names.iter_mut().zip(&each).zip(files) {
            let by = match tail.as_str() {
                "" => stem(file).to_string(),
                t if numbered => format!("CH{t}"),
                t => t.trim_matches(|c: char| !c.is_alphanumeric()).to_string(),
            };
            match own.as_mut_slice() {
                [one] => *one = by,
                more => more.iter_mut().for_each(|n| *n = format!("{by} {n}")),
            }
        }
    }
    let mut out = String::from("time_s,tick");
    for (r, own) in all.iter().zip(&names) {
        for ((name, col), (_, unit)) in own.iter().zip(&r.cols).zip(&r.heads) {
            out.push(',');
            out += &field(&match is_logic(col) {
                true => name.clone(),
                false => format!("{name} ({unit})"),
            });
        }
    }
    out.push('\n');
    let (num, den) = (first.tick_hz.0 as f64, first.tick_hz.1 as f64);
    for (i, t) in first.ticks.iter().enumerate() {
        out += &format!("{},{t}", repr_f64(*t as f64 * den / num));
        for c in all.iter().flat_map(|r| &r.cols) {
            out.push(',');
            out += &c[i];
        }
        out.push('\n');
    }
    let shot = if channels { &before[..before.len() - 2] } else { &before };
    let shot = shot.trim_end_matches(|c: char| !c.is_alphanumeric());
    let shot = if shot.is_empty() { stem(files[0].0) } else { shot };
    Ok((format!("{shot}.csv"), out))
}

/// What stands around the last "CH1", "CH2", ... of a file's name: the same in the files of one shot.
type Shot = (String, String);

/// A recording of the files opened together: the files' places in the list and, joined, its CSV's name and text.
pub type Together = (Vec<usize>, Option<(String, String)>);

/// The shot a file is of, by its name (None: no such word).
fn shot(name: &str) -> Option<Shot> {
    let s = name.rsplit_once('.').map_or(name, |x| x.0).to_ascii_lowercase();
    s.rmatch_indices("ch").find_map(|(i, _)| {
        let after = &s[i + 2..];
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        let word = s[..i].chars().next_back().is_none_or(|c| !c.is_alphabetic());
        (digits > 0 && word).then(|| (s[..i].to_string(), after[digits..].to_string()))
    })
}

/// Files opened together, by the recordings they are: those that are a channel each of one time (`csv`, not `sure`)
/// are one. In the order of their first files.
pub fn together(files: &[(&str, &[u8])]) -> Vec<Together> {
    let table = |(n, b): &(&str, &[u8])| n.to_lowercase().ends_with(".csv") && crate::table::looks_like(b);
    let mut groups: Vec<(Option<Option<Shot>>, Vec<usize>)> = vec![];
    for (i, f) in files.iter().enumerate() {
        // (None: no table, on its own)
        let key = table(f).then(|| shot(f.0));
        match groups.iter_mut().find(|g| key.is_some() && g.0 == key) {
            Some(g) => g.1.push(i),
            None => groups.push((key, vec![i])),
        }
    }
    let mut out = vec![];
    for (_, mut of) in groups {
        of.sort_by_key(|&i| files[i].0);
        let texts: Vec<_> = of
            .iter()
            .map(|&i| (files[i].0, String::from_utf8_lossy(files[i].1)))
            .collect();
        let texts: Vec<(&str, &str)> = texts.iter().map(|(n, t)| (*n, t.as_ref())).collect();
        match csv(&texts, false) {
            Ok(one) => out.push((of, Some(one))),
            Err(_) => out.extend(of.into_iter().map(|i| (vec![i], None))),
        }
    }
    out.sort_by_key(|(of, _)| of.iter().min().copied());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "Time,CH1\n0,0.5\n0.001,3.25\n0.002,3.0\n";
    const B: &str = "Time,CH2\n0,3.25\n0.001,3.25\n0.002,0.125\n";

    #[test]
    fn a_file_a_channel_is_one_recording() {
        let (name, text) = csv(&[("F0001CH1.CSV", A), ("F0001CH2.CSV", B)], false).unwrap();
        assert_eq!(name, "F0001.csv");
        assert_eq!(
            text,
            "time_s,tick,CH1 (V),CH2 (V)\n0.0,0,0.5,3.25\n0.001,1,3.25,3.25\n0.002,2,3.0,0.125\n"
        );
        let c = crate::csv::read(&text).unwrap();
        assert_eq!((c.tick_hz, c.parts[0].analog.len()), ((1000, 1), 2));
        // the files say which channel each is, where the lines do not
        let (_, text) = csv(&[("a/F0001CH1.CSV", A), ("a/F0001CH3.CSV", A)], false).unwrap();
        assert!(text.starts_with("time_s,tick,CH1 (V),CH3 (V)\n"));
    }

    #[test]
    fn two_captures_of_a_channel_are_two() {
        assert!(csv(&[("F0001CH1.CSV", A), ("F0002CH1.CSV", A)], false).is_err());
        // asked to be joined: told apart by their files
        let (_, text) = csv(&[("bus SCL.csv", A), ("bus SDA.csv", A)], true).unwrap();
        assert!(text.starts_with("time_s,tick,SCL (V),SDA (V)\n"));
        for (other, why) in [
            ("Time,CH2\n0,1.5\n0.001,2\n", "its times are not those of a.csv"),
            (
                "Time,CH2\n5,1.5\n5.001,2\n5.002,3\n",
                "its times are not those of a.csv",
            ),
            ("time_s,tick,A\n0,0,1\n1,1,0\n", "no table of numbers"),
            ("hello\n", "no table of numbers"),
        ] {
            let e = csv(&[("a.csv", A), ("b.csv", other)], true).unwrap_err();
            assert!(e.starts_with("b.csv: ") && e.contains(why), "{e}");
        }
    }

    #[test]
    fn files_opened_together_by_their_shots() {
        let files = [
            "F0001CH1.CSV",
            "F0002CH1.CSV",
            "x.sr",
            "F0001CH2.CSV",
            "F0002CH2.CSV",
            "F0003CH1.CSV",
        ];
        let files: Vec<(&str, &[u8])> = files.iter().map(|n| (*n, A.as_bytes())).collect();
        let got: Vec<(Vec<usize>, Option<String>)> = (together(&files).into_iter())
            .map(|(of, one)| (of, one.map(|o| o.0)))
            .collect();
        let one = |n: &str| Some(n.to_string());
        assert_eq!(
            got,
            [
                (vec![0, 3], one("F0001.csv")),
                (vec![1, 4], one("F0002.csv")),
                (vec![2], None),
                (vec![5], None)
            ]
        );
        // named as one likes: by the names of their lines
        let own: [(&str, &[u8]); 2] = [("clock.csv", A.as_bytes()), ("data.csv", B.as_bytes())];
        assert_eq!(together(&own).len(), 1);
        let same: [(&str, &[u8]); 2] = [("before.csv", A.as_bytes()), ("after.csv", A.as_bytes())];
        assert_eq!(together(&same).len(), 2);
    }

    #[test]
    fn what_tells_the_names_apart() {
        for (names, before, each) in [
            (["F0001CH1.CSV", "F0001CH2.CSV"], "F0001CH", ["1", "2"]),
            (["SCL.csv", "SDA.csv"], "", ["SCL", "SDA"]),
            (["x_CH1_a.csv", "x_CH12_a.csv"], "x_CH", ["1", "12"]),
            (["wave.csv", "wave2.csv"], "wave", ["", "2"]),
        ] {
            assert_eq!(tails(&names), (before.to_string(), each.map(String::from).to_vec()));
        }
    }
}
