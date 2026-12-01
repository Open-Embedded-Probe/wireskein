//! A results list's model, apart from the waveform: one claim's one layer as rows, its columns (some hidden), a
//! filter (the search's words), a sort, whether it follows the waveform's choice, the radix of its values. A
//! session holds as many lists as are open.
//!
//! The rows a list shows are worked out when something they depend on changes (the analysis, the filter, the
//! sort); a frontend asks only for the rows in view ([`crate::Session::list_rows`]), so a list of millions of rows
//! costs what is on screen.

use crate::analysis::{Analysis, Layer};
use crate::layout::Radix;
use crate::search;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A list's id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ListId(pub u32);

/// The columns every list starts with.
pub const FIXED: [&str; 3] = ["#", "time", "duration"];

/// A list's model.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ListModel {
    pub id: ListId,
    pub claim: usize,
    pub layer: usize,
    /// columns not shown
    pub hidden: Vec<String>,
    /// only the rows these words match (`search::words`)
    pub filter: String,
    /// sorted by a column (None: in time), descending or not
    pub sort: Option<(String, bool)>,
    /// moves to the item chosen elsewhere (the waveform, another list)
    pub follow: bool,
    /// the radix of its values (None: the layout's)
    pub radix: Option<Radix>,
    /// the row a frontend should bring into view (an index of the rows shown), taken by it
    #[serde(skip)]
    pub scroll_to: Option<usize>,
    #[serde(skip)]
    rows: Option<Vec<usize>>,
}

impl ListModel {
    pub fn new(id: ListId) -> Self {
        ListModel {
            id,
            claim: 0,
            layer: 0,
            hidden: vec![],
            filter: String::new(),
            sort: None,
            follow: true,
            radix: None,
            scroll_to: None,
            rows: None,
        }
    }
    /// The rows are to be worked out again.
    pub fn invalidate(&mut self) {
        self.rows = None;
    }
    /// The layer it shows (None when the analysis has no such one).
    pub fn layer<'a>(&self, a: &'a Analysis) -> Option<&'a Layer> {
        a.layer(self.claim, self.layer)
    }
    /// Its columns shown: the fixed ones, then the layer's not hidden.
    pub fn columns(&self, a: &Analysis) -> Vec<String> {
        let mut out: Vec<String> = FIXED.iter().map(|s| s.to_string()).collect();
        if let Some(l) = self.layer(a) {
            out.extend(l.columns.iter().filter(|c| !self.hidden.contains(c)).cloned());
        }
        out
    }
    /// The layer's rows it shows, in its order (filtered, sorted).
    pub fn rows(&mut self, a: &Analysis) -> &[usize] {
        if self.rows.is_none() {
            self.rows = Some(self.work_out(a));
        }
        self.rows.as_deref().unwrap_or(&[])
    }
    fn work_out(&self, a: &Analysis) -> Vec<usize> {
        let Some(l) = self.layer(a) else { return vec![] };
        let ws = search::words(&self.filter);
        let mut rows: Vec<usize> = if ws.is_empty() {
            (0..l.len()).collect()
        } else {
            search::search_layer(&ws, l)
        };
        if let Some((col, desc)) = &self.sort {
            let key = |i: usize| -> SortKey {
                match col.as_str() {
                    "#" | "time" => SortKey::Num(l.track.item(i).s as f64),
                    "duration" => SortKey::Num((l.track.item(i).e - l.track.item(i).s) as f64),
                    c => match l.value(i).get(c) {
                        Some(Value::Number(n)) => SortKey::Num(n.as_f64().unwrap_or(0.0)),
                        Some(Value::Bool(b)) => SortKey::Num(*b as u8 as f64),
                        Some(Value::String(s)) => SortKey::Text(s.clone()),
                        Some(x) => SortKey::Text(x.to_string()),
                        None => SortKey::None,
                    },
                }
            };
            let mut keyed: Vec<(SortKey, usize)> = rows.iter().map(|&i| (key(i), i)).collect();
            keyed.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            if *desc {
                keyed.reverse();
            }
            rows = keyed.into_iter().map(|(_, i)| i).collect();
        }
        rows
    }
    /// Where a row of the layer is among the rows shown.
    pub fn position_of(&mut self, a: &Analysis, row: usize) -> Option<usize> {
        let sorted = self.sort.is_some();
        let rows = self.rows(a);
        if sorted {
            rows.iter().position(|&r| r == row)
        } else {
            rows.binary_search(&row).ok()
        }
    }
}

/// A cell's key to sort by: none first, then numbers, then text.
#[derive(Debug)]
enum SortKey {
    None,
    Num(f64),
    Text(String),
}

impl SortKey {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        use SortKey::*;
        match (self, o) {
            (Num(a), Num(b)) => a.total_cmp(b),
            (Text(a), Text(b)) => a.cmp(b),
            (a, b) => a.rank().cmp(&b.rank()),
        }
    }
    fn rank(&self) -> u8 {
        match self {
            SortKey::None => 0,
            SortKey::Num(_) => 1,
            SortKey::Text(_) => 2,
        }
    }
}

/// The columns whose numbers are values (written in the radix); others are written as numbers.
pub const VALUE_COLUMNS: [&str; 8] = ["addr", "id", "reg", "data", "value", "byte", "cmd", "word"];

/// A cell's text: a row's column in the radix (values), ✓ / × for booleans, long values cut.
pub fn cell(v: &Value, col: &str, radix: Radix) -> String {
    match v.get(col) {
        None => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => {
            if VALUE_COLUMNS.contains(&col)
                && let Some(i) = n.as_u64()
            {
                let bits = if i > 0xffff {
                    32
                } else if i > 0xff {
                    16
                } else {
                    8
                };
                radix.format(i, bits)
            } else {
                n.to_string()
            }
        }
        Some(Value::Bool(b)) => if *b { "✓" } else { "×" }.into(),
        Some(Value::Null) => "–".into(),
        Some(x) => {
            let s = x.to_string();
            if s.chars().count() > 40 {
                format!("{}…", s.chars().take(40).collect::<String>())
            } else {
                s
            }
        }
    }
}
