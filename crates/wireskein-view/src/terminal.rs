//! A terminal: the text a bus carried, as the lines a terminal would have shown, each with its time. One claim's
//! characters (a UART's `chars`, or any layer of byte values), or an upper reading of a pair of them (SCPI's
//! commands and answers, a protocol of one's own on a UART pair: both lines in time, each marked by its side). Text
//! is cut at its newlines; bytes that are mostly not text (Modbus RTU and the like) are cut at silences of more than
//! 3.5 characters and shown in hex. A session holds as many terminals as are open (`Command::AddTerminal`); a
//! frontend asks only for the rows in view ([`crate::Session::terminal_rows`]).

use crate::Tick;
use crate::analysis::{Analysis, Claim, Rows};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A terminal's id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct TermId(pub u32);

/// What a terminal shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TermSource {
    /// a claim's characters (an index of the analysis's claims)
    Claim(usize),
    /// an upper reading of two lines (an index of the analysis's relations): both claims' characters in time
    Relation(usize),
}

/// A line of a terminal.
#[derive(Clone, Debug, PartialEq)]
pub struct TermLine {
    /// its first character's start and its last one's end
    pub s: Tick,
    pub e: Tick,
    pub bytes: Vec<u8>,
    /// the side it came from (0: a claim's own line, a pair's first; 1: a pair's second)
    pub side: u8,
    /// a character of it failed its check (framing, parity)
    pub error: bool,
    /// ended by a newline (text) or a silence (hex); false: the part ended first
    pub complete: bool,
}

impl TermLine {
    /// Its text: printable ASCII as it is, a tab as spaces, any other byte as \xNN.
    pub fn text(&self, hex: bool) -> String {
        if hex {
            return self
                .bytes
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<Vec<_>>()
                .join(" ");
        }
        let mut s = String::with_capacity(self.bytes.len());
        for &b in &self.bytes {
            match b {
                0x20..=0x7e => s.push(b as char),
                b'\t' => s.push_str("    "),
                b'\r' => {}
                x => s.push_str(&format!("\\x{x:02x}")),
            }
        }
        s
    }
}

/// A row of a terminal as a frontend shows it (`Session::terminal_rows`).
#[derive(Clone, Debug, PartialEq)]
pub struct TermRow {
    /// its place among the rows shown
    pub row: usize,
    /// its line (an index of the terminal's lines)
    pub line: usize,
    /// its start under the time base
    pub time: String,
    pub text: String,
    pub side: u8,
    pub error: bool,
    pub complete: bool,
    pub selected: bool,
}

/// A terminal's model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TerminalModel {
    pub id: TermId,
    /// what it shows (None: the first source the analysis has)
    pub source: Option<TermSource>,
    /// only the lines with these words (any case)
    pub filter: String,
    /// scrolls to the time the waveform shows (its centre) as it moves, and to the item chosen elsewhere
    pub follow: bool,
    /// in hex, cut at silences (None: as the bytes are, text when they are mostly text)
    pub hex: Option<bool>,
    /// the line chosen (an index of its lines)
    pub selected: Option<usize>,
    /// the results list whose text view it is (`ListModel::text`): it shows that list's bus, has no choice of a
    /// source of its own, and is not a panel of its own. None: a terminal opened by itself
    #[serde(default)]
    pub of_list: Option<crate::list::ListId>,
    /// the row a frontend should bring into view (an index of the rows shown), taken by it
    #[serde(skip)]
    pub scroll_to: Option<usize>,
    /// its lines (worked out when the analysis or the cut changes) and those shown (the filter's)
    #[serde(skip)]
    pub(crate) lines: Option<(Arc<Vec<TermLine>>, bool)>,
    #[serde(skip)]
    pub(crate) rows: Option<Arc<Vec<usize>>>,
    /// the view's centre the last scroll followed
    #[serde(skip)]
    pub(crate) followed: Option<Tick>,
}

