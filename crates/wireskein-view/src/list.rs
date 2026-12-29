//! A results list's model, apart from the waveform: one claim's one layer as rows, its columns (some hidden), a
//! filter (the search's words), a sort, whether it follows the waveform's choice, the radix of its values. A
//! session holds as many lists as are open.
//!
//! The rows a list shows are worked out when something they depend on changes (the analysis, the filter, the
//! sort); a frontend asks only for the rows in view ([`crate::Session::list_rows`]), so a list of millions of rows
//! costs what is on screen. The cells' texts of the rows asked for are kept ([`CellCache`]) until something they
//! are written from changes (the rows worked out again, the columns, the radix, the time axis), so a list drawn
//! every frame writes its texts once.

use crate::analysis::{Analysis, Layer};
use crate::layout::Radix;
use crate::search;
use crate::time::{TimeAxis, fmt_time};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// The rows' generations: every working out of a list's rows a new one (any list's), so cells kept for rows before
/// are never taken for those after.
static ROWS_GENERATION: AtomicU64 = AtomicU64::new(1);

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
    /// its bus is read as text (the bytes run together, in the terminal the list owns: `Session::list_terminal`)
    /// and not as a table of rows; a bus whose reading has no bytes is shown as a table all the same
    /// (`ListPick::text`)
    #[serde(default)]
    pub text: bool,
    /// the row a frontend should bring into view (an index of the rows shown), taken by it
    #[serde(skip)]
    pub scroll_to: Option<usize>,
    /// the bus chosen for it that the reading in place has not (its place, its layer's and the columns not shown,
    /// `follow`): shown again once a reading has it, another meanwhile
    #[serde(skip)]
    pub(crate) away: Option<(usize, usize, Vec<String>)>,
    /// the rows shown (shared: a clone of the model does not copy them), and their generation
    #[serde(skip)]
    rows: Option<Arc<Vec<usize>>>,
    #[serde(skip)]
    rows_gen: u64,
    /// the cells' texts written so far for the rows shown
    #[serde(skip)]
    pub(crate) cells: CellCache,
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
            text: false,
            scroll_to: None,
            away: None,
            rows: None,
            rows_gen: 0,
            cells: CellCache::default(),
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
        self.shared_rows(a);
        self.rows.as_deref().map(|r| r.as_slice()).unwrap_or(&[])
    }
    /// The rows it shows, shared, with their generation (a new one each time they are worked out).
    pub(crate) fn shared_rows(&mut self, a: &Analysis) -> (Arc<Vec<usize>>, u64) {
        if self.rows.is_none() {
            self.rows = Some(Arc::new(self.work_out(a)));
            self.rows_gen = ROWS_GENERATION.fetch_add(1, Ordering::Relaxed);
        }
        (self.rows.clone().unwrap_or_default(), self.rows_gen)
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

/// What a list's cells are written from: the rows' generation, the columns shown, the radix, the time axis.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CellsKey {
    pub rows_gen: u64,
    pub columns: Vec<String>,
    pub radix: Radix,
    pub axis: crate::time::TimeAxis,
}

/// The cells' texts written for a list's rows (by their place among the rows shown), kept while their key holds.
/// Not part of the model's state: a clone starts empty and any two compare equal.
#[derive(Debug, Default)]
pub(crate) struct CellCache {
    key: Option<CellsKey>,
    /// which of the key's columns hold bytes (`holds_bytes`)
    bytes: Arc<[bool]>,
    cells: HashMap<usize, Arc<[String]>>,
}

/// The rows' cells kept at most (a list scrolled through many is written again past it).
const CELLS_KEPT: usize = 4096;

impl CellCache {
    /// The cells kept for `key` (those for another key let go).
    pub fn keyed(&mut self, key: CellsKey, l: &Layer) -> &mut Self {
        if self.key.as_ref() != Some(&key) {
            self.bytes = key.columns.iter().map(|c| holds_bytes(l, c)).collect();
            self.key = Some(key);
            self.cells.clear();
        }
        self
    }
    pub fn bytes(&self) -> Arc<[bool]> {
        self.bytes.clone()
    }
    /// The cells of the row at `pos`, written by `make` unless kept.
    pub fn get_or_make(&mut self, pos: usize, make: impl FnOnce() -> Vec<String>) -> Arc<[String]> {
        if let Some(c) = self.cells.get(&pos) {
            return c.clone();
        }
        if self.cells.len() >= CELLS_KEPT {
            self.cells.clear();
        }
        let c: Arc<[String]> = make().into();
        self.cells.insert(pos, c.clone());
        c
    }
}

impl Clone for CellCache {
    fn clone(&self) -> Self {
        CellCache::default()
    }
}

