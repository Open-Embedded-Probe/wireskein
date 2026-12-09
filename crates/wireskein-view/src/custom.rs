//! The measurements table's own items (an extension of it, as Logic 2's measurement extensions are): a name, a
//! unit, a calculation and whether it is worked out once over the range or on each cycle of a line. Kept
//! with the recording in `view/measures.json` (`MeasureSetup::custom`, wireskein-format §5.7) and checked against
//! limits as any quantity (`Quantity::Custom`).
//!
//! What works an item out is a [`MeasureProvider`], named by the item's `provider`. The one built in reads an
//! expression ([`ExprProvider`], "expr"): it runs inside the core, so both apps and the automation API work it out
//! the same and nothing outside runs. Another (Python's, through the command line's or the GUI's server, later) is
//! put beside it (`Measures::providers`); an item whose provider is not here keeps its definition and its row says
//! it cannot be worked out here.
//!
//! An expression ([`parse`]) is a number made of:
//! - numbers, `+ - * /`, brackets, `abs(x)`, `sqrt(x)`, `log10(x)`;
//! - `span`: the window's length in seconds (the range's, or the cycle's);
//! - over the window, of an analog line or an expression of them (the math lines' language, `math`):
//!   `mean(E)`, `min(E)`, `max(E)`, `rms(E)`, `pp(E)`, `sd(E)` (in E's unit) and `area(E)` (its integral, E's unit
//!   times seconds): `mean(A0 * A1)` is a mean power, `area(A0) / span` a mean, `max(A0 - A1)` a pair's most;
//! - over the window, of a digital line: `edges(D)`, `rises(D)`, `falls(D)` (counts), `high(D)`, `low(D)` (the
//!   time high and low, seconds), `first_rise(D)`, `first_fall(D)`, `last_rise(D)`, `last_fall(D)` (seconds from
//!   the window's start; not a number when there is none): `first_rise(D1) - first_rise(D0)` a delay;
//! - `LINE.QUANTITY`: a value of the table over the range (`D0.frequency`, `A0.top`; a quantity of each cycle its
//!   mean, `D0.period`), the same in every cycle. The line must be in the table.
//! - `ITEM`: another item's value, by its name alone (between `"` or `` ` `` when it has other characters): in each
//!   cycle its value in that cycle when both are on each cycle of the same line, else its value over the range (an
//!   item on each cycle: their mean). The items are worked out in the order their references ask (`order`); one
//!   that reads itself through others is refused (`loop_of`), and kept so in a recording its row says so.
//!
//! An item on each cycle takes the cycles of its line as its windows: of a digital line a rising edge to the next
//! (as every period's table), of an analog line a rising crossing of the middle of its least and most over the
//! range to the next (`stats::analog_cycles`, with a tenth of the swing for hysteresis, as the persistence's): one value each, each one checked against the limit (a failure in time each), the table showing
//! their min, mean, max and σ. The expressions of the analog lines are worked out once over the range and read in
//! each window (so `integ`, `avg` and the filters run on as they do on a math line).

use crate::Tick;
use crate::document::{DLine, Document};
use crate::limits::Quantity;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use wireskein_io::mathexpr;

/// The items kept (more are refused).
pub const MAX_ITEMS: usize = 64;
/// The longest expression kept.
pub const MAX_EXPR: usize = 4096;
/// The most samples an expression's analog line is read over at once (a longer range is refused).
pub const MAX_SAMPLES: usize = 20_000_000;
/// The provider an item names by default.
pub const EXPR: &str = "expr";

/// An item of the measurements table of one's own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Custom {
    /// its row's name (not a line's or a bus's)
    pub name: String,
    /// what works it out: an expression for "expr" (the module doc); what another provider reads
    pub expr: String,
    /// its values' unit as shown and typed in its limits ("W", "s"; empty: the expression's own, when it tells)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    /// worked out on each cycle of this line, digital or analog (None: once over the range)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub each: Option<String>,
    /// the provider that works it out (`MeasureProvider::kind`)
    #[serde(default = "expr_kind", skip_serializing_if = "is_expr")]
    pub provider: String,
}

fn expr_kind() -> String {
    EXPR.into()
}

fn is_expr(s: &String) -> bool {
    s == EXPR
}

impl Custom {
    /// Checked as a definition: a name, an expression, not too long.
    pub fn check(&self) -> Result<(), String> {
        let n = self.name.trim();
        if n.is_empty() {
            return Err("an item needs a name".into());
        }
        if n != self.name || n.contains('.') {
            return Err(format!("{}: a name without spaces at its ends or a dot", self.name));
        }
        if self.expr.trim().is_empty() {
            return Err(format!("{n}: an item needs an expression"));
        }
        if self.expr.len() > MAX_EXPR {
            return Err(format!("{n}: the expression is longer than {MAX_EXPR}"));
        }
        if self.each.as_ref().is_some_and(|e| e.trim().is_empty()) {
            return Err(format!("{n}: on each cycle of which line"));
        }
        Ok(())
    }
}

/// What the table found of an item over a range: its values (one, or one a cycle), or why it could not be worked
/// out.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CustomStats {
    /// its values (not a number left out)
    pub value: crate::stats::Stat,
    /// on each cycle (else once over the range)
    pub each: bool,
    /// the windows it was worked out on (cycles), and of them not a number
    pub windows: u64,
    pub nan: u64,
    /// why it was not worked out (an expression that does not read, a line not here, no provider)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What the table found before an item is worked out: the lines' values (as an expression's `LINE.QUANTITY` reads
