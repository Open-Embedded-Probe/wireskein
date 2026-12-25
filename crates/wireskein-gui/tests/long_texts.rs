//! The screen with every text half as long again (a language whose words are longer than the two written here):
//! no width is fixed to a text, so the band's groups that do not fit fold to a button each, none is cut, and the
//! line of results and the top line give way by dropping what matters least. A process of its own: the texts are
//! made longer for all of it (`wireskein_view::text::stretch`). With WIRESKEIN_PICTURES set, the screens as PNG.

use eframe::egui;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use wireskein_gui::App;
use wireskein_gui::args::Args;
use wireskein_view::Lang;
use wireskein_view::capture::{CaptureCmd as K, Length};
use wireskein_view::command::Command;
use wireskein_view::ribbon::{RibbonTab, ScreenCmd};
use wireskein_view::text::tr;

fn harness(lang: Lang, w: f32, h: f32) -> Harness<'static, App> {
    let args = Args {
        lines: 8,
        size: (w, h),
        no_config: true,
        lang: Some(lang.code().into()),
        ..Default::default()
    };
    let mut app = App::headless(args);
    // (folded at first: here what is on the band is looked at)
    app.s.screen.folded = false;
    Harness::builder()
        .with_size(egui::vec2(w, h))
        .with_max_steps(10_000)
        .with_accessibility_check(false)
        .build_ui_state(|ui, app: &mut App| app.frame(ui), app)
}

fn settle(h: &mut Harness<'static, App>) {
    for _ in 0..600 {
        h.step();
        if !h.state().s.busy() {
            break;
        }
    }
    h.run_steps(4);
}

fn run(h: &mut Harness<'static, App>, c: Command) {
    h.state_mut().s.apply(c).unwrap();
    h.run_steps(4);
}

fn keep(h: &mut Harness<'static, App>, name: &str) {
    if let Some(dir) = std::env::var_os("WIRESKEIN_PICTURES") {
        let size = h.ctx.content_rect().size();
        let (px, w, hh) = h.state_mut().window_image((size.x, size.y), 1.0, 5, true);
        let dir = std::path::PathBuf::from(dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{name}.png")), wireskein_gui::png::encode(w, hh, &px)).unwrap();
    }
}

/// How many of each band's groups are folded at a width, the demo captured; every band checked to keep within its
/// room.
fn folded(lang: Lang, w: f32, name: &str) -> Vec<usize> {
    let mut h = harness(lang, w, 768.0);
    h.state_mut().s.ask_unsaved = false;
    h.run_steps(3);
    run(
        &mut h,
        Command::Capture(K::OpenDevice("demo:buses?type=memory&pace=fast".into())),
    );
    run(&mut h, Command::Capture(K::SetLength(Length::Seconds(0.02))));
    // (the first of them: the top line's)
    h.get_all_by_label_contains(tr("quick.capture", lang))
        .next()
        .unwrap()
        .click();
    h.run_steps(4);
    settle(&mut h);
    assert!(h.state().s.analysis().is_some(), "{:?}", h.state().s.last_error);
    run(
        &mut h,
        Command::PickChannels {
            keys: vec!["D0".into(), "D1".into()],
        },
    );
    let mut out = vec![];
    for tab in RibbonTab::ALL {
        run(&mut h, Command::Screen(ScreenCmd::Tab(tab)));
        let fit = h.state().t.shell.band;
        assert!(fit.groups > 0 && fit.room > 100.0, "{tab:?}: {fit:?}");
        assert!(
            fit.used <= fit.room + 1.0,
            "{tab:?} at {w} ({}): its groups take {} of {}",
            lang.code(),
            fit.used,
            fit.room
        );
        // each tab is there by its whole name
        let name_of = tr(tab.text_key(), lang);
        assert!(h.query_all_by_label_contains(name_of).count() >= 1, "{name_of}");
        keep(&mut h, &format!("{name}-{}-{w}-{}", lang.code(), tab.id()));
        out.push(fit.folded);
    }
    out
}

#[test]
fn groups_fold_and_none_is_cut_when_the_texts_are_longer() {
    for lang in [Lang::En, Lang::Ja] {
        // as written: a wide window holds them, a narrow one folds some
        let wide = folded(lang, 1920.0, "texts");
        let narrow = folded(lang, 900.0, "texts");
        assert!(
            narrow.iter().sum::<usize>() > wide.iter().sum::<usize>(),
            "{wide:?} {narrow:?}"
        );
        // half as long again: more fold at the same width, and all still fit
        wireskein_view::text::stretch(50);
        assert!(tr("rb.capture", lang).chars().count() > 7 || lang == Lang::Ja);
        let long = folded(lang, 1366.0, "long");
        let long_narrow = folded(lang, 900.0, "long");
        wireskein_view::text::stretch(0);
        let usual = folded(lang, 1366.0, "texts");
        assert!(
            long.iter().sum::<usize>() >= usual.iter().sum::<usize>(),
            "{usual:?} {long:?}"
        );
        assert!(
            long_narrow.iter().sum::<usize>() >= narrow.iter().sum::<usize>(),
            "{narrow:?} {long_narrow:?}"
        );
        assert!(long_narrow.iter().sum::<usize>() > 0);
    }
}
