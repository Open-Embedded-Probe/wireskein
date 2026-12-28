//! The analysis steered and carried out of the app: what the user says of a claim ("not this", "it is…", "one
//! bus", and its terminal) from the buses panel, a list's rows and the waveform's band; the hints as chips that
//! can be removed; a terminal panel of the text read on a bus; the analysis settings (the definitions directories)
//! and its export (the document as JSON, the annotation rows into the file). All of it is the core's
//! (`wireskein_view::hints`, `terminal`, `analysis_export`); this draws it and sends commands.

use crate::app::{Ctx, Tab};
use eframe::egui::{self, RichText};

use wireskein_view::command::Command;
use wireskein_view::hints::Hint;
use wireskein_view::terminal::{TermId, TermSource};

fn tr<'k>(cx: &Ctx, k: &'k str) -> &'k str {
    wireskein_view::text::tr(k, cx.s.lang)
}

/// What a user says of a claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimAct {
    /// not this reading
    Not,
    /// it is… (the form of a decode by hand, filled with the claim, sent as a hint)
    Is,
    /// its lines are one bus
    OneBus,
    /// a terminal of its characters
    Terminal,
}

const ACTS: [(ClaimAct, &str, &str); 4] = [
    (ClaimAct::Not, "ui.not_this", "ui.not_this_tip"),
    (ClaimAct::Is, "ui.hint_is", "ui.hint_is_tip"),
    (ClaimAct::OneBus, "ui.one_bus", "ui.one_bus_tip"),
    (ClaimAct::Terminal, "ui.terminal", "panel.terminal"),
];

/// The claim's acts as small buttons in a row (the buses panel); the one clicked.
pub fn claim_buttons(ui: &mut egui::Ui, lang: wireskein_view::Lang) -> Option<ClaimAct> {
    let t = |k| wireskein_view::text::tr(k, lang);
    let mut got = None;
    for (a, k, tip) in ACTS {
        if ui.small_button(t(k)).on_hover_text(t(tip)).clicked() {
            got = Some(a);
        }
    }
    got
}

/// The claim's acts as a menu's buttons (a list row's, the waveform band's), under the claim's title; the one
/// clicked (the menu closed).
pub fn claim_menu(ui: &mut egui::Ui, lang: wireskein_view::Lang, title: &str) -> Option<ClaimAct> {
    let t = |k| wireskein_view::text::tr(k, lang);
    ui.label(RichText::new(title).strong());
    let mut got = None;
    for (a, k, tip) in ACTS {
        if ui.button(t(k)).on_hover_text(t(tip)).clicked() {
            got = Some(a);
            ui.close();
        }
    }
    ui.separator();
    got
}

/// An act on claim `i` of the analysis done: a hint sent (the part read again), the form filled, a terminal added.
pub fn act(cx: &mut Ctx, i: usize, a: ClaimAct) {
    let Some(c) = cx.s.analysis().and_then(|an| an.claims.get(i)) else {
        return;
    };
    match a {
        ClaimAct::Not => {
            let h = Hint::not_claim(c);
            cx.run(Command::AddHint(h));
        }
        ClaimAct::OneBus => {
            let h = Hint::group_of_claim(c);
            cx.run(Command::AddHint(h));
        }
        ClaimAct::Is => {
            fill_form(cx, i);
            cx.t.tabs_wanted.push(Tab::Decode);
        }
        ClaimAct::Terminal => {
            let src = TermSource::Claim(i);
            if cx.s.terminal_sources().iter().any(|(s, _)| *s == src) {
                add_terminal(cx, Some(src));
            } else {
                let m = tr(cx, "term.none").to_string();
                cx.u.message(m, true);
            }
        }
    }
}

/// A terminal added (showing `source`) and its panel brought forward.
pub fn add_terminal(cx: &mut Ctx, source: Option<TermSource>) {
    if cx.run(Command::AddTerminal { source })
        && let Some(t) = cx.s.terminals.last()
    {
        cx.t.tabs_wanted.push(Tab::Terminal(t.id.0));
    }
}