/// them) and the items worked out before it (as `ITEM` reads them).
#[derive(Clone, Debug, Default)]
pub struct Known {
    pub lines: Vec<(String, Quantity, f64)>,
    pub items: Vec<KnownItem>,
    /// every item of the table, worked out or not (to tell one not there from one not yet worked out)
    pub names: Vec<String>,
}

/// An item worked out, as another reads it.
#[derive(Clone, Debug, Default)]
pub struct KnownItem {
    pub name: String,
    /// on each cycle of this line
    pub each: Option<String>,
    /// its value in each of its windows (on each cycle: a cycle each, in order)
    pub values: Vec<f64>,
    /// its value over the range (on each cycle: their mean; None: none)
    pub value: Option<f64>,
    /// why it was not worked out
    pub error: Option<String>,
}

impl Known {
    /// A line's quantity over the range.
    pub fn line(&self, line: &str, q: Quantity) -> Option<f64> {
        self.lines.iter().find(|(a, b, _)| a == line && *b == q).map(|x| x.2)
    }
    /// An item's values as an item on each cycle of `each` (None: over the range) with `windows` windows reads
    /// them: one a window when both are on each cycle of the same line, else its value over the range in each.
    pub fn item(&self, name: &str, each: Option<&str>, windows: usize) -> Result<Vec<f64>, String> {
        let Some(k) = self.items.iter().find(|x| x.name == name) else {
            return Err(if self.names.iter().any(|n| n == name) {
                format!("{name}: reads itself through other items")
            } else {
                format!("no item {name}")
            });
        };
        if k.error.is_some() {
            return Err(format!("{name}: not worked out"));
        }
        if each.is_some() && k.each.as_deref() == each && k.values.len() == windows {
            return Ok(k.values.clone());
        }
        Ok(vec![k.value.unwrap_or(f64::NAN); windows])
    }
}

/// What works items out (an extension point: the expressions' is built in).
pub trait MeasureProvider: Send + Sync {
    /// Its name, as an item's `provider` gives it.
    fn kind(&self) -> &str;
    /// The item made ready to be worked out over `range` of `doc`: what it reads taken out of the document (the
    /// job runs apart from it). Err: it cannot be (it does not read, names a line that is not here).
    fn prepare(&self, item: &Custom, doc: &Document, range: (Tick, Tick)) -> Result<Box<dyn Prepared>, String>;
    /// The unit of its values when the item gives none (empty: none); `items` gives another item's.
    fn unit(&self, _item: &Custom, _doc: &Document, _items: &dyn Fn(&str) -> String) -> String {
        String::new()
    }
    /// The lines it reads, by name (for the panel; empty when it does not tell).
    fn lines(&self, _item: &Custom) -> Vec<String> {
        vec![]
    }
    /// The item checked against a recording before it is kept (`MeasureCmd::Custom`): Err why it is refused.
    fn check(&self, _item: &Custom, _doc: &Document) -> Result<(), String> {
        Ok(())
    }
    /// The other items it reads, by name: worked out before it (`Providers::order`), a loop through them refused
    /// (`Providers::loop_of`).
    fn items(&self, _item: &Custom) -> Vec<String> {
        vec![]
    }
    /// What it keeps running stopped (a program serving: `custom_process`); started again when it is asked again.
    fn stop(&self) {}
}

/// An item made ready (`MeasureProvider::prepare`).
pub trait Prepared: Send {
    /// Its value in each window (in time order, within the range; ticks), `known` the range's measurements so far.
    fn values(&mut self, windows: &[(Tick, Tick)], tick_hz: f64, known: &Known) -> Result<Vec<f64>, String>;
}

/// The providers a session has (`Measures::providers`): the expressions', then those put beside it.
#[derive(Clone)]
pub struct Providers(pub Vec<Arc<dyn MeasureProvider>>);

impl Default for Providers {
    /// The expressions', then the process's (`add_to_every_session`).
    fn default() -> Self {
        let mut p = Providers(vec![Arc::new(ExprProvider)]);
        for x in EVERY.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            p.add(x.clone());
        }
        p
    }
}

/// The providers every session made from now on has besides the expressions' (an app's, from its command line).
static EVERY: std::sync::Mutex<Vec<Arc<dyn MeasureProvider>>> = std::sync::Mutex::new(Vec::new());

/// A provider every session made from now on has (`Providers::default`): one of the same kind replaced.
pub fn add_to_every_session(p: Arc<dyn MeasureProvider>) {
    let mut g = EVERY.lock().unwrap_or_else(|e| e.into_inner());
    g.retain(|x| x.kind() != p.kind());
    g.push(p);
}

/// What the providers of every session keep running stopped (`MeasureProvider::stop`): an app's, as it ends.
pub fn stop_every() {
    for p in EVERY.lock().unwrap_or_else(|e| e.into_inner()).iter() {
        p.stop();
    }
}

impl std::fmt::Debug for Providers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.0.iter().map(|p| p.kind())).finish()
    }
}

