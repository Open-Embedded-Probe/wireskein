//! The app without a window (egui_kittest): the tools' findings drawn as bands and a band clicked, the tables
//! written out from the panels, a bus's value in the pattern and the measurements drawn in both languages, a tab's
//! name kept for its recording, and the MCP server (`wireskein mcp`, Python) driving the app's automation API on a
//! real socket.

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use wireskein_gui::App;
use wireskein_gui::app::{Prompt, SaveWhat, Tab};
use wireskein_gui::args::Args;
use wireskein_view::Lang;
use wireskein_view::bands::BandKind;
use wireskein_view::busval::BusSource;
use wireskein_view::command::{Command, TableFormat};
use wireskein_view::layout::Radix;
use wireskein_view::limits::Quantity;
use wireskein_view::pattern::{Edge, Level, PatternCmd};
use wireskein_view::stats::{MeasureCmd, Scope};
use wireskein_view::tables::ToolTable;

fn args() -> Args {
    Args {
        lines: 4,
        size: (1600.0, 1100.0),
        no_config: true,
        ..Default::default()
    }
}

fn harness(app: App) -> Harness<'static, App> {
    Harness::builder()
        .with_size(egui::vec2(1600.0, 1100.0))
        .with_max_steps(10_000)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut App| app.frame(ui), app)
}

fn settle(h: &mut Harness<'static, App>) {
    for _ in 0..400 {
        h.step();
        if !h.state().s.busy() {
            break;
        }
    }
    h.run_steps(3);
}

fn front(h: &mut Harness<'static, App>, t: Tab) {
    h.state_mut().show_tab(t);
    h.run_steps(2);
}

fn click(h: &mut Harness<'static, App>, p: egui::Pos2) {
    for pressed in [true, false] {
        h.input_mut().events.push(egui::Event::PointerMoved(p));
        h.input_mut().events.push(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        });
        h.step();
    }
    h.run_steps(2);
}

