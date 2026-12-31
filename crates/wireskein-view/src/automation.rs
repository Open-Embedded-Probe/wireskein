//! Automated actions (bench/notes gui study §18.120): rules the user sets in the app, "when this happens, do that",
//! as an oscilloscope's actions (a capture saved each time it ends, the next one started, a marker at each failure
//! of the mask). The automation API's events (`events`, docs/interface.md §7.1) do the same from a script outside;
//! a rule does it without one.
//!
//! A rule ([`Rule`]) is an event ([`Event`]), a condition (`at_least`, `every`), actions ([`Action`]) and how many
//! times it acts (`times`: then it turns itself off). The rules are the user's way of working, not a property of a
//! recording: the desktop app keeps them in gui.json, the web in the browser's storage; as a file to take elsewhere
//! (`AutoCmd::Export` / `Import`, `{"wireskein_rules": 1, "rules": [...]}`).
//!
//! The core decides: a frontend calls [`Session::automate`] each frame (where it polls the events), with its clock's
//! Unix seconds. The events are found by comparing with what was last seen: a capture's end by its id (once its
//! recording is open and its jobs are done, so the mask and the limits are worked out first), the mask's and the
//! limits' failures past the most seen on the recording (a recording opened again, a capture's, from 0). The actions
//! go through [`Session::apply`] as the user's commands do. One level deep: after the actions, what they changed at
//! once is taken as seen (a marker added, a recording opened is no event); a capture an action started ends later,
//! a new event (a loop of captures is made so, and stopped by `times`). Each rule acts at most once in a pass.

use crate::Tick;
use crate::session::{Delivery, Outcome, Session};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, VecDeque};

/// The last entries of a rule's log kept.
pub const LOG_MAX: usize = 20;
/// The most markers one action of a rule adds.
pub const MARK_MAX: usize = 100;
/// The most rules.
pub const RULES_MAX: usize = 64;
/// The rules file's mark (`{"wireskein_rules": 1, "rules": [...]}`).
pub const RULES_FILE: &str = "wireskein_rules";

/// What a rule waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Event {
    /// a capture ended (done or failed), its recording open and its jobs done; its count: the losses
    CaptureEnd,
    /// a capture ended with data lost (as `CaptureEnd`, when it lost any); its count: the losses
    Loss,
    /// the mask test found failed sweeps past the most seen on the recording; its count: the failed sweeps
    MaskFail,
    /// the measurements' limits failed past the most seen on the recording; its count: the failures
    LimitFail,
    /// an analysis was put in place (the automatic one, a decode, the buses asked for by hand; a failed one too);
    /// its count: the claims
    AnalysisEnd,
    /// a pattern search ended with hits; its count: the hits
    PatternHit,
    /// a run's verification ended with results NG; its count: those results
    RunNg,
}

impl Event {
    pub const ALL: [Event; 7] = [
        Event::CaptureEnd,
        Event::Loss,
        Event::MaskFail,
        Event::LimitFail,
        Event::AnalysisEnd,
        Event::PatternHit,
        Event::RunNg,
    ];
    /// Its name in a rules file ("capture_end").
    pub fn key(self) -> &'static str {
        match self {
            Event::CaptureEnd => "capture_end",
            Event::Loss => "loss",
            Event::MaskFail => "mask_fail",
            Event::LimitFail => "limit_fail",
            Event::AnalysisEnd => "analysis_end",
            Event::PatternHit => "pattern_hit",
            Event::RunNg => "run_ng",
        }
    }
    /// The text key of its name.
    pub fn text_key(self) -> &'static str {
        match self {
            Event::CaptureEnd => "auto.ev_capture_end",
            Event::Loss => "auto.ev_loss",
            Event::MaskFail => "auto.ev_mask_fail",
            Event::LimitFail => "auto.ev_limit_fail",
            Event::AnalysisEnd => "auto.ev_analysis_end",
            Event::PatternHit => "auto.ev_pattern_hit",
            Event::RunNg => "auto.ev_run_ng",
        }
    }
    /// Whether it happens at places in the recording (a mark can be put there).
    pub fn has_places(self) -> bool {
        matches!(self, Event::MaskFail | Event::LimitFail | Event::PatternHit)
    }
}

/// A comparison of a condition on the measurements.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmpOp {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