impl Providers {
    pub fn find(&self, kind: &str) -> Option<&Arc<dyn MeasureProvider>> {
        self.0.iter().find(|p| p.kind() == kind)
    }
    /// A provider put beside the others (one of the same kind replaced).
    pub fn add(&mut self, p: Arc<dyn MeasureProvider>) {
        self.0.retain(|x| x.kind() != p.kind());
        self.0.push(p);
    }
    pub fn kinds(&self) -> Vec<String> {
        self.0.iter().map(|p| p.kind().to_string()).collect()
    }
    /// The other items an item reads (none when its provider is not here).
    pub fn items_of(&self, item: &Custom) -> Vec<String> {
        self.find(&item.provider).map(|p| p.items(item)).unwrap_or_default()
    }
    /// The order to work `items` out in (indices): each after those it reads, else as they are; those in a loop
    /// last, as they are (their rows say so).
    pub fn order(&self, items: &[Custom]) -> Vec<usize> {
        let reads: Vec<Vec<usize>> = items
            .iter()
            .map(|c| {
                self.items_of(c)
                    .iter()
                    .filter_map(|n| items.iter().position(|x| x.name == *n))
                    .collect()
            })
            .collect();
        let mut done = vec![false; items.len()];
        let mut out = vec![];
        loop {
            let before = out.len();
            for i in 0..items.len() {
                if !done[i] && reads[i].iter().all(|&j| done[j]) {
                    done[i] = true;
                    out.push(i);
                }
            }
            if out.len() == before {
                break;
            }
        }
        out.extend((0..items.len()).filter(|&i| !done[i]));
        out
    }
    /// The loop `item` would make among `items` (it in place of the one of its name): the names from it back to
    /// it (`[a, b, a]`), None when there is none.
    pub fn loop_of(&self, item: &Custom, items: &[Custom]) -> Option<Vec<String>> {
        let reads = |n: &str| -> Vec<String> {
            if n == item.name {
                self.items_of(item)
            } else {
                items
                    .iter()
                    .find(|x| x.name == n)
                    .map(|x| self.items_of(x))
                    .unwrap_or_default()
            }
        };
        // depth first from the item, the path kept
        fn go(
            n: &str,
            path: &mut Vec<String>,
            seen: &mut Vec<String>,
            to: &str,
            reads: &dyn Fn(&str) -> Vec<String>,
        ) -> bool {
            for m in reads(n) {
                path.push(m.clone());
                if m == to {
                    return true;
                }
                if !seen.contains(&m) {
                    seen.push(m.clone());
                    if go(&m, path, seen, to, reads) {
                        return true;
                    }
                }
                path.pop();
            }
            false
        }
        let mut path = vec![item.name.clone()];
        go(&item.name, &mut path, &mut vec![], &item.name, &reads).then_some(path)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the expressions

/// What is worked out over a window of an analog expression.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agg {
    Mean,
    Min,
    Max,
    Rms,
    Pp,
    Sd,
    Area,
}

/// What is read over a window of a digital line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dig {
    Edges,
    Rises,
    Falls,
    High,
    Low,
    FirstRise,
    FirstFall,
    LastRise,
    LastFall,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fun {
    Abs,
    Sqrt,
    Log10,
}

impl Agg {
    fn of(n: &str) -> Option<Agg> {
        Some(match n {
            "mean" => Agg::Mean,
            "min" => Agg::Min,
            "max" => Agg::Max,
            "rms" => Agg::Rms,
            "pp" => Agg::Pp,
            "sd" => Agg::Sd,
            "area" => Agg::Area,
            _ => return None,
        })
    }
}

impl Dig {
    fn of(n: &str) -> Option<Dig> {
        Some(match n {
            "edges" => Dig::Edges,
            "rises" => Dig::Rises,
            "falls" => Dig::Falls,
            "high" => Dig::High,
            "low" => Dig::Low,
            "first_rise" => Dig::FirstRise,
            "first_fall" => Dig::FirstFall,
            "last_rise" => Dig::LastRise,
            "last_fall" => Dig::LastFall,
            _ => return None,
        })
    }
}

impl Fun {
    fn of(n: &str) -> Option<Fun> {
        Some(match n {
            "abs" => Fun::Abs,
            "sqrt" => Fun::Sqrt,
            "log10" => Fun::Log10,
            _ => return None,
        })
    }
}

/// An expression's tree.
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Num(f64),
    /// the window's length, seconds
    Span,
    Neg(Box<Node>),
    Bin(char, Box<Node>, Box<Node>),
    Fun(Fun, Box<Node>),
    /// over the window of `series[i]`
    Agg(Agg, usize),
    /// over the window of `digital[i]`
    Dig(Dig, usize),
    /// a value of the table: a line and its quantity
    Ref(String, Quantity),
    /// another item's value
    Item(String),
}

/// An expression read: its tree, the analog expressions it reads over windows and the digital lines.
#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub node: Node,
    pub series: Vec<mathexpr::Expr>,
    pub digital: Vec<String>,
}

