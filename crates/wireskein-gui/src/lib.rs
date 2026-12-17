//! WireSkein's desktop app (bench/notes/2026-11-25-gui-study.ja.md §18.3 step 2): a frontend of the GUI core
//! (crates/wireskein-view) on egui (eframe with wgpu). It draws what the session gives (a waveform view's scene, the
//! overview, list rows, measurements) and turns input into the core's commands; it keeps no model of its own,
//! only the frontend's: the theme and fonts, the panels' dock, windows, a drag's inertia, the config file.
//!
//! - [`app`]: the app, its panels' dock, the menus and status line, the jobs' threads, files dropped and recent,
//!   the open / save prompts, PNG of a view, lists in windows of their own;
//! - [`wave`]: a waveform view (overview, ruler, run sections, lanes, markers, cursors, input);
//! - [`list`]: a results list; [`steer`]: the hints, the terminals, the analysis settings and its export;
//!   [`capture`]: the capture panel and its threads; [`summary`]: the summary of the results; [`panels`]: the
//!   other panels and the
//!   command palette;
//! - [`keys`]: keys as the core names them; [`theme`]: colours and fonts (a Japanese one carried as a fallback);
//! - [`config`]: what is kept for the user between runs; [`args`]: the command line;
//! - [`bench`], [`meter`], [`prof`]: `--bench`, the prototype's bench on this app.

pub mod app;
pub mod args;
pub mod auto;
pub mod bench;
pub mod capture;
pub mod config;
pub mod keys;
pub mod list;
pub mod meter;
pub mod notify;
pub mod panels;
pub mod png;
pub mod prof;
pub mod remote;
pub mod shot;
pub mod sound;
pub mod steer;
pub mod summary;
pub mod tabs;
pub mod theme;
pub mod tools;
pub mod wave;

pub use app::App;

/// The app in a window of its own.
/// Python's provider of the items of one's own put in every session, when files of functions are given
/// (`--measures`, else WIRESKEIN_MEASURES); and Python's runner of the protocol tables written in the app
/// (`drafts_process`, always: started only when a table is run).
pub fn measures_from(args: &args::Args) {
    let files: Vec<String> = if args.measures.is_empty() {
        std::env::var_os("WIRESKEIN_MEASURES")
            .map(|v| {
                std::env::split_paths(&v)
                    .filter(|p| !p.as_os_str().is_empty())
                    .map(|p| p.to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default()
    } else {
        args.measures.clone()
    };
    if !files.is_empty() {
        wireskein_view::custom::add_to_every_session(std::sync::Arc::new(
            wireskein_view::custom_process::ProcessProvider::python(None, &files),
        ));
    }
    // the protocol tables written in the app are run by the core (wireskein_core::declared); WIRESKEIN_TABLES=python
    // runs them with Python's wireskein in its place (its reference: started when one is first run), to compare
    if std::env::var("WIRESKEIN_TABLES").is_ok_and(|v| v == "python") {
        wireskein_view::drafts::set_provider(Some(std::sync::Arc::new(
            wireskein_view::drafts_process::ProcessTables::python(None),
        )));
    }
}

pub fn run(args: args::Args) -> eframe::Result {
    if let Some(b) = &args.backend {
        // SAFETY: at the start, before any other thread runs
        unsafe { std::env::set_var("WGPU_BACKEND", b) };
    }
    meter::init();
    measures_from(&args);
    let unthrottled = args.bench.is_some();
    if unthrottled {
        prof::install();
    }
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_inner_size([args.size.0, args.size.1])
        .with_title("WireSkein")
        .with_drag_and_drop(true);
    // the main window where it was left and as large (not for a size asked for, a bench or a picture)
    if !args.size_given
        && !args.no_config
        && args.bench.is_none()
        && args.shot.is_none()
        && let Some(place) = config::path()
            .map(|p| config::Config::load_from(&p))
            .and_then(|c| c.main_window)
            .and_then(|w| w.sane())
    {
        viewport = viewport.with_inner_size(place.size);
        if let Some(p) = place.pos {
            viewport = viewport.with_position(p);
        }
    }
    let opts = eframe::NativeOptions {
        viewport,
        wgpu_options: eframe::egui_wgpu::WgpuConfiguration {
            surface: eframe::egui_wgpu::SurfaceConfig {
                present_mode: bench::present_mode(args.present.as_deref(), unthrottled),
                desired_maximum_frame_latency: Some(args.latency.unwrap_or(1)),
            },
            ..Default::default()
        },
        ..Default::default()
    };
    let r = eframe::run_native(
        "wireskein-gui",
        opts,
        Box::new(move |cc| Ok(Box::new(App::new(cc, args)))),
    );
    // however it ended (on_exit stops them too)
    wireskein_view::custom::stop_every();
    wireskein_view::drafts::stop();
    r
}
