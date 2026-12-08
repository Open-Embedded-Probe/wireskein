//! The expressions of math lines (wireskein-format §5.5's `math`): analog lines by name, numbers, `+ - * /`,
//! brackets and functions, worked out over a line's samples. Read and worked out here for both the viewer
//! (wireskein-view's `math`) and `convert OUT.csv` (`csv::capture_csv_view`); Python's `_engine/mathexpr.py` is the
//! same, to the bit: every step in f64, in the order written here.
//!
//! The functions (`f(x)`, `avg(x, W)`), on the samples of the line the expression names first, `dt` seconds apart:
//! - `abs(x)`, `sqrt(x)` (not a number below 0);
//! - `integ(x)`: the running integral from the first sample, by trapezoids: 0 at the first, then the one before
//!   plus `(x[i-1] + x[i]) / 2 * dt` (a step with a value that is not a number adds nothing); unit `U·s`;
//! - `deriv(x)`: the slope, `(x[i+1] - x[i-1]) / (2 * dt)` inside, `(x[1] - x[0]) / dt` at the first and
//!   `(x[n-1] - x[n-2]) / dt` at the last (one sample: not a number); unit `U/s`;
//! - `avg(x, W)`: the mean of the samples in the last W seconds, this one in: `w = max(1, floor(W / dt + 0.5))`
//!   samples (fewer at the start), their sum the difference of two running sums (`c[i] = c[i-1] + x[i]`, a value
//!   that is not a number adding 0 and making every window it is in not a number);
//! - `lowpass(x, F)`: a first-order low-pass filter with its corner at F Hz (an RC's: `rc = 1 / (2 * pi * F)`,
//!   `a = dt / (rc + dt)`), `y[i] = y[i-1] + a * (x[i] - y[i-1])` from `y = x` at the first sample that is a number;
//!   a value that is not a number gives none and leaves `y` as it was;
//! - `highpass(x, F)`: the rest, `x - lowpass(x, F)` (the same pole: a first-order high-pass filter);
//! - `median(x, W)`: the median of the samples in the last W seconds, this one in (`w` as `avg`'s; fewer at the
//!   start; an even count the mean of the two in the middle, `(a + b) / 2`; a median of zero is 0.0, never -0.0,
//!   whatever signs the window's zeros have); not a number where the window holds one that is not a number.

/// A function an expression may call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Func {
    Abs,
    Sqrt,
    Integ,
    Deriv,
    Avg,
    Lowpass,
    Highpass,
    Median,
}

