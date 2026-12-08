//! Analog lines made from others by arithmetic (an oscilloscope's math channel: Logic 2 has none, PicoScope's and
//! Saleae's scopes do): an expression of the analog lines by name, numbers, + - * /, brackets and functions
//! (`abs`, `sqrt`, `integ`, `deriv`, `avg(x, W)`: `wireskein_io::mathexpr`), worked out over the samples:
//! "A0 - A1" (a differential pair), "A0 * A1" (a shunt's voltage times the supply's), "A0 * 2.5 + 0.1" (one scaled
//! and moved), "integ(A0 * A1)" (energy), "avg(A0, 1e-3)" (a millisecond's mean). The definitions are kept in the layout (`Layout::math`, view/layout.json,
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

use wireskein_io::mathexpr;
pub use wireskein_io::mathexpr::{Expr, parse};

/// The line `m` makes (its samples' values as they are: `m` on the samples as they are, `Math::raw`), the lines it
/// names found by `find`; its unit from theirs as `unit_of` gives them; `tick_hz` the ticks a second (the
/// functions' seconds). Worked out in f64 (`wireskein_io::mathexpr`), kept as f32. Err: the expression does not read
/// or names a line `find` has not.
pub fn make<'a>(
    m: &Math,
    find: &dyn Fn(&str) -> Option<&'a AnalogLine>,
    unit_of: &dyn Fn(&AnalogLine) -> String,
    tick_hz: f64,
) -> Result<AnalogLine, String> {
    let e = parse(&m.expr)?;
    let src: Vec<&AnalogLine> = e
        .lines
        .iter()
        .map(|n| find(n).ok_or_else(|| format!("{n} is not an analog line")))
        .collect::<Result<_, _>>()?;
    let base = src[0];
    let vals: Vec<Vec<f64>> = src
        .iter()
        .map(|a| a.values.iter().map(|&v| v as f64).collect())
        .collect();
    let lines: Vec<mathexpr::Source> = src
        .iter()
        .zip(&vals)
        .map(|(a, v)| mathexpr::Source {
            values: v,
            t0: a.t0,
            dt: a.dt,
        })
        .collect();
    let values: Vec<f32> = mathexpr::eval_lines(&e, &lines, base.dt / tick_hz)
        .into_iter()
        .map(|v| v as f32)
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
    tick_hz: f64,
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
            make(m, &find, unit_of, tick_hz)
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
    fn raw_puts_the_maps_in() {
        let m = Math {
            name: "M1".into(),
            expr: "A0 - A1".into(),
        };
        let r = m.raw(|n| if n == "A0" { (10.0, 1.0) } else { (1.0, 0.0) }).unwrap();
        assert_eq!(r.expr, "((A0 * 10.0 + 1.0) - A1)");
        let e = parse(&r.expr).unwrap();
        assert_eq!(e.node.eval(&[vec![0.5], vec![2.0]], 1, 1.0), [4.0]);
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
        let made = make_all(&defs, &base, &unit, 1.0);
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