impl CmpOp {
    /// Their signs, the longer first.
    const ALL: [(&'static str, CmpOp); 6] = [
        ("<=", CmpOp::Le),
        (">=", CmpOp::Ge),
        ("==", CmpOp::Eq),
        ("!=", CmpOp::Ne),
        ("<", CmpOp::Lt),
        (">", CmpOp::Gt),
    ];
    fn holds(self, a: f64, b: f64) -> bool {
        match self {
            CmpOp::Lt => a < b,
            CmpOp::Le => a <= b,
            CmpOp::Gt => a > b,
            CmpOp::Ge => a >= b,
            CmpOp::Eq => a == b,
            CmpOp::Ne => a != b,
        }
    }
}

/// A rule's condition on the measurements table (`Rule::when`): two expressions of the table's values compared.
#[derive(Clone, Debug, PartialEq)]
pub struct Cond {
    pub left: crate::custom::Node,
    pub op: CmpOp,
    pub right: crate::custom::Node,
}

/// A condition as typed read: `EXPR OP EXPR`, OP one of `< <= > >= == !=`, each side an expression in the
/// language of the measurements' own items (`custom`) over the table's values alone: numbers, `+ - * /`,
/// brackets, `abs` `sqrt` `log10`, `LINE.QUANTITY` (`D0.frequency`) and the items of one's own by name. What reads
/// the waveform over a window (`mean(A0)`, `edges(D0)`, `span`) is refused: a condition reads the table as it is.
pub fn parse_cond(text: &str) -> Result<Cond, String> {
    // the comparison: the first outside quotes
    let cs: Vec<char> = text.chars().collect();
    let mut quote = None;
    let mut found = None;
    for i in 0..cs.len() {
        let c = cs[i];
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if c == '"' || c == '`' => quote = Some(c),
            None => {
                let rest: String = cs[i..cs.len().min(i + 2)].iter().collect();
                if let Some((s, op)) = CmpOp::ALL.iter().find(|(s, _)| rest.starts_with(s)) {
                    found = Some((i, s.len(), *op));
                    break;
                }
            }
        }
    }
    let (at, len, op) = found.ok_or("a comparison is needed (< <= > >= == !=)")?;
    let left: String = cs[..at].iter().collect();
    let right: String = cs[at + len..].iter().collect();
    let side = |t: &str| -> Result<crate::custom::Node, String> {
        let t = t.trim();
        let e = crate::custom::parse(t).map_err(|e| format!("{t}: {e}"))?;
        if !e.series.is_empty() || !e.digital.is_empty() || reads_windows(&e.node) {
            return Err(format!(
                "{t}: only the table's values (LINE.QUANTITY, items) and numbers"
            ));
        }
        Ok(e.node)
    };
    Ok(Cond {
        left: side(&left)?,
        op,
        right: side(&right)?,
    })
}

fn reads_windows(n: &crate::custom::Node) -> bool {
    use crate::custom::Node;
    match n {
        Node::Span | Node::Agg(..) | Node::Dig(..) => true,
        Node::Neg(a) | Node::Fun(_, a) => reads_windows(a),
        Node::Bin(_, a, b) => reads_windows(a) || reads_windows(b),
        _ => false,
    }
}

/// What gives a condition the table's values: a line's quantity, or (no quantity) an item's value; None: not there.
pub type Values<'a> = &'a dyn Fn(&str, Option<crate::limits::Quantity>) -> Option<f64>;

/// An expression of the table's values worked out (not a number when a value is not there).
pub fn eval_node(n: &crate::custom::Node, value: Values) -> f64 {
    use crate::custom::{Fun, Node};
    match n {
        Node::Num(v) => *v,
        Node::Neg(a) => -eval_node(a, value),
        Node::Bin(op, a, b) => {
            let (x, y) = (eval_node(a, value), eval_node(b, value));
            match op {
                '+' => x + y,
                '-' => x - y,
                '*' => x * y,
                _ => x / y,
            }
        }
        Node::Fun(f, a) => {
            let x = eval_node(a, value);
            match f {
                Fun::Abs => x.abs(),
                Fun::Sqrt => x.sqrt(),
                Fun::Log10 => x.log10(),
            }
        }
        Node::Ref(l, q) => value(l, Some(*q)).unwrap_or(f64::NAN),
        Node::Item(i) => value(i, None).unwrap_or(f64::NAN),
        Node::Span | Node::Agg(..) | Node::Dig(..) => f64::NAN,
    }
}

impl Cond {
    /// Whether it holds (a side not a number: no).
    pub fn holds(&self, value: Values) -> bool {
        let (a, b) = (eval_node(&self.left, value), eval_node(&self.right, value));
        !a.is_nan() && !b.is_nan() && self.op.holds(a, b)
    }
}

/// What a rule does.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// a command of the catalogue by its id ("capture.repeat", "marker.save"), made in the session's context when it
    /// acts (`Session::command_for`)
    Command(String),
    /// the recording a capture gave (in memory) written to a file named by the pattern (`{date}`: UTC as
    /// 20261209T153000Z, `{n}`: the rule's acting's number from 1, `{title}`: the recording's name without its
    /// extension); relative to the app's working directory; never over a file there (native)
    Save(String),
    /// a marker at each new place of the event (a failed sweep's crossing, a limit's failure), not twice at one
    /// place, at most `MARK_MAX` an acting
    Mark,
    /// a notice in the app (`Delivery::Note`), its text with `{event}`, `{count}`, `{n}`, `{date}`, `{title}`,
    /// `{file}` filled in
    Notify(String),
    /// a sound played (`Delivery::Sound`): the desktop app the system's, the web app a short tone
    Sound,
    /// a program run (the desktop app only, `Automation::programs`; `automation_run`): its arguments as given, one
    /// by one, no shell between, each with `{file}` (the recording's file, or the one an action before saved),
    /// `{event}`, `{count}`, `{n}`, `{date}`, `{title}` filled in; stopped past `timeout` seconds. Its end comes
    /// later, in the rule's log. Only a rule written in the app runs one: an imported one comes off, and the
    /// automation API cannot put one in place or turn one on (`Session::brings_program`)
    Run {
        program: String,
        #[serde(default)]
        args: Vec<String>,
        #[serde(default = "timeout_default")]
        timeout: f64,
    },
}