/// The form of a decode by hand filled with a claim as it was read: its protocol, its lines by role (in the role
/// set they fit), its baud rate when it has one; the user changes what is wrong and sends it as a hint.
fn fill_form(cx: &mut Ctx, i: usize) {
    let Some(c) = cx.s.analysis().and_then(|an| an.claims.get(i)) else {
        return;
    };
    let bus = Hint::is_claim(c);
    let f = &mut cx.t.decode;
    f.protocol = bus.protocol.clone();
    f.pins = bus.pins.clone();
    f.settings.clear();
    if let Some(b) = c.params.get("baud").and_then(|b| b.as_f64()) {
        f.settings.push(("baud".into(), format!("{}", b.round() as i64)));
    }
    f.set = wireskein_view::protocols::protocol(&bus.protocol)
        .and_then(|p| {
            p.role_sets
                .iter()
                .position(|set| bus.pins.iter().all(|(r, _)| set.iter().any(|x| x.name == *r)))
        })
        .unwrap_or(0);
}

/// The hints in use as chips (each removed with its ×), and what they wait for.
pub fn hint_chips(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    let lang = cx.s.lang;
    let mut cmds = vec![];
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(tr(cx, "ui.hints")).strong());
        if cx.s.hints.is_empty() {
            ui.label(RichText::new(tr(cx, "ui.hints_none")).color(pal.dim).small());
        }
        for (i, h) in cx.s.hints.iter().enumerate() {
            let chip = egui::Button::new(RichText::new(format!("{}  ×", h.label(lang))).small())
                .corner_radius(8.0)
                .stroke(egui::Stroke::new(1.0, pal.accent));
            if ui.add(chip).on_hover_text(tr(cx, "ui.cancel")).clicked() {
                cmds.push(Command::RemoveHint(i));
            }
        }
        if cx.s.hints.len() > 1 && ui.small_button(tr(cx, "ui.clear_hints")).clicked() {
            cmds.push(Command::ClearHints);
        }
        // the hints given (else the buses found) into the capture's "What to measure" (docs/tutorial.md §7)
        if ui.small_button(tr(cx, "ui.use_for_capture")).clicked() {
            cmds.push(Command::UseForCapture);
        }
    });
    if !cx.s.hints.is_empty() && !cx.s.manual.is_empty() {
        ui.label(RichText::new(tr(cx, "ui.hints_waiting")).color(pal.alert).small());
    }
    for c in cmds {
        cx.run(c);
    }
}

/// What a terminal panel keeps while it is typed: its filter.
#[derive(Default)]
pub struct TermUi {
    filter: String,
}