impl Func {
    pub const ALL: [Func; 8] = [
        Func::Abs,
        Func::Sqrt,
        Func::Integ,
        Func::Deriv,
        Func::Avg,
        Func::Lowpass,
        Func::Highpass,
        Func::Median,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Func::Abs => "abs",
            Func::Sqrt => "sqrt",
            Func::Integ => "integ",
            Func::Deriv => "deriv",
            Func::Avg => "avg",
            Func::Lowpass => "lowpass",
            Func::Highpass => "highpass",
            Func::Median => "median",
        }
    }
    /// What its second value is (a number above 0), for a function of two: a window in seconds, a corner in Hz.
    pub fn second(self) -> Option<&'static str> {
        match self {
            Func::Avg | Func::Median => Some("a window above 0 seconds"),
            Func::Lowpass | Func::Highpass => Some("a corner above 0 Hz"),
            _ => None,
        }
    }
    fn of(name: &str) -> Option<Func> {
        Func::ALL.into_iter().find(|f| f.name() == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

impl Op {
    fn sym(self) -> char {
        match self {
            Op::Add => '+',
            Op::Sub => '-',
            Op::Mul => '*',
            Op::Div => '/',
        }
    }
    fn apply(self, a: f64, b: f64) -> f64 {
        match self {
            Op::Add => a + b,
            Op::Sub => a - b,
            Op::Mul => a * b,
            Op::Div => a / b,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    Num(f64),
    /// the expression's line `i` (`Expr::lines`)
    Line(usize),
    Neg(Box<Node>),
    Bin(Op, Box<Node>, Box<Node>),
    /// a function of a value (the second value of a function of two: `Func::second`)
    Call(Func, Box<Node>, Option<f64>),
}

/// An expression read: its tree and the lines it names, in the order they first come.
#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    pub node: Node,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Name(String),
    Op(char),
}

fn tokens(text: &str) -> Result<Vec<Tok>, String> {
    let mut out = vec![];
    let cs: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() {
            i += 1;
        } else if "+-*/(),".contains(c) {
            out.push(Tok::Op(c));
            i += 1;
        } else if c.is_ascii_digit() || c == '.' {
            let s = i;
            i += 1;
            while i < cs.len() {
                let d = cs[i];
                let exp_sign = (d == '+' || d == '-') && matches!(cs[i - 1], 'e' | 'E');
                if d.is_ascii_digit() || d == '.' || d == 'e' || d == 'E' || exp_sign {
                    i += 1;
                } else {
                    break;
                }
            }
            let t: String = cs[s..i].iter().collect();
            let v = t.parse::<f64>().map_err(|_| format!("not a number: {t}"))?;
            out.push(Tok::Num(v));
        } else if c == '"' || c == '`' {
            // a name with other characters, between quotes
            let end = cs[i + 1..]
                .iter()
                .position(|&d| d == c)
                .ok_or_else(|| format!("{c} not closed"))?;
            out.push(Tok::Name(cs[i + 1..i + 1 + end].iter().collect()));
            i += end + 2;
        } else if c.is_alphanumeric() || c == '_' {
            let s = i;
            while i < cs.len() && (cs[i].is_alphanumeric() || cs[i] == '_' || cs[i] == '.') {
                i += 1;
            }
            out.push(Tok::Name(cs[s..i].iter().collect()));
        } else {
            return Err(format!("not read: {c}"));
        }
    }
    Ok(out)
}

struct Parser {
    toks: Vec<Tok>,
    at: usize,
    lines: Vec<String>,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }
    fn expect(&mut self, c: char) -> Result<(), String> {
        if self.peek() != Some(&Tok::Op(c)) {
            return Err(format!("{c} missing"));
        }
        self.at += 1;
        Ok(())
    }
    fn sum(&mut self) -> Result<Node, String> {
        let mut a = self.product()?;
        while let Some(Tok::Op(c @ ('+' | '-'))) = self.peek().cloned() {
            self.at += 1;
            let b = self.product()?;
            a = Node::Bin(if c == '+' { Op::Add } else { Op::Sub }, Box::new(a), Box::new(b));
        }
        Ok(a)
    }
    fn product(&mut self) -> Result<Node, String> {
        let mut a = self.unary()?;
        while let Some(Tok::Op(c @ ('*' | '/'))) = self.peek().cloned() {
            self.at += 1;
            let b = self.unary()?;
            a = Node::Bin(if c == '*' { Op::Mul } else { Op::Div }, Box::new(a), Box::new(b));
        }
        Ok(a)
    }
    /// A number for a function's second value: a number, or one with a sign.
    fn number(&mut self) -> Result<f64, String> {
        let neg = if self.peek() == Some(&Tok::Op('-')) {
            self.at += 1;
            true
        } else {
            false
        };
        match self.peek().cloned() {
            Some(Tok::Num(v)) => {
                self.at += 1;
                Ok(if neg { -v } else { v })
            }
            _ => Err("a number wanted".into()),
        }
    }
    fn unary(&mut self) -> Result<Node, String> {
        match self.peek().cloned() {
            Some(Tok::Op('-')) => {
                self.at += 1;
                Ok(Node::Neg(Box::new(self.unary()?)))
            }
            Some(Tok::Op('+')) => {
                self.at += 1;
                self.unary()
            }
            Some(Tok::Op('(')) => {
                self.at += 1;
                let n = self.sum()?;
                self.expect(')')?;
                Ok(n)
            }
            Some(Tok::Num(v)) => {
                self.at += 1;
                Ok(Node::Num(v))
            }
            // a function: a name and a bracket
            Some(Tok::Name(n)) if self.toks.get(self.at + 1) == Some(&Tok::Op('(')) => {
                let f = Func::of(&n).ok_or_else(|| format!("no function {n}"))?;
                self.at += 2;
                let x = self.sum()?;
                let w = match f.second() {
                    Some(what) => {
                        self.expect(',')?;
                        let w = self.number()?;
                        if !(w.is_finite() && w > 0.0) {
                            return Err(format!("{}: {what} wanted", f.name()));
                        }
                        Some(w)
                    }
                    None => None,
                };
                self.expect(')')?;
                Ok(Node::Call(f, Box::new(x), w))
            }
            Some(Tok::Name(n)) => {
                self.at += 1;
                let i = match self.lines.iter().position(|x| *x == n) {
                    Some(i) => i,
                    None => {
                        self.lines.push(n);
                        self.lines.len() - 1
                    }
                };
                Ok(Node::Line(i))
            }
            Some(Tok::Op(c)) => Err(format!("{c} where a value was wanted")),
            None => Err("a value missing at the end".into()),
        }
    }
}

/// An expression as typed read: the lines by name (a name of letters, digits, `_` and `.`, or any between `"`
/// or `` ` ``), numbers (1.5, 2e-3), + - * /, brackets and the functions (module doc).
pub fn parse(text: &str) -> Result<Expr, String> {
    let mut p = Parser {
        toks: tokens(text)?,
        at: 0,
        lines: vec![],
    };
    if p.toks.is_empty() {
        return Err("empty".into());
    }
    let node = p.sum()?;
    if p.at < p.toks.len() {
        return Err("more after the end of the expression".into());
    }
    if p.lines.is_empty() {
        return Err("no analog line named".into());
    }
    Ok(Expr { node, lines: p.lines })
}

/// A name as an expression writes it: as it is when it reads so, else between quotes.
fn quoted(n: &str) -> String {
    let plain = n.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        && !n.starts_with(|c: char| c.is_ascii_digit() || c == '.');
    if plain {
        n.into()
    } else if n.contains('"') {
        format!("`{n}`")
    } else {
        format!("\"{n}\"")
    }
}

/// `x` as Rust's `{:?}` writes an f64 (the shortest digits that read back, `1.0` for a whole number).
fn num_text(v: f64) -> String {
    format!("{v:?}")
}

impl Node {
    /// Its values over `n` samples `dt` seconds apart, the lines' values in `cols` (each `n` long).
    pub fn eval(&self, cols: &[Vec<f64>], n: usize, dt: f64) -> Vec<f64> {
        match self {
            Node::Num(v) => vec![*v; n],
            Node::Line(i) => cols[*i].clone(),
            Node::Neg(a) => a.eval(cols, n, dt).into_iter().map(|x| -x).collect(),
            Node::Bin(op, a, b) => {
                let (x, y) = (a.eval(cols, n, dt), b.eval(cols, n, dt));
                x.into_iter().zip(y).map(|(x, y)| op.apply(x, y)).collect()
            }
            Node::Call(f, a, w) => {
                let x = a.eval(cols, n, dt);
                match f {
                    Func::Abs => x.into_iter().map(f64::abs).collect(),
                    Func::Sqrt => x.into_iter().map(f64::sqrt).collect(),
                    Func::Integ => integ(&x, dt),
                    Func::Deriv => deriv(&x, dt),
                    Func::Avg => avg(&x, dt, w.unwrap_or(dt)),
                    Func::Lowpass => lowpass(&x, dt, w.unwrap_or(1.0)),
                    Func::Highpass => {
                        let y = lowpass(&x, dt, w.unwrap_or(1.0));
                        x.iter().zip(y).map(|(a, b)| a - b).collect()
                    }
                    Func::Median => median(&x, dt, w.unwrap_or(dt)),
                }
            }
        }
    }

    /// As text again, fully bracketed, each line through `map` (gain, offset).
    pub fn text(&self, lines: &[String], map: &dyn Fn(&str) -> (f64, f64)) -> String {
        match self {
            Node::Num(v) => num_text(*v),
            Node::Line(i) => {
                let n = &lines[*i];
                let q = quoted(n);
                let (g, o) = map(n);
                if g == 1.0 && o == 0.0 {
                    q
                } else {
                    format!("({q} * {} + {})", num_text(g), num_text(o))
                }
            }
            Node::Neg(a) => format!("(-{})", a.text(lines, map)),
            Node::Bin(op, a, b) => format!("({} {} {})", a.text(lines, map), op.sym(), b.text(lines, map)),
            Node::Call(f, a, w) => match w {
                Some(w) => format!("{}({}, {})", f.name(), a.text(lines, map), num_text(*w)),
                None => format!("{}({})", f.name(), a.text(lines, map)),
            },
        }
    }

    /// Its unit from the lines' (`None`: a number, no unit): + and - keep one unit (two differing: "?"), * and /
    /// put them together ("V·A", "V/A"); `sqrt` as `√V`, `integ` times seconds (`V·s`), `deriv` per second (`V/s`).
    pub fn unit(&self, units: &[String]) -> Option<String> {
        match self {
            Node::Num(_) => None,
            Node::Line(i) => Some(units[*i].clone()),
            Node::Neg(a) => a.unit(units),
            Node::Call(f, a, _) => {
                let u = a.unit(units);
                match f {
                    Func::Abs | Func::Avg | Func::Lowpass | Func::Highpass | Func::Median => u,
                    Func::Sqrt => u.map(|u| if u.is_empty() { u } else { format!("√{u}") }),
                    Func::Integ => Some(join(&u.unwrap_or_default(), '·', "s")),
                    Func::Deriv => Some(join(&u.unwrap_or_default(), '/', "s")),
                }
            }
            Node::Bin(op, a, b) => {
                let (ua, ub) = (a.unit(units), b.unit(units));
                match (op, ua, ub) {
                    (_, None, None) => None,
                    (Op::Add | Op::Sub, Some(u), None) | (Op::Add | Op::Sub, None, Some(u)) => Some(u),
                    (Op::Add | Op::Sub, Some(u), Some(v)) => Some(if u == v { u } else { "?".into() }),
                    (Op::Mul | Op::Div, Some(u), None) => Some(u),
                    (Op::Mul, None, Some(u)) => Some(u),
                    (Op::Div, None, Some(u)) => Some(if u.is_empty() { u } else { format!("1/{u}") }),
                    (Op::Mul, Some(u), Some(v)) => Some(join(&u, '·', &v)),
                    (Op::Div, Some(u), Some(v)) => Some(if u == v { String::new() } else { join(&u, '/', &v) }),
                }
            }
        }
    }
}

fn join(a: &str, sep: char, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, true) => String::new(),
        (false, true) => a.into(),
        (true, false) if sep == '/' => format!("1/{b}"),
        (true, false) => b.into(),
        (false, false) => format!("{a}{sep}{b}"),
    }
}