fn timeout_default() -> f64 {
    60.0
}

impl Action {
    /// Whether it runs a program.
    pub fn is_program(&self) -> bool {
        matches!(self, Action::Run { .. })
    }
}

impl Rule {
    /// Whether one of its actions runs a program.
    pub fn runs_program(&self) -> bool {
        self.then.iter().any(Action::is_program)
    }
}

/// A rule: when `on` happens (and its count is at least `at_least`, the measurements meet `when`, and it is the
/// `every`-th time), do `then`; at most `times` times, then off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    #[serde(default)]
    pub name: String,
    pub on: Event,
    #[serde(default)]
    pub at_least: Option<u64>,
    #[serde(default)]
    pub every: Option<u32>,
    #[serde(default)]
    pub times: Option<u32>,
    /// a condition on the measurements table as it is when the event is found (`parse_cond`: `D0.frequency >
    /// 1e6`, `power < 0.5`); not met when there is no table or a value it reads is not there
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    pub then: Vec<Action>,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

/// An entry of a rule's log: when it acted (the frontend's Unix seconds), on what, and how it went.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LogEntry {
    pub at: f64,
    pub event: Event,
    pub count: u64,
    pub ok: bool,
    pub text: String,
}

/// What a rule did since it was turned on.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct RuleState {
    /// its events that met `at_least` (counted for `every`)
    pub met: u64,
    /// the times it acted
    pub fired: u64,
    /// when it acted last (Unix seconds)
    pub last: Option<f64>,
    /// the last `LOG_MAX` actings, the latest last
    pub log: VecDeque<LogEntry>,
}

/// A change of the rules.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AutoCmd {
    /// a rule added at the end (checked: `Session::check_rule`)
    Add(Rule),
    /// a rule put in place of rule `index` (its log kept, its counts from 0)
    Replace {
        index: usize,
        rule: Rule,
    },
    Remove(usize),
    /// a rule turned on (its counts from 0) or off
    Enable {
        index: usize,
        on: bool,
    },
    /// the rules the app kept, put in place (those that do not check are kept, off)
    SetRules(Vec<Rule>),
    /// the rules as a file's text (`Outcome::Text`, JSON)
    Export,
    /// the rules of such a file added (one of the same name replaced)
    Import(String),
    /// every rule's log emptied
    ClearLog,
    /// the rules' notices shown by the system's notifications too (the desktop app's choice, kept in its settings;
    /// the frontend shows them, `Automation::system_notices`)
    SystemNotices(bool),
}

/// The rules and what was seen of the session.
#[derive(Clone, Debug, Default)]
pub struct Automation {
    pub rules: Vec<Rule>,
    /// each rule's, in its order
    pub states: Vec<RuleState>,
    seen: Seen,
    /// the pattern searches and the runs' verifications that ended (counted where they land)
    pub(crate) patterns_done: u64,
    pub(crate) runs_done: u64,
    /// a rule may run a program (the desktop app sets it; never in a browser)
    pub programs: bool,
    /// a rule's notice (`Delivery::Note`) shown by the system's notifications too (`AutoCmd::SystemNotices`)
    pub system_notices: bool,
    /// the file an action of the rule acting saved (`{file}`)
    saved: Option<String>,
    /// the programs running
    #[cfg(feature = "native")]
    running: crate::automation_run::Programs,
}