/// A terminal: its source, filter, following, text or hex, copy; its lines with their times, a click shows one on
/// the waveform. One that is a results list's text view (`TerminalModel::of_list`) shows the list's bus: it has no
/// choice of a source.
pub fn terminal(ui: &mut egui::Ui, cx: &mut Ctx, id: u32) {
    let pal = cx.u.pal;
    let term = TermId(id);
    let Some(model) = cx.s.terminal(term).cloned() else {
        ui.label(tr(cx, "term.none"));
        return;
    };
    if cx.s.analysis().is_none() {
        let k = if cx.s.busy() {
            "msg.analysing"
        } else {
            "msg.no_analysis"
        };
        ui.label(tr(cx, k));
        return;
    }
    let sources = cx.s.terminal_sources();
    if sources.is_empty() {
        ui.label(RichText::new(tr(cx, "term.none")).color(pal.dim));
        return;
    }
    let mut st = cx.t.terms.remove(&id).unwrap_or_else(|| TermUi {
        filter: model.filter.clone(),
    });
    let mut cmds = vec![];
    let shown = cx.s.analysis().and_then(|a| model.source_in(a));
    ui.horizontal_wrapped(|ui| {
        let title = sources
            .iter()
            .find(|(s, _)| Some(*s) == shown)
            .map(|(_, t)| t.clone())
            .unwrap_or_default();
        if model.of_list.is_none() {
            egui::ComboBox::from_id_salt(("term-src", id))
                .selected_text(title)
                .show_ui(ui, |ui| {
                    for (s, t) in &sources {
                        if ui.selectable_label(Some(*s) == shown, t).clicked() {
                            cmds.push(Command::TerminalShow { term, source: Some(*s) });
                        }
                    }
                });
        }
        let r = ui.add(
            egui::TextEdit::singleline(&mut st.filter)
                .hint_text(tr(cx, "ui.filter"))
                .desired_width(140.0),
        );
        // the filter goes when it is committed (Enter), so a word in conversion (IME) is not used half-made
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            cmds.push(Command::TerminalFilter {
                term,
                query: st.filter.clone(),
            });
        }
        let mut follow = model.follow;
        if ui
            .checkbox(&mut follow, tr(cx, "ui.linked"))
            .on_hover_text(tr(cx, "msg.follow"))
            .changed()
        {
            cmds.push(Command::TerminalFollow { term, on: follow });
        }
        let modes = [
            (None, "term.auto"),
            (Some(false), "term.text"),
            (Some(true), "term.hex"),
        ];
        let cur = modes
            .iter()
            .find(|m| m.0 == model.hex)
            .map(|m| m.1)
            .unwrap_or("term.auto");
        egui::ComboBox::from_id_salt(("term-mode", id))
            .selected_text(tr(cx, cur))
            .show_ui(ui, |ui| {
                for (m, k) in modes {
                    if ui.selectable_label(model.hex == m, tr(cx, k)).clicked() {
                        cmds.push(Command::TerminalHex { term, hex: m });
                    }
                }
            });
        // copied as text, or its lines written out (as filtered) as CSV / JSON: one menu, the bar no wider
        let mut copy = false;
        ui.menu_button(tr(cx, "term.copy"), |ui| {
            copy = ui.button(tr(cx, "term.copy")).clicked();
            for (k, format) in [
                ("export.csv", wireskein_view::command::TableFormat::Csv),
                ("export.json", wireskein_view::command::TableFormat::Json),
            ] {
                if ui.button(format!("{} {}", tr(cx, "export.table"), tr(cx, k))).clicked() {
                    cmds.push(Command::ExportTool {
                        table: wireskein_view::tables::ToolTable::Terminal(term),
                        format,
                    });
                    ui.close();
                }
            }
            if copy {
                ui.close();
            }
        });
        if copy {
            let text = cx.s.terminal_text(term);
            ui.ctx().copy_text(text);
            let m = tr(cx, "term.copied").to_string();
            cx.u.message(m, false);
        }
        let n = cx.s.terminal_len(term);
        ui.label(
            RichText::new(format!("{n} {}", tr(cx, "term.lines")))
                .color(pal.dim)
                .small(),
        );
        // its lines written out (as filtered)
        if ui
            .small_button(tr(cx, "export.csv"))
            .on_hover_text(tr(cx, "export.table"))
            .clicked()
        {
            cmds.push(Command::ExportTool {
                table: wireskein_view::tables::ToolTable::Terminal(term),
                format: wireskein_view::command::TableFormat::Csv,
            });
        }
    });
    ui.separator();
    let n = cx.s.terminal_len(term);
    let row_h = ui.text_style_height(&egui::TextStyle::Monospace) + 4.0;
    let mut area = egui::ScrollArea::vertical()
        .id_salt(("term", id))
        .auto_shrink([false, false]);
    if let Some(r) = cx.s.take_terminal_scroll(term) {
        let h = ui.available_height();
        area = area.vertical_scroll_offset((r as f32 * row_h - h / 2.0).max(0.0));
    }
    let pair = matches!(shown, Some(TermSource::Relation(_)));
    let mut clicked = None;
    area.show_rows(ui, row_h, n, |ui, range| {
        for r in cx.s.terminal_rows(term, range.start, range.len()) {
            let row = ui.horizontal(|ui| {
                ui.label(RichText::new(&r.time).monospace().color(pal.dim));
                if pair {
                    let (m, col) = if r.side == 0 {
                        ("›", pal.accent)
                    } else {
                        ("‹", pal.pass)
                    };
                    ui.label(RichText::new(m).monospace().color(col));
                }
                let mut text = RichText::new(&r.text).monospace();
                if r.error {
                    text = text.color(pal.fail);
                } else if !r.complete {
                    text = text.color(pal.alert);
                }
                if r.selected {
                    text = text.background_color(pal.accent.gamma_multiply(0.25));
                }
                ui.add(egui::Label::new(text).selectable(false).sense(egui::Sense::click()))
                    .clicked()
            });
            if row.inner || row.response.interact(egui::Sense::click()).clicked() {
                clicked = Some(r.row);
            }
        }
    });
    if let Some(row) = clicked {
        cmds.push(Command::ShowTerminalLine { term, row });
    }
    cx.t.terms.insert(id, st);
    for c in cmds {
        cx.run(c);
    }
}

