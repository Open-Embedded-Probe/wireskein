//! The waveform tools' panels (the measurements table, every period with its histogram, the pattern search) and the
//! field of the time span shown in a waveform's bar. Each reads the session (its `measure_view`, `period_view`,
//! `period_rows`, `pattern`) and sends commands; the core works them out (as jobs when long).

use crate::app::Ctx;
use eframe::egui::{self, RichText, Sense, pos2, vec2};
use egui_extras::{Column, TableBuilder};
use std::collections::HashMap;
use wireskein_view::Session;
use wireskein_view::busval::{BusCond, BusSource};
use wireskein_view::command::{Command, TableFormat, ViewId};
use wireskein_view::delay::{DelayCmd, EdgeSel};
use wireskein_view::limits::Quantity;
use wireskein_view::pattern::Stage;
use wireskein_view::pattern::{AnalogCond, Cmp, Edge, Level, PatternCmd, WidthCond, WidthOf};
use wireskein_view::stats::{Levels, MeasureCmd, MeasureLineView, PeriodCmd, RowCheck, Scope, Width};
use wireskein_view::tables::ToolTable;
use wireskein_view::time::parse_secs;

/// What the tools' panels keep while they are typed (a tab's own).
#[derive(Default)]
pub struct ToolsUi {
    /// each view's time span field: its text, and whether it is being typed (else it follows the view)
    pub spans: HashMap<u32, (String, bool)>,
    /// the span field of the focused view to take the keys (`UiAction::FocusViewTime`)
    pub focus_span: bool,
    /// the pattern's width condition as typed (seconds as `parse_secs` reads them)
    pub width_a: String,
    pub width_b: String,
    /// the analog levels as typed, and the line they are of (None: every line without its own)
    pub lo: String,
    pub hi: String,
    pub levels_line: Option<String>,
    /// each line's quantity's limit as typed (its minimum and maximum), until set
    pub limits: HashMap<(String, Quantity), (String, String)>,
    /// the delay's limit as typed
    pub delay_lo: String,
    pub delay_hi: String,
    /// each stage's time (after the first) as typed
    pub within: HashMap<usize, String>,
    /// each stage's bus (None: the first stage) as chosen and its value as typed, until sent
    pub bus: HashMap<Option<usize>, (Option<BusSource>, String)>,
    /// each stage's analog crossing (None: the first stage) as typed: its level, hysteresis and holdoff
    pub analog: HashMap<Option<usize>, [String; 3]>,
    /// the persistence panel's trigger level as typed, until sent (None: the level set shown)
    pub persist_level: Option<String>,
    /// the holdoff as typed, until sent (None: the one set shown)
    pub persist_holdoff: Option<String>,
    /// the mask's reaches (up and down, each side) as typed, until sent
    pub mask_tol: [Option<String>; 2],
    /// a polygon of the mask being drawn: its corners so far (across the sweep, value), None while none is
    pub mask_draw: Option<Vec<[f64; 2]>>,
    /// a polygon's corner being dragged: the polygon, the corner and where on the grid it is now (0 to 1 across and
    /// down); sent as a value when it is let go
    pub mask_move: Option<(usize, usize, [f32; 2])>,
    /// a polygon being dragged whole: the polygon, where on the grid it was taken and where the pointer is now
    pub mask_shift: Option<(usize, [f32; 2], [f32; 2])>,
    /// where the persistence's grid was drawn last (the screen's points; for the tests to point at it)
    pub persist_grid: Option<egui::Rect>,
    /// an item of one's own of the measurements as typed, until kept (`MeasureCmd::Custom`)
    pub custom: CustomForm,
    /// the automation panel's rule as typed
    pub auto: crate::auto::AutoForm,
}

/// An item of one's own as typed: its name, expression, unit and the line of its cycles (None: once over the
/// range); `open` puts its section open once (an item taken from its row to edit).
#[derive(Default, Clone)]
pub struct CustomForm {
    pub name: String,
    pub expr: String,
    pub unit: String,
    pub each: Option<String>,
    /// what works it out (empty: the expressions')
    pub provider: String,
    pub open: bool,
}

/// A menu that writes a tool's table out (CSV or JSON: saved as the app saves an export).
pub fn export_menu(ui: &mut egui::Ui, lang: wireskein_view::Lang, table: ToolTable, cmds: &mut Vec<Command>) {
    let t = |k| wireskein_view::text::tr(k, lang);
    ui.menu_button(t("export.table"), |ui| {
        for (k, format) in [("export.csv", TableFormat::Csv), ("export.json", TableFormat::Json)] {
            if ui.button(t(k)).clicked() {
                cmds.push(Command::ExportTool { table, format });
                ui.close();
            }
        }
    });
}

/// A stage's bus value condition: the bus (a parallel bus of the channels, a layer of the analysis) and the value
/// typed ("0x50", "!=5", "0x10..0x1f", "!16..31"; empty: none), sent when typed (Enter or leaving the field).
fn bus_row(ui: &mut egui::Ui, cx: &mut Ctx, stage: Option<usize>, now: Option<BusCond>, cmds: &mut Vec<Command>) {
    let sources = cx.s.bus_sources();
    if sources.is_empty() && now.is_none() {
        return;
    }
    let lang = cx.s.lang;
    let t = |k| wireskein_view::text::tr(k, lang);
    let (src, mut text) = cx.t.tools.bus.get(&stage).cloned().unwrap_or_else(|| {
        (
            now.as_ref().map(|c| c.source.clone()),
            now.as_ref().map(|c| c.cmp.text()).unwrap_or_default(),
        )
    });
    let mut src = src;
    let mut send = false;
    ui.horizontal_wrapped(|ui| {
        ui.label(t("busval.bus")).on_hover_text(t("busval.sources_hint"));
        let shown = src
            .as_ref()
            .and_then(|s| sources.iter().find(|(x, _)| x == s).map(|(_, l)| l.clone()))
            .unwrap_or_else(|| t("busval.none").to_string());
        let r = egui::ComboBox::from_id_salt(("pattern-bus", stage))
            .selected_text(shown)
            .show_ui(ui, |ui| {
                if ui.selectable_label(src.is_none(), t("busval.none")).clicked() {
                    src = None;
                    send = true;
                }
                for (s, l) in &sources {
                    if ui.selectable_label(src.as_ref() == Some(s), l).clicked() {
                        src = Some(s.clone());
                        send = !text.trim().is_empty();
                    }
                }
            });
        crate::panels::read_as(ui, &r.response, t("busval.bus"));
        let r = ui.add(
            egui::TextEdit::singleline(&mut text)
                .desired_width(110.0)
                .hint_text("0x50, 0x10..0x1f"),
        );
        let r = r.on_hover_text(t("busval.hint"));
        if r.lost_focus() {
            send = true;
        }
    });
    if send {
        cmds.push(Command::Pattern(PatternCmd::BusText {
            stage,
            source: src.clone(),
            text: text.clone(),
        }));
    }
    cx.t.tools.bus.insert(stage, (src, text));
}

/// A stage's analog crossing (an analog trigger searched in the recording): the line (none: none), the edge, the
/// level, the hysteresis and the holdoff as typed; the line and the edge sent when chosen, the rest when typed.
fn analog_row(ui: &mut egui::Ui, cx: &mut Ctx, stage: Option<usize>, now: Option<AnalogCond>, cmds: &mut Vec<Command>) {
    let Some(d) = cx.s.doc.as_ref() else { return };
    if d.analog.is_empty() && now.is_none() {
        return;
    }
    let lines: Vec<(String, String)> = d.analog.iter().map(|a| (a.name.clone(), a.unit.clone())).collect();
    let lang = cx.s.lang;
    let t = |k| wireskein_view::text::tr(k, lang);
    let mut texts = cx.t.tools.analog.get(&stage).cloned().unwrap_or_else(|| {
        now.as_ref()
            .map(|c| {
                let unit = lines.iter().find(|(n, _)| *n == c.line).map_or("", |(_, u)| u.as_str());
                c.texts(unit)
            })
            .unwrap_or_default()
    });
    let mut line = now.as_ref().map(|c| c.line.clone());
    let mut edge = now.as_ref().map_or(Edge::Rising, |c| c.edge);
    let mut send = false;
    ui.horizontal_wrapped(|ui| {
        ui.label(t("pattern.analog")).on_hover_text(t("pattern.analog_hint"));
        let r = egui::ComboBox::from_id_salt(("pattern-analog", stage))
            .selected_text(line.clone().unwrap_or_else(|| t("pattern.analog_none").to_string()))
            .show_ui(ui, |ui| {
                if ui.selectable_label(line.is_none(), t("pattern.analog_none")).clicked() {
                    line = None;
                    send = true;
                }
                for (n, _) in &lines {
                    if ui.selectable_label(line.as_ref() == Some(n), n).clicked() {
                        line = Some(n.clone());
                        send = true;
                    }
                }
            });
        crate::panels::read_as(ui, &r.response, t("pattern.analog"));
        if line.is_none() {
            return;
        }
        for (e, s, k) in [
            (Edge::Rising, "↑", "pattern.rising"),
            (Edge::Falling, "↓", "pattern.falling"),
            (Edge::Any, "↕", "pattern.either"),
        ] {
            if ui.selectable_label(edge == e, s).on_hover_text(t(k)).clicked() {
                edge = e;
                send = true;
            }
        }
        for (i, k, w, hint) in [
            (0, "pattern.analog_level", 80.0, t("pattern.analog_auto")),
            (1, "pattern.analog_hysteresis", 70.0, t("pattern.analog_auto")),
            (2, "persist.holdoff", 70.0, "0"),
        ] {
            ui.label(t(k));
            let r = ui.add(
                egui::TextEdit::singleline(&mut texts[i])
                    .desired_width(w)
                    .hint_text(hint),
            );
            crate::panels::read_as(ui, &r, t(k));
            if r.lost_focus() {
                send = true;
            }
        }
    });
    if send {
        cmds.push(Command::Pattern(PatternCmd::AnalogText {
            stage,
            line,
            edge,
            level: texts[0].clone(),
            hysteresis: texts[1].clone(),
            holdoff: texts[2].clone(),
        }));
    }
    cx.t.tools.analog.insert(stage, texts);
}

/// A row's limit and its verdict: the limit, then ✓ or × with how many failed (nothing without a limit).
fn verdict(ui: &mut egui::Ui, cx: &Ctx, c: &RowCheck) {
    let pal = cx.u.pal;
    match c.fail {
        None => {
            ui.label("");
        }
        Some(fail) => {
            let (mark, col) = if fail {
                (format!("× {}", c.failed), pal.fail)
            } else {
                ("✓".to_string(), pal.pass)
            };
            ui.label(RichText::new(format!("{}  {mark}", c.limit)).color(col))
                .on_hover_text(format!(
                    "{}: {}/{} · {}",
                    tr(cx, if fail { "limits.fail" } else { "limits.pass" }),
                    c.failed,
                    c.checked,
                    c.limit
                ));
        }
    }
}

/// A line's quantities shown and their limits, to set (a menu of the line's header).
fn limits_menu(ui: &mut egui::Ui, cx: &mut Ctx, l: &MeasureLineView, cmds: &mut Vec<Command>) {
    let lang = cx.s.lang;
    let t = |k| wireskein_view::text::tr(k, lang);
    ui.label(RichText::new(t("limits.hint")).small());
    egui::Grid::new(("limits-grid", &l.name))
        .num_columns(5)
        .striped(true)
        .show(ui, |ui| {
            ui.strong(t("limits.shown"));
            ui.strong("");
            ui.strong(t("limits.lo"));
            ui.strong(t("limits.hi"));
            ui.strong("");
            ui.end_row();
            for q in &l.quantities {
                let mut on = q.shown;
                if ui.checkbox(&mut on, "").changed() {
                    cmds.push(Command::Measure(MeasureCmd::Show {
                        line: l.name.clone(),
                        quantity: q.quantity,
                        on,
                    }));
                }
                ui.label(&q.what);
                let key = (l.name.clone(), q.quantity);
                let typed =
                    cx.t.tools
                        .limits
                        .entry(key.clone())
                        .or_insert_with(|| (q.min.clone(), q.max.clone()));
                let a = ui.add(egui::TextEdit::singleline(&mut typed.0).desired_width(90.0));
                let b = ui.add(egui::TextEdit::singleline(&mut typed.1).desired_width(90.0));
                let enter = (a.lost_focus() || b.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let mut set = enter;
                let mut clear = false;
                ui.horizontal(|ui| {
                    set |= ui.small_button(t("limits.set")).clicked();
                    clear = ui.small_button(t("limits.clear")).clicked();
                });
                if set {
                    cmds.push(Command::Measure(MeasureCmd::LimitText {
                        line: l.name.clone(),
                        quantity: q.quantity,
                        min: typed.0.clone(),
                        max: typed.1.clone(),
                    }));
                }
                if clear || set {
                    // shown again as the core writes it
                    cx.t.tools.limits.remove(&key);
                }
                if clear {
                    cmds.push(Command::Measure(MeasureCmd::Limit {
                        line: l.name.clone(),
                        quantity: q.quantity,
                        limit: None,
                    }));
                }
                ui.end_row();
            }
        });
}

fn tr<'k>(cx: &Ctx, k: &'k str) -> &'k str {
    wireskein_view::text::tr(k, cx.s.lang)
}

fn scope_combo(ui: &mut egui::Ui, cx: &Ctx, id: &str, now: Scope) -> Option<Scope> {
    let mut out = None;
    ui.label(tr(cx, "stats.scope"));
    let r = egui::ComboBox::from_id_salt(id)
        .selected_text(tr(cx, now.text_key()))
        .show_ui(ui, |ui| {
            for s in [Scope::View, Scope::Selection, Scope::Whole] {
                if ui.selectable_label(now == s, tr(cx, s.text_key())).clicked() {
                    out = Some(s);
                }
            }
        });
    crate::panels::read_as(ui, &r.response, tr(cx, "stats.scope"));
    out
}