impl Expr {
    /// The lines it names (analog, digital, the table's), each once, in order.
    pub fn lines(&self) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        let mut add = |n: &str| {
            if !out.iter().any(|x| x == n) {
                out.push(n.to_string());
            }
        };
        for s in &self.series {
            for n in &s.lines {
                add(n);
            }
        }
        for n in &self.digital {
            add(n);
        }
        fn refs(n: &Node, add: &mut dyn FnMut(&str)) {
            match n {
                Node::Ref(l, _) => add(l),
                Node::Neg(a) | Node::Fun(_, a) => refs(a, add),
                Node::Bin(_, a, b) => {
                    refs(a, add);
                    refs(b, add);
                }
                _ => {}
            }
        }
        refs(&self.node, &mut add);
        out
    }
    /// The other items it reads, each once, in order.
    pub fn items(&self) -> Vec<String> {
        fn go(n: &Node, out: &mut Vec<String>) {
            match n {
                Node::Item(x) => {
                    if !out.contains(x) {
                        out.push(x.clone());
                    }
                }
                Node::Neg(a) | Node::Fun(_, a) => go(a, out),
                Node::Bin(_, a, b) => {
                    go(a, out);
                    go(b, out);
                }
                _ => {}
            }
        }
        let mut out = vec![];
        go(&self.node, &mut out);
        out
    }
}

struct Parser {
    cs: Vec<char>,
    at: usize,
    series: Vec<mathexpr::Expr>,
    digital: Vec<String>,
}

impl Parser {
    fn ws(&mut self) {
        while self.at < self.cs.len() && self.cs[self.at].is_whitespace() {
            self.at += 1;
        }
    }
    fn peek(&mut self) -> Option<char> {
        self.ws();
        self.cs.get(self.at).copied()
    }
    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.at += 1;
            true
        } else {
            false
        }
    }
    fn expect(&mut self, c: char) -> Result<(), String> {
        if self.eat(c) {
            Ok(())
        } else {
            Err(format!("{c} missing"))
        }
    }
    fn sum(&mut self) -> Result<Node, String> {
        let mut a = self.product()?;
        while let Some(c @ ('+' | '-')) = self.peek() {
            self.at += 1;
            let b = self.product()?;
            a = Node::Bin(c, Box::new(a), Box::new(b));
        }
        Ok(a)
    }
    fn product(&mut self) -> Result<Node, String> {
        let mut a = self.unary()?;
        while let Some(c @ ('*' | '/')) = self.peek() {
            self.at += 1;
            let b = self.unary()?;
            a = Node::Bin(c, Box::new(a), Box::new(b));
        }
        Ok(a)
    }
    /// A name: letters, digits, `_` and `.`, or any between `"` or `` ` `` (then `.QUANTITY` may follow).
    fn name(&mut self) -> Result<Option<String>, String> {
        let Some(c) = self.peek() else { return Ok(None) };
        if c == '"' || c == '`' {
            let end = self.cs[self.at + 1..]
                .iter()
                .position(|&d| d == c)
                .ok_or_else(|| format!("{c} not closed"))?;
            let mut n: String = self.cs[self.at + 1..self.at + 1 + end].iter().collect();
            self.at += end + 2;
            if self.cs.get(self.at) == Some(&'.') {
                let s = self.at;
                self.at += 1;
                while self.at < self.cs.len() && (self.cs[self.at].is_alphanumeric() || self.cs[self.at] == '_') {
                    self.at += 1;
                }
                // the quoted line's name kept apart from its quantity by a character no name has
                n.push('\u{0}');
                n.extend(&self.cs[s + 1..self.at]);
            }
            return Ok(Some(n));
        }
        if c.is_alphabetic() || c == '_' {
            let s = self.at;
            while self.at < self.cs.len()
                && (self.cs[self.at].is_alphanumeric() || self.cs[self.at] == '_' || self.cs[self.at] == '.')
            {
                self.at += 1;
            }
            return Ok(Some(self.cs[s..self.at].iter().collect()));
        }
        Ok(None)
    }
    /// The text up to the bracket that closes the one just read (quotes kept whole).
    fn inner(&mut self) -> Result<String, String> {
        let s = self.at;
        let mut depth = 0usize;
        let mut quote: Option<char> = None;
        while self.at < self.cs.len() {
            let c = self.cs[self.at];
            match quote {
                Some(q) if c == q => quote = None,
                Some(_) => {}
                None => match c {
                    '"' | '`' => quote = Some(c),
                    '(' => depth += 1,
                    ')' if depth == 0 => {
                        let t: String = self.cs[s..self.at].iter().collect();
                        self.at += 1;
                        return Ok(t);
                    }
                    ')' => depth -= 1,
                    _ => {}
                },
            }
            self.at += 1;
        }
        Err(") missing".into())
    }
    fn unary(&mut self) -> Result<Node, String> {
        match self.peek() {
            Some('-') => {
                self.at += 1;
                Ok(Node::Neg(Box::new(self.unary()?)))
            }
            Some('+') => {
                self.at += 1;
                self.unary()
            }
            Some('(') => {
                self.at += 1;
                let n = self.sum()?;
                self.expect(')')?;
                Ok(n)
            }
            Some(c) if c.is_ascii_digit() || c == '.' => {
                let s = self.at;
                self.at += 1;
                while self.at < self.cs.len() {
                    let d = self.cs[self.at];
                    let exp_sign = (d == '+' || d == '-') && matches!(self.cs[self.at - 1], 'e' | 'E');
                    if d.is_ascii_digit() || d == '.' || d == 'e' || d == 'E' || exp_sign {
                        self.at += 1;
                    } else {
                        break;
                    }
                }
                let t: String = self.cs[s..self.at].iter().collect();
                t.parse::<f64>()
                    .map(Node::Num)
                    .map_err(|_| format!("not a number: {t}"))
            }
            None => Err("a value missing at the end".into()),
            Some(c) => {
                let quoted = c == '"' || c == '`';
                let Some(n) = self.name()? else {
                    return Err(format!("{c} where a value was wanted"));
                };
                if !quoted && self.peek() == Some('(') {
                    self.at += 1;
                    return self.call(&n);
                }
                if let Some((line, q)) = n.split_once('\u{0}') {
                    return Ok(Node::Ref(line.into(), quantity(line, q)?));
                }
                if !quoted && n == "span" {
                    return Ok(Node::Span);
                }
                match n.rsplit_once('.') {
                    Some((line, q)) if !quoted && !line.is_empty() => Ok(Node::Ref(line.into(), quantity(line, q)?)),
                    Some(_) if !quoted => Err(format!("{n}: a name with a dot is read between quotes")),
                    // another item (a line named so is refused where the lines are known: `check_items`)
                    _ => Ok(Node::Item(n)),
                }
            }
        }
    }
    fn call(&mut self, f: &str) -> Result<Node, String> {
        if let Some(a) = Agg::of(f) {
            let text = self.inner()?;
            let e = mathexpr::parse(&text).map_err(|e| format!("{f}({}): {e}", text.trim()))?;
            let i = match self.series.iter().position(|x| *x == e) {
                Some(i) => i,
                None => {
                    self.series.push(e);
                    self.series.len() - 1
                }
            };
            return Ok(Node::Agg(a, i));
        }
        if let Some(d) = Dig::of(f) {
            let n = self.name()?.ok_or_else(|| format!("{f}: a digital line wanted"))?;
            if n.contains('\u{0}') {
                return Err(format!("{f}: a digital line wanted"));
            }
            self.expect(')')?;
            let i = match self.digital.iter().position(|x| *x == n) {
                Some(i) => i,
                None => {
                    self.digital.push(n);
                    self.digital.len() - 1
                }
            };
            return Ok(Node::Dig(d, i));
        }
        if let Some(g) = Fun::of(f) {
            let x = self.sum()?;
            self.expect(')')?;
            return Ok(Node::Fun(g, Box::new(x)));
        }
        Err(format!("no function {f}"))
    }
}