/// The marker segments (§18.151, `Session::marker_choices`): the marker stream's line and dialect (each found, or
/// chosen: `SetMarkerStream`), the stream found, its segments each with Analyze (`AnalyzeSegment`, then the segment
/// shown), all of the part again, and the segments written out (`ExportSegments`).
fn marker_segments(ui: &mut egui::Ui, cx: &mut Ctx) {
    use wireskein_view::drafts::MarkerStream;
    let pal = cx.u.pal;
    let m = cx.s.marker_choices();
    ui.label(RichText::new(tr(cx, "ui.marker_segments")).strong());
    ui.label(RichText::new(tr(cx, "ui.marker_segments_hint")).color(pal.dim).small());
    let mut cmds: Vec<Command> = vec![];
    let found_t = tr(cx, "ui.marker_found").to_string();
    ui.horizontal_wrapped(|ui| {
        for (key, salt, cur, opts) in [
            ("ui.marker_line", "marker-line", &m.stream.pin, &m.lines),
            ("ui.marker_dialect", "marker-dialect", &m.stream.dialect, &m.dialects),
        ] {
            ui.label(format!("{}:", tr(cx, key)));
            let mut pick: Option<Option<String>> = None;
            let cb = egui::ComboBox::from_id_salt(salt)
                .selected_text(cur.clone().unwrap_or_else(|| found_t.clone()))
                .show_ui(ui, |ui| {
                    if ui.selectable_label(cur.is_none(), &found_t).clicked() {
                        pick = Some(None);
                    }
                    for o in opts {
                        if ui.selectable_label(cur.as_ref() == Some(o), o).clicked() {
                            pick = Some(Some(o.clone()));
                        }
                    }
                });
            crate::panels::read_as(ui, &cb.response, tr(cx, key));
            if let Some(v) = pick {
                let mut st: MarkerStream = m.stream.clone();
                if salt == "marker-line" {
                    st.pin = v;
                } else {
                    st.dialect = v;
                }
                cmds.push(Command::SetMarkerStream(Some(st)));
            }
        }
    });
    let ax = cx.s.axis();
    let has = cx.s.doc.is_some();
    match &m.found {
        Some(f) => {
            ui.label(format!(
                "{} · {} · {} {}",
                f.bus,
                f.dialect,
                f.segments,
                tr(cx, "ui.segments")
            ));
        }
        None if has => {
            ui.label(RichText::new(tr(cx, "ui.marker_none")).color(pal.dim));
        }
        None => {}
    }
    if let Some(g) = &m.segment {
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("{}:", tr(cx, "ui.segment_in_view")));
            ui.strong(format!(
                "{} ({} – {})",
                g.path,
                ax.label(g.s as f64),
                ax.label(g.e as f64)
            ));
        });
    }
    if let Some(f) = &m.found
        && !f.list.is_empty()
    {
        egui::ScrollArea::vertical()
            .id_salt("marker-segments")
            .max_height(160.0)
            .show(ui, |ui| {
                for r in &f.list {
                    ui.horizontal(|ui| {
                        ui.add_space(12.0 * r.depth.saturating_sub(1) as f32);
                        let mut t = RichText::new(&r.path).monospace();
                        if r.problems > 0 {
                            t = t.color(pal.alert);
                        }
                        if m.asked.as_deref() == Some(r.path.as_str()) {
                            t = t.strong();
                        }
                        ui.label(t);
                        ui.label(
                            RichText::new(format!("{} – {}", ax.label(r.s as f64), ax.label(r.e as f64)))
                                .color(pal.dim)
                                .small(),
                        );
                        let b = ui.small_button(tr(cx, "ui.segment_analyze"));
                        crate::panels::read_as(ui, &b, format!("{} {}", tr(cx, "ui.segment_analyze"), r.path));
                        if b.clicked() {
                            cmds.push(Command::AnalyzeSegment(Some(r.path.clone())));
                            let w = ((r.e - r.s).max(1)) as f64;
                            cmds.push(Command::ShowRange {
                                t0: r.s as f64 - w * 0.05,
                                t1: r.e as f64 + w * 0.05,
                            });
                        }
                    });
                }
            });
    }
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(m.asked.is_some(), egui::Button::new(tr(cx, "ui.segment_whole")))
            .clicked()
        {
            cmds.push(Command::AnalyzeSegment(None));
        }
        if ui
            .add_enabled(m.found.is_some(), egui::Button::new(tr(cx, "ui.segments_export")))
            .clicked()
        {
            cmds.push(Command::ExportSegments);
        }
    });
    for c in cmds {
        cx.run(c);
    }
}