/// `integ` (module doc).
fn integ(x: &[f64], dt: f64) -> Vec<f64> {
    let mut out = Vec::with_capacity(x.len());
    let mut acc = 0.0f64;
    for i in 0..x.len() {
        if i > 0 {
            let s = (x[i - 1] + x[i]) / 2.0 * dt;
            if s.is_finite() {
                acc += s;
            }
        }
        out.push(acc);
    }
    out
}

/// `deriv` (module doc).
fn deriv(x: &[f64], dt: f64) -> Vec<f64> {
    let n = x.len();
    if n < 2 {
        return vec![f64::NAN; n];
    }
    (0..n)
        .map(|i| {
            if i == 0 {
                (x[1] - x[0]) / dt
            } else if i == n - 1 {
                (x[n - 1] - x[n - 2]) / dt
            } else {
                (x[i + 1] - x[i - 1]) / (2.0 * dt)
            }
        })
        .collect()
}

/// The samples a window of `w` seconds takes at `dt` seconds a sample (`avg`).
pub fn window(w: f64, dt: f64) -> usize {
    let k = (w / dt + 0.5).floor();
    if k.is_finite() && k >= 1.0 { k as usize } else { 1 }
}

/// `avg` (module doc).
fn avg(x: &[f64], dt: f64, w: f64) -> Vec<f64> {
    let k = window(w, dt);
    // running sums of the values, and of how many are not numbers
    let (mut c, mut bad) = (Vec::with_capacity(x.len() + 1), Vec::with_capacity(x.len() + 1));
    c.push(0.0f64);
    bad.push(0usize);
    for &v in x {
        let fin = v.is_finite();
        c.push(c[c.len() - 1] + if fin { v } else { 0.0 });
        bad.push(bad[bad.len() - 1] + (!fin) as usize);
    }
    (0..x.len())
        .map(|i| {
            let lo = (i + 1).saturating_sub(k);
            if bad[i + 1] > bad[lo] {
                f64::NAN
            } else {
                (c[i + 1] - c[lo]) / (i + 1 - lo) as f64
            }
        })
        .collect()
}