fn quantity(line: &str, q: &str) -> Result<Quantity, String> {
    Quantity::of_key(q).ok_or_else(|| format!("{line}.{q}: no quantity {q}"))
}

/// An item's expression as typed read (the module doc).
pub fn parse(text: &str) -> Result<Expr, String> {
    let mut p = Parser {
        cs: text.chars().collect(),
        at: 0,
        series: vec![],
        digital: vec![],
    };
    if p.peek().is_none() {
        return Err("empty".into());
    }
    let node = p.sum()?;
    if p.peek().is_some() {
        return Err("more after the end of the expression".into());
    }
    Ok(Expr {
        node,
        series: p.series,
        digital: p.digital,
    })
}

/// The unit of an expression's values from the lines' (None: a number): `unit_of` gives an analog line's, `item`
/// another item's (empty: a number).
pub fn unit_of(e: &Expr, unit_of: &dyn Fn(&str) -> String, item: &dyn Fn(&str) -> String) -> Option<String> {
    struct U<'a> {
        line: &'a dyn Fn(&str) -> String,
        item: &'a dyn Fn(&str) -> String,
    }
    fn go(n: &Node, e: &Expr, uu: &U) -> Option<String> {
        let u = uu.line;
        match n {
            Node::Item(x) => Some((uu.item)(x)).filter(|x| !x.is_empty()),
            Node::Num(_) => None,
            Node::Span => Some("s".into()),
            Node::Neg(a) => go(a, e, uu),
            Node::Fun(Fun::Abs, a) => go(a, e, uu),
            Node::Fun(Fun::Sqrt, a) => go(a, e, uu).map(|x| format!("√{x}")),
            Node::Fun(Fun::Log10, _) => None,
            Node::Agg(a, i) => {
                let s = &e.series[*i];
                let units: Vec<String> = s.lines.iter().map(|n| u(n)).collect();
                let x = s.node.unit(&units);
                if *a == Agg::Area {
                    Some(match x {
                        Some(x) if !x.is_empty() => format!("{x}·s"),
                        _ => "s".into(),
                    })
                } else {
                    x
                }
            }
            Node::Dig(d, _) => match d {
                Dig::Edges | Dig::Rises | Dig::Falls => None,
                _ => Some("s".into()),
            },
            Node::Ref(line, q) => match q.unit() {
                crate::limits::Unit::Seconds => Some("s".into()),
                crate::limits::Unit::Hertz => Some("Hz".into()),
                crate::limits::Unit::Value => Some(u(line)),
                _ => None,
            },
            Node::Bin(op, a, b) => {
                let (x, y) = (
                    go(a, e, uu).filter(|x| !x.is_empty()),
                    go(b, e, uu).filter(|x| !x.is_empty()),
                );
                match op {
                    '+' | '-' => match (x, y) {
                        (Some(x), Some(y)) if x != y => Some("?".into()),
                        (x, y) => x.or(y),
                    },
                    '*' => match (x, y) {
                        (Some(x), Some(y)) => Some(format!("{x}·{y}")),
                        (x, y) => x.or(y),
                    },
                    _ => match (x, y) {
                        (Some(x), Some(y)) if x == y => None,
                        (Some(x), Some(y)) => Some(format!("{x}/{y}")),
                        (Some(x), None) => Some(x),
                        (None, Some(y)) => Some(format!("1/{y}")),
                        (None, None) => None,
                    },
                }
            }
        }
    }
    go(&e.node, e, &U { line: unit_of, item })
}