/// The definitions written here (`wireskein_view::drafts`): each one's place and what it did on the recording
/// (else why it is not read), Edit and ×; a place and a text from a template, Apply (refused: the fields kept, why
/// under them), and the lot written into a directory.
pub fn drafts(ui: &mut egui::Ui, cx: &mut Ctx) {
    use wireskein_view::drafts::TEMPLATES;
    let pal = cx.u.pal;
    ui.label(RichText::new(tr(cx, "ui.drafts")).strong());
    ui.label(RichText::new(tr(cx, "ui.drafts_hint")).color(pal.dim).small());
    let rows = cx.s.draft_rows();
    let mut remove = None;
    let mut edit = None;
    for (i, r) in rows.iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("×").on_hover_text(tr(cx, "ui.cancel")).clicked() {
                remove = Some(r.path.clone());
            }
            ui.label(RichText::new(&r.path).monospace());
            if ui.small_button(tr(cx, "ui.draft_edit")).clicked() {
                edit = Some(i);
            }
        });
        row_lines(ui, cx, r);
    }
    if let Some(p) = remove {
        cx.run(Command::RemoveDraft(p));
    }
    if let Some(d) = edit.and_then(|i| cx.s.drafts.get(i)) {
        cx.u.settings.draft_path = d.path.clone();
        cx.u.settings.draft_text = d.text.clone();
        cx.u.settings.draft_error = None;
    }
    ui.horizontal_wrapped(|ui| {
        ui.label(format!("{}:", tr(cx, "ui.draft_template")));
        for (key, path, text) in TEMPLATES {
            if ui.button(tr(cx, key)).clicked() {
                cx.u.settings.draft_path = path.to_string();
                cx.u.settings.draft_text = text.to_string();
                cx.u.settings.draft_error = None;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label(format!("{}:", tr(cx, "ui.draft_path")));
        let r = ui.add(egui::TextEdit::singleline(&mut cx.u.settings.draft_path).desired_width(260.0));
        crate::panels::read_as(ui, &r, tr(cx, "ui.draft_path"));
    });
    draft_editor(ui, cx);
    if let Some(e) = &cx.u.settings.draft_error {
        ui.colored_label(pal.fail, e);
    }
    ui.horizontal_wrapped(|ui| {
        let ok = !cx.u.settings.draft_path.trim().is_empty() && !cx.u.settings.draft_text.trim().is_empty();
        if ui
            .add_enabled(ok, egui::Button::new(tr(cx, "ui.draft_apply")))
            .clicked()
        {
            let c = Command::PutDraft {
                path: cx.u.settings.draft_path.trim().to_string(),
                text: cx.u.settings.draft_text.clone(),
            };
            match cx.s.apply(c) {
                Ok(_) => cx.u.settings.draft_error = None,
                Err(e) => cx.u.settings.draft_error = Some(e),
            }
        }
        if cx.u.dialogs
            && ui
                .add_enabled(!cx.s.drafts.is_empty(), egui::Button::new(tr(cx, "ui.draft_write")))
                .clicked()
            && let Some(p) = rfd::FileDialog::new().pick_folder()
        {
            cx.run(Command::WriteDrafts(p.to_string_lossy().to_string()));
        }
    });
}

/// A piece of a definition's text's colour (`draft_text::tokens`; the web app's `.tk-*` the same).
fn token_colour(pal: &crate::theme::Pal, k: wireskein_view::draft_text::TokenKind) -> egui::Color32 {
    use wireskein_view::draft_text::TokenKind as K;
    match k {
        K::Comment => pal.dim,
        K::Header => pal.accent,
        K::Key => pal.cursor[1],
        K::String => pal.pass,
        K::Number => pal.warn,
        K::Bool => pal.cursor[0],
        K::Punct => pal.text,
        K::Error => pal.fail,
    }
}

/// The text of a definition coloured as TOML (`draft_text::tokens`), monospace.
fn draft_job(text: &str, pal: &crate::theme::Pal, font: egui::FontId, wrap: f32) -> egui::text::LayoutJob {
    use egui::text::{LayoutJob, TextFormat};
    let mut job = LayoutJob::default();
    let plain = TextFormat::simple(font.clone(), pal.text);
    let mut at = 0;
    for t in wireskein_view::draft_text::tokens(text) {
        if t.start > at {
            job.append(&text[at..t.start], 0.0, plain.clone());
        }
        let mut f = TextFormat::simple(font.clone(), token_colour(pal, t.kind));
        if t.kind == wireskein_view::draft_text::TokenKind::Error {
            f.underline = egui::Stroke::new(1.0, pal.fail);
        }
        job.append(&text[t.start..t.end], 0.0, f);
        at = t.end;
    }
    if at < text.len() {
        job.append(&text[at..], 0.0, plain);
    }
    job.wrap.max_width = wrap;
    job
}

/// The definition's text: coloured as TOML, and what may be written at the cursor under it (`draft_text::completions`:
/// keys, values, sections by its place), one chosen by a click, or with the keys (`draft_text::Pick`: Ctrl+Space
/// opens the list with the first picked or puts the only one in, up and down pick, Enter puts it in, Esc closes) (the
/// text from where the word starts to the cursor replaced, the cursor after it).
fn draft_editor(ui: &mut egui::Ui, cx: &mut Ctx) {
    use wireskein_view::draft_text::{PickKey, Picked};
    let pal = cx.u.pal;
    let id = ui.make_persistent_id("draft_text");
    // the completions at the cursor as listed last, the keys the pick takes from them before the field sees them
    let comp_at = |cx: &Ctx| {
        let cur = cx.u.settings.draft_cursor?;
        let text = &cx.u.settings.draft_text;
        let byte = text.char_indices().nth(cur).map_or(text.len(), |(i, _)| i);
        Some((
            byte,
            wireskein_view::draft_text::completions(&cx.u.settings.draft_path, text, byte),
        ))
    };
    let mut chosen = None;
    if ui.memory(|m| m.has_focus(id))
        && let Some((byte, comp)) = comp_at(cx)
    {
        let n = comp.items.len().min(SHOWN_COMPLETIONS);
        let keys = [
            (egui::Modifiers::COMMAND, egui::Key::Space, PickKey::Open),
            (egui::Modifiers::NONE, egui::Key::ArrowUp, PickKey::Up),
            (egui::Modifiers::NONE, egui::Key::ArrowDown, PickKey::Down),
            (egui::Modifiers::NONE, egui::Key::Enter, PickKey::Enter),
            (egui::Modifiers::NONE, egui::Key::Escape, PickKey::Escape),
        ];
        cx.u.settings.draft_pick.fit(n);
        for (m, key, k) in keys {
            // a key only the pick takes now (Ctrl+Space always; the others while it is open)
            let ours = k == PickKey::Open || cx.u.settings.draft_pick.open;
            if ours && ui.input_mut(|i| i.consume_key(m, key)) {
                if let Picked::Insert(at) = cx.u.settings.draft_pick.key(k, n) {
                    chosen = Some((byte, comp.clone(), at));
                }
                break;
            }
        }
    }
    if let Some((byte, comp, k)) = chosen.take() {
        insert_completion(ui, cx, id, byte, &comp, k);
    }
    let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap: f32| {
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        ui.fonts_mut(|f| f.layout_job(draft_job(buf.as_str(), &pal, font, wrap)))
    };
    let edit = egui::TextEdit::multiline(&mut cx.u.settings.draft_text)
        .id(id)
        .code_editor()
        .desired_rows(10)
        .desired_width(f32::INFINITY);
    // while the list is open Esc is the list's (closes it): the field keeps the focus egui would otherwise drop
    let mut filter = edit.get_event_filter();
    filter.escape = cx.u.settings.draft_pick.open;
    let out = edit.event_filter(filter).layouter(&mut layouter).show(ui);
    crate::panels::read_as(ui, &out.response.response, tr(cx, "ui.draft_text"));
    if let Some(r) = out.cursor_range {
        cx.u.settings.draft_cursor = Some(r.primary.index.0);
    }
    let Some((byte, comp)) = comp_at(cx) else {
        return;
    };
    let pick = &mut cx.u.settings.draft_pick;
    pick.fit(comp.items.len().min(SHOWN_COMPLETIONS));
    if !out.response.response.has_focus() {
        *pick = Default::default();
    }
    let pick = *pick;
    if !comp.items.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new(format!("{}:", tr(cx, "ui.draft_complete")))
                    .color(pal.dim)
                    .small(),
            );
            for (k, c) in comp.items.iter().take(SHOWN_COMPLETIONS).enumerate() {
                let picked = pick.open && pick.at == k;
                let b = egui::Button::new(RichText::new(&c.label).monospace().small()).selected(picked);
                let r = ui.add(b).on_hover_text(&c.detail);
                if r.clicked() {
                    chosen = Some((byte, comp.clone(), k));
                }
            }
        });
    }
    if let Some((byte, comp, k)) = chosen {
        cx.u.settings.draft_pick = Default::default();
        insert_completion(ui, cx, id, byte, &comp, k);
    }
}