/// The field of the time span a view shows, in its bar: the view's window as text until it is typed in; Enter
/// shows what was typed (`Command::ViewTimeText`, on the focused view).
pub fn span_field(ui: &mut egui::Ui, s: &Session, t: &mut ToolsUi, view: ViewId, cmds: &mut Vec<Command>) {
    if s.doc.is_none() {
        return;
    }
    let shown = if s.focus == view {
        s.view_time_text()
    } else {
        // (the session writes the focused view's; another's from its own window)
        let ax = s.axis();
        s.view_by(view)
            .map(|v| format!("{}..{}", ax.label(v.vp.t0), ax.label(v.vp.t1())))
            .unwrap_or_default()
    };
    let (text, typing) = t.spans.entry(view.0).or_insert_with(|| (shown.clone(), false));
    if !*typing {
        *text = shown;
    }
    let hint = wireskein_view::text::tr("time.span_hint", s.lang);
    let r = ui
        .add(
            egui::TextEdit::singleline(text)
                .desired_width(230.0)
                .font(egui::TextStyle::Small)
                .hint_text(hint),
        )
        .on_hover_text(format!("{} · {hint}", wireskein_view::text::tr("time.span", s.lang)));
    if s.focus == view && std::mem::take(&mut t.focus_span) {
        r.request_focus();
        *typing = true;
    }
    if r.gained_focus() || r.changed() {
        *typing = true;
    }
    if r.lost_focus() {
        *typing = false;
        // the text goes when it is committed (Enter), not half-typed
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            if s.focus != view {
                cmds.push(Command::FocusView(view));
            }
            cmds.push(Command::ViewTimeText(text.clone()));
        }
    }
}

/// The measurements table: its scope and lines, then each line's values.
pub fn stats(ui: &mut egui::Ui, cx: &mut Ctx) {
    let Some(d) = cx.s.doc.as_ref() else {
        ui.label(tr(cx, "doc.none"));
        return;
    };
    let mut cmds = vec![];
    // worked out while this panel is shown (it follows every move of the view)
    if !cx.s.measures.on {
        cmds.push(Command::Measure(MeasureCmd::On(true)));
    }
    let m = &cx.s.measures;
    let names: Vec<(String, bool)> = d
        .lines
        .iter()
        .map(|l| (l.name.clone(), false))
        .chain(d.analog.iter().map(|l| (l.name.clone(), true)))
        .collect();
    let has_analog = !d.analog.is_empty();
    ui.horizontal_wrapped(|ui| {
        if let Some(s) = scope_combo(ui, cx, "stats-scope", m.scope) {
            cmds.push(Command::Measure(MeasureCmd::Scope(s)));
        }
        ui.menu_button(tr(cx, "stats.lines"), |ui| {
            ui.horizontal(|ui| {
                if ui.small_button(tr(cx, "stats.all")).clicked() {
                    cmds.push(Command::Measure(MeasureCmd::Lines(None)));
                }
                if ui.small_button(tr(cx, "stats.none")).clicked() {
                    cmds.push(Command::Measure(MeasureCmd::Lines(Some(vec![]))));
                }
            });
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for (n, analog) in &names {
                    let mut on = m.lines.as_ref().is_none_or(|ls| ls.contains(n));
                    let label = if *analog { format!("{n} ~") } else { n.clone() };
                    if ui.checkbox(&mut on, label).changed() {
                        cmds.push(Command::Measure(MeasureCmd::Line { name: n.clone(), on }));
                    }
                }
            });
        });
        // a bus's value as a row of its own (a parallel bus, a layer of the analysis)
        let buses = cx.s.bus_sources();
        if !buses.is_empty() {
            ui.menu_button(tr(cx, "busval.add"), |ui| {
                ui.label(RichText::new(tr(cx, "busval.sources_hint")).small());
                egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for (src, label) in &buses {
                        let mut on = m.setup.buses.contains(src);
                        if ui.checkbox(&mut on, label).changed() {
                            cmds.push(Command::Measure(MeasureCmd::Bus {
                                source: src.clone(),
                                on,
                            }));
                        }
                    }
                });
            });
        }
        export_menu(ui, cx.s.lang, ToolTable::Measures, &mut cmds);
    });
    if has_analog {
        levels_row(ui, cx, &mut cmds);
    }
    custom_form(ui, cx);
    let v = cx.s.measure_view();
    let pal = cx.u.pal;
    ui.horizontal(|ui| match &v.range {
        Some((a, b, len)) => {
            ui.label(RichText::new(format!("{a} – {b} ({len})")).color(pal.dim).small());
        }
        None => {
            ui.label(RichText::new(tr(cx, "stats.no_range")).color(pal.dim));
        }
    });
    if v.busy {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(tr(cx, "stats.busy")).color(pal.dim).small());
        });
    }
    if v.range.is_some() && v.lines.is_empty() {
        ui.label(RichText::new(tr(cx, "stats.empty")).color(pal.dim));
    }
    // the limits' failures, gone through
    if v.limits {
        ui.horizontal_wrapped(|ui| {
            let col = if v.fails_total > 0 { pal.fail } else { pal.pass };
            let n = match v.cur_fail {
                Some(k) => format!("{} / {}", k + 1, v.fails_total),
                None => v.fails_total.to_string(),
            };
            ui.label(
                RichText::new(format!("{}: {n}", tr(cx, "limits.fails")))
                    .color(col)
                    .strong(),
            );
            if ui.small_button("◀").on_hover_text(tr(cx, "limits.prev")).clicked() {
                cmds.push(Command::Measure(MeasureCmd::PrevFail));
            }
            if ui.small_button("▶").on_hover_text(tr(cx, "limits.next")).clicked() {
                cmds.push(Command::Measure(MeasureCmd::NextFail));
            }
            if let Some(f) = &v.fail {
                ui.label(RichText::new(f).small());
            }
            if v.fails > 0 && ui.small_button(tr(cx, "export.fails")).clicked() {
                cmds.push(Command::ExportTool {
                    table: ToolTable::LimitFails,
                    format: TableFormat::Csv,
                });
            }
        });
        if v.scope == Scope::View && v.fails_total > 0 {
            ui.label(RichText::new(tr(cx, "limits.whole_hint")).color(pal.dim).small());
        }
    }
    ui.separator();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let go = brief_tables(ui, cx, &v.briefs);
        for (k, l) in v.lines.iter().enumerate() {
            let title = if l.analog {
                format!("{} ~", l.name)
            } else {
                l.name.clone()
            };
            let failed = l
                .stats
                .iter()
                .map(|r| &r.check)
                .chain(&l.value_checks)
                .any(|c| c.fail == Some(true));
            let title = if failed { format!("{title}  ×") } else { title };
            let head = RichText::new(title).strong();
            let head = if failed { head.color(pal.fail) } else { head };
            let own = egui::CollapsingHeader::new(head)
                .id_salt(("stats-line", k, &l.name))
                .default_open(true)
                .show(ui, |ui| {
                    if let Some(c) = &l.custom {
                        custom_row(ui, cx, l, c, &mut cmds);
                    }
                    ui.menu_button(tr(cx, "limits.edit"), |ui| limits_menu(ui, cx, l, &mut cmds));
                    egui::Grid::new(("stats-values", k)).num_columns(3).show(ui, |ui| {
                        for (i, (what, val)) in l.values.iter().enumerate() {
                            ui.label(RichText::new(what).color(pal.dim));
                            ui.label(val);
                            match (&l.levels, l.value_checks.get(i)) {
                                // an analog line's levels: typed here, its own (sent when the field is left)
                                (Some(lv), _) if lv.row == i => {
                                    ui.horizontal(|ui| levels_field(ui, cx, &l.name, lv, &mut cmds));
                                }
                                (_, Some(c)) => verdict(ui, cx, c),
                                _ => {
                                    ui.label("");
                                }
                            }
                            ui.end_row();
                        }
                    });
                    if !l.stats.is_empty() {
                        egui::Grid::new(("stats-table", k))
                            .num_columns(7)
                            .striped(true)
                            .show(ui, |ui| {
                                for h in [
                                    "",
                                    "stats.min",
                                    "stats.mean",
                                    "stats.max",
                                    "stats.sd",
                                    "stats.n",
                                    "limits.col",
                                ] {
                                    ui.label(RichText::new(if h.is_empty() { "" } else { tr(cx, h) }).strong());
                                }
                                ui.end_row();
                                for r in &l.stats {
                                    ui.label(&r.what);
                                    ui.label(&r.min);
                                    ui.label(&r.mean);
                                    ui.label(&r.max);
                                    ui.label(&r.sd);
                                    ui.label(r.n.to_string());
                                    verdict(ui, cx, &r.check);
                                    ui.end_row();
                                }
                            });
                    }
                });
            if go == Some(k) {
                own.header_response.scroll_to_me(Some(egui::Align::TOP));
            }
        }
        if v.lines.iter().any(|l| l.analog) {
            ui.label(RichText::new(tr(cx, "stats.analog_hint")).color(pal.dim).small());
        }
    });
    for c in cmds {
        cx.run(c);
    }
}

/// The lines measured at a glance, a row each (`brief::Brief`); the line whose own values are asked for.
fn brief_tables(ui: &mut egui::Ui, cx: &Ctx, briefs: &[wireskein_view::brief::Brief]) -> Option<usize> {
    let mut go = None;
    for (k, b) in briefs.iter().enumerate() {
        egui::ScrollArea::horizontal().id_salt(("brief", k)).show(ui, |ui| {
            egui::Grid::new(("brief-table", k)).striped(true).show(ui, |ui| {
                ui.label("");
                for h in &b.heads {
                    ui.label(RichText::new(h).color(cx.u.pal.dim));
                }
                ui.end_row();
                for r in &b.rows {
                    let name = match r.fail {
                        true => RichText::new(format!("{}  ×", r.name)).color(cx.u.pal.fail),
                        false => RichText::new(&r.name),
                    };
                    if ui.link(name).clicked() {
                        go = Some(r.line);
                    }
                    for c in &r.cells {
                        ui.label(c);
                    }
                    ui.end_row();
                }
            });
        });
    }
    if !briefs.is_empty() {
        ui.separator();
    }
    go
}

/// An item of one's own to add (or to put in place of the one of its name): its name, unit, expression and whether
/// it is worked out once or on each cycle of a line (digital, then analog); kept with the button or Enter in the
/// expression.
fn custom_form(ui: &mut egui::Ui, cx: &mut Ctx) {
    let lang = cx.s.lang;
    let t = |k| wireskein_view::text::tr(k, lang);
    let cyclic: Vec<String> =
        cx.s.doc
            .as_ref()
            .map(|d| {
                let analog = d.analog.iter().map(|l| l.name.clone());
                d.lines.iter().map(|l| l.name.clone()).chain(analog).collect()
            })
            .unwrap_or_default();
    let kinds = cx.s.measures.providers.kinds();
    let n = cx.s.measures.setup.custom.len();
    let title = if n > 0 {
        format!("{} ({n})", t("custom.title"))
    } else {
        t("custom.title").to_string()
    };
    let f = &mut cx.t.tools.custom;
    let open = std::mem::take(&mut f.open).then_some(true);
    let mut keep = false;
    egui::CollapsingHeader::new(title)
        .id_salt("stats-custom")
        .open(open)
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(t("custom.name"));
                let r = ui.add(egui::TextEdit::singleline(&mut f.name).desired_width(90.0));
                crate::panels::read_as(ui, &r, t("custom.name"));
                ui.label(t("custom.unit"));
                let r = ui.add(egui::TextEdit::singleline(&mut f.unit).desired_width(48.0));
                crate::panels::read_as(ui, &r, t("custom.unit"));
                let once = t("custom.once").to_string();
                let shown = match &f.each {
                    Some(l) => format!("{} {l}", t("custom.each")),
                    None => once.clone(),
                };
                let r = egui::ComboBox::from_id_salt("custom-each")
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(f.each.is_none(), once).clicked() {
                            f.each = None;
                        }
                        for l in &cyclic {
                            let on = f.each.as_ref() == Some(l);
                            if ui.selectable_label(on, format!("{} {l}", t("custom.each"))).clicked() {
                                f.each = Some(l.clone());
                            }
                        }
                    });
                crate::panels::read_as(ui, &r.response, t("custom.each"));
                // another provider than the expressions' (Python's: `--measures`)
                if kinds.len() > 1 || !(f.provider.is_empty() || f.provider == wireskein_view::custom::EXPR) {
                    let shown = |k: &str| {
                        if k.is_empty() || k == wireskein_view::custom::EXPR {
                            t("custom.expr").to_string()
                        } else {
                            k.to_string()
                        }
                    };
                    ui.label(t("custom.provider"));
                    let r = egui::ComboBox::from_id_salt("custom-provider")
                        .selected_text(shown(&f.provider))
                        .show_ui(ui, |ui| {
                            for k in &kinds {
                                let on = shown(&f.provider) == shown(k);
                                if ui.selectable_label(on, shown(k)).clicked() {
                                    f.provider = k.clone();
                                }
                            }
                        });
                    crate::panels::read_as(ui, &r.response, t("custom.provider"));
                }
            });
            ui.horizontal(|ui| {
                ui.label(t("custom.expr"));
                let r = ui.add(
                    egui::TextEdit::singleline(&mut f.expr)
                        .desired_width(280.0)
                        .font(egui::TextStyle::Monospace),
                );
                crate::panels::read_as(ui, &r, t("custom.expr"));
                keep |= r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                keep |= ui.button(t("custom.set")).clicked();
            });
            if f.provider.is_empty() || f.provider == wireskein_view::custom::EXPR {
                ui.label(RichText::new(t("custom.hint")).small());
            } else {
                ui.label(RichText::new(t("custom.process_hint")).small());
            }
        });
    if keep {
        let f = cx.t.tools.custom.clone();
        let c = wireskein_view::custom::Custom {
            name: f.name.trim().to_string(),
            expr: f.expr.trim().to_string(),
            unit: f.unit.trim().to_string(),
            each: f.each,
            provider: if f.provider.is_empty() {
                wireskein_view::custom::EXPR.into()
            } else {
                f.provider
            },
        };
        if cx.run(Command::Measure(MeasureCmd::Custom(c))) {
            cx.t.tools.custom = CustomForm::default();
        }
    }
}