/// The expressions' provider ("expr").
pub struct ExprProvider;

/// An analog line's samples taken out over a range (and one past each end), on its values as shown.
struct Samples {
    name: String,
    values: Vec<f64>,
    t0: f64,
    dt: f64,
}

/// An expression made ready: the samples and the digital lines it reads.
struct ExprRun {
    e: Expr,
    /// the item's cycles' line
    each: Option<String>,
    analog: Vec<Samples>,
    /// each digital line read from the range's start
    digital: Vec<Cursor>,
}

impl MeasureProvider for ExprProvider {
    fn kind(&self) -> &str {
        EXPR
    }
    fn prepare(&self, item: &Custom, doc: &Document, range: (Tick, Tick)) -> Result<Box<dyn Prepared>, String> {
        let e = parse(&item.expr)?;
        let (a, b) = range;
        let mut analog = vec![];
        for s in &e.series {
            for n in &s.lines {
                if analog.iter().any(|x: &Samples| x.name == *n) {
                    continue;
                }
                let l = doc
                    .analog
                    .iter()
                    .find(|l| l.name == *n)
                    .ok_or_else(|| format!("{n} is not an analog line"))?;
                let len = l.values.len();
                let s0 = (((a as f64 - l.t0) / l.dt).floor() - 1.0).max(0.0) as usize;
                let s1 = ((((b as f64 - l.t0) / l.dt).ceil() + 1.0).max(0.0) as usize).min(len);
                let s0 = s0.min(s1);
                if s1 - s0 > MAX_SAMPLES {
                    return Err(format!(
                        "{n}: more than {MAX_SAMPLES} samples in the range: narrow it to work the item out"
                    ));
                }
                analog.push(Samples {
                    name: n.clone(),
                    values: l.values[s0..s1].iter().map(|&v| l.map(v) as f64).collect(),
                    t0: l.t0 + s0 as f64 * l.dt,
                    dt: l.dt,
                });
            }
        }
        let digital = e
            .digital
            .iter()
            .map(|n| {
                doc.lines
                    .iter()
                    .find(|l| l.name == *n)
                    .map(|l| Cursor::new(l, a))
                    .ok_or_else(|| format!("{n} is not a digital line"))
            })
            .collect::<Result<_, _>>()?;
        Ok(Box::new(ExprRun {
            e,
            each: item.each.clone(),
            analog,
            digital,
        }))
    }
    fn unit(&self, item: &Custom, doc: &Document, items: &dyn Fn(&str) -> String) -> String {
        let Ok(e) = parse(&item.expr) else { return String::new() };
        let u = |n: &str| {
            doc.analog
                .iter()
                .find(|l| l.name == n)
                .map(|l| l.unit.clone())
                .unwrap_or_default()
        };
        unit_of(&e, &u, items).unwrap_or_default()
    }
    fn lines(&self, item: &Custom) -> Vec<String> {
        parse(&item.expr).map(|e| e.lines()).unwrap_or_default()
    }
    fn items(&self, item: &Custom) -> Vec<String> {
        parse(&item.expr).map(|e| e.items()).unwrap_or_default()
    }
}

/// A digital line read window after window (in time order): its level and what changed in each.
struct Cursor {
    src: Arc<dyn crate::digital::EdgeSource>,
    pos: Tick,
    level: u8,
    buf: Vec<Tick>,
}

/// What a digital line did over a window.
#[derive(Clone, Copy, Debug, Default)]
struct DWin {
    edges: u64,
    rises: u64,
    falls: u64,
    high: Tick,
    first_rise: Option<Tick>,
    first_fall: Option<Tick>,
    last_rise: Option<Tick>,
    last_fall: Option<Tick>,
}

const CHUNK: usize = 1 << 16;

impl Cursor {
    fn new(l: &DLine, t: Tick) -> Cursor {
        Cursor {
            src: l.src.clone(),
            pos: t,
            level: crate::measure::level_before(l, t),
            buf: vec![],
        }
    }
    /// The changes in [pos, to) read, `f` given each.
    fn read(&mut self, to: Tick, f: &mut dyn FnMut(Tick, u8)) {
        while self.pos < to {
            self.buf.clear();
            let whole = self.src.edges_in(self.pos, to, CHUNK, &mut self.buf);
            for &e in &self.buf {
                self.level ^= 1;
                f(e, self.level);
            }
            self.pos = if whole {
                to
            } else {
                self.buf.last().map(|&e| e + 1).unwrap_or(to)
            };
        }
    }
    fn window(&mut self, w0: Tick, w1: Tick) -> DWin {
        if w0 > self.pos {
            self.read(w0, &mut |_, _| {});
        }
        let mut d = DWin::default();
        let mut last = w0;
        let mut level = self.level;
        self.read(w1, &mut |e, now| {
            if level == 1 {
                d.high += e - last;
            }
            last = e;
            level = now;
            d.edges += 1;
            if now == 1 {
                d.rises += 1;
                d.first_rise.get_or_insert(e);
                d.last_rise = Some(e);
            } else {
                d.falls += 1;
                d.first_fall.get_or_insert(e);
                d.last_fall = Some(e);
            }
        });
        if level == 1 {
            d.high += w1 - last;
        }
        d
    }
}