/// The completions listed under the field (and picked from with the keys).
const SHOWN_COMPLETIONS: usize = 16;

/// Completion k put in the definition's text in place of what is written from where its word starts to the cursor
/// (byte), the cursor after it, the field's focus kept.
fn insert_completion(
    ui: &mut egui::Ui,
    cx: &mut Ctx,
    id: egui::Id,
    byte: usize,
    comp: &wireskein_view::draft_text::Completions,
    k: usize,
) {
    let Some(c) = comp.items.get(k) else {
        return;
    };
    let text = &mut cx.u.settings.draft_text;
    let byte = byte.min(text.len());
    let from = comp.from.min(byte);
    text.replace_range(from..byte, &c.insert);
    let at = text[..from + c.insert.len()].chars().count();
    cx.u.settings.draft_cursor = Some(at);
    let mut st = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
    st.cursor
        .set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(at))));
    st.store(ui.ctx(), id);
    ui.ctx().memory_mut(|m| m.request_focus(id));
}

/// What the analysis settings keep while typed: a directory to add.
#[derive(Default)]
pub struct SettingsUi {
    pub dir: String,
    /// the definition written here being edited: its place and text
    pub draft_path: String,
    pub draft_text: String,
    /// where the cursor was in the text last (chars; None: not in it yet), for what may be written there
    pub draft_cursor: Option<usize>,
    /// why the last one applied was refused (shown under it; the fields kept)
    pub draft_error: Option<String>,
    /// the completions picked from with the keys (`draft_text::Pick`)
    pub draft_pick: wireskein_view::draft_text::Pick,
}