impl Automation {
    /// How many programs of the rules run.
    pub fn programs_running(&self) -> usize {
        #[cfg(feature = "native")]
        {
            self.running.len()
        }
        #[cfg(not(feature = "native"))]
        {
            0
        }
    }
    /// Whether rule `i`'s program still runs.
    pub fn runs_program(&self, _i: usize) -> bool {
        #[cfg(feature = "native")]
        {
            self.running.runs(_i)
        }
        #[cfg(not(feature = "native"))]
        {
            false
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Seen {
    /// the last capture whose end was taken
    capture: Option<u64>,
    /// the recording (its generation) and the most failed sweeps / limit failures seen on it
    mask: (u64, u64),
    limit: (u64, u64),
    /// the analyses put in place, the pattern searches and the runs' verifications that ended, as last seen (None:
    /// not looked at yet: what was there before is no event)
    analysis: Option<u64>,
    pattern: Option<u64>,
    run: Option<u64>,
    /// the places each rule marked on the recording (its generation)
    marked: (u64, BTreeSet<(usize, Tick)>),
}

/// An event found.
#[derive(Clone, Debug)]
struct Happened {
    event: Event,
    count: u64,
    /// its places (ticks), when it has them
    at: Vec<Tick>,
}

/// The rules as a file's text.
pub fn rules_text(rules: &[Rule]) -> String {
    #[derive(Serialize)]
    struct File<'a> {
        wireskein_rules: u32,
        rules: &'a [Rule],
    }
    serde_json::to_string_pretty(&File {
        wireskein_rules: 1,
        rules,
    })
    .unwrap_or_default()
}

/// Rules read from such a text (refused: not JSON, not a rules file, a number past 1, a rule that does not read).
pub fn rules_from_text(text: &str) -> Result<Vec<Rule>, String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    match v.get(RULES_FILE).and_then(|n| n.as_u64()) {
        Some(1) => {}
        Some(n) => return Err(format!("{RULES_FILE} {n}")),
        None => return Err(format!("no {RULES_FILE}")),
    }
    serde_json::from_value(v.get("rules").cloned().unwrap_or_default()).map_err(|e| e.to_string())
}

/// Unix seconds as UTC "20261209T153000Z".
pub fn utc_stamp(unix_s: f64) -> String {
    let s = if unix_s.is_finite() { unix_s.floor() as i64 } else { 0 };
    let (days, secs) = (s.div_euclid(86_400), s.rem_euclid(86_400));
    // the civil date of a day count (Howard Hinnant's days_from_civil, backwards)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

/// A save's pattern filled in.
pub fn save_name(pattern: &str, unix_s: f64, n: u64, title: &str) -> String {
    let stem = match title.rsplit_once('.') {
        Some((a, _)) if !a.is_empty() => a,
        _ => title,
    };
    let stem: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || "-_ ()".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect();
    pattern
        .replace("{date}", &utc_stamp(unix_s))
        .replace("{n}", &n.to_string())
        .replace("{title}", stem.trim())
}

/// A rule as the panels show it: its event, its condition and its actions as text.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RuleTexts {
    pub event: String,
    pub when: String,
    pub then: String,
}

impl Session {
    /// The catalogue's commands a rule can do (not the frontend's own), with their labels, in the catalogue's order.
    pub fn auto_commands(&self) -> Vec<(&'static str, &'static str)> {
        crate::command::CATALOGUE
            .iter()
            .filter(|c| matches!(self.command_for(c.id), Some(x) if !matches!(x, crate::command::Command::Ui(_))))
            .map(|c| (c.id, c.label(self.lang)))
            .collect()
    }

    /// An action as text: a program with each of its arguments as given (in brackets, so what runs is seen).
    pub fn action_text(&self, a: &Action) -> String {
        let lang = self.lang;
        let tr = move |k| crate::text::tr(k, lang);
        match a {
            Action::Command(id) => crate::command::CATALOGUE
                .iter()
                .find(|c| c.id == id)
                .map(|c| c.label(self.lang).to_string())
                .unwrap_or_else(|| id.clone()),
            Action::Save(p) => format!("{} {p}", tr("auto.act_save")),
            Action::Mark => tr("auto.act_mark").to_string(),
            Action::Notify(t) => format!("{} {t}", tr("auto.act_notify")),
            Action::Sound => tr("auto.act_sound").to_string(),
            Action::Run { program, args, timeout } => {
                let args: Vec<String> = args.iter().map(|a| format!("[{a}]")).collect();
                format!(
                    "{} {program} {} ({} {timeout} s)",
                    tr("auto.act_run"),
                    args.join(" "),
                    tr("auto.timeout")
                )
            }
        }
    }

    /// A rule's event, condition and actions as text (as both apps show them).
    pub fn rule_texts(&self, r: &Rule) -> RuleTexts {
        let lang = self.lang;
        let tr = move |k| crate::text::tr(k, lang);
        let mut when = vec![];
        if let Some(n) = r.at_least {
            when.push(format!("{} {n}", tr("auto.at_least")));
        }
        if let Some(n) = r.every {
            when.push(format!("{} {n}", tr("auto.every")));
        }
        if let Some(c) = &r.when {
            when.push(format!("{} {c}", tr("auto.when")));
        }
        if let Some(n) = r.times {
            when.push(format!("{} {n}", tr("auto.times")));
        }
        let then: Vec<String> = r.then.iter().map(|a| self.action_text(a)).collect();
        RuleTexts {
            event: tr(r.on.text_key()).to_string(),
            when: when.join(", "),
            then: then.join(" → "),
        }
    }

    /// Whether a rule can be put in place: at least one action; a condition on the measurements that reads; each
    /// command a catalogue one that is not the frontend's own; a save with a name (and not in a browser); a mark on
    /// an event with places.
    pub fn check_rule(&self, r: &Rule) -> Result<(), String> {
        let lang = self.lang;
        let tr = move |k| crate::text::tr(k, lang);
        if r.then.is_empty() {
            return Err(tr("auto.no_action").into());
        }
        if r.every == Some(0) || r.times == Some(0) {
            return Err(tr("auto.zero").into());
        }
        if let Some(c) = &r.when {
            parse_cond(c).map_err(|e| format!("{}: {e}", tr("auto.when_bad")))?;
        }
        for a in &r.then {
            match a {
                Action::Command(id) => match self.command_for(id) {
                    None => return Err(format!("{}: {id}", tr("auto.no_command"))),
                    Some(crate::command::Command::Ui(_)) => {
                        return Err(format!("{}: {id}", tr("auto.ui_command")));
                    }
                    Some(_) => {}
                },
                Action::Save(p) => {
                    if !cfg!(feature = "native") {
                        return Err(tr("msg.native_only").into());
                    }
                    if p.trim().is_empty() {
                        return Err(tr("auto.no_name").into());
                    }
                }
                Action::Mark => {
                    if !r.on.has_places() {
                        return Err(tr("auto.mark_no_places").into());
                    }
                }
                Action::Notify(_) | Action::Sound => {}
                Action::Run { program, timeout, .. } => {
                    if !cfg!(feature = "native") || !self.auto.programs {
                        return Err(tr("auto.no_programs").into());
                    }
                    if program.trim().is_empty() {
                        return Err(tr("auto.no_program").into());
                    }
                    if !(*timeout > 0.0 && *timeout <= 3600.0) {
                        return Err(format!("{}: {timeout}", tr("auto.bad_seconds")));
                    }
                }
            }
        }
        Ok(())
    }