/// `lowpass` (module doc).
fn lowpass(x: &[f64], dt: f64, fc: f64) -> Vec<f64> {
    let rc = 1.0 / (2.0 * std::f64::consts::PI * fc);
    let a = dt / (rc + dt);
    let mut y: Option<f64> = None;
    x.iter()
        .map(|&v| {
            if !v.is_finite() {
                return f64::NAN;
            }
            let n = match y {
                None => v,
                Some(p) => p + a * (v - p),
            };
            y = Some(n);
            n
        })
        .collect()
}

/// A value of the window and the sample it is (`median`'s heaps): ordered by value (`total_cmp`, the zeros made
/// +0.0 first so that equal values are equal bits), then by sample.
#[derive(Clone, Copy, PartialEq)]
struct Held(f64, usize);

impl Eq for Held {}
impl Ord for Held {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&o.0).then(self.1.cmp(&o.1))
    }
}
impl PartialOrd for Held {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

/// `median` (module doc), without sorting each window: the window's values that are numbers kept in two heaps, the
/// lower half (the most on top) and the upper (the least on top), the lower one as many or one more; a value that
/// leaves the window counted out of its half at once and taken out of the heap when it comes to the top (each heap
/// cleared of them when they are most of it). O(log w) a sample; the same values as sorting the window (a zero
/// 0.0, as numpy's).
fn median(x: &[f64], dt: f64, w: f64) -> Vec<f64> {
    use std::cmp::Reverse;
    use std::collections::BinaryHeap;
    let k = window(w, dt);
    let n = x.len();
    let mut lo: BinaryHeap<Held> = BinaryHeap::new();
    let mut hi: BinaryHeap<Reverse<Held>> = BinaryHeap::new();
    // which half each sample of the window went to (a ring of the window's length)
    let ring = k.min(n).max(1);
    let mut in_lo = vec![false; ring];
    let (mut n_lo, mut n_hi, mut nan) = (0usize, 0usize, 0usize);
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let start = (i + 1).saturating_sub(k);
        // the sample that leaves
        if i >= k {
            let j = i - k;
            if x[j].is_nan() {
                nan -= 1;
            } else if in_lo[j % ring] {
                n_lo -= 1;
            } else {
                n_hi -= 1;
            }
        }
        let prune_lo = |lo: &mut BinaryHeap<Held>| {
            while lo.peek().is_some_and(|h| h.1 < start) {
                lo.pop();
            }
        };
        let prune_hi = |hi: &mut BinaryHeap<Reverse<Held>>| {
            while hi.peek().is_some_and(|h| h.0.1 < start) {
                hi.pop();
            }
        };
        // the sample that comes in
        let v = x[i];
        if v.is_nan() {
            nan += 1;
        } else {
            let v = v + 0.0;
            prune_lo(&mut lo);
            prune_hi(&mut hi);
            let to_lo = if n_lo > 0 {
                v <= lo.peek().map_or(f64::INFINITY, |h| h.0)
            } else {
                n_hi == 0 || v <= hi.peek().map_or(f64::INFINITY, |h| h.0.0)
            };
            if to_lo {
                lo.push(Held(v, i));
                n_lo += 1;
            } else {
                hi.push(Reverse(Held(v, i)));
                n_hi += 1;
            }
            in_lo[i % ring] = to_lo;
        }
        // the halves evened
        while n_lo > n_hi + 1 {
            prune_lo(&mut lo);
            let h = lo.pop().expect("a value in the lower half");
            in_lo[h.1 % ring] = false;
            hi.push(Reverse(h));
            n_lo -= 1;
            n_hi += 1;
        }
        while n_hi > n_lo {
            prune_hi(&mut hi);
            let Reverse(h) = hi.pop().expect("a value in the upper half");
            in_lo[h.1 % ring] = true;
            lo.push(h);
            n_hi -= 1;
            n_lo += 1;
        }
        // the heaps cleared of the values gone when those are most of them
        if lo.len() > 2 * n_lo + 64 {
            lo.retain(|h| h.1 >= start);
        }
        if hi.len() > 2 * n_hi + 64 {
            hi.retain(|h| h.0.1 >= start);
        }
        if nan > 0 || n_lo == 0 {
            out.push(f64::NAN);
            continue;
        }
        prune_lo(&mut lo);
        let a = lo.peek().map_or(f64::NAN, |h| h.0);
        out.push(if n_lo > n_hi {
            a + 0.0
        } else {
            prune_hi(&mut hi);
            let b = hi.peek().map_or(f64::NAN, |h| h.0.0);
            (a + b) / 2.0 + 0.0
        });
    }
    out
}