/// An item of one's own in its row: its expression, why it was not worked out, to edit it (in the form) or take it
/// away.
fn custom_row(
    ui: &mut egui::Ui,
    cx: &mut Ctx,
    l: &MeasureLineView,
    c: &wireskein_view::stats::CustomRow,
    cmds: &mut Vec<Command>,
) {
    let pal = cx.u.pal;
    ui.horizontal_wrapped(|ui| {
        let by = if c.provider == wireskein_view::custom::EXPR {
            String::new()
        } else {
            format!("[{}] ", c.provider)
        };
        let what = match &c.each {
            Some(e) => format!("{by}{}  ({} {e})", c.expr, tr(cx, "custom.each")),
            None => format!("{by}{}", c.expr),
        };
        ui.label(RichText::new(what).monospace().color(pal.dim));
        if ui.small_button(tr(cx, "custom.edit")).clicked() {
            cx.t.tools.custom = CustomForm {
                name: l.name.clone(),
                expr: c.expr.clone(),
                unit: c.unit.clone(),
                each: c.each.clone(),
                provider: c.provider.clone(),
                open: true,
            };
        }
        let r = ui.small_button("×").on_hover_text(tr(cx, "custom.remove"));
        crate::panels::read_as(ui, &r, format!("{} {}", tr(cx, "custom.remove"), l.name));
        if r.clicked() {
            cmds.push(Command::Measure(MeasureCmd::RemoveCustom(l.name.clone())));
        }
    });
}

/// How far across a copy of a polygon is put beside it: a twentieth of the sweep to the right, else to the left
/// when that would leave the grid.
pub fn copy_shift(p: &wireskein_view::mask::Polygon) -> f64 {
    let hi = p.0.iter().map(|c| c[0]).fold(0.0, f64::max);
    if hi + 0.05 <= 1.0 { 0.05 } else { -0.05 }
}

/// The analog levels: shares of the range (in %) or values, applied with Enter or the button; of every line, or
/// of one analog line (its own, dropped again by a button).
fn levels_row(ui: &mut egui::Ui, cx: &mut Ctx, cmds: &mut Vec<Command>) {
    let analog: Vec<String> =
        cx.s.doc
            .as_ref()
            .map(|d| d.analog.iter().map(|a| a.name.clone()).collect())
            .unwrap_or_default();
    if cx.t.tools.levels_line.as_ref().is_some_and(|n| !analog.contains(n)) {
        cx.t.tools.levels_line = None;
    }
    let of = cx.t.tools.levels_line.clone();
    let setup = &cx.s.measures.setup;
    let own = of.as_ref().and_then(|n| setup.line(n)?.levels);
    let lv = match &of {
        Some(n) => setup.levels_of(n),
        None => setup.levels.unwrap_or_default(),
    };
    let shown = |x: f64| {
        if lv.absolute {
            format!("{x}")
        } else {
            format!("{}", (x * 1000.0).round() / 10.0)
        }
    };
    let t = &mut cx.t.tools;
    if t.lo.is_empty() && t.hi.is_empty() {
        t.lo = shown(lv.lo);
        t.hi = shown(lv.hi);
    }
    let lang = cx.s.lang;
    let tr = |k| wireskein_view::text::tr(k, lang);
    let mut absolute = lv.absolute;
    let mut of_view = lv.of_view;
    let mut go = false;
    let mut pick = None;
    let mut drop = false;
    ui.horizontal_wrapped(|ui| {
        ui.label(tr("stats.levels_of"));
        let every = tr("stats.levels_every").to_string();
        let r = egui::ComboBox::from_id_salt("levels_line")
            .selected_text(of.clone().unwrap_or(every.clone()))
            .show_ui(ui, |ui| {
                if ui.selectable_label(of.is_none(), every).clicked() && of.is_some() {
                    pick = Some(None);
                }
                for n in &analog {
                    if ui.selectable_label(of.as_ref() == Some(n), n.as_str()).clicked() && of.as_ref() != Some(n) {
                        pick = Some(Some(n.clone()));
                    }
                }
            });
        crate::panels::read_as(ui, &r.response, tr("stats.levels_of"));
        ui.label(tr("stats.levels"));
        let a = ui.add(egui::TextEdit::singleline(&mut t.lo).desired_width(56.0));
        crate::panels::read_as(ui, &a, format!("{} {}", tr("stats.levels"), tr("limits.lo")));
        ui.label("–");
        let b = ui.add(egui::TextEdit::singleline(&mut t.hi).desired_width(56.0));
        crate::panels::read_as(ui, &b, format!("{} {}", tr("stats.levels"), tr("limits.hi")));
        go |= (a.lost_focus() || b.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui
            .selectable_label(!absolute && !of_view, tr("stats.levels_share"))
            .clicked()
            && (absolute || of_view)
        {
            absolute = false;
            of_view = false;
            go = true;
        }
        if ui
            .selectable_label(!absolute && of_view, tr("stats.levels_view"))
            .on_hover_text(tr("stats.levels_view_hint"))
            .clicked()
            && (absolute || !of_view)
        {
            absolute = false;
            of_view = true;
            go = true;
        }
        if ui.selectable_label(absolute, tr("stats.levels_abs")).clicked() && !absolute {
            absolute = true;
            of_view = false;
            go = true;
        }
        go |= ui.small_button(tr("stats.set")).clicked();
        if let Some(n) = &of
            && own.is_some()
            && ui.small_button(tr("stats.levels_drop")).clicked()
        {
            drop = true;
            cmds.push(Command::Measure(MeasureCmd::LineLevels {
                line: n.clone(),
                levels: None,
            }));
        }
    });
    if let Some(p) = pick {
        t.levels_line = p;
        t.lo.clear();
        t.hi.clear();
        return;
    }
    if drop {
        t.lo.clear();
        t.hi.clear();
        return;
    }
    if go {
        let num = |s: &str| s.trim().parse::<f64>().ok();
        if let (Some(lo), Some(hi)) = (num(&t.lo), num(&t.hi)) {
            let (lo, hi) = if absolute { (lo, hi) } else { (lo / 100.0, hi / 100.0) };
            if absolute != lv.absolute && lo == lv.lo && hi == lv.hi {
                // the mode switched with the text as it was: the defaults of the other mode
                t.lo.clear();
                t.hi.clear();
            }
            let l = Levels {
                lo,
                hi,
                absolute,
                of_view,
            };
            cmds.push(Command::Measure(match of {
                Some(line) => MeasureCmd::LineLevels { line, levels: Some(l) },
                None => MeasureCmd::Levels(l),
            }));
        }
    }
}

/// An analog line's own levels in its row of the table, as typed (`MeasureCmd::LineLevelsText`), and back to every
/// line's.
fn levels_field(
    ui: &mut egui::Ui,
    cx: &Ctx,
    line: &str,
    lv: &wireskein_view::stats::LevelsRow,
    cmds: &mut Vec<Command>,
) {
    let id = egui::Id::unique(("row-levels", line));
    let mut text: String = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| lv.text.clone());
    let r = ui
        .add(egui::TextEdit::singleline(&mut text).desired_width(110.0))
        .on_hover_text(tr(cx, "stats.levels_edit_hint"));
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    }
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        if text.trim() != lv.text {
            cmds.push(Command::Measure(MeasureCmd::LineLevelsText {
                line: line.to_string(),
                text,
            }));
        }
    }
    if lv.own && ui.small_button(tr(cx, "stats.levels_drop")).clicked() {
        cmds.push(Command::Measure(MeasureCmd::LineLevels {
            line: line.to_string(),
            levels: None,
        }));
    }
}

/// Every period of a line: its line and scope, the statistics with the jitter, the histogram, the rows.
pub fn periods(ui: &mut egui::Ui, cx: &mut Ctx) {
    let Some(d) = cx.s.doc.as_ref() else {
        ui.label(tr(cx, "doc.none"));
        return;
    };
    let mut cmds = vec![];
    let p = &cx.s.periods;
    let pal = cx.u.pal;
    let lines: Vec<String> = d.lines.iter().map(|l| l.name.clone()).collect();
    ui.horizontal_wrapped(|ui| {
        ui.label(tr(cx, "periods.line"));
        let r = egui::ComboBox::from_id_salt("periods-line")
            .selected_text(p.line.clone().unwrap_or("–".into()))
            .show_ui(ui, |ui| {
                for n in &lines {
                    if ui.selectable_label(p.line.as_ref() == Some(n), n).clicked() {
                        cmds.push(Command::Periods(PeriodCmd::Line(Some(n.clone()))));
                    }
                }
            });
        crate::panels::read_as(ui, &r.response, tr(cx, "periods.line"));
        if let Some(s) = scope_combo(ui, cx, "periods-scope", p.scope) {
            cmds.push(Command::Periods(PeriodCmd::Scope(s)));
        }
        ui.label(tr(cx, "periods.bins"));
        let mut bins = p.bins;
        if ui.add(egui::DragValue::new(&mut bins).range(4..=1024)).changed() {
            cmds.push(Command::Periods(PeriodCmd::Bins(bins)));
        }
        if p.table.is_some() {
            export_menu(ui, cx.s.lang, ToolTable::Periods, &mut cmds);
        }
    });
    if p.line.is_none() {
        ui.label(RichText::new(tr(cx, "periods.choose")).color(pal.dim));
    }
    if p.job.is_some() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(tr(cx, "stats.busy")).color(pal.dim).small());
        });
    }
    let Some(v) = cx.s.period_view() else {
        for c in cmds {
            cx.run(c);
        }
        return;
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(format!("{}: {}", tr(cx, "periods.rows"), v.rows));
        ui.label(format!("{}: {}", tr(cx, "periods.freq"), v.frequency));
        ui.label(
            RichText::new(format!("{}: {}", tr(cx, "periods.outliers"), v.outliers)).color(if v.outliers > 0 {
                pal.warn
            } else {
                pal.dim
            }),
        );
        if ui
            .small_button("◀")
            .on_hover_text(tr(cx, "periods.prev_outlier"))
            .clicked()
        {
            cmds.push(Command::Periods(PeriodCmd::PrevOutlier));
        }
        if ui
            .small_button("▶")
            .on_hover_text(tr(cx, "periods.next_outlier"))
            .clicked()
        {
            cmds.push(Command::Periods(PeriodCmd::NextOutlier));
        }
    });
    if v.truncated {
        ui.label(RichText::new(tr(cx, "periods.truncated")).color(pal.alert).small());
    }
    egui::Grid::new("periods-stats")
        .num_columns(7)
        .striped(true)
        .show(ui, |ui| {
            for h in [
                "",
                "stats.min",
                "stats.mean",
                "stats.max",
                "periods.jitter",
                "periods.pp",
                "stats.n",
            ] {
                ui.label(RichText::new(if h.is_empty() { "" } else { tr(cx, h) }).strong());
            }
            ui.end_row();
            for r in &v.stats {
                if ui.selectable_label(r.width == v.width, &r.what).clicked() {
                    cmds.push(Command::Periods(PeriodCmd::Width(r.width)));
                }
                ui.label(&r.min);
                ui.label(&r.mean);
                ui.label(&r.max);
                ui.label(&r.sd);
                ui.label(&r.pp);
                ui.label(r.n.to_string());
                ui.end_row();
            }
        });
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr(cx, "periods.hist")).strong());
        for w in Width::ALL {
            if ui.selectable_label(v.width == w, tr(cx, w.text_key())).clicked() {
                cmds.push(Command::Periods(PeriodCmd::Width(w)));
            }
        }
    });
    histogram(ui, cx, &Hist::of_periods(&v));
    ui.label(RichText::new(tr(cx, "periods.hint")).color(pal.dim).small());
    ui.separator();
    rows(ui, cx, v.rows, &mut cmds);
    for c in cmds {
        cx.run(c);
    }
}

/// A histogram as the core gives it (every period's, the delays').
struct Hist<'a> {
    bars: &'a [wireskein_view::stats::HistBar],
    below: u64,
    above: u64,
    peak: u64,
    lo: &'a str,
    hi: &'a str,
}

