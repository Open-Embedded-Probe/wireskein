//! What a screen reader is given (egui's AccessKit tree, which eframe's `accesskit` hands to the system's): every
//! panel's name as a tab, in both languages, and the controls of each panel named (A11Y_DEBUG=1 prints those that
//! are not). Read through egui_kittest, which builds the same tree without a window.

use eframe::egui::{self, accesskit::Role};
use egui_dock::DockState;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use wireskein_gui::App;
use wireskein_gui::app::Tab;
use wireskein_gui::args::Args;
use wireskein_view::command::Command;
use wireskein_view::{Lang, text::tr};

fn harness() -> Harness<'static, App> {
    let mut app = App::headless(Args {
        lines: 4,
        size: (1600.0, 1000.0),
        no_config: true,
        synth: Some(100_000),
        ..Default::default()
    });
    // the waveform beside every panel, each panel a tab in one of three leaves
    let v = app.s.views[0].id.0;
    let mut d = DockState::new(vec![Tab::Wave(v)]);
    let t = d.main_surface_mut();
    let mut rest: Vec<Tab> = Tab::SINGLE.to_vec();
    let c = rest.split_off(12);
    let b = rest.split_off(6);
    let [_, r] = t.split_right(egui_dock::NodeIndex::root(), 0.4, rest);
    let [_, r] = t.split_below(r, 0.34, b);
    t.split_below(r, 0.5, c);
    app.dock = d;
    let mut h = Harness::builder()
        .with_size(egui::vec2(1600.0, 1000.0))
        .with_max_steps(10_000)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut App| app.frame(ui), app);
    for _ in 0..400 {
        h.step();
        if !h.state().s.busy() {
            break;
        }
    }
    h.run_steps(3);
    h
}

/// The labels of the nodes of a role.
fn labels(h: &Harness<'static, App>, role: Role) -> Vec<String> {
    h.query_all_by_role(role)
        .map(|n| n.accesskit_node().label().unwrap_or_default())
        .collect()
}

/// The controls a screen reader would read with no name: buttons, boxes to tick, text boxes and lists to choose from.
const CONTROLS: [Role; 6] = [
    Role::Button,
    Role::CheckBox,
    Role::TextInput,
    Role::ComboBox,
    Role::Slider,
    Role::RadioButton,
];

fn unnamed(h: &Harness<'static, App>) -> usize {
    CONTROLS
        .into_iter()
        .map(|r| {
            h.query_all_by_role(r)
                .filter(|n| n.accesskit_node().label().is_none_or(|l| l.trim().is_empty()))
                .count()
        })
        .sum()
}

#[test]
fn every_panel_named_as_a_tab_in_both_languages() {
    let mut h = harness();
    for lang in [Lang::En, Lang::Ja] {
        h.state_mut().s.apply(Command::SetLang(lang)).unwrap();
        h.run_steps(3);
        let tabs = labels(&h, Role::Tab);
        for t in Tab::SINGLE {
            let name = tr(t.text_key(), lang);
            assert!(tabs.iter().any(|l| l == name), "{lang:?}: no tab {name:?} in {tabs:?}");
        }
        let wave = tr("panel.wave", lang);
        assert!(tabs.iter().any(|l| l.starts_with(wave)), "{lang:?}: {tabs:?}");
    }
}

#[test]
fn the_controls_of_each_panel_named() {
    let mut h = harness();
    let mut seen = vec![];
    for t in Tab::SINGLE {
        let app = h.state_mut();
        if let Some(i) = app.dock.find_tab(&t) {
            let _ = app.dock.set_active_tab(i);
        }
        h.run_steps(2);
        seen.push((t.text_key(), unnamed(&h)));
        if std::env::var("A11Y_DEBUG").is_ok() {
            for r in CONTROLS {
                for n in h.query_all_by_role(r) {
                    let a = n.accesskit_node();
                    if a.label().is_none_or(|l| l.trim().is_empty()) {
                        eprintln!("{} {r:?} {:?} {:?}", t.text_key(), a.value(), n.rect());
                    }
                }
            }
        }
    }
    // the tools' panels still have lists and boxes beside their own labels, not named yet (A11Y_DEBUG=1 lists them):
    // no more than these; every other panel none
    let left = [
        ("panel.decode", 6),
        ("panel.capture", 2),
        ("panel.stats", 4),
        ("panel.periods", 2),
        ("panel.pattern", 3),
        ("panel.analysis_settings", 1),
        ("panel.delays", 5),
    ];
    for (k, n) in &seen {
        let most = left.iter().find(|l| l.0 == *k).map_or(0, |l| l.1);
        assert!(
            *n <= most,
            "{k}: {n} controls with no name (no more than {most}): {seen:?}"
        );
    }
}