impl TerminalModel {
    pub fn new(id: TermId, source: Option<TermSource>) -> Self {
        TerminalModel {
            id,
            source,
            filter: String::new(),
            follow: true,
            hex: None,
            selected: None,
            of_list: None,
            scroll_to: None,
            lines: None,
            rows: None,
            followed: None,
        }
    }
    /// Its lines and rows are to be worked out again.
    pub fn invalidate(&mut self) {
        self.lines = None;
        self.rows = None;
        self.selected = None;
    }
    /// The source it shows in an analysis: its own, else the first there is.
    pub fn source_in(&self, a: &Analysis) -> Option<TermSource> {
        let all = sources(a);
        match self.source {
            Some(s) if all.iter().any(|(x, _)| *x == s) => Some(s),
            Some(_) => None,
            None => all.first().map(|(s, _)| *s),
        }
    }
    /// Its lines, and whether they are in hex.
    pub fn lines(&mut self, a: &Analysis) -> (Arc<Vec<TermLine>>, bool) {
        if self.lines.is_none() {
            let src = self.source_in(a);
            let chars = src.map(|s| chars_of(a, s)).unwrap_or_default();
            let hex = self.hex.unwrap_or_else(|| !mostly_text(&chars));
            self.lines = Some((Arc::new(cut(&chars, hex)), hex));
            self.rows = None;
        }
        self.lines.clone().unwrap_or_default()
    }
    /// The lines it shows (an index of its lines each), the filter's.
    pub fn rows(&mut self, a: &Analysis) -> Arc<Vec<usize>> {
        let (lines, hex) = self.lines(a);
        if self.rows.is_none() {
            let words: Vec<String> = self.filter.split_whitespace().map(|w| w.to_lowercase()).collect();
            let rows = if words.is_empty() {
                (0..lines.len()).collect()
            } else {
                lines
                    .iter()
                    .enumerate()
                    .filter(|(_, l)| {
                        let t = l.text(hex).to_lowercase();
                        words.iter().all(|w| t.contains(w.as_str()))
                    })
                    .map(|(i, _)| i)
                    .collect()
            };
            self.rows = Some(Arc::new(rows));
        }
        self.rows.clone().unwrap_or_default()
    }
    /// The row of the line at or before tick t (the first when none is before it).
    pub fn row_at(&mut self, a: &Analysis, t: Tick) -> Option<usize> {
        let (lines, _) = self.lines(a);
        let rows = self.rows(a);
        if rows.is_empty() {
            return None;
        }
        let k = rows.partition_point(|&i| lines[i].s <= t);
        Some(k.saturating_sub(1))
    }
}

/// The terminals an analysis can show: each claim with characters, and each relation of two lines whose claims
/// are both there; with a title ("uart (data=TX)", "scpi (tx=TX rx=RX)").
pub fn sources(a: &Analysis) -> Vec<(TermSource, String)> {
    let mut out = vec![];
    for (i, c) in a.claims.iter().enumerate() {
        if char_layer(c).is_some() {
            out.push((TermSource::Claim(i), c.title()));
        }
    }
    for (k, r) in a.relations.iter().enumerate() {
        if relation_claims(a, k).is_some() {
            let roles: Vec<String> = r["roles"]
                .as_object()
                .map(|o| {
                    o.iter()
                        .map(|(k, v)| format!("{k}={}", v.as_str().unwrap_or("?")))
                        .collect()
                })
                .unwrap_or_default();
            let p = r["protocol"].as_str().unwrap_or("?");
            out.push((TermSource::Relation(k), format!("{p} ({})", roles.join(" "))));
        }
    }
    out
}

/// The layer of a claim's characters: one named `chars`, else the first whose rows have byte values, else a UART's
/// `bytes` (all it has when it is read as given, or in pieces).
fn char_layer(c: &Claim) -> Option<usize> {
    let has = |l: &crate::analysis::Layer, names: &[&str]| {
        matches!(l.rows, Rows::Json(_))
            && l.columns.iter().any(|x| names.contains(&x.as_str()))
            && (0..l.len().min(64)).all(|i| byte_of(&l.value(i)).is_some())
    };
    let values = |l: &crate::analysis::Layer| has(l, &["value", "byte"]);
    c.layers
        .iter()
        .position(|l| l.name == "chars" && values(l))
        .or_else(|| c.layers.iter().position(values))
        .or_else(|| {
            let bytes = |l: &crate::analysis::Layer| l.name == "bytes" && has(l, &["hex"]);
            c.layers.iter().position(bytes).filter(|_| c.protocol == "uart")
        })
}

/// A row's one byte: a number, or two digits of hex.
fn byte_of(v: &serde_json::Value) -> Option<u8> {
    if let Some(x) = v.get("value").or_else(|| v.get("byte")) {
        return u8::try_from(x.as_u64()?).ok();
    }
    let h = v.get("hex")?.as_str().filter(|h| h.len() == 2)?;
    u8::from_str_radix(h, 16).ok()
}

/// The claims of a relation's two lines (its roles' lines, in its roles' order), when both are claims with
/// characters.
fn relation_claims(a: &Analysis, k: usize) -> Option<(usize, usize)> {
    let r = a.relations.get(k)?;
    let roles = r["roles"].as_object()?;
    // the one who asks first (a controller's `tx`), then the other
    let lines: Vec<&str> = match (
        roles.get("tx").and_then(|v| v.as_str()),
        roles.get("rx").and_then(|v| v.as_str()),
    ) {
        (Some(a), Some(b)) => vec![a, b],
        _ => roles.values().filter_map(|v| v.as_str()).collect(),
    };
    if lines.len() != 2 {
        return None;
    }
    let of = |line: &str| {
        a.claims
            .iter()
            .position(|c| c.roles.iter().any(|(_, l)| l == line) && c.roles.len() == 1 && char_layer(c).is_some())
    };
    Some((of(lines[0])?, of(lines[1])?))
}

/// A character: its start, its byte, its side, whether its check failed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Char {
    pub s: Tick,
    pub byte: u8,
    pub side: u8,
    pub error: bool,
}

