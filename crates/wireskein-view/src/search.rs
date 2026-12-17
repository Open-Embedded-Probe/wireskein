//! Search over the analysis items by words: all words must match an item. `key=value` compares a field (`0x..` or
//! a number as a number, else as text), `key>value` / `key<value` compare numbers; `nack`, `error` / `エラー` /
//! `誤り`, `warn` / `要確認` / `疑わしい`, `unread` / `未解読`, `write` / `書き込み`, `read` / `読み出し` match an item's state or direction; any
//! other word is looked for in the item's text. A word is folded to lower case; Japanese words are taken as they
//! are (no conversion is in progress when a query reaches here: the frontend sends it when its input is
//! committed).
//!
//! The hits are kept in order (claim, layer, row) and by layer (for a list to mark its rows), with their ticks for
//! the overview. Searching edges and glitches is in [`crate::measure`].

use crate::analysis::{Analysis, Layer, Rows};
use crate::ann::Status;
use serde_json::Value;
use std::collections::HashMap;

/// An item of the analysis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct ItemRef {
    pub claim: usize,
    pub layer: usize,
    pub row: usize,
}

/// The most hits kept in order (the count goes on).
pub const MAX_HITS: usize = 2_000_000;

/// A word of a query.
#[derive(Clone, Debug, PartialEq)]
pub enum Word {
    Field(String, String),
    Above(String, f64),
    Below(String, f64),
    Status(Status),
    Rw(&'static str),
    Text(String),
}

/// A number as a query writes it: 0x.., 0b.., or decimal.
pub fn num(s: &str) -> Option<f64> {
    if let Some(h) = s.strip_prefix("0x") {
        i64::from_str_radix(h, 16).ok().map(|v| v as f64)
    } else if let Some(b) = s.strip_prefix("0b") {
        i64::from_str_radix(b, 2).ok().map(|v| v as f64)
    } else {
        s.parse().ok()
    }
}

/// The words of a query.
pub fn words(q: &str) -> Vec<Word> {
    q.split_whitespace()
        .map(|w| {
            let lw = w.to_lowercase();
            if let Some((k, v)) = lw.split_once('=') {
                return Word::Field(k.into(), v.into());
            }
            if let Some((k, v)) = lw.split_once('>')
                && let Some(x) = num(v)
            {
                return Word::Above(k.into(), x);
            }
            if let Some((k, v)) = lw.split_once('<')
                && let Some(x) = num(v)
            {
                return Word::Below(k.into(), x);
            }
            match lw.as_str() {
                "nack" | "ナック" => Word::Status(Status::Note),
                "error" | "エラー" | "誤り" => Word::Status(Status::Error),
                "warn" | "要確認" | "疑わしい" => Word::Status(Status::Warn),
                "unread" | "未解読" | "読めない" => Word::Status(Status::Unread),
                "write" | "書き込み" | "書き" => Word::Rw("write"),
                "read" | "読み出し" | "読み" => Word::Rw("read"),
                _ => Word::Text(lw),
            }
        })
        .collect()
}

fn as_num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => num(&s.to_lowercase()),
        Value::Bool(b) => Some(*b as u8 as f64),
        _ => None,
    }
}

/// Whether an item (its row, its text, its status) matches every word.
pub fn matches(ws: &[Word], v: &Value, text: &str, status: Status) -> bool {
    ws.iter().all(|w| match w {
        Word::Field(k, want) => match v.get(k) {
            Some(Value::Number(n)) => num(want).is_some_and(|x| n.as_f64() == Some(x)),
            Some(Value::String(s)) => {
                let s = s.to_lowercase();
                s.contains(want.as_str()) || num(want).is_some_and(|x| num(&s) == Some(x))
            }
            Some(Value::Bool(b)) => {
                matches!(
                    (want.as_str(), b),
                    ("true" | "1" | "✓" | "yes", true) | ("false" | "0" | "×" | "no", false)
                )
            }
            _ => false,
        },
        Word::Above(k, x) => v.get(k).and_then(as_num).is_some_and(|n| n > *x),
        Word::Below(k, x) => v.get(k).and_then(as_num).is_some_and(|n| n < *x),
        Word::Status(s) => match s {
            Status::Note => status == Status::Note || text.contains("NACK"),
            Status::Unread => status == Status::Unread,
            _ => status >= *s && status != Status::Unread,
        },
        Word::Rw(rw) => v.get("rw").and_then(|x| x.as_str()) == Some(rw),
        Word::Text(t) => {
            text.to_lowercase().contains(t.as_str())
                || v.get("addr")
                    .and_then(|a| a.as_i64())
                    .is_some_and(|a| num(t) == Some(a as f64))
        }
    })
}