impl<'a> Hist<'a> {
    fn of_periods(v: &'a wireskein_view::stats::PeriodView) -> Hist<'a> {
        Hist {
            bars: &v.bars,
            below: v.below,
            above: v.above,
            peak: v.peak,
            lo: &v.lo,
            hi: &v.hi,
        }
    }
    fn of_delays(v: &'a wireskein_view::delay::DelayView) -> Hist<'a> {
        Hist {
            bars: &v.bars,
            below: v.below,
            above: v.above,
            peak: v.peak,
            lo: &v.lo,
            hi: &v.hi,
        }
    }
}

/// The histogram's bars (outliers in the error colour), with what lies past its range at either end.
fn histogram(ui: &mut egui::Ui, cx: &Ctx, v: &Hist) {
    let pal = cx.u.pal;
    let w = ui.available_width().max(120.0);
    let (resp, painter) = ui.allocate_painter(vec2(w, 110.0), Sense::hover());
    let r = resp.rect;
    painter.rect_filled(r, 2.0, pal.lane_alt);
    let ends = (v.below > 0) as usize + (v.above > 0) as usize;
    let n = v.bars.len() + ends;
    if n == 0 || v.peak == 0 {
        return;
    }
    let bw = (r.width() - 4.0) / n as f32;
    let h = r.height() - 18.0;
    let y0 = r.top() + 2.0 + h;
    let bar = |k: usize, count: u64, out: bool| {
        let x = r.left() + 2.0 + k as f32 * bw;
        let bh = if count == 0 {
            0.0
        } else {
            (count as f32 / v.peak as f32 * h).max(1.5)
        };
        let c = if out { pal.fail } else { pal.accent };
        if bh > 0.0 {
            let rect = egui::Rect::from_min_max(pos2(x, y0 - bh), pos2(x + (bw - 1.0).max(1.0), y0));
            painter.rect_filled(rect, 0.0, c);
        }
    };
    let mut k = 0;
    if v.below > 0 {
        bar(k, v.below, true);
        k += 1;
    }
    for b in v.bars {
        bar(k, b.count, b.outlier);
        k += 1;
    }
    if v.above > 0 {
        bar(k, v.above, true);
    }
    let font = egui::FontId::proportional(crate::theme::px(10.0));
    painter.text(
        pos2(r.left() + 2.0, r.bottom() - 2.0),
        egui::Align2::LEFT_BOTTOM,
        v.lo,
        font.clone(),
        pal.dim,
    );
    painter.text(
        pos2(r.right() - 2.0, r.bottom() - 2.0),
        egui::Align2::RIGHT_BOTTOM,
        v.hi,
        font,
        pal.dim,
    );
    if let Some(p) = resp.hover_pos() {
        let k = ((p.x - r.left() - 2.0) / bw).floor().max(0.0) as usize;
        let lang = cx.s.lang;
        let t = |key| wireskein_view::text::tr(key, lang);
        let tip = if v.below > 0 && k == 0 {
            Some(format!("< {}: {}", v.lo, v.below))
        } else if let Some(b) = v.bars.get(k - (v.below > 0) as usize) {
            Some(format!("{} – {}: {} {}", b.from, b.to, b.count, t("periods.count")))
        } else if v.above > 0 {
            Some(format!("> {}: {}", v.hi, v.above))
        } else {
            None
        };
        if let Some(tip) = tip {
            resp.on_hover_text(tip);
        }
    }
}

/// Every cycle as a row (only the rows in view asked for); a click shows it on the waveform.
fn rows(ui: &mut egui::Ui, cx: &mut Ctx, n: usize, cmds: &mut Vec<Command>) {
    let pal = cx.u.pal;
    let shown = cx.s.periods.shown;
    let heads = [
        "col.index",
        "periods.start",
        "stats.period",
        "stats.high",
        "stats.low",
        "periods.freq",
        "stats.duty",
    ];
    let mut table = TableBuilder::new(ui)
        .id_salt("periods-rows")
        .striped(true)
        .sense(Sense::click())
        .column(Column::auto().at_least(40.0))
        .columns(Column::auto().at_least(80.0), 6);
    if let Some(i) = shown.filter(|_| cx.s.periods.table.is_some()) {
        table = table.scroll_to_row(i, None);
    }
    table
        .header(18.0, |mut h| {
            for k in heads {
                h.col(|ui| {
                    ui.strong(tr(cx, k));
                });
            }
        })
        .body(|body| {
            body.rows(18.0, n, |mut row| {
                let i = row.index();
                let Some(r) = cx.s.period_rows(i, 1).pop() else { return };
                row.set_selected(r.shown);
                let cell = |s: &str, out: bool| {
                    if out {
                        RichText::new(s).color(pal.fail)
                    } else {
                        RichText::new(s)
                    }
                };
                row.col(|ui| {
                    ui.label(cell(&i.to_string(), r.outlier.iter().any(|&o| o)));
                });
                row.col(|ui| {
                    ui.label(&r.start);
                });
                row.col(|ui| {
                    ui.label(cell(&r.period, r.outlier[0]));
                });
                row.col(|ui| {
                    ui.label(cell(&r.high, r.outlier[1]));
                });
                row.col(|ui| {
                    ui.label(cell(&r.low, r.outlier[2]));
                });
                row.col(|ui| {
                    ui.label(&r.freq);
                });
                row.col(|ui| {
                    ui.label(&r.duty);
                });
                if row.response().clicked() {
                    cmds.push(Command::Periods(PeriodCmd::Show(i)));
                }
            });
        });
}

/// The delay between two lines: line A and its edges, line B and its edges, the scope, a limit; the statistics,
/// the histogram, the rows (a click shows the delay, the cursors on its two edges).
pub fn delays(ui: &mut egui::Ui, cx: &mut Ctx) {
    let Some(d) = cx.s.doc.as_ref() else {
        ui.label(tr(cx, "doc.none"));
        return;
    };
    let mut cmds = vec![];
    let pal = cx.u.pal;
    let p = &cx.s.delays;
    let lines: Vec<String> = d.lines.iter().map(|l| l.name.clone()).collect();
    let edge_buttons = |ui: &mut egui::Ui, now: EdgeSel| -> Option<EdgeSel> {
        let mut out = None;
        for e in EdgeSel::ALL {
            if ui
                .selectable_label(now == e, e.arrow())
                .on_hover_text(tr(cx, e.text_key()))
                .clicked()
            {
                out = Some(e);
            }
        }
        out
    };
    egui::Grid::new("delays-form").num_columns(3).show(ui, |ui| {
        for (k, line, edge) in [("delay.from", &p.from, p.from_edge), ("delay.to", &p.to, p.to_edge)] {
            ui.label(tr(cx, k));
            let mut pick = None;
            let r = egui::ComboBox::from_id_salt(("delays-line", k))
                .selected_text(line.clone().unwrap_or("–".into()))
                .show_ui(ui, |ui| {
                    for n in &lines {
                        if ui.selectable_label(line.as_ref() == Some(n), n).clicked() {
                            pick = Some((Some(n.clone()), edge));
                        }
                    }
                });
            crate::panels::read_as(ui, &r.response, tr(cx, k));
            ui.horizontal(|ui| {
                if let Some(e) = edge_buttons(ui, edge) {
                    pick = Some((line.clone(), e));
                }
            });
            if let Some((line, edge)) = pick {
                cmds.push(Command::Delays(if k == "delay.from" {
                    DelayCmd::From { line, edge }
                } else {
                    DelayCmd::To { line, edge }
                }));
            }
            ui.end_row();
        }
    });
    ui.horizontal_wrapped(|ui| {
        if let Some(s) = scope_combo(ui, cx, "delays-scope", p.scope) {
            cmds.push(Command::Delays(DelayCmd::Scope(s)));
        }
        ui.label(tr(cx, "periods.bins"));
        let mut bins = p.bins;
        if ui.add(egui::DragValue::new(&mut bins).range(4..=1024)).changed() {
            cmds.push(Command::Delays(DelayCmd::Bins(bins)));
        }
        if p.table.is_some() {
            export_menu(ui, cx.s.lang, ToolTable::Delays, &mut cmds);
        }
    });
    // the limit (setup / hold): a minimum, a maximum or both
    let lim = p.limit;
    let t = &mut cx.t.tools;
    if t.delay_lo.is_empty()
        && t.delay_hi.is_empty()
        && let Some(l) = lim
    {
        let f = |x: Option<f64>| {
            x.map(|x| wireskein_view::time::fmt_time(x).replace(' ', ""))
                .unwrap_or_default()
        };
        t.delay_lo = f(l.min);
        t.delay_hi = f(l.max);
    }
    let lang = cx.s.lang;
    let tl = |k| wireskein_view::text::tr(k, lang);
    ui.horizontal_wrapped(|ui| {
        ui.label(tl("delay.limit"));
        let a = ui.add(
            egui::TextEdit::singleline(&mut t.delay_lo)
                .desired_width(70.0)
                .hint_text(tl("limits.lo")),
        );
        crate::panels::read_as(ui, &a, format!("{} {}", tl("delay.limit"), tl("limits.lo")));
        ui.label("–");
        let b = ui.add(
            egui::TextEdit::singleline(&mut t.delay_hi)
                .desired_width(70.0)
                .hint_text(tl("limits.hi")),
        );
        crate::panels::read_as(ui, &b, format!("{} {}", tl("delay.limit"), tl("limits.hi")));
        let enter = (a.lost_focus() || b.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.small_button(tl("limits.set")).clicked() || enter {
            cmds.push(Command::Delays(DelayCmd::LimitText {
                min: t.delay_lo.clone(),
                max: t.delay_hi.clone(),
            }));
        }
        if ui.small_button(tl("limits.clear")).clicked() {
            t.delay_lo.clear();
            t.delay_hi.clear();
            cmds.push(Command::Delays(DelayCmd::Limit(None)));
        }
    });
    ui.label(RichText::new(tl("delay.hint")).color(pal.dim).small());
    let p = &cx.s.delays;
    if p.from.is_none() || p.to.is_none() {
        ui.label(RichText::new(tr(cx, "delay.pick")).color(pal.dim));
    }
    if p.job.is_some() {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(tr(cx, "stats.busy")).color(pal.dim).small());
        });
    }
    let Some(v) = cx.s.delay_view() else {
        for c in cmds {
            cx.run(c);
        }
        return;
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(&v.title).strong());
        ui.label(format!("{}: {}", tr(cx, "periods.rows"), v.rows));
        if v.unmatched > 0 {
            ui.label(RichText::new(format!("{}: {}", tr(cx, "delay.unmatched"), v.unmatched)).color(pal.dim));
        }
        ui.label(
            RichText::new(format!("{}: {}", tr(cx, "periods.outliers"), v.outliers)).color(if v.outliers > 0 {
                pal.warn
            } else {
                pal.dim
            }),
        );
        if ui
            .small_button("◀")
            .on_hover_text(tr(cx, "periods.prev_outlier"))
            .clicked()
        {
            cmds.push(Command::Delays(DelayCmd::PrevOutlier));
        }
        if ui
            .small_button("▶")
            .on_hover_text(tr(cx, "periods.next_outlier"))
            .clicked()
        {
            cmds.push(Command::Delays(DelayCmd::NextOutlier));
        }
    });
    if !v.limit.is_empty() {
        ui.horizontal_wrapped(|ui| {
            let col = if v.fails > 0 { pal.fail } else { pal.pass };
            let mark = if v.fails > 0 { "×" } else { "✓" };
            ui.label(
                RichText::new(format!("{} {}: {} {mark}", tr(cx, "delay.fails"), v.limit, v.fails))
                    .color(col)
                    .strong(),
            );
            if ui.small_button("◀").on_hover_text(tr(cx, "delay.prev_fail")).clicked() {
                cmds.push(Command::Delays(DelayCmd::PrevFail));
            }
            if ui.small_button("▶").on_hover_text(tr(cx, "delay.next_fail")).clicked() {
                cmds.push(Command::Delays(DelayCmd::NextFail));
            }
        });
    }
    if v.truncated {
        ui.label(RichText::new(tr(cx, "periods.truncated")).color(pal.alert).small());
    }
    egui::Grid::new("delays-stats")
        .num_columns(6)
        .striped(true)
        .show(ui, |ui| {
            for h in [
                "stats.min",
                "stats.mean",
                "stats.max",
                "periods.jitter",
                "periods.pp",
                "stats.n",
            ] {
                ui.label(RichText::new(tr(cx, h)).strong());
            }
            ui.end_row();
            for x in [&v.min, &v.mean, &v.max, &v.sd, &v.pp] {
                ui.label(x);
            }
            ui.label(v.n.to_string());
            ui.end_row();
        });
    histogram(ui, cx, &Hist::of_delays(&v));
    ui.separator();
    // every delay as a row (only the rows in view asked for)
    let shown = cx.s.delays.shown;
    let mut table = TableBuilder::new(ui)
        .id_salt("delays-rows")
        .striped(true)
        .sense(Sense::click())
        .column(Column::auto().at_least(40.0))
        .columns(Column::auto().at_least(90.0), 3);
    if let Some(i) = shown {
        table = table.scroll_to_row(i, None);
    }
    table
        .header(18.0, |mut h| {
            for k in ["col.index", "delay.from", "delay.to", "delay.delay"] {
                h.col(|ui| {
                    ui.strong(tr(cx, k));
                });
            }
        })
        .body(|body| {
            body.rows(18.0, v.rows, |mut row| {
                let i = row.index();
                let Some(r) = cx.s.delay_rows(i, 1).pop() else { return };
                row.set_selected(r.shown);
                let col = if r.fail {
                    Some(pal.fail)
                } else if r.outlier {
                    Some(pal.warn)
                } else {
                    None
                };
                let cell = |s: &str| match col {
                    Some(c) => RichText::new(s).color(c),
                    None => RichText::new(s),
                };
                row.col(|ui| {
                    ui.label(cell(&i.to_string()));
                });
                row.col(|ui| {
                    ui.label(&r.from);
                });
                row.col(|ui| {
                    ui.label(&r.to);
                });
                row.col(|ui| {
                    ui.label(cell(&r.delay));
                });
                if row.response().clicked() {
                    cmds.push(Command::Delays(DelayCmd::Show(i)));
                }
            });
        });
    for c in cmds {
        cx.run(c);
    }
}

/// A stage's lines: per line a level and an edge (stage None: the first, else a stage after it); each change as the
/// pattern panel's command, made the command sent by `wrap` (the pattern search's, or a capture's software trigger's).
#[allow(clippy::too_many_arguments)] // the pattern panel's and the capture form's: which pattern, which stage, sent how
pub(crate) fn terms_grid(
    ui: &mut egui::Ui,
    cx: &Ctx,
    id: &str,
    lines: &[String],
    pat: &wireskein_view::pattern::Pattern,
    stage: Option<usize>,
    wrap: &dyn Fn(PatternCmd) -> Command,
    cmds: &mut Vec<Command>,
) {
    let term = |line: &String, level: Level, edge: Edge| match stage {
        None => PatternCmd::Term {
            line: line.clone(),
            level,
            edge,
        },
        Some(k) => PatternCmd::StageTerm {
            stage: k,
            line: line.clone(),
            level,
            edge,
        },
    };
    egui::Grid::new(id).num_columns(3).striped(true).show(ui, |ui| {
        ui.strong(tr(cx, "periods.line"));
        ui.strong(tr(cx, "pattern.level"));
        ui.strong(tr(cx, "pattern.edge"));
        ui.end_row();
        for n in lines {
            let t = pat.term(n);
            let (level, edge) = t.map(|t| (t.level, t.edge)).unwrap_or_default();
            ui.label(n);
            ui.horizontal(|ui| {
                for (l, s) in [(Level::X, "X"), (Level::Low, "0"), (Level::High, "1")] {
                    if ui.selectable_label(level == l, s).clicked() {
                        cmds.push(wrap(term(n, l, edge)));
                    }
                }
            });
            ui.horizontal(|ui| {
                for (e, s, k) in [
                    (Edge::None, "–", ""),
                    (Edge::Rising, "↑", "pattern.rising"),
                    (Edge::Falling, "↓", "pattern.falling"),
                    (Edge::Any, "↕", "pattern.either"),
                ] {
                    let r = ui.selectable_label(edge == e, s);
                    let r = if k.is_empty() { r } else { r.on_hover_text(tr(cx, k)) };
                    if r.clicked() {
                        cmds.push(wrap(term(n, level, e)));
                    }
                }
            });
            ui.end_row();
        }
    });
}