/// A draft's or a directory's table's lines (what it is, what it did on each bus, or why not), coloured.
fn row_lines(ui: &mut egui::Ui, cx: &Ctx, r: &wireskein_view::drafts::DraftRow) {
    use wireskein_view::drafts::Tone;
    let pal = cx.u.pal;
    for (tone, t) in r.lines(cx.s.lang) {
        let c = match tone {
            Tone::Pass => pal.pass,
            Tone::Dim => pal.dim,
            Tone::Warn => pal.warn,
            Tone::Fail => pal.fail,
        };
        ui.label(RichText::new(t).color(c).small());
    }
}

/// The definitions directories (their device packs, protocol tables and marker dialects read, each table and dialect
/// with what it did): a page of the settings.
pub fn definitions(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    let mut dirs: Vec<String> = cx.s.definitions.iter().map(|d| d.dir.clone()).collect();
    let mut changed = false;
    ui.label(RichText::new(tr(cx, "ui.definitions")).strong());
    ui.label(RichText::new(tr(cx, "ui.definitions_hint")).color(pal.dim).small());
    let mut remove = None;
    let tables = cx.s.definition_rows();
    for (i, d) in cx.s.definitions.iter().enumerate() {
        ui.horizontal_wrapped(|ui| {
            if ui.small_button("×").on_hover_text(tr(cx, "ui.cancel")).clicked() {
                remove = Some(i);
            }
            ui.label(RichText::new(&d.dir).monospace());
            match (&d.error, &d.devices) {
                (Some(e), _) => {
                    ui.colored_label(pal.fail, e);
                }
                (None, Some(_)) => {
                    ui.colored_label(pal.pass, tr(cx, "ui.devices_read"));
                }
                (None, None) => {
                    ui.label(RichText::new(tr(cx, "ui.no_devices")).color(pal.dim));
                }
            }
        });
        for r in tables.get(i).into_iter().flatten() {
            ui.label(RichText::new(&r.path).monospace().small());
            row_lines(ui, cx, r);
        }
    }
    if let Some(i) = remove {
        dirs.remove(i);
        changed = true;
    }
    ui.horizontal(|ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut cx.u.settings.dir).desired_width(260.0));
        crate::panels::read_as(ui, &r, tr(cx, "ui.definitions"));
        if cx.u.dialogs
            && ui.button("…").clicked()
            && let Some(p) = rfd::FileDialog::new().pick_folder()
        {
            cx.u.settings.dir = p.to_string_lossy().to_string();
        }
        let d = cx.u.settings.dir.trim().to_string();
        if ui
            .add_enabled(!d.is_empty(), egui::Button::new(tr(cx, "ui.definitions_add")))
            .clicked()
        {
            dirs.push(d);
            cx.u.settings.dir.clear();
            changed = true;
        }
    });
    if changed {
        cx.run(Command::SetDefinitions(dirs));
    }
}

