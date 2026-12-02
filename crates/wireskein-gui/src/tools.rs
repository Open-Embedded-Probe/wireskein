//! The waveform tools' panels (the measurements table, every period with its histogram, the pattern search) and the
//! field of the time span shown in a waveform's bar. Each reads the session (its `measure_view`, `period_view`,
//! `period_rows`, `pattern`) and sends commands; the core works them out (as jobs when long).

use crate::app::Ctx;
use eframe::egui::{self, RichText, Sense, pos2, vec2};
use egui_extras::{Column, TableBuilder};
use std::collections::HashMap;
use wireskein_view::Session;
use wireskein_view::command::{Command, ViewId};
use wireskein_view::pattern::{Cmp, Edge, Level, PatternCmd, WidthCond, WidthOf};
use wireskein_view::stats::{Levels, MeasureCmd, PeriodCmd, Scope, Width};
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
    /// the analog levels as typed
    pub lo: String,
    pub hi: String,
}

fn tr<'k>(cx: &Ctx, k: &'k str) -> &'k str {
    wireskein_view::text::tr(k, cx.s.lang)
}

fn scope_combo(ui: &mut egui::Ui, cx: &Ctx, id: &str, now: Scope) -> Option<Scope> {
    let mut out = None;
    ui.label(tr(cx, "stats.scope"));
    egui::ComboBox::from_id_salt(id)
        .selected_text(tr(cx, now.text_key()))
        .show_ui(ui, |ui| {
            for s in [Scope::View, Scope::Selection, Scope::Whole] {
                if ui.selectable_label(now == s, tr(cx, s.text_key())).clicked() {
                    out = Some(s);
                }
            }
        });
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
    });
    if has_analog {
        levels_row(ui, cx, &mut cmds);
    }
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
    ui.separator();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for (k, l) in v.lines.iter().enumerate() {
            let title = if l.analog {
                format!("{} ~", l.name)
            } else {
                l.name.clone()
            };
            egui::CollapsingHeader::new(RichText::new(title).strong())
                .id_salt(("stats-line", k, &l.name))
                .default_open(true)
                .show(ui, |ui| {
                    egui::Grid::new(("stats-values", k)).num_columns(2).show(ui, |ui| {
                        for (what, val) in &l.values {
                            ui.label(RichText::new(what).color(pal.dim));
                            ui.label(val);
                            ui.end_row();
                        }
                    });
                    if !l.stats.is_empty() {
                        egui::Grid::new(("stats-table", k))
                            .num_columns(6)
                            .striped(true)
                            .show(ui, |ui| {
                                for h in ["", "stats.min", "stats.mean", "stats.max", "stats.sd", "stats.n"] {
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
                                    ui.end_row();
                                }
                            });
                    }
                });
        }
        if v.lines.iter().any(|l| l.analog) {
            ui.label(RichText::new(tr(cx, "stats.analog_hint")).color(pal.dim).small());
        }
    });
    for c in cmds {
        cx.run(c);
    }
}