/// A line's value at `t` read between its samples (linearly; `t0` and `dt` its first sample's time and the time
/// between two, in the unit `t` is in); not a number outside them.
pub fn value_at(values: &[f64], t0: f64, dt: f64, t: f64) -> f64 {
    let x = (t - t0) / dt;
    let n = values.len();
    if n == 0 || x.is_nan() || x < -1e-9 || x > (n - 1) as f64 + 1e-9 {
        return f64::NAN;
    }
    let i = (x.floor().max(0.0) as usize).min(n - 1);
    let f = x - i as f64;
    let v0 = values[i];
    if f <= 1e-9 || i + 1 >= n {
        return v0;
    }
    v0 + (values[i + 1] - v0) * f
}

/// A line of samples an expression reads: its values, its first sample's time and the time between two (in any
/// one unit for all the lines: ticks).
pub struct Source<'a> {
    pub values: &'a [f64],
    pub t0: f64,
    pub dt: f64,
}

/// The values of `e` over the samples of its first line (`src[0]`), the other lines read at those times (as they
/// are where their samples are the same, else between their samples, `value_at`); `dt_s` the seconds between two
/// samples of the first line (the functions').
pub fn eval_lines(e: &Expr, src: &[Source], dt_s: f64) -> Vec<f64> {
    let base = &src[0];
    let n = base.values.len();
    let cols: Vec<Vec<f64>> = src
        .iter()
        .map(|a| {
            if a.t0 == base.t0 && a.dt == base.dt && a.values.len() >= n {
                a.values[..n].to_vec()
            } else {
                (0..n)
                    .map(|i| value_at(a.values, a.t0, a.dt, base.t0 + i as f64 * base.dt))
                    .collect()
            }
        })
        .collect();
    e.node.eval(&cols, n, dt_s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(text: &str, cols: &[Vec<f64>], dt: f64) -> Vec<f64> {
        let e = parse(text).unwrap();
        e.node.eval(cols, cols[0].len(), dt)
    }

    #[test]
    fn expressions_read() {
        let e = parse("A0 - A1 * 2").unwrap();
        assert_eq!(e.lines, ["A0", "A1"]);
        assert_eq!(ev("A0 - A1 * 2", &[vec![5.0], vec![1.0]], 1.0), [3.0]);
        assert_eq!(ev("-(A0 + 1e-1) / \"CH 2\"", &[vec![0.9], vec![2.0]], 1.0), [-0.5]);
        for bad in [
            "",
            "1 + 2",
            "A0 +",
            "(A0",
            "A0 A1",
            "A0 % 2",
            "nope(A0)",
            "avg(A0)",
            "avg(A0, 0)",
            "abs(A0, 1)",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        // a line named as a function, without a bracket: a line
        assert_eq!(parse("abs + 1").unwrap().lines, ["abs"]);
    }

    #[test]
    fn functions() {
        let x = vec![0.0, 1.0, -3.0, 4.0, f64::NAN, 2.0];
        assert_eq!(ev("abs(A0)", std::slice::from_ref(&x), 1.0)[..4], [0.0, 1.0, 3.0, 4.0]);
        let s = ev("sqrt(abs(A0))", std::slice::from_ref(&x), 1.0);
        assert_eq!(s[3], 2.0);
        // trapezoids, 0.5 s apart; a step with a value that is not a number adds nothing
        let i = ev("integ(A0)", std::slice::from_ref(&x), 0.5);
        assert_eq!(i, [0.0, 0.25, -0.25, 0.0, 0.0, 0.0]);
        let d = ev("deriv(A0)", &[vec![0.0, 1.0, 4.0, 9.0]], 1.0);
        assert_eq!(d, [1.0, 2.0, 4.0, 5.0]);
        assert!(ev("deriv(A0)", &[vec![1.0]], 1.0)[0].is_nan());
        // 2 samples a window (1.5 s at 1 s: rounded half up); fewer at the start; a NaN spoils its windows
        assert_eq!(window(1.5, 1.0), 2);
        assert_eq!(window(0.1, 1.0), 1);
        let a = ev("avg(A0, 1.5)", &[x], 1.0);
        assert_eq!(a[..4], [0.0, 0.5, -1.0, 0.5]);
        assert!(a[4].is_nan() && a[5].is_nan());
        // a corner of 1/(2 pi) Hz at 1 s a sample: a = 0.5; a value that is not a number leaves it as it was
        let l = ev(
            "lowpass(A0, 0.15915494309189535)",
            &[vec![f64::NAN, 2.0, 4.0, f64::NAN, 0.0]],
            1.0,
        );
        assert!(l[0].is_nan() && l[3].is_nan());
        let near = |a: &[f64], b: &[f64]| a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-12);
        assert!(near(&[l[1], l[2], l[4]], &[2.0, 3.0, 1.5]), "{l:?}");
        let h = ev("highpass(A0, 0.15915494309189535)", &[vec![2.0, 4.0, 0.0]], 1.0);
        assert!(near(&h, &[0.0, 1.0, -1.5]), "{h:?}");
        // 3 samples a window (fewer at the start, two: their mean); a NaN spoils its windows
        let m = ev(
            "median(A0, 3)",
            &[vec![5.0, 1.0, 9.0, 2.0, 2.0, f64::NAN, 7.0, 8.0, 6.0]],
            1.0,
        );
        assert_eq!(m[..5], [5.0, 3.0, 5.0, 2.0, 2.0]);
        assert!(m[5..8].iter().all(|v| v.is_nan()));
        assert_eq!(m[8], 7.0);
        for bad in ["lowpass(A0)", "highpass(A0, 0)", "median(A0, -1)"] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    /// `median` as it was: each window sorted (the reference the heaps are held to).
    fn median_sorted(x: &[f64], dt: f64, w: f64) -> Vec<f64> {
        let k = window(w, dt);
        let mut buf: Vec<f64> = Vec::with_capacity(k);
        (0..x.len())
            .map(|i| {
                let win = &x[(i + 1).saturating_sub(k)..=i];
                if win.iter().any(|v| v.is_nan()) {
                    return f64::NAN;
                }
                buf.clear();
                buf.extend_from_slice(win);
                buf.sort_by(f64::total_cmp);
                let m = buf.len();
                // a zero 0.0 whatever the signs of the zeros (numpy's median's: the two command lines the same)
                if m % 2 == 1 {
                    buf[m / 2] + 0.0
                } else {
                    (buf[m / 2 - 1] + buf[m / 2]) / 2.0 + 0.0
                }
            })
            .collect()
    }

    #[test]
    fn the_heaps_median_is_the_sorted_one() {
        // values with many alike, zeros of either sign, infinities and gaps that are not numbers, windows of 1 to
        // past the whole: the same bits as sorting each window
        let mut seed = 12345u64;
        let mut r = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as u32
        };
        for case in 0..6 {
            let n = [0, 1, 7, 100, 1000, 3000][case];
            let x: Vec<f64> = (0..n)
                .map(|_| match r() % 40 {
                    0 => f64::NAN,
                    1 => -0.0,
                    2 => 0.0,
                    3 => f64::INFINITY,
                    4 => f64::NEG_INFINITY,
                    k if k < 20 => (r() % 5) as f64 - 2.0,
                    _ => (r() % 100000) as f64 / 7.0 - 7000.0,
                })
                .collect();
            for w in [1.0, 2.0, 3.0, 4.0, 9.0, 64.0, 65.0, 500.0, 5000.0] {
                let (a, b) = (median(&x, 1.0, w), median_sorted(&x, 1.0, w));
                let same = a
                    .iter()
                    .zip(&b)
                    .all(|(p, q)| p.to_bits() == q.to_bits() || (p.is_nan() && q.is_nan()));
                assert!(same && a.len() == b.len(), "{n} {w}");
            }
        }
    }

    #[test]
    fn a_median_of_zero_is_positive() {
        // windows of 1, 2 and 3 over zeros of either sign: always +0.0 (numpy's)
        let x = [-0.0, -0.0, 0.0, -0.0, -0.0, -0.0];
        for w in [1.0, 2.0, 3.0] {
            let m = median(&x, 1.0, w);
            assert!(m.iter().all(|v| v.to_bits() == 0), "{w} {m:?}");
        }
    }

    #[test]
    fn text_and_units() {
        let e = parse("integ(A0 * 2) + avg(A1, 1e-3)").unwrap();
        let t = e
            .node
            .text(&e.lines, &|n| if n == "A0" { (10.0, 1.0) } else { (1.0, 0.0) });
        assert_eq!(t, "(integ(((A0 * 10.0 + 1.0) * 2.0)) + avg(A1, 0.001))");
        assert!(parse(&t).is_ok());
        let u = |s: &str| parse(s).unwrap().node.unit(&["V".into(), "A".into()]);
        assert_eq!(u("integ(A0)").as_deref(), Some("V·s"));
        assert_eq!(u("deriv(A0 * A1)").as_deref(), Some("V·A/s"));
        assert_eq!(u("sqrt(A0)").as_deref(), Some("√V"));
        assert_eq!(u("abs(A0) + avg(A0, 1)").as_deref(), Some("V"));
    }
}