impl PartialEq for CellCache {
    fn eq(&self, _: &Self) -> bool {
        true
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

/// A column's name as its heading and the choice of columns say it: the same words in both.
pub fn column_title(col: &str, lang: crate::text::Lang) -> String {
    use crate::text::{field_title, tr};
    match col {
        "#" => tr("col.index", lang).into(),
        "time" => tr("col.time", lang).into(),
        "duration" => tr("col.duration", lang).into(),
        c => field_title(c, lang).unwrap_or(c).into(),
    }
}

impl crate::Session {
    /// `column_title` in the session's language; a column of a line (a clocked bus's transfers) by the name the bus's
    /// lines go by (`Layout::made_of`).
    pub fn column_title(&self, col: &str) -> String {
        column_title(self.layout.made_of(col).unwrap_or(col), self.lang)
    }
}

/// The rows looked at to tell what a column holds.
const LOOKED_AT: usize = 64;

/// Whether a column of `l` holds bytes as a string of hex ("1980"): each of its first rows' is one, and one of them at
/// least is not empty. (Not a text, nor a panel's pixels, a letter each: "BBBB" is four blue ones.)
pub fn holds_bytes(l: &Layer, col: &str) -> bool {
    let mut some = false;
    for i in 0..l.len().min(LOOKED_AT) {
        match l.value(i).get(col) {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) if s.is_empty() => {}
            Some(Value::String(s)) if s.len() % 2 == 0 && s.bytes().all(|b| b.is_ascii_hexdigit()) => some = true,
            _ => return false,
        }
    }
    some && !["text", "upper", "lower"].contains(&col)
}

/// Whether the radix changes what a column of `l` shows: a value's number, or bytes.
pub fn in_radix(l: &Layer, col: &str) -> bool {
    holds_bytes(l, col)
        || VALUE_COLUMNS.contains(&col)
            && (0..l.len().min(LOOKED_AT)).any(|i| l.value(i).get(col).is_some_and(Value::is_u64))
}

/// Bytes given as a string of hex ("1980") written in the radix, one by one: "19 80", "25 128"; as ASCII run together,
/// what is no character as \\x19. No more than `most` of them, "…" after.
pub fn bytes_text(hex: &str, radix: Radix, most: usize) -> String {
    let bytes = (0..hex.len() / 2).filter_map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok());
    let one = |b: u8| match radix {
        Radix::Hex => format!("{b:02x}"),
        Radix::Dec => b.to_string(),
        Radix::Bin => format!("{b:08b}"),
        Radix::Ascii => match b {
            b' '..=b'~' => (b as char).to_string(),
            _ => crate::analysis::control_name(b as char).map_or(format!("\\x{b:02x}"), String::from),
        },
    };
    let mut out: Vec<String> = bytes.take(most.saturating_add(1)).map(one).collect();
    let cut = out.len() > most;
    out.truncate(most);
    let mut t = out.join(if radix == Radix::Ascii { "" } else { " " });
    if cut {
        t.push('…');
    }
    t
}

/// The bytes a cell of a list shows at most.
pub const CELL_BYTES: usize = 64;

/// The columns whose numbers are lengths of time told in ticks (those in ns end in `_ns`).
const TICK_COLUMNS: [&str; 3] = ["scl_low_ticks", "unit_samples", "reset_ticks"];

/// A cell as the screen shows it: `cell`, a column of bytes (`holds_bytes`) in the radix too, and a length of time as
/// the row's own is written (the files keep the document's ticks and ns).
pub fn cell_shown(v: &Value, col: &str, axis: &TimeAxis, radix: Radix, bytes: bool, most: usize) -> String {
    match v.get(col) {
        Some(Value::String(s)) if bytes => bytes_text(s, radix, most),
        Some(Value::Number(n)) if TICK_COLUMNS.contains(&col) => axis.duration(n.as_f64().unwrap_or(0.0)),
        Some(Value::Number(n)) if col.ends_with("_ns") => fmt_time(n.as_f64().unwrap_or(0.0) * 1e-9),
        _ => cell(v, col, radix),
    }
}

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_of_time_are_shown_as_times() {
        let axis = TimeAxis::new(1e8);
        let v = serde_json::json!({"scl_low_ticks": 500.0, "high_ns": 1106.2, "reset_ticks": null, "bits": 8});
        let shown = |c| cell_shown(&v, c, &axis, Radix::Hex, false, 9);
        assert_eq!(shown("scl_low_ticks"), axis.duration(500.0));
        assert_eq!(shown("high_ns"), "1.1062 µs");
        assert_eq!(shown("reset_ticks"), "–");
        assert_eq!(shown("bits"), "8");
        // a file's cells stay the document's
        assert_eq!(cell(&v, "scl_low_ticks", Radix::Hex), "500.0");
    }

    #[test]
    fn bytes_are_written_in_the_radix() {
        assert_eq!(bytes_text("1980", Radix::Hex, 9), "19 80");
        assert_eq!(bytes_text("1980", Radix::Dec, 9), "25 128");
        assert_eq!(bytes_text("05", Radix::Bin, 9), "00000101");
        assert_eq!(bytes_text("4f4b0d0a80", Radix::Ascii, 9), "OK\\r\\n\\x80");
        assert_eq!(bytes_text("010203", Radix::Hex, 2), "01 02…");
        assert_eq!(bytes_text("", Radix::Hex, 2), "");
    }
}