/// The stages after the first: each its time after the stage before (empty: at any time later) and its lines.
fn stages(ui: &mut egui::Ui, cx: &mut Ctx, lines: &[String], cmds: &mut Vec<Command>) {
    let st: Vec<Stage> = cx.s.pattern.stages.clone();
    for (k, s) in st.iter().enumerate() {
        ui.separator();
        let mut remove = false;
        ui.horizontal_wrapped(|ui| {
            ui.strong(format!("{} {}", tr(cx, "pattern.stage"), k + 2));
            ui.label(tr(cx, "pattern.within"));
            let text = cx.t.tools.within.entry(k).or_insert_with(|| {
                s.within
                    .map(|w| wireskein_view::time::fmt_time(w).replace(' ', ""))
                    .unwrap_or_default()
            });
            let r = ui.add(
                egui::TextEdit::singleline(text)
                    .desired_width(80.0)
                    .hint_text(wireskein_view::text::tr("pattern.any_time", cx.s.lang)),
            );
            if r.lost_focus() {
                let within = parse_secs(text, false).filter(|w| *w > 0.0);
                if within != s.within {
                    cmds.push(Command::Pattern(PatternCmd::StageWithin { stage: k, within }));
                }
            }
            remove = ui
                .small_button("×")
                .on_hover_text(wireskein_view::text::tr("pattern.remove_stage", cx.s.lang))
                .clicked();
        });
        if remove {
            cmds.push(Command::Pattern(PatternCmd::RemoveStage(k)));
            cx.t.tools.within.clear();
            cx.t.tools.bus.clear();
            cx.t.tools.analog.clear();
            continue;
        }
        terms_grid(
            ui,
            cx,
            &format!("pattern-stage-{k}"),
            lines,
            &s.pattern,
            Some(k),
            &Command::Pattern,
            cmds,
        );
        bus_row(ui, cx, Some(k), s.pattern.bus.clone(), cmds);
        analog_row(ui, cx, Some(k), s.pattern.analog.clone(), cmds);
    }
    ui.horizontal(|ui| {
        if ui.button(tr(cx, "pattern.add_stage")).clicked() {
            cmds.push(Command::Pattern(PatternCmd::AddStage));
        }
        if !st.is_empty() {
            ui.label(RichText::new(tr(cx, "pattern.stages_hint")).color(cx.u.pal.dim).small());
        }
    });
}

/// The pattern search: per line a level and an edge, a width condition, the scope; searching, the hits.
pub fn pattern(ui: &mut egui::Ui, cx: &mut Ctx) {
    let Some(d) = cx.s.doc.as_ref() else {
        ui.label(tr(cx, "doc.none"));
        return;
    };
    let mut cmds = vec![];
    let pal = cx.u.pal;
    let ps = &cx.s.pattern;
    let lines: Vec<String> = d.lines.iter().map(|l| l.name.clone()).collect();
    ui.label(RichText::new(tr(cx, "pattern.hint")).color(pal.dim).small());
    ui.horizontal(|ui| {
        if let Some(s) = scope_combo(ui, cx, "pattern-scope", ps.scope) {
            cmds.push(Command::Pattern(PatternCmd::Scope(s)));
        }
    });
    let first = ps.pattern.clone();
    egui::ScrollArea::vertical()
        .id_salt("pattern-lines")
        .max_height(ui.available_height() * 0.55)
        .show(ui, |ui| {
            terms_grid(
                ui,
                cx,
                "pattern-grid",
                &lines,
                &first,
                None,
                &Command::Pattern,
                &mut cmds,
            );
            bus_row(ui, cx, None, first.bus.clone(), &mut cmds);
            analog_row(ui, cx, None, first.analog.clone(), &mut cmds);
            width_row(ui, cx, &lines, &mut cmds);
            stages(ui, cx, &lines, &mut cmds);
        });
    let empty = cx.s.pattern.pattern.is_empty();
    let mut clear = false;
    ui.horizontal(|ui| {
        if ui
            .add_enabled(!empty, egui::Button::new(tr(cx, "pattern.search")))
            .clicked()
        {
            cmds.push(Command::Pattern(PatternCmd::Run));
        }
        if ui.button(tr(cx, "pattern.clear")).clicked() {
            cmds.push(Command::Pattern(PatternCmd::Clear));
            clear = true;
        }
        if cx.s.pattern.found.as_ref().is_some_and(|f| f.count > 0) {
            export_menu(ui, cx.s.lang, ToolTable::PatternHits, &mut cmds);
        }
    });
    if clear {
        cx.t.tools.width_a.clear();
        cx.t.tools.width_b.clear();
        cx.t.tools.within.clear();
        cx.t.tools.bus.clear();
        cx.t.tools.analog.clear();
    }
    let ps = &cx.s.pattern;
    ui.horizontal(|ui| {
        if ps.job.is_some() {
            ui.spinner();
            ui.label(tr(cx, "pattern.searching"));
        } else {
            match &ps.found {
                None => {
                    ui.label(RichText::new(tr(cx, "pattern.not_searched")).color(pal.dim));
                }
                Some(f) if f.count == 0 => {
                    ui.label(tr(cx, "pattern.no_hits"));
                }
                Some(f) => {
                    let cur = ps.cur.map(|k| format!("{} / ", k + 1)).unwrap_or_default();
                    ui.label(RichText::new(format!("{cur}{} {}", f.count, tr(cx, "pattern.hits"))).strong());
                    if ui.button("◀").on_hover_text(tr(cx, "ui.prev")).clicked() {
                        cmds.push(Command::Pattern(PatternCmd::Prev));
                    }
                    if ui.button("▶").on_hover_text(tr(cx, "ui.next")).clicked() {
                        cmds.push(Command::Pattern(PatternCmd::Next));
                    }
                    if ui
                        .add_enabled(
                            f.hits.len() <= wireskein_view::pattern::MARK_MAX,
                            egui::Button::new(tr(cx, "pattern.mark")),
                        )
                        .clicked()
                    {
                        cmds.push(Command::Pattern(PatternCmd::Mark));
                    }
                }
            }
        }
    });
    for c in cmds {
        cx.run(c);
    }
}

/// The width condition: none, the pulse of a line, or the gap before the hit; longer / shorter / between.
fn width_row(ui: &mut egui::Ui, cx: &mut Ctx, lines: &[String], cmds: &mut Vec<Command>) {
    let w = cx.s.pattern.pattern.width.clone();
    let lang = cx.s.lang;
    let tools = &mut cx.t.tools;
    let next = width_editor(
        ui,
        lang,
        "pattern-width-of",
        lines,
        &w,
        &mut tools.width_a,
        &mut tools.width_b,
    );
    if next != w {
        cmds.push(Command::Pattern(PatternCmd::Width(next)));
    }
}

/// A width condition edited (the pattern panel's, a capture's software trigger's): the condition as it is after this
/// frame; `a` and `b` its times as typed.
pub(crate) fn width_editor(
    ui: &mut egui::Ui,
    lang: wireskein_view::Lang,
    id: &str,
    lines: &[String],
    w: &Option<WidthCond>,
    a_text: &mut String,
    b_text: &mut String,
) -> Option<WidthCond> {
    let t = |k| wireskein_view::text::tr(k, lang);
    let secs = |x: f64| wireskein_view::time::fmt_time(x).replace(' ', "");
    if let Some(w) = &w {
        if a_text.is_empty() {
            *a_text = secs(w.a);
        }
        if b_text.is_empty() && w.cmp == Cmp::Between {
            *b_text = secs(w.b);
        }
    }
    let mut next = w.clone();
    ui.horizontal_wrapped(|ui| {
        ui.label(t("pattern.width"));
        let of_name = |o: &Option<WidthCond>| match o.as_ref().map(|w| &w.of) {
            None => t("pattern.width_none").to_string(),
            Some(WidthOf::Gap) => t("pattern.gap").to_string(),
            Some(WidthOf::Pulse(n)) => format!("{} {n}", t("pattern.pulse_of")),
            Some(WidthOf::Period(n)) => format!("{} {n}", t("pattern.period_of")),
            Some(WidthOf::Idle) => t("pattern.idle").to_string(),
        };
        let r = egui::ComboBox::from_id_salt(id)
            .selected_text(of_name(&next))
            .show_ui(ui, |ui| {
                if ui.selectable_label(next.is_none(), t("pattern.width_none")).clicked() {
                    next = None;
                }
                let base = next.clone().unwrap_or(WidthCond {
                    of: WidthOf::Gap,
                    cmp: Cmp::Gt,
                    a: 1e-6,
                    b: 0.0,
                });
                for (key, make) in [
                    ("pattern.pulse_of", WidthOf::Pulse as fn(String) -> WidthOf),
                    ("pattern.period_of", WidthOf::Period),
                ] {
                    for n in lines {
                        let of = make(n.clone());
                        let on = next.as_ref().is_some_and(|w| w.of == of);
                        if ui.selectable_label(on, format!("{} {n}", t(key))).clicked() {
                            next = Some(WidthCond { of, ..base.clone() });
                        }
                    }
                }
                for (key, of) in [("pattern.gap", WidthOf::Gap), ("pattern.idle", WidthOf::Idle)] {
                    let on = next.as_ref().is_some_and(|w| w.of == of);
                    if ui.selectable_label(on, t(key)).clicked() {
                        // a dropout is longer than its time
                        let cmp = if of == WidthOf::Idle { Cmp::Gt } else { base.cmp };
                        next = Some(WidthCond {
                            of,
                            cmp,
                            ..base.clone()
                        });
                    }
                }
            });
        crate::panels::read_as(ui, &r.response, t("pattern.width"));
        if let Some(wc) = next.as_mut() {
            let cmps: &[(Cmp, &str)] = if wc.of == WidthOf::Idle {
                &[(Cmp::Gt, "pattern.gt")]
            } else {
                &[
                    (Cmp::Gt, "pattern.gt"),
                    (Cmp::Lt, "pattern.lt"),
                    (Cmp::Between, "pattern.between"),
                ]
            };
            for &(c, k) in cmps {
                if ui.selectable_label(wc.cmp == c, t(k)).clicked() {
                    wc.cmp = c;
                }
            }
            let a = ui.add(egui::TextEdit::singleline(a_text).desired_width(70.0).hint_text("1us"));
            let mut done = a.lost_focus();
            if wc.cmp == Cmp::Between {
                ui.label("–");
                let b = ui.add(egui::TextEdit::singleline(b_text).desired_width(70.0).hint_text("2us"));
                done |= b.lost_focus();
            }
            if done || a.changed() {
                if let Some(x) = parse_secs(a_text, false) {
                    wc.a = x;
                }
                if let Some(x) = parse_secs(b_text, false) {
                    wc.b = x;
                }
            }
        }
    });
    next
}