    /// Whether a change of the rules would put in place, or turn on, one that runs a program: what only the app's
    /// own panel and settings may do (the automation API is refused it: a script outside does not get to run
    /// programs through the app). An import does not (what it brings comes off).
    pub fn brings_program(&self, c: &AutoCmd) -> bool {
        match c {
            AutoCmd::Add(r) | AutoCmd::Replace { rule: r, .. } => r.runs_program(),
            AutoCmd::SetRules(v) => v.iter().any(|r| r.enabled && r.runs_program()),
            AutoCmd::Enable { index, on: true } => self.auto.rules.get(*index).is_some_and(Rule::runs_program),
            _ => false,
        }
    }

    /// The rules as they were before an edit put back (`undo`). A rule added or taken away: the later rules'
    /// programs running and places marked follow its number, the one put back with its counts and log as they were;
    /// a rule changed in place with its own; the others keep theirs.
    pub(crate) fn rules_put_back(&mut self, rules: Vec<Rule>, states: Vec<RuleState>) {
        let a = &mut self.auto;
        let (now, then) = (a.rules.len(), rules.len());
        let first = (0..now.min(then))
            .find(|&i| a.rules[i] != rules[i])
            .unwrap_or(now.min(then));
        let marked = &mut a.seen.marked.1;
        if then == now + 1 && a.rules[first..] == rules[first + 1..] {
            // a rule taken away put back at `first`
            #[cfg(feature = "native")]
            a.running.inserted(first);
            *marked = marked
                .iter()
                .map(|&(r, t)| (if r >= first { r + 1 } else { r }, t))
                .collect();
            let st = states.get(first).cloned().unwrap_or_default();
            a.states.insert(first, st);
        } else if now == then + 1 && a.rules[first + 1..] == rules[first..] {
            // a rule added taken away
            #[cfg(feature = "native")]
            a.running.removed(first);
            *marked = marked
                .iter()
                .filter(|(r, _)| *r != first)
                .map(|&(r, t)| (if r > first { r - 1 } else { r }, t))
                .collect();
            a.states.remove(first);
        } else if now == then {
            for (i, st) in states.into_iter().enumerate() {
                if a.rules[i] != rules[i] {
                    a.states[i] = st;
                }
            }
        } else {
            // many at once (an import): as they were
            a.states = states;
            a.states.resize(then, RuleState::default());
            marked.clear();
        }
        a.rules = rules;
    }

    pub(crate) fn apply_auto(&mut self, c: AutoCmd) -> Result<Outcome, String> {
        let lang = self.lang;
        let tr = move |k| crate::text::tr(k, lang);
        let no_rule = |i: usize| format!("{}: {i}", tr("auto.no_rule"));
        match c {
            AutoCmd::Add(r) => {
                self.check_rule(&r)?;
                if self.auto.rules.len() >= RULES_MAX {
                    return Err(format!("{} ({RULES_MAX})", tr("auto.too_many")));
                }
                self.auto.rules.push(r);
                self.auto.states.push(RuleState::default());
            }
            AutoCmd::Replace { index, rule } => {
                if index >= self.auto.rules.len() {
                    return Err(no_rule(index));
                }
                self.check_rule(&rule)?;
                self.auto.rules[index] = rule;
                let st = &mut self.auto.states[index];
                (st.met, st.fired) = (0, 0);
            }
            AutoCmd::Remove(i) => {
                if i >= self.auto.rules.len() {
                    return Err(no_rule(i));
                }
                self.auto.rules.remove(i);
                self.auto.states.remove(i);
                #[cfg(feature = "native")]
                self.auto.running.removed(i);
                // the places it marked, and the later rules' numbers
                let m = &mut self.auto.seen.marked.1;
                *m = m
                    .iter()
                    .filter(|(r, _)| *r != i)
                    .map(|&(r, t)| (if r > i { r - 1 } else { r }, t))
                    .collect();
            }
            AutoCmd::Enable { index, on } => {
                if index >= self.auto.rules.len() {
                    return Err(no_rule(index));
                }
                if on && !self.auto.rules[index].enabled {
                    self.check_rule(&self.auto.rules[index].clone())?;
                    let st = &mut self.auto.states[index];
                    (st.met, st.fired) = (0, 0);
                }
                self.auto.rules[index].enabled = on;
            }
            AutoCmd::SetRules(rules) => {
                let mut rules: Vec<Rule> = rules.into_iter().take(RULES_MAX).collect();
                for r in &mut rules {
                    if self.check_rule(r).is_err() {
                        r.enabled = false;
                    }
                }
                // (one that stays as it was keeps its counts and its log)
                let was = |r: &Rule| self.auto.rules.iter().position(|x| x == r);
                self.auto.states = (rules.iter())
                    .map(|r| {
                        was(r)
                            .and_then(|k| self.auto.states.get(k))
                            .cloned()
                            .unwrap_or_default()
                    })
                    .collect();
                self.auto.rules = rules;
                self.auto.seen.marked.1.clear();
            }
            AutoCmd::Export => {
                return Ok(Outcome::Text {
                    name: "wireskein-rules.json".into(),
                    mime: "application/json",
                    text: rules_text(&self.auto.rules),
                });
            }
            AutoCmd::Import(text) => {
                let got = rules_from_text(&text).map_err(|e| format!("{}: {e}", tr("auto.file_bad")))?;
                for r in &got {
                    self.check_rule(r)
                        .map_err(|e| format!("{} {}: {e}", tr("auto.rule"), r.name))?;
                }
                for mut r in got {
                    // a program comes off: the user reads what it runs in the table and turns it on
                    let mut st = RuleState::default();
                    if r.runs_program() && r.enabled {
                        r.enabled = false;
                        st.log.push_back(LogEntry {
                            at: 0.0,
                            event: r.on,
                            count: 0,
                            ok: false,
                            text: tr("auto.imported_off").into(),
                        });
                    }
                    match self
                        .auto
                        .rules
                        .iter()
                        .position(|x| !r.name.is_empty() && x.name == r.name)
                    {
                        Some(i) => {
                            self.auto.rules[i] = r;
                            self.auto.states[i] = st;
                        }
                        None => {
                            if self.auto.rules.len() >= RULES_MAX {
                                return Err(format!("{} ({RULES_MAX})", tr("auto.too_many")));
                            }
                            self.auto.rules.push(r);
                            self.auto.states.push(st);
                        }
                    }
                }
            }
            AutoCmd::ClearLog => {
                for st in &mut self.auto.states {
                    st.log.clear();
                }
            }
            AutoCmd::SystemNotices(on) => self.auto.system_notices = on,
        }
        Ok(Outcome::None)
    }