/// An analog expression's values over the range, read in windows.
struct Series {
    values: Vec<f64>,
    t0: f64,
    dt: f64,
}

impl Series {
    fn agg(&self, a: Agg, w0: Tick, w1: Tick, tick_hz: f64) -> f64 {
        let n = self.values.len();
        let i0 = (((w0 as f64 - self.t0) / self.dt).ceil().max(0.0) as usize).min(n);
        let i1 = (((w1 as f64 - self.t0) / self.dt).ceil().max(0.0) as usize).min(n);
        let xs = self.values[i0..i1.max(i0)].iter().copied().filter(|x| x.is_finite());
        let (mut k, mut sum, mut sq, mut lo, mut hi) = (0u64, 0.0, 0.0, f64::INFINITY, f64::NEG_INFINITY);
        for x in xs {
            k += 1;
            sum += x;
            sq += x * x;
            lo = lo.min(x);
            hi = hi.max(x);
        }
        if k == 0 {
            return f64::NAN;
        }
        let kf = k as f64;
        let mean = sum / kf;
        match a {
            Agg::Mean => mean,
            Agg::Min => lo,
            Agg::Max => hi,
            Agg::Rms => (sq / kf).sqrt(),
            Agg::Pp => hi - lo,
            Agg::Sd => (sq / kf - mean * mean).max(0.0).sqrt(),
            Agg::Area => sum * self.dt / tick_hz,
        }
    }
}

impl Prepared for ExprRun {
    fn values(&mut self, windows: &[(Tick, Tick)], tick_hz: f64, table: &Known) -> Result<Vec<f64>, String> {
        let hz = tick_hz.max(f64::MIN_POSITIVE);
        // each analog expression worked out once over the range
        let series: Vec<Series> = self
            .e
            .series
            .iter()
            .map(|s| {
                let src: Vec<&Samples> = s
                    .lines
                    .iter()
                    .map(|n| self.analog.iter().find(|x| x.name == *n).expect("taken out"))
                    .collect();
                let srcs: Vec<mathexpr::Source> = src
                    .iter()
                    .map(|a| mathexpr::Source {
                        values: &a.values,
                        t0: a.t0,
                        dt: a.dt,
                    })
                    .collect();
                Series {
                    values: mathexpr::eval_lines(s, &srcs, src[0].dt / hz),
                    t0: src[0].t0,
                    dt: src[0].dt,
                }
            })
            .collect();
        // the table's values it reads, each once
        fn refs(n: &Node, out: &mut Vec<(String, Quantity)>) {
            match n {
                Node::Ref(l, q) => {
                    if !out.iter().any(|(a, b)| a == l && b == q) {
                        out.push((l.clone(), *q));
                    }
                }
                Node::Neg(a) | Node::Fun(_, a) => refs(a, out),
                Node::Bin(_, a, b) => {
                    refs(a, out);
                    refs(b, out);
                }
                _ => {}
            }
        }
        let mut wanted = vec![];
        refs(&self.e.node, &mut wanted);
        let mut known = vec![];
        for (l, q) in wanted {
            let x = table
                .line(&l, q)
                .ok_or_else(|| format!("{l}.{}: not in the table", q.key()))?;
            known.push((l, q, x));
        }
        // the other items' values, a window each
        let items: Vec<(String, Vec<f64>)> = self
            .e
            .items()
            .into_iter()
            .map(|n| {
                let v = table.item(&n, self.each.as_deref(), windows.len())?;
                Ok((n, v))
            })
            .collect::<Result<_, String>>()?;
        let mut cursors = std::mem::take(&mut self.digital);
        let mut out = Vec::with_capacity(windows.len());
        let mut dw = vec![DWin::default(); cursors.len()];
        for (k, &(w0, w1)) in windows.iter().enumerate() {
            for (c, d) in cursors.iter_mut().zip(dw.iter_mut()) {
                *d = c.window(w0, w1);
            }
            let cx = Cx {
                w0,
                w1,
                k,
                hz,
                series: &series,
                dig: &dw,
                known: &known,
                items: &items,
            };
            out.push(cx.eval(&self.e.node));
        }
        Ok(out)
    }
}

struct Cx<'a> {
    w0: Tick,
    w1: Tick,
    /// the window's index
    k: usize,
    hz: f64,
    series: &'a [Series],
    dig: &'a [DWin],
    known: &'a [(String, Quantity, f64)],
    items: &'a [(String, Vec<f64>)],
}

