//! What a capture is for, set before it (docs/tutorial.md §4.2, steps 2 to 4): the buses to measure, each a
//! protocol, its speed when known and its lines on the device (the app gives it free channels and names them by
//! their roles), the rate they need (10 / T: ten samples in the shortest time T a bus's reading needs, docs/
//! capturing.md §2; at least 5 / T), and the pass conditions the result is judged by.
//!
//! They are part of the capture's form ([`crate::capture::Settings`]: kept in presets, `wireskein-rs capture
//! --preset` reads them too) and go into the recording a capture makes: the buses as analysis hints
//! (`view/hints.json`, the hints analyze takes: each bus a protocol on its lines, with its baud, SCL rate or bit
//! rate), the conditions as `view/conditions.json` (wireskein-format §5.12), which the summary's verdict judges
//! (`crate::summary::conditions_verdict`).
//!
//! No bus listed is "Automatic (find them)": the lines chosen are captured and the analysis finds what is on them
//! (it does so for the lines no bus names, either way).

use crate::capture::{LineChoice, Settings};
use crate::hints::Hint;
use crate::protocols::{ManualBus, Role, protocol};
use crate::text::{Lang, tr};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// The share of T a sample is wanted at: ten samples in T (the standard), at least five.
pub const SAMPLES_IN_T: f64 = 10.0;
pub const SAMPLES_IN_T_LEAST: f64 = 5.0;

/// The roles that are a bus's clock (its T is half a clock period; a bus without one: a bit).
const CLOCKS: &[&str] = &["clk", "scl", "sck", "swclk", "tck", "tckc", "mdc"];

/// A bus to measure.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlanBus {
    pub protocol: String,
    /// its speed: a clocked bus's clock (Hz), another's bit rate (a UART's baud, CAN's bit/s); None: not known
    pub speed: Option<f64>,
    /// each role's line, by the device's line id (`D1`); a role left out has no line (yet)
    pub pins: Vec<(String, String)>,
    /// the name chosen for a role's line among those it offers (`name_choices`: a UART's data TX or RX); a role left
    /// out takes its default (`base_name`)
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<(String, String)>,
}

/// The pass conditions (step 4): the result passes when every one ticked holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Conditions {
    /// every bus to measure found (confirmed or likely, on its lines); with none listed, a bus found at all
    pub all_found: bool,
    /// no item a bus read failed its checks
    pub no_errors: bool,
    /// no data lost
    pub no_loss: bool,
}

/// The entry's format (`view/conditions.json`).
pub const CONDITIONS_FORMAT: &str = "wireskein-view-conditions/1";
/// The entry's name in a recording.
pub const CONDITIONS_ENTRY: &str = "view/conditions.json";

impl Conditions {
    pub const KEYS: [&'static str; 3] = ["all_found", "no_errors", "no_loss"];
    /// Whether any is ticked.
    pub fn any(&self) -> bool {
        self.all_found || self.no_errors || self.no_loss
    }
    pub fn get(&self, key: &str) -> bool {
        match key {
            "all_found" => self.all_found,
            "no_errors" => self.no_errors,
            "no_loss" => self.no_loss,
            _ => false,
        }
    }
    pub fn set(&mut self, key: &str, on: bool) -> Result<(), String> {
        match key {
            "all_found" => self.all_found = on,
            "no_errors" => self.no_errors = on,
            "no_loss" => self.no_loss = on,
            _ => return Err(format!("no pass condition {key}")),
        }
        Ok(())
    }
    /// The text key of a condition's name.
    pub fn text_key(key: &str) -> &'static str {
        match key {
            "all_found" => "plan.cond_all_found",
            "no_errors" => "plan.cond_no_errors",
            _ => "plan.cond_no_loss",
        }
    }
    /// As the recording keeps them (`{"format", "conditions": {"all_found": true, ...}}`, the ticked ones only).
    pub fn entry(&self) -> Value {
        let mut c = Map::new();
        for k in Self::KEYS {
            if self.get(k) {
                c.insert(k.into(), Value::Bool(true));
            }
        }
        json!({"format": CONDITIONS_FORMAT, "conditions": c})
    }
    /// Of such an entry (None: not one; a key this version does not know left out).
    pub fn of_entry(v: &Value) -> Option<Conditions> {
        if v.get("format").and_then(|f| f.as_str()) != Some(CONDITIONS_FORMAT) {
            return None;
        }
        let c = v.get("conditions")?.as_object()?;
        let mut out = Conditions::default();
        for (k, on) in c {
            let _ = out.set(k, on.as_bool().unwrap_or(false));
        }
        Some(out)
    }
    /// Of an entry's bytes.
    pub fn of_bytes(data: &[u8]) -> Option<Conditions> {
        Conditions::of_entry(&serde_json::from_slice(data).ok()?)
    }
}