/// The spectrum of an analog line (`wireskein_view::spectrum`): its line, window and scope, dB or not, the pieces
/// put together (their mean or most), the plot (the most of each column's bins) with the frequency and level under
/// the pointer and the two markers (a click puts the first, Shift+click or a right click the second), the peak (at
/// its bin and between bins) and the markers' levels and difference.
pub fn spectrum(ui: &mut egui::Ui, cx: &mut Ctx) {
    use wireskein_view::spectrum::{SpectrumCmd, SpectrumView, Window};
    let Some(d) = cx.s.doc.as_ref() else {
        ui.label(tr(cx, "doc.none"));
        return;
    };
    let mut cmds = vec![];
    let set = cx.s.spectrum.clone();
    let pal = cx.u.pal;
    let lines: Vec<String> = d.analog.iter().map(|a| a.name.clone()).collect();
    let line = cx.s.spectrum_line().map(|a| a.name.clone());
    ui.horizontal_wrapped(|ui| {
        ui.label(tr(cx, "spectrum.line"));
        let r = egui::ComboBox::from_id_salt("spectrum-line")
            .selected_text(line.clone().unwrap_or("–".into()))
            .show_ui(ui, |ui| {
                for n in &lines {
                    if ui.selectable_label(line.as_ref() == Some(n), n).clicked() {
                        cmds.push(Command::Spectrum(SpectrumCmd::Line(Some(n.clone()))));
                    }
                }
            });
        crate::panels::read_as(ui, &r.response, tr(cx, "spectrum.line"));
        ui.label(tr(cx, "spectrum.window"));
        let r = egui::ComboBox::from_id_salt("spectrum-window")
            .selected_text(tr(cx, set.window.text_key()))
            .show_ui(ui, |ui| {
                for w in Window::ALL {
                    if ui.selectable_label(set.window == w, tr(cx, w.text_key())).clicked() {
                        cmds.push(Command::Spectrum(SpectrumCmd::Window(w)));
                    }
                }
            });
        crate::panels::read_as(ui, &r.response, tr(cx, "spectrum.window"));
        if let Some(s) = scope_combo(ui, cx, "spectrum-scope", set.scope) {
            cmds.push(Command::Spectrum(SpectrumCmd::Scope(s)));
        }
        let mut db = set.db;
        if ui.checkbox(&mut db, tr(cx, "spectrum.db")).changed() {
            cmds.push(Command::Spectrum(SpectrumCmd::Db(db)));
        }
        ui.label(tr(cx, "spectrum.segments"));
        let mut n = set.segments;
        let r = ui.add(egui::DragValue::new(&mut n).range(1..=wireskein_view::spectrum::SEGMENTS_MAX));
        crate::panels::read_as(ui, &r, tr(cx, "spectrum.segments"));
        if n != set.segments {
            cmds.push(Command::Spectrum(SpectrumCmd::Segments(n)));
        }
        let mut hold = set.max_hold;
        if ui.checkbox(&mut hold, tr(cx, "spectrum.max_hold")).changed() {
            cmds.push(Command::Spectrum(SpectrumCmd::MaxHold(hold)));
        }
        let mut overlap = set.overlap;
        if ui.checkbox(&mut overlap, tr(cx, "spectrum.overlap")).changed() {
            cmds.push(Command::Spectrum(SpectrumCmd::Overlap(overlap)));
        }
        let mut log = set.log_freq;
        if ui.checkbox(&mut log, tr(cx, "spectrum.log_freq")).changed() {
            cmds.push(Command::Spectrum(SpectrumCmd::LogFreq(log)));
        }
        let mut phase = set.phase;
        if ui.checkbox(&mut phase, tr(cx, "spectrum.phase")).changed() {
            cmds.push(Command::Spectrum(SpectrumCmd::Phase(phase)));
        }
        let mut hold = set.hold;
        if ui.checkbox(&mut hold, tr(cx, "spectrum.hold")).changed() {
            cmds.push(Command::Spectrum(SpectrumCmd::Hold(hold)));
        }
        if set.hold && ui.button(tr(cx, "spectrum.hold_clear")).clicked() {
            cmds.push(Command::Spectrum(SpectrumCmd::ClearHold));
        }
    });
    match cx.s.spectrum_view() {
        None => {
            ui.label(RichText::new(tr(cx, "spectrum.none")).color(pal.dim));
        }
        Some(v) => {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{}: {} ({} FFT)", tr(cx, "spectrum.samples"), v.n, v.nfft));
                ui.label(format!(
                    "{}: {}",
                    tr(cx, "spectrum.bin"),
                    wireskein_view::time::fmt_freq(v.df)
                ));
                ui.label(RichText::new(format!("{}: {}", tr(cx, "spectrum.peak"), v.peak_text(set.db))).strong());
                ui.label(format!("{}: {}", tr(cx, "spectrum.fine"), v.fine_text(set.db)));
                if v.segments > 1 {
                    let half = if v.overlap { " (50 %)" } else { "" };
                    ui.label(format!("{} × {}{half}", v.segments, v.n));
                }
                if v.held > 0 {
                    ui.label(format!("{}: {}", tr(cx, "spectrum.held"), v.held));
                }
                if set.phase {
                    let at = v.peak.and_then(|(f, _)| v.phase_at(f));
                    ui.label(format!(
                        "{}: {}",
                        tr(cx, "spectrum.peak_phase"),
                        SpectrumView::phase_text(at)
                    ));
                }
            });
            if v.truncated {
                ui.label(RichText::new(tr(cx, "spectrum.truncated")).color(pal.alert).small());
            }
            // the markers: each one's level, to the peak, taken away; the second's less the first's
            let read = v.markers(set.markers, set.db);
            ui.horizontal_wrapped(|ui| {
                for (k, key, x) in [(0, "spectrum.marker_a", read.a), (1, "spectrum.marker_b", read.b)] {
                    let mut text = format!("{}: {}", tr(cx, key), v.marker_text(x, set.db));
                    if set.phase && x.is_some() {
                        text += &format!(", {}", SpectrumView::phase_text(read.phase[k]));
                    }
                    ui.label(text);
                    if ui.small_button(tr(cx, "spectrum.at_peak")).clicked() {
                        cmds.push(Command::Spectrum(SpectrumCmd::MarkerAtPeak(k)));
                    }
                    if x.is_some() && ui.small_button("×").clicked() {
                        cmds.push(Command::Spectrum(SpectrumCmd::Marker { which: k, freq: None }));
                    }
                }
                ui.label(RichText::new(v.delta_text(read.delta, set.db)).strong());
            });
            if let Some(c) = plot(ui, cx, &v, &set) {
                cmds.push(Command::Spectrum(c));
            }
            if set.phase {
                ui.label(RichText::new(tr(cx, "spectrum.phase_hint")).color(pal.dim).small());
            }
        }
    }
    ui.label(RichText::new(tr(cx, "spectrum.hint")).color(pal.dim).small());
    ui.label(RichText::new(tr(cx, "spectrum.marker_hint")).color(pal.dim).small());
    for c in cmds {
        cx.run(c);
    }

    /// The plot: a line through the columns (the levels, or the phase: broken where it is not drawn), the levels or
    /// degrees at its grid's lines, the frequencies below (linear or logarithmic), the markers; a click puts a marker
    /// (the first; Shift or the right button: the second).
    fn plot(
        ui: &mut egui::Ui,
        cx: &Ctx,
        v: &SpectrumView,
        set: &wireskein_view::spectrum::SpectrumSet,
    ) -> Option<SpectrumCmd> {
        let (db, markers, phase) = (set.db, set.markers, set.phase);
        let axis = v.axis(set.log_freq);
        let pal = cx.u.pal;
        let w = ui.available_width().max(160.0);
        let h = (ui.available_height() - 24.0).clamp(120.0, 600.0);
        let (resp, painter) = ui.allocate_painter(vec2(w, h), Sense::click());
        let r = resp.rect;
        painter.rect_filled(r, 2.0, pal.lane_alt);
        let cols = (r.width() - 4.0).max(1.0) as usize;
        let (ys, [lo, hi]) = v.plot(cols, db, set.log_freq, phase);
        let plot_h = r.height() - 16.0;
        let y_of = |x: f64| {
            let f = ((x - lo) / (hi - lo)).clamp(0.0, 1.0) as f32;
            r.top() + 2.0 + (1.0 - f) * (plot_h - 4.0)
        };
        // a grid line every 20 dB (as it is: quarters)
        let font = egui::FontId::proportional(crate::theme::px(10.0));
        let steps: Vec<f64> = if phase {
            (0..=4).map(|k| -180.0 + 90.0 * k as f64).collect()
        } else if db {
            (0..=6).map(|k| hi - 20.0 * k as f64).collect()
        } else {
            (0..=4).map(|k| lo + (hi - lo) * k as f64 / 4.0).collect()
        };
        let value_text = |x: f64| {
            if phase {
                SpectrumView::phase_text(Some(x))
            } else {
                v.level_text(x, db)
            }
        };
        for s in steps {
            let y = y_of(s);
            painter.hline(r.left()..=r.right(), y, egui::Stroke::new(1.0, pal.grid));
            painter.text(
                pos2(r.left() + 2.0, y),
                egui::Align2::LEFT_TOP,
                value_text(s),
                font.clone(),
                pal.dim,
            );
        }
        // the line, broken where a column has no value (the phase of a bin too low to read)
        let mut run: Vec<egui::Pos2> = vec![];
        for (i, &y) in ys.iter().enumerate() {
            if y.is_finite() {
                run.push(pos2(r.left() + 2.0 + i as f32, y_of(y)));
                continue;
            }
            if !run.is_empty() {
                painter.add(egui::Shape::line(
                    std::mem::take(&mut run),
                    egui::Stroke::new(1.2, pal.accent),
                ));
            }
        }
        if run.len() == 1 {
            painter.circle_filled(run[0], 1.2, pal.accent);
        } else if !run.is_empty() {
            painter.add(egui::Shape::line(run, egui::Stroke::new(1.2, pal.accent)));
        }
        let x_of = |f: f64| r.left() + 2.0 + axis.u_of(f) as f32 * (r.width() - 4.0);
        for (u, f) in axis.ticks() {
            let align = if u <= 0.0 {
                egui::Align2::LEFT_BOTTOM
            } else if u >= 1.0 {
                egui::Align2::RIGHT_BOTTOM
            } else {
                egui::Align2::CENTER_BOTTOM
            };
            let x = r.left() + 2.0 + u as f32 * (r.width() - 4.0);
            if u > 0.0 && u < 1.0 && axis.log {
                painter.vline(x, r.top()..=r.bottom() - 14.0, egui::Stroke::new(1.0, pal.grid));
            }
            painter.text(
                pos2(x, r.bottom() - 1.0),
                align,
                wireskein_view::time::fmt_freq(f),
                font.clone(),
                pal.dim,
            );
        }
        // the markers: a line at each one's frequency, its number at the top
        for (k, f) in markers.iter().enumerate() {
            let Some(f) = f else { continue };
            let x = x_of(*f);
            painter.vline(x, r.top()..=r.bottom() - 14.0, egui::Stroke::new(1.0, pal.warn));
            painter.text(
                pos2(x + 2.0, r.top() + 2.0),
                egui::Align2::LEFT_TOP,
                format!("{}", k + 1),
                font.clone(),
                pal.warn,
            );
        }
        let f_at = |x: f32| axis.f_at(((x - r.left() - 2.0) / (r.width() - 4.0)) as f64);
        let put = |p: egui::Pos2, which: usize| SpectrumCmd::Marker {
            which,
            freq: Some(f_at(p.x)),
        };
        let shift = ui.input(|i| i.modifiers.shift);
        let cmd = if resp.secondary_clicked() {
            resp.interact_pointer_pos().map(|p| put(p, 1))
        } else if resp.clicked() {
            resp.interact_pointer_pos().map(|p| put(p, shift as usize))
        } else {
            None
        };
        if let Some(p) = resp.hover_pos() {
            let i = ((p.x - r.left() - 2.0).max(0.0) as usize).min(ys.len().saturating_sub(1));
            painter.vline(p.x, r.top()..=r.bottom() - 14.0, egui::Stroke::new(1.0, pal.dim));
            let f = axis.f_at((i as f64 + 0.5) / ys.len() as f64);
            let at = if ys[i].is_finite() {
                value_text(ys[i])
            } else {
                "–".into()
            };
            let tip = format!("{}: {}", wireskein_view::time::fmt_freq(f), at);
            resp.on_hover_text_at_pointer(tip);
        }
        cmd
    }
}