#[test]
fn bands_drawn_and_clicked_tables_written_out_bus_values_in_both_languages() {
    let mut a = args();
    a.synth = Some(100_000);
    let mut h = harness(App::headless(a));
    settle(&mut h);
    let s = &mut h.state_mut().s;
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    s.apply(Command::Measure(MeasureCmd::LimitText {
        line: "D0".into(),
        quantity: Quantity::High,
        min: "".into(),
        max: "1ns".into(),
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Term {
        line: "D1".into(),
        level: Level::X,
        edge: Edge::Rising,
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Scope(Scope::Whole))).unwrap();
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    settle(&mut h);
    front(&mut h, Tab::Stats);
    assert!(h.state().s.has_bands());
    // zoomed in on the first failure: its band under the ruler, clicked
    let first = h.state().s.measures.table.as_ref().unwrap().fails[0].clone();
    let s = &mut h.state_mut().s;
    s.apply(Command::ShowRange {
        t0: (first.t0 - 50) as f64,
        t1: (first.t1 + 50) as f64,
    })
    .unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    h.run_steps(3);
    let app = h.state_mut();
    let view = app.s.focus;
    let rect = *app.t.wave_rects.get(&view.0).expect("the waveform drawn");
    let band = app
        .s
        .scene(view, 7.0)
        .unwrap()
        .bands
        .into_iter()
        .find(|b| b.kind == BandKind::Limits)
        .expect("a limit's band in view");
    assert_eq!(band.index, 0);
    // the strip: under the overview and the ruler, a row of 5 a kind
    let (x, y) = (
        rect.left() + wireskein_gui::wave::LABEL_W + (band.x0 + band.x1) / 2.0,
        rect.top() + wireskein_gui::wave::MINIMAP_H + wireskein_gui::wave::RULER_H + 1.0 + 2.5,
    );
    h.state_mut().s.cursors = [None, None];
    click(&mut h, egui::pos2(x, y));
    let s = &h.state().s;
    assert_eq!(s.measures.cur_fail, Some(0), "{:?}", s.last_error);
    assert_eq!(s.cursors[0], Some(first.t0));
    // a table written out from a panel: offered to save as the app saves an export
    for (table, ext) in [(ToolTable::Measures, "csv"), (ToolTable::PatternHits, "json")] {
        let format = if ext == "csv" {
            TableFormat::Csv
        } else {
            TableFormat::Json
        };
        let mut cx = h.state_mut().ctx();
        assert!(cx.run(Command::ExportTool { table, format }));
        match h.state_mut().t.prompt.take() {
            Some(Prompt::Save {
                what: SaveWhat::Text { text },
                path,
            }) => {
                assert!(path.ends_with(&format!(".{ext}")), "{path}");
                assert!(text.len() > 40);
            }
            p => panic!("{p:?}"),
        }
    }
    // a parallel bus of D0 D1: its value as a row of the measurements with a limit; a pattern on it
    let s = &mut h.state_mut().s;
    s.apply(Command::AddBus {
        name: "B".into(),
        lines: vec!["D1".into(), "D0".into()],
        radix: Radix::Hex,
    })
    .unwrap();
    s.apply(Command::Measure(MeasureCmd::Bus {
        source: BusSource::Parallel("B".into()),
        on: true,
    }))
    .unwrap();
    s.apply(Command::Measure(MeasureCmd::LimitText {
        line: "B".into(),
        quantity: Quantity::Value,
        min: "".into(),
        max: "2".into(),
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::BusText {
        stage: None,
        source: Some(BusSource::Parallel("B".into())),
        text: "3".into(),
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    settle(&mut h);
    for lang in [Lang::En, Lang::Ja] {
        h.state_mut().s.apply(Command::SetLang(lang)).unwrap();
        for t in [Tab::Stats, Tab::Pattern, Tab::Periods, Tab::Delays] {
            front(&mut h, t);
        }
    }
    let s = &h.state().s;
    let v = s.measure_view();
    let b = v.lines.iter().find(|l| l.name == "B").expect("the bus's row");
    assert!(b.bus && b.stats[0].check.fail == Some(true));
    let f = s.pattern.found.as_ref().unwrap();
    assert!(f.count > 0, "D0 and D1 both high somewhere");
    // turned off from the View menu's toggles (as the palette's ids)
    let s = &mut h.state_mut().s;
    for id in ["bands.limits", "bands.pattern", "bands.delays"] {
        let c = s.command_for(id).unwrap();
        s.apply(c).unwrap();
    }
    assert!(!s.has_bands());
    h.run_steps(2);
}

fn small_recording(path: &std::path::Path) {
    let line = |name: &str, edges: Vec<i64>| wireskein_io::Line {
        name: name.into(),
        initial: 0,
        edges,
        step: 1,
        phase: 0,
        reduction: None,
        acquisition: Default::default(),
    };
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: 10_000,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![line("clk", (1..1000).map(|k| k * 10).collect())],
        events: vec![],
        analog: vec![],
        skipped: vec![],
    };
    let cap = wireskein_io::Capture {
        kind: wireskein_io::Kind::WireSkein,
        tick_hz: (1_000_000, 1),
        id: None,
        complete: true,
        lost: vec![],
        layout: "timeline".into(),
        n_parts: 1,
        meta: Default::default(),
        parts: vec![part],
    };
    wireskein_io::write::write(path, &cap, &[]).unwrap();
}

#[test]
fn an_analog_trigger_searched_in_the_recording_its_hits_marked() {
    let mut a = args();
    a.synth = Some(100_000);
    let mut app = App::headless(a);
    // the pattern panel beside the waveform, as wide as a panel usually is
    let v = app.s.views[0].id.0;
    let mut d = egui_dock::DockState::new(vec![Tab::Wave(v)]);
    d.main_surface_mut()
        .split_right(egui_dock::NodeIndex::root(), 0.55, vec![Tab::Pattern]);
    app.u.fixed = false;
    app.dock = d;
    let mut h = harness(app);
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    settle(&mut h);
    // the analog row there (the synthetic recording has A0); its line chosen, then the rest typed
    assert!(h.query_all_by_label("Analog").count() > 0);
    let s = &mut h.state_mut().s;
    s.apply(Command::Pattern(PatternCmd::AnalogText {
        stage: None,
        line: Some("A0".into()),
        edge: Edge::Rising,
        level: "1.65 V".into(),
        hysteresis: "0.3".into(),
        holdoff: "".into(),
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Scope(Scope::Whole))).unwrap();
    h.state_mut().t.tools.analog.clear();
    h.run_steps(3);
    // its fields as the core gives them back, and the edge's buttons
    assert!(h.query_all_by_label("Level").count() > 0);
    let lines = h.state().s.doc.as_ref().unwrap().lines.len();
    assert_eq!(h.query_all_by_label("↕").count(), lines + 1);
    h.state_mut().s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    settle(&mut h);
    let n = h.state().s.pattern.found.as_ref().unwrap().hits.len();
    // the slow sine rises through its middle about twice in 100,000 ticks' samples
    assert!((1..=1000).contains(&n), "{n} hits");
    let before = h.state().s.doc.as_ref().unwrap().markers.iter().count();
    h.get_by_label("Markers at the hits").click();
    h.run_steps(3);
    let m = &h.state().s.doc.as_ref().unwrap().markers;
    assert_eq!(m.iter().count(), before + n, "{:?}", h.state().s.last_error);
    assert!(m.iter().any(|m| m.name == "T1"));
}

#[test]
fn items_of_one_s_own_kept_from_the_form_edited_from_their_row() {
    let mut a = args();
    a.synth = Some(100_000);
    let mut h = harness(App::headless(a));
    settle(&mut h);
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    // (the area below dragged tall: the form and the items' rows in sight; a tool opens at the lists' height)
    h.state_mut().u.sizes.list = 0.7;
    front(&mut h, Tab::Stats);
    h.state_mut()
        .s
        .apply(Command::Measure(MeasureCmd::Scope(Scope::Whole)))
        .unwrap();
    // no line of the recording: the items' rows in sight (they are measured whatever lines are chosen)
    h.state_mut()
        .s
        .apply(Command::Measure(MeasureCmd::Lines(Some(vec![]))))
        .unwrap();
    // typed into the form (its section opened), kept with its button
    h.state_mut().t.tools.custom = wireskein_gui::tools::CustomForm {
        name: "ratio".into(),
        expr: "edges(D0) / edges(D0)".into(),
        open: true,
        ..Default::default()
    };
    h.run_steps(30);
    h.get_by_label("Keep").click();
    settle(&mut h);
    let app = h.state();
    assert_eq!(app.s.measures.setup.custom.len(), 1, "{:?}", app.s.last_error);
    assert!(app.t.tools.custom.name.is_empty(), "the form emptied once kept");
    let v = app.s.measure_view();
    let r = v.lines.iter().find(|l| l.name == "ratio").expect("its row");
    assert_eq!(r.values[0].1, "1.0000");
    // one that does not read: refused, the form kept as typed
    h.state_mut().t.tools.custom = wireskein_gui::tools::CustomForm {
        name: "bad".into(),
        expr: "mean(nope)".into(),
        ..Default::default()
    };
    h.run_steps(30);
    h.get_by_label("Keep").click();
    settle(&mut h);
    assert_eq!(h.state().s.measures.setup.custom.len(), 1);
    assert_eq!(h.state().t.tools.custom.name, "bad");
    // edited from its row: the form takes its definition (the menu bar's "Edit" is under "Menu", not there until it is opened)
    h.get_all_by_label("Edit").next().unwrap().click_accesskit();
    h.run_steps(2);
    assert_eq!(h.state().t.tools.custom.expr, "edges(D0) / edges(D0)");
    // on each cycle of D0, drawn in both languages
    h.state_mut()
        .s
        .apply(Command::Measure(MeasureCmd::Custom(wireskein_view::custom::Custom {
            name: "hi".into(),
            expr: "high(D0)".into(),
            unit: String::new(),
            each: Some("D0".into()),
            provider: "expr".into(),
        })))
        .unwrap();
    for lang in [Lang::Ja, Lang::En] {
        h.state_mut().s.apply(Command::SetLang(lang)).unwrap();
        settle(&mut h);
    }
    let v = h.state().s.measure_view();
    let r = v.lines.iter().find(|l| l.name == "hi").expect("its row");
    assert!(r.stats[0].n > 0, "{r:?}");
    // taken away from its row
    h.get_by_label("Remove the item ratio").click();
    settle(&mut h);
    let s = &h.state().s;
    assert_eq!(s.measures.setup.custom.len(), 1, "{:?}", s.last_error);
    assert_eq!(s.measures.setup.custom[0].name, "hi");
    // another provider than the expressions' (Python's, a program that is not there): chosen in the form, kept with
    // it, its row saying why it was not worked out, edited back into the form with it
    h.state_mut().s.measures.providers.add(std::sync::Arc::new(
        wireskein_view::custom_process::ProcessProvider::new(
            "python",
            vec!["wireskein-no-such-program".into()],
            Some("--serve".into()),
        ),
    ));
    h.state_mut().t.tools.custom = wireskein_gui::tools::CustomForm {
        name: "sw".into(),
        expr: "swing(D0)".into(),
        provider: "python".into(),
        open: true,
        ..Default::default()
    };
    h.run_steps(30);
    assert!(h.query_all_by_label("Worked out by").count() > 0);
    h.get_by_label("Keep").click();
    settle(&mut h);
    let s = &h.state().s;
    let c = s.measures.setup.custom("sw").expect("kept");
    assert_eq!(c.provider, "python");
    let v = s.measure_view();
    let r = v.lines.iter().find(|l| l.name == "sw").expect("its row");
    let why = r.custom.as_ref().unwrap().error.clone().unwrap_or_default();
    assert!(why.starts_with("wireskein-no-such-program"), "{why}");
    h.get_by_label("Remove the item hi").click();
    settle(&mut h);
    h.get_all_by_label("Edit").next().unwrap().click_accesskit();
    h.run_steps(2);
    assert_eq!(h.state().t.tools.custom.provider, "python");
}

#[test]
fn a_tab_s_name_kept_for_its_recording() {
    let dir = std::env::temp_dir().join(format!("wireskein-gui-tabname-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("clk.wireskein");
    small_recording(&path);
    let p = path.to_string_lossy().to_string();
    let mut h = harness(App::headless(args()));
    settle(&mut h);
    let app = h.state_mut();
    app.open_path(&p);
    settle(&mut h);
    let app = h.state_mut();
    let i = app.active_tab();
    app.rename_tab(i, Some("the clock".into()));
    assert_eq!(app.config.tab_name_of(&p), Some("the clock"));
    // closed, then opened again in another tab: named so again
    let _ = app.s.apply(Command::Close);
    settle(&mut h);
    let app = h.state_mut();
    let i = app.active_tab();
    app.tabs[i].name = None;
    app.open_path(&p);
    settle(&mut h);
    let app = h.state_mut();
    assert_eq!(app.tab_title(app.active_tab()), "the clock");
    // its name let go: not kept any more
    let i = app.active_tab();
    app.rename_tab(i, None);
    assert_eq!(app.config.tab_name_of(&p), None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// One JSON-RPC message to the MCP server and its answer.
fn rpc(w: &mut impl Write, r: &mut impl BufRead, id: u64, method: &str, params: Value) -> Value {
    let m = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
    writeln!(w, "{m}").unwrap();
    w.flush().unwrap();
    let mut line = String::new();
    r.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap_or_else(|e| panic!("{e}: {line}"))
}

#[test]
fn the_mcp_server_drives_the_app() {
    // the Python package of this checkout (standard library only on this path); skipped without a python3
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src");
    let python = std::env::var("WIRESKEIN_PYTHON").unwrap_or_else(|_| "python3".into());
    let probe = std::process::Command::new(&python)
        .args(["-c", "import wireskein.mcp"])
        .env("PYTHONPATH", &src)
        .output();
    if !probe.is_ok_and(|o| o.status.success()) {
        eprintln!("no {python} with wireskein.mcp: skipped");
        return;
    }
    let dir = std::env::temp_dir().join(format!("wireskein-gui-mcp-{}", std::process::id()));
    let file = dir.join("gui-remote.json");
    let mut a = args();
    a.synth = Some(50_000);
    a.listen = true;
    a.listen_file = Some(file.clone());
    let mut h = harness(App::headless(a));
    settle(&mut h);
    let mut child = std::process::Command::new(&python)
        .args(["-m", "wireskein.mcp", "--file"])
        .arg(&file)
        .env("PYTHONPATH", &src)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    // the agent's side in a thread; the app answers in its frames
    let agent = std::thread::spawn(move || {
        let init = rpc(
            &mut stdin,
            &mut out,
            1,
            "initialize",
            json!({"protocolVersion": "2025-06-18"}),
        );
        writeln!(
            stdin,
            "{}",
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"})
        )
        .unwrap();
        let tools = rpc(&mut stdin, &mut out, 2, "tools/list", json!({}));
        let call = |stdin: &mut std::process::ChildStdin, out: &mut BufReader<_>, id, name: &str, args: Value| {
            let r = rpc(stdin, out, id, "tools/call", json!({"name": name, "arguments": args}));
            assert_eq!(r["result"]["isError"], json!(false), "{name}: {r}");
            r["result"]["structuredContent"].clone()
        };
        let state = call(&mut stdin, &mut out, 3, "gui_state", json!({}));
        let shown = call(
            &mut stdin,
            &mut out,
            4,
            "gui_command",
            json!({"command": {"ViewTimeText": "1ms..2ms"}}),
        );
        let marker = call(&mut stdin, &mut out, 5, "gui_marker", json!({"t": 1500, "name": "mcp"}));
        let limit = call(
            &mut stdin,
            &mut out,
            6,
            "gui_set_limit",
            json!({"line": "D0", "quantity": "high", "max": "1ns", "scope": "whole"}),
        );
        let export = call(&mut stdin, &mut out, 7, "gui_export", json!({"what": "measures"}));
        let after = call(&mut stdin, &mut out, 8, "gui_state", json!({}));
        drop(stdin);
        (init, tools, state, shown, marker, limit, export, after)
    });
    while !agent.is_finished() {
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let (init, tools, state, _shown, _marker, limit, export, after) = agent.join().unwrap();
    let _ = child.wait();
    assert_eq!(init["result"]["serverInfo"]["name"], json!("wireskein"));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(
        names.contains(&"gui_measure") && names.contains(&"analyze_file"),
        "{names:?}"
    );
    assert_eq!(state["recording"]["lines"].as_array().unwrap().len(), 4, "{state}");
    assert!(limit.to_string().contains("D0"), "{limit}");
    assert!(export.to_string().contains("line,kind,quantity"), "{export}");
    assert_eq!(after["markers"][0]["name"], json!("mcp"), "{after}");
    assert!((after["view"]["focused"]["from"]["s"].as_f64().unwrap() - 1e-3).abs() < 1e-6);
    let s = &h.state().s;
    assert!(s.measures.setup.limit("D0", Quantity::High).is_some());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A widget brought into the panel's view (the panel scrolls), then clicked.
fn press(h: &mut Harness<'static, App>, label: &str) {
    h.get_by_label(label).scroll_to_me();
    // (the scroll is animated)
    h.run_steps(30);
    h.get_by_label(label).click();
}

#[test]
fn the_automation_panel_adds_rules_and_the_app_runs_them_on_its_captures() {
    use wireskein_gui::auto::AutoForm;
    use wireskein_view::automation::{Action, Event};
    use wireskein_view::capture::{CaptureCmd as K, Length};
    let dir = std::env::temp_dir().join(format!("wsk-gui-auto-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut h = harness(App::headless(args()));
    settle(&mut h);
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.state_mut()
        .u
        .actions
        .push(wireskein_view::command::UiAction::ShowAuto);
    h.run_steps(3);
    assert!(h.state().shows(&Tab::Auto));
    // typed: a save, its action added with its button; a count that is not one from 1 refused, the form kept
    let pattern = dir.join("run-{n}.wireskein").to_string_lossy().to_string();
    h.state_mut().t.tools.auto = AutoForm {
        name: "save".into(),
        kind: 1,
        save: pattern.clone(),
        times: "0".into(),
        ..Default::default()
    };
    h.run_steps(2);
    press(&mut h, "Add the action");
    h.run_steps(2);
    assert_eq!(h.state().t.tools.auto.then, vec![Action::Save(pattern.clone())]);
    press(&mut h, "Add the rule");
    h.run_steps(2);
    assert!(h.state().s.auto.rules.is_empty());
    assert_eq!(h.state().t.tools.auto.name, "save");
    h.state_mut().t.tools.auto.times.clear();
    h.run_steps(1);
    press(&mut h, "Add the rule");
    h.run_steps(2);
    assert_eq!(h.state().s.auto.rules.len(), 1);
    assert!(h.state().t.tools.auto.then.is_empty(), "the form emptied once added");
    // the next capture started once: the command (the form's first kind), at most once
    h.state_mut().t.tools.auto.name = "again".into();
    h.state_mut().t.tools.auto.times = "1".into();
    h.run_steps(2);
    press(&mut h, "Add the action");
    h.run_steps(2);
    assert_eq!(h.state().t.tools.auto.then.len(), 1, "{:?}", h.state().t.tools.auto);
    press(&mut h, "Add the rule");
    h.run_steps(2);
    let rules = h.state().s.auto.rules.clone();
    assert_eq!(
        rules.len(),
        2,
        "{:?} {:?}",
        h.state().s.last_error,
        h.state().t.tools.auto
    );
    assert_eq!(
        (rules[1].on, &rules[1].then, rules[1].times),
        (
            Event::CaptureEnd,
            &vec![Action::Command("capture.repeat".into())],
            Some(1)
        )
    );
    // kept for the user
    assert_eq!(h.state().config.auto_rules, rules);

    // a capture: it and the one started again saved, then that rule off (in the config too)
    let cap = |h: &mut Harness<'static, App>, c: K| h.state_mut().s.apply(Command::Capture(c)).unwrap();
    cap(&mut h, K::OpenDevice("demo:?lines=8&pace=fast".into()));
    h.run_steps(3);
    cap(&mut h, K::SetLength(Length::Samples(5000)));
    cap(&mut h, K::Start);
    for _ in 0..400 {
        h.step();
        let s = &h.state().s;
        if s.auto.states[0].fired >= 2 && !s.capture.capturing() {
            break;
        }
    }
    h.run_steps(3);
    // the summary came forward after the capture (it may share the leaf): back to the rules
    front(&mut h, Tab::Auto);
    let app = h.state();
    assert_eq!(app.s.auto.states[0].fired, 2, "{:?}", app.s.auto.states);
    assert!(dir.join("run-1.wireskein").exists() && dir.join("run-2.wireskein").exists());
    assert!(!app.s.auto.rules[1].enabled);
    assert!(!app.config.auto_rules[1].enabled);
    assert_eq!(app.s.doc.as_ref().unwrap().title, "run-2.wireskein");
    // the table: how many times each did and the last log entry
    assert!(h.query_all_by_label_contains("Done 2").next().is_some());
    assert!(h.query_all_by_label_contains("Done 1/1").next().is_some());
    assert!(h.query_all_by_label_contains("run-2.wireskein").next().is_some());
    // in Japanese
    h.state_mut().s.apply(Command::SetLang(Lang::Ja)).unwrap();
    h.run_steps(3);
    assert!(h.query_all_by_label_contains("実行回数 2").next().is_some());
    assert!(h.query_all_by_label("取り込みの完了").next().is_some());
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.run_steps(3);
    // turned on again from its box; edited from its row (the form takes it), put back in its place
    press(&mut h, "again");
    h.run_steps(2);
    assert!(h.state().s.auto.rules[1].enabled);
    h.get_all_by_label("Edit").nth(1).unwrap().scroll_to_me();
    h.run_steps(30);
    h.get_all_by_label("Edit").nth(1).unwrap().click();
    h.run_steps(2);
    assert_eq!(h.state().t.tools.auto.editing, Some(1));
    assert_eq!(h.state().t.tools.auto.times, "1");
    h.state_mut().t.tools.auto.times = "3".into();
    h.run_steps(1);
    press(&mut h, "Replace the rule");
    h.run_steps(2);
    assert_eq!(h.state().s.auto.rules[1].times, Some(3));
    assert_eq!(h.state().s.auto.rules.len(), 2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_mask_s_edits_undone_and_done_again_by_its_buttons() {
    use wireskein_view::mask::MaskCmd;
    use wireskein_view::persist::PersistCmd;
    let dir = std::env::temp_dir().join(format!("wsk-gui-mask-undo-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("small.wireskein");
    small_recording(&path);
    let mut h = harness(App::headless(args()));
    settle(&mut h);
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.state_mut().open_path(&path.to_string_lossy());
    settle(&mut h);
    front(&mut h, Tab::Persist);
    let mask = |c| Command::Persist(PersistCmd::Mask(c));
    h.state_mut().s.apply(mask(MaskCmd::On(true))).unwrap();
    h.state_mut().s.apply(mask(MaskCmd::YTol(Some(0.1)))).unwrap();
    h.state_mut().s.apply(mask(MaskCmd::YTol(Some(0.2)))).unwrap();
    h.run_steps(2);
    // the buttons with how many there are to undo and do again
    press(&mut h, "Undo (2)");
    h.run_steps(2);
    assert_eq!(h.state().s.persist.mask.y_tol, Some(0.1));
    press(&mut h, "Undo (1)");
    h.run_steps(2);
    assert_eq!(h.state().s.persist.mask.y_tol, None);
    press(&mut h, "Redo (2)");
    h.run_steps(2);
    assert_eq!(h.state().s.persist.mask.y_tol, Some(0.1));
    assert_eq!(h.state().s.edits.count(wireskein_view::undo::Tool::Mask).1, 1);
    std::fs::remove_dir_all(&dir).ok();
}

/// A finger on the screen as egui-winit gives it: the touch and the pointer it stands for.
fn finger(h: &mut Harness<'static, App>, p: egui::Pos2, phase: egui::TouchPhase) {
    let ev = &mut h.input_mut().events;
    ev.push(egui::Event::Touch {
        device_id: egui::TouchDeviceId(1),
        id: egui::TouchId(1),
        phase,
        pos: p,
        force: None,
    });
    match phase {
        egui::TouchPhase::Start | egui::TouchPhase::End => {
            ev.push(egui::Event::PointerMoved(p));
            ev.push(egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: phase == egui::TouchPhase::Start,
                modifiers: Default::default(),
            });
        }
        _ => ev.push(egui::Event::PointerMoved(p)),
    }
    h.step();
}

#[test]
fn a_finger_held_still_then_dragged_selects_a_range_and_held_on_opens_the_menu() {
    let mut a = args();
    a.synth = Some(100_000);
    let mut h = harness(App::headless(a));
    settle(&mut h);
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.run_steps(2);
    let view = h.state().s.focus;
    let rect = *h.state().t.wave_rects.get(&view.0).expect("the waveform drawn");
    let p = rect.center();
    // (zoomed in: all of it in view, there is nowhere to pan)
    h.state_mut().s.apply(Command::ZoomIn).unwrap();
    h.run_steps(2);
    let vp = |h: &Harness<'static, App>| h.state().s.view_by(view).unwrap().vp;
    let before = vp(&h);
    // held still 0.75 s (a step is 0.25 s), then dragged 200 px: a range from where it was pressed, the view as it was
    finger(&mut h, p, egui::TouchPhase::Start);
    h.step();
    h.step();
    for k in 1..=4 {
        finger(&mut h, p + egui::vec2(50.0 * k as f32, 0.0), egui::TouchPhase::Move);
    }
    finger(&mut h, p + egui::vec2(200.0, 0.0), egui::TouchPhase::End);
    h.run_steps(2);
    let (t0, t1) = h.state().s.selection.expect("a range selected");
    let now = vp(&h);
    assert_eq!(
        (now.t0, now.tpp),
        (before.t0, before.tpp),
        "the view not moved nor zoomed"
    );
    let px = (t1 - t0) as f64 / now.tpp;
    assert!((px - 200.0).abs() < 2.0, "{t0}..{t1}: {px} px");
    assert!(
        now.x_of(t0 as f64) > 0.0 && now.x_of(t1 as f64) < now.width,
        "within the view"
    );
    // a finger that moves at once pans the view, nothing selected
    h.state_mut().s.apply(Command::ClearRange).unwrap();
    // (drawn once without the range: its details at the lists' right go, and the press comes on the screen as it is)
    h.run_steps(1);
    finger(&mut h, p, egui::TouchPhase::Start);
    for k in 1..=4 {
        finger(&mut h, p + egui::vec2(-50.0 * k as f32, 0.0), egui::TouchPhase::Move);
    }
    finger(&mut h, p + egui::vec2(-200.0, 0.0), egui::TouchPhase::End);
    h.run_steps(2);
    assert!(h.state().s.selection.is_none());
    assert!(vp(&h).t0 > now.t0, "panned");
    // held on still: egui's long touch, the waveform's menu
    let fit = wireskein_view::command::CATALOGUE
        .iter()
        .find(|c| c.id == "cursor.clear")
        .unwrap()
        .label(Lang::En);
    assert!(h.query_by_label_contains(fit).is_none());
    finger(&mut h, p, egui::TouchPhase::Start);
    for _ in 0..4 {
        h.step();
    }
    finger(&mut h, p, egui::TouchPhase::End);
    h.run_steps(2);
    assert!(h.query_by_label_contains(fit).is_some(), "the menu open");
    assert!(h.state().s.selection.is_none());
}

#[test]
fn the_edit_menu_undoes_and_redoes_by_name() {
    let mut a = args();
    a.synth = Some(100_000);
    let mut h = harness(App::headless(a));
    settle(&mut h);
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.run_steps(2);
    let markers = |h: &Harness<'static, App>| h.state().s.doc.as_ref().unwrap().markers.iter().count();
    // nothing to undo: the menu's item there, off
    h.get_by_label("Menu").click();
    h.run_steps(2);
    h.get_by_label("Edit").click();
    h.run_steps(2);
    assert!(h.get_by_label_contains("Undo").accesskit_node().is_disabled());
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(h.query_by_label("Edit").is_none(), "the menus closed");
    h.state_mut()
        .s
        .apply(Command::AddMarker {
            t: Some(1000),
            name: None,
        })
        .unwrap();
    h.run_steps(2);
    assert_eq!(markers(&h), 1);
    // the menu names what it undoes, and does again
    h.get_by_label("Menu").click();
    h.run_steps(2);
    h.get_by_label("Edit").click();
    h.run_steps(2);
    h.get_by_label_contains("Undo: Add a marker").click();
    h.run_steps(2);
    assert_eq!(markers(&h), 0);
    h.get_by_label("Menu").click();
    h.run_steps(2);
    h.get_by_label("Edit").click();
    h.run_steps(2);
    h.get_by_label_contains("Redo: Add a marker").click();
    h.run_steps(2);
    assert_eq!(markers(&h), 1);
    assert_eq!(h.state().s.undo_name(), Some("Add a marker"));
}

#[test]
fn a_rules_sound_taken_from_the_session() {
    use wireskein_view::automation::{Action, AutoCmd, Event, Rule};
    let mut a = args();
    a.synth = Some(100_000);
    let mut h = harness(App::headless(a));
    settle(&mut h);
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    // a rule that sounds when a pattern search ends with hits, then a search
    h.state_mut()
        .s
        .apply(Command::Auto(AutoCmd::Add(Rule {
            name: "beep".into(),
            on: Event::PatternHit,
            at_least: None,
            every: None,
            times: None,
            when: None,
            then: vec![Action::Sound],
            enabled: true,
        })))
        .unwrap();
    let line = h.state().s.doc.as_ref().unwrap().lines[0].name.clone();
    h.state_mut()
        .s
        .apply(Command::Pattern(PatternCmd::Term {
            line,
            level: Level::X,
            edge: Edge::Rising,
        }))
        .unwrap();
    h.state_mut().s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    for _ in 0..200 {
        h.step();
        if h.state().u.sounds > 0 {
            break;
        }
    }
    // taken and counted; not played without a window (no OS dialogs), so no error said
    assert_eq!(h.state().u.sounds, 1);
    assert!(!h.state().u.status.as_ref().is_some_and(|s| s.1));
    assert_eq!(h.state().s.auto.states[0].fired, 1);
}

#[test]
fn a_rules_notice_by_the_system_too_when_chosen() {
    use wireskein_view::automation::{Action, AutoCmd, Event, Rule};
    let mut a = args();
    a.synth = Some(100_000);
    let mut h = harness(App::headless(a));
    settle(&mut h);
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.state_mut()
        .u
        .actions
        .push(wireskein_view::command::UiAction::ShowAuto);
    h.run_steps(3);
    // a rule that tells when a pattern search ends with hits
    h.state_mut()
        .s
        .apply(Command::Auto(AutoCmd::Add(Rule {
            name: "tell".into(),
            on: Event::PatternHit,
            at_least: None,
            every: None,
            times: None,
            when: None,
            then: vec![Action::Notify("hits: {count}".into())],
            enabled: true,
        })))
        .unwrap();
    let line = h.state().s.doc.as_ref().unwrap().lines[0].name.clone();
    let search = |h: &mut Harness<'static, App>| {
        h.state_mut()
            .s
            .apply(Command::Pattern(PatternCmd::Term {
                line: line.clone(),
                level: Level::X,
                edge: Edge::Rising,
            }))
            .unwrap();
        h.state_mut().s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
        let fired = h.state().s.auto.states[0].fired;
        for _ in 0..200 {
            h.step();
            if h.state().s.auto.states[0].fired > fired {
                break;
            }
        }
        h.run_steps(2);
    };
    // off (as it starts): the notice in the status line only
    search(&mut h);
    assert_eq!(h.state().s.auto.states[0].fired, 1);
    assert_eq!(h.state().u.system_notices, 0);
    assert!(h.state().u.status.as_ref().is_some_and(|s| s.0.starts_with("hits: ")));
    // the panel's box turned on: kept in the session, the next notice by the system too (counted; not shown
    // without a window)
    press(&mut h, "Notify by the system too");
    h.run_steps(2);
    assert!(h.state().s.auto.system_notices);
    search(&mut h);
    assert_eq!(h.state().s.auto.states[0].fired, 2);
    assert_eq!(h.state().u.system_notices, 1);
    assert!(!h.state().u.status.as_ref().is_some_and(|s| s.1));
    // a new tab takes it too
    h.state_mut().new_tab();
    h.run_steps(2);
    assert!(h.state().s.auto.system_notices);
}

#[test]
fn a_rules_notice_and_sound_from_a_tab_behind_taken_at_once_with_its_name() {
    use wireskein_view::automation::{Action, AutoCmd, Event, Rule};
    let mut a = args();
    a.synth = Some(100_000);
    let mut h = harness(App::headless(a));
    settle(&mut h);
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    // the recording's tab goes behind a new one, the system's notices chosen there (every tab's)
    h.state_mut().new_tab();
    h.run_steps(2);
    assert_eq!(h.state().active_tab(), 1);
    h.state_mut()
        .s
        .apply(Command::Auto(AutoCmd::SystemNotices(true)))
        .unwrap();
    let name = h.state().tab_title(0).trim_end_matches(" •").to_string();
    // a rule of the tab behind: a notice and a sound when a pattern search ends with hits
    {
        let (cx, _) = h.state_mut().tab_parts(0).unwrap();
        assert!(!cx.s.auto.system_notices);
        cx.s.apply(Command::Auto(AutoCmd::Add(Rule {
            name: "tell".into(),
            on: Event::PatternHit,
            at_least: None,
            every: None,
            times: None,
            when: None,
            then: vec![Action::Notify("hits: {count}".into()), Action::Sound],
            enabled: true,
        })))
        .unwrap();
        let line = cx.s.doc.as_ref().unwrap().lines[0].name.clone();
        cx.s.apply(Command::Pattern(PatternCmd::Term {
            line,
            level: Level::X,
            edge: Edge::Rising,
        }))
        .unwrap();
        cx.s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    }
    let fired = |h: &mut Harness<'static, App>| h.state_mut().tab_parts(0).unwrap().0.s.auto.states[0].fired;
    for _ in 0..200 {
        h.step();
        if fired(&mut h) > 0 {
            break;
        }
    }
    h.run_steps(2);
    assert_eq!(fired(&mut h), 1);
    // taken while it stays behind: the status line says whose, the sound and the system's notice asked for
    assert_eq!(h.state().active_tab(), 1);
    let status = h.state().u.status.clone().unwrap();
    assert!(status.0.starts_with(&format!("{name}: hits: ")), "{status:?}");
    assert!(!status.1);
    assert_eq!(h.state().u.sounds, 1);
    assert_eq!(h.state().u.system_notices, 1);
    assert!(!h.state_mut().tab_parts(0).unwrap().0.s.has_delivery());
}

/// Two fingers in one frame as egui-winit gives them: each its touch; the first one's also as the pointer.
fn fingers(h: &mut Harness<'static, App>, at: [egui::Pos2; 2], phase: egui::TouchPhase) {
    let ev = &mut h.input_mut().events;
    for (k, p) in at.iter().enumerate() {
        ev.push(egui::Event::Touch {
            device_id: egui::TouchDeviceId(1),
            id: egui::TouchId(k as u64 + 1),
            phase,
            pos: *p,
            force: None,
        });
    }
    ev.push(egui::Event::PointerMoved(at[0]));
    if matches!(phase, egui::TouchPhase::Start | egui::TouchPhase::End) {
        ev.push(egui::Event::PointerButton {
            pos: at[0],
            button: egui::PointerButton::Primary,
            pressed: phase == egui::TouchPhase::Start,
            modifiers: Default::default(),
        });
    }
    h.step();
}

#[test]
fn two_fingers_pinched_apart_zoom_in_about_the_point_between_them() {
    let mut a = args();
    a.synth = Some(100_000);
    let mut h = harness(App::headless(a));
    settle(&mut h);
    let view = h.state().s.focus;
    let rect = *h.state().t.wave_rects.get(&view.0).expect("the waveform drawn");
    // a little right of the middle: the point between the fingers, not the view's middle nor the first finger
    let c = rect.center() + egui::vec2(100.0, 0.0);
    let vp = |h: &Harness<'static, App>| h.state().s.view_by(view).unwrap().vp;
    // the screen's x of the plot's left (the waveform's rect is the panel's; the plot starts after the names)
    let before = vp(&h);
    let plot_l = rect.right() - before.width;
    let t_at = |v: &wireskein_view::Viewport, x: f32| v.t_of(x - plot_l);
    let t_mid = t_at(&before, c.x);
    let apart = |d: f32| [c - egui::vec2(d, 0.0), c + egui::vec2(d, 0.0)];
    fingers(&mut h, apart(40.0), egui::TouchPhase::Start);
    for k in 1..=4 {
        fingers(&mut h, apart(40.0 + 20.0 * k as f32), egui::TouchPhase::Move);
    }
    fingers(&mut h, apart(120.0), egui::TouchPhase::End);
    h.run_steps(2);
    let now = vp(&h);
    // 80 px apart to 240: about 3 times nearer
    let zoom = before.tpp / now.tpp;
    assert!(zoom > 2.0 && zoom < 4.0, "zoomed {zoom}");
    // what was between the fingers stays there (within a few pixels)
    let moved = now.x_of(t_mid) - before.x_of(t_mid);
    assert!(moved.abs() < 6.0, "the time between the fingers moved {moved} px");
}

#[test]
fn two_fingers_moved_up_scroll_the_lanes_and_keep_the_time() {
    let mut a = args();
    a.synth = Some(100_000);
    let mut h = harness(App::headless(a));
    settle(&mut h);
    let view = h.state().s.focus;
    // lanes taller than the panel
    let keys: Vec<String> = h
        .state()
        .s
        .doc
        .as_ref()
        .unwrap()
        .lines
        .iter()
        .map(|l| l.name.clone())
        .collect();
    for key in keys {
        h.state_mut()
            .s
            .apply(Command::SetChannelHeight { key, height: 400.0 })
            .unwrap();
    }
    h.run_steps(2);
    let rect = *h.state().t.wave_rects.get(&view.0).expect("the waveform drawn");
    let scroll = |h: &Harness<'static, App>| h.state().s.view_by(view).unwrap().scroll_y;
    let vp = |h: &Harness<'static, App>| h.state().s.view_by(view).unwrap().vp;
    let before = vp(&h);
    assert_eq!(scroll(&h), 0.0);
    let c = rect.center() + egui::vec2(100.0, 60.0);
    let at = |dy: f32| [c + egui::vec2(-40.0, dy), c + egui::vec2(40.0, dy)];
    fingers(&mut h, at(0.0), egui::TouchPhase::Start);
    for k in 1..=4 {
        fingers(&mut h, at(-30.0 * k as f32), egui::TouchPhase::Move);
    }
    h.run_steps(1);
    // 120 px up: the lanes scrolled about as far; the time neither zoomed nor moved
    let up = scroll(&h);
    let lanes: f32 = {
        let s = &h.state().s;
        s.layout.lanes(s.doc.as_ref().unwrap()).iter().map(|l| l.height).sum()
    };
    assert!(
        (90.0..=130.0).contains(&up),
        "scrolled {up} (lanes {lanes}, panel {rect:?}, now {:?})",
        h.state().t.wave_rects.get(&view.0)
    );
    let now = vp(&h);
    assert!(
        (now.tpp / before.tpp - 1.0).abs() < 1e-6,
        "zoomed {} -> {}",
        before.tpp,
        now.tpp
    );
    assert!(
        (now.t0 - before.t0).abs() <= before.tpp,
        "moved {} -> {}",
        before.t0,
        now.t0
    );
    // down again past where they started: back at the top, not above it
    for k in 1..=6 {
        fingers(&mut h, at(-120.0 + 40.0 * k as f32), egui::TouchPhase::Move);
    }
    fingers(&mut h, at(120.0), egui::TouchPhase::End);
    h.run_steps(2);
    assert_eq!(scroll(&h), 0.0);
    // the wheel over the names scrolls them through the same command
    h.state_mut()
        .s
        .apply(Command::ScrollLanes {
            view,
            dy: 1e9,
            room: rect.height(),
        })
        .unwrap();
    let max = scroll(&h);
    assert!(max > 0.0 && max < 400.0 * 16.0, "kept within the lanes: {max}");
}

/// The analysis settings' "Written here" (`steer::drafts`, gui-study §18.140): a template applied is kept and listed
/// with what it is, one refused keeps the fields and says why under them, Edit brings one back; a new tab has them
/// (every tab's, as the definitions directories), and the settings keep them.
#[test]
fn definitions_written_in_the_app() {
    let mut h = harness(App::headless(args()));
    settle(&mut h);
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    front(&mut h, Tab::Drafts);
    press(&mut h, "Device pack");
    h.run_steps(2);
    assert_eq!(h.state().u.settings.draft_path, "devices/i2c/my/sensor.toml");
    press(&mut h, "Apply");
    h.run_steps(3);
    assert_eq!(h.state().s.drafts.len(), 1);
    h.get_by_label("devices/i2c/my/sensor.toml");
    h.get_by_label("Device pack MySensor (i2c)");
    h.get_by_label("on no bus of this recording");
    // refused: the fields kept, why under them; nothing kept
    h.state_mut().u.settings.draft_path = "sensor.toml".into();
    h.run_steps(2);
    press(&mut h, "Apply");
    h.run_steps(3);
    assert_eq!(h.state().s.drafts.len(), 1);
    assert_eq!(h.state().u.settings.draft_path, "sensor.toml");
    let why = h.state().u.settings.draft_error.clone().expect("why");
    assert!(why.contains("holds devices/"), "{why}");
    h.get_by_label(&why);
    // a protocol table: kept, its row says what it is
    press(&mut h, "Protocol: frames");
    h.run_steps(2);
    press(&mut h, "Apply");
    h.run_steps(3);
    assert_eq!(h.state().s.drafts.len(), 2);
    assert!(h.state().u.settings.draft_error.is_none());
    h.get_by_label("my.link (uart, spi)");
    // Edit: the first one back in the fields
    h.state_mut().u.settings.draft_path.clear();
    h.run_steps(2);
    let n = h.get_all_by_label("Edit").count();
    h.get_all_by_label("Edit").nth(n - 2).unwrap().scroll_to_me();
    h.run_steps(30);
    h.get_all_by_label("Edit").nth(n - 2).unwrap().click();
    h.run_steps(3);
    assert_eq!(h.state().u.settings.draft_path, "devices/i2c/my/sensor.toml");
    // every tab's, and kept in the settings
    h.state_mut().new_tab();
    h.run_steps(3);
    assert_eq!(h.state().s.drafts.len(), 2);
    assert_eq!(h.state().config.drafts.len(), 2);
    // what may be written at the cursor (§18.148): a protocol's keys, one clicked put in with the cursor after it,
    // then the values of that key; the text coloured (its layout job's pieces)
    front(&mut h, Tab::Drafts);
    h.state_mut().u.settings.draft_path = "protocols/x.toml".into();
    h.state_mut().u.settings.draft_text = "fo".into();
    h.state_mut().u.settings.draft_cursor = Some(2);
    h.run_steps(3);
    h.get_by_label("Complete (Ctrl+Space):");
    press(&mut h, "format");
    h.run_steps(3);
    assert_eq!(h.state().u.settings.draft_text, "format = ");
    assert_eq!(h.state().u.settings.draft_cursor, Some(9));
    press(&mut h, "\"wireskein-protocol/1\"");
    h.run_steps(3);
    assert_eq!(h.state().u.settings.draft_text, "format = \"wireskein-protocol/1\"");
    // with the keys alone (§18.149, `draft_text::Pick`): Ctrl+Space opens the list with the first picked, down twice
    // and Enter put the third in; Esc closes it, and then the arrows and Enter are the field's again
    h.state_mut().u.settings.draft_text = String::new();
    h.state_mut().u.settings.draft_cursor = Some(0);
    h.run_steps(2);
    h.get_by_label("Definition").focus();
    h.run_steps(2);
    let items = wireskein_view::draft_text::completions("protocols/x.toml", "", 0).items;
    assert!(items.len() > 3);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Space);
    h.run_steps(2);
    assert!(h.state().u.settings.draft_pick.open);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(1);
    h.key_press(egui::Key::ArrowDown);
    h.run_steps(2);
    assert_eq!(h.state().u.settings.draft_pick.at, 2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().u.settings.draft_text, items[2].insert);
    assert!(!h.state().u.settings.draft_pick.open);
    let n = h.state().u.settings.draft_text.chars().count();
    assert_eq!(h.state().u.settings.draft_cursor, Some(n));
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Space);
    h.run_steps(2);
    let open = h.state().u.settings.draft_pick.open;
    h.key_press(egui::Key::Escape);
    h.run_steps(2);
    assert!(!h.state().u.settings.draft_pick.open);
    if open {
        // the field's Enter: a line broken, nothing put in
        h.key_press(egui::Key::Enter);
        h.run_steps(2);
        assert_eq!(h.state().u.settings.draft_text, format!("{}\n", items[2].insert));
    }
    // in Japanese too
    h.state_mut().s.apply(Command::SetLang(Lang::Ja)).unwrap();
    front(&mut h, Tab::Drafts);
    h.run_steps(3);
    h.get_by_label("ここで書く");
    h.get_by_label("デバイス定義 MySensor (i2c)");
}

/// The marker segments in the analysis settings (§18.151): headings sent on a UART (encoded here), nothing found
/// until a stream is asked for (no dialect of the user's), then the segments listed, one analysed (the segment said,
/// its range shown) and the whole part again; the segments written out.
#[test]
fn marker_segments_beside_the_results() {
    use wireskein_view::drafts::MarkerStream;
    let mut r = wireskein_view::synth::Recorder::new(&[1]);
    let mut t = 5000;
    for l in ["# t1", "## s1", "x", "## s2", "#", "# t2"] {
        t = wireskein_view::synth::uart_bytes(&mut r, 0, t, 100.0, format!("{l}\n").as_bytes());
        t += 20_000;
    }
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: t + 5000,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![wireskein_io::Line {
            name: "tx".into(),
            initial: 1,
            edges: std::mem::take(&mut r.edges[0]),
            step: 1,
            phase: 0,
            reduction: None,
            acquisition: Default::default(),
        }],
        events: vec![],
        analog: vec![],
        skipped: vec![],
    };
    let cap = wireskein_io::Capture {
        kind: wireskein_io::Kind::WireSkein,
        tick_hz: (10_000_000, 1),
        id: None,
        complete: true,
        lost: vec![],
        layout: "timeline".into(),
        n_parts: 1,
        meta: Default::default(),
        parts: vec![part],
    };
    let path = std::env::temp_dir().join(format!("wsk-gui-segments-{}.wireskein", std::process::id()));
    wireskein_io::write::write(&path, &cap, &[]).unwrap();
    let mut h = harness(App::headless(args()));
    settle(&mut h);
    h.state_mut().s.apply(Command::SetLang(Lang::En)).unwrap();
    h.state_mut().open_path(&path.to_string_lossy());
    settle(&mut h);
    front(&mut h, Tab::AnalysisSettings);
    h.get_by_label("Marker segments");
    h.get_by_label("no marker stream on this recording");
    // the stream asked for on its line: WireSkein's headings read
    h.state_mut()
        .s
        .apply(Command::SetMarkerStream(Some(MarkerStream {
            pin: Some("tx".into()),
            dialect: None,
        })))
        .unwrap();
    settle(&mut h);
    let f = h.state().s.marker_choices().found.expect("found");
    assert_eq!(f.dialect, "heading");
    h.get_by_label("t1/s1");
    press(&mut h, "Analyze t1/s2");
    settle(&mut h);
    let g = h.state().s.analysis().unwrap().segment.clone().expect("a segment");
    assert_eq!(g.path, "t1/s2");
    h.get_by_label("Analysing the segment:");
    press(&mut h, "Back to all of the part");
    settle(&mut h);
    assert!(h.state().s.analysis().unwrap().segment.is_none());
    assert!(h.state().s.segment.is_none());
    press(&mut h, "Write the segments out…");
    settle(&mut h);
    assert!(h.state().s.last_error.is_none(), "{:?}", h.state().s.last_error);
    std::fs::remove_file(&path).ok();
}