/// A search and its hits.
#[derive(Clone, Debug, Default)]
pub struct Search {
    pub query: String,
    pub hits: Vec<ItemRef>,
    /// all the hits counted (more than `hits` holds past MAX_HITS)
    pub count: usize,
    pub by_layer: HashMap<(usize, usize), Vec<usize>>,
    /// the hits' start ticks on each claim's coarsest layer (for the overview)
    pub ticks: Vec<i64>,
    /// the hit last gone to
    pub cur: Option<usize>,
}

impl Search {
    /// The search of `query` over an analysis (bits are not searched).
    pub fn run(query: &str, a: Option<&Analysis>) -> Search {
        let mut s = Search {
            query: query.into(),
            ..Default::default()
        };
        let ws = words(query);
        let Some(a) = a.filter(|_| !ws.is_empty()) else {
            return s;
        };
        for (ci, c) in a.claims.iter().enumerate() {
            for (li, l) in c.layers.iter().enumerate() {
                if matches!(l.rows, Rows::Bits(_)) {
                    continue;
                }
                let v = search_layer(&ws, l);
                for &i in &v {
                    s.count += 1;
                    if s.hits.len() < MAX_HITS {
                        s.hits.push(ItemRef {
                            claim: ci,
                            layer: li,
                            row: i,
                        });
                    }
                    if li == 0 && s.ticks.len() < 20_000 {
                        s.ticks.push(l.track.item(i).s);
                    }
                }
                if !v.is_empty() {
                    s.by_layer.insert((ci, li), v);
                }
            }
        }
        s
    }
    /// Whether a row of a layer is a hit.
    pub fn is_hit(&self, claim: usize, layer: usize, row: usize) -> bool {
        self.by_layer
            .get(&(claim, layer))
            .is_some_and(|v| v.binary_search(&row).is_ok())
    }
    /// The next (or previous) hit, in turn round; its place among the hits.
    pub fn step(&mut self, forward: bool) -> Option<ItemRef> {
        let n = self.hits.len();
        if n == 0 {
            return None;
        }
        let k = match self.cur {
            None => {
                if forward {
                    0
                } else {
                    n - 1
                }
            }
            Some(c) => {
                if forward {
                    (c + 1) % n
                } else {
                    (c + n - 1) % n
                }
            }
        };
        self.cur = Some(k);
        Some(self.hits[k])
    }
}

/// The rows of a layer that match.
pub fn search_layer(ws: &[Word], l: &Layer) -> Vec<usize> {
    (0..l.len())
        .filter(|&i| matches(ws, l.value(i).as_ref(), l.track.text(i), l.track.item(i).status))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn words_match_fields_states_and_text() {
        let v = json!({"addr": 80, "rw": "write", "addr_ack": false, "bytes": "0a"});
        let t = "W 0x50 0a NACK";
        let m = |q: &str| matches(&words(q), &v, t, Status::Note);
        assert!(m("addr=0x50 nack"));
        assert!(m("ADDR=80"));
        assert!(m("書き込み 0x50"));
        assert!(m("addr>0x40 addr<100"));
        assert!(!m("addr=0x48"));
        assert!(!m("read"));
        assert!(!m("エラー"));
        assert!(m("0a"));
        assert!(m("addr_ack=false"));
    }
}