/// The analog levels: shares of the range (in %) or values, applied with Enter or the button.
fn levels_row(ui: &mut egui::Ui, cx: &mut Ctx, cmds: &mut Vec<Command>) {
    let lv = cx.s.measures.levels;
    let shown = |x: f64| {
        if lv.absolute {
            format!("{x}")
        } else {
            format!("{}", (x * 1000.0).round() / 10.0)
        }
    };
    let t = &mut cx.u.tools;
    if t.lo.is_empty() && t.hi.is_empty() {
        t.lo = shown(lv.lo);
        t.hi = shown(lv.hi);
    }
    let lang = cx.s.lang;
    let tr = |k| wireskein_view::text::tr(k, lang);
    let mut absolute = lv.absolute;
    let mut go = false;
    ui.horizontal_wrapped(|ui| {
        ui.label(tr("stats.levels"));
        let a = ui.add(egui::TextEdit::singleline(&mut t.lo).desired_width(56.0));
        ui.label("–");
        let b = ui.add(egui::TextEdit::singleline(&mut t.hi).desired_width(56.0));
        go |= (a.lost_focus() || b.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.selectable_label(!absolute, tr("stats.levels_share")).clicked() && absolute {
            absolute = false;
            go = true;
        }
        if ui.selectable_label(absolute, tr("stats.levels_abs")).clicked() && !absolute {
            absolute = true;
            go = true;
        }
        go |= ui.small_button(tr("stats.set")).clicked();
    });
    if go {
        let num = |s: &str| s.trim().parse::<f64>().ok();
        if let (Some(lo), Some(hi)) = (num(&t.lo), num(&t.hi)) {
            let (lo, hi) = if absolute { (lo, hi) } else { (lo / 100.0, hi / 100.0) };
            if absolute != lv.absolute && lo == lv.lo && hi == lv.hi {
                // the mode switched with the text as it was: the defaults of the other mode
                t.lo.clear();
                t.hi.clear();
            }
            cmds.push(Command::Measure(MeasureCmd::Levels(Levels { lo, hi, absolute })));
        }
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
        egui::ComboBox::from_id_salt("periods-line")
            .selected_text(p.line.clone().unwrap_or("–".into()))
            .show_ui(ui, |ui| {
                for n in &lines {
                    if ui.selectable_label(p.line.as_ref() == Some(n), n).clicked() {
                        cmds.push(Command::Periods(PeriodCmd::Line(Some(n.clone()))));
                    }
                }
            });
        if let Some(s) = scope_combo(ui, cx, "periods-scope", p.scope) {
            cmds.push(Command::Periods(PeriodCmd::Scope(s)));
        }
        ui.label(tr(cx, "periods.bins"));
        let mut bins = p.bins;
        if ui.add(egui::DragValue::new(&mut bins).range(4..=1024)).changed() {
            cmds.push(Command::Periods(PeriodCmd::Bins(bins)));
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
        ui.label(RichText::new(tr(cx, "periods.truncated")).color(pal.warn).small());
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
    histogram(ui, cx, &v);
    ui.label(RichText::new(tr(cx, "periods.hint")).color(pal.dim).small());
    ui.separator();
    rows(ui, cx, v.rows, &mut cmds);
    for c in cmds {
        cx.run(c);
    }
}

/// The histogram's bars (outliers in the error colour), with what lies past its range at either end.
fn histogram(ui: &mut egui::Ui, cx: &Ctx, v: &wireskein_view::stats::PeriodView) {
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
    for b in &v.bars {
        bar(k, b.count, b.outlier);
        k += 1;
    }
    if v.above > 0 {
        bar(k, v.above, true);
    }
    let font = egui::FontId::proportional(10.0);
    painter.text(
        pos2(r.left() + 2.0, r.bottom() - 2.0),
        egui::Align2::LEFT_BOTTOM,
        &v.lo,
        font.clone(),
        pal.dim,
    );
    painter.text(
        pos2(r.right() - 2.0, r.bottom() - 2.0),
        egui::Align2::RIGHT_BOTTOM,
        &v.hi,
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
    egui::ScrollArea::vertical()
        .id_salt("pattern-lines")
        .max_height(ui.available_height() * 0.55)
        .show(ui, |ui| {
            egui::Grid::new("pattern-grid")
                .num_columns(3)
                .striped(true)
                .show(ui, |ui| {
                    ui.strong(tr(cx, "periods.line"));
                    ui.strong(tr(cx, "pattern.level"));
                    ui.strong(tr(cx, "pattern.edge"));
                    ui.end_row();
                    for n in &lines {
                        let t = ps.pattern.term(n);
                        let (level, edge) = t.map(|t| (t.level, t.edge)).unwrap_or_default();
                        ui.label(n);
                        ui.horizontal(|ui| {
                            for (l, s) in [(Level::X, "X"), (Level::Low, "0"), (Level::High, "1")] {
                                if ui.selectable_label(level == l, s).clicked() {
                                    cmds.push(Command::Pattern(PatternCmd::Term {
                                        line: n.clone(),
                                        level: l,
                                        edge,
                                    }));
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
                                    cmds.push(Command::Pattern(PatternCmd::Term {
                                        line: n.clone(),
                                        level,
                                        edge: e,
                                    }));
                                }
                            }
                        });
                        ui.end_row();
                    }
                });
        });
    width_row(ui, cx, &lines, &mut cmds);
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
    });
    if clear {
        cx.u.tools.width_a.clear();
        cx.u.tools.width_b.clear();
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
    let t = |k| wireskein_view::text::tr(k, lang);
    let secs = |x: f64| wireskein_view::time::fmt_time(x).replace(' ', "");
    let tools = &mut cx.u.tools;
    if let Some(w) = &w {
        if tools.width_a.is_empty() {
            tools.width_a = secs(w.a);
        }
        if tools.width_b.is_empty() && w.cmp == Cmp::Between {
            tools.width_b = secs(w.b);
        }
    }
    let mut next = w.clone();
    ui.horizontal_wrapped(|ui| {
        ui.label(t("pattern.width"));
        let of_name = |o: &Option<WidthCond>| match o.as_ref().map(|w| &w.of) {
            None => t("pattern.width_none").to_string(),
            Some(WidthOf::Gap) => t("pattern.gap").to_string(),
            Some(WidthOf::Pulse(n)) => format!("{} {n}", t("pattern.pulse_of")),
        };
        egui::ComboBox::from_id_salt("pattern-width-of")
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
                for n in lines {
                    let of = WidthOf::Pulse(n.clone());
                    let on = next.as_ref().is_some_and(|w| w.of == of);
                    if ui
                        .selectable_label(on, format!("{} {n}", t("pattern.pulse_of")))
                        .clicked()
                    {
                        next = Some(WidthCond { of, ..base.clone() });
                    }
                }
                let on = next.as_ref().is_some_and(|w| w.of == WidthOf::Gap);
                if ui.selectable_label(on, t("pattern.gap")).clicked() {
                    next = Some(WidthCond {
                        of: WidthOf::Gap,
                        ..base.clone()
                    });
                }
            });
        if let Some(wc) = next.as_mut() {
            for (c, k) in [
                (Cmp::Gt, "pattern.gt"),
                (Cmp::Lt, "pattern.lt"),
                (Cmp::Between, "pattern.between"),
            ] {
                if ui.selectable_label(wc.cmp == c, t(k)).clicked() {
                    wc.cmp = c;
                }
            }
            let a = ui.add(
                egui::TextEdit::singleline(&mut tools.width_a)
                    .desired_width(70.0)
                    .hint_text("1us"),
            );
            let mut done = a.lost_focus();
            if wc.cmp == Cmp::Between {
                ui.label("–");
                let b = ui.add(
                    egui::TextEdit::singleline(&mut tools.width_b)
                        .desired_width(70.0)
                        .hint_text("2us"),
                );
                done |= b.lost_focus();
            }
            if done || a.changed() {
                if let Some(x) = parse_secs(&tools.width_a, false) {
                    wc.a = x;
                }
                if let Some(x) = parse_secs(&tools.width_b, false) {
                    wc.b = x;
                }
            }
        }
    });
    if next != w {
        cmds.push(Command::Pattern(PatternCmd::Width(next)));
    }
}