fn claim_chars(c: &Claim, side: u8) -> Vec<Char> {
    let Some(li) = char_layer(c) else { return vec![] };
    let l = &c.layers[li];
    (0..l.len())
        .filter_map(|i| {
            let v = l.value(i);
            Some(Char {
                s: l.track.item(i).s,
                byte: byte_of(&v)?,
                side,
                error: v.get("ok") == Some(&serde_json::Value::Bool(false))
                    || crate::analysis::status_of(&v) == crate::ann::Status::Error,
            })
        })
        .collect()
}

/// A source's characters in time.
pub fn chars_of(a: &Analysis, src: TermSource) -> Vec<Char> {
    match src {
        TermSource::Claim(i) => a.claims.get(i).map(|c| claim_chars(c, 0)).unwrap_or_default(),
        TermSource::Relation(k) => {
            let Some((x, y)) = relation_claims(a, k) else {
                return vec![];
            };
            let mut v = claim_chars(&a.claims[x], 0);
            v.extend(claim_chars(&a.claims[y], 1));
            v.sort_by_key(|c| (c.s, c.side));
            v
        }
    }
}

/// Whether the bytes are mostly text (printable, tabs and line ends: 9 in 10 or more).
pub fn mostly_text(chars: &[Char]) -> bool {
    if chars.is_empty() {
        return true;
    }
    let p = chars
        .iter()
        .filter(|c| matches!(c.byte, 0x20..=0x7e | b'\t' | b'\r' | b'\n'))
        .count();
    p * 10 >= chars.len() * 9
}

/// A character's ticks on a side: the shortest gap between two of its characters (back to back), at least 1.
fn char_ticks(chars: &[Char], side: u8) -> Tick {
    let mut best = Tick::MAX;
    let mut last: Option<Tick> = None;
    for c in chars.iter().filter(|c| c.side == side).take(4096) {
        if let Some(l) = last
            && c.s > l
        {
            best = best.min(c.s - l);
        }
        last = Some(c.s);
    }
    if best == Tick::MAX { 1 } else { best.max(1) }
}

/// The characters cut into lines, each side on its own (a pair's lines interleaved by their start): text at its
/// newlines, hex at silences of more than 3.5 characters.
pub fn cut(chars: &[Char], hex: bool) -> Vec<TermLine> {
    let mut out: Vec<TermLine> = vec![];
    for side in 0..2u8 {
        let cs = char_ticks(chars, side);
        let mut cur: Option<TermLine> = None;
        let mut last_s: Tick = 0;
        for c in chars.iter().filter(|c| c.side == side) {
            if hex && let Some(l) = cur.take() {
                if (c.s - last_s) as f64 > 4.5 * cs as f64 {
                    out.push(TermLine { complete: true, ..l });
                } else {
                    cur = Some(l);
                }
            }
            let l = cur.get_or_insert_with(|| TermLine {
                s: c.s,
                e: c.s + cs,
                bytes: vec![],
                side,
                error: false,
                complete: false,
            });
            last_s = c.s;
            l.e = c.s + cs;
            l.error |= c.error;
            if !hex && c.byte == b'\n' {
                let mut l = cur.take().unwrap_or_else(|| unreachable!());
                l.complete = true;
                out.push(l);
                continue;
            }
            l.bytes.push(c.byte);
        }
        if let Some(l) = cur {
            out.push(TermLine { complete: hex, ..l });
        }
    }
    out.sort_by_key(|l| (l.s, l.side));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(side: u8, t0: Tick, text: &[u8]) -> Vec<Char> {
        text.iter()
            .enumerate()
            .map(|(k, &b)| Char {
                s: t0 + 10 * k as Tick,
                byte: b,
                side,
                error: false,
            })
            .collect()
    }

    #[test]
    fn text_cut_at_newlines_and_a_pair_interleaved() {
        let mut c = chars(0, 0, b"*IDN?\r\nVOLT 5\n");
        c.extend(chars(1, 100, b"ACME,1\r\nrest"));
        c.sort_by_key(|x| x.s);
        assert!(mostly_text(&c));
        let ls = cut(&c, false);
        let t: Vec<(String, u8, bool)> = ls.iter().map(|l| (l.text(false), l.side, l.complete)).collect();
        assert_eq!(
            t,
            [
                ("*IDN?".into(), 0, true),
                ("VOLT 5".into(), 0, true),
                ("ACME,1".into(), 1, true),
                ("rest".into(), 1, false)
            ]
        );
        assert_eq!((ls[0].s, ls[0].e), (0, 70));
    }

    #[test]
    fn bytes_cut_at_silences_in_hex() {
        let mut c = chars(0, 0, &[1, 3, 0, 0, 0, 1, 0x84, 0x0a]);
        c.extend(chars(0, 500, &[1, 3, 2, 0, 7]));
        assert!(!mostly_text(&c));
        let ls = cut(&c, true);
        assert_eq!(ls.len(), 2);
        assert_eq!(ls[0].text(true), "01 03 00 00 00 01 84 0a");
        assert!(ls[0].complete && ls[1].complete);
        assert_eq!(
            TermLine {
                bytes: vec![b'a', 0x01, b'\t'],
                ..ls[0].clone()
            }
            .text(false),
            "a\\x01    "
        );
    }
}