/// The persistence panel: its line, scope and periods a sweep, the sweeps' count, a period and the line's range, and
/// the grid drawn as brightness (`PersistView::shades`) in the accent colour, the crossing at the middle.
pub fn persist(ui: &mut egui::Ui, cx: &mut Ctx) {
    use wireskein_view::mask::MaskCmd;
    use wireskein_view::persist::{PERIODS_MAX, PersistCmd, Slope, YScale, grid_for};
    let Some(d) = cx.s.doc.as_ref() else {
        ui.label(tr(cx, "doc.none"));
        return;
    };
    let mut cmds = vec![];
    let set = cx.s.persist.clone();
    let pal = cx.u.pal;
    let tick_hz = d.tick_hz;
    let lines: Vec<String> = d.analog.iter().map(|a| a.name.clone()).collect();
    let line = cx.s.persist_line().map(|a| a.name.clone());
    ui.horizontal_wrapped(|ui| {
        ui.label(tr(cx, "persist.line"));
        let r = egui::ComboBox::from_id_salt("persist-line")
            .selected_text(line.clone().unwrap_or("–".into()))
            .show_ui(ui, |ui| {
                for n in &lines {
                    if ui.selectable_label(line.as_ref() == Some(n), n).clicked() {
                        cmds.push(Command::Persist(PersistCmd::Line(Some(n.clone()))));
                    }
                }
            });
        crate::panels::read_as(ui, &r.response, tr(cx, "persist.line"));
        if let Some(s) = scope_combo(ui, cx, "persist-scope", set.scope) {
            cmds.push(Command::Persist(PersistCmd::Scope(s)));
        }
        ui.label(tr(cx, "persist.periods"));
        let mut n = set.periods;
        let r = ui.add(egui::DragValue::new(&mut n).range(1..=PERIODS_MAX));
        crate::panels::read_as(ui, &r, tr(cx, "persist.periods"));
        if n != set.periods {
            cmds.push(Command::Persist(PersistCmd::Periods(n)));
        }
        ui.label(tr(cx, "persist.y"));
        let r = egui::ComboBox::from_id_salt("persist-y")
            .selected_text(tr(cx, set.y.text_key()))
            .show_ui(ui, |ui| {
                for y in YScale::ALL {
                    if ui.selectable_label(set.y == y, tr(cx, y.text_key())).clicked() {
                        cmds.push(Command::Persist(PersistCmd::Y(y)));
                    }
                }
            });
        crate::panels::read_as(ui, &r.response, tr(cx, "persist.y"));
    });
    // the trigger: its edge and its level (empty: the middle; sent when typed)
    ui.horizontal_wrapped(|ui| {
        ui.label(tr(cx, "persist.slope"));
        let r = egui::ComboBox::from_id_salt("persist-slope")
            .selected_text(tr(cx, set.slope.text_key()))
            .show_ui(ui, |ui| {
                for sl in Slope::ALL {
                    if ui.selectable_label(set.slope == sl, tr(cx, sl.text_key())).clicked() {
                        cmds.push(Command::Persist(PersistCmd::Slope(sl)));
                    }
                }
            });
        crate::panels::read_as(ui, &r.response, tr(cx, "persist.slope"));
        ui.label(tr(cx, "persist.level"));
        let mut text =
            cx.t.tools
                .persist_level
                .clone()
                .unwrap_or_else(|| set.level.map(|l| l.to_string()).unwrap_or_default());
        let r = ui.add(
            egui::TextEdit::singleline(&mut text)
                .desired_width(80.0)
                .hint_text(tr(cx, "persist.level_auto")),
        );
        crate::panels::read_as(ui, &r, tr(cx, "persist.level"));
        if r.changed() {
            cx.t.tools.persist_level = Some(text.clone());
        }
        if r.lost_focus()
            && let Some(t) = cx.t.tools.persist_level.take()
        {
            cmds.push(Command::Persist(PersistCmd::LevelText(t)));
        }
        ui.label(tr(cx, "persist.holdoff"));
        let mut text = cx.t.tools.persist_holdoff.clone().unwrap_or_else(|| {
            set.holdoff
                .map(|h| wireskein_view::time::fmt_time(h).replace(' ', ""))
                .unwrap_or_default()
        });
        let r = ui.add(
            egui::TextEdit::singleline(&mut text)
                .desired_width(80.0)
                .hint_text(tr(cx, "persist.holdoff_none")),
        );
        crate::panels::read_as(ui, &r, tr(cx, "persist.holdoff"));
        if r.changed() {
            cx.t.tools.persist_holdoff = Some(text.clone());
        }
        if r.lost_focus()
            && let Some(t) = cx.t.tools.persist_holdoff.take()
        {
            cmds.push(Command::Persist(PersistCmd::HoldoffText(t)));
        }
    });
    // the mask test: on or off, its reaches (sent when typed), the band kept or let go
    ui.horizontal_wrapped(|ui| {
        let mut on = set.mask.on;
        if ui.checkbox(&mut on, tr(cx, "mask.on")).changed() {
            cmds.push(Command::Persist(PersistCmd::Mask(MaskCmd::On(on))));
        }
        if !set.mask.on {
            return;
        }
        for (k, key, now) in [
            (0, "mask.y_tol", set.mask.y_tol.map(|y| y.to_string())),
            (
                1,
                "mask.x_tol",
                set.mask
                    .x_tol
                    .map(|x| wireskein_view::time::fmt_time(x).replace(' ', "")),
            ),
        ] {
            ui.label(tr(cx, key));
            let mut text = cx.t.tools.mask_tol[k]
                .clone()
                .unwrap_or_else(|| now.unwrap_or_default());
            let r = ui.add(
                egui::TextEdit::singleline(&mut text)
                    .desired_width(70.0)
                    .hint_text(tr(cx, if k == 0 { "mask.y_auto" } else { "mask.x_auto" })),
            );
            crate::panels::read_as(ui, &r, tr(cx, key));
            if r.changed() {
                cx.t.tools.mask_tol[k] = Some(text.clone());
            }
            if r.lost_focus()
                && let Some(t) = cx.t.tools.mask_tol[k].take()
            {
                cmds.push(Command::Persist(PersistCmd::Mask(if k == 0 {
                    MaskCmd::YTolText(t)
                } else {
                    MaskCmd::XTolText(t)
                })));
            }
        }
        if set.mask.kept.is_some() {
            if ui.small_button(tr(cx, "mask.free")).clicked() {
                cmds.push(Command::Persist(PersistCmd::Mask(MaskCmd::Free)));
            }
        } else if ui.small_button(tr(cx, "mask.keep")).clicked() {
            cmds.push(Command::Persist(PersistCmd::Mask(MaskCmd::Keep)));
        }
        // the mask's edits undone and done again (`MaskCmd::Undo` / `Redo`)
        let (undo, redo) = cx.s.edits.count(wireskein_view::undo::Tool::Mask);
        for (n, key, c) in [(undo, "mask.undo", MaskCmd::Undo), (redo, "mask.redo", MaskCmd::Redo)] {
            let label = if n > 0 {
                format!("{} ({n})", tr(cx, key))
            } else {
                tr(cx, key).to_string()
            };
            if ui.add_enabled(n > 0, egui::Button::new(label).small()).clicked() {
                cmds.push(Command::Persist(PersistCmd::Mask(c)));
            }
        }
    });
    // the polygons drawn by hand where the line must not go: drawn by clicks on the grid, closed or let go; the band
    // tested too or not
    if set.mask.on {
        ui.horizontal_wrapped(|ui| {
            let mut band = set.mask.band;
            if ui.checkbox(&mut band, tr(cx, "mask.band")).changed() {
                cmds.push(Command::Persist(PersistCmd::Mask(MaskCmd::Band(band))));
            }
            match cx.t.tools.mask_draw.as_ref().map(Vec::len) {
                None => {
                    if ui.small_button(tr(cx, "mask.draw")).clicked() {
                        cx.t.tools.mask_draw = Some(vec![]);
                    }
                }
                Some(n) => {
                    ui.label(RichText::new(tr(cx, "mask.drawing")).color(pal.dim).small());
                    if ui
                        .add_enabled(n >= 3, egui::Button::new(tr(cx, "mask.close")).small())
                        .clicked()
                        && let Some(p) = cx.t.tools.mask_draw.take()
                    {
                        cmds.push(Command::Persist(PersistCmd::Mask(MaskCmd::AddPolygon(
                            wireskein_view::mask::Polygon(p),
                        ))));
                    }
                    if ui.small_button(tr(cx, "mask.cancel")).clicked() {
                        cx.t.tools.mask_draw = None;
                    }
                }
            }
            let n = set.mask.polygons.len();
            if n > 0
                && ui
                    .small_button(format!("{} ({n})", tr(cx, "mask.clear_polygons")))
                    .clicked()
            {
                cmds.push(Command::Persist(PersistCmd::Mask(MaskCmd::ClearPolygons)));
            }
        });
        // each polygon taken away alone; its corners moved and taken away on the grid
        if !set.mask.polygons.is_empty() && cx.t.tools.mask_draw.is_none() {
            ui.horizontal_wrapped(|ui| {
                for (i, p) in set.mask.polygons.iter().enumerate() {
                    if ui
                        .small_button(format!("× {} {} ({})", tr(cx, "mask.polygon"), i + 1, p.0.len()))
                        .on_hover_text(tr(cx, "mask.remove_polygon"))
                        .clicked()
                    {
                        cmds.push(Command::Persist(PersistCmd::Mask(MaskCmd::RemovePolygon(i))));
                    }
                    let r = ui
                        // (no "⧉" before it: neither the UI fonts nor the subset have it, egui drew none)
                        .small_button(tr(cx, "mask.copy"))
                        .on_hover_text(tr(cx, "mask.copy_hint"));
                    crate::panels::read_as(
                        ui,
                        &r,
                        format!("{} {} {}", tr(cx, "mask.copy"), tr(cx, "mask.polygon"), i + 1),
                    );
                    if r.clicked() {
                        cmds.push(Command::Persist(PersistCmd::Mask(MaskCmd::CopyPolygon {
                            polygon: i,
                            by: [copy_shift(p), 0.0],
                        })));
                    }
                }
                ui.label(RichText::new(tr(cx, "mask.corner_hint")).color(pal.dim).small());
            });
        }
    } else {
        cx.t.tools.mask_draw = None;
        cx.t.tools.mask_move = None;
        cx.t.tools.mask_shift = None;
    }
    match cx.s.persist_view() {
        None => {
            ui.label(RichText::new(tr(cx, "persist.none")).color(pal.dim));
        }
        Some(v) => {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!("{}: {} / {}", tr(cx, "persist.sweeps"), v.sweeps, v.crossings));
                ui.label(format!("{}: {}", tr(cx, "persist.period"), v.period_text(tick_hz)));
                ui.label(v.range_text());
                let arrow = if v.slope == Slope::Rising { "↑" } else { "↓" };
                ui.label(format!("{}: {arrow} {}", tr(cx, "persist.slope"), v.level_text()));
                if v.holdoff > 0.0 {
                    ui.label(format!(
                        "{}: {} ({} {})",
                        tr(cx, "persist.holdoff"),
                        wireskein_view::time::fmt_time(v.holdoff / tick_hz),
                        v.held,
                        tr(cx, "persist.held")
                    ));
                }
            });
            if v.truncated {
                ui.label(RichText::new(tr(cx, "persist.truncated")).color(pal.alert).small());
            }
            if let Some(m) = &v.mask {
                ui.horizontal_wrapped(|ui| {
                    let color = if m.failed > 0 { pal.fail } else { pal.pass };
                    ui.label(RichText::new(format!("{}: {}", tr(cx, "mask.failed"), m.count_text())).color(color));
                    if m.kept {
                        ui.label(RichText::new(tr(cx, "mask.kept")).color(pal.dim));
                    }
                    if m.other_span {
                        ui.label(RichText::new(tr(cx, "mask.other_span")).color(pal.alert).small());
                    }
                    if m.failed > 0 {
                        for (key, c) in [("mask.prev", MaskCmd::Prev), ("mask.next", MaskCmd::Next)] {
                            if ui.small_button(tr(cx, key)).clicked() {
                                cmds.push(Command::Persist(PersistCmd::Mask(c)));
                            }
                        }
                    }
                });
            }
            let w = ui.available_width().max(160.0);
            let h = (w / 2.0).clamp(100.0, 400.0);
            let drawing = cx.t.tools.mask_draw.is_some();
            let corners = set.mask.on && !set.mask.polygons.is_empty() && !drawing;
            let sense = if drawing {
                Sense::click()
            } else if corners {
                Sense::click_and_drag()
            } else {
                Sense::hover()
            };
            let (resp, painter) = ui.allocate_painter(vec2(w, h), sense);
            let r = resp.rect;
            cx.t.tools.persist_grid = Some(r);
            // a polygon's corner on the grid, and the one nearest a point within 7 points (to move or take away)
            let corner_at = |&[x, y]: &[f64; 2]| {
                pos2(
                    r.left() + x as f32 * r.width(),
                    r.top() + v.y_of(y).clamp(-0.02, 1.02) as f32 * r.height(),
                )
            };
            let nearest = |p: egui::Pos2| {
                set.mask
                    .polygons
                    .iter()
                    .enumerate()
                    .flat_map(|(i, poly)| poly.0.iter().enumerate().map(move |(j, c)| (i, j, c)))
                    .map(|(i, j, c)| (i, j, corner_at(c).distance(p)))
                    .filter(|&(_, _, d)| d <= 7.0)
                    .min_by(|a, b| a.2.total_cmp(&b.2))
                    .map(|(i, j, _)| (i, j))
            };
            let on_grid = |p: egui::Pos2| {
                [
                    ((p.x - r.left()) / r.width()).clamp(0.0, 1.0),
                    ((p.y - r.top()) / r.height()).clamp(0.0, 1.0),
                ]
            };
            // a point on the grid as the polygons hold theirs (across the sweep, a value), and what they are scaled by
            // to points
            let value_of = |p: egui::Pos2| {
                let [x, y] = on_grid(p);
                [x as f64, v.hi - y as f64 * (v.hi - v.lo)]
            };
            let scale = [
                r.width() as f64,
                r.height() as f64 / (v.hi - v.lo).abs().max(f64::MIN_POSITIVE),
            ];
            if corners {
                // where the press was, not where the drag is seen to start (a few points on: a quick drag would
                // miss the corner)
                if resp.drag_started()
                    && let Some(p) = ui.input(|i| i.pointer.press_origin()).or(resp.interact_pointer_pos())
                {
                    if let Some((i, j)) = nearest(p) {
                        cx.t.tools.mask_move = Some((i, j, on_grid(p)));
                    } else {
                        // inside a polygon (the last drawn on top): taken whole
                        let [x, y] = value_of(p);
                        if let Some(i) = set.mask.polygons.iter().rposition(|q| q.contains(x, y)) {
                            cx.t.tools.mask_shift = Some((i, on_grid(p), on_grid(p)));
                        }
                    }
                }
                if let Some((_, _, at)) = cx.t.tools.mask_move.as_mut()
                    && let Some(p) = resp.interact_pointer_pos()
                {
                    *at = on_grid(p);
                }
                if let Some((_, _, at)) = cx.t.tools.mask_shift.as_mut()
                    && let Some(p) = resp.interact_pointer_pos()
                {
                    *at = on_grid(p);
                }
                if resp.drag_stopped()
                    && let Some((polygon, [x0, y0], [x1, y1])) = cx.t.tools.mask_shift.take()
                {
                    let by = [(x1 - x0) as f64, -((y1 - y0) as f64) * (v.hi - v.lo)];
                    let copy = ui.input(|i| i.modifiers.command);
                    cmds.push(Command::Persist(PersistCmd::Mask(if copy {
                        MaskCmd::CopyPolygon { polygon, by }
                    } else {
                        MaskCmd::MovePolygon { polygon, by }
                    })));
                }
                // a click on an edge (not at a corner): a corner added there
                if resp.clicked()
                    && let Some(p) = resp.interact_pointer_pos()
                    && nearest(p).is_none()
                {
                    let at = value_of(p);
                    let hit = set
                        .mask
                        .polygons
                        .iter()
                        .enumerate()
                        .filter_map(|(i, q)| q.nearest_edge(at, scale).map(|(e, d)| (i, e, d)))
                        .filter(|x| x.2 <= 6.0)
                        .min_by(|a, b| a.2.total_cmp(&b.2));
                    if let Some((polygon, after, _)) = hit {
                        cmds.push(Command::Persist(PersistCmd::Mask(MaskCmd::InsertCorner {
                            polygon,
                            after,
                            at,
                        })));
                    }
                }
                if resp.drag_stopped()
                    && let Some((polygon, corner, [x, y])) = cx.t.tools.mask_move.take()
                {
                    let to = [x as f64, v.hi - y as f64 * (v.hi - v.lo)];
                    cmds.push(Command::Persist(PersistCmd::Mask(MaskCmd::MoveCorner {
                        polygon,
                        corner,
                        to,
                    })));
                }
                if resp.secondary_clicked()
                    && let Some(p) = resp.interact_pointer_pos()
                    && let Some((polygon, corner)) = nearest(p)
                {
                    cmds.push(Command::Persist(PersistCmd::Mask(MaskCmd::RemoveCorner {
                        polygon,
                        corner,
                    })));
                }
            } else {
                cx.t.tools.mask_move = None;
                cx.t.tools.mask_shift = None;
            }
            painter.rect_filled(r, 2.0, pal.lane_alt);
            // a corner of the polygon being drawn: where the grid is clicked, across the sweep and as a value
            if drawing
                && resp.clicked()
                && let Some(p) = resp.interact_pointer_pos()
                && let Some(corners) = cx.t.tools.mask_draw.as_mut()
                && corners.len() < wireskein_view::mask::CORNERS_MAX
            {
                let x = ((p.x - r.left()) / r.width()).clamp(0.0, 1.0) as f64;
                let y = ((p.y - r.top()) / r.height()) as f64;
                corners.push([x, v.hi - y * (v.hi - v.lo)]);
            }
            // a cell a pixel or so: the grid asked for as large as it is drawn (counted again the next frame), so the
            // texture is not stretched into steps
            let ppp = ui.ctx().pixels_per_point();
            let want = grid_for((r.width() * ppp) as f64, (r.height() * ppp) as f64);
            if set.grid != Some(want) {
                cmds.push(Command::Persist(PersistCmd::Grid(Some(want))));
            }
            // the grid as a texture, made again only for other sweeps or another colour (the sweeps it was made from
            // kept with it, so another's can never be taken for them)
            type Kept = (
                std::sync::Arc<wireskein_view::persist::PersistView>,
                egui::Color32,
                egui::TextureHandle,
            );
            let id = ui.scope_id().with("persist-texture");
            let a = pal.accent;
            let kept = ui.data_mut(|m| m.get_temp::<Kept>(id));
            let tex = match kept {
                Some((k, c, t)) if std::sync::Arc::ptr_eq(&k, &v) && c == a => t,
                _ => {
                    let rgba: Vec<u8> = v.shades().iter().flat_map(|&s| [a.r(), a.g(), a.b(), s]).collect();
                    let img = egui::ColorImage::from_rgba_unmultiplied([v.cols, v.rows], &rgba);
                    let t = ui.ctx().load_texture("persist", img, egui::TextureOptions::LINEAR);
                    ui.data_mut(|m| m.insert_temp::<Kept>(id, (v.clone(), a, t.clone())));
                    t
                }
            };
            let uv = egui::Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(tex.id(), r, uv, egui::Color32::WHITE);
            // the mask: its band's edges, and the samples outside it in the failing colour (a texture of their own,
            // made again only for other sweeps)
            if let Some(m) = &v.mask {
                let stroke = egui::Stroke::new(1.0, pal.pass.gamma_multiply(0.8));
                // the band's edges only while it is tested (the polygons alone: none)
                let edges: &[&Vec<f64>] = if set.mask.band { &[&m.band.lo, &m.band.hi] } else { &[] };
                for edge in edges {
                    let pts: Vec<egui::Pos2> = edge
                        .iter()
                        .enumerate()
                        .map(|(c, &e)| {
                            let x = r.left() + (c as f32 + 0.5) / edge.len() as f32 * r.width();
                            let y = r.top() + v.y_of(e).clamp(-0.02, 1.02) as f32 * r.height();
                            pos2(x, y)
                        })
                        .collect();
                    painter.add(egui::Shape::line(pts, stroke));
                }
                if m.failed > 0 {
                    type KeptFail = (
                        std::sync::Arc<wireskein_view::persist::PersistView>,
                        egui::TextureHandle,
                    );
                    let fid = ui.scope_id().with("persist-fails");
                    let kept = ui.data_mut(|d| d.get_temp::<KeptFail>(fid));
                    let ftex = match kept {
                        Some((k, t)) if std::sync::Arc::ptr_eq(&k, &v) => t,
                        _ => {
                            let f = pal.fail;
                            let rgba: Vec<u8> =
                                m.fail_shades().iter().flat_map(|&s| [f.r(), f.g(), f.b(), s]).collect();
                            let img = egui::ColorImage::from_rgba_unmultiplied([v.cols, v.rows], &rgba);
                            let t = ui
                                .ctx()
                                .load_texture("persist-fails", img, egui::TextureOptions::NEAREST);
                            ui.data_mut(|d| d.insert_temp::<KeptFail>(fid, (v.clone(), t.clone())));
                            t
                        }
                    };
                    painter.image(ftex.id(), r, uv, egui::Color32::WHITE);
                }
            }
            // the polygons (closed, in the failing colour) and the one being drawn (its corners so far)
            let at = corner_at;
            if set.mask.on {
                let moving = cx.t.tools.mask_move;
                let shift = cx.t.tools.mask_shift;
                for (i, p) in set.mask.polygons.iter().enumerate() {
                    // (a polygon being dragged whole drawn where it would go too, a copy's outline beside it)
                    if let Some((si, [x0, y0], [x1, y1])) = shift
                        && si == i
                    {
                        let d = vec2((x1 - x0) * r.width(), (y1 - y0) * r.height());
                        let pts: Vec<egui::Pos2> = p.0.iter().map(|c| at(c) + d).collect();
                        painter.add(egui::Shape::closed_line(pts, egui::Stroke::new(1.0, pal.warn)));
                    }
                    // (the corner being dragged where the pointer is)
                    let pts: Vec<egui::Pos2> =
                        p.0.iter()
                            .enumerate()
                            .map(|(j, c)| match moving {
                                Some((mi, mj, [x, y])) if mi == i && mj == j => {
                                    pos2(r.left() + x * r.width(), r.top() + y * r.height())
                                }
                                _ => at(c),
                            })
                            .collect();
                    painter.add(egui::Shape::closed_line(pts.clone(), egui::Stroke::new(1.5, pal.fail)));
                    if !drawing {
                        for q in pts {
                            let b = egui::Rect::from_center_size(q, vec2(7.0, 7.0));
                            painter.rect_filled(b, 1.0, pal.bg);
                            painter.rect_stroke(b, 1.0, egui::Stroke::new(1.0, pal.fail), egui::StrokeKind::Inside);
                        }
                    }
                }
            }
            if let Some(corners) = &cx.t.tools.mask_draw {
                let pts: Vec<egui::Pos2> = corners.iter().map(at).collect();
                painter.add(egui::Shape::line(pts.clone(), egui::Stroke::new(1.0, pal.warn)));
                for p in pts {
                    painter.circle_filled(p, 2.5, pal.warn);
                }
            }
            // the crossing (the trigger) at the middle, its level across where it is on the grid; the sweep's ends'
            // times under it
            painter.vline(r.center().x, r.y_range(), egui::Stroke::new(1.0, pal.grid));
            let y = v.y_of(v.level);
            if (0.0..=1.0).contains(&y) {
                let y = r.top() + y as f32 * r.height();
                painter.hline(r.x_range(), y, egui::Stroke::new(1.0, pal.grid));
                let arrow = if v.slope == Slope::Rising { "↑" } else { "↓" };
                painter.text(
                    pos2(r.left() + 2.0, y - 1.0),
                    egui::Align2::LEFT_BOTTOM,
                    format!("{arrow} {}", v.level_text()),
                    egui::FontId::proportional(crate::theme::px(10.0)),
                    pal.dim,
                );
            }
            let font = egui::FontId::proportional(crate::theme::px(10.0));
            let [a, m, b] = v.ends_texts(tick_hz);
            for (x, align, s) in [
                (r.left() + 2.0, egui::Align2::LEFT_BOTTOM, a),
                (r.center().x, egui::Align2::CENTER_BOTTOM, m),
                (r.right() - 2.0, egui::Align2::RIGHT_BOTTOM, b),
            ] {
                painter.text(pos2(x, r.bottom() - 1.0), align, s, font.clone(), pal.dim);
            }
        }
    }
    ui.label(RichText::new(tr(cx, "persist.hint")).color(pal.dim).small());
    for c in cmds {
        cx.run(c);
    }
}