impl Cx<'_> {
    fn eval(&self, n: &Node) -> f64 {
        let secs = |t: Option<Tick>| t.map_or(f64::NAN, |t| (t - self.w0) as f64 / self.hz);
        match n {
            Node::Num(v) => *v,
            Node::Span => (self.w1 - self.w0) as f64 / self.hz,
            Node::Neg(a) => -self.eval(a),
            Node::Bin(op, a, b) => {
                let (x, y) = (self.eval(a), self.eval(b));
                match op {
                    '+' => x + y,
                    '-' => x - y,
                    '*' => x * y,
                    _ => x / y,
                }
            }
            Node::Fun(f, a) => {
                let x = self.eval(a);
                match f {
                    Fun::Abs => x.abs(),
                    Fun::Sqrt => x.sqrt(),
                    Fun::Log10 => x.log10(),
                }
            }
            Node::Agg(a, i) => self.series[*i].agg(*a, self.w0, self.w1, self.hz),
            Node::Dig(f, i) => {
                let d = &self.dig[*i];
                match f {
                    Dig::Edges => d.edges as f64,
                    Dig::Rises => d.rises as f64,
                    Dig::Falls => d.falls as f64,
                    Dig::High => d.high as f64 / self.hz,
                    Dig::Low => ((self.w1 - self.w0) - d.high) as f64 / self.hz,
                    Dig::FirstRise => secs(d.first_rise),
                    Dig::FirstFall => secs(d.first_fall),
                    Dig::LastRise => secs(d.last_rise),
                    Dig::LastFall => secs(d.last_fall),
                }
            }
            Node::Ref(l, q) => self
                .known
                .iter()
                .find(|(a, b, _)| a == l && b == q)
                .map_or(f64::NAN, |x| x.2),
            Node::Item(n) => self
                .items
                .iter()
                .find(|(a, _)| a == n)
                .and_then(|(_, v)| v.get(self.k).copied())
                .unwrap_or(f64::NAN),
        }
    }
}

/// The text of an expression's lines checked against a document: each named as the kind it is read as.
pub fn check_lines(e: &Expr, doc: &Document) -> Result<(), String> {
    for s in &e.series {
        for n in &s.lines {
            if !doc.analog.iter().any(|l| l.name == *n) {
                return Err(format!("{n} is not an analog line"));
            }
        }
    }
    for n in &e.digital {
        if doc.line_index(n).is_none() {
            return Err(format!("{n} is not a digital line"));
        }
    }
    Ok(())
}

/// A line's name as an expression writes it: as it is when it reads so, else between quotes (for a panel that puts
/// a line into an expression).
pub fn quoted(n: &str) -> String {
    let plain = n.chars().all(|c| c.is_alphanumeric() || c == '_')
        && !n.starts_with(|c: char| c.is_ascii_digit())
        && !n.is_empty();
    if plain {
        n.into()
    } else if n.contains('"') {
        format!("`{n}`")
    } else {
        format!("\"{n}\"")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expressions_read() {
        let e = parse("mean(A0 * A1) / 2 + edges(D0) - D1.frequency").unwrap();
        assert_eq!(e.series.len(), 1);
        assert_eq!(e.series[0].lines, ["A0", "A1"]);
        assert_eq!(e.digital, ["D0"]);
        assert_eq!(e.lines(), ["A0", "A1", "D0", "D1"]);
        assert!(matches!(e.node, Node::Bin('-', _, _)));
        // the same analog expression read once
        assert_eq!(parse("max(A0) - min(A0)").unwrap().series.len(), 1);
        // a quoted line, with its quantity after
        let e = parse("\"CH 1\".top - first_rise(`a b`)").unwrap();
        assert_eq!(e.lines(), ["a b", "CH 1"]);
        assert!(parse("span * 2").is_ok());
        // another item, by its name alone
        let e = parse("P / 2 + \"my item\"").unwrap();
        assert_eq!(e.items(), ["P", "my item"]);
        assert!(e.lines().is_empty());
        for bad in [
            "",
            "1 +",
            "a.b.c",
            "mean(1 + 2)",
            "mean(A0",
            "D0.nope",
            "edges(1)",
            "nope(A0)",
            "abs(1, 2)",
            "1 2",
            "edges(\"A\".top)",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn units() {
        let u = |n: &str| if n.starts_with('I') { "A".into() } else { "V".into() };
        let it = |n: &str| if n == "P" { "W".into() } else { String::new() };
        let of = |t: &str| unit_of(&parse(t).unwrap(), &u, &it);
        assert_eq!(of("mean(A0 * I0)").as_deref(), Some("V·A"));
        assert_eq!(of("area(I0)").as_deref(), Some("A·s"));
        assert_eq!(of("max(A0) - min(A0)").as_deref(), Some("V"));
        assert_eq!(of("high(D0) / span"), None);
        assert_eq!(of("first_rise(D1)").as_deref(), Some("s"));
        assert_eq!(of("A0.top / I0.mean").as_deref(), Some("V/A"));
        assert_eq!(of("D0.frequency * 2").as_deref(), Some("Hz"));
        assert_eq!(of("P * 2").as_deref(), Some("W"));
        assert_eq!(of("P / span").as_deref(), Some("W/s"));
        assert_eq!(of("n * 2"), None);
    }

    #[test]
    fn quoting() {
        assert_eq!(quoted("A0"), "A0");
        assert_eq!(quoted("CH 1"), "\"CH 1\"");
        assert_eq!(quoted("SPI.MOSI"), "\"SPI.MOSI\"");
        assert!(
            Custom {
                name: "P".into(),
                expr: "mean(A0)".into(),
                unit: String::new(),
                each: None,
                provider: EXPR.into(),
            }
            .check()
            .is_ok()
        );
        for (name, expr) in [("", "1"), (" P", "1"), ("a.b", "1"), ("P", " ")] {
            let c = Custom {
                name: name.into(),
                expr: expr.into(),
                unit: String::new(),
                each: None,
                provider: EXPR.into(),
            };
            assert!(c.check().is_err(), "{name} {expr}");
        }
    }
}