    fn wants(&self, e: Event) -> bool {
        self.auto.rules.iter().any(|r| r.enabled && r.on == e)
    }

    /// The mask's failures past the most seen on the recording (and that most moved on).
    fn mask_happened(&mut self) -> Option<Happened> {
        let generation = self.doc.as_ref()?.generation;
        if !self.persist.mask.on {
            return None;
        }
        let v = self.persist_view()?;
        let m = v.mask.as_ref()?;
        let failed = m.failed as u64;
        let (g, most) = self.auto.seen.mask;
        let most = if g == generation { most } else { 0 };
        self.auto.seen.mask = (generation, most.max(failed));
        (failed > most).then(|| Happened {
            event: Event::MaskFail,
            count: failed,
            at: m.fails.iter().map(|f| f.at.round().max(0.0) as Tick).collect(),
        })
    }

    /// The limits' failures past the most seen on the recording.
    fn limit_happened(&mut self) -> Option<Happened> {
        let generation = self.doc.as_ref()?.generation;
        let t = self.measures.table.as_ref()?;
        if self.measures.job.is_some() {
            return None;
        }
        let failed = t.fails_total;
        let (g, most) = self.auto.seen.limit;
        let most = if g == generation { most } else { 0 };
        self.auto.seen.limit = (generation, most.max(failed));
        (failed > most).then(|| Happened {
            event: Event::LimitFail,
            count: failed,
            at: t.fails.iter().map(|f| f.at).collect(),
        })
    }

    /// The capture's end not yet taken, once its recording is open (no question waits) and its jobs are done; with
    /// its losses, a loss too.
    fn capture_happened(&mut self, take: bool) -> Vec<Happened> {
        use crate::capture::RunState;
        let Some(r) = self.capture.run.as_ref() else {
            return vec![];
        };
        let lost = match &r.state {
            RunState::Done { lost } => *lost as u64,
            RunState::Failed(_) => 0,
            _ => return vec![],
        };
        if self.auto.seen.capture == Some(r.id) {
            return vec![];
        }
        if take && (self.captured.is_some() || self.confirm.is_some() || self.busy() || self.capture.busy()) {
            return vec![];
        }
        self.auto.seen.capture = Some(r.id);
        if !take {
            return vec![];
        }
        let end = |event| Happened {
            event,
            count: lost,
            at: vec![],
        };
        // the loss first: said of before the recording is saved or the next is started
        let mut out = vec![];
        if lost > 0 {
            out.push(end(Event::Loss));
        }
        out.push(end(Event::CaptureEnd));
        out
    }