/// The XY panel: its X and Y lines (swapped by a button) and scope, the points' count and each line's range, and the
/// plot: the points joined in their order on a square (in one colour or by their time), the point nearest the pointer
/// read, two cursors put by a click (A) and a right click (B) and read below it with their difference.
pub fn xy(ui: &mut egui::Ui, cx: &mut Ctx) {
    use wireskein_view::xy::XyCmd;
    let Some(d) = cx.s.doc.as_ref() else {
        ui.label(tr(cx, "doc.none"));
        return;
    };
    let mut cmds = vec![];
    let set = cx.s.xy.clone();
    let pal = cx.u.pal;
    let tick_hz = d.tick_hz;
    let lines: Vec<String> = d.analog.iter().map(|a| a.name.clone()).collect();
    let (x, y) = cx.s.xy_lines();
    let (x, y) = (x.map(|a| a.name.clone()), y.map(|a| a.name.clone()));
    ui.horizontal_wrapped(|ui| {
        for (key, id, now, axis) in [("xy.x", "xy-x", &x, 0), ("xy.y", "xy-y", &y, 1)] {
            ui.label(tr(cx, key));
            let r = egui::ComboBox::from_id_salt(id)
                .selected_text(now.clone().unwrap_or("–".into()))
                .show_ui(ui, |ui| {
                    for n in &lines {
                        if ui.selectable_label(now.as_ref() == Some(n), n).clicked() {
                            let l = Some(n.clone());
                            cmds.push(Command::Xy(if axis == 0 { XyCmd::X(l) } else { XyCmd::Y(l) }));
                        }
                    }
                });
            crate::panels::read_as(ui, &r.response, tr(cx, key));
        }
        let r = ui.button("⇄").on_hover_text(tr(cx, "xy.swap"));
        crate::panels::read_as(ui, &r, tr(cx, "xy.swap"));
        if r.clicked() {
            cmds.push(Command::Xy(XyCmd::Swap));
        }
        if let Some(s) = scope_combo(ui, cx, "xy-scope", set.scope) {
            cmds.push(Command::Xy(XyCmd::Scope(s)));
        }
        let mut on = set.time_color;
        if ui.checkbox(&mut on, tr(cx, "xy.time_color")).changed() {
            cmds.push(Command::Xy(XyCmd::TimeColor(on)));
        }
        if set.cursors.iter().any(|c| c.is_some()) {
            let r = ui.small_button(tr(cx, "xy.cursors_clear"));
            crate::panels::read_as(ui, &r, tr(cx, "xy.cursors_clear"));
            if r.clicked() {
                for which in 0..2 {
                    cmds.push(Command::Xy(XyCmd::Cursor { which, at: None }));
                }
            }
        }
    });
    match cx.s.xy_view() {
        None => {
            ui.label(RichText::new(tr(cx, "xy.none")).color(pal.dim));
        }
        Some(v) => {
            ui.horizontal_wrapped(|ui| {
                ui.label(format!(
                    "{}: {} / {} {}",
                    tr(cx, "xy.points"),
                    v.points.len(),
                    v.n,
                    tr(cx, "xy.of_samples")
                ));
                for t in v.range_texts() {
                    ui.label(t);
                }
            });
            plot(ui, cx, &v, &set, &mut cmds);
            if set.time_color {
                legend(ui, cx, &v, tick_hz);
            }
            for t in v.cursor_texts(&set.cursors) {
                ui.label(t);
            }
        }
    }
    ui.label(RichText::new(tr(cx, "xy.hint")).color(pal.dim).small());
    for c in cmds {
        cx.run(c);
    }

    /// The colours by time: a bar from the first point's to the last's, their times at its ends.
    fn legend(ui: &mut egui::Ui, cx: &Ctx, v: &wireskein_view::xy::XyView, tick_hz: f64) {
        let pal = cx.u.pal;
        let [a, b] = v.time_texts(tick_hz);
        ui.horizontal(|ui| {
            ui.label(RichText::new(a).color(pal.dim).small());
            let (resp, painter) = ui.allocate_painter(vec2(120.0, 8.0), Sense::hover());
            let r = resp.rect;
            let n = 24;
            for i in 0..n {
                let [cr, cg, cb] = wireskein_view::xy::time_color(i as f64 / (n - 1) as f64);
                let x0 = r.left() + r.width() * i as f32 / n as f32;
                let x1 = r.left() + r.width() * (i + 1) as f32 / n as f32;
                let cell = egui::Rect::from_min_max(pos2(x0, r.top()), pos2(x1, r.bottom()));
                painter.rect_filled(cell, 0.0, egui::Color32::from_rgb(cr, cg, cb));
            }
            ui.label(RichText::new(b).color(pal.dim).small());
        });
    }

    /// The square: a grid at quarters, the points joined (in the accent colour, or each piece in its time's), the
    /// cursors (a click puts A at the point nearest it or at its place, a right click B), the point nearest the
    /// pointer marked and read.
    fn plot(
        ui: &mut egui::Ui,
        cx: &Ctx,
        v: &wireskein_view::xy::XyView,
        set: &wireskein_view::xy::XySet,
        cmds: &mut Vec<Command>,
    ) {
        let pal = cx.u.pal;
        let side = ui
            .available_width()
            .min(ui.available_height() - 24.0)
            .clamp(120.0, 600.0);
        let (resp, painter) = ui.allocate_painter(vec2(side, side), Sense::click());
        let r = resp.rect.shrink(4.0);
        painter.rect_filled(resp.rect, 2.0, pal.lane_alt);
        let at = |(u, w): (f64, f64)| pos2(r.left() + u as f32 * r.width(), r.bottom() - w as f32 * r.height());
        for k in 0..=4 {
            let f = k as f32 / 4.0;
            let stroke = egui::Stroke::new(1.0, pal.grid);
            painter.hline(r.left()..=r.right(), r.top() + f * r.height(), stroke);
            painter.vline(r.left() + f * r.width(), r.top()..=r.bottom(), stroke);
        }
        let pts: Vec<egui::Pos2> = v.unit_points().map(at).collect();
        if pts.len() == 1 {
            painter.circle_filled(pts[0], 1.5, pal.accent);
        } else if set.time_color && pts.len() > 1 {
            // each piece in the colour of its time (the first point's to the last's)
            let last = (pts.len() - 1) as f64;
            for (i, w) in pts.windows(2).enumerate() {
                let [cr, cg, cb] = wireskein_view::xy::time_color(i as f64 / last);
                painter.line_segment(
                    [w[0], w[1]],
                    egui::Stroke::new(1.0, egui::Color32::from_rgb(cr, cg, cb)),
                );
            }
        } else if !pts.is_empty() {
            painter.add(egui::Shape::line(pts, egui::Stroke::new(1.0, pal.accent)));
        }
        // the cursors: a cross of dashed lines over the square each, its name beside it
        for (k, c) in set.cursors.iter().enumerate() {
            let Some([x, y]) = c else { continue };
            let (u, w) = v.unit_of((*x, *y));
            if !((0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&w)) {
                continue;
            }
            let p = at((u, w));
            let color = pal.cursor[k];
            let stroke = egui::Stroke::new(1.0, color);
            painter.extend(egui::Shape::dashed_line(
                &[pos2(r.left(), p.y), pos2(r.right(), p.y)],
                stroke,
                4.0,
                3.0,
            ));
            painter.extend(egui::Shape::dashed_line(
                &[pos2(p.x, r.top()), pos2(p.x, r.bottom())],
                stroke,
                4.0,
                3.0,
            ));
            painter.circle_stroke(p, 3.0, stroke);
            // its name beside it, on the inner side near the square's right edge or top
            let right = p.x > r.right() - 16.0;
            let top = p.y < r.top() + 16.0;
            let align = egui::Align2([
                if right { egui::Align::Max } else { egui::Align::Min },
                if top { egui::Align::Min } else { egui::Align::Max },
            ]);
            painter.text(
                p + vec2(if right { -4.0 } else { 4.0 }, if top { 4.0 } else { -4.0 }),
                align,
                if k == 0 { "A" } else { "B" },
                egui::FontId::proportional(crate::theme::px(11.0)),
                color,
            );
        }
        let pointer = resp.hover_pos().map(|p| {
            let u = ((p.x - r.left()) / r.width()) as f64;
            let w = ((r.bottom() - p.y) / r.height()) as f64;
            (u, w)
        });
        // a click: the cursor at the point nearest it, else where it is (`XyCmd::CursorAt`)
        let shift = ui.input(|i| i.modifiers.shift);
        let (a, b) = (
            resp.clicked() && !shift,
            resp.secondary_clicked() || (resp.clicked() && shift),
        );
        for (which, clicked) in [(0, a), (1, b)] {
            if let (true, Some((u, w))) = (clicked, pointer) {
                cmds.push(Command::Xy(wireskein_view::xy::XyCmd::CursorAt { which, u, w }));
            }
        }
        if let Some((u, w)) = pointer
            && let Some((i, uq)) = v.nearest(u, w, 0.05)
        {
            painter.circle_stroke(at(uq), 3.0, egui::Stroke::new(1.0, pal.warn));
            resp.on_hover_text_at_pointer(v.point_text(v.points[i]));
        }
    }
}