/// The roles a bus of `protocol` is given lines for (its first set of roles; a role of many lines once, as name0).
pub fn roles_of(protocol_name: &str) -> Vec<Role> {
    let Some(p) = protocol(protocol_name) else {
        return vec![];
    };
    p.role_sets
        .first()
        .map(|set| {
            set.iter()
                .map(|r| Role {
                    name: if r.many { format!("{}0", r.name) } else { r.name.clone() },
                    many: false,
                    optional: r.optional,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Whether `protocol` has a clock line (its speed is the clock's).
pub fn clocked(protocol_name: &str) -> bool {
    roles_of(protocol_name)
        .iter()
        .any(|r| CLOCKS.contains(&r.name.as_str()))
}

/// The names a role's line may be given in its stead, the first the default (none: only `role_name`'s): a UART's
/// data line TX or RX, as its direction is not the bus's to say (the line from the target, the one to it). A table,
/// for any other role whose line's name tells what the bus cannot.
pub fn name_choices(protocol_name: &str, role: &str) -> &'static [&'static str] {
    match (protocol_name, role) {
        ("uart", "data") => &["TX", "RX"],
        _ => &[],
    }
}

/// The name a role's line is given: SPI's clock SCLK, a protocol of one line by the protocol (UART, CAN), else the
/// role's name (SCL, SDA, MOSI, CS). (A bus's own: `base_name`, with the choices of `name_choices`.)
pub fn role_name(protocol_name: &str, role: &str) -> String {
    if protocol_name == "spi" && role == "clk" {
        return "SCLK".into();
    }
    if roles_of(protocol_name).len() == 1 {
        return protocol_name.to_uppercase();
    }
    role.to_uppercase()
}

/// The name bus `bus`'s role's line is given (`SCL`, `TX`): the one chosen for it (`PlanBus::names`), else, for a
/// role with names to choose from (`name_choices`), the next of them among the buses of its protocol in turn (the
/// first UART's data TX, the second's RX, a third's TX again: TX2 once named), else `role_name`'s.
pub fn base_name(s: &Settings, bus: usize, role: &str) -> String {
    let Some(b) = s.buses.get(bus) else {
        return role.to_uppercase();
    };
    if let Some((_, n)) = b.names.iter().find(|(r, _)| r == role) {
        return n.clone();
    }
    let choices = name_choices(&b.protocol, role);
    if choices.is_empty() {
        return role_name(&b.protocol, role);
    }
    let k = s.buses[..bus].iter().filter(|o| o.protocol == b.protocol).count();
    choices[k % choices.len()].to_string()
}

/// A name chosen for bus `bus`'s role's line among those it offers (None: back to its default), its line named so
/// unless the user named it.
pub fn set_name(s: &mut Settings, bus: usize, role: &str, name: Option<String>) -> Result<(), String> {
    let b = s.buses.get_mut(bus).ok_or(format!("no bus {bus} to measure"))?;
    let choices = name_choices(&b.protocol, role);
    if let Some(n) = &name
        && !choices.contains(&n.as_str())
    {
        return Err(format!(
            "{} {role}: {n} is not one of its names ({})",
            b.protocol,
            if choices.is_empty() {
                "none".to_string()
            } else {
                choices.join(", ")
            }
        ));
    }
    b.names.retain(|(r, _)| r != role);
    if let Some(n) = name {
        b.names.push((role.to_string(), n));
    }
    // the names by role given back, then given again in the buses' order with this line's (TX and RX swapped come out
    // TX and RX, not RX2; a name the user gave stays, a line not named by its role keeps its id)
    let mut named: Vec<String> = s.buses[bus]
        .pins
        .iter()
        .filter(|(r, _)| r == role)
        .map(|(_, l)| l.clone())
        .collect();
    for (id, _, _) in taken(s) {
        if let Some(l) = s.lines.iter_mut().find(|l| l.id == id)
            && l.name != l.id
            && is_role_name(&l.name)
        {
            l.name = l.id.clone();
            named.push(id);
        }
    }
    name_lines(s, &named);
    Ok(())
}

impl PlanBus {
    /// T, the shortest time its reading needs, seconds: half its clock's period, or a bit (None: no speed).
    pub fn t_s(&self) -> Option<f64> {
        let f = self.speed.filter(|f| *f > 0.0 && f.is_finite())?;
        Some(if clocked(&self.protocol) { 0.5 / f } else { 1.0 / f })
    }
    /// The rate it wants (10 / T) and the least it can be read at (5 / T), Hz.
    pub fn needs(&self) -> Option<(f64, f64)> {
        let t = self.t_s()?;
        // (whole hertz: T of a round speed is not round in binary)
        Some(((SAMPLES_IN_T / t).round(), (SAMPLES_IN_T_LEAST / t).round()))
    }
    /// The line of a role (its device id).
    pub fn pin(&self, role: &str) -> Option<&str> {
        self.pins.iter().find(|(r, _)| r == role).map(|(_, l)| l.as_str())
    }
    /// Its speed as the analysis's hint takes it (`baud` for a UART, `freq_hz` for I2C's SCL and an SPI's clock,
    /// `bitrate` for CAN).
    fn param(&self) -> Option<(&'static str, Value)> {
        let f = self.speed.filter(|f| *f > 0.0 && f.is_finite())?;
        match self.protocol.as_str() {
            "uart" => Some(("baud", json!(f.round() as u64))),
            "i2c" | "spi" => Some(("freq_hz", json!(f))),
            "can" => Some(("bitrate", json!(f))),
            _ => None,
        }
    }
    /// "i2c (SCL, SDA) 100 kHz": its protocol, its lines by the names recorded, its speed.
    pub fn label(&self, lines: &[LineChoice]) -> String {
        let names: Vec<String> = roles_of(&self.protocol)
            .iter()
            .filter_map(|r| self.pin(&r.name))
            .map(|id| name_of(lines, id))
            .collect();
        let mut s = format!("{} ({})", self.protocol, names.join(", "));
        if let Some(f) = self.speed.filter(|f| *f > 0.0) {
            s += &format!(" {}", speed_text(&self.protocol, f));
        }
        s
    }
}

/// A speed as read: a UART's in bps, a clock's in Hz.
pub fn speed_text(protocol_name: &str, f: f64) -> String {
    if clocked(protocol_name) {
        crate::summary::fmt_rate(f).replace("S/s", "Hz")
    } else {
        format!("{} bps", wireskein_io::pyfmt::g(f, 6))
    }
}

fn name_of(lines: &[LineChoice], id: &str) -> String {
    lines
        .iter()
        .find(|l| l.id == id)
        .map(|l| l.name.trim().to_string())
        .unwrap_or_else(|| id.to_string())
}

/// The lines buses take (device ids), each with its bus and role.
pub fn taken(s: &Settings) -> Vec<(String, usize, String)> {
    let mut out = vec![];
    for (i, b) in s.buses.iter().enumerate() {
        for (r, l) in &b.pins {
            out.push((l.clone(), i, r.clone()));
        }
    }
    out
}

/// A name for a line not used by another line (SCL, then SCL2, SCL3...).
fn unique_name(s: &Settings, id: &str, base: &str) -> String {
    let used = |n: &str| s.lines.iter().any(|l| l.id != id && l.name.trim() == n);
    if !used(base) {
        return base.to_string();
    }
    (2..)
        .map(|k| format!("{base}{k}"))
        .find(|n| !used(n))
        .unwrap_or_default()
}

/// Each line a bus takes turned on. Its name stays as it is (the device's id by default): named by its role only when
/// asked (`name_by_roles`).
pub fn apply_pins(s: &mut Settings) {
    for (id, _, _) in taken(s) {
        if let Some(l) = s.lines.iter_mut().find(|l| l.id == id) {
            l.on = true;
        }
    }
}

/// Each line a bus takes named by its role (`CaptureCmd::NameByRoles`), unless the user named it (its name is not its
/// id).
pub fn name_by_roles(s: &mut Settings) {
    let all: Vec<String> = taken(s).into_iter().map(|t| t.0).collect();
    name_lines(s, &all);
}

/// The lines `ids` a bus takes turned on and named by their roles, unless the user named them.
fn name_lines(s: &mut Settings, ids: &[String]) {
    for (id, bus, role) in taken(s).into_iter().filter(|t| ids.contains(&t.0)) {
        let base = base_name(s, bus, &role);
        let name = unique_name(s, &id, &base);
        if let Some(l) = s.lines.iter_mut().find(|l| l.id == id) {
            l.on = true;
            if l.name.trim().is_empty() || l.name == l.id {
                l.name = name;
            }
        }
    }
}

/// A bus added: its roles given the first free lines in the device's order (a line no bus takes), turned on; a role left without one when none is free (the form says so). Its index.
pub fn add_bus(s: &mut Settings, protocol_name: &str, speed: Option<f64>) -> Result<usize, String> {
    if protocol(protocol_name).is_none() {
        return Err(format!("no protocol {protocol_name}"));
    }
    let used: Vec<String> = taken(s).into_iter().map(|(l, _, _)| l).collect();
    let mut free = s.lines.iter().map(|l| l.id.clone()).filter(|id| !used.contains(id));
    let pins = roles_of(protocol_name)
        .into_iter()
        .filter_map(|r| free.next().map(|id| (r.name, id)))
        .collect();
    // a role with names to choose from given the first another bus of its protocol has not (a UART's TX, then RX)
    let names = roles_of(protocol_name)
        .into_iter()
        .filter_map(|r| {
            let c = name_choices(protocol_name, &r.name);
            let others: Vec<String> = (0..s.buses.len())
                .filter(|&i| s.buses[i].protocol == protocol_name)
                .map(|i| base_name(s, i, &r.name))
                .collect();
            let n = c.iter().find(|n| !others.iter().any(|o| o == *n)).or(c.first())?;
            Some((r.name, n.to_string()))
        })
        .collect();
    s.buses.push(PlanBus {
        protocol: protocol_name.into(),
        speed: speed.filter(|f| *f > 0.0),
        pins,
        names,
    });
    apply_pins(s);
    Ok(s.buses.len() - 1)
}

/// A bus taken out: the lines it named given their ids back (still taken: the user chose them).
pub fn remove_bus(s: &mut Settings, i: usize) -> Result<(), String> {
    if i >= s.buses.len() {
        return Err(format!("no bus {i} to measure"));
    }
    let b = s.buses.remove(i);
    release(s, &b.pins.iter().map(|(_, l)| l.clone()).collect::<Vec<_>>());
    Ok(())
}

/// Lines no bus takes any more, named by a role, given their ids back.
fn release(s: &mut Settings, ids: &[String]) {
    let still: Vec<String> = taken(s).into_iter().map(|(l, _, _)| l).collect();
    for id in ids {
        if still.contains(id) {
            continue;
        }
        if let Some(l) = s.lines.iter_mut().find(|l| &l.id == id)
            && l.name != l.id
            && is_role_name(&l.name)
        {
            l.name = l.id.clone();
        }
    }
}

/// Whether a name is one the app gives a role (SCL, SDA2, UART, TX...), to give back when its bus goes.
fn is_role_name(n: &str) -> bool {
    let base = n.trim_end_matches(|c: char| c.is_ascii_digit());
    crate::protocols::protocols().iter().any(|p| {
        roles_of(&p.name)
            .iter()
            .any(|r| role_name(&p.name, &r.name) == base || name_choices(&p.name, &r.name).contains(&base))
    })
}

/// A role's line set (a device id) or let go.
pub fn set_pin(s: &mut Settings, bus: usize, role: &str, line: Option<String>) -> Result<(), String> {
    let b = s.buses.get_mut(bus).ok_or(format!("no bus {bus} to measure"))?;
    if !roles_of(&b.protocol).iter().any(|r| r.name == role) {
        return Err(format!("{} has no role {role}", b.protocol));
    }
    let before: Vec<String> = b
        .pins
        .iter()
        .filter(|(r, _)| r == role)
        .map(|(_, l)| l.clone())
        .collect();
    b.pins.retain(|(r, _)| r != role);
    if let Some(id) = line {
        // in the roles' order
        let order: Vec<String> = roles_of(&b.protocol).into_iter().map(|r| r.name).collect();
        b.pins.push((role.to_string(), id));
        b.pins
            .sort_by_key(|(r, _)| order.iter().position(|o| o == r).unwrap_or(usize::MAX));
    }
    release(s, &before);
    apply_pins(s);
    Ok(())
}

/// The pins on lines the device has not let go (another device opened).
pub fn fit_pins(s: &mut Settings) {
    let ids: Vec<String> = s.lines.iter().map(|l| l.id.clone()).collect();
    for b in &mut s.buses {
        b.pins.retain(|(_, l)| ids.contains(l));
    }
}

/// The first thing wrong with the buses to measure (None: they can be captured): an unknown protocol, a role that
/// needs a line without one, a line the device has not, a line in two buses, a line a bus takes turned off.
pub fn problem(s: &Settings, lang: Lang) -> Option<String> {
    let t = |k| tr(k, lang);
    let mut seen: Vec<(String, usize)> = vec![];
    for (i, b) in s.buses.iter().enumerate() {
        if protocol(&b.protocol).is_none() {
            return Some(format!("{}: {}", b.protocol, t("plan.no_protocol")));
        }
        for r in roles_of(&b.protocol).iter().filter(|r| !r.optional) {
            if b.pin(&r.name).is_none() {
                return Some(fill(
                    t("plan.no_line"),
                    &[("bus", b.protocol.clone()), ("role", role_name(&b.protocol, &r.name))],
                ));
            }
        }
        for (r, id) in &b.pins {
            let Some(l) = s.lines.iter().find(|l| &l.id == id) else {
                return Some(fill(t("plan.no_such_line"), &[("line", id.clone())]));
            };
            if !l.on {
                return Some(fill(
                    t("plan.line_off"),
                    &[("line", id.clone()), ("role", role_name(&b.protocol, r))],
                ));
            }
            if let Some((_, j)) = seen.iter().find(|(x, j)| x == id && *j != i) {
                return Some(fill(
                    t("plan.two_buses"),
                    &[
                        ("line", id.clone()),
                        ("a", s.buses[*j].protocol.clone()),
                        ("b", b.protocol.clone()),
                    ],
                ));
            }
            seen.push((id.clone(), i));
        }
    }
    None
}

/// What is given beyond the channels, in a line ("SPI, I2C given · 8 named · 2 conditions"), so that what was given
/// last time is seen without opening it; None: nothing.
pub fn given(s: &Settings, lang: Lang) -> Option<String> {
    let t = |k: &'static str| tr(k, lang);
    let mut out = vec![];
    if !s.buses.is_empty() {
        let mut names: Vec<String> = vec![];
        for b in &s.buses {
            let n = crate::lane_info::protocol_name(&b.protocol);
            if !names.contains(&n) {
                names.push(n);
            }
        }
        out.push(fill(t("cap.given_buses"), &[("what", names.join(t("results.and")))]));
    }
    let named = s
        .lines
        .iter()
        .chain(&s.analog)
        .filter(|l| !l.name.trim().is_empty() && l.name != l.id)
        .count();
    let conditions = Conditions::KEYS.iter().filter(|k| s.conditions.get(k)).count();
    for (n, k) in [(named, "cap.given_names"), (conditions, "cap.given_conditions")] {
        if n > 0 {
            out.push(fill(t(k), &[("n", n.to_string())]));
        }
    }
    (!out.is_empty()).then(|| out.join(" · "))
}

/// The rate the buses want (10 / T of the fastest), Hz; None when no bus has a speed.
pub fn wanted_rate(s: &Settings) -> Option<f64> {
    s.buses
        .iter()
        .filter_map(|b| b.needs())
        .map(|(w, _)| w)
        .reduce(f64::max)
}

/// The rate to capture at for the buses: the least of `offered` (the device's rates, low to high) at or above
/// what they want, else the fastest offered (the device's highest: a bus under 5 / T then says so). None when no
/// bus has a speed.
pub fn rate_for(s: &Settings, offered: &[u64]) -> Option<u64> {
    let want = wanted_rate(s)?;
    let mut sorted = offered.to_vec();
    sorted.sort_unstable();
    sorted
        .iter()
        .copied()
        .find(|r| *r as f64 >= want - 1e-6)
        .or_else(|| sorted.last().copied())
}

/// A bus's rate as the form shows it: what it wants, the least it is read at, and why it is short (▲).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BusRate {
    pub bus: usize,
    pub want_hz: f64,
    pub least_hz: f64,
    /// the rate is under 5 / T: why (None: it reads)
    pub short: Option<String>,
}

/// Each bus with a speed, against the rate set (`rate_max`: the device's highest with the lines chosen).
pub fn bus_rates(s: &Settings, rate_max: Option<u64>, lang: Lang) -> Vec<BusRate> {
    let fmt = crate::summary::fmt_rate;
    s.buses
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            let (want, least) = b.needs()?;
            let short = (s.rate_hz as f64 + 1e-6 < least).then(|| {
                let mut text = fill(
                    tr("plan.short", lang),
                    &[
                        ("bus", b.label(&s.lines)),
                        ("least", fmt(least)),
                        ("rate", fmt(s.rate_hz as f64)),
                    ],
                );
                if let Some(m) = rate_max.filter(|m| (*m as f64) < least) {
                    text += &fill(tr("plan.short_device", lang), &[("max", fmt(m as f64))]);
                }
                text
            });
            Some(BusRate {
                bus: i,
                want_hz: want,
                least_hz: least,
                short,
            })
        })
        .collect()
}

/// The buses as analysis hints (each with every role that needs a line given one: a protocol on these lines, by
/// the names recorded, with its speed as the hint takes it).
pub fn hints(s: &Settings) -> Vec<Hint> {
    s.buses
        .iter()
        .filter(|b| {
            roles_of(&b.protocol)
                .iter()
                .filter(|r| !r.optional)
                .all(|r| b.pin(&r.name).is_some())
                && !b.pins.is_empty()
        })
        .map(|b| {
            let mut params = Map::new();
            if let Some((k, v)) = b.param() {
                params.insert(k.into(), v);
            }
            Hint::Is(ManualBus {
                protocol: b.protocol.clone(),
                pins: b
                    .pins
                    .iter()
                    .map(|(r, id)| (r.clone(), name_of(&s.lines, id)))
                    .collect(),
                params,
            })
        })
        .collect()
}

/// The recording's entries the form gives a capture: its buses' hints (`view/hints.json`) and its conditions
/// (`view/conditions.json`), as values (None: none to keep).
pub fn entries(s: &Settings) -> (Option<Value>, Option<Value>) {
    let h = hints(s);
    let hints = (!h.is_empty()).then(|| crate::hints::analyze_hints(&h, &[]));
    let conds = s.conditions.any().then(|| s.conditions.entry());
    (hints, conds)
}

/// The same as files' bytes (`view/hints.json` in its format, `view/conditions.json`), to write with a capture.
pub fn entry_files(s: &Settings) -> Vec<(String, Vec<u8>)> {
    let (h, c) = entries(s);
    let mut out = vec![];
    if let Some(h) = h {
        let j = wireskein_io::write::j_of(&h);
        out.push((
            wireskein_io::markers::VIEW_HINTS.to_string(),
            wireskein_io::markers::view_hints_entry(&j).into_bytes(),
        ));
    }
    if let Some(c) = c {
        out.push((
            CONDITIONS_ENTRY.to_string(),
            serde_json::to_vec_pretty(&c).unwrap_or_default(),
        ));
    }
    out
}

/// Buses of a recording's hints (`Hint::Is`), on a device's lines: each hint line by the device line it was
/// captured from (`recorded`: the recording's `probe_channels`, name → device id), else by the line of that name,
/// else of that id, else left without one (the form says so). Their speeds from the hints' baud, SCL rate or bit
/// rate.
pub fn buses_of_hints(hints: &[Hint], lines: &[LineChoice], recorded: &Map<String, Value>) -> Vec<PlanBus> {
    hints
        .iter()
        .filter_map(|h| match h {
            Hint::Is(b) => Some(b),
            _ => None,
        })
        .map(|b| {
            let speed = ["baud", "freq_hz", "bitrate"]
                .iter()
                .find_map(|k| b.params.get(*k).and_then(|v| v.as_f64()));
            let mut pins: Vec<(String, String)> = b
                .pins
                .iter()
                .filter_map(|(r, name)| {
                    let was = recorded.get(name).and_then(|v| v.as_str());
                    lines
                        .iter()
                        .find(|l| Some(l.id.as_str()) == was)
                        .or_else(|| lines.iter().find(|l| l.name.trim() == name))
                        .or_else(|| lines.iter().find(|l| &l.id == name))
                        .map(|l| (r.clone(), l.id.clone()))
                })
                .collect();
            // in the roles' order (a hints object keeps them by name)
            let order: Vec<String> = roles_of(&b.protocol).into_iter().map(|r| r.name).collect();
            pins.sort_by_key(|(r, _)| order.iter().position(|o| o == r).unwrap_or(usize::MAX));
            // a name chosen among a role's (a UART's RX) kept as chosen: its line named so again
            let names = b
                .pins
                .iter()
                .filter_map(|(r, name)| {
                    let base = name.trim_end_matches(|c: char| c.is_ascii_digit());
                    name_choices(&b.protocol, r)
                        .contains(&base)
                        .then(|| (r.clone(), base.to_string()))
                })
                .collect();
            PlanBus {
                protocol: b.protocol.clone(),
                speed,
                pins,
                names,
            }
        })
        .collect()
}

/// The demo device's buses (`demo:buses`, wireskein_capture::demo_buses): a UART on D0 (TX), I2C on D1 and D2, SPI
/// on D3 to D6, a UART on D7 (RX), each at its speed.
pub fn demo_buses() -> Vec<PlanBus> {
    use wireskein_capture::demo_buses as d;
    let pins = |p: &[(&str, &str)]| p.iter().map(|(r, l)| (r.to_string(), l.to_string())).collect();
    let names = pins;
    vec![
        PlanBus {
            protocol: "uart".into(),
            speed: Some(d::UART_BAUD),
            pins: pins(&[("data", "D0")]),
            names: names(&[("data", "TX")]),
        },
        PlanBus {
            protocol: "i2c".into(),
            speed: Some(d::I2C_HZ),
            pins: pins(&[("scl", "D1"), ("sda", "D2")]),
            names: vec![],
        },
        PlanBus {
            protocol: "spi".into(),
            speed: Some(d::SPI_HZ),
            pins: pins(&[("clk", "D3"), ("mosi", "D4"), ("miso", "D5"), ("cs", "D6")]),
            names: vec![],
        },
        PlanBus {
            protocol: "uart".into(),
            speed: Some(d::UART2_BAUD),
            pins: pins(&[("data", "D7")]),
            names: names(&[("data", "RX")]),
        },
    ]
}

pub fn fill(template: &str, args: &[(&str, String)]) -> String {
    let mut s = template.to_string();
    for (k, v) in args {
        let at = format!("{{{k}}}");
        if v == "1" {
            s = one_counted(&s, &at);
        }
        s = s.replace(&at, v);
    }
    s
}

/// The word of one thing: "errors" is "error", "losses" "loss" (what is no plural stays).
pub fn singular(word: &str) -> &str {
    let kept = ["ss", "us", "is"].iter().any(|e| word.ends_with(e));
    match word.strip_suffix("sses") {
        Some(_) => &word[..word.len() - 2],
        None if kept || word.len() < 4 => word,
        None => word.strip_suffix('s').unwrap_or(word),
    }
}

/// `n` things as they are said: "1 error", "2 errors".
pub fn counted(n: usize, word: &str) -> String {
    format!("{n} {}", if n == 1 { singular(word) } else { word })
}

/// The words of a template counted by `at` ("{n} errors", "{n} more losses") as of one.
fn one_counted(template: &str, at: &str) -> String {
    let mut parts = template.split(at);
    let mut out = parts.next().unwrap_or("").to_string();
    for p in parts {
        out += at;
        let skip = if p.starts_with(" more ") { 6 } else { 1 };
        let len = p.bytes().skip(skip).take_while(u8::is_ascii_lowercase).count();
        match p.starts_with(' ') && len > 0 {
            true => {
                out += &p[..skip];
                out += singular(&p[skip..skip + len]);
                out += &p[skip + len..];
            }
            false => out += p,
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(n: usize) -> Vec<LineChoice> {
        (0..n)
            .map(|k| LineChoice {
                id: format!("D{k}"),
                name: format!("D{k}"),
                on: false,
            })
            .collect()
    }

    #[test]
    fn one_thing_is_said_as_one() {
        let said = |t: &str, n: &str| fill(t, &[("n", n.to_string())]);
        assert_eq!(said("{n} errors", "1"), "1 error");
        assert_eq!(said("{n} errors", "21"), "21 errors");
        assert_eq!(said("Read, with {n} errors", "1"), "Read, with 1 error");
        assert_eq!(said("{n} more losses", "1"), "1 more loss");
        assert_eq!(
            said("{n} lines: a change goes to all", "1"),
            "1 line: a change goes to all"
        );
        for same in [
            "{n} did not answer",
            "{n} s",
            "{n} ms",
            "エラー {n} 件",
            "{n}",
            "{n} unread",
        ] {
            assert_eq!(said(same, "1"), same.replace("{n}", "1"));
        }
        assert_eq!(counted(1, "transactions"), "1 transaction");
        assert_eq!(counted(0, "bytes"), "0 bytes");
        assert_eq!(counted(1, "accesses"), "1 access");
    }

    #[test]
    fn a_bus_takes_free_lines_named_by_their_roles() {
        let mut s = Settings {
            lines: lines(8),
            ..Default::default()
        };
        add_bus(&mut s, "i2c", Some(100e3)).unwrap();
        add_bus(&mut s, "i2c", None).unwrap();
        assert_eq!(
            s.buses[0].pins,
            [("scl".into(), "D0".into()), ("sda".into(), "D1".into())]
        );
        assert_eq!(s.buses[1].pins[0].1, "D2");
        let ids = |s: &Settings| s.lines.iter().take(4).map(|l| l.name.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&s), ["D0", "D1", "D2", "D3"], "named only when asked");
        name_by_roles(&mut s);
        let names = ids(&s);
        assert_eq!(names, ["SCL", "SDA", "SCL2", "SDA2"]);
        assert!(s.lines[..4].iter().all(|l| l.on) && !s.lines[4].on);
        add_bus(&mut s, "uart", Some(9600.0)).unwrap();
        assert_eq!(s.lines[4].name, "D4");
        name_by_roles(&mut s);
        assert_eq!(s.lines[4].name, "TX");
        assert_eq!(given(&s, Lang::En).unwrap(), "I2C, UART given · 5 named");
        // taken out: the names given back, the lines still taken
        remove_bus(&mut s, 1).unwrap();
        assert_eq!(s.lines[2].name, "D2");
        assert!(s.lines[2].on);
        assert_eq!(problem(&s, Lang::En), None);
        // a role moved onto a line another bus takes
        set_pin(&mut s, 1, "data", Some("D0".into())).unwrap();
        assert!(problem(&s, Lang::En).unwrap().contains("D0"));
    }

    #[test]
    fn the_rate_is_ten_samples_in_t_and_a_bus_under_five_says_why() {
        let mut s = Settings {
            lines: lines(8),
            buses: demo_buses(),
            ..Default::default()
        };
        name_by_roles(&mut s);
        // I2C at 100 kHz: T 5 us, 2 MS/s; the UART at 115200: 1.152 MS/s
        assert!((wanted_rate(&s).unwrap() - 2e6).abs() < 1.0);
        let steps = crate::capture::rate_steps(200_000_000);
        assert_eq!(rate_for(&s, &steps), Some(2_000_000));
        // a device that reaches 500 kS/s at most: its highest; I2C (least 1 MS/s) and the UART at 115200 bps
        // (least 576 kS/s) short, the SPI at 50 kHz (least 500 kS/s) and the UART at 57600 bps read
        assert_eq!(rate_for(&s, &crate::capture::rate_steps(500_000)), Some(500_000));
        s.rate_hz = 500_000;
        let r = bus_rates(&s, Some(500_000), Lang::En);
        let short: Vec<usize> = r.iter().filter(|b| b.short.is_some()).map(|b| b.bus).collect();
        assert_eq!(short, [0, 1]);
        assert!(r[1].short.as_ref().unwrap().contains("1 MS/s"), "{:?}", r[1].short);
        assert!(r[1].short.as_ref().unwrap().contains("500 kS/s"), "{:?}", r[1].short);
        let names: Vec<&str> = s.lines.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["TX", "SCL", "SDA", "SCLK", "MOSI", "MISO", "CS", "RX"]);
    }

    #[test]
    fn the_buses_become_hints_and_come_back_from_them() {
        let mut s = Settings {
            lines: lines(8),
            buses: demo_buses(),
            ..Default::default()
        };
        name_by_roles(&mut s);
        let h = hints(&s);
        assert_eq!(h.len(), 4);
        let v = crate::hints::analyze_hints(&h, &[]);
        assert_eq!(v["pins"]["TX"]["baud"], 115200);
        assert_eq!(v["buses"][1]["params"]["freq_hz"], 100e3);
        // an SPI's clock too (the analysis's expected clock)
        assert_eq!(v["buses"][2]["params"]["freq_hz"], 50e3);
        // back, on another device's lines of the same names
        let back = buses_of_hints(&crate::hints::from_analyze(&v), &s.lines, &Map::new());
        assert_eq!(back, s.buses);
        // the conditions as the recording keeps them
        let c = Conditions {
            all_found: true,
            no_loss: true,
            ..Default::default()
        };
        assert_eq!(Conditions::of_entry(&c.entry()), Some(c));
        assert_eq!(c.entry()["conditions"], json!({"all_found": true, "no_loss": true}));
    }
}
