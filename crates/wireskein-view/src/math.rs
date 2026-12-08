//! Analog lines made from others by arithmetic (an oscilloscope's math channel: Logic 2 has none, PicoScope's and
//! Saleae's scopes do): an expression of the analog lines by name, numbers, + - * / and brackets, worked out sample
//! by sample: "A0 - A1" (a differential pair), "A0 * A1" (a shunt's voltage times the supply's), "A0 * 2.5 + 0.1"
//! (one scaled and moved). The definitions are kept in the layout (`Layout::math`, view/layout.json,
//! wireskein-format §5.5) on the values as shown (each line's probe and offset applied); the session gives the
//! document the same on the samples as they are (`Math::raw`: every line named replaced by its sample × gain +
//! offset) and the document makes the lines (`Document::set_math`), after the recording's own analog ones, so that
//! the measurements, CSV, the vertical scale and a threshold's digital line (`derived`) read them as any analog
//! line. They are not part of the recording.
//!
//! The first line an expression names gives the new line its samples' times; another's value at those times is
//! read between its two samples (linearly), none (not a number) before its first or after its last. A line may be
//! made from the ones before it in the list (not from itself or one after).

use crate::analog::AnalogLine;
use serde::{Deserialize, Serialize};

/// An analog line made by an expression of others.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Math {
    /// its name (a line of its own: not one of the recording's)
    pub name: String,
    /// the expression as typed ("A0 - A1")
    pub expr: String,
}