    /// The analyses put in place, the pattern searches and the runs' verifications that ended since last looked
    /// (the first look only takes them as seen). `wants`: whether a rule waits for each.
    fn counted_happened(&mut self, wants: [bool; 3]) -> Vec<Happened> {
        let now = [self.analysis_gen, self.auto.patterns_done, self.auto.runs_done];
        let seen = [
            &mut self.auto.seen.analysis,
            &mut self.auto.seen.pattern,
            &mut self.auto.seen.run,
        ];
        let mut new = [false; 3];
        for (k, s) in seen.into_iter().enumerate() {
            new[k] = s.is_some_and(|x| x != now[k]);
            *s = Some(now[k]);
        }
        let mut out = vec![];
        if wants[0] && new[0] {
            out.push(Happened {
                event: Event::AnalysisEnd,
                count: self.analysis().map_or(0, |a| a.claims.len() as u64),
                at: vec![],
            });
        }
        if wants[1]
            && new[1]
            && let Some(f) = &self.pattern.found
            && f.count > 0
        {
            out.push(Happened {
                event: Event::PatternHit,
                count: f.count,
                at: f.hits.iter().take(MARK_MAX).map(|h| h.at).collect(),
            });
        }
        if wants[2] && new[2] {
            let ng = self.run.as_ref().map_or(0, |r| {
                r.results
                    .iter()
                    .filter(|x| x.status == crate::run::RunStatus::Ng)
                    .count() as u64
            });
            if ng > 0 {
                out.push(Happened {
                    event: Event::RunNg,
                    count: ng,
                    at: vec![],
                });
            }
        }
        out
    }

    /// A value of the measurements table as a condition reads it: a line's quantity, or an item's value (None: no
    /// table, its job still running, or not in it).
    pub fn table_value(&self, name: &str, q: Option<crate::limits::Quantity>) -> Option<f64> {
        use crate::stats::LineStats;
        let t = self.measures.table.as_ref().filter(|_| self.measures.job.is_none())?;
        let hz = self.doc.as_ref()?.tick_hz;
        let (_, _, st) = t.lines.iter().find(|(n, _, _)| n == name)?;
        match q {
            Some(q) => crate::stats::quantity_value(st, q, hz),
            None => match st {
                LineStats::Custom(c) => (c.value.n > 0).then_some(c.value.mean),
                _ => None,
            },
        }
    }

    /// Whether rule `r`'s condition on the measurements holds now (none: yes).
    fn cond_holds(&self, r: &Rule) -> bool {
        let Some(text) = &r.when else {
            return true;
        };
        match parse_cond(text) {
            Ok(c) => c.holds(&|n, q| self.table_value(n, q)),
            Err(_) => false,
        }
    }

    /// The rules' pass (each frame, the frontend's clock's Unix seconds): the events found, the rules on them acted;
    /// what the actions changed at once taken as seen. The number of rules that acted.
    pub fn automate(&mut self, now: f64) -> usize {
        let counted = [
            self.wants(Event::AnalysisEnd),
            self.wants(Event::PatternHit),
            self.wants(Event::RunNg),
        ];
        self.programs_ended(now);
        // looked at with no rules too: what ended before a rule was put in place is no event
        let mut found = self.counted_happened(counted);
        if self.auto.rules.is_empty() {
            return 0;
        }
        if self.wants(Event::MaskFail) {
            found.extend(self.mask_happened());
        }
        if self.wants(Event::LimitFail) {
            found.extend(self.limit_happened());
        }
        // the end last: the marks of its failures before it is saved or the next is started
        let take = self.wants(Event::CaptureEnd) || self.wants(Event::Loss);
        found.extend(self.capture_happened(take));
        let mut acted = 0;
        let mut done = vec![false; self.auto.rules.len()];
        for h in &found {
            for i in 0..self.auto.rules.len() {
                let r = &self.auto.rules[i];
                if done[i] || !r.enabled || r.on != h.event || r.at_least.is_some_and(|n| h.count < n) {
                    continue;
                }
                if !self.cond_holds(r) {
                    continue;
                }
                let st = &mut self.auto.states[i];
                st.met += 1;
                if r.every.is_some_and(|n| !st.met.is_multiple_of(u64::from(n))) {
                    continue;
                }
                done[i] = true;
                acted += 1;
                self.act(i, h, now);
            }
        }
        if acted > 0 {
            // one level deep: what the actions changed at once is no event
            if self.wants(Event::MaskFail) {
                let _ = self.mask_happened();
            }
            if self.wants(Event::LimitFail) {
                let _ = self.limit_happened();
            }
            let _ = self.counted_happened([false; 3]);
        }
        acted
    }

    /// A notice's text or a program's argument filled in: `{file}` (the file an action before saved, else the
    /// recording's own file; empty: none), `{event}`, `{count}`, `{n}`, `{date}`, `{title}`.
    fn fill(&self, t: &str, h: &Happened, now: f64, n: u64) -> String {
        let title = self.doc.as_ref().map(|d| d.title.clone()).unwrap_or_default();
        let file = self
            .auto
            .saved
            .clone()
            .or_else(|| match self.doc.as_ref().map(|d| &d.source) {
                #[cfg(feature = "native")]
                Some(crate::document::Source::Path(p)) => Some(p.to_string_lossy().into_owned()),
                _ => None,
            });
        t.replace("{file}", file.as_deref().unwrap_or(""))
            .replace("{event}", h.event.key())
            .replace("{count}", &h.count.to_string())
            .replace("{n}", &n.to_string())
            .replace("{date}", &utc_stamp(now))
            .replace("{title}", &title)
    }

