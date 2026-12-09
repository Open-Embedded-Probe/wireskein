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
    /// the mask test found failed sweeps past the most seen on the recording; its count: the failed sweeps
    MaskFail,
    /// the measurements' limits failed past the most seen on the recording; its count: the failures
    LimitFail,
}

impl Event {
    pub const ALL: [Event; 3] = [Event::CaptureEnd, Event::MaskFail, Event::LimitFail];
    /// Its name in a rules file ("capture_end").
    pub fn key(self) -> &'static str {
        match self {
            Event::CaptureEnd => "capture_end",
            Event::MaskFail => "mask_fail",
            Event::LimitFail => "limit_fail",
        }
    }
    /// The text key of its name.
    pub fn text_key(self) -> &'static str {
        match self {
            Event::CaptureEnd => "auto.ev_capture_end",
            Event::MaskFail => "auto.ev_mask_fail",
            Event::LimitFail => "auto.ev_limit_fail",
        }
    }
    /// Whether it happens at places in the recording (a mark can be put there).
    pub fn has_places(self) -> bool {
        !matches!(self, Event::CaptureEnd)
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
}

/// A rule: when `on` happens (and its count is at least `at_least`, and it is the `every`-th time), do `then`; at
/// most `times` times, then off.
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
}

/// The rules and what was seen of the session.
#[derive(Clone, Debug, Default)]
pub struct Automation {
    pub rules: Vec<Rule>,
    /// each rule's, in its order
    pub states: Vec<RuleState>,
    seen: Seen,
}

#[derive(Clone, Debug, Default)]
struct Seen {
    /// the last capture whose end was taken
    capture: Option<u64>,
    /// the recording (its generation) and the most failed sweeps / limit failures seen on it
    mask: (u64, u64),
    limit: (u64, u64),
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
        if let Some(n) = r.times {
            when.push(format!("{} {n}", tr("auto.times")));
        }
        let then: Vec<String> = r
            .then
            .iter()
            .map(|a| match a {
                Action::Command(id) => crate::command::CATALOGUE
                    .iter()
                    .find(|c| c.id == id)
                    .map(|c| c.label(self.lang).to_string())
                    .unwrap_or_else(|| id.clone()),
                Action::Save(p) => format!("{} {p}", tr("auto.act_save")),
                Action::Mark => tr("auto.act_mark").to_string(),
            })
            .collect();
        RuleTexts {
            event: tr(r.on.text_key()).to_string(),
            when: when.join(", "),
            then: then.join(" → "),
        }
    }

    /// Whether a rule can be put in place: at least one action; each command a catalogue one that is not the
    /// frontend's own; a save with a name (and not in a browser); a mark on an event with places.
    pub fn check_rule(&self, r: &Rule) -> Result<(), String> {
        let lang = self.lang;
        let tr = move |k| crate::text::tr(k, lang);
        if r.then.is_empty() {
            return Err(tr("auto.no_action").into());
        }
        if r.every == Some(0) || r.times == Some(0) {
            return Err(tr("auto.zero").into());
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
            }
        }
        Ok(())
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
                self.auto.states = vec![RuleState::default(); rules.len()];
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
                for r in got {
                    match self
                        .auto
                        .rules
                        .iter()
                        .position(|x| !r.name.is_empty() && x.name == r.name)
                    {
                        Some(i) => {
                            self.auto.rules[i] = r;
                            self.auto.states[i] = RuleState::default();
                        }
                        None => {
                            if self.auto.rules.len() >= RULES_MAX {
                                return Err(format!("{} ({RULES_MAX})", tr("auto.too_many")));
                            }
                            self.auto.rules.push(r);
                            self.auto.states.push(RuleState::default());
                        }
                    }
                }
            }
            AutoCmd::ClearLog => {
                for st in &mut self.auto.states {
                    st.log.clear();
                }
            }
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

    /// The capture's end not yet taken, once its recording is open (no question waits) and its jobs are done.
    fn capture_happened(&mut self, take: bool) -> Option<Happened> {
        use crate::capture::RunState;
        let r = self.capture.run.as_ref()?;
        let lost = match &r.state {
            RunState::Done { lost } => *lost as u64,
            RunState::Failed(_) => 0,
            _ => return None,
        };
        if self.auto.seen.capture == Some(r.id) {
            return None;
        }
        if take && (self.captured.is_some() || self.confirm.is_some() || self.busy() || self.capture.busy()) {
            return None;
        }
        self.auto.seen.capture = Some(r.id);
        take.then_some(Happened {
            event: Event::CaptureEnd,
            count: lost,
            at: vec![],
        })
    }

    /// The rules' pass (each frame, the frontend's clock's Unix seconds): the events found, the rules on them acted;
    /// what the actions changed at once taken as seen. The number of rules that acted.
    pub fn automate(&mut self, now: f64) -> usize {
        if self.auto.rules.is_empty() {
            return 0;
        }
        let mut found = vec![];
        if self.wants(Event::MaskFail) {
            found.extend(self.mask_happened());
        }
        if self.wants(Event::LimitFail) {
            found.extend(self.limit_happened());
        }
        // the end last: the marks of its failures before it is saved or the next is started
        let take = self.wants(Event::CaptureEnd);
        found.extend(self.capture_happened(take));
        let mut acted = 0;
        let mut done = vec![false; self.auto.rules.len()];
        for h in &found {
            for i in 0..self.auto.rules.len() {
                let r = &self.auto.rules[i];
                if done[i] || !r.enabled || r.on != h.event || r.at_least.is_some_and(|n| h.count < n) {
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
        }
        acted
    }

    /// Rule `i`'s actions on `h`, in order, up to the first that fails; logged.
    fn act(&mut self, i: usize, h: &Happened, now: f64) {
        let rule = self.auto.rules[i].clone();
        let n = self.auto.states[i].fired + 1;
        let mut said = vec![];
        let mut ok = true;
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
                match self.apply(c)? {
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
                Ok(format!("{} {path}", tr("auto.saved")))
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