/// What is analyzed: all of the part, a range of it (the selection's) or a segment of a marker stream; and the
/// analysis carried out (the document, the annotation rows in the file).
pub fn analyzed(ui: &mut egui::Ui, cx: &mut Ctx) {
    let has = cx.s.doc.is_some();
    // what is analyzed: all of the part, or a range of it (the selection's)
    let range = cx.s.doc.as_ref().and_then(|d| d.analysis_range);
    let ax = cx.s.axis();
    ui.horizontal_wrapped(|ui| {
        ui.label(format!("{}:", tr(cx, "ui.analysis_range")));
        match range {
            Some((a, b)) => ui.strong(format!(
                "{} – {} ({})",
                ax.label(a as f64),
                ax.label(b as f64),
                ax.duration((b - a) as f64)
            )),
            None => ui.label(tr(cx, "ui.analysis_whole")),
        };
        if ui
            .add_enabled(
                has && cx.s.selection.is_some(),
                egui::Button::new(cmd_label(cx, "analysis.range")),
            )
            .clicked()
        {
            cx.run(Command::AnalyzeRange { range: cx.s.selection });
        }
        if ui
            .add_enabled(range.is_some(), egui::Button::new(cmd_label(cx, "analysis.whole")))
            .clicked()
        {
            cx.run(Command::AnalyzeRange { range: None });
        }
    });
    ui.separator();
    marker_segments(ui, cx);
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(has, egui::Button::new(tr(cx, "ui.export_analysis")))
            .clicked()
        {
            cx.run(Command::ExportAnalysis);
        }
        if ui
            .add_enabled(has, egui::Button::new(tr(cx, "ui.save_annotations")))
            .clicked()
        {
            cx.run(Command::SaveAnnotations);
        }
    });
}

/// A command's label in the session's language.
fn cmd_label(cx: &Ctx, id: &str) -> String {
    wireskein_view::command::info(id)
        .map(|c| c.label(cx.s.lang).to_string())
        .unwrap_or_else(|| id.to_string())
}