    /// The programs that ended since the last pass, each in its rule's log.
    fn programs_ended(&mut self, _now: f64) {
        #[cfg(feature = "native")]
        for e in self.auto.running.finished() {
            let Some(st) = self.auto.states.get_mut(e.rule) else {
                continue;
            };
            let event = self.auto.rules.get(e.rule).map_or(Event::CaptureEnd, |r| r.on);
            st.log.push_back(LogEntry {
                at: _now,
                event,
                count: 0,
                ok: e.ok,
                text: e.text,
            });
            while st.log.len() > LOG_MAX {
                st.log.pop_front();
            }
        }
    }

    /// Rule `i`'s actions on `h`, in order, up to the first that fails; logged.
    fn act(&mut self, i: usize, h: &Happened, now: f64) {
        let rule = self.auto.rules[i].clone();
        let n = self.auto.states[i].fired + 1;
        let mut said = vec![];
        let mut ok = true;
        self.auto.saved = None;
        for a in &rule.then {
            match self.act_one(i, a, h, now, n) {
                Ok(t) => said.push(t),
                Err(e) => {
                    said.push(e);
                    ok = false;
                    break;
                }
            }
        }
        let st = &mut self.auto.states[i];
        st.fired = n;
        st.last = Some(now);
        st.log.push_back(LogEntry {
            at: now,
            event: h.event,
            count: h.count,
            ok,
            text: said.join("; "),
        });
        while st.log.len() > LOG_MAX {
            st.log.pop_front();
        }
        if rule.times.is_some_and(|t| n >= u64::from(t)) {
            self.auto.rules[i].enabled = false;
        }
    }

    fn act_one(&mut self, i: usize, a: &Action, h: &Happened, now: f64, n: u64) -> Result<String, String> {
        let lang = self.lang;
        let tr = move |k| crate::text::tr(k, lang);
        match a {
            Action::Command(id) => {
                let c = self
                    .command_for(id)
                    .ok_or_else(|| format!("{}: {id}", tr("auto.no_command")))?;
                // (a rule's capture is taken in this tab: its rule counts here)
                self.in_rule = true;
                let r = self.apply(c);
                self.in_rule = false;
                match r? {
                    Outcome::None => {}
                    Outcome::Ui(_) => return Err(format!("{}: {id}", tr("auto.ui_command"))),
                    o => self.push_delivery(Delivery::Outcome(o)),
                }
                Ok(id.clone())
            }
            Action::Save(pattern) => {
                let title = self.doc.as_ref().map(|d| d.title.clone()).unwrap_or_default();
                let path = save_name(pattern, now, n, &title);
                #[cfg(feature = "native")]
                {
                    let p = std::path::Path::new(&path);
                    if p.exists() {
                        return Err(format!("{}: {path}", tr("auto.exists")));
                    }
                    if let Some(dir) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
                        std::fs::create_dir_all(dir).map_err(|e| format!("{path}: {e}"))?;
                    }
                }
                self.apply(crate::command::Command::Capture(crate::capture::CaptureCmd::Save {
                    path: path.clone(),
                }))?;
                self.auto.saved = Some(path.clone());
                Ok(format!("{} {path}", tr("auto.saved")))
            }
            Action::Notify(text) => {
                let t = self.fill(text, h, now, n);
                self.push_delivery(Delivery::Note(t.clone()));
                Ok(format!("{} {t}", tr("auto.act_notify")))
            }
            Action::Sound => {
                self.push_delivery(Delivery::Sound);
                Ok(tr("auto.act_sound").to_string())
            }
            #[cfg(not(feature = "native"))]
            Action::Run { .. } => Err(tr("auto.no_programs").into()),
            #[cfg(feature = "native")]
            Action::Run { program, args, timeout } => {
                if !self.auto.programs {
                    return Err(tr("auto.no_programs").into());
                }
                if self.auto.running.runs(i) {
                    return Err(format!("{}: {program}", tr("auto.still_running")));
                }
                if self.auto.running.len() >= crate::automation_run::RUNNING_MAX {
                    return Err(format!(
                        "{} ({})",
                        tr("auto.too_many_running"),
                        crate::automation_run::RUNNING_MAX
                    ));
                }
                let args: Vec<String> = args.iter().map(|a| self.fill(a, h, now, n)).collect();
                self.auto.running.start(i, program, &args, *timeout)?;
                Ok(format!("{} {program}", tr("auto.started")))
            }
            Action::Mark => {
                let generation = self
                    .doc
                    .as_ref()
                    .ok_or_else(|| tr("auto.no_recording").to_string())?
                    .generation;
                let marked = &mut self.auto.seen.marked;
                if marked.0 != generation {
                    *marked = (generation, BTreeSet::new());
                }
                let mut put = 0;
                let name = tr(match h.event {
                    Event::MaskFail => "auto.mark_mask",
                    Event::PatternHit => "auto.mark_pattern",
                    _ => "auto.mark_limit",
                })
                .to_string();
                let d = self.doc.as_mut().ok_or("no recording open")?;
                for &t in &h.at {
                    if put >= MARK_MAX {
                        break;
                    }
                    if marked.1.insert((i, t)) {
                        put += 1;
                        let k = d.markers.len() + 1;
                        d.markers.add(Some(&format!("{name}{k}")), t, None);
                    }
                }
                Ok(format!("{} {put}", tr("auto.marked")))
            }
        }
    }
}