impl Math {
    /// The same on the samples as they are: each line named `n` replaced by `(n × gain + offset)` as `map(n)` gives
    /// (lines with no map left as they are). None when the expression does not read.
    pub fn raw(&self, map: impl Fn(&str) -> (f64, f64)) -> Option<Math> {
        let e = parse(&self.expr).ok()?;
        Some(Math {
            name: self.name.clone(),
            expr: e.node.text(&e.lines, &|n| map(n)),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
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
enum Node {
    Num(f64),
    /// the expression's line `i` (`Expr::lines`)
    Line(usize),
    Neg(Box<Node>),
    Bin(Op, Box<Node>, Box<Node>),
}

/// An expression read: its tree and the lines it names, in the order they first come.
#[derive(Clone, Debug, PartialEq)]
pub struct Expr {
    node: Node,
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
        } else if "+-*/()".contains(c) {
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
                if self.peek() != Some(&Tok::Op(')')) {
                    return Err(") missing".into());
                }
                self.at += 1;
                Ok(n)
            }
            Some(Tok::Num(v)) => {
                self.at += 1;
                Ok(Node::Num(v))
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
/// or `` ` ``), numbers (1.5, 2e-3), + - * / and brackets.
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

impl Node {
    fn eval(&self, vals: &[f64]) -> f64 {
        match self {
            Node::Num(v) => *v,
            Node::Line(i) => vals[*i],
            Node::Neg(a) => -a.eval(vals),
            Node::Bin(op, a, b) => op.apply(a.eval(vals), b.eval(vals)),
        }
    }
    /// As text again, fully bracketed, each line through `map` (gain, offset).
    fn text(&self, lines: &[String], map: &dyn Fn(&str) -> (f64, f64)) -> String {
        match self {
            Node::Num(v) => format!("{v:?}"),
            Node::Line(i) => {
                let n = &lines[*i];
                let plain = n.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')
                    && !n.starts_with(|c: char| c.is_ascii_digit() || c == '.');
                let q = if plain {
                    n.clone()
                } else if n.contains('"') {
                    format!("`{n}`")
                } else {
                    format!("\"{n}\"")
                };
                let (g, o) = map(n);
                if g == 1.0 && o == 0.0 {
                    q
                } else {
                    format!("({q} * {g:?} + {o:?})")
                }
            }
            Node::Neg(a) => format!("(-{})", a.text(lines, map)),
            Node::Bin(op, a, b) => format!("({} {} {})", a.text(lines, map), op.sym(), b.text(lines, map)),
        }
    }
    /// Its unit from the lines' (`None`: a number, no unit): + and - keep one unit (two differing: "?"), * and /
    /// put them together ("V·A", "V/A").
    fn unit(&self, units: &[String]) -> Option<String> {
        match self {
            Node::Num(_) => None,
            Node::Line(i) => Some(units[*i].clone()),
            Node::Neg(a) => a.unit(units),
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

/// A line's value at tick `t` read between its samples (linearly); NaN outside them.
fn value_at(a: &AnalogLine, t: f64) -> f64 {
    let x = (t - a.t0) / a.dt;
    let n = a.values.len();
    if n == 0 || x.is_nan() || x < -1e-9 || x > (n - 1) as f64 + 1e-9 {
        return f64::NAN;
    }
    let i = (x.floor() as usize).min(n - 1);
    let f = x - i as f64;
    let v0 = a.values[i] as f64;
    if f <= 1e-9 || i + 1 >= n {
        return v0;
    }
    v0 + (a.values[i + 1] as f64 - v0) * f
}

/// The line `m` makes (its samples' values as they are: `m` on the samples as they are, `Math::raw`), the lines it
/// names found by `find`; its unit from theirs as `unit_of` gives them. Err: the expression does not read or names
/// a line `find` has not.
pub fn make<'a>(
    m: &Math,
    find: &dyn Fn(&str) -> Option<&'a AnalogLine>,
    unit_of: &dyn Fn(&AnalogLine) -> String,
) -> Result<AnalogLine, String> {
    let e = parse(&m.expr)?;
    let src: Vec<&AnalogLine> = e
        .lines
        .iter()
        .map(|n| find(n).ok_or_else(|| format!("{n} is not an analog line")))
        .collect::<Result<_, _>>()?;
    let base = src[0];
    let same: Vec<bool> = src
        .iter()
        .map(|a| a.t0 == base.t0 && a.dt == base.dt && a.values.len() >= base.values.len())
        .collect();
    let mut vals = vec![0.0f64; src.len()];
    let values: Vec<f32> = (0..base.values.len())
        .map(|i| {
            let t = base.t0 + i as f64 * base.dt;
            for (k, a) in src.iter().enumerate() {
                vals[k] = if same[k] { a.values[i] as f64 } else { value_at(a, t) };
            }
            e.node.eval(&vals) as f32
        })
        .collect();
    let units: Vec<String> = src.iter().map(|a| unit_of(a)).collect();
    let unit = e.node.unit(&units).unwrap_or_default();
    Ok(AnalogLine::new(&m.name, &unit, base.t0, base.dt, values))
}

/// The lines these definitions make, in order (a later one may name an earlier one), the others found in `base`;
/// those that cannot be made left out. Units as `unit_of` gives the lines (a made one's own unit is the one its
/// expression gives).
pub fn make_all(
    defs: &[Math],
    base: &[AnalogLine],
    unit_of: &dyn Fn(&AnalogLine) -> String,
) -> Vec<(Math, AnalogLine)> {
    let mut made: Vec<(Math, AnalogLine)> = vec![];
    for m in defs {
        let r = {
            let find = |n: &str| -> Option<&AnalogLine> {
                made.iter()
                    .map(|(_, a)| a)
                    .find(|a| a.name == n)
                    .or_else(|| base.iter().find(|a| a.name == n))
            };
            make(m, &find, unit_of)
        };
        if let Ok(a) = r {
            made.push((m.clone(), a));
        }
    }
    made
}

/// The math lines a job's request carries (`"math"`: on the samples as they are), none when it has none.
pub fn of_request(request: &serde_json::Value) -> Vec<Math> {
    request
        .get("math")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

/// The name a new line made by an expression gets: M1, M2, ... the first not in `taken`.
pub fn fresh_name(taken: &dyn Fn(&str) -> bool) -> String {
    (1..).map(|k| format!("M{k}")).find(|n| !taken(n)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(name: &str, t0: f64, dt: f64, v: &[f32]) -> AnalogLine {
        AnalogLine::new(name, "V", t0, dt, v.to_vec())
    }

    #[test]
    fn expressions_read() {
        let e = parse("A0 - A1 * 2").unwrap();
        assert_eq!(e.lines, ["A0", "A1"]);
        assert_eq!(e.node.eval(&[5.0, 1.0]), 3.0);
        assert_eq!(parse("-(A0 + 1e-1) / \"CH 2\"").unwrap().node.eval(&[0.9, 2.0]), -0.5);
        assert!(parse("").is_err());
        assert!(parse("1 + 2").is_err());
        assert!(parse("A0 +").is_err());
        assert!(parse("(A0").is_err());
        assert!(parse("A0 A1").is_err());
        assert!(parse("A0 % 2").is_err());
    }

    #[test]
    fn raw_puts_the_maps_in() {
        let m = Math {
            name: "M1".into(),
            expr: "A0 - A1".into(),
        };
        let r = m.raw(|n| if n == "A0" { (10.0, 1.0) } else { (1.0, 0.0) }).unwrap();
        assert_eq!(r.expr, "((A0 * 10.0 + 1.0) - A1)");
        let e = parse(&r.expr).unwrap();
        assert_eq!(e.node.eval(&[0.5, 2.0]), 4.0);
    }

    #[test]
    fn lines_made_and_their_units() {
        let a = line("A0", 0.0, 10.0, &[1.0, 2.0, 3.0]);
        let mut b = line("A1", 5.0, 10.0, &[10.0, 20.0, 30.0]);
        b.own_unit = "A".into();
        let base = [a, b];
        let unit = |x: &AnalogLine| x.own_unit.clone();
        let defs = [
            Math {
                name: "S".into(),
                expr: "A0 + 1".into(),
            },
            Math {
                name: "P".into(),
                expr: "A0 * A1".into(),
            },
            Math {
                name: "Q".into(),
                expr: "S - A0".into(),
            },
            Math {
                name: "bad".into(),
                expr: "Z + 1".into(),
            },
        ];
        let made = make_all(&defs, &base, &unit);
        assert_eq!(made.len(), 3);
        assert_eq!(made[0].1.values, [2.0, 3.0, 4.0]);
        assert_eq!(made[0].1.unit, "V");
        // A1 read between its samples: at tick 10 halfway between 10 and 20; before its first, none
        let p = &made[1].1.values;
        assert!(p[0].is_nan());
        assert_eq!(p[1..], [30.0, 75.0]);
        assert_eq!(made[1].1.unit, "V·A");
        assert_eq!(made[2].1.values, [1.0, 1.0, 1.0]);
        assert_eq!(made[2].1.unit, "V");
    }
}
