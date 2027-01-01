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
//! - [`config`]: what is kept for the user between runs; [`args`]: the command line; [`single`]: one app per user,
//!   a later start's files handed to it (and macOS's open events, `macos`);
//! - [`bench`], [`meter`], [`prof`]: `--bench`, the prototype's bench on this app.

pub mod app;
pub mod args;
pub mod assoc;
pub mod auto;
pub mod bench;
pub mod browse;
pub mod capture;
pub mod chancard;
pub mod chantab;
pub mod config;
pub mod detail;
pub mod keys;
pub mod list;
pub mod look;
#[cfg(target_os = "macos")]
mod macos;
pub mod meter;
pub mod notify;
pub mod panels;
pub mod png;
pub mod prefs;
pub mod prof;
pub mod remote;
pub mod resultline;
pub mod ribbon;
pub mod shell;
pub mod shot;
pub mod single;
pub mod sound;
pub mod steer;
pub mod summary;
pub mod tabs;
pub mod theme;
pub mod tools;
pub mod topbar;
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

/// Whether a start tries to hand its files to the app open (`single`): not for an app asked to be one of its own
/// (`--new-instance`), one without settings (`--no-config`), a made-up recording, the bench or a picture.
pub fn shares_instance(args: &args::Args) -> bool {
    !(args.new_instance || args.no_config || args.synth.is_some() || args.bench.is_some() || args.shot.is_some())
}

/// This start among the apps open (`single::claim` in the settings directory): None when it handed its files to
/// the app open and ends; else the first one's place (None too when it runs on its own).
fn claim_instance(args: &args::Args) -> Option<Option<single::Primary>> {
    if !shares_instance(args) {
        return Some(None);
    }
    let Some(dir) = config::path().and_then(|p| p.parent().map(|d| d.to_path_buf())) else {
        return Some(None);
    };
    let files: Vec<std::path::PathBuf> = args.file.iter().chain(&args.more_files).cloned().collect();
    let cwd = std::env::current_dir().unwrap_or_default();
    let ask = single::Ask {
        paths: single::absolute(&files, &cwd),
        part: args.part,
    };
    match single::claim(&dir, &ask, single::WAIT) {
        single::Claim::Primary(p) => Some(Some(p)),
        single::Claim::Handed => None,
        single::Claim::Alone(why) => {
            eprintln!("wireskein-gui: on its own: {why}");
            Some(None)
        }
    }
}

/// The variables that tell Linux's GPU drivers where to keep their shader caches (Mesa's, NVIDIA's), with the
/// directory under a portable app's `wireskein-config` for each: they write to `~/.cache` otherwise.
pub fn portable_caches(portable: &std::path::Path) -> [(&'static str, std::path::PathBuf); 2] {
    let c = portable.join("cache");
    [
        ("MESA_SHADER_CACHE_DIR", c.join("mesa")),
        ("__GL_SHADER_DISK_CACHE_PATH", c.join("nvidia")),
    ]
}

pub fn run(args: args::Args) -> eframe::Result {
    if let Some(b) = &args.backend {
        // SAFETY: at the start, before any other thread runs
        unsafe { std::env::set_var("WGPU_BACKEND", b) };
    }
    // a portable app writes nothing to the PC: the GPU driver's shader cache beside it too (Linux; one given is kept)
    if cfg!(target_os = "linux")
        && std::env::var_os("WIRESKEIN_CONFIG_DIR").is_none_or(|v| v.is_empty())
        && let Some(p) = wireskein_capture::driver::portable_dir()
    {
        for (k, d) in portable_caches(&p) {
            if std::env::var_os(k).is_none() {
                // (made here: a driver may not make its parents)
                let _ = std::fs::create_dir_all(&d);
                // SAFETY: at the start, before any other thread runs
                unsafe { std::env::set_var(k, d) };
            }
        }
    }
    // a later start hands its files to the app open, which opens them in its tabs
    let Some(primary) = claim_instance(&args) else {
        return Ok(());
    };
    let inbox = primary.as_ref().map(|p| p.inbox.clone()).unwrap_or_default();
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
    let ib = inbox.clone();
    let creator: eframe::AppCreator<'_> = Box::new(move |cc| {
        let mut app = App::new(cc, args);
        let ctx = cc.egui_ctx.clone();
        ib.set_wake(std::sync::Arc::new(move || ctx.request_repaint()));
        app.inbox = Some(ib);
        Ok(Box::new(app))
    });
    #[cfg(not(target_os = "macos"))]
    let r = eframe::run_native("wireskein-gui", opts, creator);
    // macOS: the event loop made here, so the open events (a file opened from the Finder, at the start or later)
    // come to the inbox from the application's delegate set before it runs
    #[cfg(target_os = "macos")]
    let r = macos::run("wireskein-gui", opts, creator, inbox);
    drop(primary);
    // however it ended (on_exit stops them too)
    wireskein_view::custom::stop_every();
    wireskein_view::drafts::stop();
    r
}
